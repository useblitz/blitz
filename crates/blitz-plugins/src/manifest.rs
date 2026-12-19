//! The `plugin.toml` format.
//!
//! A plugin is data: an identity, the platforms it supports and what it contributes. Unknown
//! keys and unknown platform names are errors, so a typo cannot quietly widen a plugin to an
//! operating system it was never tested on.

use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::platform::{Arch, Os, Platform};

/// Explicit capabilities a WebAssembly plugin may request.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
pub enum Permission {
    /// Render a custom non-terminal tab and add a row to the new-tab menu.
    CustomTabs,
    /// Receive keyboard input while one of the plugin's tabs is focused.
    KeyboardInput,
    /// Receive pointer clicks and wheel events while one of the plugin's tabs is focused.
    MouseInput,
    /// Run periodic timers to update a custom tab.
    Timers,
    /// Read terminal output (reserved for terminal extensions).
    TerminalRead,
    /// Send input to a terminal session (reserved for terminal extensions).
    TerminalWrite,
    /// Make outbound network requests (reserved for networked extensions).
    Network,
    /// Read and write files in the plugin's private data directory.
    Filesystem,
    /// Send a local window-message request to another application and read its
    /// reply (for example Everything's search IPC).
    LocalIpc,
}

impl Permission {
    /// Whether the WebAssembly host currently implements this capability. Reserved permissions
    /// still parse in manifests but are not offered as switches in Settings.
    pub fn is_implemented(self) -> bool {
        matches!(
            self,
            Self::CustomTabs
                | Self::KeyboardInput
                | Self::MouseInput
                | Self::Timers
                | Self::Filesystem
                | Self::LocalIpc
        )
    }

    /// Stable snake_case identifier used in manifests and `prefs.json`.
    pub fn key(self) -> &'static str {
        match self {
            Self::CustomTabs => "custom_tabs",
            Self::KeyboardInput => "keyboard_input",
            Self::MouseInput => "mouse_input",
            Self::Timers => "timers",
            Self::TerminalRead => "terminal_read",
            Self::TerminalWrite => "terminal_write",
            Self::Network => "network",
            Self::Filesystem => "filesystem",
            Self::LocalIpc => "local_ipc",
        }
    }
}

/// Why a manifest was rejected.
#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum ManifestError {
    /// The TOML did not parse or did not match the schema.
    #[error("invalid plugin.toml: {0}")]
    Syntax(String),
    /// The plugin id is not namespaced kebab-case, such as `blitz.powershell`.
    #[error("plugin id `{0}` must be namespaced kebab-case, such as `blitz.powershell`")]
    PluginId(String),
    /// The version is not `MAJOR.MINOR.PATCH`.
    #[error("version `{0}` must be MAJOR.MINOR.PATCH")]
    Version(String),
    /// The compatibility table names no operating system.
    #[error("compatibility.os must name at least one operating system")]
    NoOs,
    /// A shell id is not kebab-case.
    #[error("shell id `{0}` must be kebab-case")]
    ShellId(String),
    /// Two shells share an id.
    #[error("shell id `{0}` is declared twice")]
    DuplicateShell(String),
    /// A shell has no program to run.
    #[error("shell `{0}` names no program")]
    NoProgram(String),
    /// A managed program has an invalid source or conflicting target.
    #[error("shell `{0}` has invalid or ambiguous packages")]
    Package(String),
    /// A shell claims an operating system its plugin does not support.
    #[error("shell `{shell}` lists {os:?}, which the plugin's compatibility.os does not")]
    ShellOs {
        /// The offending shell.
        shell: String,
        /// The operating system it may not claim.
        os: Os,
    },
    /// An icon path leaves the plugin or is not an SVG or PNG.
    #[error("icon `{0}` must be an .svg or .png file inside the plugin")]
    Icon(String),
    /// A font is declared incompletely or unsafely.
    #[error("font `{family}`: {reason}")]
    Font {
        /// The offending family.
        family: String,
        /// What is wrong.
        reason: String,
    },
    /// A localization is declared incompletely or its strings are malformed.
    #[error("localization `{locale}`: {reason}")]
    Localization {
        /// The language tag the localization claims.
        locale: String,
        /// What is wrong.
        reason: String,
    },
    /// A WebAssembly custom tab is declared incompletely or lacks required permissions.
    #[error("tab `{id}`: {reason}")]
    Tab {
        /// The offending tab id.
        id: String,
        /// What is wrong.
        reason: String,
    },
    /// A model runtime is declared incompletely or unsafely.
    #[error("runtime `{id}`: {reason}")]
    Runtime {
        /// The offending runtime id.
        id: String,
        /// What is wrong.
        reason: String,
    },
    /// A Command Bar search is declared incompletely or unsafely.
    #[error("bar search `{id}`: {reason}")]
    BarSearch {
        /// The offending bar search id.
        id: String,
        /// What is wrong.
        reason: String,
    },
    /// A language model is declared incompletely or unsafely.
    #[error("model `{id}`: {reason}")]
    Model {
        /// The offending model id.
        id: String,
        /// What is wrong.
        reason: String,
    },
    /// A command-line tool is declared incompletely or unsafely.
    #[error("tool `{id}`: {reason}")]
    Tool {
        /// The offending tool id.
        id: String,
        /// What is wrong.
        reason: String,
    },
}

