//! Prints the pins for a plugin manifest.
//!
//! `cargo run -p blitz-fetch --example pin -- URL` downloads a file and prints its SHA-256.
//! `cargo run -p blitz-fetch --example pin -- URL MEMBER...` does the same for zip members,
//! and `--list URL` prints a zip's member names. Only the archive's index and the named members
//! are downloaded.
//! Use `--runtime DIRECTORY` to hash an unpacked, verified portable runtime, or
//! `--runtime-archive URL` to print an archive's pin and the pin of the runtime it unpacks to.

use blitz_fetch::{Asset, fetch_unverified, list_members, sha256};
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.as_slice() {
        [flag, dir] if flag == "--runtime" => {
            blitz_fetch::runtime_sha256(std::path::Path::new(dir))
                .map(|pin| println!("{pin}"))
                .map_err(blitz_fetch::Error::Io)
        }
        [flag, url] if flag == "--runtime-archive" => fetch_unverified(&Asset {
            url,
            member: None,
            sha256: "",
        })
        .and_then(|bytes| {
            println!("{}  archive", sha256(&bytes));
            blitz_fetch::runtime_pin(url, &bytes)
        })
        .map(|pin| println!("{pin}  runtime")),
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
                 | pin --runtime-archive URL"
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
