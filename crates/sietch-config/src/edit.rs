//! Edits to config text through `toml_edit`, so comments and formatting that
//! people wrote by hand survive.

use toml_edit::{ArrayOfTables, DocumentMut, Table, value};

/// Why an edit could not be made.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EditError {
    #[error("the file is not valid TOML: {0}")]
    Parse(String),
    #[error("the file has no `[[rule]]` entries")]
    NoRules,
    #[error("the file has {len} rules; there is no rule at index {index}")]
    OutOfRange { index: usize, len: usize },
}

fn rules_mut(doc: &mut DocumentMut) -> Result<&mut ArrayOfTables, EditError> {
    doc.get_mut("rule")
        .and_then(toml_edit::Item::as_array_of_tables_mut)
        .ok_or(EditError::NoRules)
}

fn parse(text: &str) -> Result<DocumentMut, EditError> {
    text.parse::<DocumentMut>()
        .map_err(|err| EditError::Parse(err.to_string()))
}

/// Moves the rule at `from` to index `to` among this file's `[[rule]]`
/// entries, carrying its comments with it. Other tables stay where they are.
pub fn move_rule(text: &str, from: usize, to: usize) -> Result<String, EditError> {
    let mut doc = parse(text)?;
    let rules = rules_mut(&mut doc)?;
    let len = rules.len();
    for index in [from, to] {
        if index >= len {
            return Err(EditError::OutOfRange { index, len });
        }
    }
    let mut tables: Vec<Table> = rules.iter().cloned().collect();
    // Each `[[rule]]` keeps a document position, which decides where it is
    // printed among other tables. The moved rules take over the slots in
    // order, so rules interleaved with other tables stay interleaved.
    let positions: Vec<Option<isize>> = tables.iter().map(Table::position).collect();
    let moved = tables.remove(from);
    tables.insert(to, moved);
    rules.clear();
    for (mut table, position) in tables.into_iter().zip(positions) {
        table.set_position(position);
        rules.push(table);
    }
    Ok(doc.to_string())
}

/// Enables or disables the rule at `index` among this file's rules. Enabling
/// removes `enabled = false` rather than writing the default.
pub fn set_rule_enabled(text: &str, index: usize, enabled: bool) -> Result<String, EditError> {
    let mut doc = parse(text)?;
    let rules = rules_mut(&mut doc)?;
    let len = rules.len();
    let rule = rules
        .get_mut(index)
        .ok_or(EditError::OutOfRange { index, len })?;
    if enabled {
        rule.remove("enabled");
    } else {
        rule.insert("enabled", value(false));
    }
    Ok(doc.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = r#"# My rules.

[plan.p]
destination = "d"   # where it goes
schedule = "hourly"

# Broad picks.
[[rule]]
name = "one"
match = "glob:~/a/**"   # keep this comment
action = "include"

# Then deselect.
[[rule]]
name = "two"
match = "name:target"
action = "exclude"

[[rule]]
name = "three"
match = "name:*.tmp"
action = "exclude"
"#;

    fn names(text: &str) -> Vec<String> {
        let doc: DocumentMut = text.parse().unwrap();
        doc["rule"]
            .as_array_of_tables()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_owned())
            .collect()
    }

    #[test]
    fn move_keeps_comments_with_their_rule() {
        let out = move_rule(TEXT, 2, 0).unwrap();
        assert_eq!(names(&out), ["three", "one", "two"]);
        assert!(
            out.starts_with("# My rules.\n\n[plan.p]\ndestination = \"d\"   # where it goes\n")
        );
        assert!(out.contains("# Broad picks.\n[[rule]]\nname = \"one\"\nmatch = \"glob:~/a/**\"   # keep this comment\n"));
        assert!(out.contains("# Then deselect.\n[[rule]]\nname = \"two\""));
        // Moving back restores the original text exactly.
        assert_eq!(move_rule(&out, 0, 2).unwrap(), TEXT);
    }

    #[test]
    fn move_checks_bounds() {
        assert_eq!(
            move_rule(TEXT, 0, 3),
            Err(EditError::OutOfRange { index: 3, len: 3 })
        );
        assert_eq!(move_rule("[plan.p]\n", 0, 0), Err(EditError::NoRules));
    }

    #[test]
    fn enable_and_disable() {
        let off = set_rule_enabled(TEXT, 1, false).unwrap();
        assert!(off.contains("action = \"exclude\"\nenabled = false\n"));
        assert_eq!(set_rule_enabled(&off, 1, true).unwrap(), TEXT);
    }
}
