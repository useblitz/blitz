//! Updates of Blitz itself: checked and downloaded in the background, applied on restart.
//!
//! Every release publishes `release.json` beside its archives. It names the version, the
//! session protocol the release speaks and, per platform, an archive with its SHA-256 and size.
//! The archive comes through `blitz-fetch` like the built-in model: streamed to the download
//! store, resumed after an interruption and verified before its programs are unpacked beside
//! the installed ones. Nothing is replaced until the user chooses to restart.
//!
//! A release that speaks the same protocol keeps shells running across the restart, since the
//! running session server stays compatible and the new one takes over once it ends. A protocol
//! change ends the shells first, as closing the window does, so their folders and output come
//! back after the restart.
//!
//! Installs that a package manager owns (Scoop, Chocolatey, WinGet, Homebrew, Nix, Cargo and the
//! system's own folders) and development builds never update themselves.

use crate::Blitz;
use blitz_fetch::{LargeFile, Store, release::Staged};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

/// The newest release's manifest. GitHub redirects it to the latest release's asset.
const MANIFEST: &str = "https://github.com/useblitz/blitz/releases/latest/download/release.json";
/// Archives must come from this project's releases.
const RELEASES: &str = "https://github.com/useblitz/blitz/releases/download/";
/// The download store keeps update archives under this name, like a plugin's files.
const STORE: &str = "blitz";
/// Leaves startup alone before the first check.
const FIRST_CHECK: Duration = Duration::from_secs(30);
/// How often a long-running Blitz looks again.
const INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);
/// How often the service looks at its schedule and the setting.
pub(crate) const POLL: Duration = Duration::from_secs(5);
/// The running release's version.
pub(crate) const CURRENT: &str = env!("CARGO_PKG_VERSION");
/// The changelog shipped with this build, so the Updates page works offline.
const CHANGELOG: &str = include_str!("../../../CHANGELOG.md");

/// The programs a release replaces, by file name. On Windows these include the console host
/// the server runs shells in.
fn programs() -> Vec<String> {
    let suffix = std::env::consts::EXE_SUFFIX;
    let mut programs = vec![format!("blitz-server{suffix}"), format!("blitz{suffix}")];
    if cfg!(windows) {
        programs.extend(["conpty.dll".into(), "OpenConsole.exe".into()]);
    }
    programs
}

/// This platform's key in a manifest, such as `windows-x86_64`.
fn platform() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

/// One release, as `release.json` describes it.
#[derive(Clone, Debug, Deserialize, PartialEq)]
struct Manifest {
    version: String,
    /// The session protocol its server speaks.
    protocol: u32,
    /// Archives by platform.
    assets: BTreeMap<String, Asset>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
struct Asset {
    url: String,
    sha256: String,
    size: u64,
}

impl Manifest {
    /// The archive to install, if this release is newer and offers one for this platform.
    fn newer_asset(&self, current: &str) -> Option<&Asset> {
        if !newer(&self.version, current) {
            return None;
        }
        let (major, minor, patch) = version(&self.version)?;
        if self.version != format!("{major}.{minor}.{patch}") {
            return None;
        }
        let platform = platform();
        let extension = match platform.as_str() {
            "windows-x86_64" => "zip",
            "macos-aarch64" | "linux-x86_64" => "tar.gz",
            _ => return None,
        };
        let expected = format!(
            "{RELEASES}v{}/blitz-{}-{platform}.{extension}",
            self.version, self.version
        );
        let asset = self.assets.get(&platform)?;
        let pinned = asset.sha256.len() == 64
            && asset
                .sha256
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        (asset.url == expected && pinned && asset.size > 0).then_some(asset)
    }
}

/// `MAJOR.MINOR.PATCH`, without a pre-release or build part. Pre-releases are not offered.
fn version(text: &str) -> Option<(u64, u64, u64)> {
    let mut parts = text.trim().trim_start_matches('v').split('.');
    let mut next = || parts.next()?.parse().ok();
    let version = (next()?, next()?, next()?);
    parts.next().is_none().then_some(version)
}

/// Whether `candidate` is a later stable version than `current`.
fn newer(candidate: &str, current: &str) -> bool {
    matches!((version(candidate), version(current)), (Some(a), Some(b)) if a > b)
}

/// Whether something other than Blitz keeps this install up to date, judged by its folder.
fn managed(install: &Path) -> bool {
    let path = install.to_string_lossy().replace('\\', "/").to_lowercase();
    let owned = [
        "/scoop/",
        "/chocolatey/",
        "/microsoft/winget/",
        "/cellar/",
        "/homebrew/",
        "/nix/store/",
        "/.cargo/bin",
        "/snap/",
        "/flatpak/",
        "/target/",
    ];
    owned.iter().any(|part| path.contains(part)) || path.starts_with("/usr/")
}

/// Where the update stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Phase {
    /// Nothing to show: not checked yet, or updates are off.
    Idle,
    /// A release manifest is being read, before any download starts.
    Checking,
    /// The last check found no newer release.
    UpToDate,
    /// The last check could not finish, with the reason from the fetch layer.
    Failed(String),
    /// A newer release downloads, in bytes of its archive.
    Downloading {
        version: String,
        done: u64,
        total: u64,
    },
    /// The new programs are unpacked and replace the old ones on restart.
    Ready { version: String, keeps_shells: bool },
}

