//! Install a pinned executable or a complete portable runtime.

use std::{
    fs,
    io::{self, Cursor, Read, Write},
    path::Path,
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    thread,
};

use flate2::read::GzDecoder;
use sha2::{Digest, Sha256};

use crate::{Asset, Cancel, Error, MAX_FILE, Member, fetch_with_cancel, verify};

/// A portable runtime: the whole tree its archive unpacks to, pinned as one, so libraries and
/// modules beside the program are checked too.
#[derive(Clone, Copy, Debug)]
pub struct Runtime<'a> {
    /// SHA-256 of the complete tree, as `runtime_sha256` computes it.
    pub pin: &'a str,
    /// More archives unpacked into the tree after the main one, such as Python packages.
    pub layers: &'a [Layer<'a>],
    /// A path in the tree that receives a copy of the program and is run in its place, so a
    /// program such as `python` can carry the name of the shell it starts.
    pub entry: Option<&'a str>,
}

/// One more archive unpacked into a runtime.
#[derive(Clone, Copy, Debug)]
pub struct Layer<'a> {
    /// The pinned ZIP, wheel or tar.gz.
    pub archive: Asset<'a>,
    /// The folder in the runtime it is unpacked into.
    pub into: &'a str,
}

/// Ensure a private executable is intact. Verify cached programs without buffering them.
///
/// With a `program`, it is taken from the `archive`; without one, the download is the program
/// itself and `archive.sha256` pins it. A runtime requests a whole directory named after its
/// digest, including all libraries; the program then sits at its archive path, or at the
/// runtime's entry, inside that directory.
pub fn install_executable(
    destination: &Path,
    archive: Asset<'_>,
    program: Option<Member<'_>>,
    runtime: Option<Runtime<'_>>,
) -> Result<(), Error> {
    install_executable_cancellable(destination, archive, program, runtime, &Cancel::new())
}

