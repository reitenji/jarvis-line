use native_windows_gui as nwg;
use nwg::{Button, ComboBox, Font, Label, NwgError, Window};
use std::fmt;

#[derive(Copy, Clone)]
pub struct Locale(bool);
impl Locale {
    pub fn system(preference: Option<&str>) -> Self {
        match preference {
            Some("en") => return Self(false),
            Some("tr") => return Self(true),
            _ => {}
        }
        #[link(name = "kernel32")]
        extern "system" {
            fn GetUserDefaultUILanguage() -> u16;
            fn GetUserDefaultLangID() -> u16;
        }
        // LANG_TURKISH is the primary language ID 0x1f.
        unsafe {
            Self(
                [GetUserDefaultUILanguage(), GetUserDefaultLangID()]
                    .iter()
                    .any(|id| id & 0x3ff == 0x1f),
            )
        }
    }
    pub fn t<'a>(self, en: &'a str, tr: &'a str) -> &'a str {
        if self.0 {
            tr
        } else {
            en
        }
    }
    pub fn label(self, value: &str) -> String {
        match value {
            "Turkish" => self.t("Turkish", "Türkçe"),
            "English" => self.t("English", "İngilizce"),
            "French" => self.t("French", "Fransızca"),
            "Italian" => self.t("Italian", "İtalyanca"),
            "Japanese" => self.t("Japanese", "Japonca"),
            "Chinese" => self.t("Chinese", "Çince"),
            "system" => self.t("Windows voice", "Windows sesi"),
            "command" => self.t("Custom voice", "Özel ses"),
            "piper" => "Piper",
            "kokoro" => "Kokoro",
            "final_only" => self.t("Completions only", "Yalnızca tamamlandığında"),
            "commentary_and_final" => self.t("Progress and completions", "İlerleme ve tamamlanma"),
            "off" => self.t("Off", "Kapalı"),
            other => other,
        }
        .to_owned()
    }
}

#[derive(Default)]
pub struct Choice {
    pub id: String,
    pub label: String,
}
impl fmt::Display for Choice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.label)
    }
}
pub type Picker = ComboBox<Choice>;
pub fn selection(p: &Picker) -> Option<String> {
    p.collection().get(p.selection()?).map(|c| c.id.clone())
}
pub fn choices(p: &Picker, rows: Vec<Choice>, id: &str) {
    let selected = rows.iter().position(|row| row.id == id);
    p.set_collection(rows);
    p.set_selection(selected);
}

use crate::runtime::Snapshot;
use crate::theme::{
    self, ButtonKind, Page, Palette, BADGE, BG, CARD, CYAN, GOLD, HEADER, MUTED, TEXT,
};
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

pub struct View {
    pub window: Window,
    pub notice: nwg::Notice,
    pub language: Picker,
    pub voice: Picker,
    pub mode: Picker,
    pub attention: nwg::CheckBox,
    pub runtime: Button,
    pub hook: Button,
    pub copy: Button,
    pub save: Button,
    pub test: Button,
    pub refresh: Button,
    minimize: Button,
    zoom: Button,
    close: Button,
    pub status: Label,
    pub connected: Label,
    pub message: Label,
    current_voice: Label,
    current_mode: Label,
    watcher: Label,
    worker: Label,
    queue: Label,
    title: Label,
    title_icon: Label,
    page: Rc<Cell<Page>>,
    nav: Vec<(Page, Button)>,
    locale: Locale,
    labels: Vec<(Option<Page>, Label)>,
    _fonts: Vec<Font>,
    _icon: nwg::Icon,
    handlers: Vec<nwg::RawEventHandler>,
}

