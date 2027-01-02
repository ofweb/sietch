use super::*;

struct Field {
    key: &'static str,
    label: &'static str,
    edit: TextEdit,
    secret: bool,
    multi: bool,
    optional: bool,
}
pub struct Form {
    title: String,
    base: V,
    fields: Vec<Field>,
    checks: Vec<(&'static str, &'static str, bool)>,
    warning: String,
    purpose: Purpose,
}

impl Form {
    pub fn new(title: impl Into<String>, base: V) -> Self {
        Self {
            title: title.into(),
            base,
            fields: vec![],
            checks: vec![],
            warning: String::new(),
            purpose: Purpose::Change,
        }
    }
    pub fn field(mut self, key: &'static str, label: &'static str, value: &str) -> Self {
        let secret = matches!(key, "value" | "token" | "invite");
        let multi = matches!(
            key,
            "folders" | "settings" | "paths" | "passwords" | "invite"
        );
        let mut edit = TextEdit::new(value);
        if secret {
            edit = edit.secure()
        }
        self.fields.push(Field {
            key,
            label,
            edit,
            secret,
            multi,
            optional: label.contains("optional"),
        });
        self
    }
    pub fn check(mut self, key: &'static str, label: &'static str) -> Self {
        self.checks.push((key, label, false));
        self
    }
    pub fn warn(mut self, message: &str) -> Self {
        self.warning = message.into();
        self
    }
    pub fn read(mut self) -> Self {
        self.purpose = Purpose::Read;
        self
    }
    pub fn inspect(mut self) -> Self {
        self.purpose = Purpose::Inspect;
        self
    }
    pub fn request(&self) -> Result<V, String> {
        let mut q = self.base.clone();
        let kind = string(&q, "request").to_owned();
        for f in &self.fields {
            let input = if f.secret {
                f.edit.text.as_str()
            } else {
                f.edit.text.trim()
            };
            if input.is_empty() {
                if f.optional {
                    continue;
                }
                return Err(format!("Enter a value for {}.", f.label));
            }
            if kind == "rule" {
                q["rule"][f.key] = if f.key == "to" {
                    json!(input.split(',').map(str::trim).collect::<Vec<_>>())
                } else {
                    json!(input)
                };
                continue;
            }
            match f.key {
                "settings" | "paths" | "passwords" => {
                    let mut pairs = BTreeMap::new();
                    for line in input.lines().map(str::trim).filter(|l| !l.is_empty()) {
                        let Some((key, value)) = line.split_once('=') else {
                            return Err("Use one name=value pair per line.".into());
                        };
                        if key.trim().is_empty() || pairs.insert(key.trim(), value.trim()).is_some()
                        {
                            return Err("Use a different name for every setting.".into());
                        }
                    }
                    q[f.key] = json!(pairs);
                }
                "folders" => {
                    q[f.key] = json!(
                        input
                            .lines()
                            .map(str::trim)
                            .filter(|l| !l.is_empty())
                            .collect::<Vec<_>>()
                    )
                }
                "from" | "to" if kind == "compare" => {
                    q[f.key] = json!(input.parse::<u64>().map_err(|_| "Enter the run number.")?)
                }
                "to" if kind == "enqueue" => q["job"]["to"] = json!(input),
                "password" if kind == "dest_set" => {
                    q[f.key] = json!({"mode":"set","reference":input})
                }
                k if k.starts_with("settings.") => q["settings"][&k[9..]] = json!(input),
                _ => q[f.key] = json!(input),
            }
        }
        for &(key, _, value) in &self.checks {
            if key == "overwrite" {
                q["job"]["overwrite"] = json!(value);
                if value {
                    q["job"]["to"] = json!("/");
                    q["job"]["flat"] = json!(false)
                }
            } else {
                q[key] = json!(value)
            }
        }
        if kind == "dest_add"
            && q["plugin"] == "gdrive"
            && string(&q["settings"], "token").is_empty()
        {
            return Err(
                "Sign in and provide a saved token reference before adding Google Drive.".into(),
            );
        }
        if kind == "rule" {
            return Ok(q);
        }
        serde_json::from_value::<Request>(q.clone())
            .map_err(|e| format!("Check the entered values. {e}"))?;
        Ok(q)
    }
    pub fn view(&self, u: &Ui) -> El {
        let mut card = u.card("form").child(u.title(&self.title));
        for (i, f) in self.fields.iter().enumerate() {
            card = card.child(u.input(
                format!("field-{}", f.key),
                f.label,
                &f.edit,
                f.multi,
                f.secret,
                move |s| &mut s.form.as_mut().unwrap().fields[i].edit,
            ))
        }
        for (i, &(key, label, on)) in self.checks.iter().enumerate() {
            card = card.child(
                u.button(
                    format!("check-{key}"),
                    format!("{}  {label}", if on { "✓" } else { "○" }),
                    move |s| {
                        let option = &mut s.form.as_mut().unwrap().checks[i].2;
                        *option = !*option;
                    },
                )
                .role("checkbox")
                .checked(on),
            );
        }
        if !self.warning.is_empty() {
            card = card.child(u.body(&self.warning).color(u.bad));
        }
        card.child(u.actions(vec![
            u.button("cancel", "Cancel", State::back),
            u.primary("submit", &self.title, |s| {
                let form = s.form.as_ref().unwrap();
                match form.request() {
                    Err(e) => s.error = e,
                    Ok(q) if q["request"] == "rule" => match serde_json::from_value(q) {
                        Ok(edit) => {
                            rules::Editor::edit(s, edit);
                            if s.error.is_empty() {
                                s.form = None;
                            }
                        }
                        Err(e) => s.error = format!("Check the rule. {e}"),
                    },
                    Ok(q) if q["job"]["kind"] == "restore" => {
                        let j = &q["job"];
                        let target = if flag(j, "overwrite") {
                            "the original paths, replacing existing files"
                        } else {
                            string(j, "to")
                        };
                        s.ask(
                            format!(
                                "Restore {} from {} to {target}?",
                                pages::describe(&j["paths"]),
                                string(j, "device")
                            ),
                            q,
                        );
                    }
                    Ok(q) if !form.warning.is_empty() => s.ask(form.warning.clone(), q),
                    Ok(q) if form.purpose == Purpose::Read => s.visit(q),
                    Ok(q) => s.send(q, form.purpose),
                }
            }),
        ]))
    }
}

