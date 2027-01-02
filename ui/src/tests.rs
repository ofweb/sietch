use super::*;
use rune::{Env, Runtime};

fn render(s: State, width: f32) -> Runtime<State> {
    let mut rt = Runtime::new(s, view, (width, 1000.), Env::default());
    rt.frame(0.);
    rt
}

fn tap(rt: &mut Runtime<State>, key: &str) {
    let (x, y) = rt
        .find(key)
        .unwrap_or_else(|| panic!("missing control {key}"));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1. / 60.);
}
fn type_in(rt: &mut Runtime<State>, key: &str, value: &str) {
    tap(rt, key);
    rt.paste(value.to_owned());
    rt.frame(1. / 60.);
}
fn screen(page: usize, data: V) -> State {
    State {
        page,
        data,
        query: json!({"request":PAGES[page].2}),
        ..Default::default()
    }
}

#[test]
fn desktop_and_phone_reach_every_page() {
    for width in [390., 1100.] {
        for (i, (path, _, request)) in PAGES.iter().enumerate() {
            let mut rt = render(preview(), width);
            if width < 760. {
                tap(&mut rt, "menu")
            }
            tap(&mut rt, &format!("nav-{path}"));
            assert_eq!(rt.state.page, i);
            assert_eq!(rt.state.sent.unwrap().name(), *request);
        }
    }
}

#[test]
fn backup_targets_the_selected_plan_and_blocks_duplicates() {
    for width in [390., 1080.] {
        let mut rt = render(preview(), width);
        tap(&mut rt, "run-documents");
        assert_eq!(
            json!(rt.state.sent)["job"],
            json!({"kind":"run","plan":"documents"})
        );
        rt.state.sent = None;
        tap(&mut rt, "queue-toggle");
        assert!(rt.state.sent.is_none());
    }
}

#[test]
fn remote_devices_have_no_local_actions() {
    let mut s = preview();
    s.data["other_device"] = json!(true);
    let rt = render(s, 1080.);
    assert!(rt.find("plan-documents").is_some());
    assert!(rt.find("run-documents").is_none());
    assert!(rt.find("queue-toggle").is_none());
}

#[test]
fn queue_actions_preserve_job_identity_and_require_confirmation() {
    let queue = || {
        screen(
            3,
            json!({"response":"queue","paused":true,"waiting":[
                {"id":5,"plan":"videos","state":"waiting","kind":"run","priority":"normal","queued_as":"normal"},
                {"id":7,"plan":"photos","state":"waiting","kind":"run","priority":"normal","queued_as":"normal"}
            ]}),
        )
    };
    for (key, expected) in [
        ("up-7", json!({"request":"move","job":7,"to":"up"})),
        (
            "urgent-5",
            json!({"request":"prioritize","job":5,"priority":"urgent"}),
        ),
        ("queue-toggle", json!({"request":"resume"})),
    ] {
        let mut rt = render(queue(), 1080.);
        tap(&mut rt, key);
        assert_eq!(json!(rt.state.sent), expected);
    }
    let mut rt = render(queue(), 1080.);
    tap(&mut rt, "cancel-5");
    assert!(rt.state.sent.is_none());
    tap(&mut rt, "dismiss");
    assert!(rt.state.sent.is_none());
    tap(&mut rt, "cancel-5");
    tap(&mut rt, "confirm");
    assert_eq!(json!(rt.state.sent), json!({"request":"cancel","job":5}));
}

#[test]
fn setup_edits_a_local_destination() {
    let mut rt = render(
        screen(10, json!({"response":"destinations","destinations":[]})),
        1080.,
    );
    tap(&mut rt, "add-local");
    type_in(&mut rt, "field-destination", "usb");
    type_in(&mut rt, "field-settings.path", "/media/drive");
    tap(&mut rt, "submit");
    assert_eq!(
        json!(rt.state.sent),
        json!({"request":"dest_add","destination":"usb","plugin":"local","settings":{"path":"/media/drive"}}),
        "{}",
        rt.state.error
    );
}

#[test]
fn release_only_exists_on_the_device_owning_the_held_run() {
    for owner in ["desk", "laptop"] {
        let mut rt = render(
            screen(
                4,
                json!({"response":"inbox","device":"laptop","items":[{"kind":"run_held","device":owner,"plan":"photos","run":8}]}),
            ),
            1080.,
        );
        if owner == "desk" {
            assert!(rt.find("release-0").is_none());
            continue;
        }
        tap(&mut rt, "release-0");
        assert!(rt.state.sent.is_none());
        tap(&mut rt, "confirm");
        assert_eq!(
            json!(rt.state.sent),
            json!({"request":"run_release","run":8})
        );
    }
}

