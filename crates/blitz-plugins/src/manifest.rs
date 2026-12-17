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
    /// Arguments after the program.
    #[serde(default)]
    pub args: Vec<String>,
    /// Extra environment.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

/// A pinned, platform-specific shell program in a release archive.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Package {
    /// Target operating system.
    pub os: Os,
    /// Target processor.
    pub arch: Arch,
    /// HTTPS URL for a ZIP or gzip-compressed tar archive.
    pub archive: String,
    /// SHA-256 of the entire release archive.
    pub archive_sha256: String,
    /// Exact path of the executable in the release.
    pub member: String,
    /// Full file tree digest for a portable runtime with adjacent libraries.
    #[serde(default)]
    pub runtime_sha256: Option<String>,
    /// SHA-256 of the uncompressed executable.
    pub sha256: String,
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
                if !shell.program.is_empty()
                    || !self.supports(target)
                    || !shell.supports(package.os)
                    || !targets.insert((package.os, package.arch))
                    || !package.archive.starts_with("https://")
                    || !(package.archive.ends_with(".zip") || package.archive.ends_with(".tar.gz"))
                    || !relative(&package.member)
                    || !valid_pin(&package.archive_sha256)
                    || !valid_pin(&package.sha256)
                    || package.runtime_sha256.as_ref().is_some_and(|pin| {
                        !valid_pin(pin)
                            || package.member
                                != if package.os == Os::Windows {
                                    format!("{}.exe", shell.id)
                                } else {
                                    shell.id.clone()
                                }
                    })
                {
                    return Err(ManifestError::Package(shell.id.clone()));
                }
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
    fn program_takes_one_name_or_a_list() {
        let list = SHELL.replace("program = \"sh\"", "program = [\"/bin/zsh\", \"sh\"]");
        let plugin = Manifest::parse(&manifest("os = [\"linux\"]", &list)).expect("valid");
        assert_eq!(plugin.contributes.shells[0].program, ["/bin/zsh", "sh"]);
    }
}
