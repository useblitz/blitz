//! Installing and removing user plugins from GitHub repositories.
//!
//! User-installed plugins live under `<data_dir>/plugins/<plugin-id>/`. Each installed plugin
//! must provide a valid `plugin.toml` at the repository root. Only the manifest and the files
//! it explicitly references are extracted, with strict path and size limits.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{Cursor, Read},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{Manifest, ManifestError};

/// Maximum total extracted size of an installed plugin (16 MiB).
const MAX_PLUGIN_BYTES: u64 = 16 * 1024 * 1024;

/// Maximum entries an installed plugin archive may contain.
const MAX_PLUGIN_ARCHIVE_ENTRIES: usize = 4096;

/// Metadata stored alongside an installed plugin.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct SourceMeta {
    /// Repository specifier such as `owner/repo` or `owner/repo@v1.0.0`.
    pub repo: String,
}

/// A parsed GitHub repository specifier.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RepoSpec {
    /// GitHub organization or user name.
    pub owner: String,
    /// Repository name.
    pub repo: String,
    /// Optional branch or tag name (when omitted, tries `main` then `master`).
    pub reference: Option<String>,
}

/// Why installing or uninstalling a plugin failed.
#[derive(Debug, Error)]
pub enum InstallError {
    /// The repository input was not a valid GitHub `owner/repo` or URL.
    #[error("enter a GitHub repository like `owner/repo` or `https://github.com/owner/repo`")]
    InvalidRepo,
    /// No local data directory is available on this machine.
    #[error("no plugin installation directory is available")]
    NoDataDir,
    /// Downloading the repository archive failed.
    #[error("could not download `{repo}`: {reason}")]
    Download {
        /// The repository that failed.
        repo: String,
        /// The underlying network error.
        reason: String,
    },
    /// The downloaded archive was unreadable or exceeded safety limits.
    #[error("invalid plugin archive: {0}")]
    Archive(String),
    /// The repository did not contain a valid `plugin.toml`.
    #[error("invalid plugin manifest: {0}")]
    Manifest(#[from] ManifestError),
    /// A file referenced by `plugin.toml` was missing from the repository.
    #[error("plugin archive is missing referenced file `{0}`")]
    MissingFile(String),
    /// Writing or removing plugin files failed.
    #[error("could not update plugin files: {0}")]
    Io(#[from] std::io::Error),
}

/// Result of a successful installation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstalledPlugin {
    /// Validated plugin manifest.
    pub manifest: Manifest,
    /// Directory where the plugin was installed.
    pub dir: PathBuf,
    /// Normalized repository label (e.g. `owner/repo`).
    pub repo: String,
}

impl RepoSpec {
    /// Parses `owner/repo`, `owner/repo@ref`, or `https://github.com/owner/repo[.git]`.
    pub fn parse(raw: &str) -> Result<Self, InstallError> {
        let mut s = raw.trim();
        for prefix in ["https://github.com/", "http://github.com/", "github.com/"] {
            if let Some(rest) = s.strip_prefix(prefix) {
                s = rest;
                break;
            }
        }
        s = s.trim_end_matches('/');
        let (path, reference) = match s.split_once('@') {
            Some((path, r)) if !r.trim().is_empty() => (path, Some(r.trim().to_owned())),
            Some(_) => return Err(InstallError::InvalidRepo),
            None => (s, None),
        };
        let mut parts = path.split('/');
        let Some(owner) = parts.next() else {
            return Err(InstallError::InvalidRepo);
        };
        let Some(repo) = parts.next() else {
            return Err(InstallError::InvalidRepo);
        };
        if parts.next().is_some() {
            return Err(InstallError::InvalidRepo);
        }
        let repo = repo.strip_suffix(".git").unwrap_or(repo);
        if !valid_segment(owner) || !valid_segment(repo) {
            return Err(InstallError::InvalidRepo);
        }
        if let Some(ref r) = reference
            && !valid_ref(r)
        {
            return Err(InstallError::InvalidRepo);
        }
        Ok(Self {
            owner: owner.to_owned(),
            repo: repo.to_owned(),
            reference,
        })
    }

