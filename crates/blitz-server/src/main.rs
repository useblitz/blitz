//! `blitz-server`: started by the first Blitz frontend and gone once no session or frontend
//! remains. It has no window and no console.
#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use blitz_ipc::Endpoint;
use std::{io, process::ExitCode};

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let mut dir = None;
    let mut client = None;
    let mut nonce = None;
    while let Some(arg) = args.next() {
        if arg == "--dir" {
            dir = args.next();
        } else if arg == "--client" {
            client = match args
                .next()
                .and_then(|value| value.to_str().and_then(|value| value.parse().ok()))
            {
                Some(pid) => Some(pid),
                None => {
                    eprintln!("blitz-server: --client needs a process id");
                    return ExitCode::from(2);
                }
            };
        } else if arg == "--nonce" {
            nonce = match args.next().and_then(|value| value.into_string().ok()) {
                Some(value) if !value.is_empty() => Some(value),
                _ => {
                    eprintln!("blitz-server: --nonce needs a value");
                    return ExitCode::from(2);
                }
            };
        } else {
            eprintln!("blitz-server: unknown argument {}", arg.to_string_lossy());
            return ExitCode::from(2);
        }
    }
    if client.is_some() && !cfg!(windows) {
        eprintln!("blitz-server: --client is for elevated servers, which only Windows has");
        return ExitCode::from(2);
    }
    if nonce.is_some() && client.is_none() {
        eprintln!("blitz-server: --nonce is for elevated servers");
        return ExitCode::from(2);
    }
    let endpoint = match dir {
        Some(dir) => Endpoint::new(dir),
        None => match Endpoint::locate() {
            Ok(endpoint) => endpoint,
            Err(err) => {
                eprintln!("blitz-server: {err}");
                return ExitCode::FAILURE;
            }
        },
    };
    let endpoint = match nonce {
        Some(nonce) => endpoint.with_pipe_nonce(&nonce),
        None => endpoint,
    };
    let elevated = client.is_some();
    let _diagnostics = (!elevated).then(|| {
        blitz_diagnostics::start(
            blitz_diagnostics::Role::Server,
            blitz_ipc::protocol::VERSION,
        )
    });
    let mut options = blitz_server::Options::new(endpoint);
    options.client = client;
    match blitz_server::run(options) {
        Ok(()) => ExitCode::SUCCESS,
        // Another server already serves this user; the frontend will reach that one. An
        // elevated server never shares its pipe, so a conflict is a failure, not success.
        Err(err) if err.kind() == io::ErrorKind::AddrInUse && !elevated => ExitCode::SUCCESS,
        Err(err) => {
            blitz_diagnostics::event(blitz_diagnostics::Event::ServerFailed);
            eprintln!("blitz-server: {err}");
            ExitCode::FAILURE
        }
    }
}
