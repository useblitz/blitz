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
    runtime_digest(root, None).map(|(runtime, _)| runtime)
}

/// Hash a complete runtime and, when `member` names a file in it, that file in the same pass.
/// This checks both pins without reading the executable twice.
fn runtime_digest(root: &Path, member: Option<&str>) -> io::Result<(String, Option<String>)> {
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
    let wanted = member.map(|name| name.replace('\\', "/"));
    let mut digest = Sha256::new();
    let mut program = None;
    let mut remaining = MAX_TOTAL;
    let mut buffer = vec![0; 64 << 10];
    for (name, path) in names {
        let mut file = fs::File::open(path)?;
        let len = file.metadata()?.len();
        if len > remaining || len > MAX_FILE {
            return Err(invalid("runtime is too large"));
        }
        remaining -= len;
        digest.update(name.as_bytes());
        digest.update([0]);
        digest.update(len.to_le_bytes());
        let mut member_digest = (wanted.as_deref() == Some(name.as_str())).then(Sha256::new);
        let mut read = 0u64;
        let mut limited = (&mut file).take(len + 1);
        loop {
            let count = limited.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            read += count as u64;
            digest.update(&buffer[..count]);
            if let Some(member_digest) = &mut member_digest {
                member_digest.update(&buffer[..count]);
            }
        }
        if read != len {
            return Err(invalid("runtime changed during verification"));
        }
        if let Some(member_digest) = member_digest {
            program = Some(format!("{:x}", member_digest.finalize()));
        }
    }
    Ok((format!("{:x}", digest.finalize()), program))
}

/// Whether `root` matches both its runtime pin and the pinned executable inside it.
pub(crate) fn verify(root: &Path, pin: &str, member: &str, member_pin: &str) -> bool {
    runtime_digest(root, Some(member))
        .is_ok_and(|(runtime, program)| runtime == pin && program.as_deref() == Some(member_pin))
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

    /// Unpacks an archive into the folder `into`, or into the root when it is empty.
    fn extract(&mut self, url: &str, bytes: &[u8], into: &str) -> io::Result<()> {
        let place = |name: &str| {
            let name = name.strip_prefix("./").unwrap_or(name);
            if into.is_empty() {
                name.to_owned()
            } else {
                format!("{into}/{name}")
            }
        };
        if is_zip(url) {
            let mut archive = zip::ZipArchive::new(Cursor::new(bytes))?;
            for i in 0..archive.len() {
                let file = archive.by_index(i)?;
                if file.is_dir() {
                    continue;
                }
                if file.is_symlink() {
                    return Err(invalid("links are not supported"));
                }
                let name = place(&file.name()?);
                let executable = file.unix_mode().is_some_and(|mode| mode & 0o100 != 0);
                self.add(&name, file, executable)?;
            }
        } else if is_tar_gz(url) {
            let mut archive = tar::Archive::new(GzDecoder::new(bytes));
            let mut links = Vec::new();
            for entry in archive.entries()? {
                let file = entry?;
                let kind = file.header().entry_type();
                // GitHub's generated archives lead with a pax global header naming the
                // commit: it describes the archive, not a file in the runtime.
                if kind.is_dir() || kind.is_pax_global_extensions() {
                    continue;
                }
                let name = String::from_utf8(file.path_bytes().into_owned())
                    .map_err(|_| invalid("invalid archive name"))?;
                let name = place(&name);
                if kind.is_symlink() {
                    let target = file
                        .link_name_bytes()
                        .and_then(|target| String::from_utf8(target.into_owned()).ok())
                        .ok_or_else(|| invalid("invalid link"))?;
                    links.push((name, target));
                    continue;
                }
                if !kind.is_file() {
                    return Err(invalid("links are not supported"));
                }
                let executable = file.header().mode()? & 0o100 != 0;
                self.add(&name, file, executable)?;
            }
            self.copy_links(links)?;
        } else {
            return Err(invalid("not a ZIP, wheel or tar.gz archive"));
        }
        Ok(())
    }

    /// Unpacks everything a runtime is made of, in order, then copies the program to its entry.
    fn unpack(&mut self, parts: &Parts<'_>) -> io::Result<()> {
        self.extract(parts.url, parts.bytes, "")?;
        for &(url, bytes, into) in parts.layers {
            if into.is_empty() {
                return Err(invalid("a layer needs a folder"));
            }
            self.extract(url, bytes, into)?;
        }
        if let Some((program, entry)) = parts.entry {
            let source = self.dir.join(program);
            if !source.symlink_metadata()?.is_file() {
                return Err(invalid("missing program"));
            }
            self.add(entry, fs::File::open(source)?, true)?;
        }
        Ok(())
    }

    /// Replaces each link with a copy of the file it names, so the runtime holds only plain
    /// files that the digest covers. Shared libraries are usually linked by their versioned
    /// names. A link must stay inside the archive and end at a file.
    fn copy_links(&mut self, mut links: Vec<(String, String)>) -> io::Result<()> {
        while !links.is_empty() {
            let before = links.len();
            let mut waiting = Vec::new();
            for (name, target) in links {
                let name = name.strip_prefix("./").unwrap_or(&name).to_owned();
                let resolved = link_target(&name, &target).ok_or_else(|| invalid("unsafe link"))?;
                let source = self.dir.join(&resolved);
                match source.symlink_metadata() {
                    Ok(meta) if meta.is_file() => {
                        #[cfg(unix)]
                        let executable = {
                            use std::os::unix::fs::PermissionsExt;
                            meta.permissions().mode() & 0o100 != 0
                        };
                        #[cfg(not(unix))]
                        let executable = false;
                        self.add(&name, fs::File::open(source)?, executable)?;
                    }
                    Ok(_) => return Err(invalid("a link names a folder")),
                    // The target may be another link, copied in a later pass.
                    Err(_) => waiting.push((name, target)),
                }
            }
            if waiting.len() == before {
                return Err(invalid("a link names a missing file"));
            }
            links = waiting;
        }
        Ok(())
    }
}