    /// Display string such as `owner/repo` or `owner/repo@ref`.
    pub fn label(&self) -> String {
        match &self.reference {
            Some(r) => format!("{}/{}@{r}", self.owner, self.repo),
            None => format!("{}/{}", self.owner, self.repo),
        }
    }

    fn archive_urls(&self) -> Vec<String> {
        match &self.reference {
            Some(r) => vec![
                format!(
                    "https://codeload.github.com/{}/{}/zip/refs/tags/{r}",
                    self.owner, self.repo
                ),
                format!(
                    "https://codeload.github.com/{}/{}/zip/refs/heads/{r}",
                    self.owner, self.repo
                ),
            ],
            None => vec![
                format!(
                    "https://codeload.github.com/{}/{}/zip/refs/heads/main",
                    self.owner, self.repo
                ),
                format!(
                    "https://codeload.github.com/{}/{}/zip/refs/heads/master",
                    self.owner, self.repo
                ),
            ],
        }
    }
}

fn valid_segment(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 100
        && s != "."
        && s != ".."
        && !s.contains("..")
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

fn valid_ref(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 100
        && !s.contains("..")
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'/'))
}

/// Directory where user-installed plugins live: `<data_dir>/plugins`.
pub fn plugins_dir() -> Option<PathBuf> {
    Some(blitz_fetch::Store::data_dir()?.join("plugins"))
}

/// Downloads and installs a plugin from a GitHub repository. May block on network and disk I/O.
pub fn install_github(input: &str) -> Result<InstalledPlugin, InstallError> {
    let spec = RepoSpec::parse(input)?;
    let root = plugins_dir().ok_or(InstallError::NoDataDir)?;
    let mut last_error = None;
    for url in spec.archive_urls() {
        let asset = blitz_fetch::Asset {
            url: &url,
            member: None,
            sha256: "",
        };
        match blitz_fetch::fetch_unverified(&asset) {
            Ok(bytes) => return install_from_zip(&bytes, &spec.label(), &root),
            Err(err) => last_error = Some(err.to_string()),
        }
    }
    Err(InstallError::Download {
        repo: spec.label(),
        reason: last_error.unwrap_or_else(|| "repository not found".into()),
    })
}

fn archive_path(raw_name: &str) -> String {
    let raw_name = raw_name.replace('\\', "/");
    // GitHub zip archives wrap all files in a single `<repo>-<ref>/` directory.
    match raw_name.split_once('/') {
        Some((_, rest)) if !rest.is_empty() => rest.to_owned(),
        _ => raw_name,
    }
}

fn safe_relative_path(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with(['/', '\\'])
        && !path.contains([':', '\0'])
        && path
            .split(['/', '\\'])
            .all(|part| !part.is_empty() && part != "." && part != "..")
}

