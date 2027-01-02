use super::*;
use sietch_proto::{Envelope, PROTOCOL, Reply};
use std::cell::OnceCell;
use wasm_bindgen::prelude::*;

thread_local! {
    static HANDLE: OnceCell<rune::AppHandle<State>> = const { OnceCell::new() };
}
#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_name=sendRequest)]
    fn send(json: &str);
    pub fn route(path: &str);
    pub fn theme(dark: bool);
    pub fn download(query: &str);
}

pub fn dispatch(request: &Request) {
    send(
        &serde_json::to_string(&Envelope {
            protocol: PROTOCOL,
            request: request.clone(),
        })
        .unwrap(),
    );
}

fn update(f: impl FnOnce(&mut State) + Send + 'static) {
    HANDLE.with(|slot| {
        if let Some(h) = slot.get() {
            h.update(move |s, _| f(s))
        }
    })
}

#[wasm_bindgen]
pub fn start(path: &str, dark: bool) -> Result<(), JsValue> {
    let page = index(path);
    let state = State {
        page,
        dark,
        ..Default::default()
    };
    let app = rune::AppSpec::without_init("sietch", (1080., 760.), view).with_state(state);
    HANDLE.with(|slot| {
        let _ = slot.set(app.handle());
    });
    update(move |s| s.navigate(page));
    app.try_run().map_err(|err| JsValue::from_str(&err))
}

fn index(path: &str) -> usize {
    PAGES
        .iter()
        .position(|p| p.0 == path.trim_matches('/'))
        .unwrap_or(0)
}

#[wasm_bindgen]
pub fn navigate(path: &str) {
    let idx = index(path);
    update(move |s| {
        if s.editor.as_ref().is_some_and(|e| e.dirty()) {
            route(PAGES[s.page].0);
            s.ask("Discard the unsaved rules?".into(), json!({"navigate":idx}));
        } else {
            s.navigate(idx)
        }
    })
}

#[wasm_bindgen]
pub fn live() {
    update(State::live)
}

#[wasm_bindgen]
pub fn reply(json: &str) {
    let answer = match serde_json::from_str::<Reply>(json) {
        Ok(Reply::Done(r)) => Ok(*r),
        Ok(Reply::Error(e)) => Err(e.one_line()),
        _ => Err("Unexpected reply from the daemon.".into()),
    };
    update(move |s| s.receive(answer))
}
