//! Declarative plugins and the shells, fonts and themes they contribute.
//!
//! A plugin is a directory with a `plugin.toml` and the files it names, such as icons. It is
//! data only. Each manifest must declare the operating systems it supports, and a plugin that
//! does not support the running platform contributes nothing. Shells whose program is not
//! installed are left out unless they supply a managed package for this platform. A font ships
//! inside its plugin or names a zip archive and the SHA-256 of each file to take from it, so
//! it can be downloaded the first time it is used. A localization plugin contributes one
//! language tag and a TOML string table whose nested sections flatten to dotted message keys.
//!
//! The bundled plugins live in the repository's `plugins` directory and are compiled in.

pub mod install;
mod manifest;
pub mod open_command;
mod platform;
pub mod theme;
pub mod wasm;
pub use theme::Theme;

use std::{
    borrow::Cow,
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

pub use blitz_core::Launch;
pub use manifest::{
    Compatibility, Contributions, FontFileSpec, FontKind, FontSpec, LocalizationSpec, Manifest,
    ManifestError, ModelSpec, Package, Permission, RuntimeSpec, ShellSpec, SoundSpec, TabSpec,
};
pub use platform::{Arch, Os, Platform};

/// A plugin compiled into Blitz: its manifest and the files it ships.
#[derive(Clone, Copy, Debug)]
pub struct Bundle {
    /// The `plugin.toml` text.
    pub manifest: &'static str,
    /// Files by path relative to the plugin directory.
    pub files: &'static [(&'static str, &'static [u8])],
}

/// Plugins shipped with Blitz, in menu order.
pub const BUNDLED: &[Bundle] = &[
    Bundle {
        manifest: include_str!("../../../plugins/blitz.sounds/plugin.toml"),
        files: &[],
    },
    Bundle {
        manifest: include_str!("../../../plugins/blitz.wood/plugin.toml"),
        files: &[],
    },
    Bundle {
        manifest: include_str!("../../../plugins/blitz.dark/plugin.toml"),
        files: &[],
    },
    Bundle {
        manifest: include_str!("../../../plugins/blitz.light/plugin.toml"),
        files: &[],
    },
    Bundle {
        manifest: include_str!("../../../plugins/blitz.textmate-twilight/plugin.toml"),
        files: &[],
    },
    Bundle {
        manifest: include_str!("../../../plugins/blitz.textmate-mac-classic/plugin.toml"),
        files: &[],
    },
    Bundle {
        manifest: include_str!("../../../plugins/blitz.atom-one-dark/plugin.toml"),
        files: &[],
    },
    Bundle {
        manifest: include_str!("../../../plugins/blitz.atom-one-light/plugin.toml"),
        files: &[],
    },
    Bundle {
        manifest: include_str!("../../../plugins/blitz.jetbrains-darcula/plugin.toml"),
        files: &[],
    },
    Bundle {
        manifest: include_str!("../../../plugins/blitz.jetbrains-intellij-light/plugin.toml"),
        files: &[],
    },
    Bundle {
        manifest: include_str!("../../../plugins/blitz.neovim-tokyo-night/plugin.toml"),
        files: &[],
    },
    Bundle {
        manifest: include_str!("../../../plugins/blitz.neovim-tokyo-night-storm/plugin.toml"),
        files: &[],
    },
    Bundle {
        manifest: include_str!("../../../plugins/blitz.neovim-tokyo-night-day/plugin.toml"),
        files: &[],
    },
    Bundle {
        manifest: include_str!("../../../plugins/blitz.vs-code-dark-plus/plugin.toml"),
        files: &[],
    },
    Bundle {
        manifest: include_str!("../../../plugins/blitz.vs-code-light-plus/plugin.toml"),
        files: &[],
    },
    Bundle {
        manifest: include_str!("../../../plugins/blitz.vs-code-dark-modern/plugin.toml"),
        files: &[],
    },
    Bundle {
        manifest: include_str!("../../../plugins/blitz.campbell/plugin.toml"),
        files: &[],
    },
    Bundle {
        manifest: include_str!("../../../plugins/blitz.ubuntu/plugin.toml"),
        files: &[],
    },
    Bundle {
        manifest: include_str!("../../../plugins/blitz.macos-basic/plugin.toml"),
        files: &[],
    },
    Bundle {
        manifest: include_str!("../../../plugins/blitz.monokai/plugin.toml"),
        files: &[],
    },
    Bundle {
        manifest: include_str!("../../../plugins/blitz.mariana/plugin.toml"),
        files: &[],
    },
    Bundle {
        manifest: include_str!("../../../plugins/blitz.breakers/plugin.toml"),
        files: &[],
    },
    Bundle {
        manifest: include_str!("../../../plugins/blitz.sixteen/plugin.toml"),
        files: &[],
    },
    Bundle {
        manifest: include_str!("../../../plugins/blitz.celeste/plugin.toml"),
        files: &[],
    },
    Bundle {
        manifest: include_str!("../../../plugins/blitz.xcode-dark/plugin.toml"),
        files: &[],
    },
    Bundle {
        manifest: include_str!("../../../plugins/blitz.xcode-light/plugin.toml"),
        files: &[],
    },
    Bundle {
        manifest: include_str!("../../../plugins/blitz.xcode-midnight/plugin.toml"),
        files: &[],
    },
    Bundle {
        manifest: include_str!("../../../plugins/blitz.xcode-bare/plugin.toml"),
        files: &[],
    },
    Bundle {
        manifest: include_str!("../../../plugins/blitz.xcode-basic/plugin.toml"),
        files: &[],
    },
    Bundle {
        manifest: include_str!("../../../plugins/blitz.xcode-civic/plugin.toml"),
        files: &[],
    },
    Bundle {
        manifest: include_str!("../../../plugins/blitz.xcode-classic-dark/plugin.toml"),
        files: &[],
    },
    Bundle {
        manifest: include_str!("../../../plugins/blitz.xcode-classic-light/plugin.toml"),
        files: &[],
    },
    Bundle {
        manifest: include_str!("../../../plugins/blitz.xcode-dusk/plugin.toml"),
        files: &[],
    },
    Bundle {
        manifest: include_str!("../../../plugins/blitz.xcode-high-contrast-dark/plugin.toml"),
        files: &[],
    },
    Bundle {
        manifest: include_str!("../../../plugins/blitz.xcode-high-contrast-light/plugin.toml"),
        files: &[],
    },
    Bundle {
        manifest: include_str!("../../../plugins/blitz.xcode-low-key/plugin.toml"),
        files: &[],
    },
    Bundle {
        manifest: include_str!("../../../plugins/blitz.xcode-presentation-dark/plugin.toml"),
        files: &[],
    },
    Bundle {
        manifest: include_str!("../../../plugins/blitz.xcode-presentation-light/plugin.toml"),
        files: &[],
    },
    Bundle {
        manifest: include_str!("../../../plugins/blitz.xcode-printing/plugin.toml"),
        files: &[],
    },
    Bundle {
        manifest: include_str!("../../../plugins/blitz.xcode-spartan/plugin.toml"),
        files: &[],
    },
    Bundle {
        manifest: include_str!("../../../plugins/blitz.xcode-sunset/plugin.toml"),
        files: &[],
    },
    Bundle {
        manifest: include_str!("../../../plugins/blitz.de/plugin.toml"),
        files: &[(
            "strings.toml",
            include_bytes!("../../../plugins/blitz.de/strings.toml"),
        )],
    },
    Bundle {
        manifest: include_str!("../../../plugins/blitz.powershell/plugin.toml"),
        files: &[
            (
                "pwsh.png",
                include_bytes!("../../../plugins/blitz.powershell/pwsh.png"),
            ),
            (
                "windows-powershell.png",
                include_bytes!("../../../plugins/blitz.powershell/windows-powershell.png"),
            ),
        ],
    },
    Bundle {
        manifest: include_str!("../../../plugins/blitz.command-prompt/plugin.toml"),
        files: &[(
            "cmd.png",
            include_bytes!("../../../plugins/blitz.command-prompt/cmd.png"),
        )],
    },
    Bundle {
        manifest: include_str!("../../../plugins/blitz.nushell/plugin.toml"),
        files: &[(
            "nu.svg",
            include_bytes!("../../../plugins/blitz.nushell/nu.svg"),
        )],
    },
    Bundle {
        manifest: include_str!("../../../plugins/blitz.geist/plugin.toml"),
        files: &[(
            "Geist.ttf",
            include_bytes!("../../../plugins/blitz.geist/Geist.ttf"),
        )],
    },
    Bundle {
        manifest: include_str!("../../../plugins/blitz.geist-mono/plugin.toml"),
        files: &[(
            "GeistMono.ttf",
            include_bytes!("../../../plugins/blitz.geist-mono/GeistMono.ttf"),
        )],
    },
    Bundle {
        manifest: include_str!("../../../plugins/blitz.jetbrains-mono/plugin.toml"),
        files: &[],
    },
    Bundle {
        manifest: include_str!("../../../plugins/blitz.cascadia-mono/plugin.toml"),
        files: &[],
    },
    Bundle {
        manifest: include_str!("../../../plugins/blitz.zed-mono/plugin.toml"),
        files: &[],
    },
    Bundle {
        manifest: include_str!("../../../plugins/blitz.iosevka/plugin.toml"),
        files: &[],
    },
    Bundle {
        manifest: include_str!("../../../plugins/blitz.ibm-plex-mono/plugin.toml"),
        files: &[],
    },
    Bundle {
        manifest: include_str!("../../../plugins/blitz.fira-code/plugin.toml"),
        files: &[],
    },
    Bundle {
        manifest: include_str!("../../../plugins/blitz.nerd-font-symbols/plugin.toml"),
        files: &[],
    },
    Bundle {
        manifest: include_str!("../../../plugins/blitz.llama-cpp/plugin.toml"),
        files: &[],
    },
    Bundle {
        manifest: include_str!("../../../plugins/blitz.nanbeige/plugin.toml"),
        files: &[],
    },
    Bundle {
        manifest: include_str!("../../../plugins/blitz.snake/plugin.toml"),
        files: &[
            (
                "snake.svg",
                include_bytes!("../../../plugins/blitz.snake/snake.svg"),
            ),
            (
                "snake.wasm",
                include_bytes!("../../../plugins/blitz.snake/snake.wasm"),
            ),
        ],
    },
    Bundle {
        manifest: include_str!("../../../plugins/blitz.sqlite-browser/plugin.toml"),
        files: &[
            (
                "database.svg",
                include_bytes!("../../../plugins/blitz.sqlite-browser/database.svg"),
            ),
            (
                "sqlite-browser.wasm",
                include_bytes!("../../../plugins/blitz.sqlite-browser/sqlite-browser.wasm"),
            ),
        ],
    },
];

/// How an icon's bytes are encoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IconFormat {
    /// Scalable artwork, drawn in its own colors.
    Svg,
    /// A bitmap, ideally 32 px so it stays sharp at 16 px on 2x displays.
    Png,
}