#[test]
fn plugin_approval_binds_exactly_the_displayed_permissions() {
    let grants = json!({"http":[{"target":"storage.example","reason":"Upload backups"}]});
    let mut rt = render(
        screen(
            8,
            json!({"response":"plugins","plugins":[{"id":"cloud","requested":grants,"needs_consent":true}]}),
        ),
        1080.,
    );
    tap(&mut rt, "enable-0");
    assert!(rt.state.sent.is_none());
    assert!(
        rt.state
            .confirm
            .as_ref()
            .unwrap()
            .0
            .contains("storage.example")
    );
    tap(&mut rt, "confirm");
    let request = json!(rt.state.sent);
    assert_eq!(request["approve_grants"], true);
    assert_eq!(request["expected_grants"]["http"], grants["http"]);
}

#[test]
fn file_versions_preserve_remote_device_and_snapshot() {
    let mut rt = render(
        screen(
            1,
            json!({"response":"history","device":"desk","path":"/docs/budget","versions":[{"since_run":8,"snapshot":"abc","destination":"nas","plan":"documents"}]}),
        ),
        1080.,
    );
    tap(&mut rt, "restore-0");
    tap(&mut rt, "submit");
    assert!(rt.state.sent.is_none());
    tap(&mut rt, "confirm");
    let request = json!(rt.state.sent);
    assert_eq!(request["job"]["snapshot"], "abc");
    assert_eq!(request["job"]["paths"], json!(["/docs/budget"]));
    assert_eq!(request["job"]["device"], "desk");
    assert_ne!(request["job"]["overwrite"], true);
}

#[test]
fn config_edits_survive_preview_and_require_review() {
    let mut s = State {
        page: 2,
        pending: Some(Purpose::Read),
        query: json!({"request":"config_show"}),
        ..Default::default()
    };
    s.receive(Ok(serde_json::from_value(json!({"response":"config","device":"home","home":"/home/test","files":[{"path":"sietch.toml","text":"[device]\nid = \"home\"\n"}]})).unwrap()));
    let mut rt = render(s, 1080.);
    type_in(&mut rt, "config-0", "# Keep this comment\n");
    assert!(rt.state.editor.as_ref().unwrap().dirty());
    tap(&mut rt, "nav-files");
    assert!(rt.state.confirm.is_some());
    tap(&mut rt, "dismiss");
    tap(&mut rt, "save");
    assert!(rt.state.sent.is_none());
    tap(&mut rt, "confirm");
    assert_eq!(json!(rt.state.sent)["request"], "config_set");
}

#[test]
fn guided_rules_stay_local_until_review() {
    let mut s = screen(2, json!({"response":"config"}));
    s.editor = Some(rules::Editor::new(&serde_json::from_value(json!({
        "device":"home","home":"/home/test","files":[{"path":"sietch.toml","text":"# existing\n"}]
    })).unwrap()));
    let mut rt = render(s, 1080.);
    tap(&mut rt, "new-rule");
    type_in(&mut rt, "field-name", "notes");
    type_in(&mut rt, "field-match", "glob:~/Notes/**");
    type_in(&mut rt, "field-to", "daily, weekly");
    tap(&mut rt, "submit");
    assert!(rt.state.error.is_empty(), "{}", rt.state.error);
    assert!(rt.state.sent.is_none());
    assert!(rt.state.editor.as_ref().unwrap().dirty());
    tap(&mut rt, "preview");
    let staged = json!(rt.state.sent);
    let text = staged["files"][0]["text"].as_str().unwrap();
    for value in ["# existing", "glob:~/Notes/**", "daily", "weekly"] {
        assert!(text.contains(value), "{text}");
    }
}

#[test]
fn retry_after_disconnect_repeats_only_the_read() {
    let mut s = State::default();
    s.navigate(3);
    s.receive(Err("Daemon disconnected".into()));
    let mut rt = render(s, 390.);
    tap(&mut rt, "retry");
    assert_eq!(json!(rt.state.sent)["request"], "queue");
    assert!(rt.state.error.is_empty());
}

#[test]
fn invalid_forms_keep_the_users_edits_without_sending() {
    let mut rt = render(screen(10, json!({"response":"destinations"})), 390.);
    tap(&mut rt, "add-local");
    type_in(&mut rt, "field-destination", "drive");
    tap(&mut rt, "submit");
    assert!(rt.state.error.contains("Folder on disk"));
    assert!(rt.state.sent.is_none());
    type_in(&mut rt, "field-settings.path", "/mnt/drive");
    tap(&mut rt, "submit");
    assert_eq!(json!(rt.state.sent)["destination"], "drive");
}

#[test]
fn closing_the_recovery_password_view_clears_the_copy_action_and_result() {
    let mut s = screen(6, json!({"response":"destinations"}));
    s.result = Some(json!({"response":"password","password":"fixture-password"}));
    let mut rt = render(s, 1080.);
    assert!(rt.find("copy-private").is_some());
    tap(&mut rt, "close");
    assert!(rt.state.result.is_none());
    assert!(rt.find("copy-private").is_none());
}
