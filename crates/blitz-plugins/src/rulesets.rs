//! Declarative speed and resilience rulesets for common command-line tools.
//!
//! One small TOML file per tool lives in the repository's `rulesets`
//! directory and is compiled into Blitz, like the plugin manifests. A
//! ruleset names the tool and, for every setting it applies, cites the
//! tool's documentation and says why the setting cannot change results.
//!
//! The policy is strict, because a ruleset runs for every new tab:
//!
//! - A variable is set only when the user has not set it, in either the
//!   launch environment or the environment inherited from the process. On
//!   Windows the comparison ignores ASCII case, like the platform itself.
//! - A setting may only change speed or resilience. It must never change
//!   what the tool installs, resolves or reports: no suppressed security
//!   output, no stale data, no config-file shadowing, no daemons, and no
//!   unbounded parallelism.
//! - Git settings travel through `GIT_CONFIG_COUNT`, `GIT_CONFIG_KEY_<n>`
//!   and `GIT_CONFIG_VALUE_<n>`, appended after any pairs the user already
//!   set, never over them.
//!
//! Variables are inert unless the tool runs, so every ruleset can apply to
//! every new tab without checking whether the tool is installed.

use serde::Deserialize;
use std::sync::OnceLock;
use thiserror::Error;

use crate::Launch;

/// Why a ruleset file was rejected.
#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum RulesetError {
    /// The TOML did not parse or did not match the schema.
    #[error("invalid ruleset: {0}")]
    Syntax(String),
    /// The ruleset names no tool.
    #[error("ruleset names no tool")]
    NoTool,
    /// A setting is incomplete: it needs a name, a value, a documentation
    /// URL and a reason it is non-breaking.
    #[error("ruleset `{tool}` has an incomplete {kind} entry")]
    Incomplete {
        /// The tool the entry belongs to.
        tool: String,
        /// Which kind of entry it is: `env` or `git_config`.
        kind: &'static str,
    },
}

/// One environment variable a ruleset applies when unset.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Variable {
    /// The variable name, such as `CARGO_NET_RETRY`.
    pub name: String,
    /// The value to set when the variable is unset.
    pub value: String,
    /// Official documentation for the variable.
    pub docs: String,
    /// Why applying it cannot change the tool's results.
    pub why: String,
}

/// One Git config setting a ruleset applies through the environment.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct GitConfig {
    /// The config key, such as `fetch.parallel`.
    pub key: String,
    /// The value to set.
    pub value: String,
    /// Official documentation for the setting.
    pub docs: String,
    /// Why applying it cannot change the tool's results.
    pub why: String,
}

/// The settings of one tool.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Ruleset {
    /// The tool, such as `git` or `npm`.
    pub tool: String,
    /// Environment variables to set when unset.
    #[serde(default)]
    pub env: Vec<Variable>,
    /// Git config settings to append when not already set.
    #[serde(default)]
    pub git_config: Vec<GitConfig>,
}

impl Ruleset {
    /// Parses one ruleset file, rejecting incomplete entries so a bundled
    /// file cannot silently lose its documentation or its rationale.
    pub fn parse(text: &str) -> Result<Self, RulesetError> {
        let ruleset: Self =
            toml::from_str(text).map_err(|err| RulesetError::Syntax(err.to_string()))?;
        if ruleset.tool.trim().is_empty() {
            return Err(RulesetError::NoTool);
        }
        for variable in &ruleset.env {
            if incomplete(
                &variable.name,
                &variable.value,
                &variable.docs,
                &variable.why,
            ) {
                return Err(RulesetError::Incomplete {
                    tool: ruleset.tool.clone(),
                    kind: "env",
                });
            }
        }
        for setting in &ruleset.git_config {
            if incomplete(&setting.key, &setting.value, &setting.docs, &setting.why) {
                return Err(RulesetError::Incomplete {
                    tool: ruleset.tool.clone(),
                    kind: "git_config",
                });
            }
        }
        Ok(ruleset)
    }
}

