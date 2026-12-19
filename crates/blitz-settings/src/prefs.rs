//! Choices made from menus, stored in `prefs.json`.

use std::{collections::BTreeMap, io, path::Path};

use serde::{Deserialize, Serialize};

/// Choices made from menus rather than written in the settings file.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct Prefs {
    /// Shell id for new tabs, such as `blitz.command-prompt/cmd`, or unset for the system
    /// default.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shell: Option<String>,
    /// Start new tabs in the focused tab's working directory when it is known.
    pub current_directory: bool,
    /// Plugin IDs explicitly disabled by the user.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub disabled_plugins: Vec<String>,
    /// Optional plugins the user has switched on.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub enabled_plugins: Vec<String>,
    /// Explicit per-plugin permission overrides (`plugin_id -> permission_key -> granted`).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub plugin_permissions: BTreeMap<String, BTreeMap<String, bool>>,
    /// Per-plugin setting values (`plugin_id -> setting_key -> value`). A value equal to
    /// the setting's declared default is not stored, so absence means the default.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub plugin_settings: BTreeMap<String, BTreeMap<String, String>>,
}

impl Prefs {
    /// Bundled plugins that stay off until switched on: tabs most people never open, and tools
    /// that would otherwise download on every first start.
    fn opt_in(plugin_id: &str) -> bool {
        matches!(
            plugin_id,
            "blitz.snake"
                | "blitz.sqlite-browser"
                | "blitz.hyperfine"
                | "blitz.eza"
                | "blitz.direnv"
                | "blitz.starship"
                | "blitz.zoxide"
                | "blitz.fzf"
                | "blitz.try"
                | "blitz.oh-my-posh"
                | "blitz.bat"
                | "blitz.hollywood"
        )
    }

    /// Whether `plugin_id` is currently enabled.
    pub fn plugin_enabled(&self, plugin_id: &str) -> bool {
        if Self::opt_in(plugin_id) {
            self.enabled_plugins.iter().any(|id| id == plugin_id)
        } else {
            !self.disabled_plugins.iter().any(|id| id == plugin_id)
        }
    }

    /// Enables or disables `plugin_id`.
    pub fn set_plugin_enabled(&mut self, plugin_id: &str, enabled: bool) {
        self.clear_plugin_choice(plugin_id);
        if enabled && Self::opt_in(plugin_id) {
            self.enabled_plugins.push(plugin_id.to_owned());
        } else if !enabled && !Self::opt_in(plugin_id) {
            self.disabled_plugins.push(plugin_id.to_owned());
        }
    }

    fn clear_plugin_choice(&mut self, plugin_id: &str) {
        self.disabled_plugins.retain(|id| id != plugin_id);
        self.enabled_plugins.retain(|id| id != plugin_id);
    }

    /// Whether `permission` is granted for `plugin_id`. Bundled plugins default to granted
    /// unless explicitly revoked; installed plugins require explicit approval.
    pub fn permission_granted(&self, plugin_id: &str, permission: &str, bundled: bool) -> bool {
        self.plugin_permissions
            .get(plugin_id)
            .and_then(|map| map.get(permission))
            .copied()
            .unwrap_or(bundled)
    }

    /// Explicitly grants or revokes `permission` for `plugin_id`.
    pub fn set_permission(&mut self, plugin_id: &str, permission: &str, granted: bool) {
        self.plugin_permissions
            .entry(plugin_id.to_owned())
            .or_default()
            .insert(permission.to_owned(), granted);
    }

    /// Removes stored enable/permission overrides for an uninstalled plugin.
    pub fn forget_plugin(&mut self, plugin_id: &str) {
        self.clear_plugin_choice(plugin_id);
        self.plugin_permissions.remove(plugin_id);
        self.plugin_settings.remove(plugin_id);
    }

    /// The stored value of one plugin setting, or `None` when it stands at its default.
    pub fn plugin_setting(&self, plugin_id: &str, key: &str) -> Option<&str> {
        self.plugin_settings
            .get(plugin_id)
            .and_then(|settings| settings.get(key))
            .map(String::as_str)
    }

    /// Stores one plugin setting value. Storing the declared `default` removes the entry,
    /// and an empty plugin map is dropped, so `prefs.json` stays free of defaults.
    pub fn set_plugin_setting(&mut self, plugin_id: &str, key: &str, value: &str, default: &str) {
        if value == default {
            if let Some(settings) = self.plugin_settings.get_mut(plugin_id) {
                settings.remove(key);
                if settings.is_empty() {
                    self.plugin_settings.remove(plugin_id);
                }
            }
            return;
        }
        self.plugin_settings
            .entry(plugin_id.to_owned())
            .or_default()
            .insert(key.to_owned(), value.to_owned());
    }

