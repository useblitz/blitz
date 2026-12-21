//! Opt-in release timing for a flood of output through the server to one frontend:
//! `cargo test --release -p blitz-server --test output_perf -- --ignored --nocapture`
use blitz_core::Launch;
use blitz_ipc::{Client, Endpoint, Options};
use std::{fmt::Write as _, path::PathBuf, thread, time::Instant};

const LINES: usize = 100_000;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("blitz-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[test]
#[ignore = "release timing workload"]
fn a_flood_of_colored_lines() {
    let files = scratch("perf-output-files");
    std::fs::create_dir_all(&files).expect("scratch directory");
    let mut text = String::new();
    for line in 0..LINES {
        let _ = write!(
            text,
            "\x1b[32m{line:>8}\x1b[0m  \x1b[1mstatus\x1b[0m compiling \x1b[34mcrates/blitz\x1b[0m done\r\n"
        );
    }
    text.push_str("BLITZ_DONE\r\n");
    let source = files.join("flood.vt");
    std::fs::write(&source, text).expect("write the output");

    let dir = scratch("perf-output");
    let endpoint = Endpoint::new(&dir);
    let server = {
        let options = blitz_server::Options::new(endpoint.clone());
        thread::spawn(move || blitz_server::run(options))
    };
    let (client, ready) = Client::start(Options::new(endpoint, None));
    ready
        .recv_blocking()
        .expect("the client reports readiness")
        .expect("the server answers");
    #[cfg(windows)]
    let launch = {
        let mut launch = Launch::new("cmd.exe");
        launch.args = vec![
            "/Q".into(),
            "/K".into(),
            format!("type {}", source.display()),
        ];
        launch
    };
    #[cfg(not(windows))]
    let launch = {
        let mut launch = Launch::new("/bin/sh");
        let show = format!("cat '{}'; exec sleep 60", source.display());
        launch.args = vec!["-c".into(), show];
        launch
    };

    let start = Instant::now();
    let (session, frames) = client.spawn(launch, 200, 50);
    let mut count = 0;
    loop {
        let frame = frames.recv_blocking().expect("a frame");
        assert_eq!(frame.error, None);
        count += 1;
        if frame.text().contains("BLITZ_DONE") {
            break;
        }
    }
    println!(
        "{LINES} lines in {:?}, {count} frames delivered",
        start.elapsed()
    );
    session.close();
    client.flush(std::time::Duration::from_secs(5));
    drop(client);
    let _ = server.join();
    let _ = std::fs::remove_dir_all(&files);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A key typed at an idle prompt must show without waiting for a frame interval.
#[test]
#[ignore = "release timing workload"]
fn a_keystroke_echoes() {
    let dir = scratch("perf-echo");
    let endpoint = Endpoint::new(&dir);
    let server = {
        let options = blitz_server::Options::new(endpoint.clone());
        thread::spawn(move || blitz_server::run(options))
    };
    let (client, ready) = Client::start(Options::new(endpoint, None));
    ready
        .recv_blocking()
        .expect("the client reports readiness")
        .expect("the server answers");
    let shell = if cfg!(windows) { "cmd.exe" } else { "/bin/sh" };
    let (session, frames) = client.spawn(Launch::new(shell), 200, 50);
    // Let the shell print its prompt and go quiet.
    thread::sleep(std::time::Duration::from_secs(2));
    while frames.try_recv().is_ok() {}
    let mut typed = String::new();
    let mut samples: Vec<_> = (0..60)
        .map(|_| {
            thread::sleep(std::time::Duration::from_millis(50));
            typed.push('q');
            let start = Instant::now();
            assert!(session.input(b"q".to_vec()));
            while !frames
                .recv_blocking()
                .expect("a frame")
                .text()
                .contains(&typed)
            {}
            start.elapsed()
        })
        .collect();
    samples.sort();
    println!(
        "echo p50 {:?} p95 {:?} p99 {:?}",
        samples[30], samples[57], samples[59]
    );
    session.close();
    client.flush(std::time::Duration::from_secs(5));
    drop(client);
    let _ = server.join();
    let _ = std::fs::remove_dir_all(&dir);
}