pub fn destination(plugin: &'static str) -> Form {
    let form = Form::new(
        "Add destination",
        json!({"request":"dest_add","plugin":plugin,"settings":{}}),
    )
    .field("destination", "Name", "");
    let form = match plugin {
        "local" => form.field("settings.path", "Folder on disk", ""),
        "gdrive" => form
            .field("settings.folder", "Folder", "sietch")
            .field("settings.client_id", "Client ID", "")
            .field("settings.client_secret", "Client secret reference", "")
            .field("settings.token", "Saved token reference", ""),
        "b2" => form
            .field("settings.bucket", "Bucket", "")
            .field("settings.prefix", "Prefix", "sietch")
            .field("settings.key_id", "Key ID", "")
            .field("settings.app_key", "Application key reference", ""),
        _ => form.field("plugin", "Plugin ID", "").field(
            "settings",
            "Settings, one name=value per line",
            "",
        ),
    };
    form.field(
        "password",
        "Password reference (optional, defaults to a device key)",
        "",
    )
}

pub fn plan(destination: &str) -> Form {
    Form::new("Add plan", json!({"request":"plan_add"}))
        .field("plan", "Plan name", "")
        .field("destination", "Destination", destination)
        .field("schedule", "Schedule", "daily 03:00")
        .field("folders", "Folders to back up, one per line", "")
}

pub fn restore(source: &V, path: &str, device: &V) -> Form {
    Form::new("Restore",json!({"request":"enqueue","job":{"kind":"restore","snapshot":source["snapshot"],
        "destination":source["destination"],"device":device,"paths":[path],"flat":true}}))
        .field("to","New folder","~/Restored")
        .check("overwrite","Restore to original paths and overwrite existing files")
        .warn("Review the selected restore location. Restoring to original paths can replace files on this computer.")
}
