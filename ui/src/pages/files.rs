use super::*;

fn versions(u: &Ui, key: &str, v: &V, path: &str, device: &V) -> Vec<El> {
    let source = v.clone();
    let target = path.to_string();
    let owner = device.clone();
    let mut actions = vec![u.form(format!("restore-{key}"), "Restore", move || {
        forms::restore(&source, &target, &owner)
    })];
    let params = json!({"snapshot":v["snapshot"],"destination":v["destination"],"device":device,"path":path});
    #[cfg(target_arch = "wasm32")]
    actions.push(u.button(format!("download-{key}"), "Download", move |_| {
        web::download(&params.to_string())
    }));
    #[cfg(not(target_arch = "wasm32"))]
    actions.push(u.form(format!("export-{key}"), "Export", move || {
        let mut q = params.clone();
        q["request"] = json!("dump");
        Form::new("Export", q).field("to", "Write to file", "")
    }));
    actions
}

fn compare(u: &Ui, path: &str, device: &V) -> El {
    let base = json!({"request":"compare","path":path,"device":device});
    u.form("compare", "Compare runs", move || {
        Form::new("Compare runs", base.clone())
            .field("from", "Earlier run", "")
            .field("to", "Later run", "")
            .read()
    })
}

pub fn browse(s: &State, u: &Ui) -> El {
    let v = &s.data;
    let device = &v["device"];
    let path = string(v, "path");
    let mut list = u.group();
    let (key, empty_text) = match string(v, "response") {
        "listing" => {
            let mut devices = vec![];
            for d in items(&s.devices, "devices") {
                if !d["removed_at"].is_null() {
                    continue;
                }
                let name = string(d, "device");
                devices.push(
                    u.button(format!("browse-{name}"), name, {
                        let id = d["device"].clone();
                        move |s| {
                            s.history.clear();
                            s.load(json!({"request":"ls","device":id}))
                        }
                    })
                    .fill(if d["device"] == *device {
                        u.tint
                    } else {
                        u.surface
                    }),
                );
            }
            if !devices.is_empty() {
                list = list.child(u.actions(devices))
            }
            let dev = device.clone();
            list = list
                .child(u.title(format!("{} · {path}", device.as_str().unwrap_or_default())))
                .child(u.actions(vec![
                    u.visit("runs", "Runs", json!({"request":"runs","device":device})),
                    compare(u, path, device),
                    u.visit("receives", "Kept copies", json!({"request":"receive_list"})),
                    u.form("find", "Find path", move || {
                        Form::new("Find path", json!({"request":"history","device":dev}))
                            .field("path", "Absolute path", "/")
                            .read()
                    }),
                ]));
            if let Some(parent) = std::path::Path::new(path).parent().and_then(|p| p.to_str()) {
                list = list.child(u.visit(
                    "up-folder",
                    "Parent folder",
                    json!({"request":"ls","device":device,"run":s.query["run"],"path":parent}),
                ));
            }
            if let Some(run) = s.query["run"].as_u64() {
                list = list.child(u.sub(format!("As of run {run}")))
            }
            ("entries", "This folder is empty.")
        }
        "history" => {
            list = list
                .child(u.title(format!("Versions of {path}")))
                .child(compare(u, path, device));
            ("versions", "No versions found.")
        }
        "runs" => {
            list = list
                .child(u.title("Backup runs"))
                .child(compare(u, "/", device));
            ("runs", "No runs yet.")
        }
        "receives" => {
            list = list.child(u.title("Kept copies")).child(u.form(
                "add-copy",
                "Keep a folder up to date",
                || receive("", ""),
            ));
            ("receives", "No folders are kept up to date.")
        }
        _ => ("differences", "No differences."),
    };
    let entries = items(v, key);
    if entries.is_empty() {
        return list.child(empty(u, empty_text));
    }
    let mut start = s.offset.min(entries.len() - 1);
    start -= start % 40;
    for (i, e) in entries.iter().enumerate().skip(start).take(40) {
        let mut card = u.card(format!("entry-{i}"));
        let mut actions = vec![];
        match key {
            "entries" => {
                let name = string(e, "path");
                let dir = e["kind"] == "dir";
                card = card
                    .child(u.title(name.rsplit('/').next().unwrap_or(name)))
                    .child(u.sub(format!(
                        "{} · {} bytes · {}",
                        string(e, "plan"),
                        e["size"],
                        string(e, "destination")
                    )));
                if dir {
                    actions.push(u.visit(
                        format!("open-{i}"),
                        "Open",
                        json!({"request":"ls","device":device,"path":name,"run":s.query["run"]}),
                    ));
                    if items(&s.devices, "devices")
                        .iter()
                        .any(|d| d["device"] == *device && !flag(d, "this"))
                    {
                        let dev = device.as_str().unwrap_or_default().to_owned();
                        let source = format!("glob:{name}/**");
                        actions.push(u.form(format!("receive-{i}"), "Keep a copy", move || {
                            receive(&dev, &source)
                        }));
                    }
                }
                if let Some(run) = items(&s.runs, "runs").iter().find(|r| {
                    r["plan"] == e["plan"]
                        && (s.query["run"].is_null() || r["run"] == s.query["run"])
                }) {
                    actions.extend(versions(u, &i.to_string(), run, name, device));
                }
                actions.push(u.visit(
                    format!("versions-{i}"),
                    "Versions",
                    json!({"request":"history","device":device,"path":name,"plan":e["plan"]}),
                ));
            }
            "versions" | "runs" => {
                let run = if key == "runs" {
                    &e["run"]
                } else {
                    &e["since_run"]
                };
                card = card
                    .child(u.title(format!("Run {run} · {}", string(e, "plan"))))
                    .child(u.sub(format!(
                        "{} · {} bytes",
                        string(e, "destination"),
                        e["size"]
                    )));
                if key == "versions" && e["until_run"].is_null() {
                    card = card.child(u.sub("Current version").color(u.good));
                }
                if key == "runs" {
                    actions.push(u.visit(
                        format!("browse-run-{i}"),
                        "Browse run",
                        json!({"request":"ls","device":device,"run":run}),
                    ));
                    if !e["held"].is_null() {
                        card = card.child(u.body(describe(&e["held"])))
                    }
                }
                actions.extend(versions(
                    u,
                    &i.to_string(),
                    e,
                    if path.is_empty() { "/" } else { path },
                    device,
                ));
            }
            "receives" => {
                let name = string(e, "name");
                card = card.child(u.title(name)).child(u.body(describe(e)));
                actions.push(u.change(
                    format!("update-{i}"),
                    "Update now",
                    enqueue(json!({"kind":"receive","receive":name})),
                ));
                for (keep, label) in [
                    (true, "Stop and keep files"),
                    (false, "Stop and delete copies"),
                ] {
                    actions.push(u.confirm(
                        format!("stop-{i}-{keep}"),
                        label,
                        format!("{label} for {name}?"),
                        json!({"request":"receive_remove","name":name,"keep":keep}),
                    ))
                }
            }
            _ => {
                let name = string(e, "path");
                card = card
                    .child(u.title(name))
                    .child(u.sub(string(e, "difference")));
                for field in ["before", "after"] {
                    if e[field].is_null() {
                        continue;
                    }
                    card = card.child(u.body(format!("{field} · {} bytes", e[field]["size"])));
                    card = card.child(u.actions(versions(
                        u,
                        &format!("{i}-{field}"),
                        &e[field],
                        name,
                        device,
                    )));
                }
            }
        }
        list = list.child(card.child(u.actions(actions)));
    }
    if start > 0 {
        list = list.child(u.button("earlier", "Previous 40", move |s| s.offset = start - 40))
    }
    if start + 40 < entries.len() {
        list = list.child(u.button("more", "Next 40", move |s| s.offset = start + 40))
    }
    list
}
fn receive(from: &str, matcher: &str) -> Form {
    Form::new("Keep up to date", json!({"request":"receive_add"}))
        .field("name", "Name", "")
        .field("from", "Source device", from)
        .field("match", "Folder matcher", matcher)
        .field("into", "Local folder", "")
}
