//! Terminal fonts: the ones Blitz ships, those installed on the system, and those font plugins
//! download the first time they are chosen.
//!
//! Downloads run off the UI thread and are checked against the plugin's pinned hashes before
//! the text system sees them. Until a family is ready, and if it fails, the terminal uses
//! Geist Mono and the settings warning says why. Editing the settings file retries.
//!
//! Fallback fonts are applied by the terminal rather than by GPUI, which on Windows only falls
//! back to installed fonts: each character is drawn in the first listed font that has it.

use std::{borrow::Cow, collections::HashMap};

use blitz_fetch::{Member, Store};
use blitz_plugins::{Font, FontSource};
use blitz_settings::{DEFAULT_FONT, Settings};
use gpui::{App, Context, SharedString};

use crate::{
    Blitz,
    i18n::{FontNotice, Notice, NoticeKind},
};

/// The fonts the text system can draw and the downloads in flight.
pub(crate) struct Fonts {
    catalog: Vec<Font>,
    store: Option<Store>,
    /// Families the platform can draw, by lowercase name.
    available: HashMap<String, SharedString>,
    /// Families being downloaded, by lowercase name.
    pending: HashMap<String, SharedString>,
    /// Families that could not be downloaded or loaded, and why.
    failed: HashMap<String, FontNotice>,
    /// Counts font additions, so the terminal drops what it learned about glyph coverage.
    pub generation: u64,
}

/// The settings that name font families, with the families they name.
fn wanted(settings: &Settings) -> impl Iterator<Item = (&'static str, &str)> {
    let terminal = &settings.terminal;
    std::iter::once(("terminal.font_family", terminal.font_family.as_str())).chain(
        terminal
            .font_fallbacks
            .iter()
            .map(|family| ("terminal.font_fallbacks", family.as_str())),
    )
}

fn key(family: &str) -> String {
    family.trim().to_lowercase()
}

impl Fonts {
    pub fn is_downloading(&self) -> bool {
        !self.pending.is_empty()
    }

    /// Registers the bundled fonts, and the downloaded ones the settings use if they are
    /// already stored, so a restart draws them from the first frame.
    pub fn new(catalog: Vec<Font>, settings: &Settings, cx: &App) -> Self {
        let mut fonts = Self {
            catalog,
            store: Store::locate(),
            available: HashMap::new(),
            pending: HashMap::new(),
            failed: HashMap::new(),
            generation: 0,
        };
        let bundled: Vec<_> = fonts
            .catalog
            .iter()
            .filter_map(|font| match &font.source {
                FontSource::Bundled(files) => Some(files.iter().map(|&bytes| Cow::Borrowed(bytes))),
                FontSource::Download { .. } => None,
            })
            .flatten()
            .collect();
        if let Err(err) = cx.text_system().add_fonts(bundled) {
            eprintln!("blitz: could not load the bundled fonts: {err}");
        }
        fonts.refresh(cx);
        let stored: Vec<_> = wanted(settings)
            .filter(|(_, family)| !fonts.available.contains_key(&key(family)))
            .filter_map(|(_, family)| fonts.stored(family))
            .flatten()
            .map(Cow::Owned)
            .collect();
        if !stored.is_empty() {
            if let Err(err) = cx.text_system().add_fonts(stored) {
                eprintln!("blitz: could not load downloaded fonts: {err}");
            }
            fonts.refresh(cx);
        }
        fonts
    }

    /// A download font's files if every one of them is stored and intact.
    fn stored(&self, family: &str) -> Option<Vec<Vec<u8>>> {
        let font = self.download(family)?;
        let FontSource::Download { files, .. } = &font.source else {
            return None;
        };
        let store = self.store.as_ref()?;
        files
            .iter()
            .map(|file| store.cached(&font.plugin, member(file).name(), &file.sha256))
            .collect()
    }

    /// The plugin font with this family, if it is downloaded on demand.
    fn download(&self, family: &str) -> Option<&Font> {
        self.catalog.iter().find(|font| {
            font.family.eq_ignore_ascii_case(family.trim())
                && matches!(font.source, FontSource::Download { .. })
        })
    }

    fn refresh(&mut self, cx: &App) {
        self.available = cx
            .text_system()
            .all_font_names()
            .into_iter()
            .map(|name| (name.to_lowercase(), name.into()))
            .collect();
    }

    /// The family that draws `family` in the Type Tester, and whether it is that family rather
    /// than Geist Mono standing in until it is downloaded.
    pub fn specimen(&self, family: &str) -> (SharedString, bool) {
        self.available
            .get(&key(family))
            .cloned()
            .map_or((SharedString::new_static(DEFAULT_FONT), false), |f| {
                (f, true)
            })
    }

