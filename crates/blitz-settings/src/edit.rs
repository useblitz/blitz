//! Single-setting edits from the native settings page.

use super::{
    Loaded, SPECS, Value, parse,
    schema::{Kind, Raw},
};
use std::{
    fs,
    io::{self, Write},
    path::Path,
};
use toml_edit::{DocumentMut, Item, Table};

fn edit(text: &str, key: &str, input: Option<&str>) -> io::Result<(String, Loaded)> {
    let invalid = io::Error::other;
    let spec = SPECS
        .iter()
        .find(|spec| key.split_once('.') == Some((spec.section, spec.key)))
        .ok_or_else(|| invalid("Unknown setting"))?;
    let value = match input {
        None => spec.kind.default_value(),
        Some(s) => {
            let raw = match spec.kind {
                Kind::Number { .. } => {
                    Raw::Number(s.trim().parse().map_err(|_| invalid("Enter a number"))?)
                }
                Kind::Bool(_) => {
                    Raw::Bool(s.parse().map_err(|_| invalid("Expected true or false"))?)
                }
                Kind::Choice(..) | Kind::Text(_) => Raw::Text(s),
                Kind::List(_) if s.trim().is_empty() => Raw::List(vec![]),
                Kind::List(_) => Raw::List(s.split(',').map(Some).collect()),
            };
            spec.kind
                .check(raw)
                .map_err(|reason| io::Error::other(reason.english()))?
        }
    };
    let mut doc = text
        .parse::<DocumentMut>()
        .map_err(|_| invalid("Fix the syntax in settings.toml before editing"))?;
    let table = doc
        .entry(spec.section)
        .or_insert(Item::Table(Table::new()))
        .as_table_like_mut()
        .ok_or_else(|| invalid("Fix the section in settings.toml before editing"))?;
    let mut new = match value {
        Value::Text(s) => toml_edit::Value::from(s),
        Value::Choice(s) => s.into(),
        Value::Bool(b) => b.into(),
        Value::Number(n) => n.into(),
        Value::List(items) => toml_edit::Array::from_iter(items).into(),
    };
    if let Some(item) = table.get_mut(spec.key) {
        let old = item
            .as_value_mut()
            .ok_or_else(|| invalid("Fix the table in settings.toml before editing"))?;
        *new.decor_mut() = old.decor().clone();
        *old = new;
    } else {
        table.insert(spec.key, Item::Value(new));
    }
    let output = doc.to_string();
    let loaded = parse(&output).map_err(|e| io::Error::other(e.to_string()))?;
    Ok((output, loaded))
}

/// Updates one dotted key, or restores its schema default for `None`. Font fallbacks are
/// comma-separated. Re-read before each edit so changes from other editors survive.
pub fn update(path: &Path, key: &str, input: Option<&str>) -> io::Result<Loaded> {
    // Replace the target of a linked dotfile, keeping the link itself intact.
    let path = fs::canonicalize(path)?;
    let path = path.as_path();
    let source = fs::read_to_string(path)?;
    let (output, loaded) = edit(&source, key, input)?;
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new(".")))?;
    tmp.write_all(output.as_bytes())?;
    tmp.as_file()
        .set_permissions(fs::metadata(path)?.permissions())?;
    if fs::read_to_string(path)? != source {
        return Err(io::Error::other("Settings changed on disk. Try again."));
    }
    tmp.persist(path)?;
    Ok(loaded)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_setting_can_reset_in_the_commented_template() -> io::Result<()> {
        let mut text = crate::template();
        for spec in SPECS {
            let key = format!("{}.{}", spec.section, spec.key);
            let (next, loaded) = edit(&text, &key, None)?;
            assert!(loaded.problems.is_empty(), "{key}");
            assert_eq!(loaded.settings, crate::Settings::default());
            text = next;
        }
        Ok(())
    }

    #[test]
    fn font_list_and_inline_table_survive_sequential_edits() -> io::Result<()> {
        let (text, loaded) = edit(
            "ui = { theme = 'Sublime Monokai' } # palette\n",
            "terminal.font_fallbacks",
            Some("Consolas, Symbols Nerd Font Mono"),
        )?;
        assert_eq!(
            loaded.settings.terminal.font_fallbacks,
            ["Consolas", "Symbols Nerd Font Mono"]
        );
        let (text, loaded) = edit(&text, "ui.reduced_motion", Some("true"))?;
        assert!(loaded.settings.ui.reduced_motion);
        assert_eq!(loaded.settings.ui.theme, "Sublime Monokai");
        assert!(text.contains("# palette"));
        let (_, empty) = edit(&text, "terminal.font_fallbacks", Some(""))?;
        assert!(empty.settings.terminal.font_fallbacks.is_empty());
        Ok(())
    }

    #[test]
    fn edits_preserve_comments_other_keys_and_reset_to_schema_defaults() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("settings.toml");
        fs::write(
            &path,
            "# personal\n[terminal]\nfont_size = 18 # large\nother = 'unchanged'\n",
        )?;
        let updated = update(&path, "terminal.font_size", Some("16"))?;
        assert_eq!(updated.settings.terminal.font_size, 16.);
        let text = fs::read_to_string(&path)?;
        assert!(
            text.contains("# personal")
                && text.contains("# large")
                && text.contains("other = 'unchanged'")
        );
        let reset = update(&path, "terminal.font_size", None)?;
        assert_eq!(reset.settings, super::super::Settings::default());
        let next = update(&path, "ui.vertical_tabs", Some("true"))?;
        assert!(next.settings.ui.vertical_tabs);
        Ok(())
    }
    #[test]
    fn rejects_invalid_values_and_broken_documents_without_writing() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("settings.toml");
        for (text, broken) in [
            ("[ui", true),
            ("ui = 4", true),
            ("[ui]\ntheme = 'Blitz Light'", false),
        ] {
            fs::write(&path, text)?;
            assert!(update(&path, "ui.vertical_tabs", Some("yes")).is_err());
            if broken {
                assert!(update(&path, "ui.vertical_tabs", Some("true")).is_err());
            }
            assert!(update(&path, "terminal.font_size", Some("50")).is_err());
            assert_eq!(fs::read_to_string(&path)?, text);
        }
        Ok(())
    }
}
