use super::state::value_label;
use super::{Desktop, Form, Intent};
use gpui::{
    Context, Div, FontWeight, Role, SharedString, Stateful, Toggled, div, prelude::*, px, rgb,
};
use serde_json::{Value, json};

// The inner highlight stays inside the capsule. Focus replaces both shadows.
pub(super) fn rim() -> Vec<gpui::BoxShadow> {
    vec![
        gpui::BoxShadow::new(px(0.), px(1.), gpui::rgba(0xffffff44).into())
            .blur_radius(px(1.))
            .inset(),
        gpui::BoxShadow::new(px(0.), px(2.), gpui::rgba(0x020d261c).into()).blur_radius(px(5.)),
    ]
}

// Draw outside the control, so moving focus never changes row widths.
pub(super) fn focus_ring(style: gpui::StyleRefinement, color: u32) -> gpui::StyleRefinement {
    style.shadow(vec![
        gpui::BoxShadow::new(px(0.), px(0.), rgb(color).into()).spread_radius(px(2.)),
    ])
}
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
        .opacity(0.78)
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
    setting_row(title.into(), detail.into(), control.into_any_element())
}

// Keep the layout code shared across switch, picker and action types.
fn setting_row(title: String, detail: String, control: gpui::AnyElement) -> Div {
    row()
        .flex_wrap()
        .min_h(px(48.))
        .py(px(8.))
        .justify_between()
        .child(
            col()
                .flex_1()
                .min_w(px(110.))
                .gap(px(2.))
                .child(title)
                .when(!detail.is_empty(), |r| r.child(hint(detail))),
        )
        .child(row().max_w_full().flex_wrap().child(control))
}
impl Desktop {
    pub(super) fn state_note(&self, title: &str, description: &str) -> Div {
        let p = self.palette;
        row()
            .gap_3()
            .p_4()
            .rounded_xl()
            .bg(p.summary())
            .flex_shrink_0()
            .child(super::icons::navigation(self.page.parent(), p.accent))
            .child(
                col()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(heading(title))
                    .child(hint(description).opacity(1.).text_color(rgb(p.muted))),
            )
    }

    pub(super) fn block(&self, title: impl Into<String>, rows: Vec<Div>) -> Div {
        col()
            .gap_2()
            .flex_shrink_0()
            .child(heading(title).text_size(px(17.)).line_height(px(23.)))
            .child(self.fields(rows))
    }

