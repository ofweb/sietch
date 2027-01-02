use super::*;
use sietch_proto::{ConfigText, ConfigView, EngineAnswer, EngineCall, RuleEdit};

pub struct Editor {
    home: String,
    original: Vec<ConfigText>,
    inputs: Vec<TextEdit>,
    selected: usize,
    explain: TextEdit,
    summary: TextEdit,
}

impl Editor {
    pub fn new(config: &ConfigView) -> Self {
        let mut original: Vec<_> = config
            .files
            .iter()
            .map(|f| ConfigText {
                path: f.path.clone(),
                text: f.text.clone(),
            })
            .collect();
        if original.is_empty() {
            original.push(ConfigText {
                path: "sietch.toml".into(),
                text: String::new(),
            })
        }
        Self {
            home: config.home.clone(),
            inputs: original.iter().map(|f| TextEdit::new(&f.text)).collect(),
            original,
            selected: 0,
            explain: TextEdit::new(""),
            summary: TextEdit::new(""),
        }
    }
    pub fn dirty(&self) -> bool {
        self.original
            .iter()
            .zip(&self.inputs)
            .any(|(f, t)| f.text != t.text)
    }
    fn files(&self, changed: bool) -> Vec<ConfigText> {
        self.original
            .iter()
            .zip(&self.inputs)
            .filter(|(f, t)| !changed || f.text != t.text)
            .map(|(f, t)| ConfigText {
                path: f.path.clone(),
                text: t.text.clone(),
            })
            .collect()
    }
    fn form(index: usize, spec: Option<&V>) -> Form {
        let empty = json!({"action":"include"});
        let rule = spec.unwrap_or(&empty);
        let plans = items(rule, "to")
            .iter()
            .filter_map(V::as_str)
            .collect::<Vec<_>>()
            .join(", ");
        let mut base = rule.clone();
        for key in ["name", "match", "action", "to"] {
            base.as_object_mut().unwrap().remove(key);
        }
        let edit = if spec.is_some() { "replace" } else { "insert" };
        Form::new(
            "Stage rule",
            json!({"request":"rule","index":index,"edit":edit,"rule":base}),
        )
        .field("name", "Name (optional)", string(rule, "name"))
        .field("match", "Matcher", string(rule, "match"))
        .field(
            "action",
            "Action (include or exclude, optional)",
            string(rule, "action"),
        )
        .field("to", "Plans, separated by commas (optional)", &plans)
    }
    pub fn edit(s: &mut State, edit: RuleEdit) {
        let e = s.editor.as_mut().unwrap();
        let input = &mut e.inputs[e.selected];
        match sietch_wasm::answer(EngineCall::Edit {
            text: input.text.clone(),
            edit,
        }) {
            EngineAnswer::Edited { text } => {
                *input = TextEdit::new(&text);
                s.error.clear()
            }
            EngineAnswer::Failed { message } => s.error = message,
            _ => unreachable!(),
        }
    }
    pub fn view(&self, u: &Ui) -> El {
        let files = self.files(false);
        let checked = sietch_wasm::check(&files, &self.home);
        let changed = self.files(true);
        let mut page = u.group().child(u.sub(
            "Edit the configuration below. Changes stay here until you save. Later rules win.",
        ));
        let mut buttons = vec![];
        for (i, f) in files.iter().enumerate() {
            buttons.push(
                u.button(format!("file-{i}"), &f.path, move |s| {
                    s.editor.as_mut().unwrap().selected = i
                })
                .fill(if self.selected == i {
                    u.tint
                } else {
                    u.surface
                }),
            );
        }
        let i = self.selected;
        let count = checked
            .rules
            .iter()
            .filter(|r| r.at.file == files[i].path)
            .count();
        buttons.push(u.form("new-rule", "Add rule", move || Self::form(count, None)));
        let mut card = u.card("editor").child(u.actions(buttons)).child(u.input(
            format!("config-{i}"),
            "Configuration (TOML)",
            &self.inputs[i],
            true,
            false,
            move |s| &mut s.editor.as_mut().unwrap().inputs[i],
        ));
        for p in &checked.problems {
            card = card.child(
                u.body(format!(
                    "{}{}",
                    p.at.as_ref()
                        .map(|a| format!("{} · line {} · ", a.file, a.line))
                        .unwrap_or_default(),
                    p.message
                ))
                .color(u.bad),
            );
        }
        for test in &checked.tests {
            card = card.child(
                u.body(format!(
                    "{} · {} {}",
                    test.label,
                    if test.passed { "Passed" } else { "Failed" },
                    test.problems.join(" · ")
                ))
                .color(if test.passed { u.good } else { u.bad }),
            );
        }
        card = card.child(u.input(
            "summary".into(),
            "Change summary (optional)",
            &self.summary,
            false,
            false,
            |s| &mut s.editor.as_mut().unwrap().summary,
        ));
        let mut actions = vec![
            u.inspect(
                "preview",
                "Preview",
                json!({"request":"preview","files":changed}),
            ),
            u.inspect("history", "History", json!({"request":"config_history"})),
        ];
        if self.dirty() {
            actions.push(u.button("discard", "Discard", |s| {
                s.ask("Discard all staged edits?".into(), json!({"navigate":2}))
            }));
            let mut review = String::new();
            for f in &changed {
                review.push_str(&format!("Save {}?\n{}", f.path, f.text));
            }
            if checked.tests.iter().any(|t| !t.passed) {
                review.insert_str(0, "Some rule tests are failing.\n");
            }
            let summary = (!self.summary.text.trim().is_empty()).then_some(&self.summary.text);
            actions.push(
                u.confirm(
                    "save",
                    "Review and save",
                    review,
                    json!({"request":"config_set","files":changed,"summary":summary}),
                )
                .disabled(!checked.problems.is_empty()),
            )
        }
        page = page.child(card.child(u.actions(actions)));
        page = page.child(
            u.card("explain-card")
                .child(u.input(
                    "path".into(),
                    "Explain a path",
                    &self.explain,
                    false,
                    false,
                    |s| &mut s.editor.as_mut().unwrap().explain,
                ))
                .child(u.inspect(
                    "explain",
                    "Explain",
                    json!({"request":"explain","path":self.explain.text,"files":changed}),
                )),
        );
        let rows: Vec<_> = checked
            .rules
            .iter()
            .filter(|r| r.at.file == files[i].path)
            .collect();

        for r in rows {
            let idx = r.index;
            let enabled = r.spec.enabled;
            let spec = serde_json::to_value(&r.spec).unwrap();
            let title = format!(
                "{}. {}",
                r.position,
                r.spec
                    .name
                    .as_ref()
                    .map(ToString::to_string)
                    .unwrap_or_else(|| format!("Line {}", r.at.line))
            );
            let mut actions = vec![u.button(
                format!("enabled-{idx}"),
                if enabled { "Disable" } else { "Enable" },
                move |s| {
                    Self::edit(
                        s,
                        RuleEdit::Enable {
                            index: idx,
                            enabled: !enabled,
                        },
                    )
                },
            )];
            if spec["match"].is_string() && !spec["to"].as_array().is_some_and(Vec::is_empty) {
                let rule = spec.clone();
                actions.push(u.form(format!("edit-{idx}"), "Edit rule", move || {
                    Self::form(idx, Some(&rule))
                }));
            }
            if idx > 0 {
                actions.push(u.button(format!("up-{idx}"), "Move up", move |s| {
                    Self::edit(
                        s,
                        RuleEdit::Move {
                            from: idx,
                            to: idx - 1,
                        },
                    )
                }))
            }
            if idx + 1 < count {
                actions.push(u.button(format!("down-{idx}"), "Move down", move |s| {
                    Self::edit(
                        s,
                        RuleEdit::Move {
                            from: idx,
                            to: idx + 1,
                        },
                    )
                }))
            }
            actions.push(u.button(format!("remove-{idx}"), "Remove", move |s| {
                Self::edit(s, RuleEdit::Remove { index: idx })
            }));
            page = page.child(
                u.card(format!("rule-{idx}"))
                    .child(u.title(title))
                    .child(u.body(pages::describe(&spec)))
                    .child(u.actions(actions)),
            );
        }
        page
    }
}