/// A parsed and validated `plugin.toml`.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    /// Namespaced kebab-case identity, such as `blitz.powershell`.
    pub id: String,
    /// Display name.
    pub name: String,
    /// `MAJOR.MINOR.PATCH`.
    pub version: String,
    /// One sentence on what the plugin adds.
    #[serde(default)]
    pub description: String,
    /// SPDX license expression for the plugin's own files.
    #[serde(default)]
    pub license: Option<String>,
    /// Explicit permissions requested by an executable plugin.
    #[serde(default)]
    pub permissions: Vec<Permission>,
    /// Where the plugin may load.
    pub compatibility: Compatibility,
    /// What the plugin adds.
    #[serde(default)]
    pub contributes: Contributions,
}

/// Platforms a plugin supports. Required: a plugin must say where it works.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Compatibility {
    /// Supported operating systems.
    pub os: Vec<Os>,
    /// Supported architectures. Empty means any.
    #[serde(default)]
    pub arch: Vec<Arch>,
}

/// Everything a plugin can contribute today.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Contributions {
    /// Shells offered for new tabs.
    #[serde(default)]
    pub shells: Vec<ShellSpec>,
    /// Font families.
    #[serde(default)]
    pub fonts: Vec<FontSpec>,
    /// Synthesized interaction sounds.
    pub sounds: Option<SoundSpec>,
    /// A complete color scheme named after the plugin.
    pub theme: Option<crate::Theme>,
    /// Interface translations for one language.
    pub localization: Option<LocalizationSpec>,
    /// Custom non-terminal tabs backed by WebAssembly modules.
    #[serde(default)]
    pub tabs: Vec<TabSpec>,
    /// Searches the Command Bar can run through a host-implemented source.
    #[serde(default)]
    pub bar_searches: Vec<BarSearchSpec>,
    /// Programs that serve language models on this computer.
    #[serde(default)]
    pub runtimes: Vec<RuntimeSpec>,
    /// Language models for Ask AI, run by a runtime.
    #[serde(default)]
    pub models: Vec<ModelSpec>,
    /// Command-line programs put on `PATH` in every new tab, whatever the shell.
    #[serde(default)]
    pub tools: Vec<ToolSpec>,
}

/// A command-line program installed privately and put on `PATH` for new tabs. Its id is the
/// command: the program is stored as `<id>`, or `<id>.exe` on Windows.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ToolSpec {
    /// Kebab-case command name, unique within the plugin.
    pub id: String,
    /// Name shown while it downloads.
    pub name: String,
    /// One pinned release per supported platform. A package without `member` is the program
    /// itself rather than an archive holding it.
    pub packages: Vec<Package>,
}

/// A program that serves language models over an OpenAI-compatible API on the loopback
/// interface. It is a portable runtime: each package unpacks to a folder pinned as a whole.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RuntimeSpec {
    /// Kebab-case id, unique within the plugin.
    pub id: String,
    /// Name shown in settings.
    pub name: String,
    /// One pinned release per supported platform.
    pub packages: Vec<Package>,
}

/// A language model file and how its runtime serves it.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ModelSpec {
    /// Kebab-case id, unique within the plugin. Dots are allowed for version numbers.
    pub id: String,
    /// Name shown in Ask AI and settings.
    pub name: String,
    /// SPDX license expression of the weights.
    pub license: String,
    /// The runtime that serves it, as `plugin-id/runtime-id`.
    pub runtime: String,
    /// An `https` URL of the model file, pinned to a revision.
    pub file: String,
    /// Lowercase hex SHA-256 of the file.
    pub sha256: String,
    /// The file's size in bytes, shown before the download and checked after it.
    pub size: u64,
    /// Context length in tokens.
    pub context: u32,
    /// Runtime arguments that tune the model. Blitz chooses the file, address, port, context
    /// and key itself.
    #[serde(default)]
    pub args: Vec<String>,
}

/// Arguments a model may not set, because Blitz owns them: what file is loaded, where the
/// server listens and who may use it, and anything that reaches the network or writes files.
const RESERVED_ARGS: &[&str] = &[
    "-m",
    "--model",
    "-mu",
    "--model-url",
    "-hf",
    "-hfr",
    "--hf-repo",
    "-hff",
    "--hf-file",
    "-hft",
    "--hf-token",
    "--host",
    "--port",
    "--path",
    "--api-key",
    "--api-key-file",
    "--ssl-key-file",
    "--ssl-cert-file",
    "--connect",
    "-c",
    "--ctx-size",
    "--props",
    "--ui",
    "--webui",
    "--log-file",
    "--slot-save-path",
    "--rpc",
];

impl ModelSpec {
    fn validate(&self) -> Result<(), ManifestError> {
        let fail = |reason: &str| ManifestError::Model {
            id: self.id.clone(),
            reason: reason.into(),
        };
        if !self.id.split('.').all(kebab) {
            return Err(fail("id must be kebab-case"));
        }
        if self.name.trim().is_empty() || self.license.trim().is_empty() {
            return Err(fail("name and license must not be empty"));
        }
        if !self
            .runtime
            .split_once('/')
            .is_some_and(|(plugin, runtime)| {
                plugin.split('.').count() >= 2 && plugin.split('.').all(kebab) && kebab(runtime)
            })
        {
            return Err(fail("runtime must be `plugin-id/runtime-id`"));
        }
        let name = self.file.rsplit('/').next().unwrap_or_default();
        if !self.file.starts_with("https://")
            || !relative(name)
            || name.contains(['?', '#'])
            || !name.to_ascii_lowercase().ends_with(".gguf")
        {
            return Err(fail("file must be an https URL of a .gguf file"));
        }
        if !valid_pin(&self.sha256) || self.size == 0 {
            return Err(fail("needs a lowercase hex sha256 and a size"));
        }
        if !(512..=1 << 20).contains(&self.context) {
            return Err(fail("context must be between 512 and 1048576 tokens"));
        }
        if let Some(arg) = self.args.iter().find(|arg| {
            let flag = arg.split('=').next().unwrap_or(arg);
            RESERVED_ARGS.contains(&flag) || flag.starts_with("--no-ui") || flag.starts_with("--hf")
        }) {
            return Err(fail(&format!("`{arg}` is set by Blitz")));
        }
        Ok(())
    }