/// One version's notes from the changelog: its heading and, per section, its entries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ReleaseNote {
    pub heading: String,
    pub sections: Vec<(String, Vec<String>)>,
}

/// The embedded changelog, parsed once.
pub(crate) fn changelog() -> &'static [ReleaseNote] {
    static NOTES: std::sync::OnceLock<Vec<ReleaseNote>> = std::sync::OnceLock::new();
    NOTES.get_or_init(|| parse_changelog(CHANGELOG))
}

/// Reads Keep a Changelog headings and bullets into plain display text. Wrapped bullet
/// lines (indented in the file) join the entry they continue; prose outside lists is
/// left out, as the page has no room for the changelog's introduction.
fn parse_changelog(text: &str) -> Vec<ReleaseNote> {
    let mut releases: Vec<ReleaseNote> = Vec::new();
    for line in text.lines() {
        if let Some(heading) = line.strip_prefix("## ") {
            let heading = heading.replace(['[', ']'], "");
            releases.push(ReleaseNote {
                heading: heading.trim().to_owned(),
                sections: Vec::new(),
            });
        } else if let Some(section) = line.strip_prefix("### ") {
            if let Some(release) = releases.last_mut() {
                release
                    .sections
                    .push((section.trim().to_owned(), Vec::new()));
            }
        } else if let Some(entry) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
            if let Some((_, entries)) = releases
                .last_mut()
                .and_then(|release| release.sections.last_mut())
            {
                entries.push(plain(entry));
            }
        } else if line.starts_with(|c: char| c.is_whitespace())
            && !line.trim().is_empty()
            && let Some((_, entries)) = releases
                .last_mut()
                .and_then(|release| release.sections.last_mut())
            && let Some(entry) = entries.last_mut()
        {
            entry.push(' ');
            entry.push_str(&plain(line.trim()));
        }
    }
    releases.retain(|release| !release.sections.is_empty());
    releases
}

/// Markdown emphasis, code spans and links as the plain words they carry.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('[') {
        let Some(mid) = rest[start..].find("](") else {
            break;
        };
        let Some(end) = rest[start + mid..].find(')') else {
            break;
        };
        out.push_str(&rest[..start]);
        out.push_str(&rest[start + 1..start + mid]);
        rest = &rest[start + mid + end + 1..];
    }
    out.push_str(rest);
    out.replace("**", "").replace('`', "")
}