    /// Reads preferences. A missing, unreadable or malformed file means none are set, because
    /// a bad file must not stop the window from opening.
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    /// Writes preferences through a temporary file, so a crash never leaves half a file.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let text = serde_json::to_string_pretty(self).map_err(io::Error::other)?;
        let partial = path.with_extension("json.partial");
        std::fs::write(&partial, text + "\n")?;
        std::fs::rename(&partial, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_tabs_and_tools_require_individual_opt_in() {
        let mut prefs: Prefs = serde_json::from_str(r#"{"disabled_plugins":["third.party"]}"#)
            .expect("existing preferences");
        assert!(!prefs.plugin_enabled("third.party"));
        assert!(prefs.plugin_enabled("blitz.nushell"));
        assert!(prefs.plugin_enabled("blitz.xonsh"));
        for id in [
            "blitz.snake",
            "blitz.sqlite-browser",
            "blitz.hyperfine",
            "blitz.eza",
            "blitz.direnv",
            "blitz.starship",
            "blitz.zoxide",
            "blitz.fzf",
            "blitz.try",
            "blitz.oh-my-posh",
            "blitz.bat",
            "blitz.hollywood",
        ] {
            assert!(!Prefs::default().plugin_enabled(id));
            assert!(!prefs.plugin_enabled(id));
            prefs.set_plugin_enabled(id, true);
            assert!(prefs.plugin_enabled(id));
            prefs.set_plugin_enabled(id, false);
            assert!(!prefs.plugin_enabled(id));
            prefs.set_plugin_enabled(id, true);
            prefs.forget_plugin(id);
            assert!(!prefs.plugin_enabled(id));
        }
    }

    #[test]
    fn plugin_settings_store_non_defaults_and_forget_with_the_plugin() {
        // Arrange
        let mut prefs = Prefs::default();
        // Act
        prefs.set_plugin_setting("blitz.bat", "theme", "GitHub", "ansi");
        prefs.set_plugin_setting("blitz.bat", "theme", "ansi", "ansi");
        prefs.set_plugin_setting("blitz.bat", "prompt", "true", "true");
        // Assert: storing a default leaves nothing behind.
        assert_eq!(prefs.plugin_setting("blitz.bat", "theme"), None);
        assert!(prefs.plugin_settings.is_empty());
        // Act
        prefs.set_plugin_setting("blitz.bat", "theme", "GitHub", "ansi");
        prefs.set_plugin_setting("blitz.other", "x", "y", "");
        // Assert
        assert_eq!(prefs.plugin_setting("blitz.bat", "theme"), Some("GitHub"));
        assert_eq!(prefs.plugin_setting("blitz.bat", "missing"), None);
        assert_eq!(prefs.plugin_setting("blitz.missing", "theme"), None);
        let text = serde_json::to_string(&prefs).expect("serializes");
        assert!(text.contains("\"GitHub\""), "{text}");
        let loaded: Prefs = serde_json::from_str(&text).expect("round trip");
        assert_eq!(loaded, prefs);
        // Act: forgetting the plugin drops its settings too, and only its own.
        prefs.forget_plugin("blitz.bat");
        // Assert
        assert_eq!(prefs.plugin_setting("blitz.bat", "theme"), None);
        assert_eq!(prefs.plugin_setting("blitz.other", "x"), Some("y"));
    }

    #[test]
    fn prefs_round_trip_and_tolerate_damage() {
        let dir = std::env::temp_dir().join(format!("blitz-prefs-{}", std::process::id()));
        let path = dir.join("prefs.json");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(Prefs::load(&path), Prefs::default());
        let mut prefs = Prefs {
            shell: Some("blitz.command-prompt/cmd".into()),
            current_directory: true,
            ..Prefs::default()
        };
        prefs.set_plugin_enabled("blitz.snake", true);
        assert!(prefs.permission_granted("blitz.snake", "custom_tabs", true));
        assert!(!prefs.permission_granted("third.party", "custom_tabs", false));
        prefs.set_permission("third.party", "custom_tabs", true);
        assert!(prefs.permission_granted("third.party", "custom_tabs", false));
        prefs.save(&path).expect("saved");
        assert_eq!(Prefs::load(&path), prefs);
        prefs.forget_plugin("third.party");
        assert!(!prefs.permission_granted("third.party", "custom_tabs", false));
        std::fs::write(&path, "{ not json").expect("damaged");
        assert_eq!(Prefs::load(&path), Prefs::default());
        std::fs::write(&path, r#"{"shell": "x", "future": 1}"#).expect("newer");
        let loaded = Prefs::load(&path);
        assert_eq!(loaded.shell.as_deref(), Some("x"));
        assert!(!loaded.current_directory);
        std::fs::remove_dir_all(&dir).expect("cleaned up");
    }
}
