#![forbid(unsafe_code)]

use rune::{Color, Cx, El, TextEdit, Tx, col, el, row, text, text_input, tok::type_};
use serde_json::{Value as V, json};
use sietch_proto::{Request, Response};
use std::collections::BTreeMap;

mod controls;
mod forms;
#[cfg(not(target_arch = "wasm32"))]
mod native;
mod pages;
mod rules;
#[cfg(target_arch = "wasm32")]
mod web;
use controls::*;
use forms::Form;

const PAGES: &[(&str, &str, &str)] = &[
    ("", "Overview", "status"),
    ("files", "Files", "ls"),
    ("rules", "Rules", "config_show"),
    ("queue", "Queue", "queue"),
    ("inbox", "Inbox", "inbox"),
    ("devices", "Devices", "devices"),
    ("destinations", "Destinations", "dest_list"),
    ("secrets", "Secrets", "secrets_list"),
    ("plugins", "Plugins", "plugin_list"),
    ("diagnostics", "Diagnostics", "doctor"),
    ("setup", "Setup", "dest_list"),
];

#[derive(Clone, Copy, PartialEq)]
enum Purpose {
    Read,
    Change,
    Inspect,
    Devices,
    Runs,
    Inbox,
}

#[derive(Default)]
struct State {
    page: usize,
    query: V,
    data: V,
    history: Vec<V>,
    pending: Option<Purpose>,
    error: String,
    notice: String,
    menu: bool,
    dark: bool,
    form: Option<Form>,
    confirm: Option<(String, V)>,
    result: Option<V>,
    editor: Option<rules::Editor>,
    devices: V,
    runs: V,
    walking: bool,
    inbox: V,
    offset: usize,
    #[cfg(not(target_arch = "wasm32"))]
    sender: Option<std::sync::mpsc::Sender<Request>>,
    #[cfg(test)]
    sent: Option<Request>,
}