/// Like [install_executable], with interruptible lock acquisition and transfers.
pub fn install_executable_cancellable(
    destination: &Path,
    archive: Asset<'_>,
    program: Option<Member<'_>>,
    runtime: Option<Runtime<'_>>,
    cancel: &Cancel,
) -> Result<(), Error> {
    let Some(program) = program else {
        if runtime.is_some() {
            return Err(archive_error(
                "a runtime needs a program inside its archive",
            ));
        }
        return install_file(destination, archive, cancel);
    };
    let (root, dir) = if let Some(Runtime { pin, entry, .. }) = runtime {
        let target = Path::new(entry.unwrap_or(program.path));
        let depth = target.components().count();
        let root = destination
            .ancestors()
            .nth(depth)
            .ok_or_else(|| archive_error("missing install directory"))?;
        if pin.len() != 64
            || !pin.bytes().all(|b| b.is_ascii_hexdigit())
            || root.file_name().and_then(|n| n.to_str()) != Some(pin)
            || ![Path::new(program.path), target].iter().all(|path| {
                path.components()
                    .all(|part| matches!(part, std::path::Component::Normal(_)))
            })
            || root.join(target) != destination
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
    cancel.lock_file(&lock)?;
    let cached = match runtime {
        Some(runtime) => {
            valid_program_metadata(destination)
                && crate::runtime::verify(root, runtime.pin, program.path, program.sha256)
        }
        None => valid_program(destination, program.sha256),
    };
    if cached {
        return Ok(());
    }
    let bytes = download(&archive, cancel)?;
    if let Some(runtime) = runtime {
        // Layers download concurrently and are all verified before anything is published,
        // exactly as when they arrived one after another.
        let downloaded = download_layers(runtime.layers, cancel)?;
        let layers: Vec<_> = runtime
            .layers
            .iter()
            .zip(&downloaded)
            .map(|(layer, bytes)| (layer.archive.url, bytes.as_slice(), layer.into))
            .collect();
        let target = runtime.entry.unwrap_or(program.path);
        return crate::runtime::publish(
            root,
            crate::runtime::Parts {
                url: archive.url,
                bytes: &bytes,
                layers: &layers,
                entry: runtime.entry.map(|entry| (program.path, entry)),
            },
            runtime.pin,
            program,
            |stage| valid_program_metadata(&stage.join(target)),
        );
    }
    install_from_archive(destination, archive.url, &bytes, program)
}

/// How many runtime layers download at once.
const MAX_LAYER_DOWNLOADS: usize = 4;

/// Downloads and verifies the layers with at most [`MAX_LAYER_DOWNLOADS`] transfers at
/// once, in the layers' own order. The first failure cancels the rest through a child
/// signal, so the caller's own signal is untouched by a layer that merely fails, while a
/// cancelled caller still stops every layer at once. Nothing is returned (and so nothing
/// can be published) unless every layer arrived verified.
fn download_layers(layers: &[Layer<'_>], cancel: &Cancel) -> Result<Vec<Vec<u8>>, Error> {
    download_layers_with(layers, cancel, download)
}

fn download_layers_with<F>(
    layers: &[Layer<'_>],
    cancel: &Cancel,
    download: F,
) -> Result<Vec<Vec<u8>>, Error>
where
    F: Fn(&Asset<'_>, &Cancel) -> Result<Vec<u8>, Error> + Sync + Send,
{
    if layers.is_empty() || cancel.is_cancelled() {
        return if cancel.is_cancelled() && !layers.is_empty() {
            Err(Error::Cancelled)
        } else {
            Ok(Vec::new())
        };
    }
    let batch = cancel.child();
    let next = AtomicUsize::new(0);
    let (sender, receiver) = mpsc::channel();
    let mut downloaded: Vec<Option<Vec<u8>>> = layers.iter().map(|_| None).collect();
    let mut first_error: Option<Error> = None;
    thread::scope(|scope| {
        let workers = MAX_LAYER_DOWNLOADS.min(layers.len());
        for _ in 0..workers {
            let sender = sender.clone();
            let batch = &batch;
            let next = &next;
            let download = &download;
            scope.spawn(move || {
                loop {
                    if batch.is_cancelled() {
                        break;
                    }
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some(layer) = layers.get(index) else {
                        break;
                    };
                    match download(&layer.archive, batch) {
                        Ok(bytes) => {
                            if sender.send(Ok((index, bytes))).is_err() {
                                break;
                            }
                        }
                        Err(err) => {
                            // First failure stops the workers still in flight; each of
                            // them reports its own cancelled error, which the collector
                            // below ignores behind this first one.
                            let first = !batch.is_cancelled();
                            batch.cancel();
                            let _ = sender.send(if first {
                                Err((index, err))
                            } else {
                                Err((index, Error::Cancelled))
                            });
                            break;
                        }
                    }
                }
            });
        }
        drop(sender);
        // Collect until every worker has finished and dropped its sender.
        for message in &receiver {
            match message {
                Ok((index, bytes)) => downloaded[index] = Some(bytes),
                Err((_, err)) => {
                    // The first failure wins, but a real failure still replaces a
                    // cancellation that happened to be reported ahead of it.
                    let replace = match (&first_error, &err) {
                        (None, _) => true,
                        (Some(Error::Cancelled), Error::Cancelled) => false,
                        (Some(Error::Cancelled), _) => true,
                        (Some(_), _) => false,
                    };
                    if replace {
                        first_error = Some(err);
                    }
                }
            }
        }
    });
    if let Some(err) = first_error {
        return Err(err);
    }
    if cancel.is_cancelled() || batch.is_cancelled() {
        return Err(Error::Cancelled);
    }
    downloaded
        .into_iter()
        .collect::<Option<Vec<_>>>()
        .ok_or(Error::Cancelled)
}

/// Downloads and verifies one file, stopping if `cancel` fires.
fn download(asset: &Asset<'_>, cancel: &Cancel) -> Result<Vec<u8>, Error> {
    let bytes = fetch_with_cancel(asset, cancel)?;
    verify(&bytes, asset.sha256)?;
    if cancel.is_cancelled() {
        return Err(Error::Cancelled);
    }
    Ok(bytes)
}

/// A program downloaded as it is, rather than inside an archive.
fn install_file(destination: &Path, file: Asset<'_>, cancel: &Cancel) -> Result<(), Error> {
    let dir = destination
        .parent()
        .ok_or_else(|| archive_error("missing install directory"))?;
    fs::create_dir_all(dir).map_err(Error::Io)?;
    let lock = fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join(".install.lock"))
        .map_err(Error::Io)?;
    cancel.lock_file(&lock)?;
    if valid_program(destination, file.sha256) {
        return Ok(());
    }
    let bytes = download(
        &Asset {
            member: None,
            ..file
        },
        cancel,
    )?;
    if bytes.len() as u64 > MAX_FILE {
        return Err(archive_error("program is too large"));
    }
    write_program(destination, &bytes, file.sha256)
}

fn valid_program_metadata(path: &Path) -> bool {
    let Ok(meta) = path.symlink_metadata() else {
        return false;
    };
    #[cfg(unix)]
    let executable = {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o100 != 0
    };
    #[cfg(not(unix))]
    let executable = true;
    meta.is_file() && meta.len() <= MAX_FILE && executable
}

pub(crate) fn valid_program(path: &Path, pin: &str) -> bool {
    if !valid_program_metadata(path) {
        return false;
    }
    let Ok(mut file) = fs::File::open(path) else {
        return false;
    };
    let mut hash = Sha256::new();
    let mut buffer = vec![0; 64 << 10];
    loop {
        match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => hash.update(&buffer[..read]),
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return false,
        }
    }
    crate::hex(&hash.finalize()) == pin
}

fn install_from_archive(
    path: &Path,
    url: &str,
    bytes: &[u8],
    program: Member<'_>,
) -> Result<(), Error> {
    let executable = extract(url, bytes, program.path)?;
    verify(&executable, program.sha256)?;
    write_program(path, &executable, program.sha256)
}

/// Writes verified program bytes atomically and makes them executable.
fn write_program(path: &Path, executable: &[u8], pin: &str) -> Result<(), Error> {
    let dir = path
        .parent()
        .ok_or_else(|| Error::Archive("missing install directory".into()))?;
    fs::create_dir_all(dir).map_err(Error::Io)?;
    let mut file = tempfile::NamedTempFile::new_in(dir).map_err(Error::Io)?;
    file.write_all(executable).map_err(Error::Io)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.as_file()
            .set_permissions(fs::Permissions::from_mode(0o700))
            .map_err(Error::Io)?;
    }
    if let Err(err) = file.persist(path)
        && !valid_program(path, pin)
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
    if crate::runtime::is_zip(url) {
        let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(archive_error)?;
        let file = zip.by_name(member).map_err(archive_error)?;
        if file.is_file() && !file.is_symlink() {
            return read_program(file);
        }
    } else if crate::runtime::is_tar_gz(url) {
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
            Some(member),
            None,
        )?;
        fs::write(&path, b"tampered")?;
        assert!(!valid_program(&path, member.sha256));
        install_from_archive(&path, url, &bytes, member)?;
        assert!(valid_program(&path, member.sha256));
        Ok(())
    }

    #[test]
    fn a_managed_runtime_cache_verifies_both_pins_and_detects_damage()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let parent = dir.path().join("downloads/plugin/shell");
        let staging = parent.join("staging");
        fs::create_dir_all(staging.join("lib"))?;
        let program = staging.join("nu");
        fs::write(&program, b"program")?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&program, fs::Permissions::from_mode(0o700))?;
        }
        fs::write(staging.join("lib/a.so"), b"library")?;
        let pin = crate::runtime_sha256(&staging)?;
        let root = parent.join(&pin);
        fs::rename(&staging, &root)?;
        let destination = root.join("nu");
        let asset = Asset {
            url: "offline",
            member: None,
            sha256: "",
        };
        let program_pin = crate::sha256(b"program");
        let member = Member {
            path: "nu",
            sha256: &program_pin,
        };
        let runtime = Runtime {
            pin: &pin,
            layers: &[],
            entry: None,
        };
        install_executable(&destination, asset, Some(member), Some(runtime))?;
        let wrong = "0".repeat(64);
        let wrong_member = Member {
            sha256: &wrong,
            ..member
        };
        assert!(matches!(
            install_executable(&destination, asset, Some(wrong_member), Some(runtime)),
            Err(Error::Network(_))
        ));
        // The entry must be where the destination says, inside the pinned folder.
        let entry = Runtime {
            entry: Some("bin/xonsh"),
            ..runtime
        };
        assert!(matches!(
            install_executable(&destination, asset, Some(member), Some(entry)),
            Err(Error::Archive(_))
        ));
        fs::write(root.join("lib/a.so"), b"changed")?;
        assert!(matches!(
            install_executable(&destination, asset, Some(member), Some(runtime)),
            Err(Error::Network(_))
        ));
        Ok(())
    }

    #[test]
    fn a_program_downloaded_as_it_is_is_verified_and_cached()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("tools/direnv");
        let pin = sha256(b"program");
        let offline = Asset {
            url: "http://example.com/direnv",
            member: None,
            sha256: &pin,
        };
        // Nothing cached and no https: nothing is written.
        assert!(matches!(
            install_executable(&path, offline, None, None),
            Err(Error::Network(_))
        ));
        write_program(&path, b"program", &pin)?;
        install_executable(&path, offline, None, None)?;
        assert!(valid_program(&path, &pin));
        let runtime = Runtime {
            pin: &pin,
            layers: &[],
            entry: None,
        };
        assert!(matches!(
            install_executable(&path, offline, None, Some(runtime)),
            Err(Error::Archive(_))
        ));
        Ok(())
    }

    fn layer<'a>(url: &'a str, pin: &'a str) -> Layer<'a> {
        Layer {
            archive: Asset {
                url,
                member: None,
                sha256: pin,
            },
            into: "site",
        }
    }

    #[test]
    fn layers_download_concurrently_up_to_the_cap_and_keep_their_order() {
        // Arrange: eight layers whose fake downloads finish in reverse order.
        let pins: Vec<String> = (0..8).map(|i| i.to_string()).collect();
        let layers: Vec<_> = pins
            .iter()
            .map(|pin| layer("https://example.com/layer", pin))
            .collect();
        let current = std::sync::atomic::AtomicUsize::new(0);
        let peak = std::sync::atomic::AtomicUsize::new(0);
        // Act
        let downloaded = download_layers_with(&layers, &Cancel::new(), |asset, _| {
            let index: usize = asset.sha256.parse().expect("the layer index");
            let now = current.fetch_add(1, Ordering::Relaxed) + 1;
            peak.fetch_max(now, Ordering::Relaxed);
            // Earlier layers take longest, so completion order differs from input order.
            std::thread::sleep(std::time::Duration::from_millis(10 * (8 - index) as u64));
            current.fetch_sub(1, Ordering::Relaxed);
            Ok(vec![index as u8])
        })
        .expect("downloads");
        // Assert: results stay in layer order, downloads overlapped, and never more than
        // the cap ran at once.
        let order: Vec<u8> = downloaded.iter().map(|bytes| bytes[0]).collect();
        assert_eq!(order, (0..8).collect::<Vec<u8>>());
        assert!(peak.load(Ordering::Relaxed) > 1, "downloads overlapped");
        assert!(peak.load(Ordering::Relaxed) <= MAX_LAYER_DOWNLOADS);
    }

    #[test]
    fn the_first_layer_failure_cancels_the_rest_without_cancelling_the_caller() {
        // Arrange: layer 1 fails at once; the others would take far longer unless cancelled.
        let pins = ["0", "1", "2", "3"];
        let layers: Vec<_> = pins
            .iter()
            .map(|pin| layer("https://example.com/layer", pin))
            .collect();
        let caller = Cancel::new();
        let stopped = std::sync::atomic::AtomicBool::new(false);
        // Act
        let started = std::time::Instant::now();
        let failed = download_layers_with(&layers, &caller, |asset, cancel| {
            if asset.sha256 == "1" {
                return Err(Error::Network("layer 1 refused".into()));
            }
            while !cancel.is_cancelled() {
                std::thread::sleep(std::time::Duration::from_millis(5));
                if started.elapsed() > std::time::Duration::from_secs(10) {
                    break;
                }
            }
            stopped.store(cancel.is_cancelled(), Ordering::Relaxed);
            Err(Error::Cancelled)
        });
        // Assert: the real failure wins, the rest stopped promptly, and the caller's own
        // signal was not cancelled by a layer that merely failed.
        assert!(matches!(failed, Err(Error::Network(ref err)) if err.contains("layer 1")));
        assert!(stopped.load(Ordering::Relaxed));
        assert!(!caller.is_cancelled());
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
    }

    #[test]
    fn a_cancelled_caller_cancels_every_layer_and_an_empty_list_downloads_nothing() {
        // Arrange
        let layers = [layer("https://example.com/layer", "0")];
        let cancel = Cancel::new();
        cancel.cancel();
        // Act & assert
        assert!(matches!(
            download_layers_with(&layers, &cancel, |_, _| Ok(vec![1])),
            Err(Error::Cancelled)
        ));
        assert_eq!(
            download_layers_with(&[], &Cancel::new(), |_, _| Ok(vec![1])).ok(),
            Some(Vec::<Vec<u8>>::new())
        );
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
        assert_eq!(extract("nu.tgz", &bytes, "release/nu").expect("tgz"), b"nu");
        assert!(extract("nu.tar.gz", &bytes, "nu").is_err());
        Ok(())
    }
}