#[derive(Default)]
struct State {
    phase: Option<Phase>,
    staged: Option<Staged>,
    /// The verified archive's name in the download store, removed once installed.
    archive: Option<String>,
    /// Why the last attempt to install the ready update failed.
    error: Option<String>,
    busy: bool,
    checked: Option<Instant>,
}

/// The process-wide update service. Cloning shares it.
#[derive(Clone)]
pub(crate) struct Updater {
    /// The folder of the running programs, unless this install must not update itself.
    install: Option<PathBuf>,
    started: Instant,
    state: Arc<Mutex<State>>,
}

impl gpui::Global for Updater {}

impl Updater {
    /// The service for this install. Leftovers of an earlier update are removed first.
    pub fn new() -> Self {
        // A link such as ~/.local/bin/blitz leads to the real install. Windows paths stay as
        // they are, since resolving them yields extended-length paths.
        let install = std::env::current_exe()
            .ok()
            .map(|exe| {
                if cfg!(windows) {
                    exe
                } else {
                    exe.canonicalize().unwrap_or(exe)
                }
            })
            .and_then(|exe| exe.parent().map(Path::to_path_buf))
            .filter(|dir| !cfg!(debug_assertions) && !managed(dir));
        if let Some(dir) = &install {
            let programs = programs();
            let names: Vec<&str> = programs.iter().map(String::as_str).collect();
            blitz_fetch::release::clean(dir, &names);
        }
        Self {
            install,
            started: Instant::now(),
            state: Arc::default(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        // A panic while holding the lock leaves plain data behind, still safe to use.
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn phase(&self) -> Phase {
        self.lock().phase.clone().unwrap_or(Phase::Idle)
    }

    /// Why the ready update could not be installed, after a failed attempt.
    pub fn error(&self) -> Option<String> {
        self.lock().error.clone()
    }

    /// The version and bytes so far, while an update downloads.
    pub fn downloading(&self) -> Option<(String, u64, u64)> {
        match self.phase() {
            Phase::Downloading {
                version,
                done,
                total,
            } => Some((version, done, total)),
            _ => None,
        }
    }

    /// Whether this copy may update itself: release installs rather than package-manager
    /// owned folders and development builds.
    pub fn self_updates(&self) -> bool {
        self.install.is_some()
    }

    /// Starts a check now, ahead of the schedule and whatever `ui.auto_update` says: asking
    /// is not the background service. Returns whether one started. Copies that a package
    /// manager owns, a check already running and a ready update all refuse, so asking twice
    /// never downloads twice.
    pub fn check_now(&self) -> bool {
        let Some(install) = self.install.clone() else {
            return false;
        };
        self.start(&install)
    }

    fn start(&self, install: &Path) -> bool {
        {
            let mut state = self.lock();
            if state.busy || state.staged.is_some() {
                return false;
            }
            state.busy = true;
            state.checked = Some(Instant::now());
            state.phase = Some(Phase::Checking);
        }
        let this = self.clone();
        let install = install.to_path_buf();
        let spawned = std::thread::Builder::new()
            .name("blitz-update".into())
            .spawn(move || {
                let result = this.prepare(&install);
                let mut state = this.lock();
                state.busy = false;
                match result {
                    Ok(Some((staged, archive, phase))) => {
                        state.staged = Some(staged);
                        state.archive = Some(archive);
                        state.phase = Some(phase);
                    }
                    Ok(None) => state.phase = Some(Phase::UpToDate),
                    Err(error) => {
                        // The schedule retries a failed automatic check at the next
                        // interval; the Updates page shows the reason meanwhile.
                        eprintln!("blitz: the update could not be prepared: {error}");
                        state.phase = Some(Phase::Failed(error));
                    }
                }
            });
        if spawned.is_err() {
            let mut state = self.lock();
            state.busy = false;
            state.phase = Some(Phase::Failed("the check could not start".into()));
        }
        true
    }

    /// Starts a check when one is due and returns whether it did.
    pub fn tick(&self, enabled: bool) -> bool {
        let Some(install) = self.install.clone() else {
            return false;
        };
        let due = {
            let state = self.lock();
            enabled
                && !state.busy
                && state.staged.is_none()
                && self.started.elapsed() >= FIRST_CHECK
                && state.checked.is_none_or(|at| at.elapsed() >= INTERVAL)
        };
        due && self.start(&install)
    }

    /// Blocks: reads the manifest and, for a newer release, downloads and unpacks it. Returns
    /// the unpacked programs, the archive's name in the store and the new phase.
    fn prepare(&self, install: &Path) -> Result<Option<(Staged, String, Phase)>, String> {
        let bytes = blitz_fetch::release::fetch_manifest(MANIFEST).map_err(|e| e.to_string())?;
        let manifest: Manifest = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        let Some(asset) = manifest.newer_asset(env!("CARGO_PKG_VERSION")) else {
            return Ok(None);
        };
        let version = manifest.version.clone();
        self.lock().phase = Some(Phase::Downloading {
            version: version.clone(),
            done: 0,
            total: asset.size,
        });
        let store = Store::locate().ok_or("there is no data folder")?;
        let name = asset.url.rsplit('/').next().unwrap_or("blitz-update");
        let file = LargeFile {
            url: &asset.url,
            sha256: &asset.sha256,
            size: asset.size,
        };
        let shown = std::cell::Cell::new(0);
        let archive = store
            .fetch_large(STORE, name, &file, &|done, total| {
                if done == total || done >= shown.get() + (1 << 20) {
                    shown.set(done);
                    self.lock().phase = Some(Phase::Downloading {
                        version: version.clone(),
                        done,
                        total,
                    });
                }
            })
            .map_err(|e| e.to_string())?;
        let programs = programs();
        let names: Vec<&str> = programs.iter().map(String::as_str).collect();
        let staged = Staged::unpack(
            &archive,
            &asset.url,
            install,
            &names,
            asset.size,
            &asset.sha256,
        )
        .map_err(|e| e.to_string())?;
        let keeps_shells = manifest.protocol == blitz_ipc::protocol::VERSION;
        let phase = Phase::Ready {
            version,
            keeps_shells,
        };
        Ok(Some((staged, name.to_owned(), phase)))
    }

    /// Swaps the new programs in, returning the path to restart with. The archive stays in the
    /// store until then, so a Blitz restarted another way unpacks it again without a download.
    fn apply(&self) -> Result<PathBuf, String> {
        let install = self
            .install
            .as_ref()
            .ok_or("updates are off for this install")?;
        let mut state = self.lock();
        let staged = state.staged.take().ok_or("no update is ready")?;
        if let Err(error) = staged.apply() {
            state.staged = Some(staged);
            state.error = Some(error.to_string());
            return Err(error.to_string());
        }
        state.phase = None;
        state.error = None;
        if let (Some(store), Some(archive)) = (Store::locate(), state.archive.take()) {
            store.remove(STORE, &archive);
        }
        Ok(install.join(format!("blitz{}", std::env::consts::EXE_SUFFIX)))
    }
}

/// Watches for updates while Blitz runs. The setting is read from the first window, since all
/// windows share one settings file.
pub(crate) fn watch(cx: &mut gpui::App) {
    cx.spawn(async move |cx| {
        let mut last = Phase::Idle;
        loop {
            cx.background_executor().timer(POLL).await;
            cx.update(|cx| {
                let enabled = cx
                    .windows()
                    .into_iter()
                    .filter_map(|window| window.downcast::<Blitz>())
                    .find_map(|window| {
                        let app = window.read(cx).ok()?;
                        Some(app.config.settings.ui.auto_update)
                    })
                    .unwrap_or(false);
                let updater = cx.global::<Updater>().clone();
                updater.tick(enabled);
                // The ribbon shows a download and the ready update; other changes are quiet.
                let phase = updater.phase();
                if phase != last {
                    last = phase;
                    cx.refresh_windows();
                }
            });
        }
    })
    .detach();
}

/// Installs the ready update and restarts. The programs are swapped first, so a failure leaves
/// everything running. Every window then saves its layout; when the new release speaks another
/// session protocol, every window also ends its shells, keeping their folders and output to
/// bring back.
pub(crate) fn restart(cx: &mut gpui::App) {
    let updater = cx.global::<Updater>().clone();
    let Phase::Ready { keeps_shells, .. } = updater.phase() else {
        return;
    };
    let program = match updater.apply() {
        Ok(program) => program,
        Err(error) => {
            // The update stays ready, so the user can try again after fixing the folder.
            eprintln!("blitz: the update could not be installed: {error}");
            cx.refresh_windows();
            return;
        }
    };
    for window in cx.windows() {
        if let Some(window) = window.downcast::<Blitz>() {
            let _ = window.update(cx, |app, _, _| {
                app.persist();
                if !keeps_shells {
                    app.end_sessions();
                }
            });
        }
    }
    cx.set_restart_path(program);
    cx.restart();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(version: &str, url: &str) -> Manifest {
        let sha = "a".repeat(64);
        serde_json::from_str(&format!(
            r#"{{"version":"{version}","protocol":4,"assets":{{"{}":{{"url":"{url}","sha256":"{sha}","size":10}}}}}}"#,
            platform()
        ))
        .expect("a manifest")
    }

    fn archive_url(version: &str) -> String {
        let platform = platform();
        let extension = match platform.as_str() {
            "windows-x86_64" => "zip",
            _ => "tar.gz",
        };
        format!("{RELEASES}v{version}/blitz-{version}-{platform}.{extension}")
    }

    #[test]
    fn only_a_later_stable_release_from_this_project_is_offered() {
        let url = archive_url("0.2.0");
        assert!(manifest("0.2.0", &url).newer_asset("0.1.0").is_some());
        let newer = archive_url("0.10.0");
        assert!(manifest("0.10.0", &newer).newer_asset("0.9.3").is_some());
        assert!(manifest("0.1.0", &url).newer_asset("0.1.0").is_none());
        assert!(manifest("0.0.9", &url).newer_asset("0.1.0").is_none());
        assert!(manifest("0.2.0-rc.1", &url).newer_asset("0.1.0").is_none());
        let elsewhere = "https://example.com/blitz.zip";
        assert!(manifest("0.2.0", elsewhere).newer_asset("0.1.0").is_none());
        let unknown = format!("{RELEASES}v0.2.0/blitz.exe");
        assert!(manifest("0.2.0", &unknown).newer_asset("0.1.0").is_none());
    }

    #[test]
    fn the_archive_url_must_match_the_release_workflow() {
        let platform = platform();
        let extension = match platform.as_str() {
            "windows-x86_64" => "zip",
            _ => "tar.gz",
        };
        let url = archive_url("0.2.0");
        assert!(manifest("0.2.0", &url).newer_asset("0.1.0").is_some());
        for url in [
            format!("{RELEASES}v0.1.0/blitz-0.2.0-{platform}.{extension}"),
            format!("{RELEASES}v0.2.0/blitz-0.3.0-{platform}.{extension}"),
            format!("{RELEASES}v0.2.0/blitz-0.2.0-{platform}.zip"),
            format!("{RELEASES}v0.2.0/blitz-0.2.0-{platform}.tar.gz"),
            format!("{RELEASES}v0.2.0/blitz-0.2.0-other.{extension}"),
            format!("{url}?download=1"),
        ] {
            if url == format!("{RELEASES}v0.2.0/blitz-0.2.0-{platform}.{extension}") {
                continue;
            }
            assert!(
                manifest("0.2.0", &url).newer_asset("0.1.0").is_none(),
                "{url}"
            );
        }
        let noncanonical = archive_url("v0.2.0");
        assert!(
            manifest("v0.2.0", &noncanonical)
                .newer_asset("0.1.0")
                .is_none()
        );
        let uppercase = "A".repeat(64);
        let text = format!(
            r#"{{"version":"0.2.0","protocol":4,"assets":{{"{platform}":{{"url":"{url}","sha256":"{uppercase}","size":10}}}}}}"#
        );
        let parsed: Manifest = serde_json::from_str(&text).expect("a manifest");
        assert!(parsed.newer_asset("0.1.0").is_none());
    }

    fn updater(install: Option<PathBuf>) -> Updater {
        Updater {
            install,
            started: Instant::now(),
            state: Arc::default(),
        }
    }

    #[test]
    fn a_copy_that_cannot_update_itself_refuses_a_manual_check() {
        let updater = updater(None);
        assert!(!updater.self_updates());
        assert!(!updater.check_now());
        assert_eq!(updater.phase(), Phase::Idle);
    }

    #[test]
    fn a_second_manual_check_waits_for_the_first() {
        let updater = updater(Some(PathBuf::from("install")));
        updater.lock().busy = true;
        assert!(!updater.check_now());
        updater.lock().busy = false;
    }

    #[test]
    fn the_changelog_reads_as_versions_sections_and_entries() {
        let text = "# Changelog\n\nIntro ignored.\n\n## [0.2.0] - 2026-01-02\n\n### Added\n\n- First **bold** entry\n  wrapped here.\n- A `code` and [link](https://example.com) entry.\n\n### Fixed\n\n- Repair.\n\n## [0.1.0] - 2025-12-31\n\n- Entry without a section is dropped.\n";
        let notes = parse_changelog(text);
        assert_eq!(
            notes,
            [
                ReleaseNote {
                    heading: "0.2.0 - 2026-01-02".into(),
                    sections: vec![
                        (
                            "Added".into(),
                            vec![
                                "First bold entry wrapped here.".into(),
                                "A code and link entry.".into(),
                            ],
                        ),
                        ("Fixed".into(), vec!["Repair.".into()]),
                    ],
                },
                // A version with no sections has no entries to show.
            ]
        );
    }

    #[test]
    fn the_shipped_changelog_has_notes_without_markup() {
        let notes = changelog();
        assert!(!notes.is_empty());
        // Right after a release the Unreleased section is empty and the release comes first.
        let first = &notes[0].heading;
        assert!(
            first == "Unreleased"
                || first.starts_with(&format!("{} - ", env!("CARGO_PKG_VERSION"))),
            "{first}"
        );
        for release in notes {
            assert!(!release.heading.contains(['[', ']']));
            for (_, entries) in &release.sections {
                for entry in entries {
                    assert!(!entry.contains("**"), "{entry}");
                    assert!(!entry.contains('`'), "{entry}");
                    assert!(!entry.contains("]("), "{entry}");
                }
            }
        }
    }

    #[test]
    fn package_managers_and_builds_keep_their_installs() {
        for dir in [
            r"C:\Users\me\scoop\apps\blitz\current",
            r"C:\ProgramData\chocolatey\lib\blitz\tools",
            r"C:\Users\me\AppData\Local\Microsoft\WinGet\Packages\Blitz",
            "/opt/homebrew/Cellar/blitz/0.1.0/bin",
            "/nix/store/abc-blitz/bin",
            "/usr/bin",
            "/home/me/.cargo/bin",
            r"D:\code\blitz\target\release",
        ] {
            assert!(managed(Path::new(dir)), "{dir}");
        }
        for dir in [
            r"C:\Users\me\AppData\Local\Programs\Blitz",
            "/home/me/.local/bin",
            "/Applications/Blitz",
        ] {
            assert!(!managed(Path::new(dir)), "{dir}");
        }
    }
}