/// A shell's logo, shown in full color.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Icon {
    /// The encoding, from the file extension.
    pub format: IconFormat,
    /// The file contents.
    pub bytes: &'static [u8],
}

/// A shell that can start on this machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shell {
    /// `plugin-id/shell-id`, unique across plugins.
    pub id: String,
    /// Name for menus and tab titles.
    pub name: String,
    /// The shell's logo, if the plugin ships one.
    pub icon: Option<Icon>,
    /// The resolved program, arguments and environment.
    pub launch: Launch,
    /// Installation to prepare before handing a launch to the server.
    pub managed: Option<ManagedProgram>,
}

/// Private program and writable profile. Only the program path changes across updates.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManagedProgram {
    package: Package,
    program: PathBuf,
    profile: PathBuf,
}

impl ManagedProgram {
    /// Download or verify the executable and ensure its profile exists. May block.
    pub fn prepare(&self) -> Result<(), blitz_fetch::Error> {
        let package = &self.package;
        blitz_fetch::install_executable(
            &self.program,
            blitz_fetch::Asset {
                url: &package.archive,
                member: None,
                sha256: &package.archive_sha256,
            },
            blitz_fetch::Member {
                path: &package.member,
                sha256: &package.sha256,
            },
            package.runtime_sha256.as_deref(),
        )?;
        std::fs::create_dir_all(&self.profile).map_err(blitz_fetch::Error::Io)
    }
}

/// A program that serves language models, installed privately for this platform.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelRuntime {
    /// `plugin-id/runtime-id`, which models refer to.
    pub id: String,
    /// Name for settings.
    pub name: String,
    package: Package,
    program: PathBuf,
}

impl ModelRuntime {
    /// The server program, inside the folder of its verified runtime.
    pub fn program(&self) -> &Path {
        &self.program
    }

    /// Download or verify the runtime. May block.
    pub fn prepare(&self) -> Result<(), blitz_fetch::Error> {
        self.prepare_cancellable(&blitz_fetch::Cancel::new())
    }

    /// Cancel a pending runtime download or wait for the installer lock.
    pub fn prepare_cancellable(
        &self,
        cancel: &blitz_fetch::Cancel,
    ) -> Result<(), blitz_fetch::Error> {
        let package = &self.package;
        blitz_fetch::install_executable_cancellable(
            &self.program,
            blitz_fetch::Asset {
                url: &package.archive,
                member: None,
                sha256: &package.archive_sha256,
            },
            blitz_fetch::Member {
                path: &package.member,
                sha256: &package.sha256,
            },
            package.runtime_sha256.as_deref(),
            cancel,
        )
    }
}

/// A language model a plugin offers, downloaded the first time it runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Model {
    /// The plugin that offers it, which also names its download folder.
    pub plugin: String,
    /// `plugin-id/model-id`, which settings refer to.
    pub id: String,
    /// The declaration: file, pin, runtime and arguments.
    pub spec: ModelSpec,
}

/// A font family a plugin offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Font {
    /// The plugin that offers it, which also names its download folder.
    pub plugin: String,
    /// The family name settings refer to.
    pub family: String,
    /// What the family is for.
    pub kind: FontKind,
    /// SPDX license expression of the font files.
    pub license: String,
    /// Where the files come from.
    pub source: FontSource,
}

/// Where a font's files come from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FontSource {
    /// Shipped inside Blitz.
    Bundled(Vec<&'static [u8]>),
    /// Taken from a zip archive the first time the family is used.
    Download {
        /// The `https` URL of the archive.
        archive: String,
        /// The files inside it.
        files: Vec<PinnedFile>,
    },
}

/// A file inside an archive and the SHA-256 it must have.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PinnedFile {
    /// The path inside the archive.
    pub path: String,
    /// Lowercase hex SHA-256.
    pub sha256: String,
}

/// Interface strings for one language, contributed by a plugin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Locale {
    /// The plugin that supplies the strings.
    pub plugin: String,
    /// The language tag, such as `de`.
    pub locale: String,
    /// The language's name in its own language, from the plugin.
    pub name: String,
    /// Translations by message key.
    pub strings: BTreeMap<String, String>,
}

/// Why a plugin contributes nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Skip {
    /// The manifest is malformed.
    Invalid(ManifestError),
    /// The plugin does not declare support for this platform.
    Unsupported,
}

/// Where a plugin came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PluginSource {
    /// Compiled into Blitz.
    Bundled,
    /// Installed by the user under `<data_dir>/plugins/<id>`.
    Installed {
        /// On-disk directory holding `plugin.toml` and its assets.
        dir: PathBuf,
        /// Optional GitHub repository label such as `owner/repo`.
        repo: Option<String>,
    },
}

/// Summary metadata for a loaded plugin, shown in Settings -> Plugins.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginInfo {
    /// Namespaced plugin id such as `blitz.snake`.
    pub id: String,
    /// Human-readable plugin name.
    pub name: String,
    /// Semantic version string.
    pub version: String,
    /// Short description from `plugin.toml`.
    pub description: String,
    /// Where the plugin was loaded from.
    pub source: PluginSource,
    /// Explicit permissions requested by the plugin manifest.
    pub permissions: Vec<Permission>,
    /// Whether this plugin contributes executable WebAssembly tabs.
    pub is_wasm: bool,
    /// Optional SVG/PNG icon bytes for the plugin itself (taken from its first tab or shell).
    pub icon: Option<OwnedIcon>,
}

impl PluginInfo {
    /// Whether this plugin was shipped inside Blitz.
    pub fn is_bundled(&self) -> bool {
        matches!(self.source, PluginSource::Bundled)
    }
}

/// An icon whose bytes may come from either a bundled asset or an installed plugin on disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnedIcon {
    /// The encoding, from the file extension.
    pub format: IconFormat,
    /// The file contents.
    pub bytes: Cow<'static, [u8]>,
}

