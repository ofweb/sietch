use super::*;

pub struct Ui {
    pub bg: Color,
    pub surface: Color,
    pub ink: Color,
    pub muted: Color,
    pub tint: Color,
    pub good: Color,
    pub bad: Color,
    pub narrow: bool,
    busy: bool,
}

impl Ui {
    pub fn new(dark: bool, narrow: bool, busy: bool) -> Self {
        let color = |light, d| Color::srgb(if dark { d } else { light });
        Self {
            bg: color(0xf6f3ee, 0x17181a),
            surface: color(0xffffff, 0x242529),
            ink: color(0x211d19, 0xfaf6ee),
            muted: color(0x665c52, 0xcac1b6),
            tint: color(0xf4ddc9, 0x66371e),
            good: color(0x267348, 0x88daa2),
            bad: color(0xa32a20, 0xff9e8e),
            narrow,
            busy,
        }
    }
    pub fn title(&self, label: impl Into<String>) -> El {
        text(label.into())
            .font(rune::TextStyle::new(16., 600.))
            .color(self.ink)
            .wrap()
    }
    pub fn body(&self, label: impl Into<String>) -> El {
        text(label.into())
            .font(type_::BODY)
            .color(self.ink)
            .w_full()
            .wrap()
    }
    pub fn sub(&self, label: impl Into<String>) -> El {
        self.body(label).color(self.muted)
    }
    pub fn message(&self, msg: &str, color: Color) -> El {
        self.body(msg)
            .color(color)
            .padding(12.)
            .fill(self.surface)
            .radius(9.)
    }
    pub fn card(&self, key: impl Into<String>) -> El {
        col()
            .key(key.into())
            .w_full()
            .gap(10.)
            .padding(16.)
            .radius(12.)
            .fill(self.surface)
    }
    pub fn group(&self) -> El {
        col().w_full().gap(12.)
    }
    pub fn actions(&self, buttons: Vec<El>) -> El {
        let count = if self.narrow { 2 } else { 4 };
        let mut group = col().w_full().gap(6.);
        let mut line = row().w_full().gap(6.);
        for (i, b) in buttons.into_iter().enumerate() {
            if i > 0 && i % count == 0 {
                group = group.child(line);
                line = row().w_full().gap(6.);
            }
            line = line.child(b.shrink());
        }
        group.child(line)
    }
    fn control(
        &self,
        key: String,
        label: String,
        primary: bool,
        action: impl Fn(&mut State, &mut Tx) + 'static,
    ) -> El {
        let bg = if primary {
            Color::srgb(0x994f1f)
        } else {
            self.bg
        };
        let fg = if primary { Color::WHITE } else { self.ink };
        let nav = key.starts_with("nav-");
        let button = el()
            .key(key)
            .role("button")
            .label(label.clone())
            .focusable(true)
            .disabled(self.busy)
            .px(13.)
            .py(11.)
            .radius(8.)
            .fill(bg)
            .hover_fill(if primary {
                Color::srgb(0x7d3b12)
            } else {
                self.tint
            })
            .press_fill(if primary {
                Color::srgb(0x703311)
            } else {
                self.tint
            });
        let button = if nav { button } else { button.center() };
        button
            .child(
                text(label)
                    .font(rune::TextStyle::new(if nav { 14. } else { 13. }, 550.))
                    .color(fg)
                    .wrap(),
            )
            .on_press(action)
    }
    pub fn button(
        &self,
        key: impl Into<String>,
        label: impl Into<String>,
        f: impl Fn(&mut State) + 'static,
    ) -> El {
        self.control(key.into(), label.into(), false, move |s, tx| {
            f(s);
            tx.scroll_to("content", 0., 0.);
        })
    }
    pub fn primary(
        &self,
        key: impl Into<String>,
        label: impl Into<String>,
        f: impl Fn(&mut State) + 'static,
    ) -> El {
        self.control(key.into(), label.into(), true, move |s, tx| {
            f(s);
            tx.scroll_to("content", 0., 0.);
        })
    }
    pub fn link(&self, key: &str, label: &str, url: &str) -> El {
        let url = url.to_owned();
        self.control(key.into(), label.into(), false, move |s, tx| {
            if !url.starts_with("https://") || tx.open_url_redacted(&url).is_err() {
                s.error = "Could not open this link.".into()
            }
        })
    }
    pub fn copy(&self, key: &str, label: &str, value: String) -> El {
        self.control(key.into(), label.into(), false, move |_, tx| {
            tx.copy(value.clone())
        })
    }
    pub fn visit(&self, key: impl Into<String>, label: impl Into<String>, q: V) -> El {
        self.button(key, label, move |s| s.visit(q.clone()))
    }
    pub fn inspect(&self, key: impl Into<String>, label: impl Into<String>, q: V) -> El {
        self.button(key, label, move |s| s.send(q.clone(), Purpose::Inspect))
    }
    pub fn change(&self, key: impl Into<String>, label: impl Into<String>, q: V) -> El {
        self.button(key, label, move |s| s.send(q.clone(), Purpose::Change))
    }
    pub fn confirm(
        &self,
        key: impl Into<String>,
        label: impl Into<String>,
        message: impl Into<String>,
        q: V,
    ) -> El {
        let message = message.into();
        self.button(key, label, move |s| s.ask(message.clone(), q.clone()))
    }
    pub fn form(
        &self,
        key: impl Into<String>,
        label: impl Into<String>,
        form: impl Fn() -> Form + 'static,
    ) -> El {
        self.button(key, label, move |s| {
            s.result = None;
            s.error.clear();
            s.notice.clear();
            s.form = Some(form());
        })
    }
    pub fn input(
        &self,
        key: String,
        label: &str,
        edit: &TextEdit,
        multi: bool,
        secret: bool,
        access: impl Fn(&mut State) -> &mut TextEdit + 'static,
    ) -> El {
        let scroll_key = format!("{key}-scroll");
        let mut input = text_input(edit, type_::BODY.lh(19.))
            .key(key)
            .label(label.to_owned())
            .w_full()
            .padding(11.)
            .fill(self.bg)
            .radius(7.)
            .color(self.ink)
            .on_edit(access);
        if secret {
            input = input.secure()
        }
        if multi {
            input = rune::auto_grow(
                input
                    .wrap()
                    .return_inserts_newline(true)
                    .indent_with_tab(false),
                3,
                12,
            )
            .key(scroll_key)
        } else {
            input = input.single_line().h(42.)
        }
        col().w_full().gap(5.).child(self.sub(label)).child(input)
    }
}
