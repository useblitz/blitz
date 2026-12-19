//! Prints the pins for a plugin manifest.
//!
//! `cargo run -p blitz-fetch --example pin -- URL` downloads a file and prints its SHA-256.
//! `cargo run -p blitz-fetch --example pin -- URL MEMBER...` does the same for zip members,
//! and `--list URL` prints a zip's member names. Only the archive's index and the named members
//! are downloaded.
//! Use `--runtime DIRECTORY` to hash an unpacked, verified portable runtime, or
//! `--runtime-archive URL` to print an archive's pin and the pin of the runtime it unpacks to.
//! After it, `--layer URL FOLDER` adds an archive unpacked into a folder of the runtime, and
//! `--entry PROGRAM ENTRY` the copy of the program that is run, as a manifest declares them.

use blitz_fetch::{Asset, Error, Parts, fetch_unverified, list_members, sha256};
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.as_slice() {
        [flag, dir] if flag == "--runtime" => {
            blitz_fetch::runtime_sha256(std::path::Path::new(dir))
                .map(|pin| println!("{pin}"))
                .map_err(blitz_fetch::Error::Io)
        }
        [flag, url, rest @ ..] if flag == "--runtime-archive" => runtime(url, rest),
        [flag, url] if flag == "--list" => list_members(url).map(|names| {
            for name in names {
                println!("{name}");
            }
        }),
        [url] => pin(url, None),
        [url, members @ ..] if !members.is_empty() => {
            members.iter().try_for_each(|member| pin(url, Some(member)))
        }
        _ => {
            eprintln!(
                "usage: pin URL [MEMBER...] | pin --list URL | pin --runtime DIRECTORY \
                 | pin --runtime-archive URL [--layer URL FOLDER]... [--entry PROGRAM ENTRY]"
            );
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("pin: {err}");
            ExitCode::FAILURE
        }
    }
}

/// Prints the pins of a runtime's archives and of the tree they unpack to.
fn runtime(url: &str, rest: &[String]) -> Result<(), Error> {
    let usage = || Error::Archive("expected --layer URL FOLDER or --entry PROGRAM ENTRY".into());
    let fetch = |url: &str| {
        let bytes = fetch_unverified(&Asset {
            url,
            member: None,
            sha256: "",
        })?;
        println!("{}  {url}", sha256(&bytes));
        Ok::<_, Error>(bytes)
    };
    let bytes = fetch(url)?;
    let mut layers = Vec::new();
    let mut entry = None;
    let mut rest = rest;
    while let [flag, first, second, tail @ ..] = rest {
        match flag.as_str() {
            "--layer" => layers.push((first.as_str(), fetch(first)?, second.as_str())),
            "--entry" => entry = Some((first.as_str(), second.as_str())),
            _ => return Err(usage()),
        }
        rest = tail;
    }
    if !rest.is_empty() {
        return Err(usage());
    }
    let layers: Vec<_> = layers
        .iter()
        .map(|(url, bytes, into)| (*url, bytes.as_slice(), *into))
        .collect();
    let pin = blitz_fetch::runtime_pin(Parts {
        url,
        bytes: &bytes,
        layers: &layers,
        entry,
    })?;
    println!("{pin}  runtime");
    Ok(())
}

fn pin(url: &str, member: Option<&str>) -> Result<(), blitz_fetch::Error> {
    let asset = Asset {
        url,
        member,
        sha256: "",
    };
    let bytes = fetch_unverified(&asset)?;
    println!(
        "{}  {:>9}  {}",
        sha256(&bytes),
        bytes.len(),
        member.unwrap_or(url)
    );
    Ok(())
}