/// Validates and installs a plugin from a ZIP archive into `dest_root/<plugin-id>/`.
pub fn install_from_zip(
    bytes: &[u8],
    repo_label: &str,
    dest_root: &Path,
) -> Result<InstalledPlugin, InstallError> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes))
        .map_err(|err| InstallError::Archive(err.to_string()))?;
    if archive.len() > MAX_PLUGIN_ARCHIVE_ENTRIES {
        return Err(InstallError::Archive(format!(
            "plugin archive has more than {MAX_PLUGIN_ARCHIVE_ENTRIES} entries"
        )));
    }

    // Find and read the manifest first, so unreferenced archive members are never read.
    let mut manifest_bytes: Option<Vec<u8>> = None;
    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|err| InstallError::Archive(err.to_string()))?;
        if entry.is_dir() {
            continue;
        }
        let raw_name = entry
            .name()
            .map_err(|err| InstallError::Archive(err.to_string()))?;
        if archive_path(&raw_name) != "plugin.toml" {
            continue;
        }
        if manifest_bytes.is_some() {
            return Err(InstallError::Archive(
                "plugin archive has more than one plugin.toml".into(),
            ));
        }
        if entry.is_symlink() {
            return Err(InstallError::Archive("links are not supported".into()));
        }
        if entry.size() > MAX_PLUGIN_BYTES {
            return Err(InstallError::Archive(
                "plugin archive exceeds the 16 MiB safety limit".into(),
            ));
        }
        let mut buf = Vec::with_capacity(entry.size().min(MAX_PLUGIN_BYTES) as usize);
        entry
            .take(MAX_PLUGIN_BYTES + 1)
            .read_to_end(&mut buf)
            .map_err(|err| InstallError::Archive(err.to_string()))?;
        if buf.len() as u64 > MAX_PLUGIN_BYTES {
            return Err(InstallError::Archive(
                "plugin archive exceeds the 16 MiB safety limit".into(),
            ));
        }
        manifest_bytes = Some(buf);
    }
    let manifest_bytes =
        manifest_bytes.ok_or_else(|| InstallError::MissingFile("plugin.toml".into()))?;
    let manifest_text = std::str::from_utf8(&manifest_bytes)
        .map_err(|err| InstallError::Archive(format!("plugin.toml is not UTF-8: {err}")))?;
    let manifest = Manifest::parse(manifest_text)?;

    let mut wanted = BTreeSet::new();
    wanted.insert("plugin.toml".to_owned());
    if let Some(icon) = &manifest.icon {
        wanted.insert(icon.replace('\\', "/"));
    }
    for tab in &manifest.contributes.tabs {
        wanted.insert(tab.wasm.replace('\\', "/"));
        if let Some(icon) = &tab.icon {
            wanted.insert(icon.replace('\\', "/"));
        }
    }
    for shell in &manifest.contributes.shells {
        if let Some(icon) = &shell.icon {
            wanted.insert(icon.replace('\\', "/"));
        }
    }
    for search in &manifest.contributes.bar_searches {
        wanted.insert(search.wasm.replace('\\', "/"));
        if let Some(icon) = &search.icon {
            wanted.insert(icon.replace('\\', "/"));
        }
    }
    for font in &manifest.contributes.fonts {
        if font.archive.is_none() {
            for file in &font.files {
                wanted.insert(file.path.replace('\\', "/"));
            }
        }
    }
    if let Some(loc) = &manifest.contributes.localization {
        wanted.insert(loc.strings.replace('\\', "/"));
    }
    for path in &wanted {
        if !safe_relative_path(path) {
            return Err(InstallError::Archive(format!(
                "unsafe plugin path `{path}`"
            )));
        }
    }

    let mut files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut total = manifest_bytes.len() as u64;
    files.insert("plugin.toml".to_owned(), manifest_bytes);
    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|err| InstallError::Archive(err.to_string()))?;
        if entry.is_dir() {
            continue;
        }
        let raw_name = entry
            .name()
            .map_err(|err| InstallError::Archive(err.to_string()))?;
        let rel = archive_path(&raw_name);
        if rel == "plugin.toml" || !wanted.contains(&rel) {
            continue;
        }
        if files.contains_key(&rel) {
            return Err(InstallError::Archive(format!(
                "plugin archive contains `{rel}` twice"
            )));
        }
        if entry.is_symlink() {
            return Err(InstallError::Archive("links are not supported".into()));
        }
        let remaining = MAX_PLUGIN_BYTES - total;
        if entry.size() > remaining {
            return Err(InstallError::Archive(
                "plugin archive exceeds the 16 MiB safety limit".into(),
            ));
        }
        let mut buf = Vec::with_capacity(entry.size().min(remaining) as usize);
        entry
            .take(remaining + 1)
            .read_to_end(&mut buf)
            .map_err(|err| InstallError::Archive(err.to_string()))?;
        if buf.len() as u64 > remaining {
            return Err(InstallError::Archive(
                "plugin archive exceeds the 16 MiB safety limit".into(),
            ));
        }
        total += buf.len() as u64;
        files.insert(rel, buf);
    }

    for path in &wanted {
        if !files.contains_key(path) {
            return Err(InstallError::MissingFile(path.clone()));
        }
    }

    fs::create_dir_all(dest_root)?;
    let target = dest_root.join(&manifest.id);
    let staging = dest_root.join(format!(".{}.staging", manifest.id));
    if staging.exists() {
        let _ = fs::remove_dir_all(&staging);
    }
    fs::create_dir_all(&staging)?;

    for path in &wanted {
        let out = staging.join(path);
        if let Some(parent) = out.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&out, &files[path])?;
    }
    let meta = SourceMeta {
        repo: repo_label.to_owned(),
    };
    let meta_json = serde_json::to_string_pretty(&meta)
        .map_err(|err| InstallError::Archive(err.to_string()))?;
    fs::write(staging.join(".source.json"), meta_json)?;

    if target.exists() {
        fs::remove_dir_all(&target)?;
    }
    fs::rename(&staging, &target)?;

    Ok(InstalledPlugin {
        manifest,
        dir: target,
        repo: repo_label.to_owned(),
    })
}

