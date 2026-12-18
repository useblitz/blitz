//! Reading a model's reply. Small models wrap JSON in prose, fences or their own reasoning.

use serde_json::Value;

/// A command and what it does. Either may be empty, never both.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Answer {
    /// The command, free of control and invisible characters other than line feeds.
    pub command: String,
    /// One or two plain sentences.
    pub explanation: String,
}

const MAX_COMMAND: usize = 4000;
const MAX_EXPLANATION: usize = 600;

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

/// The first JSON object in `text` that has one of the two fields.
fn object(text: &str) -> Option<Value> {
    text.match_indices('{').find_map(|(at, _)| {
        let mut values = serde_json::Deserializer::from_str(&text[at..]).into_iter::<Value>();
        values
            .next()?
            .ok()
            .filter(|value| value.get("command").is_some() || value.get("explanation").is_some())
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
        let (raw, explanation) = if let Some(value) = object(text) {
            let field = |name: &str| value[name].as_str().unwrap_or_default().to_owned();
            (field("command"), field("explanation"))
        } else if let Some((block, around)) = fenced(text) {
            (block.to_owned(), around)
        } else {
            (String::new(), text.to_owned())
        };
        let answer = Self {
            command: command(&raw)?,
            explanation: plain(&explanation, MAX_EXPLANATION),
        };
        (!answer.command.is_empty() || !answer.explanation.is_empty()).then_some(answer)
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
}
