use super::state::value_label;
use super::{Desktop, Form, Intent};
use gpui::{
    Context, Div, FontWeight, Role, SharedString, Stateful, Toggled, div, prelude::*, px, rgb,
};
use serde_json::{Value, json};

pub fn row() -> Div {
    div().flex().items_center().gap_2()
}
pub fn col() -> Div {
    div().flex().flex_col()
}
pub fn hint(text: impl Into<String>) -> Div {
    div()
        .text_size(px(13.))
        .line_height(px(19.))
        .opacity(0.8)
        .child(text.into())
}
pub fn heading(text: impl Into<String>) -> Div {
    div()
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(15.))
        .child(text.into())
}
pub fn setting(
    title: impl Into<String>,
    detail: impl Into<String>,
    control: impl IntoElement,
) -> Div {
    let detail = detail.into();
    row()
        .min_h(px(49.))
        .py(px(8.))
        .justify_between()
        .child(
            col()
                .flex_1()
                .min_w_0()
                .gap(px(2.))
                .child(title.into())
                .when(!detail.is_empty(), |r| r.child(hint(detail))),
        )
        .child(row().flex_shrink_0().child(control))
}
impl Desktop {
    pub(super) fn block(&self, title: &'static str, rows: Vec<Div>) -> Div {
        let palette = self.palette;
        col()
            .gap_2()
            .flex_shrink_0()
            .child(heading(title).pl_1())
            .child(
                col()
                    .bg(rgb(palette.panel))
                    .rounded(px(12.))
                    .border_1()
                    .border_color(rgb(palette.line))
                    .px_4()
                    .children(rows.into_iter().enumerate().map(|(i, r)| {
                        r.when(i > 0, |r| r.border_t_1().border_color(rgb(palette.line)))
                    })),
            )
    }
    pub(super) fn button(
        &self,
        cx: &Context<Desktop>,
        id: impl Into<String>,
        label: impl Into<String>,
        intent: Intent,
    ) -> Stateful<Div> {
        let p = self.palette;
        self.button_base(cx, id, label, intent)
            .hover(move |style| style.bg(rgb(p.hover)))
            .active(move |s| s.bg(rgb(p.selected)))
            .focus_visible(move |s| s.border_color(rgb(p.accent)))
    }
    fn button_base(
        &self,
        cx: &Context<Desktop>,
        id: impl Into<String>,
        label: impl Into<String>,
        intent: Intent,
    ) -> Stateful<Div> {
        let label = label.into();
        super::keyboard::revealable(div(), cx)
            .id(SharedString::from(id.into()))
            .focusable()
            .tab_stop(true)
            .role(Role::Button)
            .aria_label(SharedString::from(label.clone()))
            .cursor_pointer()
            .flex()
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .px_3()
            .h(px(32.))
            .rounded(px(8.))
            .text_size(px(14.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(self.palette.ink))
            .bg(rgb(self.palette.surface))
            .border_1()
            .border_color(rgb(self.palette.outline))
            .on_click(
                cx.listener(move |this, _, window, cx| this.handle(intent.clone(), window, cx)),
            )
            .child(div().min_w_0().truncate().child(label))
    }
    pub(super) fn primary(
        &self,
        cx: &Context<Desktop>,
        id: impl Into<String>,
        label: impl Into<String>,
        intent: Intent,
    ) -> Stateful<Div> {
        let p = self.palette;
        self.button_base(cx, id, label, intent)
            .bg(rgb(p.primary))
            .border_color(rgb(p.primary))
            .text_color(rgb(0xffffff))
            .hover(move |s| s.bg(rgb(p.primary_hover)))
            .active(|s| s.bg(rgb(0x004cae)))
            .focus_visible(move |s| s.border_color(rgb(p.ink)))
    }
    pub(super) fn toggle(
        &self,
        cx: &Context<Desktop>,
        key: &str,
        name: &str,
        on: bool,
        intent: Intent,
    ) -> Stateful<Div> {
        let p = self.palette;
        super::keyboard::revealable(row(), cx)
            .id(SharedString::from(format!("switch-{key}")))
            .cursor_pointer()
            .focusable()
            .tab_stop(true)
            .role(Role::Switch)
            .aria_label(SharedString::from(name.to_owned()))
            .aria_toggled(if on { Toggled::True } else { Toggled::False })
            .px(px(2.))
            .w(px(40.))
            .h(px(23.))
            .rounded_full()
            .border_1()
            .border_color(rgb(if on { p.primary } else { p.track }))
            .focus_visible(move |s| s.border_color(rgb(p.ink)))
            .bg(rgb(if on { p.primary } else { p.track }))
            .when(on, |r| r.justify_end())
            .child(
                div()
                    .rounded_full()
                    .size(px(17.))
                    .bg(rgb(0xffffff))
                    .shadow_sm(),
            )
            .on_click(cx.listener(move |this, _, win, cx| this.handle(intent.clone(), win, cx)))
    }
}
pub fn license(id: &str) -> (&'static str, &'static str) {
    if id == "piper" {
        (
            "Piper · MIT · about 64 MB",
            "https://huggingface.co/vishalrao8/piper-jarvis-high",
        )
    } else {
        (
            "Kokoro · Apache 2.0 · about 354 MB",
            "https://github.com/thewh1teagle/kokoro-onnx/releases/tag/model-files-v1.0",
        )
    }
}
pub fn get<'a>(data: &'a Value, key: &str) -> &'a Value {
    if let Some((name, field)) = key.split_once('/') {
        &data[name][field]
    } else {
        &data[key]
    }
}