/// Removes a user-installed plugin directory by its plugin id.
pub fn uninstall(plugin_id: &str) -> Result<(), InstallError> {
    let root = plugins_dir().ok_or(InstallError::NoDataDir)?;
    uninstall_in(&root, plugin_id)
}

/// Removes a user-installed plugin inside `dest_root`.
pub fn uninstall_in(dest_root: &Path, plugin_id: &str) -> Result<(), InstallError> {
    if !valid_segment(plugin_id) || !plugin_id.contains('.') {
        return Err(InstallError::Archive("invalid plugin id".into()));
    }
    let target = dest_root.join(plugin_id);
    if target.is_dir() {
        fs::remove_dir_all(&target)?;
    }
    Ok(())
}

/// Reads a plugin's `.source.json` metadata if present.
pub(crate) fn read_source_meta(dir: &Path) -> Option<SourceMeta> {
    let text = fs::read_to_string(dir.join(".source.json")).ok()?;
    serde_json::from_str(&text).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn repo_spec_parses_shorthand_urls_and_rejects_traversal() {
        assert_eq!(
            RepoSpec::parse("blitzterm/snake").expect("valid"),
            RepoSpec {
                owner: "blitzterm".into(),
                repo: "snake".into(),
                reference: None,
            }
        );
        assert_eq!(
            RepoSpec::parse("https://github.com/blitzterm/snake.git").expect("valid"),
            RepoSpec {
                owner: "blitzterm".into(),
                repo: "snake".into(),
                reference: None,
            }
        );
        assert_eq!(
            RepoSpec::parse("blitzterm/snake@v1.0.0").expect("valid"),
            RepoSpec {
                owner: "blitzterm".into(),
                repo: "snake".into(),
                reference: Some("v1.0.0".into()),
            }
        );
        for bad in ["", "only-one", "../etc/passwd", "a/b/c", "a/b@", "a/b@../x"] {
            assert!(RepoSpec::parse(bad).is_err(), "should reject {bad:?}");
        }
    }

    #[test]
    fn install_from_zip_validates_and_extracts_referenced_files() {
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut cursor);
            let opts = zip::write::SimpleFileOptions::default();
            zip.start_file("demo-main/plugin.toml", opts).expect("zip");
            zip.write_all(
                br#"id = "example.demo"
name = "Demo"
version = "0.1.0"
permissions = ["custom_tabs"]
[compatibility]
os = ["windows", "macos", "linux"]
[[contributes.tabs]]
id = "demo"
name = "Demo"
wasm = "demo.wasm"
"#,
            )
            .expect("write");
            zip.start_file("demo-main/demo.wasm", opts).expect("zip");
            zip.write_all(b"\0asm\x01\0\0\0").expect("write");
            zip.start_file("demo-main/ignored.txt", opts).expect("zip");
            zip.write_all(b"unused").expect("write");
            zip.finish().expect("finish");
        }
        let dir = std::env::temp_dir().join(format!("blitz-install-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let installed =
            install_from_zip(&cursor.into_inner(), "example/demo", &dir).expect("installed");
        assert_eq!(installed.manifest.id, "example.demo");
        assert!(installed.dir.join("plugin.toml").is_file());
        assert!(installed.dir.join("demo.wasm").is_file());
        assert!(!installed.dir.join("ignored.txt").exists());
        assert_eq!(
            read_source_meta(&installed.dir).map(|m| m.repo),
            Some("example/demo".into())
        );
        uninstall_in(&dir, "example.demo").expect("uninstalled");
        assert!(!installed.dir.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn install_extracts_bar_search_icons_as_referenced_files() {
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut cursor);
            let opts = zip::write::SimpleFileOptions::default();
            zip.start_file("everything-main/plugin.toml", opts)
                .expect("zip");
            zip.write_all(
                br#"id = "blitz.everything"
name = "Everything"
version = "0.1.0"
permissions = ["local_ipc"]
[compatibility]
os = ["windows"]
[[contributes.bar_searches]]
id = "search"
name = "Search with Everything"
icon = "everything.svg"
wasm = "everything-search.wasm"
"#,
            )
            .expect("write");
            zip.start_file("everything-main/everything-search.wasm", opts)
                .expect("zip");
            zip.write_all(b"\0asm\x01\0\0\0").expect("write");
            zip.start_file("everything-main/everything.svg", opts)
                .expect("zip");
            zip.write_all(b"<svg/>").expect("write");
            zip.start_file("everything-main/README.md", opts)
                .expect("zip");
            zip.write_all(b"docs").expect("write");
            zip.finish().expect("finish");
        }
        let dir =
            std::env::temp_dir().join(format!("blitz-install-bar-search-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let installed =
            install_from_zip(&cursor.into_inner(), "example/everything", &dir).expect("installed");
        assert_eq!(installed.manifest.id, "blitz.everything");
        assert!(installed.dir.join("everything.svg").is_file());
        assert!(installed.dir.join("everything-search.wasm").is_file());
        assert!(!installed.dir.join("README.md").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    const DEMO_MANIFEST: &str = r#"id = "example.demo"
name = "Demo"
version = "0.1.0"
permissions = ["custom_tabs"]
[compatibility]
os = ["windows", "macos", "linux"]
[[contributes.tabs]]
id = "demo"
name = "Demo"
wasm = "demo.wasm"
"#;

    #[test]
    fn ignored_archive_files_are_not_read_or_counted() {
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut cursor);
            let stored = zip::write::SimpleFileOptions::default();
            let deflated = stored
                .compression_method(zip::CompressionMethod::Deflated)
                .large_file(true);
            zip.start_file("demo-main/plugin.toml", stored)
                .expect("zip");
            zip.write_all(DEMO_MANIFEST.as_bytes()).expect("write");
            zip.start_file("demo-main/demo.wasm", stored).expect("zip");
            zip.write_all(b"\0asm\x01\0\0\0").expect("write");
            zip.start_file("demo-main/ignored.bin", deflated)
                .expect("zip");
            zip.write_all(&vec![0u8; 17 * 1024 * 1024]).expect("write");
            zip.finish().expect("finish");
        }
        let dir =
            std::env::temp_dir().join(format!("blitz-install-ignored-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let installed =
            install_from_zip(&cursor.into_inner(), "example/demo", &dir).expect("installed");
        assert!(installed.dir.join("demo.wasm").is_file());
        assert!(!installed.dir.join("ignored.bin").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn referenced_archive_files_must_fit_the_extraction_limit() {
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut cursor);
            let stored = zip::write::SimpleFileOptions::default();
            let deflated = stored
                .compression_method(zip::CompressionMethod::Deflated)
                .large_file(true);
            zip.start_file("demo-main/plugin.toml", stored)
                .expect("zip");
            zip.write_all(
                DEMO_MANIFEST
                    .replace(
                        "wasm = \"demo.wasm\"",
                        "icon = \"demo.svg\"\nwasm = \"demo.wasm\"",
                    )
                    .as_bytes(),
            )
            .expect("write");
            let big = vec![0u8; 8 * 1024 * 1024];
            zip.start_file("demo-main/demo.wasm", deflated)
                .expect("zip");
            zip.write_all(&big).expect("write");
            zip.start_file("demo-main/demo.svg", deflated).expect("zip");
            zip.write_all(&big).expect("write");
            zip.finish().expect("finish");
        }
        let dir =
            std::env::temp_dir().join(format!("blitz-install-bounds-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let result = install_from_zip(&cursor.into_inner(), "example/demo", &dir);
        assert!(
            matches!(result, Err(InstallError::Archive(_))),
            "{result:?}"
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
