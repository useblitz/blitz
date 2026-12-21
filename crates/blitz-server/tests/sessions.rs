//! The server end to end, through the client a frontend uses.

use async_channel::Receiver;
use blitz_core::{Cell, Frame, Key, Launch, Mods};
use blitz_ipc::{
    Client, Endpoint, Options as ClientOptions,
    protocol::{self, Reply, Request, VERSION},
};
use std::{
    io,
    path::PathBuf,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("blitz-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn serve(endpoint: &Endpoint) -> thread::JoinHandle<io::Result<()>> {
    let mut options = blitz_server::Options::new(endpoint.clone());
    options.idle_grace = Duration::from_millis(200);
    thread::spawn(move || blitz_server::run(options))
}

fn connect(endpoint: &Endpoint) -> (Client, Vec<blitz_ipc::SessionInfo>) {
    let (client, ready) = Client::start(ClientOptions::new(endpoint.clone(), None));
    let sessions = ready
        .recv_blocking()
        .expect("the client reports readiness")
        .expect("the server answers");
    (client, sessions)
}

fn wait_for(frames: &Receiver<Arc<Frame>>, what: impl Fn(&Frame) -> bool) -> Arc<Frame> {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        assert!(Instant::now() < deadline, "timed out waiting for a frame");
        if let Ok(frame) = frames.try_recv() {
            assert_eq!(frame.error, None);
            if what(&frame) {
                return frame;
            }
        }
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_session_outlives_its_frontend_until_closed() {
    #[cfg(windows)]
    let (program, command) = ("cmd.exe", "echo BLITZ_%TERM_PROGRAM%");
    #[cfg(not(windows))]
    let (program, command) = ("/bin/sh", "echo BLITZ_$TERM_PROGRAM");
    let dir = scratch("server-orphans");
    let endpoint = Endpoint::new(&dir);
    let server = serve(&endpoint);

    // The first frontend starts a shell, runs a command and goes away without closing it.
    let (client, sessions) = connect(&endpoint);
    assert!(sessions.is_empty());
    let (session, frames) = client.spawn(Launch::new(program), 80, 24);
    assert!(session.input(command.as_bytes().to_vec()));
    assert!(session.key(Key::Enter, Mods::default()));
    wait_for(&frames, |frame| frame.text().contains("BLITZ_Blitz"));
    let id = session.id();
    drop(session);
    assert!(client.flush(Duration::from_secs(5)));
    drop(client);

    // The next frontend finds the shell and sees its earlier output in the first frame.
    let (client, sessions) = connect(&endpoint);
    assert_eq!(sessions.iter().map(|s| s.id).collect::<Vec<_>>(), [id]);
    assert_eq!(sessions[0].launch, Launch::new(program));
    assert!(!sessions[0].ended);
    let (session, frames) = client.attach(id);
    let frame = wait_for(&frames, |frame| frame.text().contains("BLITZ_Blitz"));
    let rows = frame.view.expect("a shell has a history").total;
    let text = session.text(Cell::default(), Cell::new(79, rows - 1));
    assert!(
        text.recv_blocking()
            .expect("the server reads the history")
            .contains("BLITZ_Blitz")
    );
    assert!(session.resize(100, 30));
    wait_for(&frames, |frame| frame.rows.len() == 30);

    // Closing ends the shell; with no sessions and no frontends the server exits.
    session.close();
    assert!(client.flush(Duration::from_secs(5)));
    drop(client);
    let deadline = Instant::now() + Duration::from_secs(10);
    while !server.is_finished() {
        assert!(
            Instant::now() < deadline,
            "the server did not exit when idle"
        );
        thread::sleep(Duration::from_millis(20));
    }
    assert!(server.join().expect("the server thread").is_ok());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_inline_image_reaches_every_attachment() {
    use base64::Engine as _;
    let dir = scratch("server-images");
    // The server creates its own folder: on Unix it refuses one that others can enter.
    let files = scratch("server-images-files");
    std::fs::create_dir_all(&files).expect("scratch directory");

    // Noise does not compress, so this is a payload of about a megabyte, as a photo would be.
    let mut seed = 0x2545_f491_u32;
    let picture = image::RgbImage::from_fn(600, 400, |_, _| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let [_, r, g, b] = seed.to_be_bytes();
        image::Rgb([r, g, b])
    });
    let mut file = io::Cursor::new(Vec::new());
    picture
        .write_to(&mut file, image::ImageFormat::Png)
        .expect("encode");
    let encoded = base64::engine::general_purpose::STANDARD.encode(file.into_inner());
    let source = files.join("image.vt");
    std::fs::write(
        &source,
        format!("\x1b]1337;File=inline=1;doNotMoveCursor=1:{encoded}\x07"),
    )
    .expect("write the sequence");

    let endpoint = Endpoint::new(&dir);
    let server = serve(&endpoint);
    let (client, _) = connect(&endpoint);
    #[cfg(windows)]
    let launch = {
        let mut launch = Launch::new("cmd.exe");
        let show = format!("type {}", source.display());
        launch.args = vec!["/Q".into(), "/K".into(), show];
        launch
    };
    #[cfg(not(windows))]
    let launch = {
        let mut launch = Launch::new("/bin/sh");
        let show = format!("cat '{}'; exec sleep 60", source.display());
        launch.args = vec!["-c".into(), show];
        launch
    };
    let (session, frames) = client.spawn(launch, 80, 24);

    let pixels = image::DynamicImage::ImageRgb8(picture).into_rgba8();
    let shows_it = |frame: &Frame| {
        frame.images.iter().any(|placed| {
            placed
                .data
                .as_ref()
                .is_some_and(|data| data.rgba == *pixels.as_raw())
        })
    };
    wait_for(&frames, shows_it);

    // Later frames reuse the pixels, a cell size report alone leaves the image in place, and
    // a new attachment is sent the pixels again.
    let id = session.id();
    assert!(session.resize_with_cell(80, 24, (10, 20)));
    assert!(session.input(b"MARK".to_vec()));
    wait_for(&frames, |frame| {
        frame.text().contains("MARK") && shows_it(frame)
    });
    drop(session);
    let (session, frames) = client.attach(id);
    wait_for(&frames, shows_it);

    session.close();
    assert!(client.flush(Duration::from_secs(5)));
    drop(client);
    let deadline = Instant::now() + Duration::from_secs(10);
    while !server.is_finished() {
        assert!(Instant::now() < deadline, "the server did not exit");
        thread::sleep(Duration::from_millis(20));
    }
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&files);
}
#[test]
fn exported_history_restores_into_a_new_shell() {
    #[cfg(windows)]
    let (program, command) = ("cmd.exe", "echo BLITZ_%TERM_PROGRAM%");
    #[cfg(not(windows))]
    let (program, command) = ("/bin/sh", "echo BLITZ_$TERM_PROGRAM");
    let dir = scratch("server-restore");
    let endpoint = Endpoint::new(&dir);
    let server = serve(&endpoint);
    let (client, _) = connect(&endpoint);
    let (session, frames) = client.spawn(Launch::new(program), 80, 24);
    assert!(session.input(command.as_bytes().to_vec()));
    assert!(session.key(Key::Enter, Mods::default()));
    wait_for(&frames, |frame| frame.text().contains("BLITZ_Blitz"));
    let history = session
        .export()
        .recv_blocking()
        .expect("the server answers an export");
    assert!(history.text.contains("BLITZ_Blitz"));
    session.close();

    // The new shell starts on a clear screen, with the old output in its scrollback.
    let (restored, _frames) = client.restore(Launch::new(program), (80, 24), Some(history.text));
    let again = restored
        .export()
        .recv_blocking()
        .expect("the restored session exports");
    assert!(again.text.contains("BLITZ_Blitz"));
    restored.close();
    assert!(client.flush(Duration::from_secs(5)));
    drop(client);
    let deadline = Instant::now() + Duration::from_secs(10);
    while !server.is_finished() {
        assert!(Instant::now() < deadline, "the server did not exit");
        thread::sleep(Duration::from_millis(20));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn strangers_and_other_versions_are_turned_away() -> io::Result<()> {
    let dir = scratch("server-auth");
    let endpoint = Endpoint::new(&dir);
    let server = serve(&endpoint);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        // Wait for the server to bind and issue its token.
        let deadline = Instant::now() + Duration::from_secs(10);
        let token = loop {
            if let Ok(token) = std::fs::read_to_string(dir.join("token"))
                && endpoint.connect().await.is_ok()
            {
                break token;
            }
            assert!(Instant::now() < deadline, "the server did not start");
            tokio::time::sleep(Duration::from_millis(20)).await;
        };

        let mut stranger = endpoint.connect().await?;
        protocol::write(
            &mut stranger,
            &Request::Hello {
                version: VERSION,
                token: "0".repeat(64),
            },
        )
        .await?;
        let answer = protocol::read::<_, Reply>(&mut stranger).await;
        assert!(answer.is_err(), "a wrong token must get no answer");

        let mut future = endpoint.connect().await?;
        protocol::write(
            &mut future,
            &Request::Hello {
                version: VERSION + 1,
                token: token.clone(),
            },
        )
        .await?;
        let answer = protocol::read::<_, Reply>(&mut future).await?;
        assert!(matches!(answer, Reply::Refused { .. }));

        let mut friend = endpoint.connect().await?;
        protocol::write(
            &mut friend,
            &Request::Hello {
                version: VERSION,
                token,
            },
        )
        .await?;
        let answer = protocol::read::<_, Reply>(&mut friend).await?;
        assert_eq!(answer, Reply::Welcome { version: VERSION });
        protocol::write(&mut friend, &Request::List).await?;
        let answer = protocol::read::<_, Reply>(&mut friend).await?;
        assert_eq!(answer, Reply::Sessions(Vec::new()));
        io::Result::Ok(())
    })?;
    drop(runtime);
    let deadline = Instant::now() + Duration::from_secs(10);
    while !server.is_finished() {
        assert!(
            Instant::now() < deadline,
            "the server did not exit when idle"
        );
        thread::sleep(Duration::from_millis(20));
    }
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn open_command_runs_in_a_shell_session() -> io::Result<()> {
    let dir = scratch("server-open");
    let bin = dir.join("bin");
    blitz_plugins::open_command::install_shims(&bin)?;
    let endpoint = Endpoint::new(dir.join("server"));
    let server = serve(&endpoint);

    let (client, _) = connect(&endpoint);
    #[cfg(windows)]
    let mut launch = Launch::new("cmd.exe");
    #[cfg(not(windows))]
    let mut launch = Launch::new("/bin/sh");
    #[cfg(target_os = "macos")]
    let bin_arg = None;
    #[cfg(not(target_os = "macos"))]
    let bin_arg = Some(bin.as_path());
    blitz_plugins::open_command::apply(&mut launch, bin_arg);

    let (session, frames) = client.spawn(launch, 100, 24);
    assert!(session.input(b"open blitz-missing-target.txt".to_vec()));
    assert!(session.key(Key::Enter, Mods::default()));
    wait_for(&frames, |frame| {
        let text = frame.text();
        text.contains("No such file") || text.contains("does not exist")
    });

    session.close();
    assert!(client.flush(Duration::from_secs(5)));
    drop(client);
    let deadline = Instant::now() + Duration::from_secs(10);
    while !server.is_finished() {
        assert!(
            Instant::now() < deadline,
            "the server did not exit when idle"
        );
        thread::sleep(Duration::from_millis(20));
    }
    assert!(server.join().expect("the server thread").is_ok());
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[cfg(windows)]
#[test]
fn open_command_runs_in_powershell_and_nushell_when_cached() -> io::Result<()> {
    let dir = scratch("server-open-shells");
    let bin = dir.join("bin");
    blitz_plugins::open_command::install_shims(&bin)?;
    let endpoint = Endpoint::new(dir.join("server"));
    let server = serve(&endpoint);
    let (client, _) = connect(&endpoint);

    // Windows PowerShell
    let mut ps = Launch::new("powershell.exe");
    ps.args = vec!["-NoLogo".into(), "-NoProfile".into()];
    blitz_plugins::open_command::apply(&mut ps, Some(&bin));
    let (session, frames) = client.spawn(ps, 100, 24);
    assert!(session.input(b"open blitz-missing-ps.txt".to_vec()));
    assert!(session.key(Key::Enter, Mods::default()));
    wait_for(&frames, |frame| frame.text().contains("No such file"));
    session.close();

    // Cached managed Nushell, if present in the local Blitz data dir
    if let Some(nu) = blitz_plugins::Catalog::bundled()
        .shells
        .into_iter()
        .find(|shell| shell.id == "nu")
        && nu.launch.program.is_file()
    {
        let mut nu_launch = nu.launch;
        blitz_plugins::open_command::apply(&mut nu_launch, Some(&bin));
        let (session, frames) = client.spawn(nu_launch, 100, 24);
        assert!(session.input(b"open blitz-missing-nu.txt".to_vec()));
        assert!(session.key(Key::Enter, Mods::default()));
        wait_for(&frames, |frame| frame.text().contains("No such file"));
        session.close();
    }

    assert!(client.flush(Duration::from_secs(5)));
    drop(client);
    let deadline = Instant::now() + Duration::from_secs(10);
    while !server.is_finished() {
        assert!(
            Instant::now() < deadline,
            "the server did not exit when idle"
        );
        thread::sleep(Duration::from_millis(20));
    }
    assert!(server.join().expect("the server thread").is_ok());
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[cfg(windows)]
#[test]
fn an_elevated_server_serves_only_its_frontend_and_leaves_with_it() {
    let dir = scratch("server-elevated");
    let endpoint = Endpoint::new(&dir);
    let mut options = blitz_server::Options::new(endpoint.clone());
    // Without the single-frontend rule this server would linger for its idle grace.
    options.idle_grace = Duration::from_secs(30);
    options.client = Some(std::process::id());
    let server = thread::spawn(move || blitz_server::run(options));
    let (client, sessions) = connect(&endpoint);
    assert!(sessions.is_empty());
    drop(client);
    let deadline = Instant::now() + Duration::from_secs(10);
    while !server.is_finished() {
        assert!(
            Instant::now() < deadline,
            "the server stayed after its one frontend left"
        );
        thread::sleep(Duration::from_millis(20));
    }
    assert!(server.join().expect("the server thread").is_ok());
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(windows)]
#[test]
fn an_elevated_server_refuses_another_process() -> io::Result<()> {
    let dir = scratch("server-stranger");
    let endpoint = Endpoint::new(&dir);
    // This process is not process 1, so the server refuses every connection from it.
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_blitz-server"))
        .arg("--dir")
        .arg(&dir)
        .arg("--client")
        .arg("1")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()?;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let mut options = ClientOptions::new(endpoint.clone(), None);
        options.timeout = Duration::from_millis(300);
        let (client, ready) = Client::start(options);
        let outcome = ready.recv_blocking();
        drop(client);
        match outcome {
            Ok(Ok(_)) => panic!("the elevated server admitted another process"),
            Ok(Err(reason)) if reason.starts_with("Could not reach the session server") => {
                break;
            }
            _ => {}
        }
        assert!(Instant::now() < deadline, "the server never answered");
        thread::sleep(Duration::from_millis(50));
    }
    child.kill()?;
    let _ = child.wait();
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn server_diagnostics_trace_progress_without_shell_content() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let endpoint = Endpoint::new(dir.path().join("private-server-path"));
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_blitz-server"))
        .arg("--dir")
        .arg(endpoint.dir())
        .env("BLITZ_DATA_DIR", dir.path())
        .env("BLITZ_LOG", "activity")
        .spawn()?;
    let (client, _) = connect(&endpoint);
    #[cfg(windows)]
    let (program, command) = ("cmd.exe", "echo SensitiveInput_%TERM_PROGRAM%");
    #[cfg(not(windows))]
    let (program, command) = ("/bin/sh", "echo SensitiveInput_$TERM_PROGRAM");
    let mut launch = Launch::new(program);
    launch
        .env
        .push(("PRIVATE_SAMPLE".into(), "SensitiveValue".into()));
    let (session, frames) = client.spawn(launch, 80, 24);
    assert!(session.input(command.as_bytes().to_vec()));
    assert!(session.key(Key::Enter, Mods::default()));
    wait_for(&frames, |f| f.text().contains("SensitiveInput_Blitz"));
    let path = std::fs::read_dir(dir.path().join("logs"))?
        .next()
        .expect("server log")?
        .path();
    let live = std::fs::read_to_string(&path);
    session.close();
    assert!(client.flush(Duration::from_secs(5)));
    drop(client);
    let deadline = Instant::now() + Duration::from_secs(10);
    while child.try_wait()?.is_none() {
        if Instant::now() > deadline {
            child.kill()?;
            child.wait()?;
            panic!("server remained running");
        }
        thread::sleep(Duration::from_millis(20));
    }
    assert!(live?.contains("started"));
    let log = std::fs::read_to_string(path)?;
    for marker in [
        "shell_started",
        "input_accepted",
        "pty_written",
        "pty_read",
        "frame_sent",
        "stopped",
    ] {
        assert!(log.contains(marker), "missing {marker}");
    }
    for marker in [
        "SensitiveInput",
        "TERM_PROGRAM",
        "SensitiveValue",
        "PRIVATE_SAMPLE",
        "private-server-path",
        program,
    ] {
        assert!(!log.contains(marker), "unexpected content");
    }
    Ok(())
}

#[test]
fn client_event_backlog_is_bounded_without_blocking_input() -> io::Result<()> {
    let dir = scratch("client-backlog");
    let endpoint = Endpoint::new(&dir);
    let (bound, listening) = std::sync::mpsc::channel();
    let (release, wait) = std::sync::mpsc::channel();
    let server_endpoint = endpoint.clone();
    let server = thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        runtime.block_on(async move {
            let mut listener = server_endpoint.bind()?;
            let _ = bound.send(());
            let (mut stream, _) = listener.accept().await?;
            let hello = protocol::read::<_, Request>(&mut stream).await?;
            assert!(matches!(hello, Request::Hello { .. }));
            protocol::write(&mut stream, &Reply::Welcome { version: VERSION }).await?;
            assert!(matches!(
                protocol::read::<_, Request>(&mut stream).await?,
                Request::List
            ));
            protocol::write(&mut stream, &Reply::Sessions(Vec::new())).await?;
            let _ = wait.recv();
            drop(stream);
            io::Result::Ok(())
        })
    });

    listening.recv().expect("the fake server binds");
    let (client, ready) = Client::start(ClientOptions::new(endpoint.clone(), None));
    let sessions = ready
        .recv_blocking()
        .expect("the client reports readiness")
        .expect("the fake server answers");
    assert!(sessions.is_empty());
    let (session, _frames) = client.spawn(Launch::new("ignored"), 80, 24);
    let payload = vec![b'x'; 64 << 10];
    let started = Instant::now();
    let mut accepted = 0;
    let mut rejected = false;
    for _ in 0..2048 {
        if session.input(payload.clone()) {
            accepted += 1;
        } else {
            rejected = true;
            break;
        }
    }
    assert!(rejected, "the client must bound its event backlog");
    assert!(accepted > 0);
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "input must return without waiting on the server"
    );
    let _ = release.send(());
    drop(session);
    drop(client);
    let result = server.join().expect("the fake server thread");
    let _ = std::fs::remove_dir_all(&dir);
    result
}