impl Desktop {
    pub(super) fn switch(
        &self,
        cx: &Context<Self>,
        form: Form,
        key: &'static str,
        name: &'static str,
        detail: &str,
    ) -> Div {
        let on = get(self.form(form), key) == true;
        setting(
            name,
            detail,
            self.toggle(cx, key, name, on, Intent::Select(form, key, json!(!on))),
        )
    }
    pub(super) fn choices(&self, form: Form, key: &'static str) -> Vec<Value> {
        let field = key.rsplit('/').next().unwrap_or(key);
        let list = match field {
            _ if form == Form::Filter => self.library.filters(field),
            _ if form == Form::Profile => self.library.options[field].clone(),
            "desktop_theme" => json!(["system", "dark", "light"]),
            "game_mode" => json!(["off", "auto", "on"]),
            "repeat_window_seconds" => json!([0, 5, 15, 30, 60]),
            "speak_mode" if form == Form::Integrations => {
                json!(["inherit", "final_only", "commentary_and_final", "off"])
            }
            "speak_mode" => json!(["final_only", "commentary_and_final", "off"]),
            "instruction_scope" => json!(["global", "project"]),
            // The Windows runtime has no Antigravity integration yet.
            "agent_target" if form == Form::Setup && cfg!(windows) => json!(["codex", "claude"]),
            "agent_target" if form == Form::Setup => json!(["codex", "claude", "antigravity"]),
            "tts" => Value::Array(
                self.info["backend_options"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|v| v["available"] == true || v["requires_install"] == true)
                    .filter(|v| {
                        !crate::runtime::local_voice(&v["id"])
                            || self.form(form)["line_language"] == "English"
                    })
                    .filter(|v| {
                        form == Form::Setup || v["requires_install"] != true || v["ready"] == true
                    })
                    .map(|v| v["id"].clone())
                    .collect(),
            ),
            _ if form == Form::Voice => {
                if !crate::runtime::voice_field(&self.voices["tts"], field) {
                    return Vec::new();
                }
                self.voices["options"][field].clone()
            }
            _ => self.info["ui_options"][field].clone(),
        };
        let mut items = list.as_array().cloned().unwrap_or_default();
        if field == "quiet_hours" {
            for v in &mut items {
                if v.is_null() {
                    *v = json!("");
                }
            }
        }
        let current = get(self.form(form), key);
        if !items.contains(current) && !current.is_null() {
            items.insert(0, current.clone());
        }
        items
    }
    pub(super) fn picker(
        &self,
        cx: &Context<Self>,
        form: Form,
        key: &'static str,
        name: &'static str,
    ) -> Div {
        let label = value_label(key.rsplit('/').next().unwrap(), get(self.form(form), key));
        let options = self.choices(form, key);
        if options.len() < 2 {
            return setting(name, "", hint(label));
        }
        setting(
            name,
            "",
            self.button(
                cx,
                key,
                label.clone(),
                Intent::ShowOptions(form, key, name, options),
            )
            .gap_3()
            .child(div().text_color(rgb(self.palette.muted)).child("▾"))
            .track_focus(&self.keyboard.picker_handle(form, key, cx))
            .max_w(px(250.))
            .overflow_hidden()
            .aria_label(SharedString::from(format!("{name}, {label}"))),
        )
    }
    pub(super) fn volume(&self, cx: &Context<Self>, key: &'static str, title: &'static str) -> Div {
        let n = self.prefs.values[key].as_u64().unwrap_or(70).min(100);
        let mut group = row().child(
            self.button(
                cx,
                format!("{key}-lower"),
                "−",
                Intent::Select(Form::Settings, key, json!(n.saturating_sub(5))),
            )
            .aria_label(SharedString::from(format!("Lower {title}"))),
        );
        let meter = row().gap(px(1.)).children((1..=20u64).map(|i| {
            let v = i * 5;
            div()
                .id(SharedString::from(format!("{key}-{i}")))
                .w(px(5.))
                .h(px(25.))
                .cursor_pointer()
                .flex()
                .items_center()
                .child(div().w_full().h(px(8.)).rounded_sm().bg(rgb(if v <= n {
                    self.palette.accent
                } else {
                    self.palette.track
                })))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.select(Form::Settings, key, json!(v));
                    cx.notify();
                }))
        }));
        group = group
            .child(meter)
            .child(
                self.button(
                    cx,
                    format!("{key}-raise"),
                    "+",
                    Intent::Select(Form::Settings, key, json!((n + 5).min(100))),
                )
                .aria_label(SharedString::from(format!("Raise {title}"))),
            )
            .child(hint(format!("{n}%")).w(px(40.)).text_right());
        setting(title, "", group)
    }
}
