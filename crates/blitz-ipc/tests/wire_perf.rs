//! Opt-in release timing for what one frame costs on the wire:
//! `cargo test --release -p blitz-ipc --test wire_perf -- --ignored --nocapture`
use blitz_core::{Frame, Run, SessionId};
use blitz_ipc::protocol::{self, Reply, Update};
use std::time::{Duration, Instant};

/// A 200 by 50 screen of syntax colored output: ten runs a row, most of them plain.
fn frame() -> Frame {
    let row = |line: usize| {
        (0..10)
            .map(|at| Run {
                col: at * 20,
                width: 20,
                text: format!("{line:>4} let value = {at:>2};"),
                fg: (at % 3 == 0).then_some(0x89b4fa),
                bold: at == 0,
                ..Run::default()
            })
            .collect::<Vec<_>>()
    };
    Frame {
        rows: (0..50).map(|line| row(line).into()).collect(),
        cursor: Some((0, 49)),
        title: "shell".into(),
        ..Frame::default()
    }
}

fn percentiles(mut work: impl FnMut()) -> [Duration; 3] {
    work();
    let mut samples: Vec<_> = (0..501)
        .map(|_| {
            let start = Instant::now();
            work();
            start.elapsed()
        })
        .collect();
    samples.sort();
    [samples[250], samples[475], samples[495]]
}

#[test]
#[ignore = "release timing workload"]
fn a_full_frame() -> std::io::Result<()> {
    let runtime = tokio::runtime::Builder::new_current_thread().build()?;
    let next = frame();
    let mut wire = Vec::new();
    let mut buf = Vec::new();
    let encode = percentiles(|| {
        wire.clear();
        let reply = Reply::Update {
            id: SessionId(1),
            update: Update::between(None, &next),
        };
        runtime
            .block_on(protocol::write_with(&mut wire, &reply, &mut buf))
            .expect("writes");
    });
    let mut read = Vec::new();
    let decode = percentiles(|| {
        let reply = runtime
            .block_on(protocol::read_with::<_, Reply>(
                &mut wire.as_slice(),
                &mut read,
            ))
            .expect("reads");
        std::hint::black_box(reply);
    });
    println!("bytes {}", wire.len());
    println!("encode p50/p95/p99 {encode:?}");
    println!("decode p50/p95/p99 {decode:?}");
    Ok(())
}
