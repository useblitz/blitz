//! Verified installation of self-contained shells that need their adjacent libraries.

use std::{
    fs,
    io::{self, Cursor, Read},
    path::{Path, PathBuf},
};

use flate2::read::GzDecoder;
use sha2::{Digest, Sha256};

use crate::{Error, MAX_FILE};

const MAX_FILES: usize = 8192;
const MAX_TOTAL: u64 = 512 << 20;

fn invalid(reason: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

/// Hash a complete runtime for the package manifest. The same paths and bytes must be
/// present at launch, including managed assemblies and native libraries beside the shell.
pub fn runtime_sha256(root: &Path) -> io::Result<String> {
    fn collect(dir: &Path, files: &mut Vec<PathBuf>, depth: usize) -> io::Result<()> {
        if depth > 32 || !dir.symlink_metadata()?.is_dir() {
            return Err(invalid("invalid runtime directory"));
        }
        for item in fs::read_dir(dir)? {
            let item = item?;
            let kind = item.file_type()?;
            if kind.is_dir() {
                collect(&item.path(), files, depth + 1)?;
            } else if kind.is_file() && files.len() < MAX_FILES {
                files.push(item.path());
            } else {
                return Err(invalid("unexpected runtime entry"));
            }
        }
        Ok(())
    }
    let mut files = Vec::new();
    collect(root, &mut files, 0)?;
    let mut names = Vec::with_capacity(files.len());
    for path in files {
        let name = path
            .strip_prefix(root)
            .ok()
            .and_then(Path::to_str)
            .ok_or_else(|| invalid("invalid file name"))?
            .replace('\\', "/");
        names.push((name, path));
    }
    names.sort_unstable();
    let mut digest = Sha256::new();
    let mut remaining = MAX_TOTAL;
    for (name, path) in names {
        let file = fs::File::open(path)?;
        let len = file.metadata()?.len();
        if len > remaining || len > MAX_FILE {
            return Err(invalid("runtime is too large"));
        }
        remaining -= len;
        digest.update(name.as_bytes());
        digest.update([0]);
        digest.update(len.to_le_bytes());
        if io::copy(&mut file.take(len + 1), &mut digest)? != len {
            return Err(invalid("runtime changed during verification"));
        }
    }
    Ok(format!("{:x}", digest.finalize()))
}

struct Staging<'a> {
    dir: &'a Path,
    remaining: u64,
    count: usize,
}

impl Staging<'_> {
    fn add(&mut self, name: &str, input: impl Read, executable: bool) -> io::Result<()> {
        let name = name.strip_prefix("./").unwrap_or(name);
        if self.count >= MAX_FILES
            || name.contains(['\\', ':'])
            || name.split('/').any(|part| matches!(part, "" | "." | ".."))
        {
            return Err(invalid("unexpected archive path"));
        }
        let path = self.dir.join(name);
        fs::create_dir_all(
            path.parent()
                .ok_or_else(|| invalid("invalid archive path"))?,
        )?;
        let mut output = fs::File::create_new(path)?;
        let limit = self.remaining.min(MAX_FILE);
        let len = io::copy(&mut input.take(limit + 1), &mut output)?;
        if len > limit {
            return Err(invalid("runtime is too large"));
        }
        self.remaining -= len;
        self.count += 1;
        #[cfg(unix)]
        if executable {
            use std::os::unix::fs::PermissionsExt;
            output.set_permissions(fs::Permissions::from_mode(0o700))?;
        }
        #[cfg(not(unix))]
        let _ = executable;
        Ok(())
    }

    fn extract(&mut self, url: &str, bytes: &[u8]) -> io::Result<()> {
        if url.ends_with(".zip") {
            let mut archive = zip::ZipArchive::new(Cursor::new(bytes))?;
            for i in 0..archive.len() {
                let file = archive.by_index(i)?;
                if file.is_dir() {
                    continue;
                }
                if file.is_symlink() {
                    return Err(invalid("links are not supported"));
                }
                let name = file.name()?.into_owned();
                let executable = file.unix_mode().is_some_and(|mode| mode & 0o100 != 0);
                self.add(&name, file, executable)?;
            }
        } else {
            let mut archive = tar::Archive::new(GzDecoder::new(bytes));
            for entry in archive.entries()? {
                let file = entry?;
                let kind = file.header().entry_type();
                if kind.is_dir() {
                    continue;
                }
                if !kind.is_file() {
                    return Err(invalid("links are not supported"));
                }
                let name = String::from_utf8(file.path_bytes().into_owned())
                    .map_err(|_| invalid("invalid archive name"))?;
                let executable = file.header().mode()? & 0o100 != 0;
                self.add(&name, file, executable)?;
            }
        }
        Ok(())
    }
}

