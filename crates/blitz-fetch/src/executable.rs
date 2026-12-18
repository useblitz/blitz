//! Install a pinned executable or a complete portable runtime.

use std::{
    fs,
    io::{self, Cursor, Read, Write},
    path::Path,
};

use flate2::read::GzDecoder;
use sha2::{Digest, Sha256};

use crate::{Asset, Error, MAX_FILE, Member, download, verify};

/// Ensure a private executable is intact. Verify cached programs without buffering them.
/// A runtime pin requests a whole directory named after its digest, including all libraries;
/// the program then sits at its archive path inside that directory.
pub fn install_executable(
    destination: &Path,
    archive: Asset<'_>,
    program: Member<'_>,
    runtime: Option<&str>,
) -> Result<(), Error> {
    let (root, dir) = if let Some(pin) = runtime {
        let member = Path::new(program.path);
        let depth = member.components().count();
        let root = destination
            .ancestors()
            .nth(depth)
            .ok_or_else(|| archive_error("missing install directory"))?;
        if pin.len() != 64
            || !pin.bytes().all(|b| b.is_ascii_hexdigit())
            || root.file_name().and_then(|n| n.to_str()) != Some(pin)
            || !member
                .components()
                .all(|part| matches!(part, std::path::Component::Normal(_)))
            || root.join(member) != destination
        {
            return Err(archive_error("invalid runtime destination"));
        }
        let dir = root
            .parent()
            .ok_or_else(|| archive_error("missing package directory"))?;
        (root, dir)
    } else {
        let root = destination
            .parent()
            .ok_or_else(|| archive_error("missing install directory"))?;
        (root, root)
    };
    // Concurrent tabs and windows share one download, without blocking other packages.
    fs::create_dir_all(dir).map_err(Error::Io)?;
    let lock = fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join(".install.lock"))
        .map_err(Error::Io)?;
    lock.lock().map_err(Error::Io)?;
    if valid_program(destination, program.sha256)
        && runtime.is_none_or(|pin| crate::runtime_sha256(root).is_ok_and(|hash| hash == pin))
    {
        return Ok(());
    }
    let bytes = download(&archive)?;
    if let Some(pin) = runtime {
        return crate::runtime::publish(root, archive.url, &bytes, pin, |stage| {
            valid_program(&stage.join(program.path), program.sha256)
        });
    }
    install_from_archive(destination, archive.url, &bytes, program)
}

fn valid_program(path: &Path, pin: &str) -> bool {
    let Ok(meta) = path.symlink_metadata() else {
        return false;
    };
    if !meta.is_file() || meta.len() > MAX_FILE {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o100 == 0 {
            return false;
        }
    }
    let Ok(mut file) = fs::File::open(path) else {
        return false;
    };
    let mut hash = Sha256::new();
    io::copy(&mut file, &mut hash).is_ok() && format!("{:x}", hash.finalize()) == pin
}

fn install_from_archive(
    path: &Path,
    url: &str,
    bytes: &[u8],
    program: Member<'_>,
) -> Result<(), Error> {
    let executable = extract(url, bytes, program.path)?;
    verify(&executable, program.sha256)?;
    let dir = path
        .parent()
        .ok_or_else(|| Error::Archive("missing install directory".into()))?;
    fs::create_dir_all(dir).map_err(Error::Io)?;
    let mut file = tempfile::NamedTempFile::new_in(dir).map_err(Error::Io)?;
    file.write_all(&executable).map_err(Error::Io)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.as_file()
            .set_permissions(fs::Permissions::from_mode(0o700))
            .map_err(Error::Io)?;
    }
    if let Err(err) = file.persist(path)
        && !valid_program(path, program.sha256)
    {
        return Err(Error::Io(err.error));
    }
    Ok(())
}

fn archive_error(err: impl std::fmt::Display) -> Error {
    Error::Archive(err.to_string())
}

fn read_program(reader: impl Read) -> Result<Vec<u8>, Error> {
    let mut bytes = Vec::new();
    reader
        .take(MAX_FILE + 1)
        .read_to_end(&mut bytes)
        .map_err(archive_error)?;
    if bytes.len() as u64 > MAX_FILE {
        return Err(archive_error("program is too large"));
    }
    Ok(bytes)
}

pub(crate) fn extract(url: &str, bytes: &[u8], member: &str) -> Result<Vec<u8>, Error> {
    if url.ends_with(".zip") {
        let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(archive_error)?;
        let file = zip.by_name(member).map_err(archive_error)?;
        if file.is_file() && !file.is_symlink() {
            return read_program(file);
        }
    } else if url.ends_with(".tar.gz") {
        let mut tar = tar::Archive::new(GzDecoder::new(bytes));
        for file in tar.entries().map_err(archive_error)? {
            let file = file.map_err(archive_error)?;
            if file.header().entry_type().is_file()
                && file.path_bytes().as_ref() == member.as_bytes()
            {
                return read_program(file);
            }
        }
    }
    Err(archive_error(format!("missing program {member}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sha256;

    #[test]
    fn install_checks_the_member_and_repairs_corrupt_cache()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("bin/nu");
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        zip.start_file("nu", zip::write::SimpleFileOptions::default())?;
        zip.write_all(b"program")?;
        let bytes = zip.finish()?.into_inner();
        let member = Member {
            path: "nu",
            sha256: &sha256(b"program"),
        };
        let url = "https://invalid.invalid/nu.zip";
        let wrong = Member {
            sha256: "bad",
            ..member
        };
        assert!(matches!(
            install_from_archive(&path, url, &bytes, wrong),
            Err(Error::Mismatch { .. })
        ));
        assert!(!path.exists());
        install_from_archive(&path, url, &bytes, member)?;
        install_executable(
            &path,
            Asset {
                url: "offline",
                member: None,
                sha256: "",
            },
            member,
            None,
        )?;
        fs::write(&path, b"tampered")?;
        assert!(!valid_program(&path, member.sha256));
        install_from_archive(&path, url, &bytes, member)?;
        assert!(valid_program(&path, member.sha256));
        Ok(())
    }

    #[test]
    fn unix_archive_extracts_only_the_named_program() -> io::Result<()> {
        let encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        let mut builder = tar::Builder::new(encoder);
        let mut header = tar::Header::new_gnu();
        header.set_size(2);
        builder.append_data(&mut header, "release/nu", &b"nu"[..])?;
        let bytes = builder.into_inner()?.finish()?;
        assert_eq!(
            extract("nu.tar.gz", &bytes, "release/nu").expect("member"),
            b"nu"
        );
        assert!(extract("nu.tar.gz", &bytes, "nu").is_err());
        Ok(())
    }
}