    /// The file name it is stored under.
    pub fn file_name(&self) -> &str {
        self.file.rsplit('/').next().unwrap_or(&self.file)
    }
}

/// A custom non-terminal tab contributed by a WebAssembly plugin.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TabSpec {
    /// Kebab-case id, unique within the plugin.
    pub id: String,
    /// Display title for the new-tab popover and the tab strip.
    pub name: String,
    /// Optional icon path relative to the plugin directory, either an SVG or PNG.
    #[serde(default)]
    pub icon: Option<String>,
    /// Relative path to the WebAssembly module inside the plugin directory.
    pub wasm: String,
    /// Optional periodic tick interval in milliseconds (requires the `timers` permission).
    #[serde(default)]
    pub tick_ms: Option<u32>,
}

/// A search the Command Bar offers next to its built-in commands and histories.
/// The plugin's WebAssembly module answers it: Blitz calls its
/// `blitz_bar_search` export with the typed query, and the module reports
/// hits back. What a hit means is the plugin's own business.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct BarSearchSpec {
    /// Kebab-case id, unique within the plugin.
    pub id: String,
    /// Entry label in the Command Bar, such as `Search with Everything`.
    pub name: String,
    /// Optional icon path relative to the plugin directory, either an SVG or PNG.
    #[serde(default)]
    pub icon: Option<String>,
    /// Relative path to the WebAssembly module inside the plugin directory.
    pub wasm: String,
}

/// A short percussive tab sound, synthesized locally.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SoundSpec {
    /// Use a pair of mechanical impacts instead of a tonal tap.
    #[serde(default)]
    pub clack: bool,
    /// Fundamental pitch in Hz.
    pub pitch: u16,
    /// Length of the decay in milliseconds.
    pub decay_ms: u16,
    /// Overtone level in percent.
    pub brightness: u8,
}

/// A plugin's interface translation catalog.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct LocalizationSpec {
    /// Language tag, such as `de` or `pt-BR`.
    pub locale: String,
    /// TOML file with the translated strings, relative to the plugin directory.
    pub strings: String,
}

/// What a font is for.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum FontKind {
    /// Fixed-width text, for the terminal.
    Monospace,
    /// Running text, for the chrome.
    Proportional,
    /// Icons and symbols, as a fallback for other fonts.
    Symbols,
}

/// A font family as declared in a manifest.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct FontSpec {
    /// The family name inside the font files, which settings refer to.
    pub family: String,
    /// What the family is for.
    pub kind: FontKind,
    /// SPDX license expression of the font files.
    pub license: String,
    /// An `https` zip archive to take the files from, downloaded only when the family is
    /// first used. Without it, the files ship inside the plugin.
    #[serde(default)]
    pub archive: Option<String>,
    /// The font files, usually regular, bold, italic and bold italic.
    pub files: Vec<FontFileSpec>,
}

/// One font file.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct FontFileSpec {
    /// The path inside the plugin, or inside the archive when there is one.
    pub path: String,
    /// Lowercase hex SHA-256 of the file. Required for files from an archive.
    #[serde(default)]
    pub sha256: Option<String>,
}

impl FontFileSpec {
    /// The file name: the last part of its path.
    pub fn name(&self) -> &str {
        self.path.rsplit(['/', '\\']).next().unwrap_or(&self.path)
    }
}

impl FontSpec {
    fn validate(&self) -> Result<(), ManifestError> {
        let fail = |reason: &str| ManifestError::Font {
            family: self.family.clone(),
            reason: reason.into(),
        };
        if self.family.trim().is_empty() || self.license.trim().is_empty() {
            return Err(fail("family and license must not be empty"));
        }
        if self.files.is_empty() {
            return Err(fail("lists no files"));
        }
        if let Some(archive) = &self.archive
            && !archive.starts_with("https://")
        {
            return Err(fail("archive must be an https URL"));
        }
        for file in &self.files {
            let lower = file.path.to_ascii_lowercase();
            if !relative(&file.path) || ![".ttf", ".otf", ".ttc"].iter().any(|e| lower.ends_with(e))
            {
                return Err(fail(&format!(
                    "`{}` must be a relative .ttf, .otf or .ttc path",
                    file.path
                )));
            }
            let pinned = file.sha256.as_deref().is_some_and(valid_pin);
            if self.archive.is_some() && !pinned {
                return Err(fail(&format!(
                    "`{}` needs a lowercase hex sha256, since it is downloaded",
                    file.path
                )));
            }
        }
        Ok(())
    }
}

/// A path that stays inside its root.
fn relative(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with(['/', '\\'])
        && !path.contains(':')
        && !path.split(['/', '\\']).any(|part| part == "..")
}

/// A BCP 47-like language tag: a two- or three-letter language and optional subtags.
fn language_tag(tag: &str) -> bool {
    let mut parts = tag.split('-');
    let Some(language) = parts.next() else {
        return false;
    };
    (2..=3).contains(&language.len())
        && language.bytes().all(|b| b.is_ascii_alphabetic())
        && parts.all(|part| {
            (1..=8).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_alphanumeric())
        })
}