    /// The terminal's families: the chosen one, or Geist Mono while it is unavailable, then
    /// the fallbacks that can be drawn, without repeats.
    pub fn terminal(&self, settings: &Settings) -> Vec<SharedString> {
        let lookup = |family: &str| self.available.get(&key(family)).cloned();
        let primary = lookup(&settings.terminal.font_family)
            .unwrap_or_else(|| SharedString::new_static(DEFAULT_FONT));
        let mut families = vec![primary];
        for family in settings
            .terminal
            .font_fallbacks
            .iter()
            .filter_map(|f| lookup(f))
        {
            if !families.contains(&family) {
                families.push(family);
            }
        }
        families
    }

    /// Families being downloaded, for the ribbon.
    pub fn downloading(&self) -> Vec<SharedString> {
        let mut names: Vec<_> = self.pending.values().cloned().collect();
        names.sort();
        names
    }

    /// Families the settings name that cannot be drawn and are not on their way.
    pub fn problems(&self, settings: &Settings) -> Vec<Notice> {
        wanted(settings)
            .filter_map(|(setting, family)| {
                let lower = key(family);
                if self.available.contains_key(&lower)
                    || self.pending.contains_key(&lower)
                    || (!self.failed.contains_key(&lower) && self.download(family).is_some())
                {
                    return None;
                }
                let fallback = (setting == "terminal.font_family").then(|| DEFAULT_FONT.to_owned());
                let reason = self
                    .failed
                    .get(&lower)
                    .cloned()
                    .unwrap_or(FontNotice::NotInstalled);
                Some(Notice {
                    key: setting.to_owned(),
                    line: None,
                    kind: NoticeKind::Font {
                        family: family.to_owned(),
                        reason,
                        fallback,
                    },
                })
            })
            .collect()
    }

    /// Forgets failures, so the next [`Blitz::fetch_fonts`] tries them again.
    pub fn retry(&mut self) {
        self.failed.clear();
    }

    /// Adds downloaded files to the text system, checking they hold the family.
    fn finish(&mut self, font: &Font, result: Result<Vec<Vec<u8>>, FontNotice>, cx: &App) {
        let lower = key(&font.family);
        self.pending.remove(&lower);
        let added = result.and_then(|files| {
            let files = files.into_iter().map(Cow::Owned).collect();
            cx.text_system().add_fonts(files).map_err(|err| {
                // Verified files that will not load stay broken; drop them all the same.
                self.forget(font);
                FontNotice::LoadFailed(err.to_string())
            })
        });
        self.generation += 1;
        self.refresh(cx);
        match added {
            Ok(()) if self.available.contains_key(&lower) => {}
            Ok(()) => {
                self.failed.insert(lower, FontNotice::WrongFamily);
            }
            Err(reason) => {
                eprintln!("blitz: font {} not loaded: {reason}", font.family);
                self.failed.insert(lower, reason);
            }
        }
    }

    fn forget(&self, font: &Font) {
        if let (Some(store), FontSource::Download { files, .. }) = (&self.store, &font.source) {
            for file in files {
                store.remove(&font.plugin, member(file).name());
            }
        }
    }
}

fn member(file: &blitz_plugins::PinnedFile) -> Member<'_> {
    Member {
        path: &file.path,
        sha256: &file.sha256,
    }
}

fn fetch(store: &Store, font: &Font) -> Result<Vec<Vec<u8>>, FontNotice> {
    let FontSource::Download { archive, files } = &font.source else {
        return Ok(Vec::new());
    };
    let members: Vec<_> = files.iter().map(member).collect();
    store
        .fetch_members(&font.plugin, archive, &members)
        .map_err(|err| FontNotice::Fetch(err.to_string()))
}

impl Blitz {
    /// Starts downloading the plugin fonts the settings name that are not available yet.
    /// Until onboarding finishes, only the chosen font, which its preview needs.
    pub(crate) fn fetch_fonts(&mut self, cx: &mut Context<Self>) {
        let onboarding = (self.settings.setup.is_some()
            || (self.config.first_run && !self.restored))
            && !self.settings.preparing;
        let settings = &self.config.settings;
        let fonts = &mut self.fonts;
        let mut started = Vec::new();
        for (setting, family) in wanted(settings) {
            if onboarding && setting != "terminal.font_family" {
                continue;
            }
            let lower = key(family);
            if fonts.available.contains_key(&lower)
                || fonts.pending.contains_key(&lower)
                || fonts.failed.contains_key(&lower)
            {
                continue;
            }
            let Some(font) = fonts.download(family).cloned() else {
                continue;
            };
            let Some(store) = fonts.store.clone() else {
                fonts.failed.insert(lower, FontNotice::NoFolder);
                continue;
            };
            fonts.pending.insert(lower, font.family.clone().into());
            started.push((store, font));
        }
        for (store, font) in started {
            cx.spawn(async move |view, cx| {
                let task = cx.background_executor().spawn({
                    let font = font.clone();
                    async move { fetch(&store, &font) }
                });
                let result = task.await;
                let _ = view.update(cx, |app, cx| {
                    app.fonts.finish(&font, result, cx);
                    cx.notify();
                });
            })
            .detach();
        }
    }
}