pub(super) fn publish(
    root: &Path,
    url: &str,
    bytes: &[u8],
    pin: &str,
    verify_program: impl FnOnce(&Path) -> bool,
) -> Result<(), Error> {
    let parent = root
        .parent()
        .ok_or_else(|| Error::Archive("missing runtime directory".into()))?;
    let staging = tempfile::tempdir_in(parent).map_err(Error::Io)?;
    Staging {
        dir: staging.path(),
        remaining: MAX_TOTAL,
        count: 0,
    }
    .extract(url, bytes)
    .map_err(|e| Error::Archive(e.to_string()))?;
    let actual = runtime_sha256(staging.path()).map_err(Error::Io)?;
    if actual != pin {
        return Err(Error::Mismatch {
            expected: pin.into(),
            actual,
        });
    }
    if !verify_program(staging.path()) {
        return Err(Error::Archive("missing or invalid executable".into()));
    }
    // Only retire a damaged version after its complete replacement is ready.
    let retired = tempfile::tempdir_in(parent).map_err(Error::Io)?;
    let old = retired.path().join("old");
    if root.exists() {
        fs::rename(root, &old).map_err(Error::Io)?;
    }
    if let Err(err) = fs::rename(staging.path(), root) {
        if old.exists() {
            let _ = fs::rename(old, root);
        }
        return Err(Error::Io(err));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn libraries_are_verified_before_replacing_a_runtime() -> Result<(), Box<dyn std::error::Error>>
    {
        let parent = tempfile::tempdir()?;
        let root = parent.path().join("runtime");
        fs::create_dir_all(root.join("Modules"))?;
        fs::write(root.join("shell"), b"program")?;
        fs::write(root.join("Modules/a.dll"), b"library")?;
        let pin = runtime_sha256(&root)?;
        fs::write(root.join("Modules/a.dll"), b"changed")?;
        assert_ne!(runtime_sha256(&root)?, pin);

        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, data) in [("shell", "program"), ("Modules/a.dll", "library")] {
            zip.start_file(name, zip::write::SimpleFileOptions::default())?;
            zip.write_all(data.as_bytes())?;
        }
        let archive = zip.finish()?.into_inner();
        assert!(matches!(
            publish(&root, "shell.zip", &archive, "bad", |_| true),
            Err(Error::Mismatch { .. })
        ));
        assert_eq!(fs::read(root.join("Modules/a.dll"))?, b"changed");
        publish(&root, "shell.zip", &archive, &pin, |dir| {
            dir.join("shell").is_file()
        })?;
        assert_eq!(runtime_sha256(&root)?, pin);
        fs::write(root.join("extra.dll"), b"extra")?;
        assert_ne!(runtime_sha256(&root)?, pin);
        Ok(())
    }

    #[test]
    fn runtime_entries_cannot_escape_or_overwrite() -> io::Result<()> {
        let parent = tempfile::tempdir()?;
        let mut stage = Staging {
            dir: parent.path(),
            remaining: 10,
            count: 0,
        };
        for name in ["../other", "C:/other", "/other", r"..\other", "./../other"] {
            assert!(stage.add(name, io::empty(), false).is_err());
        }
        stage.add("shell", io::empty(), true)?;
        assert!(stage.add("shell", io::empty(), true).is_err());
        assert!(stage.add("big", io::repeat(0), false).is_err());
        Ok(())
    }

    #[test]
    fn tar_runtime_preserves_the_entry_point_and_its_modules() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(
            Vec::new(),
            flate2::Compression::fast(),
        ));
        for (name, mode) in [("shell", 0o755), ("modules/a", 0o644)] {
            let mut header = tar::Header::new_gnu();
            header.set_mode(mode);
            header.set_size(2);
            tar.append_data(&mut header, name, &b"ok"[..])?;
        }
        let bytes = tar.into_inner()?.finish()?;
        Staging {
            dir: dir.path(),
            remaining: 10,
            count: 0,
        }
        .extract("shell.tar.gz", &bytes)?;
        assert_eq!(fs::read(dir.path().join("modules/a"))?, b"ok");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                dir.path().join("shell").metadata()?.permissions().mode() & 0o777,
                0o700
            );
        }
        Ok(())
    }
}
