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
    pub status: Label,
    pub connected: Label,
    pub message: Label,
    _labels: Vec<Label>,
    _fonts: [Font; 2],
    _logo: nwg::ImageFrame,
    _icon: nwg::Icon,
}

fn font(size: u32, weight: u32) -> Result<Font, NwgError> {
    let mut f = Font::default();
    Font::builder()
        .family("Segoe UI")
        .size(size)
        .weight(weight)
        .build(&mut f)?;
    Ok(f)
}
fn label(w: &Window, text: &str, rect: [i32; 4], font: Option<&Font>) -> Result<Label, NwgError> {
    let mut l = Label::default();
    let [x, y, width, height] = rect;
    Label::builder()
        .parent(w)
        .position((x, y))
        .size((width, height))
        .text(text)
        .font(font)
        .v_align(nwg::VTextAlign::Top)
        .build(&mut l)?;
    Ok(l)
}
fn button(w: &Window, text: &str, x: i32, y: i32, width: i32) -> Result<Button, NwgError> {
    let mut b = Button::default();
    Button::builder()
        .parent(w)
        .text(text)
        .position((x, y))
        .size((width, 34))
        .build(&mut b)?;
    Ok(b)
}
fn picker(w: &Window, y: i32) -> Result<Picker, NwgError> {
    let mut p = Picker::default();
    Picker::builder()
        .parent(w)
        .position((24, y))
        .size((300, 180))
        .build(&mut p)?;
    Ok(p)
}

impl View {
    pub fn new(l: Locale) -> Result<Self, NwgError> {
        Font::set_global_default(Some(font(10, 400)?));
        let title = font(21, 600)?;
        let heading = font(13, 600)?;
        let resources = nwg::EmbedResource::load(None)?;
        let icon = resources
            .icon(1, Some((48, 48)))
            .ok_or_else(|| NwgError::resource_create("App icon missing"))?;
        let mut window = Window::default();
        Window::builder()
            .title("Jarvis Line")
            .size((670, 472))
            .center(true)
            .icon(Some(&icon))
            .flags(nwg::WindowFlags::WINDOW | nwg::WindowFlags::MINIMIZE_BOX)
            .build(&mut window)?;
        let w = &window;
        let mut logo = nwg::ImageFrame::default();
        nwg::ImageFrame::builder()
            .parent(w)
            .position((22, 18))
            .size((48, 48))
            .icon(Some(&icon))
            .build(&mut logo)?;
        let mut labels = vec![label(w, "Jarvis Line", [84, 12, 345, 39], Some(&title))?];
        let status = label(w, "…", [85, 51, 385, 26], None)?;
        let runtime = button(w, l.t("Start listening", "Takibi başlat"), 478, 23, 168)?;
        labels.push(label(
            w,
            l.t("Voice & notifications", "Ses ve bildirimler"),
            [24, 94, 310, 30],
            Some(&heading),
        )?);
        labels.push(label(
            w,
            l.t("Spoken language", "Bildirim dili"),
            [24, 140, 300, 20],
            None,
        )?);
        let language = picker(w, 161)?;
        labels.push(label(
            w,
            l.t("Voice", "Ses motoru"),
            [24, 199, 300, 20],
            None,
        )?);
        let voice = picker(w, 220)?;
        labels.push(label(
            w,
            l.t("Speak updates", "Seslendirilecek bildirimler"),
            [24, 258, 300, 20],
            None,
        )?);
        let mode = picker(w, 279)?;
        let mut attention = nwg::CheckBox::default();
        nwg::CheckBox::builder()
            .parent(w)
            .position((24, 319))
            .size((302, 25))
            .text(l.t(
                "Announce questions and permission requests",
                "Soruları ve izin isteklerini seslendir",
            ))
            .build(&mut attention)?;
        let save = button(w, l.t("Save settings", "Ayarları kaydet"), 24, 360, 144)?;
        let test = button(w, l.t("Test voice", "Sesi dene"), 178, 360, 146)?;
        labels.push(label(w, "Codex", [363, 94, 270, 30], Some(&heading))?);
        let connected = label(w, "…", [363, 140, 280, 22], None)?;
        labels.push(label(
            w,
            l.t(
                "Register the hooks, then review and trust them in Codex.",
                "Bağlantıyı kurduktan sonra Codex’te kancaları inceleyip onayla.",
            ),
            [363, 168, 280, 49],
            None,
        )?);
        let hook = button(w, l.t("Connect Codex", "Codex’i bağla"), 363, 220, 194)?;
        labels.push(label(w, "AGENTS.md", [363, 274, 245, 23], Some(&heading))?);
        labels.push(label(
            w,
            l.t(
                "Paste the instructions into your AGENTS.md and start a new Codex session.",
                "Talimatı AGENTS.md dosyana ekle ve yeni bir Codex oturumu aç.",
            ),
            [363, 309, 280, 48],
            None,
        )?);
        let copy = button(
            w,
            l.t("Copy instructions", "Talimatı kopyala"),
            363,
            360,
            194,
        )?;
        let message = label(w, "", [24, 423, 490, 46], None)?;
        let refresh = button(w, l.t("Refresh", "Yenile"), 540, 417, 106)?;
        let mut notice = nwg::Notice::default();
        nwg::Notice::builder().parent(w).build(&mut notice)?;
        Ok(Self {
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
            status,
            connected,
            message,
            _labels: labels,
            _fonts: [title, heading],
            _logo: logo,
            _icon: icon,
        })
    }
}