impl State {
    fn navigate(&mut self, idx: usize) {
        if self.pending.is_some() {
            return;
        }
        self.menu = false;
        self.page = idx;
        self.history.clear();
        self.editor = None;
        self.notice.clear();
        #[cfg(target_arch = "wasm32")]
        web::route(PAGES[idx].0);
        self.load(json!({"request":PAGES[idx].2}));
    }
    fn load(&mut self, q: V) {
        self.form = None;
        self.confirm = None;
        self.result = None;
        self.error.clear();
        self.data = V::Null;
        self.offset = 0;
        self.walking = q["request"] == "ls" && q["path"].is_null();
        self.runs = V::Null;
        self.query = q;
        self.refresh();
    }
    fn visit(&mut self, q: V) {
        if self.pending.is_some() {
            return;
        }
        self.history.push(self.query.clone());
        self.notice.clear();
        self.load(q)
    }
    fn refresh(&mut self) {
        if self.pending.is_none()
            && self.form.is_none()
            && self.confirm.is_none()
            && self.result.is_none()
            && self.editor.is_none()
        {
            self.send(self.query.clone(), Purpose::Read)
        }
    }
    fn live(&mut self) {
        if matches!(
            string(&self.query, "request"),
            "status" | "queue" | "inbox" | "receive_list" | "devices" | "ls" | "runs"
        ) && self.error.is_empty()
        {
            self.refresh()
        }
    }
    fn send(&mut self, q: V, purpose: Purpose) {
        if self.pending.is_some() {
            return;
        }
        let request: Request = match serde_json::from_value(q) {
            Ok(r) => r,
            Err(e) => {
                self.error = format!("Check the entered values. {e}");
                return;
            }
        };
        self.error.clear();
        self.pending = Some(purpose);
        #[cfg(target_arch = "wasm32")]
        web::dispatch(&request);
        #[cfg(test)]
        {
            self.sent = Some(request.clone());
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(tx) = &self.sender
            && tx.send(request).is_err()
        {
            self.pending = None;
            self.error = "Lost the daemon connection.".into();
        }
    }
    fn receive(&mut self, answer: Result<Response, String>) {
        let Some(purpose) = self.pending.take() else {
            return;
        };
        let response = match answer {
            Ok(r) => r,
            Err(e) => {
                self.error = e;
                return;
            }
        };
        let mut value = serde_json::to_value(&response).expect("serializable daemon response");
        match purpose {
            Purpose::Read => {
                if let Response::Config(ref config) = response
                    && self.page == 2
                    && self.query["device"].is_null()
                {
                    self.editor = Some(rules::Editor::new(config));
                }
                if self.walking {
                    if let [only] = items(&value, "entries")
                        && only["kind"] == "dir"
                        && string(only, "path").len() > string(&value, "path").len()
                    {
                        self.query["path"] = only["path"].clone();
                        self.refresh();
                        return;
                    }
                    self.walking = false;
                }
                if value["response"] == "inbox" {
                    self.inbox = value.clone()
                }
                if let Some(versions) = value.get_mut("versions").and_then(V::as_array_mut) {
                    versions.sort_by_key(|v| std::cmp::Reverse(v["since_run"].as_u64()));
                }
                if let Some(plugins) = value.get_mut("plugins").and_then(V::as_array_mut) {
                    plugins.sort_by_key(|p| !flag(p, "needs_consent"));
                }
                self.data = value;
                if matches!(response, Response::Status(_) | Response::Listing { .. }) {
                    self.send(json!({"request":"devices"}), Purpose::Devices);
                }
            }
            Purpose::Devices => {
                self.devices = value;
                if self.data["response"] == "listing" {
                    self.send(
                        json!({"request":"runs","device":self.data["device"]}),
                        Purpose::Runs,
                    );
                } else if self.data["response"] == "status" {
                    self.send(json!({"request":"inbox"}), Purpose::Inbox);
                }
            }
            Purpose::Runs => self.runs = value,
            Purpose::Inbox => {
                self.inbox = value;
            }
            Purpose::Inspect => {
                if matches!(
                    response,
                    Response::SecretStored { .. }
                        | Response::SecretSetupResult { .. }
                        | Response::PendingSecret(_)
                        | Response::SignInStatus(_)
                        | Response::Invited { .. }
                ) {
                    self.form = None;
                }
                self.result = Some(value);
                self.offset = 0;
            }
            Purpose::Change => {
                self.form = None;
                self.editor = None;
                self.confirm = None;
                self.result = None;
                self.notice = match &response {
                    Response::Queued {
                        already_waiting: true,
                        ..
                    } => "Already in the queue.".into(),
                    Response::Queued { .. } => "Job added to the queue.".into(),
                    Response::ConfigChanged { .. } => "Configuration saved.".into(),
                    Response::ConfigSaved(_) => "Rules saved.".into(),
                    Response::Initialised { destination, .. } => format!("{destination} is ready."),
                    Response::Joined { device, .. } => format!("Joined as {device}."),
                    Response::Released { .. } => "Run released.".into(),
                    Response::PluginUpdated(v) if !v.expanded.is_empty() => {
                        "Review new permissions before enabling this plugin.".into()
                    }
                    _ => "Done.".into(),
                };
                if matches!(response, Response::ConfigSaved(_)) {
                    self.history.clear();
                    self.query = json!({"request":"config_show"});
                }
                self.refresh();
            }
        }
    }
    fn ask(&mut self, message: String, q: V) {
        self.confirm = Some((message, q));
    }
    fn back(&mut self) {
        self.error.clear();
        if self.confirm.take().is_some()
            || self.result.take().is_some()
            || self.form.take().is_some()
        {
            return;
        }
        if let Some(q) = self.history.pop() {
            self.load(q)
        }
    }
}

fn string<'a>(v: &'a V, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_default()
}
fn items<'a>(v: &'a V, k: &str) -> &'a [V] {
    v[k].as_array().map(Vec::as_slice).unwrap_or_default()
}
fn flag(v: &V, k: &str) -> bool {
    v[k].as_bool().unwrap_or(false)
}

