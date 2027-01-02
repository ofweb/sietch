use super::*;

pub fn result(s: &State, u: &Ui, v: &V) -> El {
    let response = string(v, "response");
    let mut list = u.group().child(u.button("close", "Back", |s| {
        s.back();
        if s.form.is_none() && s.editor.is_none() {
            s.refresh()
        }
    }));
    let mut card = u.card("result");
    match response {
        "config_history" => {
            if items(v, "changes").is_empty() {
                return list.child(empty(u, "No saved changes yet."));
            }
            for change in items(v, "changes") {
                let id = &change["id"];
                list = list.child(
                    u.card(format!("change-{id}"))
                        .child(u.title(string(change, "summary")))
                        .child(u.body(describe(&change["files"])))
                        .child(u.confirm(
                            format!("undo-{id}"),
                            "Revert",
                            format!("Revert change {id}? Any unsaved edits will be discarded."),
                            json!({"request":"config_revert","change":id}),
                        )),
                );
            }
            return list;
        }
        "join_inspect" => {
            let invite = s
                .form
                .as_ref()
                .and_then(|f| f.request().ok())
                .map(|q| q["invite"].clone())
                .unwrap_or_default();
            card = card
                .child(u.title("Review the invite"))
                .child(u.body(describe(v)))
                .child(u.form("join-now", "Continue", move || {
                    Form::new("Join", json!({"request":"join","invite":invite}))
                        .field(
                            "paths",
                            "Local paths, one destination=path per line (optional)",
                            "",
                        )
                        .field(
                            "passwords",
                            "Password references, one destination=reference per line (optional)",
                            "",
                        )
                        .warn(
                            "Join this group and apply the invite’s device name and destinations?",
                        )
                }));
        }
        "password" | "invited" => {
            let (field, label) = if response == "password" {
                ("password", "Copy recovery password")
            } else {
                ("invite", "Copy invite")
            };
            card = card
                .child(u.title(label))
                .child(u.body("Keep this private. Copy it only to a trusted location."))
                .child(u.copy("copy-private", label, string(v, field).to_owned()));
        }
        "sign_in_status" if !v["auth_url"].is_null() => {
            card = card
                .child(u.title("Sign in to Google Drive"))
                .child(u.link("auth", "Open Google sign-in", string(v, "auth_url")))
                .child(u.inspect(
                    "poll",
                    "Check sign-in",
                    json!({"request":"dest_sign_in","action":"poll","session_id":v["session_id"]}),
                ));
        }
        "pending_secret" if v["outcome"] == "revealed" => {
            card = card.child(u.copy("copy-secret", "Copy secret", string(v, "value").to_owned()));
        }
        "pending_secret" | "sign_in_status" if !v["secret_id"].is_null() => {
            let id = v["secret_id"].clone();
            let verify = id.clone();
            card=card.child(u.title("Save this secret")).child(u.body("Save it locally or verify a matching secret in your provider."))
                .child(u.actions(vec![
                    u.form("save-secret","Save locally",move||Form::new("Save secret",json!({"request":"pending_secret","action":"save","secret_id":id})).field("name","Name","").inspect()),
                    u.form("verify-secret","Verify reference",move||Form::new("Verify",json!({"request":"pending_secret","action":"verify","secret_id":verify})).field("reference","Secret reference","").inspect()),
                    u.inspect("reveal","Prepare copy",json!({"request":"pending_secret","action":"reveal","secret_id":v["secret_id"]}))
                ]));
        }
        _ => {
            if !response.is_empty() {
                card = card.child(u.title(response.replace('_', " ")))
            }
            if let Some(reference) = v["reference"].as_str() {
                card = card.child(u.copy("copy-reference", "Copy reference", reference.into()));
            }
            if let Some(markdown) = v["markdown"].as_str() {
                card = card.child(u.copy("copy-report", "Copy report", markdown.into()));
            }
            let mut display = v.clone();
            if let Some(o) = display.as_object_mut() {
                o.remove("logs");
            }
            card = card.child(u.body(describe(&display)));
        }
    }
    list.child(card)
}
