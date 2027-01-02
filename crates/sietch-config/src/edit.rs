//! Edits to config text through `toml_edit`, so comments and formatting that
//! people wrote by hand survive.

use sietch_rules::{MatcherSpec, RuleSpec};
use toml_edit::{Array, ArrayOfTables, DocumentMut, InlineTable, Table, Value, value};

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
    #[error("a receive called `{0}` already exists")]
    ReceiveExists(String),
    #[error("the file has no receive called `{0}`")]
    NoReceive(String),
    #[error("the file has no secret provider called `{0}`")]
    NoSecretProvider(String),
    #[error("the file has no plugin called `{0}`")]
    NoPlugin(String),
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

fn matcher_value(spec: &MatcherSpec) -> Value {
    let list = |items: &[MatcherSpec]| Value::Array(items.iter().map(matcher_value).collect());
    let mut table = InlineTable::new();
    match spec {
        MatcherSpec::Expr(expr) => return Value::from(expr.as_str()),
        MatcherSpec::All { all } => table.insert("all", list(all)),
        MatcherSpec::Any { any } => table.insert("any", list(any)),
        MatcherSpec::Not { not } => table.insert("not", matcher_value(not)),
    };
    Value::InlineTable(table)
}

fn plans_value(plans: &[sietch_types::PlanId]) -> Value {
    Value::Array(plans.iter().map(|p| p.as_str()).collect::<Array>())
}

