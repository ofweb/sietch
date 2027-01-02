use super::*;

fn join(u: &Ui) -> El {
    u.form("join", "Join with invite", || {
        Form::new("Inspect invite", json!({"request":"join_inspect"}))
            .field("invite", "Paste the invite", "")
            .inspect()
    })
}

pub fn devices(s: &State, u: &Ui) -> El {
    let mut list = u.group().child(u.actions(vec![
        u.form("invite", "Invite a computer", || {
            Form::new("Make invite", json!({"request":"invite"}))
                .field("device", "Device name", "")
                .inspect()
        }),
        join(u),
        u.inspect("sync", "Sync now", json!({"request":"sync"})),
    ]));
    for (i, d) in items(&s.data, "devices").iter().enumerate() {
        let name = string(d, "device");
        let mut card = u.card(format!("computer-{i}")).child(u.title(name));
        if flag(d, "this") {
            card = card.child(u.sub("This computer"))
        }
        if flag(d, "stale") {
            card = card.child(u.message("Not heard from for a while", u.bad))
        }
        if !d["removed_at"].is_null() {
            list = list.child(card.child(u.sub("Removed")));
            continue;
        }
        card = card.child(u.sub(format!(
            "{} plans · {} failing · {} overdue",
            d["plans"], d["failing"], d["stale_plans"]
        )));
        let mut actions = vec![
            u.visit(
                format!("status-{i}"),
                "Status",
                json!({"request":"status","device":name}),
            ),
            u.visit(
                format!("files-{i}"),
                "Files",
                json!({"request":"ls","device":name}),
            ),
            u.visit(
                format!("config-{i}"),
                "Configuration",
                json!({"request":"config_show","device":name}),
            ),
        ];
        if !flag(d, "this") {
            actions.push(u.confirm(
                format!("unpair-{i}"),
                "Unpair",
                format!("Stop trusting {name} and revoke its read keys?"),
                json!({"request":"device_remove","device":name}),
            ))
        }
        list = list.child(card.child(u.actions(actions)));
    }
    for id in items(&s.data, "invited") {
        list = list.child(u.sub(format!("Invited · {}", describe(id))))
    }
    list
}

pub fn destinations(s: &State, u: &Ui) -> El {
    let mut list = u.group();
    if s.page == 10 {
        list=list.child(u.title("Set up backups")).child(u.body("Choose where to store backups, initialize the destination, then add a plan. You can also join another computer."))
            .child(u.actions(vec![join(u),u.button("stores","Secret providers",|s|s.navigate(7)),u.inspect("recovery","Recovery summary",json!({"request":"recovery_summary"}))]));
    }
    let add = [
        ("local", "Local folder"),
        ("gdrive", "Google Drive"),
        ("b2", "Backblaze B2"),
        ("custom", "Other plugin"),
    ]
    .into_iter()
    .map(|(plugin, name)| {
        u.form(format!("add-{plugin}"), name, move || {
            forms::destination(plugin)
        })
    })
    .collect();
    list = list.child(
        u.card("create-destination")
            .child(u.title("Add destination"))
            .child(u.actions(add))
            .child(u.actions(vec![
                u.inspect(
                    "google-guide",
                    "Google Drive guide",
                    json!({"request":"dest_guide","plugin":"gdrive"}),
                ),
                u.inspect(
                    "b2-guide",
                    "B2 guide",
                    json!({"request":"dest_guide","plugin":"b2"}),
                ),
                u.form("sign-in", "Google sign-in", || {
                    Form::new(
                        "Start sign-in",
                        json!({"request":"dest_sign_in","action":"start"}),
                    )
                    .field("client_id", "Client ID", "")
                    .field("client_secret", "Client secret reference", "")
                    .inspect()
                }),
                generate(u),
            ])),
    );
    for (i, d) in items(&s.data, "destinations").iter().enumerate() {
        let id = string(d, "name");
        let mut card = u
            .card(format!("destination-{i}"))
            .child(u.title(id))
            .child(u.sub(format!(
                "{} · {} · {}",
                string(d, "plugin"),
                string(d, "state"),
                string(d, "location")
            )));
        for field in ["problem", "add_only_warning"] {
            if let Some(msg) = d[field].as_str() {
                card = card.child(u.message(msg, u.bad))
            }
        }
        if flag(d, "add_only") {
            card = card.child(u.body("Add-only protection").color(u.good))
        }
        let mut actions = vec![];
        if d["state"] == "empty" {
            actions.push(u.confirm(
                format!("init-{i}"),
                "Initialize",
                format!("Create encrypted storage at {}?", string(d, "location")),
                json!({"request":"dest_init","destination":id}),
            ));
        }
        if d["state"] == "ready" {
            let name = id.to_owned();
            actions.push(u.form(format!("plan-{i}"), "Add plan", move || forms::plan(&name)));
            actions.push(u.change(
                format!("check-{i}"),
                "Check",
                enqueue(json!({"kind":"check","destination":id})),
            ));
            actions.push(u.inspect(
                format!("password-{i}"),
                "Recovery password",
                json!({"request":"dest_password","destination":id}),
            ));
        }
        let name = id.to_owned();
        let settings = d["settings"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, v)| format!("{k}={}", describe(v)))
            .collect::<Vec<_>>()
            .join("\n");
        actions.push(u.form(format!("edit-{i}"), "Edit", move || {
            Form::new(
                "Save destination",
                json!({"request":"dest_set","destination":name}),
            )
            .field("settings", "Settings, one name=value per line", &settings)
            .field("password", "New password reference (optional)", "")
        }));
        if d["plugin"] == "gdrive" {
            actions.push(u.inspect(
                format!("signin-{i}"),
                "Sign in",
                json!({"request":"dest_sign_in","action":"start","destination":id}),
            ))
        }
        actions.push(u.confirm(
            format!("remove-{i}"),
            "Remove",
            format!("Remove {id} from this configuration? The backups stay in storage."),
            json!({"request":"dest_remove","destination":id}),
        ));
        list = list.child(card.child(u.actions(actions)));
    }
    if s.page == 10 {
        list = list.child(u.primary("finish", "View backup plans", |s| s.navigate(0)))
    }
    list
}

