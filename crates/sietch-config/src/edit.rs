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
    #[error("destination `{0}` is already defined")]
    DestinationExists(String),
    #[error("the file doesn't define destination `{0}`")]
    NoDestination(String),
    #[error("plan `{0}` is already defined")]
    PlanExists(String),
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

/// Whether `text` defines `[destination.<id>]`.
pub fn defines_destination(text: &str, id: &str) -> bool {
    parse(text).is_ok_and(|doc| {
        doc.get("destination")
            .and_then(toml_edit::Item::as_table_like)
            .is_some_and(|t| t.contains_key(id))
    })
}

/// Adds `[destination.<id>]` with `plugin`, then `settings` in order, then
/// `password` if given, at the end of the file.
pub fn add_destination(
    text: &str,
    id: &str,
    plugin: &str,
    settings: &[(&str, &str)],
    password: Option<&str>,
) -> Result<String, EditError> {
    let mut doc = parse(text)?;
    if defines_destination(text, id) {
        return Err(EditError::DestinationExists(id.to_owned()));
    }
    let destinations = doc
        .entry("destination")
        .or_insert_with(|| {
            let mut table = Table::new();
            table.set_implicit(true);
            toml_edit::Item::Table(table)
        })
        .as_table_mut()
        .ok_or_else(|| EditError::Parse("`destination` must be a table".to_owned()))?;
    let mut table = Table::new();
    table.insert("plugin", value(plugin));
    for (key, setting) in settings {
        table.insert(key, value(*setting));
    }
    if let Some(password) = password {
        table.insert("password", value(password));
    }
    if !text.is_empty() && !text.ends_with("\n\n") {
        table.decor_mut().set_prefix("\n");
    }
    destinations.insert(id, toml_edit::Item::Table(table));
    Ok(doc.to_string())
}

/// Whether `text` has a `[plan.<id>]` table.
pub fn defines_plan(text: &str, id: &str) -> bool {
    parse(text).is_ok_and(|doc| {
        doc.get("plan")
            .and_then(toml_edit::Item::as_table)
            .is_some_and(|t| t.contains_key(id))
    })
}

/// Adds `[plan.<id>]` going to `destination` on `schedule`, and for each
/// of `folders` a `[[rule]]` that includes it in the plan, at the end of
/// the file. Folders are written as given (`~/Documents`).
pub fn add_plan(
    text: &str,
    id: &str,
    destination: &str,
    schedule: &str,
    folders: &[&str],
) -> Result<String, EditError> {
    let mut doc = parse(text)?;
    if defines_plan(text, id) {
        return Err(EditError::PlanExists(id.to_owned()));
    }
    let plans = doc
        .entry("plan")
        .or_insert_with(|| {
            let mut table = Table::new();
            table.set_implicit(true);
            toml_edit::Item::Table(table)
        })
        .as_table_mut()
        .ok_or_else(|| EditError::Parse("`plan` must be a table".to_owned()))?;
    let mut table = Table::new();
    table.insert("destination", value(destination));
    table.insert("schedule", value(schedule));
    if !text.is_empty() && !text.ends_with("\n\n") {
        table.decor_mut().set_prefix("\n");
    }
    plans.insert(id, toml_edit::Item::Table(table));
    if !folders.is_empty() {
        let rules = doc
            .entry("rule")
            .or_insert_with(|| toml_edit::Item::ArrayOfTables(ArrayOfTables::new()))
            .as_array_of_tables_mut()
            .ok_or_else(|| EditError::Parse("`rule` must be an array of tables".to_owned()))?;
        for folder in folders {
            let folder = folder.trim_end_matches('/');
            let mut rule = Table::new();
            rule.insert("name", value(format!("{id}: {folder}")));
            rule.insert("match", value(format!("glob:{folder}/**")));
            rule.insert("action", value("include"));
            let mut to = toml_edit::Array::new();
            to.push(id);
            rule.insert("to", value(to));
            rule.decor_mut().set_prefix("\n");
            rules.push(rule);
        }
    }
    Ok(doc.to_string())
}

/// Removes `[destination.<id>]` and the comments above it.
pub fn remove_destination(text: &str, id: &str) -> Result<String, EditError> {
    let mut doc = parse(text)?;
    let destinations = doc
        .get_mut("destination")
        .and_then(toml_edit::Item::as_table_mut)
        .ok_or_else(|| EditError::NoDestination(id.to_owned()))?;
    destinations
        .remove(id)
        .ok_or_else(|| EditError::NoDestination(id.to_owned()))?;
    if destinations.is_empty() && destinations.is_implicit() {
        doc.remove("destination");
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

    #[test]
    fn destinations_are_added_and_removed_keeping_the_rest() {
        let text = "# Where backups go.\n[destination.usb]\nplugin = \"local\"   # built in\npath = \"/mnt/usb\"\npassword = \"env://PW\"\n\n# Plans.\n[plan.p]\ndestination = \"usb\"\nschedule = \"daily\"\n";
        let added = add_destination(
            text,
            "nas",
            "local",
            &[("path", "/mnt/nas")],
            Some("op://v/nas/pw"),
        )
        .unwrap();
        // It goes after the other destinations, not at the end of the file.
        assert_eq!(
            added,
            text.replace(
                "\n# Plans.",
                "\n[destination.nas]\nplugin = \"local\"\npath = \"/mnt/nas\"\npassword = \"op://v/nas/pw\"\n\n# Plans."
            )
        );
        assert!(defines_destination(&added, "nas"));
        assert_eq!(
            add_destination(&added, "usb", "local", &[], Some("env://X")),
            Err(EditError::DestinationExists("usb".into()))
        );
        assert_eq!(remove_destination(&added, "nas").unwrap(), text);
        let without_usb = remove_destination(text, "usb").unwrap();
        assert_eq!(
            without_usb,
            "\n# Plans.\n[plan.p]\ndestination = \"usb\"\nschedule = \"daily\"\n"
        );
        assert_eq!(
            remove_destination(&without_usb, "usb"),
            Err(EditError::NoDestination("usb".into()))
        );
        let first =
            add_destination("", "usb", "local", &[("path", "/x")], Some("env://PW")).unwrap();
        assert_eq!(
            first,
            "[destination.usb]\nplugin = \"local\"\npath = \"/x\"\npassword = \"env://PW\"\n"
        );
    }

    #[test]
    fn plans_are_added_with_a_rule_per_folder() {
        let text = "[destination.usb]\nplugin = \"local\"\npath = \"/x\"\n";
        let added = add_plan(
            text,
            "docs",
            "usb",
            "daily 03:00",
            &["~/Documents/", "~/Pictures"],
        )
        .unwrap();
        let loaded = crate::Config::from_toml(&added, "/home/u").unwrap();
        let plan = &loaded.config.plan[&sietch_types::PlanId::new("docs").unwrap()];
        assert_eq!(plan.destination.as_str(), "usb");
        assert_eq!(loaded.config.rule.len(), 2);
        assert!(added.contains("match = \"glob:~/Documents/**\""));
        assert!(added.contains("to = [\"docs\"]"));
        assert!(added.starts_with(text));
        assert_eq!(
            add_plan(&added, "docs", "usb", "hourly", &[]),
            Err(EditError::PlanExists("docs".into()))
        );
    }
}
