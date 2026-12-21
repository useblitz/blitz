//! Opt-in release timing workload for the audit.
use blitz_core::{Cell, Frame, Run};
#[test]
#[ignore = "release timing workload"]
fn hover() {
    let run = Run {
        width: 240,
        text: "hello world ".repeat(20),
        ..Run::default()
    };
    let frame = Frame {
        rows: vec![vec![run].into()],
        ..Frame::default()
    };
    measure(|| {
        for i in 0..10000 {
            std::hint::black_box(frame.word_at(Cell::new(i % 240, 0)));
        }
    });
}
fn measure(mut work: impl FnMut()) {
    work();
    let mut samples = Vec::new();
    for _ in 0..101 {
        let start = std::time::Instant::now();
        work();
        samples.push(start.elapsed());
    }
    samples.sort();
    println!(
        "p50 {:?} p95 {:?} p99 {:?}",
        samples[50], samples[95], samples[99]
    );
}