/// A shell as declared in a manifest, before its program is looked up.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ShellSpec {
    /// Kebab-case id, unique within the plugin.
    pub id: String,
    /// Name shown in the new-tab menu.
    pub name: String,
    /// One sentence on what sets the shell apart, shown under its name in onboarding.
    #[serde(default)]
    pub description: String,
    /// Logo path relative to the plugin directory, either an SVG or PNG.
    #[serde(default)]
    pub icon: Option<String>,
    /// Narrows the plugin's operating systems for this shell. Empty means all of them.
    #[serde(default)]
    pub os: Vec<Os>,
    /// Candidates tried in order: absolute paths, `${VAR}` expansions or names on `PATH`.
    #[serde(default, deserialize_with = "one_or_many")]
    pub program: Vec<String>,
    /// Managed executables, mutually exclusive with installed program candidates.
    #[serde(default)]
    pub packages: Vec<Package>,
    /// Archives every package's runtime also unpacks, such as the Python packages of a shell
    /// written in Python. Requires portable runtimes.
    #[serde(default)]
    pub layers: Vec<LayerSpec>,
    /// Arguments after the program.
    #[serde(default)]
    pub args: Vec<String>,
    /// Extra environment.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

/// A pinned, platform-specific program in a release archive, or downloaded as it is.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Package {
    /// Target operating system.
    pub os: Os,
    /// Target processor.
    pub arch: Arch,
    /// HTTPS URL for a ZIP or gzip-compressed tar archive, or of the program itself when
    /// there is no `member`.
    pub archive: String,
    /// SHA-256 of the entire release archive. Absent exactly when `member` is.
    #[serde(default)]
    pub archive_sha256: Option<String>,
    /// Exact path of the executable in the release. Only tools may omit it.
    #[serde(default)]
    pub member: Option<String>,
    /// Full file tree digest for a portable runtime with adjacent libraries.
    #[serde(default)]
    pub runtime_sha256: Option<String>,
    /// For a portable shell runtime, a path that receives a copy of the member and is run
    /// instead, so the program carries the shell's name, such as `python/xonsh.exe`.
    #[serde(default)]
    pub entry: Option<String>,
    /// SHA-256 of the uncompressed executable.
    pub sha256: String,
}

impl Package {
    /// The archive's pin and the program's path in it, for a package that is an archive.
    pub fn archive_member(&self) -> Option<(&str, &str)> {
        Some((self.archive_sha256.as_deref()?, self.member.as_deref()?))
    }

    /// The program's path inside a portable runtime: its entry, or else its member.
    pub fn program(&self) -> Option<&str> {
        self.entry.as_deref().or(self.member.as_deref())
    }

    /// An HTTPS source with valid pins: an archive with its member, or a program as it is.
    fn valid_source(&self) -> bool {
        let source = match (&self.archive_sha256, &self.member) {
            (Some(pin), Some(member)) => {
                archive_format(&self.archive) && valid_pin(pin) && relative(member)
            }
            (None, None) => !self.archive.contains(['?', '#']),
            _ => false,
        };
        source && self.archive.starts_with("https://") && valid_pin(&self.sha256)
    }
}

/// One more archive unpacked into each of a shell's portable runtimes.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct LayerSpec {
    /// HTTPS URL of a ZIP, Python wheel or gzip-compressed tar archive.
    pub archive: String,
    /// SHA-256 of the archive.
    pub archive_sha256: String,
    /// The folder of the runtime it is unpacked into, such as `site`.
    pub into: String,
}

fn archive_format(url: &str) -> bool {
    [".zip", ".tar.gz", ".tgz"]
        .iter()
        .any(|ext| url.ends_with(ext))
}

fn valid_pin(hash: &str) -> bool {
    hash.len() == 64
        && hash
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn one_or_many<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Program {
        One(String),
        Many(Vec<String>),
    }
    Ok(match Program::deserialize(d)? {
        Program::One(program) => vec![program],
        Program::Many(programs) => programs,
    })
}