impl Drop for View {
    fn drop(&mut self) {
        crate::window::remove_icon(self.window.handle.hwnd().unwrap());
        for handler in self.handlers.drain(..) {
            let _ = nwg::unbind_raw_event_handler(&handler);
        }
    }
}
fn font(family: &str, size: u32, weight: u32) -> Result<Font, NwgError> {
    let mut f = Font::default();
    Font::builder()
        .family(family)
        .size_absolute(theme::compact(size as i32) as u32)
        .weight(weight)
        .build(&mut f)?;
    Ok(f)
}
fn label(w: &Window, value: &str, r: [i32; 4], font: &Font) -> Result<Label, NwgError> {
    let [x, y, width, height] = r.map(theme::compact);
    let mut control = Label::default();
    nwg::Label::builder()
        .parent(w)
        .position((x, y))
        .size((width, height))
        .font(Some(font))
        .text(value)
        .v_align(nwg::VTextAlign::Top)
        .build(&mut control)?;
    Ok(control)
}
fn button(w: &Window, value: &str, r: [i32; 4], font: &Font) -> Result<Button, NwgError> {
    let [x, y, width, height] = r.map(theme::compact);
    let mut control = Button::default();
    Button::builder()
        .parent(w)
        .text(value)
        .font(Some(font))
        .position((x, y))
        .size((width, height))
        .build(&mut control)?;
    theme::owner_draw(&control);
    Ok(control)
}
fn picker(w: &Window, y: i32) -> Result<Picker, NwgError> {
    let mut control = Picker::default();
    Picker::builder()
        .parent(w)
        .position((theme::compact(502), theme::compact(y)))
        .size((theme::compact(370), theme::compact(205)))
        .build(&mut control)?;
    Ok(control)
}
const PAGES: [(Page, &str, &str, char); 4] = [
    (Page::General, "General", "Genel", '\u{e713}'),
    (Page::Speech, "Speech", "Bildirimler", '\u{e8bd}'),
    (Page::Voice, "Voice", "Ses", '\u{e720}'),
    (Page::Codex, "Codex", "Codex", '\u{e943}'),
];

