//! Updating Blitz itself: the release's archive comes through [`Store::fetch_large`] like any
//! large download, is verified against the SHA-256 its release manifest lists, and its programs
//! are unpacked beside the installed ones. Swapping them in is a pair of renames per program,
//! so it is quick enough to do right before a restart, and it rolls back if any step fails.
//!
//! A running program can be renamed but not overwritten on Windows, so each installed program
//! moves aside to `<name>.old` first. The old session server may keep running from that file
//! until its last shell ends; [`clean`] removes the leftovers on a later start.
//!
//! [`Store::fetch_large`]: crate::Store::fetch_large

use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};

use crate::{
    Error, MAX_FILE, agent,
    executable::{extract, valid_program},
    sha256, verify,
};

/// The folder beside the installed programs that holds an unpacked update.
const STAGE: &str = ".blitz-update";
/// A release manifest is a few hundred bytes; anything far larger is not one.
const MAX_MANIFEST: u64 = 1 << 20;

/// Reads a small document such as a release manifest. It is not pinned: whatever it lists is
/// verified before use.
pub fn fetch_manifest(url: &str) -> Result<Vec<u8>, Error> {
    if !url.starts_with("https://") {
        return Err(Error::Network(format!("{url} is not https")));
    }
    let mut bytes = Vec::new();
    agent()
        .get(url)
        .call()
        .map_err(|err| Error::Network(err.to_string()))?
        .into_body()
        .with_config()
        .limit(MAX_MANIFEST)
        .reader()
        .read_to_end(&mut bytes)
        .map_err(|err| Error::Network(err.to_string()))?;
    Ok(bytes)
}

/// The programs of a new release, unpacked beside the installed ones and ready to swap in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Staged {
    install: PathBuf,
    programs: Vec<(String, String)>,
}