fn generate(u: &Ui) -> El {
    u.inspect(
        "generate",
        "Generate password",
        json!({"request":"pending_secret","action":"generate","label":"backup-password"}),
    )
}
pub fn secrets(s: &State, u: &Ui) -> El {
    let v = &s.data;
    let mut list = u.group().child(
        u.card("secret-tools")
            .child(u.title(format!(
                "Default provider · {}",
                string(v, "default_provider")
            )))
            .child(u.sub(describe(&v["keychain"])))
            .child(u.actions(vec![
                u.form("store", "Store credential", || {
                    Form::new("Store credential", json!({"request":"secret_store"}))
                        .field("name", "Name", "")
                        .field("value", "Secret value", "")
                        .inspect()
                }),
                u.form("test", "Test reference", || {
                    Form::new("Test reference", json!({"request":"secret_test"}))
                        .field("reference", "Secret reference", "")
                        .inspect()
                }),
                generate(u),
                u.inspect("health", "Check health", json!({"request":"secret_health"})),
                u.form("provider", "Set up provider", || {
                    Form::new("Save provider", json!({"request":"secret_setup"}))
                        .field("name", "Name", "1password")
                        .field("kind", "Plugin ID", "1password")
                        .field("token", "Service account token (optional)", "")
                        .field("token_ref", "Token reference (optional)", "")
                        .field("vault", "Vault (optional)", "")
                        .check("writable", "Allow saving secrets")
                        .check("make_default", "Make default")
                        .inspect()
                }),
                u.change(
                    "default-keychain",
                    "Use keychain",
                    json!({"request":"secret_default","provider":"keychain"}),
                ),
                u.button("guide", "1Password guide", |s| {
                    s.result = Some(json!({"markdown":s.data["one_password_guide"]}))
                }),
            ])),
    );
    for (i, p) in items(v, "providers").iter().enumerate() {
        let name = string(p, "name");
        list = list.child(
            u.card(format!("provider-{i}"))
                .child(u.title(name))
                .child(u.body(describe(p)))
                .child(u.actions(vec![
                    u.change(
                        format!("default-{i}"),
                        "Make default",
                        json!({"request":"secret_default","provider":name}),
                    ),
                    u.inspect(
                        format!("health-{i}"),
                        "Check connection",
                        json!({"request":"secret_health","provider":name}),
                    ),
                    u.confirm(
                        format!("forget-{i}"),
                        "Remove provider",
                        format!("Remove provider {name}? Secrets using it may become unavailable."),
                        json!({"request":"secret_remove","name":name}),
                    ),
                ])),
        );
    }
    list = list.child(u.title("Stored credentials"));
    for (i, c) in items(v, "stored_credentials").iter().enumerate() {
        let name = c.as_str().unwrap_or_default();
        let reference = format!("keychain://{name}");
        list = list.child(
            u.card(format!("credential-{i}"))
                .child(u.body(&reference))
                .child(u.actions(vec![
                    u.copy(&format!("copy-{i}"), "Copy reference", reference.clone()),
                    u.inspect(
                        format!("test-{i}"),
                        "Test",
                        json!({"request":"secret_test","reference":reference}),
                    ),
                    u.confirm(
                        format!("delete-{i}"),
                        "Remove credential",
                        format!("Permanently remove {reference}?"),
                        json!({"request":"secret_remove","name":name,"credential":true}),
                    ),
                ])),
        );
    }
    list
}