/// A custom non-terminal tab contributed by a WebAssembly plugin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginTab {
    /// `plugin-id/tab-id`, unique across plugins.
    pub id: String,
    /// Owning plugin id (e.g. `blitz.snake`).
    pub plugin_id: String,
    /// Display name in the new-tab popover and tab strip.
    pub name: String,
    /// Optional tab icon (e.g. a 15 px Radix-style SVG).
    pub icon: Option<OwnedIcon>,
    /// Raw WebAssembly module bytes.
    pub wasm: Arc<[u8]>,
    /// Optional tick interval in milliseconds.
    pub tick_ms: Option<u32>,
    /// Permissions declared by the owning plugin.
    pub permissions: Vec<Permission>,
    /// Whether the owning plugin is bundled.
    pub bundled: bool,
}

/// The contributions of loaded plugins and the plugins that were left out.
#[derive(Clone, Debug, Default)]
pub struct Catalog {
    /// Loaded plugin metadata, in discovery order.
    pub plugins: Vec<PluginInfo>,
    /// Installed shells, in plugin and declaration order.
    pub shells: Vec<Shell>,
    /// Custom WebAssembly tabs, in plugin and declaration order.
    pub tabs: Vec<PluginTab>,
    /// Font families, in plugin and declaration order, whether downloaded yet or not.
    pub fonts: Vec<Font>,
    /// Named palettes, in plugin order.
    pub themes: Vec<(String, Theme)>,
    /// Tab sound profiles by plugin name.
    pub sounds: Vec<(String, SoundSpec)>,
    /// Interface translations, in plugin order.
    pub locales: Vec<Locale>,
    /// Model runtimes with a package for this platform.
    pub runtimes: Vec<ModelRuntime>,
    /// Language models, in plugin and declaration order, whether downloaded yet or not.
    pub models: Vec<Model>,
    /// Plugins that contribute nothing here, by id or, if unparsable, by position.
    pub skipped: Vec<(String, Skip)>,
}

impl Catalog {
    /// The bundled plugins on this machine.
    pub fn bundled() -> Self {
        Self::load(BUNDLED, Platform::current(), |candidate| {
            resolve(
                candidate,
                |name| std::env::var(name).ok(),
                |path| path.is_file(),
            )
        })
    }

    /// Bundled plugins plus any user-installed plugins from `<data_dir>/plugins/`. Plugins that
    /// `enabled` rejects stay listed without adding themes or sounds.
    pub fn load_all(enabled: impl Fn(&str) -> bool) -> Self {
        let mut catalog = Self::bundled();
        if let Some(dir) = install::plugins_dir() {
            catalog.load_dir(&dir, Platform::current(), enabled);
        }
        catalog
    }

    /// Loads installed plugins from `dir` into this catalog.
    pub fn load_dir(&mut self, dir: &Path, platform: Platform, enabled: impl Fn(&str) -> bool) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        let mut dirs: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.is_dir()
                    && p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| !n.starts_with('.'))
            })
            .collect();
        dirs.sort();
        for plugin_dir in dirs {
            let manifest_path = plugin_dir.join("plugin.toml");
            let Ok(text) = fs::read_to_string(&manifest_path) else {
                continue;
            };
            let manifest = match Manifest::parse(&text) {
                Ok(manifest) => manifest,
                Err(err) => {
                    let label = plugin_dir
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("installed")
                        .to_owned();
                    self.skipped.push((label, Skip::Invalid(err)));
                    continue;
                }
            };
            if !manifest.supports(platform) {
                self.skipped.push((manifest.id, Skip::Unsupported));
                continue;
            }
            let repo = install::read_source_meta(&plugin_dir).map(|m| m.repo);
            let source = PluginSource::Installed {
                dir: plugin_dir.clone(),
                repo,
            };
            let active = enabled(&manifest.id);
            let (tabs, plugin_icon, is_wasm) = if active {
                match load_disk_tabs(&plugin_dir, &manifest, false) {
                    Ok(tabs) => {
                        let icon = tabs.first().and_then(|t| t.icon.clone());
                        let is_wasm = !tabs.is_empty();
                        (tabs, icon, is_wasm)
                    }
                    Err(err) => {
                        self.skipped.push((manifest.id, Skip::Invalid(err)));
                        continue;
                    }
                }
            } else {
                (Vec::new(), None, !manifest.contributes.tabs.is_empty())
            };
            self.plugins.push(PluginInfo {
                id: manifest.id.clone(),
                name: manifest.name.clone(),
                version: manifest.version.clone(),
                description: manifest.description.clone(),
                source,
                permissions: manifest.permissions.clone(),
                is_wasm,
                icon: plugin_icon,
            });
            self.tabs.extend(tabs);
            if !active {
                continue;
            }
            if let Some(sounds) = manifest.contributes.sounds {
                self.sounds.push((manifest.name.clone(), sounds));
            }
            if let Some(theme) = manifest.contributes.theme {
                self.themes.push((manifest.name.clone(), theme));
            }
        }
    }

    /// Loads plugins for `platform`, resolving each program candidate with `program`.
    pub fn load(
        bundles: &[Bundle],
        platform: Platform,
        program: impl Fn(&str) -> Option<PathBuf>,
    ) -> Self {
        let mut catalog = Self::default();
        for (index, bundle) in bundles.iter().enumerate() {
            let manifest = match Manifest::parse(bundle.manifest) {
                Ok(manifest) => manifest,
                Err(err) => {
                    let label = format!("bundled plugin {index}");
                    catalog.skipped.push((label, Skip::Invalid(err)));
                    continue;
                }
            };
            if !manifest.supports(platform) {
                catalog.skipped.push((manifest.id, Skip::Unsupported));
                continue;
            }
            match contributions(bundle, &manifest, platform, &program) {
                Ok(loaded) => {
                    let plugin_icon =
                        loaded
                            .tabs
                            .first()
                            .and_then(|t| t.icon.clone())
                            .or_else(|| {
                                loaded.shells.first().and_then(|s| {
                                    s.icon.map(|ic| OwnedIcon {
                                        format: ic.format,
                                        bytes: Cow::Borrowed(ic.bytes),
                                    })
                                })
                            });
                    let is_wasm = !loaded.tabs.is_empty();
                    catalog.plugins.push(PluginInfo {
                        id: manifest.id.clone(),
                        name: manifest.name.clone(),
                        version: manifest.version.clone(),
                        description: manifest.description.clone(),
                        source: PluginSource::Bundled,
                        permissions: manifest.permissions.clone(),
                        is_wasm,
                        icon: plugin_icon,
                    });
                    catalog.shells.extend(loaded.shells);
                    catalog.tabs.extend(loaded.tabs);
                    catalog.fonts.extend(loaded.fonts);
                    catalog.runtimes.extend(loaded.runtimes);
                    catalog
                        .models
                        .extend(manifest.contributes.models.iter().map(|spec| Model {
                            plugin: manifest.id.clone(),
                            id: format!("{}/{}", manifest.id, spec.id),
                            spec: spec.clone(),
                        }));
                    if let Some(sounds) = manifest.contributes.sounds {
                        catalog.sounds.push((manifest.name.clone(), sounds));
                    }
                    if let Some(theme) = manifest.contributes.theme {
                        catalog.themes.push((manifest.name, theme));
                    }
                    if let Some(locale) = loaded.locale {
                        catalog.locales.push(locale);
                    }
                }
                Err(err) => catalog.skipped.push((manifest.id, Skip::Invalid(err))),
            }
        }
        catalog
    }

    /// A complete theme by display name.
    pub fn theme(&self, name: &str) -> Option<&Theme> {
        self.themes
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, t)| t)
    }

    /// The shell with this id.
    pub fn get(&self, id: &str) -> Option<&Shell> {
        self.shells.iter().find(|shell| shell.id == id)
    }

    /// The font with this family name, ignoring case.
    pub fn font(&self, family: &str) -> Option<&Font> {
        self.fonts
            .iter()
            .find(|font| font.family.eq_ignore_ascii_case(family.trim()))
    }

    /// Interface translations for a language tag, ignoring case.
    pub fn locale(&self, locale: &str) -> Option<&Locale> {
        self.locales
            .iter()
            .find(|entry| entry.locale.eq_ignore_ascii_case(locale.trim()))
    }

    /// The models that can run here, because their runtime has a package for this platform.
    pub fn runnable_models(&self) -> impl Iterator<Item = (&Model, &ModelRuntime)> {
        self.models.iter().filter_map(|model| {
            let runtime = self.runtimes.iter().find(|r| r.id == model.spec.runtime)?;
            Some((model, runtime))
        })
    }
}

#[derive(Debug)]
struct LoadedContributions {
    shells: Vec<Shell>,
    tabs: Vec<PluginTab>,
    fonts: Vec<Font>,
    runtimes: Vec<ModelRuntime>,
    locale: Option<Locale>,
}

