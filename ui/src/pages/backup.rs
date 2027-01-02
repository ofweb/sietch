use super::*;
use sietch_proto::{JobState, PlanView, StatusView};
use sietch_sched::Next;
fn relative(delta: i64) -> String {
    let n = delta.unsigned_abs();
    if n < 45 {
        return "just now".into();
    }
    let (unit, seconds) = match n {
        0..3600 => ("minute", 60),
        3600..172800 => ("hour", 3600),
        _ => ("day", 86400),
    };
    let count = (n + seconds / 2) / seconds;
    let span = format!("{count} {unit}{}", if count == 1 { "" } else { "s" });
    if delta > 0 {
        format!("in {span}")
    } else {
        format!("{span} ago")
    }
}

fn summary(plan: &PlanView, now: i64) -> String {
    if let Some(job) = &plan.job {
        if job.state == JobState::Running {
            return job.progress.as_ref().map_or_else(
                || "Backing up now".into(),
                |p| format!("Backing up · {} files read", p.files_read),
            );
        }
        return "Waiting to run".into();
    }
    match plan.failures {
        1 => "Last run failed".into(),
        n if n > 1 => format!("Failed {n}×"),
        _ if plan.stale => "Overdue".into(),
        _ => plan.last_success.map_or_else(
            || "Not backed up yet".into(),
            |at| format!("Backed up {}", relative(at.as_secs() - now)),
        ),
    }
}

pub fn overview(s: &State, u: &Ui) -> El {
    let status: StatusView = serde_json::from_value(s.data.clone()).unwrap();
    let mut list = u.group();
    let mut switches = vec![];
    for d in items(&s.devices, "devices") {
        if !d["removed_at"].is_null() {
            continue;
        }
        let id = string(d, "device").to_owned();
        let q = json!({"request":"status","device":if flag(d,"this"){V::Null}else{d["device"].clone()}});
        switches.push(
            u.button(format!("device-{id}"), &id, move |s| s.load(q.clone()))
                .fill(if id == status.device.as_str() {
                    u.tint
                } else {
                    u.surface
                }),
        );
    }
    if switches.len() > 1 {
        list = list.child(u.actions(switches))
    }
    let mut head = u.card("computer").child(u.title(status.device.to_string()));
    if status.other_device {
        head = head.child(u.sub(if status.stale {
            "Read-only · Not heard from for a while"
        } else {
            "Read-only"
        }));
    } else {
        head = head
            .child(u.sub(if status.paused {
                "This computer · Queue paused"
            } else {
                "This computer · Queue active"
            }))
            .child(u.actions(vec![
                toggle_queue(u, &s.data),
                u.button("open-queue", "View queue", |s| s.navigate(3)),
                u.button("setup", "Set up backups", |s| s.navigate(10)),
            ]));
    }
    list = list.child(head);
    if let Some(problem) = status.config_problem {
        list = list.child(u.message(&problem.one_line(), u.bad))
    }
    if status.plans.is_empty() {
        list = list.child(empty(u, "Nothing is backed up yet."))
    }
    for p in &status.plans {
        let id = p.plan.to_string();
        let mut card = u.card(format!("plan-{id}")).child(u.title(&id)).child(
            u.body(summary(p, status.now.as_secs()))
                .color(if p.failures > 0 || p.stale {
                    u.bad
                } else if p.last_success.is_some() {
                    u.good
                } else {
                    u.ink
                }),
        );
        let next = match p.next {
            Next::Manual => String::new(),
            Next::Now => " · next run as soon as possible".into(),
            Next::At(at) if at <= status.now => " · due now".into(),
            Next::At(at) => format!(
                " · next run {}",
                relative(at.as_secs() - status.now.as_secs())
            ),
        };
        card = card.child(u.sub(format!("To {} · {}{next}", p.destination, p.schedule)));
        if p.failures > 0
            && let Some(e) = &p.last_error
        {
            card = card.child(u.body(e.one_line()).color(u.bad));
        }
        if let Some(job) = &p.job
            && let Some(blocked) = &job.blocked
        {
            card = card.child(u.sub(describe(&json!(blocked))))
        }
        for item in items(&s.inbox, "items").iter().filter(|v| {
            v["device"] == status.device.as_str() && v["plan"] == id && v["kind"] == "run_held"
        }) {
            card = card.child(u.button(
                format!("hold-{}", item["run"]),
                format!("Run {} held · Open Inbox", item["run"]),
                |s| s.navigate(4),
            ));
        }
        let mut actions = vec![];
        if !status.other_device && p.job.is_none() {
            let q = enqueue(json!({"kind":"run","plan":id}));
            actions.push(u.primary(format!("run-{id}"), "Back up now", move |s| {
                s.send(q.clone(), Purpose::Change)
            }));
        }
        actions.push(u.visit(
            format!("runs-{id}"),
            "Runs",
            json!({"request":"runs","device":status.device,"plan":id}),
        ));
        list = list.child(card.child(u.actions(actions)));
    }
    list
}