fn view(s: &State, cx: &mut Cx<State>) -> El {
    let w = cx.window_size().0;
    let narrow = w < 760.;
    let ui = Ui::new(s.dark, narrow, s.pending.is_some());
    let [top, right, bottom, left] = cx.safe_area();
    let mut root = col()
        .w_full()
        .h_full()
        .fill(ui.bg)
        .pt(top)
        .pb(bottom)
        .pl(left)
        .pr(right);
    let mut nav = col()
        .role("navigation")
        .label("Main")
        .gap(4.)
        .padding(14.)
        .fill(ui.surface);
    if !narrow {
        nav = nav.w(204.).h_full().scroll(Default::default()).child(
            row()
                .center_y()
                .gap(10.)
                .py(16.)
                .px(8.)
                .child(
                    el().size(30., 30.)
                        .radius(9.)
                        .fill(Color::srgb(0xb05e27))
                        .child(
                            el().size(6., 6.)
                                .radius(3.)
                                .fill(Color::WHITE)
                                .absolute(12., 6.),
                        )
                        .child(
                            el().size(16., 3.)
                                .radius(1.5)
                                .fill(Color::WHITE)
                                .absolute(7., 18.),
                        ),
                )
                .child(
                    text("sietch")
                        .font(rune::TextStyle::new(21., 700.))
                        .color(ui.ink),
                ),
        );
    }
    for (i, (path, title, _)) in PAGES.iter().enumerate() {
        let label = if i == 4 && !items(&s.inbox, "items").is_empty() {
            format!("Inbox   {}", items(&s.inbox, "items").len())
        } else {
            title.to_string()
        };
        let mut b = ui
            .button(format!("nav-{path}"), label, move |s| {
                if s.editor.as_ref().is_some_and(|e| e.dirty()) {
                    s.menu = false;
                    s.ask("Discard the unsaved rules?".into(), json!({"navigate":i}));
                } else {
                    s.navigate(i)
                }
            })
            .w_full()
            .fill(ui.surface);
        if i == s.page {
            b = b.fill(ui.tint);
        }
        nav = nav.child(b);
    }
    nav = nav
        .child(ui.button(
            "theme",
            if s.dark { "Light theme" } else { "Dark theme" },
            |s| {
                s.dark = !s.dark;
                #[cfg(target_arch = "wasm32")]
                web::theme(s.dark);
            },
        ))
        .child(ui.link("source", "Source code", "https://github.com/ofweb/sietch"));
    let mut heading = row()
        .w_full()
        .center_y()
        .gap(10.)
        .padding(if narrow { 12. } else { 22. });
    if narrow {
        heading = heading.child(
            ui.button("menu", if s.menu { "Close" } else { "Menu" }, |s| {
                s.menu = !s.menu
            }),
        );
    }
    heading = heading.child(
        text(PAGES[s.page].1)
            .role("heading")
            .font(rune::TextStyle::new(if narrow { 20. } else { 26. }, 700.))
            .color(ui.ink)
            .grow(1.),
    );
    if s.pending.is_some() {
        heading = heading.child(text("Loading…").font(type_::BODY).color(ui.muted))
    } else if s.form.is_none() && s.editor.is_none() && s.result.is_none() && s.confirm.is_none() {
        heading = heading.child(ui.button("refresh", "Refresh", State::refresh));
    }
    let mut body = col()
        .w_full()
        .gap(12.)
        .px(if narrow { 12. } else { 22. })
        .pb(30.);
    if !s.error.is_empty() {
        body = body.child(ui.message(&s.error, ui.bad));
    }
    if !s.notice.is_empty() && s.confirm.is_none() {
        body = body.child(ui.message(&s.notice, ui.good));
    }
    if let Some((message, q)) = &s.confirm {
        let q = q.clone();
        body = body.child(
            ui.card("confirm-panel")
                .child(ui.title("Confirm change"))
                .child(ui.body(message))
                .child(ui.actions(vec![
                    ui.button("dismiss", "Cancel", State::back),
                    ui.primary("confirm", "Confirm", move |s| {
                        s.confirm = None;
                        if let Some(i) = q["navigate"].as_u64() {
                            s.navigate(i as usize)
                        } else {
                            s.send(q.clone(), Purpose::Change)
                        }
                    }),
                ])),
        );
    } else if let Some(result) = &s.result {
        body = body.child(pages::result(s, &ui, result));
    } else if let Some(form) = &s.form {
        body = body.child(form.view(&ui));
    } else {
        if !s.history.is_empty() {
            body = body.child(ui.button("previous", "Back", State::back));
        }
        if !s.data.is_null() {
            body = body.child(pages::page(s, &ui));
        } else if s.pending.is_none() {
            body = body.child(ui.primary("retry", "Try again", State::refresh));
        }
    }
    let mut content = col().role("main").grow(1.).shrink().h_full().child(heading);
    let scroll = col()
        .key("content")
        .w_full()
        .grow(1.)
        .shrink()
        .scroll(Default::default());
    if narrow && s.menu {
        content = content.child(scroll.child(nav));
    } else {
        content = content.child(scroll.child(body));
        if !narrow {
            return root.child(row().w_full().h_full().child(nav).child(content));
        }
    }
    root = root.child(content);
    root
}

#[cfg(not(target_arch = "wasm32"))]
fn preview() -> State {
    let sample: V = serde_json::from_str(include_str!("../preview.json")).unwrap();
    let mut data = sample["status"].clone();
    data["response"] = json!("status");
    State {
        data,
        query: json!({"request":"status"}),
        ..Default::default()
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn run() -> Result<(), String> {
    if std::env::args().any(|arg| matches!(arg.as_str(), "--snap" | "--tree" | "--script")) {
        if !cfg!(feature = "snapshots") {
            return Err("Use --features snapshots for headless rendering".into());
        }
        return rune::AppSpec::new("sietch", (1080., 760.), preview, view)
            .with_state(preview())
            .try_run();
    }
    native::launch()
}
#[cfg(test)]
mod tests;