/// Runtimes with a package for `platform`, installed under their pin like portable shells.
fn runtimes(manifest: &Manifest, platform: Platform) -> Result<Vec<ModelRuntime>, ManifestError> {
    let mut runtimes = Vec::new();
    for spec in &manifest.contributes.runtimes {
        let Some(package) = spec
            .packages
            .iter()
            .find(|p| p.os == platform.os && Some(p.arch) == platform.arch)
        else {
            continue;
        };
        let Some(data) = blitz_fetch::Store::data_dir() else {
            continue;
        };
        let fail = || ManifestError::Runtime {
            id: spec.id.clone(),
            reason: "the data folder has no absolute path".into(),
        };
        let data = std::path::absolute(data).map_err(|_| fail())?;
        let pin = package.runtime_sha256.as_ref().ok_or_else(fail)?;
        let program = data
            .join("downloads")
            .join(&manifest.id)
            .join(&spec.id)
            .join(pin)
            .join(&package.member);
        runtimes.push(ModelRuntime {
            id: format!("{}/{}", manifest.id, spec.id),
            name: spec.name.clone(),
            package: package.clone(),
            program,
        });
    }
    Ok(runtimes)
}

fn load_disk_tabs(
    dir: &Path,
    manifest: &Manifest,
    bundled_flag: bool,
) -> Result<Vec<PluginTab>, ManifestError> {
    let mut tabs = Vec::new();
    for spec in &manifest.contributes.tabs {
        let wasm_path = dir.join(&spec.wasm);
        let wasm = fs::read(&wasm_path).map_err(|_| ManifestError::Tab {
            id: spec.id.clone(),
            reason: format!("the plugin does not ship `{}`", spec.wasm),
        })?;
        let icon = match &spec.icon {
            None => None,
            Some(path) => {
                let bytes =
                    fs::read(dir.join(path)).map_err(|_| ManifestError::Icon(path.clone()))?;
                let format = if path.ends_with(".png") {
                    IconFormat::Png
                } else {
                    IconFormat::Svg
                };
                Some(OwnedIcon {
                    format,
                    bytes: Cow::Owned(bytes),
                })
            }
        };
        tabs.push(PluginTab {
            id: format!("{}/{}", manifest.id, spec.id),
            plugin_id: manifest.id.clone(),
            name: spec.name.clone(),
            icon,
            wasm: Arc::from(wasm),
            tick_ms: spec.tick_ms,
            permissions: manifest.permissions.clone(),
            bundled: bundled_flag,
        });
    }
    Ok(tabs)
}

/// What one supported plugin adds here. A file the manifest names but the bundle lacks makes
/// the whole plugin invalid, so a half-loaded plugin never shows.
fn contributions(
    bundle: &Bundle,
    manifest: &Manifest,
    platform: Platform,
    program: &impl Fn(&str) -> Option<PathBuf>,
) -> Result<LoadedContributions, ManifestError> {
    let mut shells = Vec::new();
    for spec in &manifest.contributes.shells {
        if !spec.supports(platform.os) {
            continue;
        }
        let icon = match &spec.icon {
            None => None,
            Some(path) => {
                Some(icon(bundle, path).ok_or_else(|| ManifestError::Icon(path.clone()))?)
            }
        };
        let mut args = spec.args.clone();
        let mut env = spec.env.clone();
        let (path, managed) = if spec.packages.is_empty() {
            let Some(path) = spec.program.iter().find_map(|p| program(p)) else {
                continue;
            };
            (path, None)
        } else {
            let Some(package) = spec
                .packages
                .iter()
                .find(|p| p.os == platform.os && Some(p.arch) == platform.arch)
            else {
                continue;
            };
            let Some(data) = blitz_fetch::Store::data_dir() else {
                continue;
            };
            let data =
                std::path::absolute(data).map_err(|_| ManifestError::Package(spec.id.clone()))?;
            let root = data.join("downloads").join(&manifest.id).join(&spec.id);
            let profile = data.join("profiles").join(&manifest.id).join(&spec.id);
            let name = if platform.os == Os::Windows {
                format!("{}.exe", spec.id)
            } else {
                spec.id.clone()
            };
            let path = root
                .join(package.runtime_sha256.as_ref().unwrap_or(&package.sha256))
                .join(name);
            for arg in args.iter_mut().chain(env.values_mut()) {
                if arg == "${profile}" {
                    *arg = profile
                        .to_str()
                        .ok_or_else(|| ManifestError::Package(spec.id.clone()))?
                        .to_owned();
                }
            }
            (
                path.clone(),
                Some(ManagedProgram {
                    package: package.clone(),
                    program: path,
                    profile,
                }),
            )
        };
        shells.push(Shell {
            id: format!("{}/{}", manifest.id, spec.id),
            name: spec.name.clone(),
            icon,
            managed,
            launch: Launch {
                program: path,
                args,
                env: env.into_iter().collect(),
                cwd: None,
            },
        });
    }
    let mut fonts = Vec::new();
    for spec in &manifest.contributes.fonts {
        let source = match &spec.archive {
            Some(archive) => FontSource::Download {
                archive: archive.clone(),
                files: spec
                    .files
                    .iter()
                    .map(|file| PinnedFile {
                        path: file.path.clone(),
                        sha256: file.sha256.clone().unwrap_or_default(),
                    })
                    .collect(),
            },
            None => FontSource::Bundled(
                spec.files
                    .iter()
                    .map(|file| {
                        bundled(bundle, &file.path).ok_or_else(|| ManifestError::Font {
                            family: spec.family.clone(),
                            reason: format!("the plugin does not ship `{}`", file.path),
                        })
                    })
                    .collect::<Result<_, _>>()?,
            ),
        };
        fonts.push(Font {
            plugin: manifest.id.clone(),
            family: spec.family.clone(),
            kind: spec.kind,
            license: spec.license.clone(),
            source,
        });
    }
    let mut tabs = Vec::new();
    for spec in &manifest.contributes.tabs {
        let wasm = bundled(bundle, &spec.wasm).ok_or_else(|| ManifestError::Tab {
            id: spec.id.clone(),
            reason: format!("the plugin does not ship `{}`", spec.wasm),
        })?;
        let icon = match &spec.icon {
            None => None,
            Some(path) => {
                let ic = icon(bundle, path).ok_or_else(|| ManifestError::Icon(path.clone()))?;
                Some(OwnedIcon {
                    format: ic.format,
                    bytes: Cow::Borrowed(ic.bytes),
                })
            }
        };
        tabs.push(PluginTab {
            id: format!("{}/{}", manifest.id, spec.id),
            plugin_id: manifest.id.clone(),
            name: spec.name.clone(),
            icon,
            wasm: Arc::from(wasm),
            tick_ms: spec.tick_ms,
            permissions: manifest.permissions.clone(),
            bundled: true,
        });
    }
    let locale = manifest
        .contributes
        .localization
        .as_ref()
        .map(|spec| localization(bundle, manifest, spec))
        .transpose()?;
    Ok(LoadedContributions {
        shells,
        tabs,
        fonts,
        runtimes: runtimes(manifest, platform)?,
        locale,
    })
}

/// Parses a localization plugin's string table. Tables nest into dotted keys, so a file can
/// group messages such as `[menu]` while the catalog stays flat.
fn localization(
    bundle: &Bundle,
    manifest: &Manifest,
    spec: &LocalizationSpec,
) -> Result<Locale, ManifestError> {
    let fail = |reason: String| ManifestError::Localization {
        locale: spec.locale.clone(),
        reason,
    };
    let bytes = bundled(bundle, &spec.strings)
        .ok_or_else(|| fail(format!("the plugin does not ship `{}`", spec.strings)))?;
    let text = std::str::from_utf8(bytes)
        .map_err(|err| fail(format!("`{}` is not UTF-8: {err}", spec.strings)))?;
    let table: toml::Table =
        toml::from_str(text).map_err(|err| fail(format!("`{}`: {err}", spec.strings)))?;
    let mut strings = BTreeMap::new();
    flatten(&table, "", &mut strings, &fail)?;
    if strings.is_empty() {
        return Err(fail("the string table is empty".into()));
    }
    Ok(Locale {
        plugin: manifest.id.clone(),
        locale: spec.locale.clone(),
        name: manifest.name.clone(),
        strings,
    })
}

