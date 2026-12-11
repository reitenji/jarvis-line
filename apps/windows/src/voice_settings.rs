use crate::runtime::Runtime;
use crate::theme::{self, compact, ButtonKind, Page, Palette, BG, GOLD, MUTED, TEXT};
use crate::view::{self, choices, selection, Choice, Locale, Picker};
use native_windows_gui as nwg;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};

pub enum Operation {
    Read,
    Save(Value),
    Download(String),
    Remove(String),
}
impl Operation {
    pub fn run(&self, runtime: &Runtime) -> Result<String, String> {
        match self {
            Self::Read => (),
            Self::Save(patch) => {
                runtime.run(
                    &["voice", "preferences", "apply", "--stdin", "--json"],
                    Some(patch.clone()),
                )?;
            }
            Self::Download(id) => {
                let args = match id.as_str() {
                    "piper" => ["piper", "install", "--accept-license"],
                    "kokoro" => ["kokoro", "download", "--accept-license"],
                    _ => return Err("Unknown download".into()),
                };
                runtime.run(&args, None)?;
            }
            Self::Remove(id) => {
                runtime.run(&["voice", "uninstall", id, "--yes", "--json"], None)?;
            }
        }
        runtime.run(&["voice", "preferences", "--json"], None)
    }
}

#[derive(Deserialize)]
struct Model {
    id: String,
    label: String,
    path: String,
    installed: bool,
    installable: bool,
    removable: bool,
    detail: String,
}
#[derive(Deserialize)]
struct Inventory {
    tts: String,
    values: Value,
    options: Value,
    models: Vec<Model>,
    voice_list_error: Option<String>,
}
const KOKORO: &[&str] = &["voice", "lang", "speed", "warm_tts", "warm_tts_text"];
const SYSTEM: &[&str] = &["system_voice", "system_rate"];
fn fields(section: &str) -> &'static [&'static str] {
    match section {
        "fallback" => &["fallback_tts"],
        "kokoro" => KOKORO,
        "system" => SYSTEM,
        _ => &[],
    }
}
fn value_text(value: &Value, key: &str, l: Locale) -> String {
    match (key, value) {
        ("fallback_tts", Value::Null) => l.t("None", "Yok").into(),
        ("system_voice", Value::Null) => l.t("System default", "Sistem varsayılanı").into(),
        ("fallback_tts", Value::String(id)) => l.label(id),
        ("warm_tts", Value::Bool(on)) => if *on {
            l.t("On", "Açık")
        } else {
            l.t("Off", "Kapalı")
        }
        .into(),
        ("speed", v) => format!("{}×", v),
        ("voice", Value::String(s)) if s == "bm_george:70,bm_lewis:30" => {
            "George 70% / Lewis 30%".into()
        }
        ("voice", Value::String(s)) if s == "bm_george" => "George".into(),
        ("voice", Value::String(s)) if s == "bm_lewis" => "Lewis".into(),
        (_, Value::String(s)) => s.clone(),
        _ => value.to_string(),
    }
}
fn field_text(key: &str, l: Locale) -> &str {
    match key {
        "fallback_tts" => l.t("Fallback voice", "Yedek ses"),
        "voice" => l.t("Voice", "Ses"),
        "lang" => l.t("Model language", "Model dili"),
        "speed" => l.t("Speed", "Hız"),
        "warm_tts" => l.t("Keep engine warm", "Motoru hazır tut"),
        "warm_tts_text" => l.t("Warm-up phrase", "Hazırlık cümlesi"),
        "system_voice" => l.t("Installed voice", "Kurulu ses"),
        _ => l.t("Rate (−10 to +10)", "Hız (−10 - +10)"),
    }
}
pub struct Sheet {
    pub window: nwg::Window,
    l: Locale,
    section: Picker,
    rows: Vec<(nwg::Label, Picker)>,
    info: nwg::Label,
    notice: nwg::Label,
    action: nwg::Button,
    refresh: nwg::Button,
    close: nwg::Button,
    data: RefCell<Option<Inventory>>,
    draft: RefCell<Value>,
    busy: Cell<bool>,
    _labels: Vec<nwg::Label>,
    _fonts: Vec<nwg::Font>,
    handlers: Vec<nwg::RawEventHandler>,
}
impl Drop for Sheet {
    fn drop(&mut self) {
        for h in self.handlers.drain(..) {
            let _ = nwg::unbind_raw_event_handler(&h);
        }
    }
}
impl Sheet {
    pub fn new(parent: &nwg::Window, l: Locale) -> Result<Self, nwg::NwgError> {
        let mut window = nwg::Window::default();
        nwg::Window::builder()
            .title(l.t(
                "Jarvis Line · Voice options",
                "Jarvis Line · Ses seçenekleri",
            ))
            .parent(Some(parent))
            .flags(nwg::WindowFlags::WINDOW)
            .size((compact(680), compact(615)))
            .center(true)
            .build(&mut window)?;
        let w = &window;
        let font = view::font("Segoe UI", 18, 400)?;
        let title = view::font("Segoe UI", 26, 600)?;
        let mut palette = Palette {
            page: Rc::new(Cell::new(Page::Voice)),
            labels: HashMap::new(),
            buttons: HashMap::new(),
            glyph_font: title.handle,
        };
        let mut label = |s: &str, r, f: &nwg::Font, color| {
            let item = view::label(w, s, r, f)?;
            palette
                .labels
                .insert(item.handle.hwnd().unwrap(), (color, BG));
            Ok::<_, nwg::NwgError>(item)
        };
        let labels = vec![
            label(
                l.t("Voice options", "Ses seçenekleri"),
                [26, 18, 610, 45],
                &title,
                GOLD,
            )?,
            label(l.t("Section", "Bölüm"), [28, 81, 190, 34], &font, TEXT)?,
        ];
        let picker = |y| {
            let mut c = Picker::default();
            Picker::builder()
                .parent(w)
                .position((compact(246), compact(y)))
                .size((compact(385), compact(240)))
                .font(Some(&font))
                .build(&mut c)?;
            Ok::<_, nwg::NwgError>(c)
        };
        let section = picker(77)?;
        choices(
            &section,
            [
                ("fallback", l.t("Playback fallback", "Yedek ses")),
                ("kokoro", "Kokoro"),
                ("system", l.t("Windows voice", "Windows sesi")),
                ("downloads", l.t("Downloaded voices", "İndirilen sesler")),
            ]
            .into_iter()
            .map(|(id, name)| Choice {
                id: id.into(),
                label: name.into(),
            })
            .collect(),
            "fallback",
        );
        let mut handlers = vec![theme::style_picker(&section)?];
        let mut rows = Vec::new();
        for i in 0..KOKORO.len() as i32 {
            let y = 143 + i * 52;
            let c = picker(y)?;
            handlers.push(theme::style_picker(&c)?);
            rows.push((label("", [28, y + 4, 212, 36], &font, TEXT)?, c));
        }
        let info = label("", [28, 398, 603, 66], &font, MUTED)?;
        let notice = label("", [28, 469, 603, 55], &font, TEXT)?;
        let mut button = |name: &str, rect, kind| {
            let b = view::button(w, name, rect, &font)?;
            palette.buttons.insert(b.handle.hwnd().unwrap(), kind);
            Ok::<_, nwg::NwgError>(b)
        };
        let refresh = button(
            l.t("Reload", "Yenile"),
            [28, 529, 126, 42],
            ButtonKind::Action,
        )?;
        let close = button(
            l.t("Close", "Kapat"),
            [320, 529, 117, 42],
            ButtonKind::Action,
        )?;
        let action = button(
            l.t("Save options", "Seçenekleri kaydet"),
            [451, 529, 180, 42],
            ButtonKind::Primary,
        )?;
        handlers.push(theme::bind_assistant(w, palette)?);
        Ok(Self {
            window,
            l,
            section,
            rows,
            info,
            notice,
            action,
            refresh,
            close,
            data: RefCell::new(None),
            draft: RefCell::new(Value::Null),
            busy: Cell::new(false),
            _fonts: vec![font, title],
            _labels: labels,
            handlers,
        })
    }
    fn section(&self) -> String {
        selection(&self.section).unwrap_or_default()
    }
    fn changes(&self, data: &Inventory) -> Value {
        let draft = self.draft.borrow();
        let mut out = json!({});
        for (k, v) in data.values.as_object().unwrap() {
            if draft[k] != *v {
                out[k] = draft[k].clone();
            }
        }
        out
    }
    fn render(&self) {
        let section = self.section();
        let data = self.data.borrow();
        let busy = self.busy.get();
        for (name, pick) in &self.rows {
            name.set_visible(false);
            pick.set_visible(false);
        }
        self.section.set_enabled(!busy && data.is_some());
        self.close.set_enabled(!busy);
        self.refresh.set_enabled(!busy);
        self.action.set_enabled(false);
        self.action
            .set_text(self.l.t("Save options", "Seçenekleri kaydet"));
        self.info.set_text("");
        let Some(data) = data.as_ref() else {
            return;
        };
        let dirty = self.draft.borrow().ne(&data.values);
        let l = self.l;
        if section == "downloads" {
            let (name, pick) = &self.rows[0];
            self.info.set_position(compact(28), compact(205));
            pick.set_enabled(!busy);
            name.set_text(l.t("Model", "Model"));
            name.set_visible(true);
            pick.set_visible(true);
            let selected = selection(pick).filter(|s| data.models.iter().any(|m| &m.id == s));
            choices(
                pick,
                data.models
                    .iter()
                    .map(|m| Choice {
                        id: m.id.clone(),
                        label: m.label.clone(),
                    })
                    .collect(),
                selected.as_deref().unwrap_or("piper"),
            );
            if let Some(model) = data
                .models
                .iter()
                .find(|m| Some(&m.id) == selection(pick).as_ref())
            {
                self.info
                    .set_text(&format!("{}\r\n{}", model.detail, model.path));
                self.action.set_text(if model.installed {
                    l.t("Remove download…", "İndirileni kaldır…")
                } else {
                    l.t("Download…", "İndir…")
                });
                self.action
                    .set_enabled(!busy && !dirty && (model.installable || model.removable));
            }
        } else {
            self.info.set_position(
                compact(28),
                compact(139 + fields(&section).len() as i32 * 52),
            );
            for (&key, (name, pick)) in fields(&section).iter().zip(&self.rows) {
                let draft = self.draft.borrow();
                let value = &draft[key];
                let mut opts = data.options[key].as_array().cloned().unwrap_or_default();
                if !opts.contains(value) {
                    opts.push(value.clone());
                }
                name.set_text(field_text(key, l));
                name.set_visible(true);
                pick.set_visible(true);
                choices(
                    pick,
                    opts.iter()
                        .map(|v| Choice {
                            id: v.to_string(),
                            label: value_text(v, key, l),
                        })
                        .collect(),
                    &value.to_string(),
                );
                pick.set_enabled(!busy && (key != "warm_tts_text" || draft["warm_tts"] == true));
            }
            self.info.set_text(match section.as_str() {
                "fallback" => l.t(
                    "Used once when the primary voice fails before playback starts.",
                    "Birincil ses oynatma öncesinde başarısız olursa bir kez kullanılır.",
                ),
                "system" => data.voice_list_error.as_deref().unwrap_or(""),
                "kokoro" => l.t(
                    "The warm-up phrase prepares the model silently.",
                    "Hazırlık cümlesi modeli sessizce hazırlar.",
                ),
                _ => "",
            });
            self.action.set_enabled(!busy && dirty);
        }
        self.refresh.set_enabled(!busy && !dirty);
    }
    pub fn open(&self) {
        self.data.replace(None);
        self.window.set_visible(true);
        self.window.set_focus();
        self.start();
    }
    pub fn start(&self) {
        self.busy.set(true);
        self.notice.set_text(self.l.t("Working…", "İşlem sürüyor…"));
        self.render();
    }
    pub fn finished(&self, result: &Result<Option<String>, String>) {
        self.busy.set(false);
        match result.as_ref().map_err(String::clone).and_then(|s| {
            serde_json::from_str::<Inventory>(s.as_deref().unwrap_or("")).map_err(|e| e.to_string())
        }) {
            Ok(data) => {
                self.draft.replace(data.values.clone());
                self.data.replace(Some(data));
                self.notice.set_text("");
            }
            Err(e) => {
                self.notice.set_text(self.l.t(
                    "Operation failed. Review the details and retry.",
                    "İşlem başarısız. Ayrıntıyı kontrol edip yeniden dene.",
                ));
                nwg::modal_error_message(&self.window, "Jarvis Line", &e);
            }
        }
        self.render();
    }
    pub fn event(
        &self,
        evt: nwg::Event,
        event: nwg::EventData,
        h: nwg::ControlHandle,
    ) -> Option<Operation> {
        use nwg::Event::*;
        if evt == OnWindowClose && h == self.window {
            if let nwg::EventData::OnWindowClose(d) = event {
                d.close(false);
            }
            if !self.busy.get() {
                self.window.set_visible(false);
            }
            return None;
        }
        if self.busy.get() {
            return None;
        }
        if evt == OnButtonClick && h == self.close {
            self.window.set_visible(false);
            return None;
        }
        if evt == OnButtonClick && h == self.refresh {
            return Some(Operation::Read);
        }
        if evt == OnComboxBoxSelection && h == self.section {
            self.render();
            return None;
        }
        let section = self.section();
        if evt == OnComboxBoxSelection {
            if let Some(index) = self.rows.iter().position(|(_, p)| p.handle == h) {
                if let Some(&key) = fields(&section).get(index) {
                    self.draft.borrow_mut()[key] =
                        serde_json::from_str(&selection(&self.rows[index].1)?).ok()?;
                }
                self.render();
            }
        }
        if evt != OnButtonClick || h != self.action {
            return None;
        }
        let data = self.data.borrow();
        let data = data.as_ref()?;
        if section != "downloads" {
            return Some(Operation::Save(
                json!({"tts":data.tts,"before":data.values,"changes":self.changes(data)}),
            ));
        }
        let id = selection(&self.rows[0].1)?;
        let model = data.models.iter().find(|m| m.id == id)?;
        if !model.installed {
            if !model.installable {
                return None;
            }
            return crate::setup::confirm_download(&self.window, &id, self.l)
                .then_some(Operation::Download(id));
        }
        if !model.removable {
            return None;
        }
        let question = format!(
            "{} {}?\n\n{}",
            self.l.t(
                "Remove the managed download for",
                "Şu yönetilen model kaldırılsın mı"
            ),
            model.label,
            model.path
        );
        let answer = nwg::modal_message(
            &self.window,
            &nwg::MessageParams {
                title: "Jarvis Line",
                content: &question,
                buttons: nwg::MessageButtons::YesNo,
                icons: nwg::MessageIcons::Question,
            },
        );
        (answer == nwg::MessageChoice::Yes).then_some(Operation::Remove(id))
    }
}