fn incomplete(name: &str, value: &str, docs: &str, why: &str) -> bool {
    name.trim().is_empty()
        || value.trim().is_empty()
        || !docs.starts_with("https://")
        || why.trim().is_empty()
}

/// Rulesets shipped with Blitz, compiled in like the plugin manifests.
pub const BUNDLED_RULESETS: &[&str] = &[
    include_str!("../../../rulesets/git.toml"),
    include_str!("../../../rulesets/npm.toml"),
    include_str!("../../../rulesets/cargo.toml"),
    include_str!("../../../rulesets/pip.toml"),
    include_str!("../../../rulesets/uv.toml"),
    include_str!("../../../rulesets/yarn.toml"),
    include_str!("../../../rulesets/pnpm.toml"),
];

/// Every bundled ruleset, parsed once. The files are compiled in and a test
/// parses each one, so a parse failure here is a broken invariant, not input.
pub fn bundled() -> &'static [Ruleset] {
    static RULESETS: OnceLock<Vec<Ruleset>> = OnceLock::new();
    RULESETS.get_or_init(|| {
        BUNDLED_RULESETS
            .iter()
            .map(|text| Ruleset::parse(text).expect("bundled ruleset parses; covered by tests"))
            .collect()
    })
}

/// Applies every bundled ruleset to a launch's environment: variables the
/// launch or the inherited process environment does not already set, and
/// Git config pairs appended after the ones already there. Does nothing
/// when `enabled` is false, which is the `terminal.tool_rulesets` setting.
pub fn apply(launch: &mut Launch, enabled: bool) {
    let inherited: Vec<(String, String)> = std::env::vars_os()
        .map(|(name, value)| {
            (
                name.to_string_lossy().into_owned(),
                value.to_string_lossy().into_owned(),
            )
        })
        .collect();
    apply_to(
        &mut launch.env,
        &inherited,
        cfg!(target_os = "windows"),
        enabled,
        bundled(),
    );
}

fn apply_to(
    env: &mut Vec<(String, String)>,
    inherited: &[(String, String)],
    case_insensitive: bool,
    enabled: bool,
    rulesets: &[Ruleset],
) {
    if !enabled {
        return;
    }
    for ruleset in rulesets {
        for variable in &ruleset.env {
            if !is_set(env, inherited, &variable.name, case_insensitive) {
                env.push((variable.name.clone(), variable.value.clone()));
            }
        }
        apply_git_config(env, inherited, case_insensitive, &ruleset.git_config);
    }
}

/// Whether a name is present in the launch or the inherited environment.
fn is_set(
    env: &[(String, String)],
    inherited: &[(String, String)],
    name: &str,
    case_insensitive: bool,
) -> bool {
    find(env, name, case_insensitive).is_some() || find(inherited, name, case_insensitive).is_some()
}

fn find(env: &[(String, String)], name: &str, case_insensitive: bool) -> Option<usize> {
    env.iter()
        .position(|(key, _)| name_eq(key, name, case_insensitive))
}

fn name_eq(left: &str, right: &str, case_insensitive: bool) -> bool {
    if case_insensitive {
        left.eq_ignore_ascii_case(right)
    } else {
        left == right
    }
}

/// The effective value of a variable: the launch value wins over inherited.
fn effective<'a>(
    env: &'a [(String, String)],
    inherited: &'a [(String, String)],
    name: &str,
    case_insensitive: bool,
) -> Option<&'a str> {
    find(env, name, case_insensitive)
        .map(|i| env[i].1.as_str())
        .or_else(|| find(inherited, name, case_insensitive).map(|i| inherited[i].1.as_str()))
}