impl View {
    pub fn new(l: Locale) -> Result<Self, NwgError> {
        Font::set_global_default(Some(font("Segoe UI", 20, 400)?));
        let body = font("Segoe UI", 19, 400)?;
        let strong = font("Segoe UI", 20, 600)?;
        let heading = font("Segoe UI", 28, 650)?;
        let page_title = font("Segoe UI", 32, 650)?;
        let detail = font("Segoe UI", 17, 400)?;
        let icons = font("Segoe MDL2 Assets", 21, 400)?;
        let page = Rc::new(Cell::new(Page::General));
        let resources = nwg::EmbedResource::load(None)?;
        let icon = resources
            .icon(1, Some((48, 48)))
            .ok_or_else(|| NwgError::resource_create("App icon missing"))?;
        let mut window = Window::default();
        Window::builder()
            .title("Jarvis Line")
            .size((theme::compact(920), theme::compact(586)))
            .center(true)
            .icon(Some(&icon))
            .flags(
                nwg::WindowFlags::POPUP
                    | nwg::WindowFlags::SYS_MENU
                    | nwg::WindowFlags::MINIMIZE_BOX
                    | nwg::WindowFlags::MAXIMIZE_BOX,
            )
            .build(&mut window)?;
        let w = &window;
        let mut palette = Palette {
            page: Rc::clone(&page),
            labels: HashMap::new(),
            buttons: HashMap::new(),
            glyph_font: icons.handle,
        };
        let mut labels = Vec::new();
        let mut new_label = |s: &str, r: [i32; 4], f: &Font, fg, bg| -> Result<Label, NwgError> {
            let item = label(w, s, r, f)?;
            palette.labels.insert(item.handle.hwnd().unwrap(), (fg, bg));
            Ok(item)
        };
        let mut add =
            |pg: Option<Page>, s: &str, r: [i32; 4], f: &Font, fg, bg| -> Result<(), NwgError> {
                labels.push((pg, new_label(s, r, f, fg, bg)?));
                Ok(())
            };
        add(
            None,
            "Jarvis Line",
            [98, 12, 340, 38],
            &heading,
            TEXT,
            HEADER,
        )?;
        add(
            None,
            l.t("Windows desktop", "Windows masaüstü"),
            [99, 52, 375, 25],
            &detail,
            MUTED,
            HEADER,
        )?;
        let g = Some(Page::General);
        let sp = Some(Page::Speech);
        let vo = Some(Page::Voice);
        let co = Some(Page::Codex);
        add(
            g,
            l.t("Watcher", "Oturum takibi"),
            [262, 312, 150, 29],
            &body,
            MUTED,
            CARD,
        )?;
        add(
            g,
            l.t("Audio worker", "Ses işleyicisi"),
            [262, 357, 163, 29],
            &body,
            MUTED,
            CARD,
        )?;
        add(
            g,
            l.t("Queue", "Kuyruk"),
            [262, 402, 155, 29],
            &body,
            MUTED,
            CARD,
        )?;
        add(
            sp,
            l.t("Notifications", "Bildirimler"),
            [236, 173, 450, 30],
            &strong,
            GOLD,
            BG,
        )?;
        add(
            sp,
            l.t("Speak updates", "Bildirimleri seslendir"),
            [236, 228, 256, 35],
            &strong,
            TEXT,
            BG,
        )?;
        add(
            sp,
            l.t("Attention alerts", "Dikkat uyarıları"),
            [236, 306, 252, 33],
            &strong,
            TEXT,
            BG,
        )?;
        add(
            sp,
            l.t(
                "Speak questions and permission requests.",
                "Soruları ve izin isteklerini seslendir.",
            ),
            [236, 348, 633, 28],
            &body,
            MUTED,
            BG,
        )?;
        add(
            vo,
            l.t("Engine", "Ses motoru"),
            [236, 173, 400, 30],
            &strong,
            GOLD,
            BG,
        )?;
        add(
            vo,
            l.t("Backend", "Ses motoru"),
            [236, 228, 252, 36],
            &strong,
            TEXT,
            BG,
        )?;
        add(
            vo,
            l.t("Spoken language", "Bildirim dili"),
            [236, 298, 252, 36],
            &strong,
            TEXT,
            BG,
        )?;
        add(
            vo,
            l.t("Preview", "Ön dinleme"),
            [236, 376, 292, 32],
            &strong,
            GOLD,
            BG,
        )?;
        add(
            vo,
            l.t("Voice test", "Ses denemesi"),
            [236, 433, 292, 36],
            &strong,
            TEXT,
            BG,
        )?;
        add(
            co,
            l.t("Integration", "Bağlantı"),
            [236, 173, 350, 30],
            &strong,
            GOLD,
            BG,
        )?;
        add(
            co,
            l.t(
                "Open /hooks in Codex to review and trust the two Jarvis hooks.",
                "İki Jarvis kancasını inceleyip onaylamak için Codex’te /hooks aç.",
            ),
            [236, 266, 640, 36],
            &body,
            MUTED,
            BG,
        )?;
        add(co, "AGENTS.md", [236, 338, 240, 32], &strong, TEXT, BG)?;
        add(
            co,
            l.t(
                "Paste the instructions into AGENTS.md and open a new Codex session.",
                "Talimatı AGENTS.md dosyana ekle ve yeni bir Codex oturumu aç.",
            ),
            [236, 425, 640, 65],
            &body,
            MUTED,
            BG,
        )?;
        let title = new_label("", [280, 110, 575, 53], &page_title, TEXT, BG)?;
        let title_icon = new_label("", [238, 122, 35, 32], &icons, CYAN, BG)?;
        let status = new_label("…", [503, 33, 149, 25], &detail, MUTED, BADGE)?;
        let message = new_label("", [24, 527, 665, 54], &detail, MUTED, BG)?;
        let current_voice = new_label("…", [262, 190, 385, 42], &heading, TEXT, CARD)?;
        let current_mode = new_label("", [262, 237, 411, 30], &body, MUTED, CARD)?;
        let watcher = new_label("…", [437, 312, 205, 31], &strong, TEXT, CARD)?;
        let worker = new_label("…", [437, 357, 205, 31], &strong, TEXT, CARD)?;
        let queue = new_label("…", [437, 402, 205, 31], &strong, TEXT, CARD)?;
        let connected = new_label("…", [236, 225, 337, 36], &strong, TEXT, BG)?;
        let mut make_button = |s: &str, r: [i32; 4], kind| -> Result<Button, NwgError> {
            let item = button(w, s, r, &strong)?;
            palette.buttons.insert(item.handle.hwnd().unwrap(), kind);
            Ok(item)
        };
        let mut nav = Vec::new();
        for (i, (pg, en, tr, glyph)) in PAGES.iter().enumerate() {
            nav.push((
                *pg,
                make_button(
                    l.t(en, tr),
                    [11, 114 + (i as i32) * 55, 181, 46],
                    ButtonKind::Nav(*pg, *glyph),
                )?,
            ));
        }
        let refresh = make_button(
            l.t("Refresh", "Yenile"),
            [665, 22, 100, 44],
            ButtonKind::Header,
        )?;
        let minimize = make_button(
            l.t("Minimize to tray", "Bildirim alanına küçült"),
            [821, 22, 28, 44],
            ButtonKind::Light(0xffbd44, '−'),
        )?;
        let zoom = make_button(
            l.t("Maximize or restore", "Büyüt veya geri al"),
            [849, 22, 28, 44],
            ButtonKind::Light(0x29c940, '+'),
        )?;
        let close = make_button(
            l.t("Close to tray", "Pencereyi tepsiye kapat"),
            [877, 22, 28, 44],
            ButtonKind::Light(0xff605c, '×'),
        )?;
        let runtime = make_button(
            l.t("Start listening", "Takibi başlat"),
            [659, 349, 201, 45],
            ButtonKind::Action,
        )?;
        let hook = make_button(
            l.t("Connect Codex", "Codex’i bağla"),
            [635, 217, 237, 46],
            ButtonKind::Action,
        )?;
        let copy = make_button(
            l.t("Copy instructions", "Talimatı kopyala"),
            [635, 328, 237, 46],
            ButtonKind::Action,
        )?;
        let save = make_button(
            l.t("Save settings", "Ayarları kaydet"),
            [693, 523, 192, 45],
            ButtonKind::Primary,
        )?;
        let test = make_button(
            l.t("Test voice", "Sesi dene"),
            [682, 203, 178, 45],
            ButtonKind::Primary,
        )?;
        let language = picker(w, 295)?;
        let voice = picker(w, 225)?;
        let mode = picker(w, 225)?;
        let mut attention = nwg::CheckBox::default();
        nwg::CheckBox::builder()
            .parent(w)
            .position((theme::compact(502), theme::compact(302)))
            .size((theme::compact(287), theme::compact(38)))
            .text(l.t("Enable alerts", "Uyarıları aç"))
            .build(&mut attention)?;
        palette
            .labels
            .insert(attention.handle.hwnd().unwrap(), (TEXT, BG));
        let mut notice = nwg::Notice::default();
        nwg::Notice::builder().parent(w).build(&mut notice)?;
        let handlers = vec![
            crate::window::bind(
                w,
                icon.handle as _,
                test.handle.hwnd().unwrap(),
                runtime.handle.hwnd().unwrap(),
                l,
                [&refresh, &minimize, &zoom, &close].map(|b| b.handle.hwnd().unwrap()),
                Rc::clone(&page),
            )?,
            theme::bind(w, palette)?,
            theme::light_hover(&minimize)?,
            theme::light_hover(&zoom)?,
            theme::light_hover(&close)?,
            theme::style_picker(&language)?,
            theme::style_picker(&voice)?,
            theme::style_picker(&mode)?,
        ];
        let ui = Self {
            window,
            notice,
            language,
            voice,
            mode,
            attention,
            runtime,
            hook,
            copy,
            save,
            test,
            refresh,
            minimize,
            zoom,
            close,
            status,
            connected,
            message,
            current_voice,
            current_mode,
            watcher,
            worker,
            queue,
            title,
            title_icon,
            page,
            nav,
            locale: l,
            labels,
            _fonts: vec![body, strong, heading, page_title, detail, icons],
            _icon: icon,
            handlers,
        };
        ui.show(Page::General);
        Ok(ui)
    }
    pub fn window_action(&self, h: nwg::ControlHandle) -> bool {
        use winapi::um::winuser::*;
        let hwnd = self.window.handle.hwnd().unwrap();
        unsafe {
            let cmd = if h == self.minimize {
                SC_MINIMIZE
            } else if h == self.zoom {
                if IsZoomed(hwnd) != 0 {
                    SC_RESTORE
                } else {
                    SC_MAXIMIZE
                }
            } else if h == self.close {
                SC_CLOSE
            } else {
                return false;
            };
            PostMessageW(hwnd, WM_SYSCOMMAND, cmd, 0);
        }
        true
    }
    pub fn navigate(&self, h: nwg::ControlHandle) -> bool {
        if let Some((page, _)) = self.nav.iter().find(|(_, b)| b.handle == h) {
            self.show(*page);
            true
        } else {
            false
        }
    }
    fn show(&self, page: Page) {
        self.page.set(page);
        let (_, en, tr, glyph) = PAGES.iter().find(|(p, ..)| *p == page).unwrap();
        self.title.set_text(self.locale.t(en, tr));
        self.title_icon.set_text(&glyph.to_string());
        for (pg, item) in &self.labels {
            item.set_visible(pg.is_none() || *pg == Some(page));
        }
        let general = page == Page::General;
        let voice = page == Page::Voice;
        let speech = page == Page::Speech;
        let codex = page == Page::Codex;
        for label in [
            &self.current_voice,
            &self.current_mode,
            &self.watcher,
            &self.worker,
            &self.queue,
        ] {
            label.set_visible(general);
        }
        self.runtime.set_visible(general);
        self.hook.set_visible(codex);
        self.copy.set_visible(codex);
        self.connected.set_visible(codex);
        self.language.set_visible(voice);
        self.voice.set_visible(voice);
        self.mode.set_visible(speech);
        self.attention.set_visible(speech);
        self.save.set_visible(voice || speech);
        self.test.set_visible(general || voice);
        crate::window::layout(&self.window);
        theme::repaint(&self.window);
    }
    pub fn update_overview(&self, s: &Snapshot, l: Locale) {
        if s.inspect.config_exists {
            self.current_voice
                .set_text(&l.label(&s.inspect.current.tts));
            self.current_mode.set_text(&format!(
                "{}  ·  {}",
                l.label(&s.inspect.current.line_language),
                l.label(&s.inspect.current.speak_mode)
            ));
        } else {
            self.current_voice
                .set_text(l.t("Set up your voice", "Sesini ayarla"));
            self.current_mode.set_text(l.t(
                "Choose a backend in Voice.",
                "Ses sekmesinden bir motor seç.",
            ));
        }
        let stopped = l.t("Stopped", "Kapalı");
        let running = l.t("Running", "Çalışıyor");
        self.watcher.set_text(if s.status.watcher.ok {
            running
        } else {
            stopped
        });
        self.worker.set_text(if s.status.audio_worker.running {
            running
        } else if s.status.audio_worker.idle_ok {
            l.t("Idle", "Beklemede")
        } else {
            stopped
        });
        self.queue.set_text(&s.status.queue_jobs.to_string());
    }
}
