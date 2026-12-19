//! Reading a remote file whole, or a zip member out of it by byte range.

use crate::{Error, MAX_FILE, agent, private_agent};
use std::io::{self, Read, Seek, SeekFrom};
use ureq::ResponseExt;

/// Range requests fetch this much at a time, so reading an archive's index and a few members
/// takes a handful of requests, with about eight times fewer serial round trips than a
/// 1 MiB block when reading a member out of a large archive.
const BLOCK: u64 = 8 << 20;

/// Blocks kept in memory, most recently used last. Reading is mostly sequential, with seeks
/// back to the archive index, so the current block and its neighbours are the useful ones;
/// older blocks are fetched again if a later seek needs them. At [`BLOCK`] bytes each this
/// bounds the cache at 16 MiB however large the archive is.
const MAX_CACHED_BLOCKS: usize = 2;

/// A file that can be read by byte range.
pub trait Ranged {
    /// Its total size in bytes.
    fn size(&mut self) -> Result<u64, Error>;
    /// Bytes `start..end`.
    fn range(&mut self, start: u64, end: u64) -> Result<Vec<u8>, Error>;
}

/// A file on an HTTPS server.
pub(crate) struct Http {
    pub(crate) agent: ureq::Agent,
    url: String,
    size: Option<u64>,
}

fn network(err: impl ToString) -> Error {
    Error::Network(err.to_string())
}

fn body(response: ureq::http::Response<ureq::Body>, limit: u64) -> Result<Vec<u8>, Error> {
    let mut bytes = Vec::new();
    response
        .into_body()
        .with_config()
        .limit(limit)
        .reader()
        .read_to_end(&mut bytes)
        .map_err(network)?;
    Ok(bytes)
}

impl Http {
    /// An ordinary download, reusing the shared agent's connection pool.
    pub(crate) fn new(url: &str) -> Self {
        Self::with_agent(url, agent())
    }

    /// A cancellable download, on a private agent: attaching the shared agent to a
    /// `Cancel` would let one cancelled download shut down the pool for every other.
    pub(crate) fn private(url: &str) -> Self {
        Self::with_agent(url, private_agent())
    }

    fn with_agent(url: &str, agent: ureq::Agent) -> Self {
        Self {
            agent,
            url: url.to_owned(),
            size: None,
        }
    }

    /// The whole file.
    pub(crate) fn whole(self) -> Result<Vec<u8>, Error> {
        let response = self.agent.get(&self.url).call().map_err(network)?;
        body(response, MAX_FILE)
    }

    fn get(&self, start: u64, end: u64) -> Result<ureq::http::Response<ureq::Body>, Error> {
        let response = self
            .agent
            .get(&self.url)
            .header("Range", format!("bytes={start}-{}", end - 1))
            .call()
            .map_err(network)?;
        if response.status() != 206 {
            return Err(Error::Network(
                "the server does not offer partial downloads".into(),
            ));
        }
        Ok(response)
    }
}

impl Ranged for Http {
    fn size(&mut self) -> Result<u64, Error> {
        if let Some(size) = self.size {
            return Ok(size);
        }
        let response = self.get(0, 1)?;
        // Release downloads redirect to a signed address; ask there directly from now on.
        self.url = response.get_uri().to_string();
        let size = response
            .headers()
            .get("content-range")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.rsplit('/').next())
            .and_then(|total| total.parse().ok())
            .ok_or_else(|| Error::Network("the server did not say how large the file is".into()))?;
        self.size = Some(size);
        Ok(size)
    }

    fn range(&mut self, start: u64, end: u64) -> Result<Vec<u8>, Error> {
        let response = self.get(start, end)?;
        body(response, end - start)
    }
}

/// Seekable reads over a ranged source, fetched in cached blocks. The cache holds at most
/// [`MAX_CACHED_BLOCKS`] blocks, least recently used first, so memory stays bounded.
struct Blocks<R> {
    source: R,
    size: u64,
    pos: u64,
    cache: Vec<(u64, Vec<u8>)>,
}

impl<R: Ranged> Read for Blocks<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.pos >= self.size || buf.is_empty() {
            return Ok(0);
        }
        let index = self.pos / BLOCK;
        // Touching or inserting a block makes it the most recently used one, kept last, so
        // the block we copy from is always the last entry.
        if let Some(at) = self.cache.iter().position(|(cached, _)| *cached == index) {
            let block = self.cache.remove(at);
            self.cache.push(block);
        } else {
            let start = index * BLOCK;
            let end = (start + BLOCK).min(self.size);
            let bytes = self
                .source
                .range(start, end)
                .map_err(|err| io::Error::other(err.to_string()))?;
            if bytes.len() as u64 != end - start {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "the server sent a short range",
                ));
            }
            self.cache.push((index, bytes));
            if self.cache.len() > MAX_CACHED_BLOCKS {
                self.cache.remove(0);
            }
        }
        let block = &self.cache.last().expect("the current block").1;
        let offset = (self.pos - index * BLOCK) as usize;
        let n = buf.len().min(block.len() - offset);
        buf[..n].copy_from_slice(&block[offset..offset + n]);
        self.pos += n as u64;
        Ok(n)
    }
}

impl<R> Seek for Blocks<R> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let pos = match to {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::End(d) => self.size.checked_add_signed(d),
            SeekFrom::Current(d) => self.pos.checked_add_signed(d),
        };
        let pos = pos
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "seek before the start"))?;
        self.pos = pos;
        Ok(pos)
    }
}