/// The archive path a relative link at `name` points to, if it stays inside the archive.
fn link_target(name: &str, target: &str) -> Option<String> {
    if target.is_empty() || target.starts_with('/') || target.contains(['\\', ':']) {
        return None;
    }
    let mut parts: Vec<&str> = name.split('/').collect();
    parts.pop();
    for part in target.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// Whether a URL names a ZIP archive. Python wheels are ZIP archives too.
pub(crate) fn is_zip(url: &str) -> bool {
    url.ends_with(".zip") || url.ends_with(".whl")
}

/// Whether a URL names a gzip-compressed tar archive.
pub(crate) fn is_tar_gz(url: &str) -> bool {
    url.ends_with(".tar.gz") || url.ends_with(".tgz")
}

/// Everything a runtime unpacks from, already downloaded.
#[derive(Clone, Copy, Debug)]
pub struct Parts<'a> {
    /// The main archive's URL, which tells its format.
    pub url: &'a str,
    /// The main archive.
    pub bytes: &'a [u8],
    /// More archives as URL, bytes and the folder they go into.
    pub layers: &'a [(&'a str, &'a [u8], &'a str)],
    /// The program's path and the path of the copy that is run in its place.
    pub entry: Option<(&'a str, &'a str)>,
}

/// The digest of the runtime its parts unpack to, for a manifest's `runtime_sha256`. Only
/// for maintainers: it unpacks them the same way an installation does.
pub fn runtime_pin(parts: Parts<'_>) -> Result<String, Error> {
    let staging = tempfile::tempdir().map_err(Error::Io)?;
    Staging {
        dir: staging.path(),
        remaining: MAX_TOTAL,
        count: 0,
    }
    .unpack(&parts)
    .map_err(|e| Error::Archive(e.to_string()))?;
    runtime_sha256(staging.path()).map_err(Error::Io)
}