fn flatten(
    table: &toml::Table,
    prefix: &str,
    out: &mut BTreeMap<String, String>,
    fail: &impl Fn(String) -> ManifestError,
) -> Result<(), ManifestError> {
    for (name, value) in table {
        if !message_segment(name) {
            return Err(fail(format!("`{name}` is not a valid message key")));
        }
        let key = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}.{name}")
        };
        match value {
            toml::Value::String(text) if !text.trim().is_empty() => {
                if out.insert(key.clone(), text.clone()).is_some() {
                    return Err(fail(format!("`{key}` is declared twice")));
                }
            }
            toml::Value::String(_) => {
                return Err(fail(format!("`{key}` must not be empty")));
            }
            toml::Value::Table(table) => flatten(table, &key, out, fail)?,
            _ => return Err(fail(format!("`{key}` must be a string"))),
        }
    }
    Ok(())
}

fn message_segment(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

fn bundled(bundle: &Bundle, path: &str) -> Option<&'static [u8]> {
    let path = path.replace('\\', "/");
    bundle
        .files
        .iter()
        .find(|(name, _)| *name == path)
        .map(|&(_, bytes)| bytes)
}

fn icon(bundle: &Bundle, path: &str) -> Option<Icon> {
    let format = if path.ends_with(".png") {
        IconFormat::Png
    } else {
        IconFormat::Svg
    };
    bundled(bundle, path).map(|bytes| Icon { format, bytes })
}

/// Resolves one program candidate. `${NAME}` expands from `var`, and a candidate with an unset
/// variable resolves to nothing. A path must exist. A bare name is searched on `PATH`, adding
/// the `PATHEXT` extensions on Windows.
pub fn resolve(
    candidate: &str,
    var: impl Fn(&str) -> Option<String>,
    exists: impl Fn(&Path) -> bool,
) -> Option<PathBuf> {
    let expanded = expand(candidate, &var)?;
    if expanded.trim().is_empty() {
        return None;
    }
    if expanded.contains(['/', '\\']) {
        let path = PathBuf::from(expanded);
        return exists(&path).then_some(path);
    }
    let extensions: Vec<String> = if cfg!(windows) && Path::new(&expanded).extension().is_none() {
        var("PATHEXT")
            .unwrap_or_else(|| ".COM;.EXE;.BAT;.CMD".into())
            .split(';')
            .filter(|ext| !ext.is_empty())
            .map(str::to_ascii_lowercase)
            .collect()
    } else {
        vec![String::new()]
    };
    let path = var("PATH")?;
    std::env::split_paths(&path).find_map(|dir| {
        extensions.iter().find_map(|ext| {
            let candidate = dir.join(format!("{expanded}{ext}"));
            exists(&candidate).then_some(candidate)
        })
    })
}