fn archive<R: Ranged>(mut source: R) -> Result<zip::ZipArchive<Blocks<R>>, Error> {
    let size = source.size()?;
    let blocks = Blocks {
        source,
        size,
        pos: 0,
        cache: Vec::new(),
    };
    zip::ZipArchive::new(blocks).map_err(|err| Error::Archive(err.to_string()))
}

/// One member of a remote zip, reading only the archive's index and that member.
pub fn read_member<R: Ranged>(source: R, member: &str) -> Result<Vec<u8>, Error> {
    let mut bytes = read_members(source, &[member])?;
    Ok(bytes.pop().unwrap_or_default())
}

/// Several members of a remote zip, in the order asked, reading the archive's index once.
pub fn read_members<R: Ranged>(source: R, members: &[&str]) -> Result<Vec<Vec<u8>>, Error> {
    let mut archive = archive(source)?;
    members
        .iter()
        .map(|member| {
            let mut file = archive
                .by_name(member)
                .map_err(|err| Error::Archive(format!("{member}: {err}")))?;
            if file.size() > MAX_FILE {
                return Err(Error::Archive(format!("{member} is too large")));
            }
            let mut bytes = Vec::with_capacity(file.size() as usize);
            file.read_to_end(&mut bytes)
                .map_err(|err| Error::Archive(format!("{member}: {err}")))?;
            Ok(bytes)
        })
        .collect()
}

/// The names of a remote zip's members.
pub(crate) fn list<R: Ranged>(source: R) -> Result<Vec<String>, Error> {
    let archive = archive(source)?;
    archive
        .file_names()
        .map(|name| {
            name.map(|name| name.into_owned())
                .map_err(|err| Error::Archive(err.to_string()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// An in-memory file that counts the ranges asked of it.
    struct Memory {
        bytes: Vec<u8>,
        requests: usize,
    }

    impl Ranged for &mut Memory {
        fn size(&mut self) -> Result<u64, Error> {
            Ok(self.bytes.len() as u64)
        }

        fn range(&mut self, start: u64, end: u64) -> Result<Vec<u8>, Error> {
            self.requests += 1;
            Ok(self.bytes[start as usize..end as usize].to_vec())
        }
    }

    fn zip(members: &[(&str, &[u8])]) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(io::Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for (name, bytes) in members {
            writer.start_file(*name, options).expect("start a member");
            writer.write_all(bytes).expect("write a member");
        }
        writer.finish().expect("finish the archive").into_inner()
    }

    #[test]
    fn a_member_is_read_without_fetching_the_rest() {
        // Two large members, so fetching only one of them is measurable.
        let big = vec![7u8; 3 << 20];
        let wanted: Vec<u8> = (0..(2u32 << 20)).map(|i| (i % 251) as u8).collect();
        let mut source = Memory {
            bytes: zip(&[("ttf/Big.ttf", &big), ("ttf/Mono-Regular.ttf", &wanted)]),
            requests: 0,
        };
        let names = list(&mut source).expect("lists");
        assert_eq!(names, ["ttf/Big.ttf", "ttf/Mono-Regular.ttf"]);
        source.requests = 0;
        let bytes = read_member(&mut source, "ttf/Mono-Regular.ttf").expect("reads");
        assert_eq!(bytes, wanted);
        // The archive is small when compressed, but the reads stay a few blocks at most.
        assert!(source.requests <= 3, "{} requests", source.requests);
        let missing = read_member(&mut source, "ttf/Nope.ttf");
        assert!(matches!(missing, Err(Error::Archive(_))));
        let both = read_members(&mut source, &["ttf/Mono-Regular.ttf", "ttf/Big.ttf"]);
        assert_eq!(both.expect("reads both"), [wanted, big]);
    }

    #[test]
    fn the_block_cache_stays_bounded_and_refetches_evicted_blocks() {
        // Arrange: a source spanning more blocks than the cache can hold.
        let blocks = MAX_CACHED_BLOCKS as u64 + 1;
        let mut source = Memory {
            bytes: vec![9u8; (blocks * BLOCK) as usize],
            requests: 0,
        };
        let mut read = Blocks {
            source: &mut source,
            size: blocks * BLOCK,
            pos: 0,
            cache: Vec::new(),
        };
        let mut byte = [0u8; 1];
        // Act: read one byte from each block in turn.
        for index in 0..blocks {
            read.seek(SeekFrom::Start(index * BLOCK)).expect("seeks");
            read.read_exact(&mut byte).expect("reads");
            assert_eq!(byte, [9]);
            assert!(read.cache.len() <= MAX_CACHED_BLOCKS);
        }
        // Assert: only the most recent blocks remain, and the evicted first block is fetched
        // again on demand rather than remembered without limit.
        let retained: Vec<u64> = read.cache.iter().map(|(index, _)| *index).collect();
        assert_eq!(retained, vec![blocks - 2.min(blocks), blocks - 1]);
        let before = read.source.requests;
        read.seek(SeekFrom::Start(0)).expect("seeks back");
        read.read_exact(&mut byte).expect("reads again");
        assert_eq!(read.source.requests, before + 1);
        assert_eq!(read.cache.len(), MAX_CACHED_BLOCKS);
    }
}