/// A rule's keys in the order people write them, each with its value, or
/// `None` where the rule leaves it out.
fn rule_keys(rule: &RuleSpec) -> [(&'static str, Option<Value>); 8] {
    [
        ("name", rule.name.as_ref().map(|n| Value::from(n.as_str()))),
        ("match", Some(matcher_value(&rule.matcher))),
        ("action", rule.action.map(|a| Value::from(a.as_str()))),
        ("to", rule.to.as_deref().map(plans_value)),
        (
            "to_add",
            (!rule.to_add.is_empty()).then(|| plans_value(&rule.to_add)),
        ),
        (
            "to_remove",
            (!rule.to_remove.is_empty()).then(|| plans_value(&rule.to_remove)),
        ),
        (
            "if_routed_to",
            rule.if_routed_to
                .as_ref()
                .map(|plan| Value::from(plan.as_str())),
        ),
        ("enabled", (!rule.enabled).then(|| Value::from(false))),
    ]
}

/// Writes `rule` into `table`. A key whose value doesn't change keeps its
/// formatting and comment; other keys are rewritten in the usual order.
fn fill_rule(table: &mut Table, rule: &RuleSpec) {
    let bare = |value: &Value| {
        let mut value = value.clone();
        value.decor_mut().clear();
        value.to_string()
    };
    let keys = rule_keys(rule);
    // A key that stays keeps its formatting (the padding that lines the `=`
    // up, its comment); one whose value is unchanged keeps the value as
    // written too.
    let old: Vec<(toml_edit::Key, toml_edit::Item)> = keys
        .iter()
        .filter_map(|(key, _)| {
            let (old_key, item) = table.get_key_value(key)?;
            Some((old_key.clone(), item.clone()))
        })
        .collect();
    table.clear();
    for (key, new) in keys {
        let Some(new) = new else { continue };
        match old.iter().find(|(k, _)| k.get() == key) {
            Some((old_key, item)) => {
                let item = match item.as_value() {
                    Some(value) if bare(value) == bare(&new) => item.clone(),
                    Some(value) => {
                        let mut new = new;
                        *new.decor_mut() = value.decor().clone();
                        toml_edit::Item::Value(new)
                    }
                    None => toml_edit::Item::Value(new.decorated(" ", "")),
                };
                table.insert_formatted(old_key, item);
            }
            None => {
                table.insert(key, toml_edit::Item::Value(new.decorated(" ", "")));
            }
        }
    }
}

fn rule_tables(doc: &mut DocumentMut) -> Result<&mut ArrayOfTables, EditError> {
    doc.entry("rule")
        .or_insert_with(|| toml_edit::Item::ArrayOfTables(ArrayOfTables::new()))
        .as_array_of_tables_mut()
        .ok_or_else(|| EditError::Parse("`rule` must be an array of tables".to_owned()))
}

/// Puts `rule` in place of the rule at `index`, keeping the comments above
/// it and on the lines that don't change.
pub fn replace_rule(text: &str, index: usize, rule: &RuleSpec) -> Result<String, EditError> {
    let mut doc = parse(text)?;
    let rules = rules_mut(&mut doc)?;
    let len = rules.len();
    let table = rules
        .get_mut(index)
        .ok_or(EditError::OutOfRange { index, len })?;
    fill_rule(table, rule);
    Ok(doc.to_string())
}

/// Adds `rule` at `index` among this file's rules (`index` = their count
/// adds it last), right after the rule before it.
pub fn insert_rule(text: &str, index: usize, rule: &RuleSpec) -> Result<String, EditError> {
    let mut doc = parse(text)?;
    let rules = rule_tables(&mut doc)?;
    let len = rules.len();
    if index > len {
        return Err(EditError::OutOfRange { index, len });
    }
    let mut table = Table::new();
    fill_rule(&mut table, rule);
    table.decor_mut().set_prefix("\n");
    let mut tables: Vec<Table> = rules.iter().cloned().collect();
    // Tables print sorted by position, ties in order: the new rule shares
    // its neighbour's position, so it prints next to it.
    let neighbour = if index > 0 { index - 1 } else { 0 };
    table.set_position(tables.get(neighbour).and_then(Table::position));
    tables.insert(index, table);
    rules.clear();
    for table in tables {
        rules.push(table);
    }
    Ok(doc.to_string())
}

/// Removes the rule at `index`, with the comments above it.
pub fn remove_rule(text: &str, index: usize) -> Result<String, EditError> {
    let mut doc = parse(text)?;
    let rules = rules_mut(&mut doc)?;
    let len = rules.len();
    if index >= len {
        return Err(EditError::OutOfRange { index, len });
    }
    rules.remove(index);
    if rules.is_empty() {
        doc.remove("rule");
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

fn receive_name(table: &Table) -> Option<&str> {
    table.get("name").and_then(toml_edit::Item::as_str)
}

/// Adds a `[[receive]]` at the end of the file.
pub fn add_receive(text: &str, receive: &crate::ReceiveSpec) -> Result<String, EditError> {
    let mut doc = parse(text)?;
    let receives = doc
        .entry("receive")
        .or_insert_with(|| toml_edit::Item::ArrayOfTables(ArrayOfTables::new()))
        .as_array_of_tables_mut()
        .ok_or_else(|| EditError::Parse("`receive` must be an array of tables".to_owned()))?;
    if receives
        .iter()
        .any(|t| receive_name(t) == Some(receive.name.as_str()))
    {
        return Err(EditError::ReceiveExists(receive.name.clone()));
    }
    let mut table = Table::new();
    table.insert("name", value(receive.name.as_str()));
    table.insert("from", value(receive.from.as_str()));
    table.insert(
        "match",
        toml_edit::Item::Value(matcher_value(&receive.matcher)),
    );
    table.insert("into", value(receive.into.as_str()));
    if !receive.enabled {
        table.insert("enabled", value(false));
    }
    if !text.is_empty() && !text.ends_with("\n\n") {
        table.decor_mut().set_prefix("\n");
    }
    receives.push(table);
    Ok(doc.to_string())
}

/// Takes out the `[[receive]]` called `name`.
pub fn remove_receive(text: &str, name: &str) -> Result<String, EditError> {
    let mut doc = parse(text)?;
    let receives = doc
        .get_mut("receive")
        .and_then(toml_edit::Item::as_array_of_tables_mut)
        .ok_or_else(|| EditError::NoReceive(name.to_owned()))?;
    let index = receives
        .iter()
        .position(|t| receive_name(t) == Some(name))
        .ok_or_else(|| EditError::NoReceive(name.to_owned()))?;
    receives.remove(index);
    if receives.is_empty() {
        doc.remove("receive");
    }
    Ok(doc.to_string())
}

/// Whether the file has a `[[receive]]` called `name`.
pub fn defines_receive(text: &str, name: &str) -> bool {
    parse(text).is_ok_and(|doc| {
        doc.get("receive")
            .and_then(toml_edit::Item::as_array_of_tables)
            .is_some_and(|t| t.iter().any(|t| receive_name(t) == Some(name)))
    })
}

/// Sets `[secrets] default = "<provider>"`, preserving comments and layout.
pub fn set_secret_default(text: &str, provider: &str) -> Result<String, EditError> {
    let mut doc = parse(text)?;
    let table = doc
        .entry("secrets")
        .or_insert_with(|| {
            let mut t = Table::new();
            if !text.is_empty() && !text.ends_with("\n\n") {
                t.decor_mut().set_prefix("\n");
            }
            toml_edit::Item::Table(t)
        })
        .as_table_mut()
        .ok_or_else(|| EditError::Parse("`[secrets]` must be a table".to_owned()))?;
    table.insert("default", value(provider));
    Ok(doc.to_string())
}

/// Adds or updates `[secret_provider.<name>]`, preserving surrounding comments.
pub fn upsert_secret_provider(
    text: &str,
    name: &str,
    cfg: &crate::SecretProviderConfig,
) -> Result<String, EditError> {
    let mut doc = parse(text)?;
    let providers = doc
        .entry("secret_provider")
        .or_insert_with(|| {
            let mut t = Table::new();
            t.set_implicit(true);
            toml_edit::Item::Table(t)
        })
        .as_table_mut()
        .ok_or_else(|| EditError::Parse("`[secret_provider]` must be a table".to_owned()))?;
    let mut table = providers
        .get(name)
        .and_then(toml_edit::Item::as_table)
        .cloned()
        .unwrap_or_else(|| {
            let mut t = Table::new();
            if !text.is_empty() && !text.ends_with("\n\n") {
                t.decor_mut().set_prefix("\n");
            }
            t
        });
    table.insert("kind", value(cfg.kind.as_str()));
    match &cfg.token {
        Some(token) => {
            table.insert("token", value(token.as_str()));
        }
        None => {
            table.remove("token");
        }
    }
    match &cfg.vault {
        Some(vault) if !vault.is_empty() => {
            table.insert("vault", value(vault.as_str()));
        }
        _ => {
            table.remove("vault");
        }
    }
    if cfg.writable {
        table.insert("writable", value(true));
    } else {
        table.remove("writable");
    }
    match &cfg.scheme {
        Some(scheme) if !scheme.is_empty() => {
            table.insert("scheme", value(scheme.as_str()));
        }
        _ => {
            table.remove("scheme");
        }
    }
    providers.insert(name, toml_edit::Item::Table(table));
    Ok(doc.to_string())
}

/// Removes `[secret_provider.<name>]` from the file.
pub fn remove_secret_provider(text: &str, name: &str) -> Result<String, EditError> {
    let mut doc = parse(text)?;
    let providers = doc
        .get_mut("secret_provider")
        .and_then(toml_edit::Item::as_table_mut)
        .ok_or_else(|| EditError::NoSecretProvider(name.to_owned()))?;
    if providers.remove(name).is_none() {
        return Err(EditError::NoSecretProvider(name.to_owned()));
    }
    if providers.is_empty() {
        doc.remove("secret_provider");
    }
    if let Some(secrets) = doc
        .get_mut("secrets")
        .and_then(toml_edit::Item::as_table_mut)
        && secrets.get("default").and_then(toml_edit::Item::as_str) == Some(name)
    {
        secrets.insert("default", value("keychain"));
    }
    Ok(doc.to_string())
}

/// Whether the file defines `[secret_provider.<name>]`.
pub fn defines_secret_provider(text: &str, name: &str) -> bool {
    parse(text).is_ok_and(|doc| {
        doc.get("secret_provider")
            .and_then(toml_edit::Item::as_table)
            .is_some_and(|t| t.contains_key(name))
    })
}

/// How `update_destination` alters a destination's `password` field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasswordEdit<'a> {
    Keep,
    Set(&'a sietch_types::SecretRef),
    Clear,
}

/// Updates settings and/or password on an existing `[destination.<id>]`,
/// preserving comments and untouched fields.
pub fn update_destination(
    text: &str,
    id: &str,
    settings: &std::collections::BTreeMap<String, String>,
    password: PasswordEdit<'_>,
) -> Result<String, EditError> {
    let mut doc = parse(text)?;
    let destinations = doc
        .get_mut("destination")
        .and_then(toml_edit::Item::as_table_mut)
        .ok_or_else(|| EditError::NoDestination(id.to_owned()))?;
    let table = destinations
        .get_mut(id)
        .and_then(toml_edit::Item::as_table_mut)
        .ok_or_else(|| EditError::NoDestination(id.to_owned()))?;
    for (key, val) in settings {
        if val.is_empty() {
            table.remove(key);
        } else {
            table.insert(key, value(val.as_str()));
        }
    }
    match password {
        PasswordEdit::Keep => {}
        PasswordEdit::Clear => {
            table.remove("password");
        }
        PasswordEdit::Set(pw) => {
            table.insert("password", value(pw.as_str()));
        }
    }
    Ok(doc.to_string())
}

/// Whether the file defines `[plugin.<id>]`.
pub fn defines_plugin(text: &str, id: &str) -> bool {
    parse(text).is_ok_and(|doc| {
        doc.get("plugin")
            .and_then(toml_edit::Item::as_table)
            .is_some_and(|t| t.contains_key(id))
    })
}

fn cap_array(items: &[sietch_plugin::CapabilityRequest]) -> Value {
    let mut arr = Array::new();
    for item in items {
        let mut t = InlineTable::new();
        t.insert("target", Value::from(item.target.as_str()));
        t.insert("reason", Value::from(item.reason.as_str()));
        arr.push(Value::InlineTable(t));
    }
    Value::Array(arr)
}

fn grants_table(grants: &sietch_plugin::Capabilities) -> Table {
    let mut table = Table::new();
    if !grants.http.is_empty() {
        table.insert("http", toml_edit::Item::Value(cap_array(&grants.http)));
    }
    if !grants.command.is_empty() {
        table.insert(
            "command",
            toml_edit::Item::Value(cap_array(&grants.command)),
        );
    }
    if !grants.secrets.is_empty() {
        table.insert(
            "secrets",
            toml_edit::Item::Value(cap_array(&grants.secrets)),
        );
    }
    if !grants.files.is_empty() {
        table.insert("files", toml_edit::Item::Value(cap_array(&grants.files)));
    }
    if let Some(sign_in) = &grants.sign_in {
        table.insert("sign_in", value(sign_in.as_str()));
    }
    table
}

/// Creates or updates `[plugin.<id>]` with explicit enablement, source, and
/// capability grants.
pub fn upsert_plugin(
    text: &str,
    id: &str,
    enabled: bool,
    source: Option<&str>,
    grants: &sietch_plugin::Capabilities,
    pending_update: bool,
) -> Result<String, EditError> {
    let mut doc = parse(text)?;
    let plugins = doc
        .entry("plugin")
        .or_insert_with(|| {
            let mut t = Table::new();
            t.set_implicit(true);
            toml_edit::Item::Table(t)
        })
        .as_table_mut()
        .ok_or_else(|| EditError::Parse("`plugin` must be a table".to_owned()))?;

    let is_new = !plugins.contains_key(id);
    let table = plugins
        .entry(id)
        .or_insert_with(|| {
            let mut t = Table::new();
            if is_new && !text.is_empty() && !text.ends_with("\n\n") {
                t.decor_mut().set_prefix("\n");
            }
            toml_edit::Item::Table(t)
        })
        .as_table_mut()
        .ok_or_else(|| EditError::Parse(format!("`plugin.{id}` must be a table")))?;

    table.insert("enabled", value(enabled));
    match source {
        Some(src) if !src.is_empty() => {
            table.insert("source", value(src));
        }
        _ => {
            table.remove("source");
        }
    }
    if pending_update {
        table.insert("pending_update", value(true));
    } else {
        table.remove("pending_update");
    }

    let gt = grants_table(grants);
    if gt.is_empty() {
        table.remove("grants");
    } else {
        table.insert("grants", toml_edit::Item::Table(gt));
    }
    Ok(doc.to_string())
}

/// Updates only `enabled` and `pending_update` on an existing `[plugin.<id>]`.
pub fn set_plugin_enabled(
    text: &str,
    id: &str,
    enabled: bool,
    pending_update: bool,
) -> Result<String, EditError> {
    let mut doc = parse(text)?;
    let plugins = doc
        .get_mut("plugin")
        .and_then(toml_edit::Item::as_table_mut)
        .ok_or_else(|| EditError::NoPlugin(id.to_owned()))?;
    let table = plugins
        .get_mut(id)
        .and_then(toml_edit::Item::as_table_mut)
        .ok_or_else(|| EditError::NoPlugin(id.to_owned()))?;
    table.insert("enabled", value(enabled));
    if pending_update {
        table.insert("pending_update", value(true));
    } else {
        table.remove("pending_update");
    }
    Ok(doc.to_string())
}

/// Removes `[plugin.<id>]` from the config file.
pub fn remove_plugin(text: &str, id: &str) -> Result<String, EditError> {
    let mut doc = parse(text)?;
    let plugins = doc
        .get_mut("plugin")
        .and_then(toml_edit::Item::as_table_mut)
        .ok_or_else(|| EditError::NoPlugin(id.to_owned()))?;
    if plugins.remove(id).is_none() {
        return Err(EditError::NoPlugin(id.to_owned()));
    }
    if plugins.is_empty() {
        doc.remove("plugin");
    }
    Ok(doc.to_string())
}

/// Associate a plan source or destination with a filesystem. When splitting
/// a plan, keep its schedule and retention but never duplicate health pings.
pub fn enroll_volume(
    text: &str,
    id: &str,
    destination: bool,
    split: Option<&str>,
    volume: &crate::Volume,
) -> Result<String, EditError> {
    let mut doc = parse(text)?;
    let section = if destination { "destination" } else { "plan" };
    let table = doc
        .get_mut(section)
        .and_then(toml_edit::Item::as_table_mut)
        .ok_or_else(|| EditError::Parse(format!("Missing {section} table")))?;
    let mut item = table
        .get(id)
        .and_then(toml_edit::Item::as_table)
        .cloned()
        .ok_or_else(|| EditError::Parse(format!("Missing {section} {id}")))?;
    let key = if destination {
        "volume"
    } else {
        "source_volume"
    };
    if item.contains_key(key) {
        return Err(EditError::Parse(format!(
            "{id} already has an enrolled drive"
        )));
    }
    if let Some(new) = split {
        if destination || table.contains_key(new) {
            return Err(EditError::PlanExists(new.to_owned()));
        }
        item.remove("ping");
        item.decor_mut().set_prefix("\n");
    }
    let mut fields = InlineTable::new();
    fields.insert("mount", volume.mount.as_str().into());
    fields.insert("uuid", volume.uuid.as_str().into());
    item.insert(key, value(fields));
    table.insert(split.unwrap_or(id), toml_edit::Item::Table(item));
    Ok(doc.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn receives_are_added_and_removed_by_name() {
        let spec = crate::ReceiveSpec {
            name: "photos".to_owned(),
            from: sietch_types::DeviceId::new("desk").unwrap(),
            matcher: MatcherSpec::Expr("glob:/home/desk/Pictures/**".to_owned()),
            into: "~/From desk/Pictures".to_owned(),
            enabled: true,
        };
        let out = add_receive("# Mine.\n[device]\nid = \"laptop\"\n", &spec).unwrap();
        assert_eq!(
            out,
            "# Mine.\n[device]\nid = \"laptop\"\n\n[[receive]]\nname = \"photos\"\nfrom = \"desk\"\nmatch = \"glob:/home/desk/Pictures/**\"\ninto = \"~/From desk/Pictures\"\n"
        );
        let loaded = crate::Config::from_toml(&out, "/home/u").unwrap();
        assert_eq!(loaded.config.receive, std::slice::from_ref(&spec));
        assert_eq!(loaded.receives[0].into, "/home/u/From desk/Pictures");
        assert!(defines_receive(&out, "photos"));
        assert!(matches!(
            add_receive(&out, &spec),
            Err(EditError::ReceiveExists(_))
        ));
        assert_eq!(
            remove_receive(&out, "photos").unwrap(),
            "# Mine.\n[device]\nid = \"laptop\"\n"
        );
        assert!(matches!(
            remove_receive(&out, "nope"),
            Err(EditError::NoReceive(_))
        ));
    }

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

    fn rule(matcher: &str, name: &str) -> RuleSpec {
        let mut rule = RuleSpec::new(matcher, sietch_rules::Action::Exclude);
        rule.name = Some(sietch_types::RuleName::new(name).unwrap());
        rule
    }

    #[test]
    fn replace_keeps_comments_on_lines_that_stay() {
        let mut one = rule("glob:~/a/**", "one");
        one.action = Some(sietch_rules::Action::Include);
        one.to = Some(vec![sietch_types::PlanId::new("p").unwrap()]);
        let out = replace_rule(TEXT, 0, &one).unwrap();
        assert!(out.contains(
            "# Broad picks.\n[[rule]]\nname = \"one\"\nmatch = \"glob:~/a/**\"   # keep this comment\naction = \"include\"\nto = [\"p\"]\n"
        ), "{out}");
        let mut not = rule("x", "two");
        not.matcher = MatcherSpec::All {
            all: vec![
                MatcherSpec::Expr("glob:~/Downloads/**".into()),
                MatcherSpec::Not {
                    not: Box::new(MatcherSpec::Expr("name:*.pdf".into())),
                },
            ],
        };
        not.enabled = false;
        let out = replace_rule(TEXT, 1, &not).unwrap();
        assert!(out.contains(
            "name = \"two\"\nmatch = { all = [\"glob:~/Downloads/**\", { not = \"name:*.pdf\" }] }\naction = \"exclude\"\nenabled = false\n"
        ), "{out}");
        let parsed: crate::Config = toml::from_str(&out).unwrap();
        assert_eq!(parsed.rule[1], not);
    }

    #[test]
    fn replace_keeps_a_changed_keys_alignment_and_comment() {
        let text = "[[rule]]\nname   = \"docs\"\nmatch  = \"glob:~/Documents/**\"\naction = \"include\"\nto     = [\"a\", \"b\"]   # both disks\n";
        let mut docs = rule("glob:~/Documents/**", "docs");
        docs.action = Some(sietch_rules::Action::Include);
        docs.to = Some(vec![sietch_types::PlanId::new("a").unwrap()]);
        let out = replace_rule(text, 0, &docs).unwrap();
        assert_eq!(
            out,
            "[[rule]]\nname   = \"docs\"\nmatch  = \"glob:~/Documents/**\"\naction = \"include\"\nto     = [\"a\"]   # both disks\n"
        );
    }

    #[test]
    fn insert_puts_a_rule_next_to_its_neighbour() {
        let out = insert_rule(TEXT, 1, &rule("name:*.bak", "new")).unwrap();
        assert_eq!(names(&out), ["one", "new", "two", "three"]);
        assert!(out.contains("action = \"include\"\n\n[[rule]]\nname = \"new\"\nmatch = \"name:*.bak\"\naction = \"exclude\"\n\n# Then deselect."), "{out}");
        let first = insert_rule(TEXT, 0, &rule("name:a", "first")).unwrap();
        assert_eq!(names(&first), ["first", "one", "two", "three"]);
        let last = insert_rule(TEXT, 3, &rule("name:z", "last")).unwrap();
        assert!(
            last.ends_with("[[rule]]\nname = \"last\"\nmatch = \"name:z\"\naction = \"exclude\"\n"),
            "{last}"
        );
        let empty =
            insert_rule("[plan.p]\ndestination = \"d\"\n", 0, &rule("name:a", "a")).unwrap();
        assert_eq!(names(&empty), ["a"]);
        assert_eq!(
            insert_rule(TEXT, 4, &rule("name:a", "a")),
            Err(EditError::OutOfRange { index: 4, len: 3 })
        );
    }

    #[test]
    fn remove_takes_the_comments_above() {
        let out = remove_rule(TEXT, 1).unwrap();
        assert_eq!(names(&out), ["one", "three"]);
        assert!(!out.contains("Then deselect"));
        let gone = remove_rule(&remove_rule(&out, 0).unwrap(), 0).unwrap();
        assert!(!gone.contains("[[rule]]"));
        assert_eq!(
            remove_rule(TEXT, 3),
            Err(EditError::OutOfRange { index: 3, len: 3 })
        );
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