pub fn plugins(s: &State, u: &Ui) -> El {
    let mut list = u.group().child(u.form("install", "Install plugin", || {
        Form::new("Install plugin", json!({"request":"plugin_install"}))
            .field("source", "Source URL or local path", "")
            .check("dev", "Local development folder")
    }));
    for (i, p) in items(&s.data, "plugins").iter().enumerate() {
        let id = string(p, "id");
        let mut card = u
            .card(format!("plugin-{i}"))
            .child(u.title(format!("{} · {}", string(p, "name"), string(p, "version"))))
            .child(u.sub(format!(
                "{id} · {}",
                if flag(p, "enabled") {
                    "Enabled"
                } else {
                    "Disabled"
                }
            )))
            .child(u.body(string(p, "summary")));
        if !items(p, "prerequisites").is_empty() {
            card = card.child(u.sub(describe(&p["prerequisites"])))
        }
        let grants = describe(&p["requested"]);
        if !grants.is_empty() {
            card = card.child(u.body(format!("Requested permissions\n{grants}")))
        }
        let mut actions = vec![];
        if flag(p, "enabled") && !flag(p, "needs_consent") {
            actions.push(u.confirm(
                format!("disable-{i}"),
                "Disable",
                format!("Disable {id}? Jobs using it may fail."),
                json!({"request":"plugin_disable","plugin":id}),
            ));
        } else {
            actions.push(u.confirm(format!("enable-{i}"),"Review and enable",format!("Allow {id} to use these permissions?\n{grants}"),json!({"request":"plugin_enable","plugin":id,"approve_grants":true,"expected_grants":p["requested"]})));
        }
        let plugin = id.to_owned();
        let defaults = items(p, "fields")
            .iter()
            .map(|f| format!("{}=", string(f, "key")))
            .collect::<Vec<_>>()
            .join("\n");
        actions.push(u.form(format!("test-{i}"), "Test", move || {
            Form::new(
                "Test plugin",
                json!({"request":"plugin_test","plugin":plugin,"settings":{}}),
            )
            .field(
                "settings",
                "Settings, one name=value per line (optional)",
                &defaults,
            )
            .inspect()
        }));
        actions.push(u.inspect(
            format!("guide-{i}"),
            "Guide",
            json!({"request":"plugin_guide","plugin":id}),
        ));
        if !flag(p, "shipped") {
            actions.push(u.confirm(
                format!("update-{i}"),
                "Update",
                format!("Update {id} from its configured source?"),
                json!({"request":"plugin_update","plugin":id}),
            ));
            actions.push(u.confirm(
                format!("remove-{i}"),
                "Remove",
                format!("Remove plugin {id}?"),
                json!({"request":"plugin_remove","plugin":id}),
            ));
        }
        list = list.child(card.child(u.actions(actions)));
    }
    list
}

pub fn diagnostics(s: &State, u: &Ui) -> El {
    let mut list = u
        .group()
        .child(u.title(format!("sietch {}", string(&s.data, "version"))))
        .child(u.sub(string(&s.data, "binary_path")))
        .child(u.copy(
            "copy",
            "Copy redacted report",
            string(&s.data, "markdown").to_owned(),
        ));
    for (key, label) in [
        ("daemon", "Daemon"),
        ("systemd", "System services"),
        ("config", "Configuration"),
        ("credentials", "Credentials"),
        ("tools", "Tools"),
    ] {
        list = list.child(
            u.card(key)
                .child(u.title(label))
                .child(u.body(describe(&s.data[key]))),
        );
    }
    list
}
