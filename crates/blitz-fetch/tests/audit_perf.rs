//! Opt-in release timing workload for the audit.
use blitz_fetch::{Asset, Member, Runtime, install_executable, runtime_sha256, sha256};
#[test]
#[ignore = "release timing workload"]
fn warm_runtime() -> std::io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let staging = tmp.path().join("stage");
    std::fs::create_dir(&staging)?;
    let bytes = vec![42u8; 8 << 20];
    std::fs::write(staging.join("shell.exe"), &bytes)?;
    std::fs::write(staging.join("lib.dll"), &bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(
            staging.join("shell.exe"),
            std::fs::Permissions::from_mode(0o755),
        )?;
    }
    let pin = runtime_sha256(&staging)?;
    let exe = sha256(&bytes);
    let root = tmp.path().join(&pin);
    std::fs::rename(staging, &root)?;
    measure(|| {
        install_executable(
            &root.join("shell.exe"),
            Asset {
                url: "invalid",
                member: None,
                sha256: &exe,
            },
            Some(Member {
                path: "shell.exe",
                sha256: &exe,
            }),
            Some(Runtime {
                pin: &pin,
                layers: &[],
                entry: None,
            }),
        )
        .expect("warm cache")
    });
    Ok(())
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
