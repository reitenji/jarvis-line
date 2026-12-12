use super::state::value_label;
use super::{Desktop, Form, Intent};
use gpui::{
    Context, Div, FontWeight, Role, SharedString, Stateful, Toggled, div, prelude::*, px, rgb,
};
use serde_json::{Value, json};

pub const INK: u32 = 0xf3f6fb;
pub const SECONDARY: u32 = 0xaebaca;
pub const BG: u32 = 0x15181e;
pub const SIDE: u32 = 0x101217;
pub const PANEL: u32 = 0x20242c;
pub const SURFACE: u32 = 0x2c323c;
pub const LINE: u32 = 0x343a45;
pub const ACCENT: u32 = 0x84cfff;
pub const GREEN: u32 = 0x65d9aa;
pub const RED: u32 = 0xff948e;
pub const SELECTED: u32 = 0x204765;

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
        .text_color(rgb(SECONDARY))
        .child(text.into())
}
pub fn heading(text: impl Into<String>) -> Div {
    div()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(INK))
        .text_size(px(15.))
        .child(text.into())
}
pub fn block(title: &'static str, rows: Vec<Div>) -> Div {
    col().gap_2().flex_shrink_0().child(heading(title)).child(
        col()
            .bg(rgb(PANEL))
            .rounded_lg()
            .border_1()
            .border_color(rgb(LINE))
            .px_4()
            .children(
                rows.into_iter()
                    .enumerate()
                    .map(|(i, r)| r.when(i > 0, |r| r.border_t_1().border_color(rgb(LINE)))),
            ),
    )
}
pub fn setting(
    title: impl Into<String>,
    detail: impl Into<String>,
    control: impl IntoElement,
) -> Div {
    let detail = detail.into();
    row()
        .min_h(px(50.))
        .py(px(9.))
        .justify_between()
        .child(
            col()
                .flex_1()
                .min_w_0()
                .gap_1()
                .child(title.into())
                .when(!detail.is_empty(), |r| r.child(hint(detail))),
        )
        .child(row().flex_shrink_0().child(control))
}
pub fn button(
    cx: &Context<Desktop>,
    id: impl Into<String>,
    label: impl Into<String>,
    intent: Intent,
) -> Stateful<Div> {
    button_base(cx, id, label, intent)
        .hover(|style| style.bg(rgb(0x394350)))
        .active(|s| s.bg(rgb(SELECTED)))
        .focus_visible(|s| s.border_color(rgb(ACCENT)))
}
fn button_base(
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
        .rounded_md()
        .text_size(px(14.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(INK))
        .bg(rgb(SURFACE))
        .border_1()
        .border_color(rgb(LINE))
        .on_click(cx.listener(move |this, _, window, cx| this.handle(intent.clone(), window, cx)))
        .child(label)
}
pub fn primary(
    cx: &Context<Desktop>,
    id: &'static str,
    label: &str,
    intent: Intent,
) -> Stateful<Div> {
    button_base(cx, id, label, intent)
        .bg(rgb(ACCENT))
        .border_color(rgb(ACCENT))
        .text_color(rgb(0x08253a))
        .hover(|s| s.bg(rgb(0xbbe4ff)))
        .active(|s| s.bg(rgb(0x68b8ea)))
        .focus_visible(|s| s.border_color(rgb(INK)))
}
pub fn toggle(
    cx: &Context<Desktop>,
    key: &str,
    name: &str,
    on: bool,
    intent: Intent,
) -> Stateful<Div> {
    super::keyboard::revealable(row(), cx)
        .id(SharedString::from(format!("switch-{key}")))
        .cursor_pointer()
        .focusable()
        .tab_stop(true)
        .role(Role::Switch)
        .aria_label(SharedString::from(name.to_owned()))
        .aria_toggled(if on { Toggled::True } else { Toggled::False })
        .px_1()
        .w(px(44.))
        .h(px(25.))
        .rounded_full()
        .border_1()
        .border_color(rgb(if on { ACCENT } else { 0x697483 }))
        .focus_visible(|s| s.border_color(rgb(INK)))
        .bg(rgb(if on { 0x3184bb } else { 0x525c69 }))
        .when(on, |r| r.justify_end())
        .child(div().rounded_full().size(px(17.)).bg(rgb(INK)))
        .on_click(cx.listener(move |this, _, win, cx| this.handle(intent.clone(), win, cx)))
}
pub fn waveform() -> Div {
    row()
        .gap(px(3.))
        .justify_center()
        .size(px(38.))
        .bg(rgb(0x193749))
        .rounded_lg()
        .children(
            [7., 15., 24., 11., 18., 7.]
                .into_iter()
                .map(|h| div().rounded_full().bg(rgb(ACCENT)).w(px(2.)).h(px(h))),
        )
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
            toggle(cx, key, name, on, Intent::Select(form, key, json!(!on))),
        )
    }
    pub(super) fn choices(&self, form: Form, key: &'static str) -> Vec<Value> {
        let field = key.rsplit('/').next().unwrap_or(key);
        let list = match field {
            "speak_mode" if form == Form::Integrations => {
                json!(["inherit", "final_only", "commentary_and_final", "off"])
            }
            "speak_mode" => json!(["final_only", "commentary_and_final", "off"]),
            "instruction_scope" => json!(["global", "project"]),
            "agent_target" if form == Form::Setup => json!(["codex", "claude"]),
            "tts" => Value::Array(
                self.info["backend_options"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|v| v["available"] == true || v["requires_install"] == true)
                    .filter(|v| {
                        form == Form::Setup || v["requires_install"] != true || v["ready"] == true
                    })
                    .map(|v| v["id"].clone())
                    .collect(),
            ),
            _ if form == Form::Voice => self.voices["options"][field].clone(),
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
            button(
                cx,
                key,
                format!("{label}    ▾"),
                Intent::ShowOptions(form, key, name, options),
            )
            .track_focus(&self.keyboard.picker_handle(form, key, cx))
            .max_w(px(250.))
            .overflow_hidden()
            .aria_label(SharedString::from(format!("{name}, {label}"))),
        )
    }
    pub(super) fn volume(&self, cx: &Context<Self>, key: &'static str, title: &'static str) -> Div {
        let n = self.prefs.values[key].as_u64().unwrap_or(70).min(100);
        let mut group = row().child(
            button(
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
                    ACCENT
                } else {
                    0x4a5566
                })))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.select(Form::Settings, key, json!(v));
                    cx.notify();
                }))
        }));
        group = group
            .child(meter)
            .child(
                button(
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