fn kebab(part: &str) -> bool {
    !part.is_empty()
        && part.split('-').all(|word| {
            !word.is_empty()
                && word
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}

impl Manifest {
    /// Parses and validates a manifest.
    pub fn parse(text: &str) -> Result<Self, ManifestError> {
        let manifest: Self =
            toml::from_str(text).map_err(|err| ManifestError::Syntax(err.to_string()))?;
        manifest.validate()?;
        Ok(manifest)
    }

    fn validate(&self) -> Result<(), ManifestError> {
        let parts: Vec<_> = self.id.split('.').collect();
        if parts.len() < 2 || !parts.iter().all(|part| kebab(part)) {
            return Err(ManifestError::PluginId(self.id.clone()));
        }
        let numbers: Vec<_> = self.version.split('.').collect();
        if numbers.len() != 3 || !numbers.iter().all(|n| n.parse::<u64>().is_ok()) {
            return Err(ManifestError::Version(self.version.clone()));
        }
        if self.compatibility.os.is_empty() {
            return Err(ManifestError::NoOs);
        }
        let mut seen = HashSet::new();
        for shell in &self.contributes.shells {
            if !kebab(&shell.id) {
                return Err(ManifestError::ShellId(shell.id.clone()));
            }
            if !seen.insert(&shell.id) {
                return Err(ManifestError::DuplicateShell(shell.id.clone()));
            }
            if shell.packages.is_empty() && shell.program.iter().all(|p| p.trim().is_empty()) {
                return Err(ManifestError::NoProgram(shell.id.clone()));
            }
            let mut targets = HashSet::new();
            for package in &shell.packages {
                let target = Platform {
                    os: package.os,
                    arch: Some(package.arch),
                };
                let name = if package.os == Os::Windows {
                    format!("{}.exe", shell.id)
                } else {
                    shell.id.clone()
                };
                // A portable runtime runs its program in place, so the program carries the
                // shell's name. It may sit in a folder, next to the files it needs.
                let portable = |pin: &String| {
                    valid_pin(pin)
                        && package.program().is_some_and(|program| {
                            !program.contains('\\')
                                && program.rsplit('/').next() == Some(name.as_str())
                        })
                        && package.entry.as_deref().is_none_or(|entry| {
                            relative(entry) && package.member.as_deref() != Some(entry)
                        })
                };
                if !shell.program.is_empty()
                    || !self.supports(target)
                    || !shell.supports(package.os)
                    || !targets.insert((package.os, package.arch))
                    || package.member.is_none()
                    || !package.valid_source()
                    || !match &package.runtime_sha256 {
                        Some(pin) => portable(pin),
                        None => package.entry.is_none() && shell.layers.is_empty(),
                    }
                {
                    return Err(ManifestError::Package(shell.id.clone()));
                }
            }
            if (!shell.layers.is_empty() && shell.packages.is_empty())
                || !shell.layers.iter().all(|layer| {
                    layer.archive.starts_with("https://")
                        && (archive_format(&layer.archive) || layer.archive.ends_with(".whl"))
                        && valid_pin(&layer.archive_sha256)
                        && relative(&layer.into)
                        && !layer.into.contains('\\')
                        && !layer.into.ends_with('/')
                })
            {
                return Err(ManifestError::Package(shell.id.clone()));
            }
            if let Some(&os) = shell
                .os
                .iter()
                .find(|os| !self.compatibility.os.contains(os))
            {
                let shell = shell.id.clone();
                return Err(ManifestError::ShellOs { shell, os });
            }
            if let Some(icon) = &shell.icon
                && (!relative(icon) || !(icon.ends_with(".svg") || icon.ends_with(".png")))
            {
                return Err(ManifestError::Icon(icon.clone()));
            }
        }
        // Downloads are stored per plugin under their file names, so names must not collide.
        let mut names = HashSet::new();
        for font in &self.contributes.fonts {
            font.validate()?;
            for file in &font.files {
                if !names.insert(file.name().to_ascii_lowercase()) {
                    return Err(ManifestError::Font {
                        family: font.family.clone(),
                        reason: format!("`{}` is named twice in this plugin", file.name()),
                    });
                }
            }
        }
        if let Some(sound) = self.contributes.sounds
            && (!(50..=2000).contains(&sound.pitch)
                || !(15..=150).contains(&sound.decay_ms)
                || sound.brightness > 100)
        {
            return Err(ManifestError::Syntax(
                "sounds require pitch 50..2000, decay_ms 15..150 and brightness 0..100".into(),
            ));
        }
        if let Some(localization) = &self.contributes.localization {
            let fail = |reason: String| ManifestError::Localization {
                locale: localization.locale.clone(),
                reason,
            };
            if !language_tag(&localization.locale) {
                return Err(fail(
                    "locale must be a language tag such as `de` or `pt-BR`".into(),
                ));
            }
            if !relative(&localization.strings)
                || !localization.strings.to_ascii_lowercase().ends_with(".toml")
            {
                return Err(fail(
                    "strings must be a relative .toml file inside the plugin".into(),
                ));
            }
        }
        let mut tab_ids = HashSet::new();
        for tab in &self.contributes.tabs {
            let fail = |reason: &str| ManifestError::Tab {
                id: tab.id.clone(),
                reason: reason.into(),
            };
            if !kebab(&tab.id) {
                return Err(fail("id must be kebab-case"));
            }
            if !tab_ids.insert(&tab.id) {
                return Err(fail("id is declared twice"));
            }
            if tab.name.trim().is_empty() {
                return Err(fail("name must not be empty"));
            }
            if !relative(&tab.wasm) || !tab.wasm.to_ascii_lowercase().ends_with(".wasm") {
                return Err(fail("wasm must be a relative .wasm file inside the plugin"));
            }
            if let Some(icon) = &tab.icon
                && (!relative(icon) || !(icon.ends_with(".svg") || icon.ends_with(".png")))
            {
                return Err(ManifestError::Icon(icon.clone()));
            }
            if !self.permissions.contains(&Permission::CustomTabs) {
                return Err(fail("requires the `custom_tabs` permission"));
            }
            if let Some(tick) = tab.tick_ms {
                if !(16..=60_000).contains(&tick) {
                    return Err(fail("tick_ms must be between 16 and 60000"));
                }
                if !self.permissions.contains(&Permission::Timers) {
                    return Err(fail("tick_ms requires the `timers` permission"));
                }
            }
        }
        let mut bar_search_ids = HashSet::new();
        for search in &self.contributes.bar_searches {
            let fail = |reason: &str| ManifestError::BarSearch {
                id: search.id.clone(),
                reason: reason.into(),
            };
            if !kebab(&search.id) {
                return Err(fail("id must be kebab-case"));
            }
            if !bar_search_ids.insert(&search.id) {
                return Err(fail("id is declared twice"));
            }
            if search.name.trim().is_empty() {
                return Err(fail("name must not be empty"));
            }
            if let Some(icon) = &search.icon
                && (!relative(icon) || !(icon.ends_with(".svg") || icon.ends_with(".png")))
            {
                return Err(ManifestError::Icon(icon.clone()));
            }
            if !relative(&search.wasm) || !search.wasm.to_ascii_lowercase().ends_with(".wasm") {
                return Err(fail("wasm must be a relative .wasm file inside the plugin"));
            }
        }
        let mut runtime_ids = HashSet::new();
        for runtime in &self.contributes.runtimes {
            let fail = |reason: &str| ManifestError::Runtime {
                id: runtime.id.clone(),
                reason: reason.into(),
            };
            if !kebab(&runtime.id) || !runtime_ids.insert(&runtime.id) {
                return Err(fail("id must be kebab-case and unique"));
            }
            if runtime.name.trim().is_empty() || runtime.packages.is_empty() {
                return Err(fail("needs a name and at least one package"));
            }
            let mut targets = HashSet::new();
            for package in &runtime.packages {
                let target = Platform {
                    os: package.os,
                    arch: Some(package.arch),
                };
                let member = package.member.as_deref().unwrap_or_default();
                let program = member.rsplit('/').next().unwrap_or_default();
                if !self.supports(target)
                    || !targets.insert((package.os, package.arch))
                    || package.member.is_none()
                    || package.entry.is_some()
                    || !package.valid_source()
                    || member.contains('\\')
                    || (package.os == Os::Windows) != program.ends_with(".exe")
                    || !package.runtime_sha256.as_deref().is_some_and(valid_pin)
                {
                    return Err(fail("has invalid or ambiguous packages"));
                }
            }
        }
        let mut tool_ids = HashSet::new();
        for tool in &self.contributes.tools {
            let fail = |reason: &str| ManifestError::Tool {
                id: tool.id.clone(),
                reason: reason.into(),
            };
            if !kebab(&tool.id) || !tool_ids.insert(&tool.id) {
                return Err(fail("id must be kebab-case and unique"));
            }
            if tool.name.trim().is_empty() || tool.packages.is_empty() {
                return Err(fail("needs a name and at least one package"));
            }
            let mut targets = HashSet::new();
            for package in &tool.packages {
                let target = Platform {
                    os: package.os,
                    arch: Some(package.arch),
                };
                if !self.supports(target)
                    || !targets.insert((package.os, package.arch))
                    || !package.valid_source()
                    || package.member.as_deref().is_some_and(|m| m.contains('\\'))
                    || package.runtime_sha256.is_some()
                    || package.entry.is_some()
                {
                    return Err(fail("has invalid or ambiguous packages"));
                }
            }
        }
        let mut model_ids = HashSet::new();
        let mut files = HashSet::new();
        for model in &self.contributes.models {
            model.validate()?;
            if !model_ids.insert(&model.id) || !files.insert(model.file_name().to_lowercase()) {
                return Err(ManifestError::Model {
                    id: model.id.clone(),
                    reason: "id and file name must be unique in this plugin".into(),
                });
            }
        }
        Ok(())
    }

    /// Whether the plugin may load on `platform`.
    pub fn supports(&self, platform: Platform) -> bool {
        let Compatibility { os, arch } = &self.compatibility;
        os.contains(&platform.os)
            && (arch.is_empty() || platform.arch.is_some_and(|a| arch.contains(&a)))
    }
}

impl ShellSpec {
    /// Whether this shell is offered on `os`, given that its plugin supports it.
    pub fn supports(&self, os: Os) -> bool {
        self.os.is_empty() || self.os.contains(&os)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOWS: Platform = Platform {
        os: Os::Windows,
        arch: Some(Arch::X86_64),
    };
    const LINUX: Platform = Platform {
        os: Os::Linux,
        arch: Some(Arch::Aarch64),
    };

    fn manifest(compatibility: &str, shells: &str) -> String {
        format!(
            "id = \"blitz.test\"\nname = \"Test\"\nversion = \"1.0.0\"\n\
             [compatibility]\n{compatibility}\n{shells}"
        )
    }

    const SHELL: &str = "[[contributes.shells]]\nid = \"sh\"\nname = \"Sh\"\nprogram = \"sh\"";

    const MODEL: &str = "[[contributes.models]]\nid = \"tiny-1.5b\"\nname = \"Tiny\"\n\
        license = \"MIT\"\nruntime = \"blitz.llama-cpp/llama-server\"\n\
        file = \"https://example.com/r/1/tiny.gguf\"\n\
        sha256 = \"0000000000000000000000000000000000000000000000000000000000000000\"\n\
        size = 10\ncontext = 4096\nargs = [\"-ngl\", \"99\"]";

    #[test]
    fn models_cannot_choose_their_file_address_or_network_access() {
        let any = "os = [\"windows\"]";
        let model = Manifest::parse(&manifest(any, MODEL)).expect("valid");
        assert_eq!(model.contributes.models[0].file_name(), "tiny.gguf");
        for (from, to) in [
            ("\"-ngl\", \"99\"", "\"--host\", \"0.0.0.0\""),
            ("\"-ngl\", \"99\"", "\"--port=80\""),
            ("\"-ngl\", \"99\"", "\"-m\", \"other.gguf\""),
            ("\"-ngl\", \"99\"", "\"--connect\""),
            ("\"-ngl\", \"99\"", "\"--hf-repo-v\", \"x\""),
            ("\"-ngl\", \"99\"", "\"--no-ui-mcp-proxy\""),
            (
                "https://example.com/r/1/tiny.gguf",
                "http://example.com/tiny.gguf",
            ),
            (
                "https://example.com/r/1/tiny.gguf",
                "https://example.com/tiny.bin",
            ),
            ("blitz.llama-cpp/llama-server", "llama-server"),
            ("size = 10", "size = 0"),
            ("context = 4096", "context = 64"),
        ] {
            let text = manifest(any, &MODEL.replace(from, to));
            assert!(
                matches!(Manifest::parse(&text), Err(ManifestError::Model { .. })),
                "{to}"
            );
        }
    }

    #[test]
    fn runtimes_pin_a_whole_folder_per_platform() {
        let package = "[[contributes.runtimes]]\nid = \"llama-server\"\nname = \"Server\"\n\
            [[contributes.runtimes.packages]]\nos = \"linux\"\narch = \"aarch64\"\n\
            archive = \"https://example.com/rt.tar.gz\"\nmember = \"rt/llama-server\"\n\
            archive_sha256 = \"1111111111111111111111111111111111111111111111111111111111111111\"\n\
            sha256 = \"2222222222222222222222222222222222222222222222222222222222222222\"\n\
            runtime_sha256 = \"3333333333333333333333333333333333333333333333333333333333333333\"";
        let linux = "os = [\"linux\"]";
        assert!(Manifest::parse(&manifest(linux, package)).is_ok());
        for (from, to) in [
            ("runtime_sha256", "# runtime_sha256"),
            ("rt/llama-server", "../llama-server"),
            ("rt/llama-server", "rt/llama-server.exe"),
            ("https://example.com/rt.tar.gz", "https://example.com/rt.7z"),
        ] {
            let text = manifest(linux, &package.replace(from, to));
            assert!(
                matches!(Manifest::parse(&text), Err(ManifestError::Runtime { .. })),
                "{to}"
            );
        }
        let windows = manifest("os = [\"windows\"]", package);
        assert!(Manifest::parse(&windows).is_err());
    }

    #[test]
    fn a_windows_only_plugin_loads_only_on_windows() {
        let plugin = Manifest::parse(&manifest("os = [\"windows\"]", SHELL)).expect("valid");
        assert!(plugin.supports(WINDOWS));
        assert!(!plugin.supports(LINUX));
    }

    #[test]
    fn architectures_narrow_support_when_listed() {
        let text = manifest("os = [\"windows\", \"linux\"]\narch = [\"x86_64\"]", SHELL);
        let plugin = Manifest::parse(&text).expect("valid");
        assert!(plugin.supports(WINDOWS));
        assert!(!plugin.supports(LINUX));
    }

    #[test]
    fn compatibility_is_required_and_closed() {
        let missing = "id = \"blitz.test\"\nname = \"Test\"\nversion = \"1.0.0\"\n";
        assert!(matches!(
            Manifest::parse(missing),
            Err(ManifestError::Syntax(_))
        ));
        assert_eq!(
            Manifest::parse(&manifest("os = []", SHELL)),
            Err(ManifestError::NoOs)
        );
        let typo = Manifest::parse(&manifest("os = [\"window\"]", SHELL));
        assert!(matches!(typo, Err(ManifestError::Syntax(_))));
    }

    #[test]
    fn a_shell_cannot_claim_an_os_its_plugin_does_not_support() {
        let shell = format!("{SHELL}\nos = [\"macos\"]");
        assert_eq!(
            Manifest::parse(&manifest("os = [\"windows\"]", &shell)),
            Err(ManifestError::ShellOs {
                shell: "sh".into(),
                os: Os::Macos
            })
        );
    }

    #[test]
    fn identities_and_icons_are_checked() {
        let bad_id = manifest("os = [\"linux\"]", SHELL).replace("blitz.test", "Blitz_Test");
        assert!(matches!(
            Manifest::parse(&bad_id),
            Err(ManifestError::PluginId(_))
        ));
        let twice = manifest("os = [\"linux\"]", &format!("{SHELL}\n{SHELL}"));
        assert_eq!(
            Manifest::parse(&twice),
            Err(ManifestError::DuplicateShell("sh".into()))
        );
        let escape = manifest("os = [\"linux\"]", &format!("{SHELL}\nicon = \"../x.svg\""));
        assert!(matches!(
            Manifest::parse(&escape),
            Err(ManifestError::Icon(_))
        ));
        let unknown = manifest("os = [\"linux\"]", &format!("{SHELL}\nquiet = true"));
        assert!(matches!(
            Manifest::parse(&unknown),
            Err(ManifestError::Syntax(_))
        ));
    }

    #[test]
    fn downloaded_fonts_must_be_pinned_and_served_over_https() {
        let hash = "a".repeat(64);
        let font = |archive: &str, sha: &str| {
            manifest(
                "os = [\"linux\"]",
                &format!(
                    "[[contributes.fonts]]\nfamily = \"Mono\"\nkind = \"monospace\"\n\
                     license = \"OFL-1.1\"\n{archive}\nfiles = [{{ path = \"ttf/Mono.ttf\"{sha} }}]"
                ),
            )
        };
        let https = "archive = \"https://example.com/m.zip\"";
        let pinned = format!(", sha256 = \"{hash}\"");
        let plugin = Manifest::parse(&font(https, &pinned)).expect("valid");
        assert_eq!(plugin.contributes.fonts[0].kind, FontKind::Monospace);
        assert!(
            Manifest::parse(&font("", "")).is_ok(),
            "bundled files need no pin"
        );
        let reason = |text: String| match Manifest::parse(&text) {
            Err(ManifestError::Font { reason, .. }) => reason,
            other => panic!("expected a font error, got {other:?}"),
        };
        assert!(reason(font(https, "")).contains("sha256"));
        assert!(reason(font(https, ", sha256 = \"ABC\"")).contains("sha256"));
        let plain = "archive = \"http://example.com/m.zip\"";
        assert!(reason(font(plain, &pinned)).contains("https"));
        let escape = font("", "").replace("ttf/Mono.ttf", "../Mono.ttf");
        assert!(reason(escape).contains("relative"));
        let twice = font("", "").replace(
            "{ path = \"ttf/Mono.ttf\" }",
            "{ path = \"ttf/Mono.ttf\" }, { path = \"otf/mono.TTF\" }",
        );
        assert!(reason(twice).contains("twice"));
    }

    #[test]
    fn tools_are_pinned_archives_or_programs_downloaded_as_they_are() {
        let (a, b) = ("a".repeat(64), "b".repeat(64));
        let tool = format!(
            "[[contributes.tools]]\nid = \"eza\"\nname = \"eza\"\n\
             [[contributes.tools.packages]]\nos = \"linux\"\narch = \"x86_64\"\n\
             archive = \"https://example.com/eza.tgz\"\narchive_sha256 = \"{a}\"\n\
             member = \"eza\"\nsha256 = \"{b}\"\n\
             [[contributes.tools.packages]]\nos = \"linux\"\narch = \"aarch64\"\n\
             archive = \"https://example.com/eza-arm64\"\nsha256 = \"{b}\""
        );
        let linux = "os = [\"linux\"]";
        let plugin = Manifest::parse(&manifest(linux, &tool)).expect("valid");
        let packages = &plugin.contributes.tools[0].packages;
        assert_eq!(packages[0].archive_member(), Some((a.as_str(), "eza")));
        assert_eq!(packages[1].archive_member(), None);
        for (from, to) in [
            ("id = \"eza\"", "id = \"Eza\""),
            ("archive_sha256", "# archive_sha256"),
            ("member = \"eza\"", "# member"),
            ("member = \"eza\"", "member = \"../eza\""),
            ("eza.tgz", "eza.7z"),
            (
                "https://example.com/eza-arm64",
                "http://example.com/eza-arm64",
            ),
            (
                "https://example.com/eza-arm64",
                "https://example.com/eza?raw",
            ),
            (
                "member = \"eza\"",
                "member = \"eza\"\nruntime_sha256 = \"{a}\"",
            ),
            ("arch = \"aarch64\"", "arch = \"x86_64\""),
        ] {
            let text = manifest(linux, &tool.replace(from, to));
            assert!(
                matches!(Manifest::parse(&text), Err(ManifestError::Tool { .. })),
                "{to}"
            );
        }
        assert!(Manifest::parse(&manifest("os = [\"windows\"]", &tool)).is_err());
    }

    #[test]
    fn a_portable_shell_runs_its_entry_and_unpacks_layers() {
        let (a, b, c) = ("a".repeat(64), "b".repeat(64), "c".repeat(64));
        let shell = format!(
            "[[contributes.shells]]\nid = \"xonsh\"\nname = \"Xonsh\"\n\
             [[contributes.shells.packages]]\nos = \"linux\"\narch = \"x86_64\"\n\
             archive = \"https://example.com/python.tar.gz\"\narchive_sha256 = \"{a}\"\n\
             member = \"python/bin/python3.13\"\nentry = \"python/bin/xonsh\"\n\
             sha256 = \"{b}\"\nruntime_sha256 = \"{c}\"\n\
             [[contributes.shells.layers]]\n\
             archive = \"https://example.com/xonsh-1-py3-none-any.whl\"\n\
             archive_sha256 = \"{a}\"\ninto = \"site\""
        );
        let linux = "os = [\"linux\"]";
        let plugin = Manifest::parse(&manifest(linux, &shell)).expect("valid");
        let package = &plugin.contributes.shells[0].packages[0];
        assert_eq!(package.program(), Some("python/bin/xonsh"));
        for (from, to) in [
            // The program must carry the shell's name, inside the runtime.
            ("entry = \"python/bin/xonsh\"", ""),
            ("python/bin/xonsh", "python/bin/python"),
            ("python/bin/xonsh", "../xonsh"),
            (
                "entry = \"python/bin/xonsh\"",
                "entry = \"python/bin/python3.13\"",
            ),
            // Entries and layers need a portable runtime.
            ("runtime_sha256", "# runtime_sha256"),
            ("into = \"site\"", "into = \"../site\""),
            ("into = \"site\"", "into = \"site/\""),
            ("xonsh-1-py3-none-any.whl", "xonsh.egg"),
        ] {
            let text = manifest(linux, &shell.replace(from, to));
            assert!(
                matches!(Manifest::parse(&text), Err(ManifestError::Package(_))),
                "{to}"
            );
        }
        let windows = shell
            .replace("os = \"linux\"", "os = \"windows\"")
            .replace("python/bin/xonsh", "python/xonsh.exe");
        assert!(Manifest::parse(&manifest("os = [\"windows\"]", &windows)).is_ok());
    }

    #[test]
    fn program_takes_one_name_or_a_list() {
        let list = SHELL.replace("program = \"sh\"", "program = [\"/bin/zsh\", \"sh\"]");
        let plugin = Manifest::parse(&manifest("os = [\"linux\"]", &list)).expect("valid");
        assert_eq!(plugin.contributes.shells[0].program, ["/bin/zsh", "sh"]);
    }
}