pub fn queue(s: &State, u: &Ui) -> El {
    let v = &s.data;
    let mut list = u.group().child(toggle_queue(u, v));
    if flag(v, "paused") {
        list = list.child(u.message("The queue is paused. Running jobs can finish.", u.bad))
    }
    for (group, title) in [
        ("running", "Running"),
        ("waiting", "Waiting"),
        ("finished", "Finished"),
    ] {
        list = list.child(u.title(title));
        let jobs = items(v, group);
        if jobs.is_empty() {
            list = list.child(empty(
                u,
                match group {
                    "running" => "Nothing running",
                    "waiting" => "Nothing waiting",
                    _ => "Nothing has run yet",
                },
            ));
        }
        for (i, j) in jobs.iter().enumerate() {
            let id = &j["id"];
            let kind = match string(j, "kind") {
                "run" => "Back up",
                "restore" => "Restore",
                "check" => "Check",
                "cleanup" => "Cleanup",
                _ => "Receive",
            };
            let subject = ["plan", "receive", "destination", "snapshot"]
                .iter()
                .map(|k| string(j, k))
                .find(|v| !v.is_empty())
                .unwrap_or_default();
            let mut card = u
                .card(format!("job-{id}"))
                .child(u.title(format!("{kind} {subject}")))
                .child(u.sub(format!(
                    "#{id} · {} · {}",
                    string(j, "state"),
                    string(j, "priority")
                )));
            if j["priority"] != j["queued_as"] {
                card = card.child(u.sub(format!("Originally {}", string(j, "queued_as"))))
            }
            for k in ["blocked", "progress", "error"] {
                if !j[k].is_null() {
                    card = card.child(u.body(describe(&j[k])))
                }
            }
            let mut actions = vec![];
            if !j["result"].is_null() {
                let detail = j["result"].clone();
                actions.push(u.button(format!("detail-{id}"), "Show result", move |s| {
                    s.result = Some(detail.clone())
                }));
            }
            if group == "waiting" {
                let first = i == 0 || jobs[i - 1]["priority"] != j["priority"];
                let last = i + 1 == jobs.len() || jobs[i + 1]["priority"] != j["priority"];
                for (to, label, disabled) in [
                    ("up", "Move up", first),
                    ("down", "Move down", last),
                    ("next", "First", first),
                    ("end", "Last", last),
                ] {
                    actions.push(
                        u.change(
                            format!("{to}-{id}"),
                            label,
                            json!({"request":"move","job":id,"to":to}),
                        )
                        .disabled(disabled),
                    );
                }
                for p in ["urgent", "normal", "background"] {
                    actions.push(
                        u.change(
                            format!("{p}-{id}"),
                            p,
                            json!({"request":"prioritize","job":id,"priority":p}),
                        )
                        .disabled(j["priority"] == p),
                    );
                }
            }
            if group == "finished" {
                actions.push(u.change(
                    format!("retry-{id}"),
                    "Retry",
                    json!({"request":"retry","job":id}),
                ))
            } else {
                actions.push(u.confirm(
                    format!("cancel-{id}"),
                    "Cancel job",
                    format!("Cancel {kind} {subject} (job {id})?"),
                    json!({"request":"cancel","job":id}),
                ))
            }
            list = list.child(card.child(u.actions(actions)));
        }
    }
    list
}

pub fn inbox(s: &State, u: &Ui) -> El {
    let mut list = u.group();
    let alerts = items(&s.data, "items");
    if alerts.is_empty() {
        return empty(u, "All good. No alerts need your attention.");
    }
    for (i, a) in alerts.iter().enumerate() {
        let own = a["device"] == s.data["device"];
        let kind = string(a, "kind");
        let mut card = u
            .card(format!("alert-{i}"))
            .child(u.title(kind.replace('_', " ")))
            .child(u.body(describe(a)));
        let action = match kind {
            "run_held" if own => u.confirm(
                format!("release-{i}"),
                "Release run",
                format!(
                    "Release run {} of {}? Cleanup will apply the plan’s retention again.\n{}",
                    a["run"],
                    string(a, "plan"),
                    describe(a)
                ),
                json!({"request":"run_release","run":a["run"]}),
            ),
            "plan_failed" | "plan_stale" if own => u.change(
                format!("backup-{i}"),
                "Back up now",
                enqueue(json!({"kind":"run","plan":a["plan"]})),
            ),
            "check_failed" if own => u.change(
                format!("check-{i}"),
                "Check again",
                enqueue(json!({"kind":"check","destination":a["destination"],"read_data":false})),
            ),
            "receive_failed" => u.change(
                format!("receive-{i}"),
                "Retry",
                enqueue(json!({"kind":"receive","receive":a["receive"]})),
            ),
            "receive_in_the_way" => u.visit(
                format!("copies-{i}"),
                "View copies",
                json!({"request":"receive_list"}),
            ),
            "config_problem" if own => {
                u.button(format!("rules-{i}"), "Open rules", |s| s.navigate(2))
            }
            _ => u.button(format!("devices-{i}"), "View devices", |s| s.navigate(5)),
        };
        card = card.child(action);
        list = list.child(card);
    }
    list
}
