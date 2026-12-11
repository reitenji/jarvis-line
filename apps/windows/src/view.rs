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
use crate::theme::{self, ButtonKind, Page, Palette, BG, CYAN, GOLD, HEADER, MUTED, TEXT};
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
    pub chime: nwg::CheckBox,
    pub volume: nwg::TrackBar,
    pub revert: Button,
    pub releases: Button,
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
    volume_value: Label,
    piper_status: Label,
    kokoro_status: Label,
    delivery: Label,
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
        .position((theme::compact(558), theme::compact(y)))
        .size((theme::compact(304), theme::compact(260)))
        .build(&mut control)?;
    Ok(control)
}
fn toggle(w: &Window, y: i32, name: &str) -> Result<nwg::CheckBox, NwgError> {
    let mut toggle = nwg::CheckBox::default();
    nwg::CheckBox::builder()
        .parent(w)
        .position((theme::compact(819), theme::compact(y)))
        .size((theme::compact(44), theme::compact(32)))
        .text(name)
        .build(&mut toggle)?;
    Ok(toggle)
}
fn bundled_cli_version() -> &'static str {
    include_str!("../../../native/Cargo.toml")
        .lines()
        .find_map(|line| line.trim().strip_prefix("version = \"")?.strip_suffix('"'))
        .unwrap_or("—")
}
const PAGES: [(Page, &str, &str, char); 6] = [
    (Page::General, "General", "Genel", '\u{e713}'),
    (Page::Speech, "Speech", "Bildirimler", '\u{e8bd}'),
    (Page::Voice, "Voice", "Ses", '\u{e720}'),
    (Page::Updates, "Updates", "Güncellemeler", '\u{e895}'),
    (
        Page::Reliability,
        "Reliability",
        "Sistem durumu",
        '\u{e9d9}',
    ),
    (Page::Advanced, "Advanced", "Gelişmiş", '\u{e9e9}'),
];