    pub(super) fn fields(&self, rows: Vec<Div>) -> Div {
        let palette = self.palette;
        let mut fields = col()
            .bg(rgb(palette.panel))
            .rounded(px(17.))
            .border_1()
            .border_color(rgb(palette.line))
            .px(px(self.horizontal(12., 16.)));
        for (i, row) in rows.into_iter().enumerate() {
            let row = row.flex_shrink_0();
            fields = fields.child(if i == 0 {
                row
            } else {
                row.border_t_1().border_color(rgb(palette.line))
            });
        }
        fields
    }
    pub(super) fn button(
        &self,
        cx: &Context<Desktop>,
        id: impl Into<String>,
        label: impl Into<String>,
        intent: Intent,
    ) -> Stateful<Div> {
        let p = self.palette;
        self.button_base(cx, id.into(), label.into(), intent)
            .hover(move |style| style.bg(rgb(p.hover)))
            .active(move |s| s.bg(rgb(p.selected)))
            .focus_visible(move |s| focus_ring(s, p.accent))
    }
    pub(super) fn button_base(
        &self,
        cx: &Context<Desktop>,
        id: String,
        label: String,
        intent: Intent,
    ) -> Stateful<Div> {
        let label = SharedString::from(label);
        let trigger = !self.quick
            && matches!((&self.overlay, &intent),
            (Some(super::Overlay::Options(menu)), Intent::OpenPicker(form,key,_) | Intent::ShowOptions(form,key,..))
            if menu.form == *form && menu.key == *key);
        let shared_default = match &intent {
            Intent::Select(_, key, choice) if key.starts_with("event/") => {
                super::profiles::read_and_speak(&choice["voice"])
            }
            Intent::Select(_, "voice", choice) => super::profiles::read_and_speak(choice),
            Intent::Select(_, "system_voice", choice) => {
                cfg!(target_os = "macos") && choice.is_null() && self.voices["tts"] == "system"
            }
            _ => false,
        };
        let voice_row =
            !self.reflow && matches!(&intent, Intent::Select(_, "voice", item) if item.is_object());
        let moving = matches!(&intent,Intent::OpenPicker(Form::Speaker,key,_) if key.starts_with("event/") && label.chars().count()>17)
            || matches!(
                &intent,
                Intent::OpenPicker(_, "voice", _)
                    | Intent::ShowOptions(
                        _,
                        "voice" | "system_voice" | "name" | "output_device",
                        ..
                    )
            );
        let wrap = shared_default
            || matches!(&intent,Intent::Select(Form::Speaker,key,_) if key.starts_with("event/"))
            || (self.quick && self.keyboard.output_focused && moving)
            || self.reflow
            || matches!(
                &intent,
                Intent::Select(_, "voice" | "system_voice" | "name" | "output_device", _)
            );
        super::keyboard::revealable(div(), cx)
            .id(SharedString::from(id))
            .focusable()
            .tab_stop(true)
            .role(Role::Button)
            .aria_label(label.clone())
            .cursor_pointer()
            .flex()
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .px_3()
            .h(px(32.))
            .when(wrap, |s| s.h_auto().max_w_full().min_h(px(34.)).py(px(6.)))
            .rounded(px(10.))
            .text_size(px(14.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(self.palette.ink))
            .bg(rgb(self.palette.surface))
            .border_1()
            .border_color(rgb(self.palette.outline))
            .on_click(
                cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                    let closed = this.overlay.is_none();
                    let edit = match intent {
                        Intent::OpenAssistant(a, false) if this.page == super::Page::General => {
                            Some(a)
                        }
                        _ => None,
                    };
                    let old = this.page.parent();
                    this.handle(intent.clone(), window, cx);
                    this.follow_navigation(old, event, cx);
                    this.flow.clicked(
                        event.mouse_position(),
                        edit,
                        closed && this.overlay.is_some(),
                    );
                }),
            )
            .when(!wrap && !moving, |s| s.truncate())
            .child(if shared_default {
                col()
                    .flex_1()
                    .min_w_0()
                    .whitespace_normal()
                    .child(label)
                    .child(
                        hint("Uses the Mac’s shared voice. It may not match this language.")
                            .debug_selector(|| "read-speak-note".into()),
                    )
                    .into_any_element()
            } else if moving && !wrap {
                super::motion::ModelName(label.to_string()).into_any_element()
            } else if voice_row && let Some((engine, name)) = label.split_once(" · ") {
                row()
                    .flex_1()
                    .min_w_0()
                    .whitespace_normal()
                    .child(
                        hint(engine)
                            .text_color(rgb(self.palette.muted))
                            .opacity(1.)
                            .w(px(90.))
                            .flex_shrink_0(),
                    )
                    .child(div().min_w_0().flex_1().child(name.to_owned()))
                    .into_any_element()
            } else if wrap {
                div()
                    .flex_1()
                    .min_w_0()
                    .whitespace_normal()
                    .child(label)
                    .into_any_element()
            } else {
                label.into_any_element()
            })
            .when(trigger, |b| b.child(self.flow.trigger()))
    }
    pub(super) fn primary(
        &self,
        cx: &Context<Desktop>,
        id: impl Into<String>,
        label: impl Into<String>,
        intent: Intent,
    ) -> Stateful<Div> {
        let p = self.palette;
        self.button_base(cx, id.into(), label.into(), intent)
            .bg(rgb(p.primary))
            .shadow(rim())
            .border_color(rgb(p.primary))
            .text_color(rgb(0xffffff))
            .hover(move |s| s.bg(rgb(p.primary_hover)))
            .active(move |s| s.bg(rgb(p.primary_hover)))
            .focus_visible(move |s| focus_ring(s, p.accent))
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
        let id = SharedString::from(format!("switch-{key}"));
        let end = if on { 1. } else { 0. };
        let x = self
            .glide
            .as_ref()
            .filter(|g| g.key == id)
            .map_or(end, |g| g.position);
        let track = rgb(p.track).blend(rgb(p.primary).alpha(x));
        super::keyboard::revealable(row(), cx)
            .id(id.clone())
            .debug_selector({
                let id = id.clone();
                move || id.to_string()
            })
            .cursor_pointer()
            .focusable()
            .tab_stop(true)
            .role(Role::Switch)
            .aria_label(SharedString::from(name.to_owned()))
            .aria_toggled(if on { Toggled::True } else { Toggled::False })
            .px(px(2.))
            .w(px(40.))
            .h(px(24.))
            .rounded_full()
            .border_1()
            .border_color(track)
            .focus_visible(move |s| focus_ring(s, p.accent))
            .bg(track)
            .child(
                div()
                    .ml(px(17. * x))
                    .rounded_full()
                    .size(px(17.))
                    .bg(rgb(0xffffff))
                    .shadow_sm(),
            )
            .on_click(cx.listener(move |this, event, win, cx| {
                this.handle(intent.clone(), win, cx);
                let current = match &intent {
                    Intent::Select(form, key, _) => this.field(*form, key) == true,
                    Intent::AcceptLicense => this.accepted_license,
                    Intent::Taskbar => crate::shell::shows_taskbar(cx),
                    _ => return, // A queued save must not look confirmed.
                };
                if current != on {
                    this.glide_to(id.clone(), end, 1. - end, event, cx);
                }
            }))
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
    pub(super) fn custom_language(&self, cx: &Context<Self>, form: Form) -> Div {
        setting(
            "Other language",
            "Copy the full language name. Choose a voice that speaks it.",
            self.button(
                cx,
                "paste-language",
                "Paste language",
                Intent::PasteLanguage(form),
            ),
        )
    }
    pub(super) fn switch(
        &self,
        cx: &Context<Self>,
        form: Form,
        key: &'static str,
        name: &str,
        detail: &str,
    ) -> Div {
        let on = self.field(form, key) == true;
        setting(
            name,
            detail,
            self.toggle(cx, key, name, on, Intent::Select(form, key, json!(!on))),
        )
    }
    // Sort names before resolving the saved cursor. Modes and numeric scales have semantic order.
    pub(super) fn order_options(&self, form: Form, key: &str, options: &mut [Value]) {
        let event = key.starts_with("event/");
        let tones = key.starts_with("notify/")
            && options
                .first()
                .and_then(Value::as_str)
                .is_some_and(|s| s.contains(':'));
        if !event
            && !tones
            && form != Form::Filter
            && !matches!(
                key,
                "voice"
                    | "system_voice"
                    | "output_device"
                    | "name"
                    | "profile_language"
                    | "line_language"
                    | "lang"
                    | "copy_from"
                    | "tts"
            )
        {
            return;
        }
        options.sort_by_cached_key(|item| {
            let voice = if event { &item["voice"] } else { item };
            if item.is_null()
                || (key == "output_device" && item["id"] == "")
                || (voice["tts"] == "system" && voice["system_voice"].is_null())
            {
                return String::new();
            }
            if (event || key == "voice") && voice.is_object() {
                return self
                    .voice_label(voice)
                    .trim_start_matches("System · ")
                    .to_lowercase();
            }
            value_label(key, item).to_lowercase()
        });
    }

    pub(super) fn choices(&self, form: Form, key: &'static str) -> Vec<Value> {
        let field = key.rsplit('/').next().unwrap_or(key);
        if form == Form::Speaker {
            return self.profile_choices(key);
        }
        if form == Form::Setup && key == "voice" {
            return self.setup_voices();
        }
        let list = match field {
            "line_language" if form == Form::Setup => {
                Value::Array(self.profile_choices("profile_language"))
            }
            "instruction_mode" if form == Form::Setup => json!(["automatic", "manual", "off"]),
            _ if form == Form::Filter => self.library.filters(field),
            _ if form == Form::Profile => self.library.options[field].clone(),
            "desktop_theme" => json!(["system", "dark", "light"]),
            "game_mode" => json!(["off", "auto", "on"]),
            "repeat_window_seconds" => json!([0, 5, 15, 30, 60]),
            _ if key.ends_with("_announce_speaker") || key.ends_with("_announce_project") => {
                json!(["off", "on_change", "every_update"])
            }
            _ if key.ends_with("_voice_boost") => json!(["off", "normal", "strong"]),
            _ if key.ends_with("_instruction_mode") => json!(["manual", "automatic", "off"]),
            _ if key.ends_with("_max_spoken_chars") => {
                self.info["ui_options"]["max_spoken_chars"].clone()
            }
            "speak_mode" if form == Form::Settings => json!(["final_only", "commentary_and_final"]),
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
        let current = self.field(form, key);
        if !items.contains(current) && !current.is_null() {
            items.insert(0, current.clone());
        }
        items
    }
    // Resolved values may be equal even when one assistant has an override.
    pub(super) fn default_scope(&self, key: &str) -> String {
        if key == "speak_mode"
            && (self.prefs.values[key] == "off" || self.prefs.before[key] == "off")
        {
            return "Off mutes all assistants, including custom profiles.".into();
        }
        let Some(ids) = self.info["default_users"][key].as_array() else {
            return "Used unless an assistant has its own setting.".into();
        };
        let names = super::profiles::assistants()
            .filter(|a| ids.iter().any(|id| id == a.id()))
            .map(|a| a.label())
            .collect::<Vec<_>>();
        if names.is_empty() {
            if matches!(key, "tts" | "volume_percent") {
                "Manual playback only".into()
            } else {
                "No assistants use this default".into()
            }
        } else {
            let prefix = if self.prefs.dirty() {
                "Saved default for"
            } else {
                "Default for"
            };
            format!("{prefix} {}", names.join(", "))
        }
    }

    pub(super) fn picker(
        &self,
        cx: &Context<Self>,
        form: Form,
        key: &'static str,
        name: &'static str,
    ) -> Div {
        let selected = self.field(form, key);
        let label = if form == Form::Settings && key == "speak_mode" && selected == "off" {
            "Off · all assistants".into()
        } else if key == "voice" && selected.is_object() {
            self.voice_label(selected)
        } else {
            value_label(key.rsplit('/').next().unwrap(), selected)
        };
        // The system default plus any named voice already guarantees a choice.
        // Don't build and sort the entire system catalog on every animation frame.
        let lazy = match (form, key) {
            (Form::Speaker, "voice") => self.profile_voices["system"]
                .as_array()
                .is_some_and(|items| items.iter().any(Value::is_string)),
            (Form::Speaker, "profile_language") | (Form::Setup, "line_language") => {
                self.profile_languages(2).len() == 2
            }
            _ => false,
        };
        let (selectable, intent) = if lazy {
            (true, Intent::OpenPicker(form, key, name))
        } else {
            let items = self.choices(form, key);
            (items.len() > 1, Intent::ShowOptions(form, key, name, items))
        };
        let scope;
        let detail = match (form, key) {
            (Form::Speaker, "voice") if super::profiles::read_and_speak(selected) => {
                "Changing the Mac’s default voice affects every assistant using it."
            }
            (Form::Setup, "instruction_mode") => {
                "Automatic sends summary instructions at session start when needed."
            }
            (Form::Settings, "speak_mode" | "tts" | "line_language") => {
                scope = self.default_scope(key);
                &scope
            }
            (Form::Settings, key) if key.ends_with("_max_spoken_chars") => {
                "Progress and final summaries only"
            }
            (Form::Profile, "piper_length_scale") => "Higher values slow speech.",

            _ => "",
        };
        if self.compact && key == "voice" && label.chars().count() > 29 && selectable {
            return col()
                .gap_1()
                .py_2()
                .child(
                    row().justify_between().child(heading(name)).child(
                        self.button(cx, key, "Change voice…", intent)
                            .track_focus(&self.keyboard.picker_handle(form, key, cx))
                            .aria_label(SharedString::from(format!("Change voice… {label}"))),
                    ),
                )
                .child(
                    hint(label)
                        .opacity(1.)
                        .debug_selector(|| "full-voice-name".into()),
                )
                .when(!detail.is_empty(), |v| v.child(hint(detail)));
        }
        if !selectable {
            return setting(name, detail, hint(label));
        }
        setting(
            name,
            detail,
            self.button(cx, key, label.clone(), intent)
                .gap_3()
                .when(
                    key.ends_with("_announce_speaker")
                        || key.ends_with("_announce_project")
                        || key.ends_with("_voice_boost"),
                    |b| b.min_w(px(132.)).justify_between(),
                )
                .child(div().text_color(rgb(self.palette.muted)).child("▾"))
                .track_focus(&self.keyboard.picker_handle(form, key, cx))
                .max_w(px(250.))
                .overflow_hidden()
                .aria_label(SharedString::from(format!("{name}, {label}"))),
        )
    }
    pub(super) fn volume(&self, cx: &Context<Self>, key: &'static str, title: &'static str) -> Div {
        let n = self.prefs.values[key].as_u64().unwrap_or(70).min(100);
        let mut group = row().flex_wrap().max_w_full().child(
            self.button(
                cx,
                format!("{key}-lower"),
                "−",
                Intent::Select(Form::Settings, key, json!(n.saturating_sub(5))),
            )
            .aria_label(SharedString::from(format!("Lower {title}"))),
        );
        // A single paint pass for all twenty steps. Keep release-to-commit
        // semantics: crossing to a different step or releasing outside cancels.
        let origin = std::rc::Rc::new(std::cell::Cell::new(px(0.)));
        let offset = origin.clone();
        let palette = self.palette;
        let meter = div()
            .id(SharedString::from(format!("meter-{key}")))
            .debug_selector(move || format!("meter-{key}"))
            .w(px(119.))
            .h(px(25.))
            .flex_shrink_0()
            .cursor_pointer()
            .child(
                gpui::canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        offset.set(bounds.left());
                        for i in 1..=20 {
                            let h = px(4. + i as f32 * 0.65);
                            let pos = gpui::point(
                                bounds.left() + px(6. * (i - 1) as f32),
                                bounds.bottom() - px(4.) - h,
                            );
                            let color = if 5 * i <= n {
                                palette.accent
                            } else {
                                palette.track
                            };
                            window.paint_quad(
                                gpui::fill(
                                    gpui::Bounds::new(pos, gpui::size(px(5.), h)),
                                    rgb(color),
                                )
                                .corner_radii(px(2.)),
                            );
                        }
                    },
                )
                .size_full(),
            )
            .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                let step = |x: gpui::Pixels| ((x - origin.get()) / px(6.)).floor() as i32;
                let i = step(event.position().x);
                if !(0..20).contains(&i)
                    || matches!(event, gpui::ClickEvent::Keyboard(_))
                    || matches!(event,gpui::ClickEvent::Mouse(m) if step(m.down.position.x)!=i)
                {
                    return;
                }
                this.select(Form::Settings, key, json!((i + 1) * 5));
                cx.notify();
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
            .child(
                hint(format!("{n}%"))
                    .id(SharedString::from(format!("level-{key}")))
                    .role(Role::Meter)
                    .aria_label(title)
                    .aria_value(SharedString::from(format!("{n}%")))
                    .aria_numeric_value(n as f64)
                    .aria_min_numeric_value(0.)
                    .aria_max_numeric_value(100.)
                    .min_w(px(40.))
                    .text_right(),
            );
        let detail = if key == "volume_percent" {
            self.default_scope(key)
        } else if key.starts_with("integration_") {
            "All languages".into()
        } else {
            String::new()
        };
        setting(title, detail, group)
    }
}
