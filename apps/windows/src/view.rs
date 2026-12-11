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
    pub quiet_hours: Picker,
    pub spoken_length: Picker,
    pub speech_enabled: nwg::CheckBox,
    pub queue_size: Picker,
    pub speak_without_prefix: nwg::CheckBox,
    pub command_editor: nwg::TextInput,
    pub choose_command: Button,
    pub attention: nwg::CheckBox,
    pub chime: nwg::CheckBox,
    pub volume: nwg::TrackBar,
    pub chime_volume: nwg::TrackBar,
    pub revert: Button,
    pub releases: Button,
    pub check_update: Button,
    pub update_status: Label,
    pub auto_update: nwg::CheckBox,
    pub update_interval: Picker,
    pub auto_cleanup: nwg::CheckBox,
    pub cleanup_interval: Picker,
    pub reliability_details: Button,
    pub review_storage: Button,
    pub runtime: Button,
    pub hook: Button,
    pub plugin_setup: Button,
    pub copy: Button,
    pub save: Button,
    pub test: Button,
    pub refresh: Button,
    pub setup: Button,
    pub voice_options: Button,
    pub taskbar: nwg::CheckBox,
    pub remove: Button,
    pub general_hook: Label,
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
    chime_volume_value: Label,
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
pub fn font(family: &str, size: u32, weight: u32) -> Result<Font, NwgError> {
    let mut f = Font::default();
    Font::builder()
        .family(family)
        .size_absolute(theme::compact(size as i32) as u32)
        .weight(weight)
        .build(&mut f)?;
    Ok(f)
}
pub fn dialog(parent: &Window, title: &str, size: [i32; 2]) -> Result<Window, NwgError> {
    let [width, height] = size.map(theme::compact);
    let mut window = Window::default();
    Window::builder()
        .title(title)
        .parent(Some(parent))
        .flags(nwg::WindowFlags::WINDOW)
        .size((width, height))
        .center(true)
        .build(&mut window)?;
    // NWG builds owned windows using outer bounds. Reserve the whole requested
    // client area for controls before showing the dialog, including at high DPI.
    window.set_size(width as u32, height as u32);
    Ok(window)
}
pub fn label(w: &Window, value: &str, r: [i32; 4], font: &Font) -> Result<Label, NwgError> {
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
pub fn button(w: &Window, value: &str, r: [i32; 4], font: &Font) -> Result<Button, NwgError> {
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
fn slider(w: &Window, y: i32, name: &str) -> Result<nwg::TrackBar, NwgError> {
    let mut slider = nwg::TrackBar::default();
    nwg::TrackBar::builder()
        .parent(w)
        .position((theme::compact(553), theme::compact(y)))
        .size((theme::compact(244), theme::compact(37)))
        .flags(
            nwg::TrackBarFlags::VISIBLE
                | nwg::TrackBarFlags::NO_TICK
                | nwg::TrackBarFlags::TAB_STOP,
        )
        .range(Some(0..100))
        .build(&mut slider)?;
    let name: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
    unsafe { winapi::um::winuser::SetWindowTextW(slider.handle.hwnd().unwrap(), name.as_ptr()) };
    Ok(slider)
}
fn bundled_cli_version() -> &'static str {
    include_str!("../../../native/Cargo.toml")
        .lines()
        .find_map(|line| line.trim().strip_prefix("version = \"")?.strip_suffix('"'))
        .unwrap_or("—")
}
const PAGES: [(Page, &str, &str, char); 7] = [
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
    (Page::Codex, "Codex", "Codex", '\u{e943}'),
];

impl View {
    pub fn pick_command(&self) -> Result<(), String> {
        let mut dialog = nwg::FileDialog::default();
        nwg::FileDialog::builder()
            .action(nwg::FileDialogAction::Open)
            .filters("Windows executable (*.exe)|*.exe")
            .title(
                self.locale
                    .t("Choose a speech executable", "Seslendirme uygulaması seç"),
            )
            .build(&mut dialog)
            .map_err(|e| e.to_string())?;
        if dialog.run(Some(&self.window)) {
            let path = dialog
                .get_selected_item()
                .map_err(|e| e.to_string())?
                .into_string()
                .map_err(|_| "The executable path cannot be represented as text.".to_owned())?;
            let editor = self.command_editor.text();
            let mut args: Vec<String> = if editor.trim().is_empty() {
                vec![String::new(), "{text}".into()]
            } else {
                serde_json::from_str(&editor).map_err(|_| self.locale.t(
                    "Keep your current arguments by entering a JSON array, or clear the field to start a new command.",
                    "Argümanları korumak için bir JSON dizisi gir veya yeni komut oluşturmak için alanı temizle."
                ).to_owned())?
            };
            if args.is_empty() {
                args.push(path);
                args.push("{text}".into());
            } else {
                args[0] = path;
            }
            self.command_editor
                .set_text(&serde_json::to_string(&args).map_err(|e| e.to_string())?);
        }
        Ok(())
    }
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
        add(
            g,
            l.t("Direct Codex hooks", "Doğrudan Codex kancaları"),
            [254, 453, 336, 30],
            &strong,
            TEXT,
            BG,
        )?;
        add(
            g,
            l.t("Application", "Uygulama"),
            [254, 508, 340, 30],
            &strong,
            GOLD,
            BG,
        )?;
        add(
            g,
            l.t("Show in taskbar", "Görev çubuğunda göster"),
            [254, 557, 390, 32],
            &strong,
            TEXT,
            BG,
        )?;
        add(
            g,
            l.t("Voice and agent setup", "Ses ve ajan kurulumu"),
            [254, 609, 330, 32],
            &strong,
            TEXT,
            BG,
        )?;
        add(
            g,
            l.t("Remove this app", "Uygulamayı kaldır"),
            [254, 659, 330, 32],
            &strong,
            TEXT,
            BG,
        )?;
        let sp = Some(Page::Speech);
        let vo = Some(Page::Voice);
        let up = Some(Page::Updates);
        let rel = Some(Page::Reliability);
        let codex = Some(Page::Codex);
        let adv = Some(Page::Advanced);
        add(
            adv,
            l.t("Queue and parsing", "Kuyruk ve metin işleme"),
            [254, 161, 540, 26],
            &strong,
            GOLD,
            BG,
        )?;
        add(
            adv,
            l.t("Queue size", "Kuyruk boyutu"),
            [254, 211, 278, 30],
            &strong,
            TEXT,
            BG,
        )?;
        add(
            adv,
            l.t("Speak without prefix", "Önek olmadan seslendir"),
            [254, 267, 510, 30],
            &strong,
            TEXT,
            BG,
        )?;
        add(
            adv,
            l.t("Custom TTS command", "Özel seslendirme komutu"),
            [254, 342, 540, 27],
            &strong,
            GOLD,
            BG,
        )?;
        add(
            adv,
            l.t("Command arguments", "Komut argümanları"),
            [254, 397, 325, 30],
            &strong,
            TEXT,
            BG,
        )?;
        add(
            adv,
            l.t(
                "Enter a JSON array. Use {text} or {text_json} for the spoken line.",
                "Bir JSON dizisi gir. Seslendirilecek satır için {text} veya {text_json} kullan.",
            ),
            [254, 476, 600, 52],
            &body,
            MUTED,
            BG,
        )?;
        add(
            adv,
            l.t(
                "Pass secrets through environment variables.",
                "Gizli değerleri ortam değişkenleriyle aktar.",
            ),
            [254, 558, 600, 50],
            &body,
            MUTED,
            BG,
        )?;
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
            l.t("Speech enabled", "Seslendirme açık"),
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
            l.t("Final chime", "Bitiş sesi"),
            [254, 320, 278, 30],
            &strong,
            TEXT,
            BG,
        )?;
        add(
            sp,
            l.t("Final chime volume", "Bitiş sesi düzeyi"),
            [254, 371, 278, 30],
            &strong,
            TEXT,
            BG,
        )?;
        add(
            sp,
            l.t("Speak mode", "Seslendirme modu"),
            [254, 422, 278, 30],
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
            sp,
            l.t("Output", "Çıkış"),
            [254, 492, 540, 26],
            &strong,
            GOLD,
            BG,
        )?;
        for (name, y) in [
            (l.t("Line language", "Bildirim dili"), 542),
            (l.t("Spoken length", "Seslendirme uzunluğu"), 593),
            (l.t("Quiet hours", "Sessiz saatler"), 644),
        ] {
            add(sp, name, [254, y, 278, 30], &strong, TEXT, BG)?;
        }
        add(
            vo,
            l.t("Volume", "Ses düzeyi"),
            [254, 260, 278, 30],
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
            up,
            l.t("Latest check", "Son denetim"),
            [254, 461, 165, 31],
            &strong,
            TEXT,
            BG,
        )?;
        add(
            up,
            l.t("Automatic checks", "Otomatik denetimler"),
            [254, 534, 520, 27],
            &strong,
            GOLD,
            BG,
        )?;
        add(
            up,
            l.t("Check for updates", "Güncellemeleri denetle"),
            [254, 589, 300, 30],
            &strong,
            TEXT,
            BG,
        )?;
        add(
            up,
            l.t("Interval", "Sıklık"),
            [254, 649, 230, 30],
            &strong,
            TEXT,
            BG,
        )?;
        add(
            rel,
            l.t("Storage and cleanup", "Depolama ve temizlik"),
            [254, 533, 520, 27],
            &strong,
            GOLD,
            BG,
        )?;
        add(
            rel,
            l.t("Automatic cleanup", "Otomatik temizlik"),
            [254, 581, 330, 30],
            &strong,
            TEXT,
            BG,
        )?;
        add(
            rel,
            l.t("Frequency", "Sıklık"),
            [254, 627, 210, 30],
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
            codex,
            l.t("Codex integration", "Codex bağlantısı"),
            [254, 161, 540, 26],
            &strong,
            GOLD,
            BG,
        )?;
        add(
            codex,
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
            codex,
            l.t("Instructions", "Talimatlar"),
            [254, 342, 540, 27],
            &strong,
            GOLD,
            BG,
        )?;
        add(codex, "AGENTS.md", [254, 397, 220, 30], &strong, TEXT, BG)?;
        add(
            codex,
            l.t("Codex plugin", "Codex eklentisi"),
            [254, 523, 540, 27],
            &strong,
            GOLD,
            BG,
        )?;
        add(
            codex,
            l.t(
                "Mac and Windows use the same plugin.",
                "Mac ve Windows aynı eklentiyi kullanır.",
            ),
            [254, 571, 384, 52],
            &body,
            MUTED,
            BG,
        )?;
        add(
            codex,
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
        let general_hook = new_label("…", [580, 453, 289, 33], &body, MUTED, BG)?;
        let watcher = new_label("…", [650, 211, 212, 30], &body, MUTED, BG)?;
        let worker = new_label("…", [650, 262, 212, 30], &body, MUTED, BG)?;
        let queue = new_label("…", [650, 313, 212, 30], &mono, MUTED, BG)?;
        let delivery = new_label("—", [445, 432, 418, 48], &body, MUTED, BG)?;
        let volume_value = new_label("—", [813, 260, 63, 28], &mono, MUTED, BG)?;
        let chime_volume_value = new_label("—", [813, 371, 63, 28], &mono, MUTED, BG)?;
        let piper_status = new_label("—", [650, 432, 222, 30], &body, MUTED, BG)?;
        let kokoro_status = new_label("—", [650, 485, 222, 30], &body, MUTED, BG)?;
        let connected = new_label("…", [254, 211, 337, 35], &strong, TEXT, BG)?;
        let update_status = new_label(
            l.t("Not checked", "Henüz denetlenmedi"),
            [425, 461, 226, 52],
            &body,
            MUTED,
            BG,
        )?;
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
        let setup = make_button(
            l.t("Open Setup Assistant", "Kurulum asistanını aç"),
            [615, 598, 247, 42],
            ButtonKind::Action,
        )?;
        let remove = make_button(
            l.t("Uninstall Jarvis Line…", "Jarvis Line’ı kaldır…"),
            [615, 649, 247, 42],
            ButtonKind::Action,
        )?;
        let taskbar = toggle(w, 551, l.t("Show in taskbar", "Görev çubuğunda göster"))?;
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
        let plugin_setup = make_button(
            l.t("Copy plugin setup", "Kurulumu kopyala"),
            [650, 562, 212, 42],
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
        let voice_options = make_button(
            l.t("Voice options & downloads…", "Ses ve indirme seçenekleri…"),
            [548, 304, 314, 39],
            ButtonKind::Action,
        )?;
        let releases = make_button(
            l.t("View releases", "Sürümleri görüntüle"),
            [657, 387, 205, 42],
            ButtonKind::Action,
        )?;
        let check_update = make_button(
            l.t("Check now", "Şimdi denetle"),
            [657, 451, 205, 42],
            ButtonKind::Action,
        )?;
        let reliability_details = make_button(
            l.t("Reliability Center", "Durum merkezi"),
            [254, 472, 230, 42],
            ButtonKind::Action,
        )?;
        let review_storage = make_button(
            l.t("Review storage", "Depolamayı incele"),
            [254, 667, 230, 41],
            ButtonKind::Action,
        )?;
        let auto_update = toggle(w, 582, l.t("Check for updates", "Güncellemeleri denetle"))?;
        let update_interval = picker(w, 643)?;
        let auto_cleanup = toggle(w, 574, l.t("Automatic cleanup", "Otomatik temizlik"))?;
        let cleanup_interval = picker(w, 622)?;
        let test = make_button(
            l.t("Test voice", "Sesi dene"),
            [694, 201, 169, 42],
            ButtonKind::Primary,
        )?;
        let language = picker(w, 540)?;
        let voice = picker(w, 209)?;
        let mode = picker(w, 420)?;
        let quiet_hours = picker(w, 642)?;
        let queue_size = picker(w, 209)?;
        let speak_without_prefix = toggle(
            w,
            262,
            l.t("Speak without prefix", "Önek olmadan seslendir"),
        )?;
        let choose_command = make_button(
            l.t("Choose executable…", "Uygulama seç…"),
            [632, 385, 232, 36],
            ButtonKind::Action,
        )?;
        let mut command_editor = nwg::TextInput::default();
        nwg::TextInput::builder()
            .parent(w)
            .font(Some(&mono))
            .position((theme::compact(254), theme::compact(434)))
            .size((theme::compact(608), theme::compact(34)))
            .placeholder_text(Some(l.t(
                "Command arguments as JSON",
                "JSON biçiminde komut argümanları",
            )))
            .build(&mut command_editor)?;
        let spoken_length = picker(w, 591)?;
        let speech_enabled = toggle(w, 206, l.t("Speech enabled", "Seslendirme açık"))?;
        let attention = toggle(w, 265, l.t("Attention alerts", "Dikkat uyarıları"))?;
        let chime = toggle(w, 315, l.t("Final chime", "Bitiş sesi"))?;
        let volume = slider(w, 251, l.t("Volume", "Ses düzeyi"))?;
        let chime_volume = slider(w, 362, l.t("Final chime volume", "Bitiş sesi düzeyi"))?;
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
            theme::style_picker(&quiet_hours)?,
            theme::style_picker(&queue_size)?,
            theme::style_switch(&speak_without_prefix)?,
            theme::style_picker(&spoken_length)?,
            theme::style_switch(&speech_enabled)?,
            theme::style_volume(&chime_volume)?,
            theme::style_switch(&attention)?,
            theme::style_switch(&taskbar)?,
            theme::style_switch(&auto_update)?,
            theme::style_picker(&update_interval)?,
            theme::style_switch(&auto_cleanup)?,
            theme::style_picker(&cleanup_interval)?,
            theme::style_switch(&chime)?,
            theme::style_volume(&volume)?,
        ];
        let ui = Self {
            setup,
            voice_options,
            taskbar,
            remove,
            general_hook,
            window,
            notice,
            language,
            voice,
            mode,
            quiet_hours,
            queue_size,
            speak_without_prefix,
            command_editor,
            choose_command,
            spoken_length,
            speech_enabled,
            chime_volume,
            chime_volume_value,
            attention,
            chime,
            volume,
            volume_value,
            piper_status,
            kokoro_status,
            revert,
            releases,
            check_update,
            update_status,
            auto_update,
            update_interval,
            auto_cleanup,
            cleanup_interval,
            reliability_details,
            review_storage,
            delivery,
            runtime,
            hook,
            plugin_setup,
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
    pub fn set_volume_percents(&self, voice: u8, chime: u8) {
        // NWG set_pos uses TBM_SETPOSNOTIFY, which would make a saved value look like a new edit.
        for (slider, percent) in [(&self.volume, voice), (&self.chime_volume, chime)] {
            unsafe {
                winapi::um::winuser::SendMessageW(
                    slider.handle.hwnd().unwrap(),
                    winapi::um::commctrl::TBM_SETPOS,
                    1,
                    percent.min(100) as isize,
                );
            }
        }
        self.update_volume_label();
    }
    pub fn update_volume_label(&self) {
        self.chime_volume_value
            .set_text(&format!("{}%", self.chime_volume.pos()));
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
        let codex = page == Page::Codex;
        let advanced = page == Page::Advanced;
        self.queue_size.set_visible(advanced);
        self.speak_without_prefix.set_visible(advanced);
        self.command_editor.set_visible(advanced);
        self.choose_command.set_visible(advanced);
        self.current_voice.set_visible(general);
        self.current_mode.set_visible(general);
        for label in [&self.watcher, &self.worker, &self.queue, &self.delivery] {
            label.set_visible(page == Page::Reliability);
        }
        self.runtime.set_visible(general);
        self.setup.set_visible(general);
        self.voice_options.set_visible(voice);
        self.taskbar.set_visible(general);
        self.remove.set_visible(general);
        self.general_hook.set_visible(general);
        self.hook.set_visible(codex);
        self.plugin_setup.set_visible(codex);
        self.copy.set_visible(codex);
        self.connected.set_visible(codex);
        self.language.set_visible(speech);
        self.spoken_length.set_visible(speech);
        self.quiet_hours.set_visible(speech);
        self.speech_enabled.set_visible(speech);
        self.chime_volume.set_visible(speech);
        self.chime_volume_value.set_visible(speech);
        self.voice.set_visible(voice);
        self.mode.set_visible(speech);
        self.attention.set_visible(speech);
        self.chime.set_visible(speech);
        self.volume.set_visible(voice);
        self.volume_value.set_visible(voice);
        self.piper_status.set_visible(voice);
        self.kokoro_status.set_visible(voice);
        self.releases.set_visible(page == Page::Updates);
        self.check_update.set_visible(page == Page::Updates);
        self.update_status.set_visible(page == Page::Updates);
        self.auto_update.set_visible(page == Page::Updates);
        self.update_interval.set_visible(page == Page::Updates);
        self.auto_cleanup.set_visible(page == Page::Reliability);
        self.cleanup_interval.set_visible(page == Page::Reliability);
        self.reliability_details
            .set_visible(page == Page::Reliability);
        self.review_storage.set_visible(page == Page::Reliability);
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
