//! Reading a model's reply. Small models wrap JSON in prose, fences or their own reasoning.

use serde_json::Value;

/// A proposed change to one Blitz setting.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SettingChange {
    /// Setting key in `section.key` form.
    pub key: String,
    /// Proposed value formatted as expected by `blitz_settings::update`.
    pub value: String,
}

/// A command, optional proposed setting changes, and what they do. At least one is present.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Answer {
    /// The command, free of control and invisible characters other than line feeds.
    pub command: String,
    /// One or two plain sentences.
    pub explanation: String,
    /// Proposed Blitz setting changes awaiting user approval.
    pub settings: Vec<SettingChange>,
}

const MAX_COMMAND: usize = 4000;
const MAX_EXPLANATION: usize = 600;
const MAX_SETTING_CHANGES: usize = 16;
const MAX_SETTING_VALUE: usize = 200;

/// Characters that show nothing, or reorder what is shown, so a command could read as one
/// thing and run as another.
fn deceptive(c: char) -> bool {
    matches!(c,
        '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
        | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{e0000}'..='\u{e007f}')
}

/// Text on one line, without control or invisible characters.
pub(crate) fn plain(text: &str, limit: usize) -> String {
    let text: String = text
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|&c| !c.is_control() && !deceptive(c))
        .collect();
    let words: Vec<_> = text.split_whitespace().collect();
    words.join(" ").chars().take(limit).collect()
}

/// A command fit to show and insert: continued lines become one, and nothing else is changed.
fn command(text: &str) -> Option<String> {
    let text = text.replace("\r\n", "\n").replace("\\\n", " ");
    let text: String = text
        .trim()
        .chars()
        .map(|c| if c == '\t' { ' ' } else { c })
        .filter(|&c| c == '\n' || (!c.is_control() && !deceptive(c)))
        .collect();
    // Half a command is worse than none.
    (text.chars().count() <= MAX_COMMAND).then_some(text)
}

/// Strips matching outer single or double quotes that models sometimes emit around setting
/// values (for example `'"en"'` -> `"en"`).
fn unquote(text: &str) -> &str {
    let mut trimmed = text.trim();
    while trimmed.len() >= 2
        && ((trimmed.starts_with('"') && trimmed.ends_with('"'))
            || (trimmed.starts_with('\'') && trimmed.ends_with('\'')))
    {
        trimmed = trimmed[1..trimmed.len() - 1].trim();
    }
    trimmed
}

/// Reads proposed setting changes from a JSON array.
fn setting_changes(value: Option<&Value>) -> Vec<SettingChange> {
    let Some(items) = value.and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut changes = Vec::new();
    for item in items.iter().take(MAX_SETTING_CHANGES) {
        let Some(raw_key) = item.get("key").and_then(Value::as_str) else {
            continue;
        };
        let key = plain(unquote(raw_key), 80);
        if key.is_empty() || !key.contains('.') {
            continue;
        }
        let raw_value = match item.get("value") {
            Some(Value::String(s)) => unquote(s).to_owned(),
            Some(Value::Bool(b)) => b.to_string(),
            Some(Value::Number(n)) => n.to_string(),
            Some(Value::Array(arr)) => arr
                .iter()
                .filter_map(Value::as_str)
                .map(unquote)
                .collect::<Vec<_>>()
                .join(", "),
            _ => continue,
        };
        let value = plain(&raw_value, MAX_SETTING_VALUE);
        if !value.is_empty()
            || matches!(item.get("value"), Some(Value::String(_) | Value::Array(_)))
        {
            changes.push(SettingChange { key, value });
        }
    }
    changes
}

/// The first JSON object in `text` that has one of the answer fields.
fn object(text: &str) -> Option<Value> {
    text.match_indices('{').find_map(|(at, _)| {
        let mut values = serde_json::Deserializer::from_str(&text[at..]).into_iter::<Value>();
        values.next()?.ok().filter(|value| {
            value.get("command").is_some()
                || value.get("explanation").is_some()
                || value.get("settings").is_some()
        })
    })
}

/// The contents of the first fenced block and the text around it.
fn fenced(text: &str) -> Option<(&str, String)> {
    let (before, rest) = text.split_once("```")?;
    let (_, rest) = rest.split_once('\n')?;
    let (block, after) = rest.split_once("```")?;
    Some((block, format!("{before} {after}")))
}