#[test]
fn queued_exports_and_texts_do_not_hold_up_input() {
    let dir = scratch("server-slow-replies");
    let endpoint = Endpoint::new(&dir);
    let server = serve(&endpoint);
    let (client, _) = connect(&endpoint);
    #[cfg(windows)]
    let (program, command, second) = ("cmd.exe", "echo BLITZ_%TERM_PROGRAM%", "echo BLITZ_SECOND");
    #[cfg(not(windows))]
    let (program, command, second) = ("/bin/sh", "echo BLITZ_$TERM_PROGRAM", "echo BLITZ_SECOND");
    let (session, frames) = client.spawn(Launch::new(program), 80, 24);
    assert!(session.input(command.as_bytes().to_vec()));
    assert!(session.key(Key::Enter, Mods::default()));
    let frame = wait_for(&frames, |frame| frame.text().contains("BLITZ_Blitz"));
    let rows = frame.view.expect("a shell has a history").total;
    let end = Cell::new(79, rows - 1);

    let exports: Vec<_> = (0..16).map(|_| session.export()).collect();
    let texts: Vec<_> = (0..16)
        .map(|_| session.text(Cell::default(), end))
        .collect();
    assert!(session.input(second.as_bytes().to_vec()));
    assert!(session.key(Key::Enter, Mods::default()));
    wait_for(&frames, |frame| frame.text().contains("BLITZ_SECOND"));
    for export in exports {
        let history = export
            .recv_blocking()
            .expect("every queued export is answered");
        assert!(history.text.contains("BLITZ_Blitz"));
    }
    for text in texts {
        let text = text.recv_blocking().expect("every queued text is answered");
        assert!(text.contains("BLITZ_Blitz"));
    }

    session.close();
    assert!(client.flush(Duration::from_secs(5)));
    drop(client);
    let deadline = Instant::now() + Duration::from_secs(10);
    while !server.is_finished() {
        assert!(Instant::now() < deadline, "the server did not exit");
        thread::sleep(Duration::from_millis(20));
    }
    let _ = std::fs::remove_dir_all(&dir);
}