impl View {
    pub fn new(l: Locale) -> Result<Self, NwgError> {
        Font::set_global_default(Some(font("Segoe UI", 17, 400)?));
        let body = font("Segoe UI", 17, 400)?;
        let strong = font("Segoe UI", 18, 600)?;
        let heading = font("Segoe UI", 23, 650)?;
        let page_title = font("Segoe UI", 29, 650)?;
        let detail = font("Segoe UI", 16, 400)?;
        let mono = font("Consolas", 15, 400)?;
        let icons = font("Segoe MDL2 Assets", 21, 400)?;
        let page = Rc::new(Cell::new(Page::General));
        let resources = nwg::EmbedResource::load(None)?;
        let icon = resources
            .icon(1, Some((48, 48)))
            .ok_or_else(|| NwgError::resource_create("App icon missing"))?;
        let mut window = Window::default();
        Window::builder()
            .title("Jarvis Line")
            .size((
                theme::compact(theme::WINDOW_WIDTH),
                theme::compact(theme::WINDOW_HEIGHT),
            ))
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
        let app_version = env!("CARGO_PKG_VERSION");
        let cli_version = bundled_cli_version();
        add(
            None,
            "Jarvis Line",
            [80, 9, 330, 30],
            &heading,
            TEXT,
            HEADER,
        )?;
        add(
            None,
            &format!("App v{app_version}   ·   jarvis-line {cli_version}"),
            [81, 41, 365, 23],
            &mono,
            MUTED,
            HEADER,
        )?;

        let g = Some(Page::General);
        let sp = Some(Page::Speech);
        let vo = Some(Page::Voice);
        let up = Some(Page::Updates);
        let rel = Some(Page::Reliability);
        let adv = Some(Page::Advanced);
        add(
            g,
            l.t("Speech", "Konuşma"),
            [254, 161, 540, 26],
            &strong,
            GOLD,
            BG,
        )?;
        add(
            g,
            l.t("Voice", "Ses"),
            [254, 211, 147, 31],
            &strong,
            TEXT,
            BG,
        )?;
        add(
            g,
            l.t("Notifications", "Bildirimler"),
            [254, 267, 160, 30],
            &strong,
            TEXT,
            BG,
        )?;
        add(
            g,
            l.t("Runtime", "Oturum takibi"),
            [254, 342, 540, 28],
            &strong,
            GOLD,
            BG,
        )?;
        add(
            g,
            l.t("Session watcher", "Oturum izleyicisi"),
            [254, 397, 266, 31],
            &strong,
            TEXT,
            BG,
        )?;

        add(
            sp,
            l.t("Notifications", "Bildirimler"),
            [254, 161, 540, 26],
            &strong,
            GOLD,
            BG,
        )?;
        add(
            sp,
            l.t("Speak updates", "Bildirimleri seslendir"),
            [254, 211, 291, 31],
            &strong,
            TEXT,
            BG,
        )?;
        add(
            sp,
            l.t("Attention alerts", "Dikkat uyarıları"),
            [254, 268, 465, 30],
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
            [254, 300, 600, 26],
            &body,
            MUTED,
            BG,
        )?;
        add(
            sp,
            l.t("Completion sound", "Tamamlanma sesi"),
            [254, 380, 540, 30],
            &strong,
            GOLD,
            BG,
        )?;
        add(
            sp,
            l.t("Final chime", "Bitiş sesi"),
            [254, 432, 460, 30],
            &strong,
            TEXT,
            BG,
        )?;

        add(
            vo,
            l.t("Engine", "Ses motoru"),
            [254, 161, 540, 26],
            &strong,
            GOLD,
            BG,
        )?;
        add(
            vo,
            l.t("Backend", "Ses motoru"),
            [254, 211, 278, 30],
            &strong,
            TEXT,
            BG,
        )?;
        add(
            vo,
            l.t("Spoken language", "Bildirim dili"),
            [254, 256, 278, 30],
            &strong,
            TEXT,
            BG,
        )?;
        add(
            vo,
            l.t("Volume", "Ses düzeyi"),
            [254, 308, 278, 30],
            &strong,
            TEXT,
            BG,
        )?;
        add(
            vo,
            l.t("Downloaded voices", "İndirilen sesler"),
            [254, 380, 540, 28],
            &strong,
            GOLD,
            BG,
        )?;
        add(vo, "Piper", [254, 432, 278, 30], &strong, TEXT, BG)?;
        add(vo, "Kokoro", [254, 485, 278, 30], &strong, TEXT, BG)?;
        add(
            vo,
            l.t("Preview", "Ön dinleme"),
            [254, 585, 540, 28],
            &strong,
            GOLD,
            BG,
        )?;
        add(
            vo,
            l.t("Voice test", "Ses denemesi"),
            [254, 637, 278, 33],
            &strong,
            TEXT,
            BG,
        )?;

        add(
            up,
            l.t("Installed versions", "Kurulu sürümler"),
            [254, 161, 540, 26],
            &strong,
            GOLD,
            BG,
        )?;
        add(
            up,
            l.t("Application", "Uygulama"),
            [254, 211, 275, 30],
            &strong,
            TEXT,
            BG,
        )?;
        add(up, app_version, [650, 211, 175, 30], &mono, MUTED, BG)?;
        add(
            up,
            "jarvis-line CLI",
            [254, 267, 275, 30],
            &strong,
            TEXT,
            BG,
        )?;
        add(up, cli_version, [650, 267, 175, 30], &mono, MUTED, BG)?;
        add(
            up,
            l.t("Releases", "Sürümler"),
            [254, 342, 540, 27],
            &strong,
            GOLD,
            BG,
        )?;
        add(
            up,
            l.t("Release notes", "Sürüm notları"),
            [254, 397, 260, 31],
            &strong,
            TEXT,
            BG,
        )?;

        add(
            rel,
            l.t("Runtime", "Oturum takibi"),
            [254, 161, 540, 26],
            &strong,
            GOLD,
            BG,
        )?;
        add(
            rel,
            l.t("Watcher", "Oturum izleyicisi"),
            [254, 211, 337, 30],
            &strong,
            TEXT,
            BG,
        )?;
        add(
            rel,
            l.t("Audio worker", "Ses işleyicisi"),
            [254, 262, 337, 30],
            &strong,
            TEXT,
            BG,
        )?;
        add(
            rel,
            l.t("Queue", "Kuyruk"),
            [254, 313, 337, 30],
            &strong,
            TEXT,
            BG,
        )?;
        add(
            rel,
            l.t("Delivery", "Seslendirme"),
            [254, 380, 540, 28],
            &strong,
            GOLD,
            BG,
        )?;
        add(
            rel,
            l.t("Last delivery", "Son seslendirme"),
            [254, 432, 175, 30],
            &strong,
            TEXT,
            BG,
        )?;

        add(
            adv,
            l.t("Codex integration", "Codex bağlantısı"),
            [254, 161, 540, 26],
            &strong,
            GOLD,
            BG,
        )?;
        add(
            adv,
            l.t(
                "Open /hooks in Codex to review and trust the two Jarvis hooks.",
                "İki Jarvis kancasını inceleyip onaylamak için Codex’te /hooks aç.",
            ),
            [254, 260, 611, 59],
            &body,
            MUTED,
            BG,
        )?;
        add(
            adv,
            l.t("Instructions", "Talimatlar"),
            [254, 342, 540, 27],
            &strong,
            GOLD,
            BG,
        )?;
        add(adv, "AGENTS.md", [254, 397, 220, 30], &strong, TEXT, BG)?;
        add(
            adv,
            l.t(
                "Paste the instructions into AGENTS.md and open a new Codex session.",
                "Talimatı AGENTS.md dosyana ekle ve yeni bir Codex oturumu aç.",
            ),
            [254, 445, 615, 59],
            &body,
            MUTED,
            BG,
        )?;

        let title = new_label("", [295, 99, 575, 46], &page_title, TEXT, BG)?;
        let title_icon = new_label("", [254, 107, 34, 30], &icons, CYAN, BG)?;
        let status = new_label("…", [480, 13, 257, 46], &strong, MUTED, HEADER)?;
        let message = new_label("", [22, 741, 545, 46], &detail, MUTED, BG)?;
        let current_voice = new_label("…", [425, 211, 230, 35], &strong, CYAN, BG)?;
        let current_mode = new_label("", [425, 267, 440, 34], &body, MUTED, BG)?;
        let watcher = new_label("…", [650, 211, 212, 30], &body, MUTED, BG)?;
        let worker = new_label("…", [650, 262, 212, 30], &body, MUTED, BG)?;
        let queue = new_label("…", [650, 313, 212, 30], &mono, MUTED, BG)?;
        let delivery = new_label("—", [445, 432, 418, 48], &body, MUTED, BG)?;
        let volume_value = new_label("—", [813, 308, 63, 28], &mono, MUTED, BG)?;
        let piper_status = new_label("—", [650, 432, 222, 30], &body, MUTED, BG)?;
        let kokoro_status = new_label("—", [650, 485, 222, 30], &body, MUTED, BG)?;
        let connected = new_label("…", [254, 211, 337, 35], &strong, TEXT, BG)?;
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
                    [13, 96 + (i as i32) * 48, 191, 41],
                    ButtonKind::Nav(*pg, *glyph),
                )?,
            ));
        }
        let refresh = make_button(
            l.t("Refresh", "Yenile"),
            [749, 15, 46, 44],
            ButtonKind::Header,
        )?;
        let minimize = make_button(
            l.t("Minimize to tray", "Bildirim alanına küçült"),
            [821, 15, 28, 44],
            ButtonKind::Light(0xffbd44, '−'),
        )?;
        let zoom = make_button(
            l.t("Maximize or restore", "Büyüt veya geri al"),
            [849, 15, 28, 44],
            ButtonKind::Light(0x29c940, '+'),
        )?;
        let close = make_button(
            l.t("Close to tray", "Pencereyi tepsiye kapat"),
            [877, 15, 28, 44],
            ButtonKind::Light(0xff605c, '×'),
        )?;
        let runtime = make_button(
            l.t("Start listening", "Takibi başlat"),
            [657, 387, 205, 42],
            ButtonKind::Action,
        )?;
        let hook = make_button(
            l.t("Connect Codex", "Codex’i bağla"),
            [650, 201, 212, 42],
            ButtonKind::Action,
        )?;
        let copy = make_button(
            l.t("Copy instructions", "Talimatı kopyala"),
            [650, 387, 212, 42],
            ButtonKind::Action,
        )?;
        let save = make_button(
            l.t("Apply", "Uygula"),
            [760, 733, 116, 42],
            ButtonKind::Primary,
        )?;
        let revert = make_button(
            l.t("Revert", "Geri al"),
            [634, 733, 117, 42],
            ButtonKind::Action,
        )?;
        let releases = make_button(
            l.t("View releases", "Sürümleri görüntüle"),
            [657, 387, 205, 42],
            ButtonKind::Action,
        )?;
        let test = make_button(
            l.t("Test voice", "Sesi dene"),
            [694, 201, 169, 42],
            ButtonKind::Primary,
        )?;
        let language = picker(w, 254)?;
        let voice = picker(w, 209)?;
        let mode = picker(w, 209)?;
        let attention = toggle(w, 265, l.t("Attention alerts", "Dikkat uyarıları"))?;
        let chime = toggle(w, 427, l.t("Final chime", "Bitiş sesi"))?;
        let mut volume = nwg::TrackBar::default();
        nwg::TrackBar::builder()
            .parent(w)
            .position((theme::compact(553), theme::compact(299)))
            .size((theme::compact(244), theme::compact(37)))
            .flags(
                nwg::TrackBarFlags::VISIBLE
                    | nwg::TrackBarFlags::NO_TICK
                    | nwg::TrackBarFlags::TAB_STOP,
            )
            .range(Some(0..100))
            .build(&mut volume)?;
        let volume_name: Vec<u16> = l
            .t("Volume", "Ses düzeyi")
            .encode_utf16()
            .chain(Some(0))
            .collect();
        unsafe {
            winapi::um::winuser::SetWindowTextW(
                volume.handle.hwnd().unwrap(),
                volume_name.as_ptr(),
            );
        }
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
            theme::style_status(&status, l)?,
            theme::light_hover(&minimize)?,
            theme::light_hover(&zoom)?,
            theme::light_hover(&close)?,
            theme::style_picker(&language)?,
            theme::style_picker(&voice)?,
            theme::style_picker(&mode)?,
            theme::style_switch(&attention)?,
            theme::style_switch(&chime)?,
            theme::style_volume(&volume)?,
        ];
        let ui = Self {
            window,
            notice,
            language,
            voice,
            mode,
            attention,
            chime,
            volume,
            volume_value,
            piper_status,
            kokoro_status,
            revert,
            releases,
            delivery,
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
            _fonts: vec![body, strong, heading, page_title, detail, mono, icons],
            _icon: icon,
            handlers,
        };
        ui.set_draft_actions(false);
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
    pub fn page(&self) -> Page {
        self.page.get()
    }
    pub fn volume_percent(&self) -> u8 {
        self.volume.pos().min(100) as u8
    }
    pub fn set_volume_percent(&self, percent: u8) {
        // NWG set_pos uses TBM_SETPOSNOTIFY, which would make a saved value look like a new edit.
        unsafe {
            winapi::um::winuser::SendMessageW(
                self.volume.handle.hwnd().unwrap(),
                winapi::um::commctrl::TBM_SETPOS,
                1,
                percent.min(100) as isize,
            );
        }
        self.update_volume_label();
    }
    pub fn update_volume_label(&self) {
        self.volume_value
            .set_text(&format!("{:.2}", f64::from(self.volume_percent()) / 100.));
    }
    pub fn set_last_delivery(&self, label: &str) {
        self.delivery.set_text(label);
    }
    pub fn set_draft_actions(&self, visible: bool) {
        self.revert.set_visible(visible);
        self.save.set_visible(visible);
    }
    pub fn show(&self, page: Page) {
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
        let codex = page == Page::Advanced;
        self.current_voice.set_visible(general);
        self.current_mode.set_visible(general);
        for label in [&self.watcher, &self.worker, &self.queue, &self.delivery] {
            label.set_visible(page == Page::Reliability);
        }
        self.runtime.set_visible(general);
        self.hook.set_visible(codex);
        self.copy.set_visible(codex);
        self.connected.set_visible(codex);
        self.language.set_visible(voice);
        self.voice.set_visible(voice);
        self.mode.set_visible(speech);
        self.attention.set_visible(speech);
        self.chime.set_visible(speech);
        self.volume.set_visible(voice);
        self.volume_value.set_visible(voice);
        self.piper_status.set_visible(voice);
        self.kokoro_status.set_visible(voice);
        self.releases.set_visible(page == Page::Updates);
        self.test.set_visible(general || voice);
        crate::window::layout(&self.window);
        theme::repaint(&self.window);
    }
    pub fn update_overview(&self, s: &Snapshot, l: Locale) {
        for (id, label) in [
            ("piper", &self.piper_status),
            ("kokoro", &self.kokoro_status),
        ] {
            let state = s.inspect.backend_options.iter().find(|b| b.id == id);
            label.set_text(match state {
                Some(b) if b.ready => l.t("Ready to use", "Kullanıma hazır"),
                Some(b) if b.requires_install => l.t("Setup required", "Kurulum gerekli"),
                _ => l.t("Unavailable", "Kullanılamıyor"),
            });
        }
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