impl Answer {
    /// Reads a reply, or nothing if it holds neither a command nor an explanation.
    pub(crate) fn parse(reply: &str) -> Option<Self> {
        let text = reply
            .rsplit_once("</think>")
            .map_or(reply, |(_, answer)| answer);
        let (raw, explanation, settings) = if let Some(value) = object(text) {
            let field = |name: &str| value[name].as_str().unwrap_or_default().to_owned();
            (
                field("command"),
                field("explanation"),
                setting_changes(value.get("settings")),
            )
        } else if let Some((block, around)) = fenced(text) {
            (block.to_owned(), around, Vec::new())
        } else {
            (String::new(), text.to_owned(), Vec::new())
        };
        let command = if settings.is_empty() {
            command(&raw)?
        } else {
            String::new()
        };
        let answer = Self {
            command,
            explanation: plain(&explanation, MAX_EXPLANATION),
            settings,
        };
        (!answer.command.is_empty()
            || !answer.explanation.is_empty()
            || !answer.settings.is_empty())
        .then_some(answer)
    }

    /// Whether the command can go on the prompt without a line feed running part of it.
    pub fn single_line(&self) -> bool {
        !self.command.is_empty() && !self.command.contains('\n')
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replies_are_read_through_fences_prose_and_reasoning() {
        let plain = r#"{"command":"ls -a","explanation":"Lists all."}"#;
        for reply in [
            plain.to_owned(),
            format!("```json\n{plain}\n```"),
            format!("Sure {{here}} it is: {plain} Enjoy!"),
            format!("<think>{{\"command\":\"rm\"}}</think>{plain}"),
        ] {
            let answer = Answer::parse(&reply).expect("an answer");
            assert_eq!(answer.command, "ls -a", "{reply}");
            assert_eq!(answer.explanation, "Lists all.");
        }
        let answer = Answer::parse("Use this:\n```sh\ndf -h\n```").expect("an answer");
        assert_eq!(
            (&*answer.command, &*answer.explanation),
            ("df -h", "Use this:")
        );
        let prose = Answer::parse("That is a  warning.\n").expect("an answer");
        assert!(prose.command.is_empty());
        assert_eq!(prose.explanation, "That is a warning.");
        assert_eq!(Answer::parse(" <think>hm</think> "), None);
    }

    #[test]
    fn commands_cannot_hide_or_smuggle_anything() {
        let parse = |command: &str| {
            let reply = serde_json::json!({"command": command}).to_string();
            Answer::parse(&reply).expect("an answer")
        };
        let hidden = parse("echo\u{1b}[201~ a\u{202e}b\u{200b}\u{7}\u{9b}\r\n");
        assert_eq!(hidden.command, "echo[201~ ab");
        assert!(hidden.single_line());
        assert_eq!(parse("tar \\\n  -x").command, "tar    -x");
        assert!(!parse("cd /\nls").single_line());
        let long = serde_json::json!({"command": "x".repeat(MAX_COMMAND + 1)}).to_string();
        assert_eq!(Answer::parse(&long), None);
    }

    #[test]
    fn settings_changes_drop_redundant_command() {
        let reply = serde_json::json!({
            "command": "blitz config set ui.theme \"Tokyo Night\"",
            "explanation": "Switches the theme to Tokyo Night.",
            "settings": [
                {"key": "ui.theme", "value": "Tokyo Night"}
            ]
        })
        .to_string();
        let answer = Answer::parse(&reply).expect("an answer");
        assert!(answer.command.is_empty());
        assert_eq!(answer.settings.len(), 1);
        assert_eq!(answer.settings[0].key, "ui.theme");
        assert_eq!(answer.settings[0].value, "Tokyo Night");
    }

    #[test]
    fn parses_proposed_setting_changes() {
        let reply = serde_json::json!({
            "command": "",
            "explanation": "Switches theme and disables banner.",
            "settings": [
                {"key": "ui.theme", "value": "Tokyo Night"},
                {"key": "ui.language", "value": "\"en\""},
                {"key": "terminal.font_family", "value": "'Geist Mono'"},
                {"key": "terminal.banner", "value": false},
                {"key": "terminal.font_size", "value": 14},
                {"key": "invalid", "value": "nope"}
            ]
        })
        .to_string();
        let answer = Answer::parse(&reply).expect("an answer");
        assert_eq!(
            answer.settings,
            vec![
                SettingChange {
                    key: "ui.theme".into(),
                    value: "Tokyo Night".into(),
                },
                SettingChange {
                    key: "ui.language".into(),
                    value: "en".into(),
                },
                SettingChange {
                    key: "terminal.font_family".into(),
                    value: "Geist Mono".into(),
                },
                SettingChange {
                    key: "terminal.banner".into(),
                    value: "false".into(),
                },
                SettingChange {
                    key: "terminal.font_size".into(),
                    value: "14".into(),
                },
            ]
        );
    }
}