/// Appends Git config pairs after the ones the effective environment
/// already declares. An unparsable existing count leaves Git untouched:
/// the user's environment is kept exactly as is rather than guessed at.
fn apply_git_config(
    env: &mut Vec<(String, String)>,
    inherited: &[(String, String)],
    case_insensitive: bool,
    settings: &[GitConfig],
) {
    if settings.is_empty() {
        return;
    }
    let mut count = match effective(env, inherited, "GIT_CONFIG_COUNT", case_insensitive) {
        None => 0,
        Some(value) => match value.trim().parse::<usize>() {
            Ok(count) => count,
            Err(_) => return,
        },
    };
    let existing: Vec<String> = (0..count)
        .filter_map(|i| {
            effective(
                env,
                inherited,
                &format!("GIT_CONFIG_KEY_{i}"),
                case_insensitive,
            )
            .map(str::to_owned)
        })
        .collect();
    let mut appended = false;
    for setting in settings {
        if existing
            .iter()
            .any(|key| key.eq_ignore_ascii_case(&setting.key))
        {
            continue;
        }
        env.push((format!("GIT_CONFIG_KEY_{count}"), setting.key.clone()));
        env.push((format!("GIT_CONFIG_VALUE_{count}"), setting.value.clone()));
        count += 1;
        appended = true;
    }
    if appended {
        match find(env, "GIT_CONFIG_COUNT", case_insensitive) {
            Some(i) => env[i].1 = count.to_string(),
            None => env.push(("GIT_CONFIG_COUNT".to_owned(), count.to_string())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(items: &[(&str, &str)]) -> Vec<(String, String)> {
        items
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect()
    }

    fn variable(name: &str, value: &str) -> Variable {
        Variable {
            name: name.to_owned(),
            value: value.to_owned(),
            docs: "https://example.com/docs".to_owned(),
            why: "Only changes timing.".to_owned(),
        }
    }

    fn ruleset(env: Vec<Variable>, git_config: Vec<GitConfig>) -> Ruleset {
        Ruleset {
            tool: "example".to_owned(),
            env,
            git_config,
        }
    }

    #[test]
    fn every_bundled_ruleset_parses() {
        // Arrange: the compiled-in ruleset texts.
        // Act: parse each one.
        let parsed: Vec<Ruleset> = BUNDLED_RULESETS
            .iter()
            .map(|text| Ruleset::parse(text).expect("bundled ruleset parses"))
            .collect();
        // Assert: every tool is named and every entry cites documentation.
        assert!(!parsed.is_empty());
        for ruleset in &parsed {
            assert!(!ruleset.tool.is_empty());
            assert!(
                !ruleset.env.is_empty() || !ruleset.git_config.is_empty(),
                "{} applies nothing",
                ruleset.tool
            );
            for variable in &ruleset.env {
                assert!(variable.docs.starts_with("https://"), "{}", ruleset.tool);
                assert!(!variable.why.trim().is_empty(), "{}", ruleset.tool);
            }
            for setting in &ruleset.git_config {
                assert!(setting.docs.starts_with("https://"), "{}", ruleset.tool);
                assert!(!setting.why.trim().is_empty(), "{}", ruleset.tool);
            }
        }
    }

    #[test]
    fn an_incomplete_entry_is_rejected() {
        // Arrange: a variable with no documentation URL.
        let text = "tool = \"x\"\n[[env]]\nname = \"X\"\nvalue = \"1\"\nwhy = \"w\"\n";
        // Act & Assert: parsing fails rather than shipping it undocumented.
        assert!(matches!(Ruleset::parse(text), Err(RulesetError::Syntax(_))));
    }

    #[test]
    fn variables_already_in_the_launch_environment_are_kept() {
        // Arrange: the user (or a profile) already set the variable.
        let mut env = pairs(&[("CARGO_NET_RETRY", "9")]);
        let rulesets = [ruleset(vec![variable("CARGO_NET_RETRY", "5")], vec![])];
        // Act: apply.
        apply_to(&mut env, &[], false, true, &rulesets);
        // Assert: untouched, and not duplicated.
        assert_eq!(env, pairs(&[("CARGO_NET_RETRY", "9")]));
    }

    #[test]
    fn variables_in_the_inherited_environment_are_kept() {
        // Arrange: the variable comes from the process environment.
        let mut env = Vec::new();
        let inherited = pairs(&[("UV_HTTP_RETRIES", "1")]);
        let rulesets = [ruleset(vec![variable("UV_HTTP_RETRIES", "5")], vec![])];
        // Act: apply.
        apply_to(&mut env, &inherited, false, true, &rulesets);
        // Assert: nothing is added, so the inherited value stands.
        assert!(env.is_empty());
    }

    #[test]
    fn unset_variables_are_applied_once() {
        // Arrange: two rulesets naming the same variable.
        let mut env = Vec::new();
        let rulesets = [
            ruleset(vec![variable("CARGO_NET_RETRY", "5")], vec![]),
            ruleset(vec![variable("CARGO_NET_RETRY", "5")], vec![]),
        ];
        // Act: apply.
        apply_to(&mut env, &[], false, true, &rulesets);
        // Assert: exactly one entry.
        assert_eq!(env, pairs(&[("CARGO_NET_RETRY", "5")]));
    }

    #[test]
    fn names_compare_case_insensitively_when_asked() {
        // Arrange: Windows-style casing of an inherited variable.
        let mut env = Vec::new();
        let inherited = pairs(&[("cargo_net_retry", "1")]);
        let rulesets = [ruleset(vec![variable("CARGO_NET_RETRY", "5")], vec![])];
        // Act: apply with Windows name comparison.
        apply_to(&mut env, &inherited, true, true, &rulesets);
        // Assert: the user's variable wins despite the casing.
        assert!(env.is_empty());
    }

    #[test]
    fn names_compare_exactly_without_the_windows_rule() {
        // Arrange: the same casing difference, but exact comparison.
        let mut env = Vec::new();
        let inherited = pairs(&[("cargo_net_retry", "1")]);
        let rulesets = [ruleset(vec![variable("CARGO_NET_RETRY", "5")], vec![])];
        // Act: apply with exact comparison (the rule off Windows).
        apply_to(&mut env, &inherited, false, true, &rulesets);
        // Assert: the differently cased name does not count as set.
        assert_eq!(env, pairs(&[("CARGO_NET_RETRY", "5")]));
    }

    #[test]
    fn git_config_appends_after_an_existing_count() {
        // Arrange: one user pair already in the launch environment.
        let mut env = pairs(&[
            ("GIT_CONFIG_COUNT", "1"),
            ("GIT_CONFIG_KEY_0", "core.abbrev"),
            ("GIT_CONFIG_VALUE_0", "12"),
        ]);
        let rulesets = [ruleset(
            vec![],
            vec![GitConfig {
                key: "fetch.parallel".to_owned(),
                value: "8".to_owned(),
                docs: "https://example.com/docs".to_owned(),
                why: "Only changes concurrency.".to_owned(),
            }],
        )];
        // Act: apply.
        apply_to(&mut env, &[], false, true, &rulesets);
        // Assert: the user's pair is untouched and ours follows it.
        assert_eq!(
            env,
            pairs(&[
                ("GIT_CONFIG_COUNT", "2"),
                ("GIT_CONFIG_KEY_0", "core.abbrev"),
                ("GIT_CONFIG_VALUE_0", "12"),
                ("GIT_CONFIG_KEY_1", "fetch.parallel"),
                ("GIT_CONFIG_VALUE_1", "8"),
            ])
        );
    }

    #[test]
    fn git_config_appends_after_an_inherited_count() {
        // Arrange: the user's pair is inherited, not in the launch.
        let mut env = Vec::new();
        let inherited = pairs(&[
            ("GIT_CONFIG_COUNT", "1"),
            ("GIT_CONFIG_KEY_0", "core.abbrev"),
            ("GIT_CONFIG_VALUE_0", "12"),
        ]);
        let rulesets = [ruleset(
            vec![],
            vec![GitConfig {
                key: "fetch.parallel".to_owned(),
                value: "8".to_owned(),
                docs: "https://example.com/docs".to_owned(),
                why: "Only changes concurrency.".to_owned(),
            }],
        )];
        // Act: apply.
        apply_to(&mut env, &inherited, false, true, &rulesets);
        // Assert: the launch declares both pairs and leaves the rest alone.
        assert_eq!(
            env,
            pairs(&[
                ("GIT_CONFIG_KEY_1", "fetch.parallel"),
                ("GIT_CONFIG_VALUE_1", "8"),
                ("GIT_CONFIG_COUNT", "2"),
            ])
        );
    }

    #[test]
    fn git_config_starts_at_zero_without_an_existing_count() {
        // Arrange: no Git environment at all.
        let mut env = Vec::new();
        let rulesets = [ruleset(
            vec![],
            vec![GitConfig {
                key: "fetch.parallel".to_owned(),
                value: "8".to_owned(),
                docs: "https://example.com/docs".to_owned(),
                why: "Only changes concurrency.".to_owned(),
            }],
        )];
        // Act: apply.
        apply_to(&mut env, &[], false, true, &rulesets);
        // Assert: pair zero and a count of one.
        assert_eq!(
            env,
            pairs(&[
                ("GIT_CONFIG_KEY_0", "fetch.parallel"),
                ("GIT_CONFIG_VALUE_0", "8"),
                ("GIT_CONFIG_COUNT", "1"),
            ])
        );
    }

    #[test]
    fn git_config_already_set_through_the_environment_is_kept() {
        // Arrange: the user already passes fetch.parallel themselves.
        let mut env = pairs(&[
            ("GIT_CONFIG_COUNT", "1"),
            ("GIT_CONFIG_KEY_0", "fetch.parallel"),
            ("GIT_CONFIG_VALUE_0", "3"),
        ]);
        let rulesets = [ruleset(
            vec![],
            vec![GitConfig {
                key: "fetch.parallel".to_owned(),
                value: "8".to_owned(),
                docs: "https://example.com/docs".to_owned(),
                why: "Only changes concurrency.".to_owned(),
            }],
        )];
        // Act: apply.
        apply_to(&mut env, &[], false, true, &rulesets);
        // Assert: untouched.
        assert_eq!(
            env,
            pairs(&[
                ("GIT_CONFIG_COUNT", "1"),
                ("GIT_CONFIG_KEY_0", "fetch.parallel"),
                ("GIT_CONFIG_VALUE_0", "3"),
            ])
        );
    }

    #[test]
    fn git_config_with_an_unparsable_count_is_left_alone() {
        // Arrange: a count Blitz cannot read.
        let mut env = pairs(&[("GIT_CONFIG_COUNT", "many")]);
        let rulesets = [ruleset(
            vec![],
            vec![GitConfig {
                key: "fetch.parallel".to_owned(),
                value: "8".to_owned(),
                docs: "https://example.com/docs".to_owned(),
                why: "Only changes concurrency.".to_owned(),
            }],
        )];
        // Act: apply.
        apply_to(&mut env, &[], false, true, &rulesets);
        // Assert: nothing appended, nothing rewritten.
        assert_eq!(env, pairs(&[("GIT_CONFIG_COUNT", "many")]));
    }

    #[test]
    fn the_off_switch_applies_nothing() {
        // Arrange: a ruleset with both kinds of entry.
        let mut env = Vec::new();
        let rulesets = [ruleset(
            vec![variable("CARGO_NET_RETRY", "5")],
            vec![GitConfig {
                key: "fetch.parallel".to_owned(),
                value: "8".to_owned(),
                docs: "https://example.com/docs".to_owned(),
                why: "Only changes concurrency.".to_owned(),
            }],
        )];
        // Act: apply with the feature switched off.
        apply_to(&mut env, &[], false, false, &rulesets);
        // Assert: the environment is exactly as it was.
        assert!(env.is_empty());
    }
}