fn expand(text: &str, var: &impl Fn(&str) -> Option<String>) -> Option<String> {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find("${") {
        let end = start + rest[start..].find('}')?;
        out.push_str(&rest[..start]);
        out.push_str(&var(&rest[start + 2..end]).filter(|value| !value.is_empty())?);
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    Some(out)
}

/// Reports the shell's directory through OSC 9;9 before each PowerShell prompt, wrapping any
/// profile prompt so custom prompts keep working.
const POWERSHELL_PROMPT: &str = r##"
$__BlitzPrompt = ${function:prompt}
function global:prompt {
  $loc = $executionContext.SessionState.Path.CurrentLocation
  $mark = if ($loc.Provider.Name -eq "FileSystem") { "$([char]27)]9;9;`"$($loc.ProviderPath)`"$([char]27)\" } else { "" }
  $text = if ($__BlitzPrompt) { & $__BlitzPrompt } else { "PS $loc$(">" * ($nestedPromptLevel + 1)) " }
  "$mark$text"
}
"##;

/// The shell for "System default": `BLITZ_SHELL` if set, otherwise PowerShell on Windows
/// (version 7 when installed) and `$SHELL` or `/bin/sh` elsewhere.
pub fn system_default() -> Launch {
    if let Some(path) = std::env::var_os("BLITZ_SHELL").filter(|p| !p.is_empty()) {
        return Launch::new(path);
    }
    if cfg!(windows) {
        let root = |name: &str, fallback: &str| {
            std::env::var_os(name).map_or_else(|| PathBuf::from(fallback), PathBuf::from)
        };
        let pwsh = root("ProgramFiles", "C:\\Program Files").join("PowerShell\\7\\pwsh.exe");
        let program = if pwsh.is_file() {
            pwsh
        } else {
            root("SystemRoot", "C:\\Windows")
                .join("System32\\WindowsPowerShell\\v1.0\\powershell.exe")
        };
        return Launch {
            program,
            args: vec![
                "-NoLogo".into(),
                "-NoExit".into(),
                "-Command".into(),
                POWERSHELL_PROMPT.into(),
            ],
            ..Launch::default()
        };
    }
    let shell = std::env::var_os("SHELL").filter(|p| !p.is_empty());
    Launch::new(shell.map_or_else(|| PathBuf::from("/bin/sh"), PathBuf::from))
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOWS: Platform = Platform {
        os: Os::Windows,
        arch: Some(Arch::X86_64),
    };
    const MACOS: Platform = Platform {
        os: Os::Macos,
        arch: Some(Arch::Aarch64),
    };

    /// Resolves every candidate that names an absolute Windows path or `pwsh`.
    fn installed(candidate: &str) -> Option<PathBuf> {
        let env = |name: &str| match name {
            "SystemRoot" => Some("C:\\Windows".to_owned()),
            "ProgramFiles" => Some("C:\\Program Files".to_owned()),
            _ => None,
        };
        let expanded = expand(candidate, &env)?;
        (expanded.contains('\\') || expanded == "pwsh").then(|| PathBuf::from(expanded))
    }

    #[test]
    fn every_bundled_plugin_is_valid() {
        for bundle in BUNDLED {
            let manifest = Manifest::parse(bundle.manifest).expect("bundled manifest parses");
            let platform = Platform {
                os: manifest.compatibility.os[0],
                arch: None,
            };
            let loaded = contributions(bundle, &manifest, platform, &installed);
            assert!(loaded.is_ok(), "{}: {loaded:?}", manifest.id);
        }
    }

    #[test]
    fn the_bundled_model_runs_wherever_its_runtime_has_a_package() {
        for (os, arch, runnable) in [
            (Os::Windows, Arch::X86_64, true),
            (Os::Windows, Arch::Aarch64, true),
            (Os::Linux, Arch::X86_64, true),
            (Os::Linux, Arch::Aarch64, true),
            (Os::Macos, Arch::Aarch64, true),
            // llama.cpp publishes no Intel Mac build.
            (Os::Macos, Arch::X86_64, false),
        ] {
            let platform = Platform {
                os,
                arch: Some(arch),
            };
            let catalog = Catalog::load(BUNDLED, platform, |_| None);
            let models: Vec<_> = catalog
                .runnable_models()
                .map(|(model, runtime)| (model.id.as_str(), runtime.id.as_str()))
                .collect();
            let expected = runnable.then_some((
                "blitz.nanbeige/nanbeige4.3-3b",
                "blitz.llama-cpp/llama-server",
            ));
            assert_eq!(models.first().copied(), expected, "{os:?} {arch:?}");
            if let Some((_, runtime)) = catalog.runnable_models().next() {
                let program = runtime.program();
                assert!(program.is_absolute());
                assert!(program.ends_with(match os {
                    Os::Windows => "llama-server.exe",
                    _ => "llama-b13435/llama-server",
                }));
            }
        }
    }

    #[test]
    fn bundled_sounds_are_distinct_and_invalid_profiles_are_rejected() {
        let catalog = Catalog::bundled();
        assert_eq!(catalog.sounds[0].0, "Blitz Sounds");
        assert_ne!(catalog.sounds[0].1, catalog.sounds[1].1);
        let source = include_str!("../../../plugins/blitz.sounds/plugin.toml");
        assert!(Manifest::parse(&source.replace("pitch = 75", "pitch = 0")).is_err());
    }

    #[test]
    fn themes_are_complete_and_syntax_drives_ansi() {
        let catalog = Catalog::bundled();
        let names = [
            "Blitz Dark",
            "Blitz Light",
            "TextMate Twilight",
            "TextMate Mac Classic",
            "Atom One Dark",
            "Atom One Light",
            "JetBrains Darcula",
            "JetBrains IntelliJ Light",
            "Neovim Tokyo Night",
            "Neovim Tokyo Night Storm",
            "Neovim Tokyo Night Day",
            "VS Code Dark+",
            "VS Code Light+",
            "VS Code Dark Modern",
            "Campbell",
            "Ubuntu",
            "macOS Basic",
            "Sublime Monokai",
            "Sublime Mariana",
            "Sublime Breakers",
            "Sublime Sixteen",
            "Sublime Celeste",
            "Xcode Dark",
            "Xcode Light",
            "Xcode Midnight",
            "Xcode Bare",
            "Xcode Basic",
            "Xcode Civic",
            "Xcode Classic Dark",
            "Xcode Classic Light",
            "Xcode Dusk",
            "Xcode High Contrast Dark",
            "Xcode High Contrast Light",
            "Xcode Low Key",
            "Xcode Presentation Dark",
            "Xcode Presentation Light",
            "Xcode Printing",
            "Xcode Spartan",
            "Xcode Sunset",
        ];
        assert_eq!(catalog.themes.len(), names.len());
        for name in names {
            let theme = catalog.theme(&name.to_lowercase()).expect("bundled theme");
            let ansi = theme.ansi();
            assert_eq!(ansi[1], theme.syntax.keyword);
            assert_eq!(ansi[8], theme.syntax.comment);
            assert_eq!(ansi[15], theme.bright.white);
            assert_ne!(theme.ui.background, theme.terminal.foreground);
        }
        assert!(catalog.theme("unknown").is_none());
    }

    #[test]
    fn broken_theme_cannot_supply_a_partial_palette() {
        let dark = include_str!("../../../plugins/blitz.dark/plugin.toml");
        assert!(Manifest::parse(&dark.replace("#000000", "#123")).is_err());
        assert!(Manifest::parse(&dark.replace("keyword =", "unknown =")).is_err());
        let (partial, _) = dark
            .split_once("[contributes.theme.syntax]")
            .expect("syntax group");
        assert!(Manifest::parse(partial).is_err());
    }

    #[test]
    fn geist_ships_and_the_other_fonts_download_on_demand() {
        let catalog = Catalog::load(BUNDLED, WINDOWS, installed);
        let geist = catalog.font("geist mono").expect("Geist Mono is bundled");
        assert_eq!(geist.kind, FontKind::Monospace);
        assert!(matches!(&geist.source, FontSource::Bundled(files) if files.len() == 1));
        let ui = catalog.font("Geist").expect("Geist is bundled");
        assert_eq!(ui.kind, FontKind::Proportional);
        let families: Vec<_> = catalog
            .fonts
            .iter()
            .filter(|font| matches!(font.source, FontSource::Download { .. }))
            .map(|font| font.family.as_str())
            .collect();
        assert_eq!(
            families,
            [
                "JetBrains Mono",
                "Cascadia Mono",
                "Zed Mono",
                "Iosevka",
                "IBM Plex Mono",
                "Fira Code",
                "Symbols Nerd Font Mono",
            ]
        );
        let symbols = catalog.font("Symbols Nerd Font Mono").expect("listed");
        assert_eq!(symbols.kind, FontKind::Symbols);
    }

    #[test]
    fn a_bundled_font_file_that_is_missing_skips_its_plugin() {
        let broken = [Bundle {
            manifest: "id = \"blitz.mono\"\nname = \"Mono\"\nversion = \"1.0.0\"\n\
                       [compatibility]\nos = [\"windows\"]\n[[contributes.fonts]]\n\
                       family = \"Mono\"\nkind = \"monospace\"\nlicense = \"OFL-1.1\"\n\
                       files = [{ path = \"Mono.ttf\" }]",
            files: &[],
        }];
        let catalog = Catalog::load(&broken, WINDOWS, installed);
        assert!(catalog.fonts.is_empty());
        assert!(matches!(
            catalog.skipped.as_slice(),
            [(id, Skip::Invalid(ManifestError::Font { .. }))] if id == "blitz.mono"
        ));
    }

    #[test]
    fn windows_gets_both_powershells_and_command_prompt() {
        let catalog = Catalog::load(BUNDLED, WINDOWS, installed);
        let ids: Vec<_> = catalog.shells.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "blitz.powershell/pwsh",
                "blitz.powershell/windows-powershell",
                "blitz.command-prompt/cmd",
                "blitz.nushell/nu",
            ]
        );
        assert!(catalog.shells.iter().all(|shell| shell.icon.is_some()));
        assert!(catalog.skipped.is_empty());
    }

    #[test]
    fn macos_skips_the_windows_only_plugin_and_profile() {
        let catalog = Catalog::load(BUNDLED, MACOS, installed);
        let ids: Vec<_> = catalog.shells.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["blitz.powershell/pwsh", "blitz.nushell/nu"]);
        assert_eq!(
            catalog.skipped,
            [("blitz.command-prompt".to_owned(), Skip::Unsupported)]
        );
    }

    #[test]
    fn managed_shells_need_no_installed_program() {
        for os in [Os::Windows, Os::Linux, Os::Macos] {
            for arch in [Arch::X86_64, Arch::Aarch64] {
                let catalog = Catalog::load(
                    BUNDLED,
                    Platform {
                        os,
                        arch: Some(arch),
                    },
                    |_| None,
                );
                assert_eq!(catalog.shells.len(), 2);
                let ps = catalog
                    .get("blitz.powershell/pwsh")
                    .expect("PowerShell is offered");
                let runtime = ps.managed.as_ref().expect("private runtime");
                assert_eq!((runtime.package.os, runtime.package.arch), (os, arch));
                assert!(runtime.package.runtime_sha256.is_some());
                assert_eq!(runtime.program, ps.launch.program);
                assert!(runtime.profile.ends_with("profiles/blitz.powershell/pwsh"));
                assert!(
                    ps.launch
                        .env
                        .iter()
                        .any(|(key, value)| key == "BLITZ_SHELL_PROFILE"
                            && Path::new(value) == runtime.profile)
                );
                let nu = catalog.get("blitz.nushell/nu").expect("Nushell is offered");
                let managed = nu.managed.as_ref().expect("private package");
                assert!(nu.launch.program.is_absolute());
                assert_eq!(nu.launch.program, managed.program);
                assert_eq!(nu.launch.args[0], "--config-home");
                assert_eq!(Path::new(&nu.launch.args[1]), managed.profile);
                assert!(managed.profile.ends_with("profiles/blitz.nushell/nu"));
                assert_eq!((managed.package.os, managed.package.arch), (os, arch));
            }
        }
    }

    #[test]
    fn managed_packages_reject_ambiguous_sources_and_untrusted_paths() {
        let nu = include_str!("../../../plugins/blitz.nushell/plugin.toml");
        for invalid in [
            nu.replacen("archive = \"https://", "archive = \"http://", 1),
            nu.replacen("archive_sha256 = \"", "archive_sha256 = \"xx", 1),
            nu.replacen("member = \"", "member = \"../", 1),
            nu.replacen("args =", "program = \"nu\"\nargs =", 1),
            nu.replace("arch = \"aarch64\"", "arch = \"x86_64\""),
        ] {
            assert!(matches!(
                Manifest::parse(&invalid),
                Err(ManifestError::Package(_))
            ));
        }
    }

    #[test]
    fn localization_plugins_flatten_sections_and_lookup_ignores_case() {
        let catalog = Catalog::bundled();
        let german = catalog.locale("DE").expect("German is bundled");
        assert_eq!(german.plugin, "blitz.de");
        assert_eq!(german.name, "Deutsch");
        assert_eq!(german.strings["general.settings"], "Einstellungen");
        assert_eq!(
            german.strings["menu.open_in_current_path"],
            "Im aktuellen Pfad öffnen"
        );
        assert!(catalog.locale("zz").is_none());

        let bundle = Bundle {
            manifest: "id = \"blitz.fr\"\nname = \"Français\"\nversion = \"1.0.0\"\n\
                       [compatibility]\nos = [\"windows\"]\n[contributes.localization]\n\
                       locale = \"fr\"\nstrings = \"strings.toml\"",
            files: &[(
                "strings.toml",
                b"[menu]\nnew_tab = \"Nouvel onglet\"\n[general]\nsettings = \"Param\xc3\xa8tres\"\n",
            )],
        };
        let catalog = Catalog::load(&[bundle], WINDOWS, installed);
        assert!(catalog.skipped.is_empty());
        let french = catalog.locale("fr").expect("French loaded");
        assert_eq!(french.name, "Français");
        assert_eq!(french.strings["menu.new_tab"], "Nouvel onglet");
        assert_eq!(french.strings["general.settings"], "Paramètres");
    }

    #[test]
    fn malformed_localization_plugins_are_skipped() {
        let manifest = |locale: &str, strings: &str| {
            format!(
                "id = \"blitz.i18n\"\nname = \"Test\"\nversion = \"1.0.0\"\n\
                 [compatibility]\nos = [\"windows\"]\n[contributes.localization]\n\
                 locale = \"{locale}\"\nstrings = \"{strings}\""
            )
        };
        let valid_manifest = Box::leak(manifest("fr", "strings.toml").into_boxed_str());
        let invalid_tag = Box::leak(manifest("de_DE", "strings.toml").into_boxed_str());
        type Case<'a> = (&'a str, &'a [(&'a str, &'a [u8])]);
        let cases: [Case<'_>; 5] = [
            (valid_manifest, &[]),
            (
                valid_manifest,
                &[("strings.toml", b"[menu]\nnew_tab = 7\n")],
            ),
            (
                valid_manifest,
                &[("strings.toml", b"[menu]\nNewTab = \"Nouvel onglet\"\n")],
            ),
            (
                valid_manifest,
                &[("strings.toml", b"[menu]\nnew_tab = \"  \"\n")],
            ),
            (invalid_tag, &[]),
        ];
        for (text, files) in cases {
            let bundle = Bundle {
                manifest: text,
                files,
            };
            let catalog = Catalog::load(&[bundle], WINDOWS, |_| None);
            assert!(
                matches!(
                    catalog.skipped.as_slice(),
                    [(_, Skip::Invalid(ManifestError::Localization { .. }))]
                ),
                "case {text:?} produced {:?}",
                catalog.skipped
            );
        }
        let escape = manifest("fr", "../strings.toml");
        assert!(matches!(
            Manifest::parse(&escape),
            Err(ManifestError::Localization { .. })
        ));
    }

    #[test]
    fn an_invalid_manifest_is_skipped_with_its_error() {
        let broken = [Bundle {
            manifest: "id = \"nope\"",
            files: &[],
        }];
        let catalog = Catalog::load(&broken, WINDOWS, installed);
        assert!(matches!(
            catalog.skipped.as_slice(),
            [(_, Skip::Invalid(ManifestError::Syntax(_)))]
        ));
    }

    #[test]
    fn variables_expand_and_unset_ones_fail() {
        let env = |name: &str| (name == "HOME").then(|| "/home/me".to_owned());
        assert_eq!(
            expand("${HOME}/bin/nu", &env).as_deref(),
            Some("/home/me/bin/nu")
        );
        assert_eq!(expand("${NOPE}/nu", &env), None);
        assert_eq!(expand("plain", &env).as_deref(), Some("plain"));
    }

    #[test]
    fn bundled_snake_wasm_plugin_loads_and_renders() {
        let catalog = Catalog::bundled();
        let snake = catalog
            .tabs
            .iter()
            .find(|t| t.id == "blitz.snake/snake")
            .expect("bundled snake tab");
        assert_eq!(snake.name, "Snake");
        assert!(snake.icon.is_some());
        assert_eq!(snake.tick_ms, Some(70));
        let data = std::env::temp_dir().join(format!("blitz-snake-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        let mut host = wasm::WasmTabHost::new(
            &snake.wasm,
            60,
            24,
            12345,
            &snake.permissions,
            &snake.plugin_id,
            &data,
        )
        .expect("runs");
        let text = |host: &wasm::WasmTabHost| -> String {
            host.surface().cells.iter().map(|c| c.ch).collect()
        };
        assert!(text(&host).contains("Score 0"));
        assert!(text(&host).contains("Steer"));
        // The walls run along the edges of the surface.
        host.resize(wasm::MAX_COLS, wasm::MAX_ROWS).expect("resize");
        let surface = host.surface();
        for (x, y) in [(0, 0), (surface.cols - 1, surface.rows - 1)] {
            assert_eq!(surface.row(y)[x].ch, '+');
        }
        let plain = |c: &wasm::PluginCell| c.ch.is_ascii() && c.bg == wasm::ColorRole::Background;
        assert!(surface.cells.iter().all(plain));
        assert!(host.key(wasm::PluginKey::Down).expect("key"));
        assert!(!text(&host).contains("Steer"));
        assert!(host.tick(110).expect("tick"));
        // A running game pauses when the window shrinks, then ends at the wall.
        host.resize(20, 6).expect("resize");
        assert!(text(&host).contains("Paused"));
        host.key(wasm::PluginKey::Space).expect("key");
        for _ in 0..4 {
            host.tick(110).expect("tick");
        }
        assert!(text(&host).contains("Game over"));
        host.key(wasm::PluginKey::Left).expect("key");
        assert!(text(&host).contains("Game over"));
        host.key(wasm::PluginKey::Enter).expect("key");
        assert!(!text(&host).contains("Game over"));
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn bundled_sqlite_browser_reads_the_sample_database_and_runs_a_query() {
        let catalog = Catalog::bundled();
        let browser = catalog
            .tabs
            .iter()
            .find(|t| t.id == "blitz.sqlite-browser/sqlite-browser")
            .expect("bundled SQLite Browser tab");
        let data = std::env::temp_dir().join(format!("blitz-sqlite-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        let mut host = wasm::WasmTabHost::new(
            &browser.wasm,
            100,
            30,
            7,
            &browser.permissions,
            &browser.plugin_id,
            &data,
        )
        .expect("runs");
        let text = |host: &wasm::WasmTabHost| -> String {
            host.surface().cells.iter().map(|c| c.ch).collect()
        };
        assert!(text(&host).contains("Open database"));

        let bytes = include_bytes!("../../../plugins/blitz.sqlite-browser/sample.db");
        assert!(host.open_file("sample.db", bytes).expect("file callback"));
        let screen = text(&host);
        assert!(screen.contains("users"), "{screen}");
        assert!(screen.contains("projects"), "{screen}");
        assert!(screen.contains("notes"), "{screen}");
        assert!(screen.contains("Ada Lovelace"), "{screen}");

        // Enter query mode, type a query through the Unicode text callback, and run it.
        assert!(host.text("/").expect("text"));
        assert!(text(&host).contains("SQL>"));
        assert!(
            host.text("SELECT name, stars FROM projects ORDER BY stars DESC LIMIT 3")
                .expect("text")
        );
        assert!(host.key(wasm::PluginKey::Enter).expect("enter"));
        let screen = text(&host);
        assert!(screen.contains("rustc"), "{screen}");
        assert!(screen.contains("cargo"), "{screen}");
        assert!(screen.contains("Query returned 3 rows"), "{screen}");

        // Ctrl+C asks the host to copy the selected cell (the first row's first column).
        assert!(host.key(wasm::PluginKey::Copy).expect("copy key"));
        let actions = host.take_actions();
        assert!(
            actions.iter().any(
                |action| matches!(action, wasm::PluginAction::CopyText(text) if text == "rustc")
            ),
            "{actions:?}"
        );

        // The opened database is stored privately and reopened by a fresh instance.
        let restored = wasm::WasmTabHost::new(
            &browser.wasm,
            100,
            30,
            9,
            &browser.permissions,
            &browser.plugin_id,
            &data,
        )
        .expect("restored instance");
        assert!(text(&restored).contains("users"));
        let _ = std::fs::remove_dir_all(&data);
    }

    /// Builds a minimal valid SQLite 3 database with an interior B-tree holding `rows` records
    /// across multiple 4096-byte leaf pages so fuel usage exercises realistic table scans and sorts.
    fn synthetic_sqlite_db(rows: usize) -> Vec<u8> {
        const PAGE_SIZE: usize = 4096;
        const ROWS_PER_LEAF: usize = 50;

        fn push_varint(out: &mut Vec<u8>, value: u64) {
            let mut buf = [0u8; 9];
            let mut n = 0;
            let mut v = value;
            loop {
                buf[n] = (v & 0x7f) as u8;
                v >>= 7;
                n += 1;
                if v == 0 {
                    break;
                }
            }
            for i in (0..n).rev() {
                let mut b = buf[i];
                if i != 0 {
                    b |= 0x80;
                }
                out.push(b);
            }
        }

        fn encode_text_record(cols: &[&[u8]], int_col: Option<i32>) -> Vec<u8> {
            let mut header = Vec::new();
            if int_col.is_some() {
                push_varint(&mut header, 4); // 4-byte signed int
            }
            for col in cols {
                push_varint(&mut header, (col.len() as u64) * 2 + 13);
            }
            let mut header_len_bytes = Vec::new();
            let mut total_header = header.len() + 1;
            loop {
                header_len_bytes.clear();
                push_varint(&mut header_len_bytes, total_header as u64);
                let next = header.len() + header_len_bytes.len();
                if next == total_header {
                    break;
                }
                total_header = next;
            }
            let mut out = header_len_bytes;
            out.extend_from_slice(&header);
            if let Some(v) = int_col {
                out.extend_from_slice(&v.to_be_bytes());
            }
            for col in cols {
                out.extend_from_slice(col);
            }
            out
        }

        fn build_leaf_page(page: &mut [u8], header_offset: usize, cells: &[(u64, Vec<u8>)]) {
            page[header_offset] = 0x0D;
            page[header_offset + 3..header_offset + 5]
                .copy_from_slice(&(cells.len() as u16).to_be_bytes());
            let mut content_end = page.len();
            for (idx, (rowid, payload)) in cells.iter().enumerate() {
                let mut cell = Vec::new();
                push_varint(&mut cell, payload.len() as u64);
                push_varint(&mut cell, *rowid);
                cell.extend_from_slice(payload);
                content_end -= cell.len();
                page[content_end..content_end + cell.len()].copy_from_slice(&cell);
                let ptr_at = header_offset + 8 + idx * 2;
                page[ptr_at..ptr_at + 2].copy_from_slice(&(content_end as u16).to_be_bytes());
            }
            page[header_offset + 5..header_offset + 7]
                .copy_from_slice(&(content_end as u16).to_be_bytes());
        }

        let leaf_count = rows.div_ceil(ROWS_PER_LEAF).max(1);
        let total_pages = 2 + leaf_count; // page 1: sqlite_master, page 2: interior, 3..: leaves
        let mut db = vec![0u8; total_pages * PAGE_SIZE];

        // Page 1: SQLite header + sqlite_master table leaf.
        db[..16].copy_from_slice(b"SQLite format 3\0");
        db[16..18].copy_from_slice(&(PAGE_SIZE as u16).to_be_bytes());
        db[18] = 1;
        db[19] = 1;
        db[21] = 64;
        db[22] = 32;
        db[23] = 32;
        db[28..32].copy_from_slice(&(total_pages as u32).to_be_bytes());
        db[44..48].copy_from_slice(&4u32.to_be_bytes());
        db[56..60].copy_from_slice(&1u32.to_be_bytes()); // UTF-8

        let create_sql = b"CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT, artist TEXT)";
        // sqlite_master columns: type, name, tbl_name, rootpage, sql
        let mut master_header = Vec::new();
        push_varint(&mut master_header, 5 * 2 + 13); // "table"
        push_varint(&mut master_header, 5 * 2 + 13); // "items"
        push_varint(&mut master_header, 5 * 2 + 13); // "items"
        push_varint(&mut master_header, 1); // 1-byte int rootpage = 2
        push_varint(&mut master_header, (create_sql.len() as u64) * 2 + 13);
        let mut master_rec = Vec::new();
        push_varint(&mut master_rec, (master_header.len() + 1) as u64);
        master_rec.extend_from_slice(&master_header);
        master_rec.extend_from_slice(b"tableitemsitems");
        master_rec.push(2u8);
        master_rec.extend_from_slice(create_sql);
        build_leaf_page(&mut db[..PAGE_SIZE], 100, &[(1, master_rec)]);

        // Page 2: interior table page pointing to leaf pages 3..(3 + leaf_count).
        let interior = &mut db[PAGE_SIZE..2 * PAGE_SIZE];
        interior[0] = 0x05;
        let left_children = leaf_count - 1;
        interior[3..5].copy_from_slice(&(left_children as u16).to_be_bytes());
        let rightmost_page = (2 + leaf_count) as u32;
        interior[8..12].copy_from_slice(&rightmost_page.to_be_bytes());
        let mut content_end = PAGE_SIZE;
        for i in 0..left_children {
            let child_page = (3 + i) as u32;
            let max_rowid = ((i + 1) * ROWS_PER_LEAF) as u64;
            let mut cell = Vec::new();
            cell.extend_from_slice(&child_page.to_be_bytes());
            push_varint(&mut cell, max_rowid);
            content_end -= cell.len();
            interior[content_end..content_end + cell.len()].copy_from_slice(&cell);
            let ptr_at = 12 + i * 2;
            interior[ptr_at..ptr_at + 2].copy_from_slice(&(content_end as u16).to_be_bytes());
        }
        interior[5..7].copy_from_slice(&(content_end as u16).to_be_bytes());

        // Leaf pages 3..: 50 rows each.
        for leaf in 0..leaf_count {
            let start = leaf * ROWS_PER_LEAF;
            let end = (start + ROWS_PER_LEAF).min(rows);
            let mut cells = Vec::with_capacity(end - start);
            for idx in start..end {
                let rowid = (idx + 1) as u64;
                let name = format!("Track {:04}", rows - idx);
                let artist = format!("Artist {:03}", idx % 97);
                let rec =
                    encode_text_record(&[name.as_bytes(), artist.as_bytes()], Some(rowid as i32));
                cells.push((rowid, rec));
            }
            let page_start = (2 + leaf) * PAGE_SIZE;
            build_leaf_page(&mut db[page_start..page_start + PAGE_SIZE], 0, &cells);
        }
        db
    }

    #[test]
    fn bundled_sqlite_browser_handles_large_tables_and_text_sorting() {
        let db_bytes = synthetic_sqlite_db(500);
        let catalog = Catalog::bundled();
        let browser = catalog
            .tabs
            .iter()
            .find(|t| t.id == "blitz.sqlite-browser/sqlite-browser")
            .expect("bundled SQLite Browser tab");
        let data = std::env::temp_dir().join(format!("blitz-sqlite-large-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        let mut host = wasm::WasmTabHost::new(
            &browser.wasm,
            100,
            30,
            7,
            &browser.permissions,
            &browser.plugin_id,
            &data,
        )
        .expect("runs");
        let text = |host: &wasm::WasmTabHost| -> String {
            host.surface().cells.iter().map(|c| c.ch).collect()
        };

        assert!(
            host.open_file("large.db", &db_bytes)
                .expect("opens multi-page database without exhausting fuel")
        );
        let screen = text(&host);
        assert!(screen.contains("items"), "{screen}");
        assert!(screen.contains("500 rows"), "{screen}");

        // Sorting text columns must also stay comfortably within the fuel budget.
        assert!(host.text("/").expect("query focus"));
        assert!(
            host.text("SELECT name FROM items ORDER BY name LIMIT 3")
                .expect("query text")
        );
        assert!(
            host.key(wasm::PluginKey::Enter)
                .expect("runs text ORDER BY without exhausting fuel")
        );
        let screen = text(&host);
        assert!(screen.contains("Track 0001"), "{screen}");
        assert!(screen.contains("Query returned 3 rows"), "{screen}");

        // Reopening from plugin-private storage must also stay within the fuel budget.
        let restored = wasm::WasmTabHost::new(
            &browser.wasm,
            100,
            30,
            9,
            &browser.permissions,
            &browser.plugin_id,
            &data,
        )
        .expect("reopens persisted database");
        assert!(text(&restored).contains("500 rows"));
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn disabled_installed_plugins_skip_reading_payloads() {
        let root =
            std::env::temp_dir().join(format!("blitz-plugins-disabled-{}", std::process::id()));
        let plugin_dir = root.join("example.demo");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&plugin_dir).expect("plugin dir");
        fs::write(
            plugin_dir.join("plugin.toml"),
            r#"id = "example.demo"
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
        .expect("manifest");

        let mut disabled = Catalog::default();
        disabled.load_dir(&root, WINDOWS, |_| false);
        assert!(disabled.skipped.is_empty(), "{:?}", disabled.skipped);
        assert_eq!(disabled.plugins.len(), 1);
        assert!(disabled.plugins[0].is_wasm);
        assert!(disabled.tabs.is_empty());

        let mut enabled = Catalog::default();
        enabled.load_dir(&root, WINDOWS, |_| true);
        assert!(matches!(
            enabled.skipped.as_slice(),
            [(id, Skip::Invalid(ManifestError::Tab { id: tab_id, .. }))]
                if id == "example.demo" && tab_id == "demo"
        ));
        assert!(enabled.tabs.is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn bare_names_search_path() {
        let dirs = std::env::join_paths(["/opt/a", "/opt/b"]).expect("joinable");
        let path = dirs.to_string_lossy().into_owned();
        let env = |name: &str| (name == "PATH").then(|| path.clone());
        let found = resolve("nu", env, |p| p.starts_with("/opt/b"));
        let found = found.expect("found on PATH");
        assert!(found.starts_with("/opt/b"));
        assert!(resolve("/usr/bin/nu", |_| None, |_| false).is_none());
    }
}