pub(super) fn publish(
    root: &Path,
    parts: Parts<'_>,
    pin: &str,
    program: crate::Member<'_>,
    verify_program: impl FnOnce(&Path) -> bool,
) -> Result<(), Error> {
    let crate::Member {
        path: member,
        sha256: member_pin,
    } = program;
    let parent = root
        .parent()
        .ok_or_else(|| Error::Archive("missing runtime directory".into()))?;
    let staging = tempfile::tempdir_in(parent).map_err(Error::Io)?;
    Staging {
        dir: staging.path(),
        remaining: MAX_TOTAL,
        count: 0,
    }
    .unpack(&parts)
    .map_err(|e| Error::Archive(e.to_string()))?;
    let (actual, program) = runtime_digest(staging.path(), Some(member)).map_err(Error::Io)?;
    if actual != pin {
        return Err(Error::Mismatch {
            expected: pin.into(),
            actual,
        });
    }
    let Some(actual) = program else {
        return Err(Error::Archive("missing or invalid executable".into()));
    };
    if actual != member_pin {
        return Err(Error::Mismatch {
            expected: member_pin.into(),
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
        let program = crate::sha256(b"program");
        let parts = Parts {
            url: "shell.zip",
            bytes: &archive,
            layers: &[],
            entry: None,
        };
        let member = |sha256| crate::Member {
            path: "shell",
            sha256,
        };
        assert!(matches!(
            publish(&root, parts, "bad", member(&program), |_| true),
            Err(Error::Mismatch { .. })
        ));
        assert_eq!(fs::read(root.join("Modules/a.dll"))?, b"changed");
        assert!(matches!(
            publish(&root, parts, &pin, member("bad"), |_| true),
            Err(Error::Mismatch { .. })
        ));
        assert_eq!(fs::read(root.join("Modules/a.dll"))?, b"changed");
        publish(&root, parts, &pin, member(&program), |dir| {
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
    fn library_links_become_copies_and_cannot_escape() -> io::Result<()> {
        let archive = |links: &[(&str, &str)]| -> io::Result<Vec<u8>> {
            let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(
                Vec::new(),
                flate2::Compression::fast(),
            ));
            let mut header = tar::Header::new_gnu();
            header.set_mode(0o755);
            header.set_size(3);
            tar.append_data(&mut header, "rt/lib.so.1.2", &b"lib"[..])?;
            for (name, target) in links {
                let mut header = tar::Header::new_gnu();
                header.set_entry_type(tar::EntryType::Symlink);
                header.set_size(0);
                tar.append_link(&mut header, name, target)?;
            }
            tar.into_inner()?.finish()
        };
        let stage = |bytes: &[u8]| -> io::Result<tempfile::TempDir> {
            let dir = tempfile::tempdir()?;
            Staging {
                dir: dir.path(),
                remaining: 100,
                count: 0,
            }
            .extract("rt.tar.gz", bytes, "")?;
            Ok(dir)
        };
        // A chain listed before the file it ends at still resolves.
        let chained = archive(&[("rt/lib.so", "lib.so.1"), ("rt/lib.so.1", "./lib.so.1.2")])?;
        let dir = stage(&chained)?;
        assert_eq!(fs::read(dir.path().join("rt/lib.so"))?, b"lib");
        assert!(dir.path().join("rt/lib.so.1").symlink_metadata()?.is_file());
        for target in ["../../etc/passwd", "/etc/passwd", "missing", "..\\x"] {
            assert!(stage(&archive(&[("rt/bad", target)])?).is_err(), "{target}");
        }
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
        .extract("shell.tar.gz", &bytes, "")?;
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

    #[test]
    fn a_pax_global_header_is_skipped_like_githubs_archives() -> io::Result<()> {
        // Arrange: a tar.gz opening with the global header GitHub prepends to its archives.
        let dir = tempfile::tempdir()?;
        let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(
            Vec::new(),
            flate2::Compression::fast(),
        ));
        let global = b"52 comment=0123456789abcdef0123456789abcdef01234567\n";
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::XGlobalHeader);
        header.set_size(global.len() as u64);
        tar.append_data(&mut header, "pax_global_header", &global[..])?;
        let mut header = tar::Header::new_gnu();
        header.set_mode(0o755);
        header.set_size(2);
        tar.append_data(&mut header, "bin/shell", &b"ok"[..])?;
        let bytes = tar.into_inner()?.finish()?;
        // Act
        Staging {
            dir: dir.path(),
            remaining: 10,
            count: 0,
        }
        .extract("shell.tar.gz", &bytes, "")?;
        // Assert: only the archive's own files land in the runtime.
        assert_eq!(fs::read(dir.path().join("bin/shell"))?, b"ok");
        assert!(!dir.path().join("pax_global_header").exists());
        Ok(())
    }

    #[test]
    fn layers_join_the_runtime_and_the_entry_copies_the_program() -> io::Result<()> {
        let zip = |files: &[(&str, &str)]| -> io::Result<Vec<u8>> {
            let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
            for (name, data) in files {
                zip.start_file(*name, zip::write::SimpleFileOptions::default())?;
                zip.write_all(data.as_bytes())?;
            }
            Ok(zip.finish()?.into_inner())
        };
        let main = zip(&[("python/python", "interpreter")])?;
        let wheel = zip(&[
            ("xonsh/__init__.py", "shell"),
            ("xonsh.dist-info/RECORD", ""),
        ])?;
        let layers = [(
            "https://x/xonsh-1-py3-none-any.whl",
            wheel.as_slice(),
            "site",
        )];
        let parts = Parts {
            url: "https://x/python.zip",
            bytes: &main,
            layers: &layers,
            entry: Some(("python/python", "python/xonsh")),
        };
        let dir = tempfile::tempdir()?;
        Staging {
            dir: dir.path(),
            remaining: 1000,
            count: 0,
        }
        .unpack(&parts)?;
        assert_eq!(
            fs::read(dir.path().join("site/xonsh/__init__.py"))?,
            b"shell"
        );
        assert_eq!(fs::read(dir.path().join("python/xonsh"))?, b"interpreter");
        let pin = runtime_pin(parts).map_err(io::Error::other)?;
        assert_eq!(pin, runtime_sha256(dir.path())?);
        // A layer cannot land in the root or leave the runtime, nor overwrite a file.
        let clash = zip(&[("python", "replaced")])?;
        for (into, bytes) in [
            ("", &wheel),
            ("../out", &wheel),
            ("site/", &wheel),
            ("python", &clash),
        ] {
            let bad = [("https://x/a.whl", bytes.as_slice(), into)];
            let parts = Parts {
                layers: &bad,
                entry: None,
                ..parts
            };
            assert!(runtime_pin(parts).is_err(), "{into}");
        }
        Ok(())
    }
}