impl Staged {
    /// Unpacks `programs`, file names at the root of the verified `archive`, into a folder
    /// beside them in `install`. `url` names the archive's format by its extension, `.zip` or
    /// `.tar.gz`. `size` and `sha256` are the trusted manifest's values: the archive is checked
    /// against them immediately before extraction, including a cached copy. Fails early, with
    /// nothing installed, when `install` cannot be written.
    pub fn unpack(
        archive: &Path,
        url: &str,
        install: &Path,
        programs: &[&str],
        size: u64,
        checksum: &str,
    ) -> Result<Self, Error> {
        let actual_size = archive.metadata().map_err(Error::Io)?.len();
        if actual_size > MAX_FILE || size > MAX_FILE {
            return Err(Error::Archive("the release is too large".into()));
        }
        let bytes = fs::read(archive).map_err(Error::Io)?;
        if bytes.len() as u64 != size {
            return Err(Error::Archive(format!(
                "the release has {} bytes instead of {size}",
                bytes.len()
            )));
        }
        verify(&bytes, checksum)?;
        if programs
            .iter()
            .any(|name| name.contains(['/', '\\']) || name.starts_with('.'))
        {
            return Err(Error::Archive("unexpected program name".into()));
        }
        let stage = install.join(STAGE);
        let _ = fs::remove_dir_all(&stage);
        fs::create_dir_all(&stage).map_err(Error::Io)?;
        let mut staged = Vec::with_capacity(programs.len());
        for &name in programs {
            let program = extract(url, &bytes, name)?;
            let digest = sha256(&program);
            let path = stage.join(name);
            fs::write(&path, program).map_err(Error::Io)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).map_err(Error::Io)?;
            }
            staged.push((name.to_owned(), digest));
        }
        Ok(Self {
            install: install.to_owned(),
            programs: staged,
        })
    }

    /// Moves the new programs into place. Each staged program is checked against its digest
    /// first, then each installed program moves aside; if any step fails, the ones already
    /// swapped move back and nothing changes.
    pub fn apply(&self) -> Result<(), Error> {
        let stage = self.install.join(STAGE);
        for (name, digest) in &self.programs {
            if !valid_program(&stage.join(name), digest) {
                return Err(Error::Archive(format!(
                    "the staged program {name} changed before installation"
                )));
            }
        }
        let mut done: Vec<(PathBuf, Option<PathBuf>)> = Vec::new();
        let result = self.programs.iter().try_for_each(|(name, _)| {
            let target = self.install.join(name);
            let aside = if target.exists() {
                let aside = aside(&self.install, name);
                fs::rename(&target, &aside)?;
                Some(aside)
            } else {
                None
            };
            if let Err(err) = fs::rename(stage.join(name), &target) {
                if let Some(aside) = &aside {
                    let _ = fs::rename(aside, &target);
                }
                return Err(err);
            }
            done.push((target, aside));
            Ok(())
        });
        if let Err(err) = result {
            for (target, aside) in done.into_iter().rev() {
                match aside {
                    Some(aside) => {
                        let _ = fs::rename(&target, stage.join(file_name(&target)));
                        let _ = fs::rename(aside, &target);
                    }
                    None => {
                        let _ = fs::remove_file(&target);
                    }
                }
            }
            return Err(Error::Io(err));
        }
        let _ = fs::remove_dir_all(&stage);
        Ok(())
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// A free name to move an installed program aside to. An older copy that is still running,
/// such as a session server from two updates ago, cannot be deleted on Windows; the next
/// number is taken instead.
fn aside(install: &Path, name: &str) -> PathBuf {
    let first = install.join(format!("{name}.old"));
    if !first.exists() || fs::remove_file(&first).is_ok() {
        return first;
    }
    (1..)
        .map(|n| install.join(format!("{name}.{n}.old")))
        .find(|path| !path.exists() || fs::remove_file(path).is_ok())
        .unwrap_or(first)
}

/// Removes what earlier updates left in `install`: programs moved aside and an unpacked update
/// that was never applied. Files still in use stay until a later start.
pub fn clean(install: &Path, programs: &[&str]) {
    let _ = fs::remove_dir_all(install.join(STAGE));
    let Ok(entries) = fs::read_dir(install) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let left = name.strip_suffix(".old").is_some_and(|rest| {
            programs.iter().any(|program| {
                rest == *program
                    || rest
                        .strip_prefix(program)
                        .and_then(|n| n.strip_prefix('.'))
                        .is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()))
            })
        });
        if left {
            let _ = fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};

    fn archive(
        dir: &Path,
        programs: &[(&str, &[u8])],
    ) -> Result<PathBuf, Box<dyn std::error::Error>> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, data) in programs {
            zip.start_file(*name, zip::write::SimpleFileOptions::default())?;
            zip.write_all(data)?;
        }
        let path = dir.join("blitz.zip");
        fs::write(&path, zip.finish()?.into_inner())?;
        Ok(path)
    }

    fn manifest_of(path: &Path) -> Result<(u64, String), Box<dyn std::error::Error>> {
        let bytes = fs::read(path)?;
        Ok((bytes.len() as u64, sha256(&bytes)))
    }

    fn unpack(
        zip: &Path,
        install: &Path,
        programs: &[&str],
    ) -> Result<Staged, Box<dyn std::error::Error>> {
        let (size, sha256) = manifest_of(zip)?;
        Ok(Staged::unpack(
            zip,
            "https://x/blitz.zip",
            install,
            programs,
            size,
            &sha256,
        )?)
    }

    #[test]
    fn an_update_replaces_both_programs_and_leaves_nothing_behind()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let install = dir.path().join("Blitz");
        fs::create_dir_all(&install)?;
        fs::write(install.join("blitz"), b"old ui")?;
        fs::write(install.join("blitz-server"), b"old server")?;
        let zip = archive(
            dir.path(),
            &[("blitz", b"new ui"), ("blitz-server", b"new server")],
        )?;
        let staged = unpack(&zip, &install, &["blitz-server", "blitz"])?;
        // Nothing changes until the update is applied.
        assert_eq!(fs::read(install.join("blitz"))?, b"old ui");
        staged.apply()?;
        assert_eq!(fs::read(install.join("blitz"))?, b"new ui");
        assert_eq!(fs::read(install.join("blitz-server"))?, b"new server");
        assert!(install.join("blitz.old").is_file());
        clean(&install, &["blitz", "blitz-server"]);
        let mut left: Vec<_> = fs::read_dir(&install)?
            .map(|entry| entry.map(|e| e.file_name().to_string_lossy().into_owned()))
            .collect::<Result<_, _>>()?;
        left.sort();
        assert_eq!(left, ["blitz", "blitz-server"]);
        Ok(())
    }

    #[test]
    fn an_archive_that_does_not_match_the_manifest_is_refused()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let install = dir.path().join("Blitz");
        fs::create_dir_all(&install)?;
        fs::write(install.join("blitz"), b"old ui")?;
        fs::write(install.join("blitz-server"), b"old server")?;
        let zip = archive(
            dir.path(),
            &[("blitz", b"new ui"), ("blitz-server", b"new server")],
        )?;
        let (size, sha256) = manifest_of(&zip)?;
        let programs = ["blitz-server", "blitz"];
        assert!(matches!(
            Staged::unpack(
                &zip,
                "https://x/blitz.zip",
                &install,
                &programs,
                size,
                "bad"
            ),
            Err(Error::Mismatch { .. })
        ));
        assert!(matches!(
            Staged::unpack(
                &zip,
                "https://x/blitz.zip",
                &install,
                &programs,
                size + 1,
                &sha256
            ),
            Err(Error::Archive(_))
        ));
        let mut changed = fs::read(&zip)?;
        changed[0] ^= 0xff;
        fs::write(&zip, changed)?;
        assert!(matches!(
            Staged::unpack(
                &zip,
                "https://x/blitz.zip",
                &install,
                &programs,
                size,
                &sha256
            ),
            Err(Error::Mismatch { .. })
        ));
        assert!(!install.join(STAGE).exists());
        assert_eq!(fs::read(install.join("blitz"))?, b"old ui");
        assert_eq!(fs::read(install.join("blitz-server"))?, b"old server");
        Ok(())
    }

    #[test]
    fn a_changed_staged_program_is_not_installed() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let install = dir.path().join("Blitz");
        fs::create_dir_all(&install)?;
        fs::write(install.join("blitz"), b"old ui")?;
        fs::write(install.join("blitz-server"), b"old server")?;
        let zip = archive(
            dir.path(),
            &[("blitz", b"new ui"), ("blitz-server", b"new server")],
        )?;
        let staged = unpack(&zip, &install, &["blitz-server", "blitz"])?;
        fs::write(install.join(STAGE).join("blitz"), b"tampered")?;
        assert!(matches!(staged.apply(), Err(Error::Archive(_))));
        assert_eq!(fs::read(install.join("blitz"))?, b"old ui");
        assert_eq!(fs::read(install.join("blitz-server"))?, b"old server");
        assert!(!install.join("blitz.old").exists());
        Ok(())
    }

    #[test]
    fn a_failed_swap_restores_the_installed_programs() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let install = dir.path().join("Blitz");
        fs::create_dir_all(&install)?;
        fs::write(install.join("blitz"), b"old ui")?;
        fs::write(install.join("blitz-server"), b"old server")?;
        let zip = archive(
            dir.path(),
            &[("blitz", b"new ui"), ("blitz-server", b"new server")],
        )?;
        let staged = unpack(&zip, &install, &["blitz-server", "blitz"])?;
        // The second program went missing from the unpacked update.
        fs::remove_file(install.join(STAGE).join("blitz"))?;
        assert!(staged.apply().is_err());
        assert_eq!(fs::read(install.join("blitz"))?, b"old ui");
        assert_eq!(fs::read(install.join("blitz-server"))?, b"old server");
        Ok(())
    }

    #[test]
    fn an_archive_without_a_program_is_refused() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let zip = archive(dir.path(), &[("blitz", b"new ui")])?;
        let (size, sha256) = manifest_of(&zip)?;
        let unpacked = Staged::unpack(
            &zip,
            "https://x/blitz.zip",
            dir.path(),
            &["blitz", "blitz-server"],
            size,
            &sha256,
        );
        assert!(matches!(unpacked, Err(Error::Archive(_))));
        assert!(matches!(
            Staged::unpack(
                &zip,
                "https://x/blitz.zip",
                dir.path(),
                &["../blitz"],
                size,
                &sha256,
            ),
            Err(Error::Archive(_))
        ));
        assert!(matches!(
            fetch_manifest("http://example.com/release.json"),
            Err(Error::Network(_))
        ));
        Ok(())
    }
}
