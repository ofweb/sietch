use super::*;
pub fn describe(v: &V) -> String {
    match v {
        V::Null => String::new(),
        V::String(s) => s.clone(),
        V::Bool(b) => {
            if *b {
                "Yes".into()
            } else {
                "No".into()
            }
        }
        V::Number(n) => n.to_string(),
        V::Array(a) => a.iter().map(describe).collect::<Vec<_>>().join("\n"),
        V::Object(o) => o
            .iter()
            .filter(|(k, v)| {
                k.as_str() != "response" && !v.is_null() && !v.as_array().is_some_and(Vec::is_empty)
            })
            .map(|(k, v)| format!("{}  ·  {}", k.replace('_', " "), describe(v)))
            .collect::<Vec<_>>()
            .join("\n"),
    }
}

mod backup;
mod files;
mod results;
mod settings;
pub use results::result;

fn empty(u: &Ui, label: &str) -> El {
    u.message(label, u.muted)
}
fn enqueue(job: V) -> V {
    json!({"request":"enqueue","job":job})
}
fn toggle_queue(u: &Ui, v: &V) -> El {
    let paused = flag(v, "paused");
    u.primary(
        "queue-toggle",
        if paused { "Resume" } else { "Pause" },
        move |s| {
            s.send(
                json!({"request":if paused{"resume"}else{"pause"}}),
                Purpose::Change,
            )
        },
    )
}
pub fn page(s: &State, u: &Ui) -> El {
    match string(&s.data, "response") {
        "status" => backup::overview(s, u),
        "queue" => backup::queue(s, u),
        "inbox" => backup::inbox(s, u),
        "listing" | "history" | "runs" | "compared" | "receives" => files::browse(s, u),
        "devices" => settings::devices(s, u),
        "destinations" => settings::destinations(s, u),
        "secrets" => settings::secrets(s, u),
        "plugins" => settings::plugins(s, u),
        "doctor" => settings::diagnostics(s, u),
        "config" => {
            if let Some(ed) = &s.editor {
                ed.view(u)
            } else {
                let mut list = u.group().child(u.title("Read-only configuration"));
                for (i, file) in items(&s.data, "files").iter().enumerate() {
                    list = list.child(
                        u.card(format!("file-{i}"))
                            .child(u.title(string(file, "path")))
                            .child(u.body(string(file, "text"))),
                    );
                }
                list
            }
        }
        _ => u.body(describe(&s.data)),
    }
}
