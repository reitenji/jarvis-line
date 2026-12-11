use crate::runtime::{setup_plan, Settings, Snapshot};
use crate::theme::{self, compact, ButtonKind, Page, Palette, BG, GOLD, MUTED, TEXT};
use crate::view::{self, choices, selection, Choice, Locale, Picker};
use native_windows_gui as nwg;
use serde::Deserialize;
use serde_json::Value;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

#[path = "../../../native/src/setup_language.rs"]
mod names;
const OTHER: &str = "__custom_language__";

// This preference is separate from speech configuration. Dismissing setup never
// selects a voice or starts the watcher, and General can always reopen it.
pub fn first_offer(local: Option<PathBuf>, configured: bool) -> bool {
    if configured {
        return false;
    }
    let Some(dir) = local
        .filter(|p| p.is_absolute())
        .map(|p| p.join("Jarvis Line"))
    else {
        return true;
    };
    if std::fs::create_dir_all(&dir).is_err() {
        return true;
    }
    match std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(dir.join("setup-assistant-offered"))
    {
        Ok(_) => true,
        Err(e) => e.kind() != std::io::ErrorKind::AlreadyExists,
    }
}

pub fn confirm_download(owner: &nwg::Window, voice: &str, l: Locale) -> bool {
    let license = match voice {
        "piper" => "Piper · MIT\nhttps://huggingface.co/vishalrao8/piper-jarvis-high",
        "kokoro" => "Kokoro · Apache-2.0\nhttps://github.com/thewh1teagle/kokoro-onnx/releases/tag/model-files-v1.0",
        _ => return false,
    };
    let question = format!(
        "{license}\n\n{}",
        l.t(
            "Accept the model license and download the English voice?",
            "Model lisansını kabul edip İngilizce sesi indirmek istiyor musun?"
        )
    );
    nwg::modal_message(
        owner,
        &nwg::MessageParams {
            title: "Jarvis Line",
            content: &question,
            buttons: nwg::MessageButtons::YesNo,
            icons: nwg::MessageIcons::Question,
        },
    ) == nwg::MessageChoice::Yes
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Welcome,
    Language,
    Voice,
    Speech,
    Agent,
    Review,
    Applying,
    Complete,
}

struct Plan {
    settings: Settings,
    download: bool,
    target: String,
    project: Option<PathBuf>,
    hooks: bool,
    listen: bool,
    test: bool,
}

impl Plan {
    fn request(&self, consent: bool) -> Result<Value, &'static str> {
        if self.download && !consent {
            return Err("Model consent is required");
        }
        let mut plan = setup_plan(&self.settings, self.download && consent);
        plan["agent_target"] = self.target.clone().into();
        plan["instruction_scope"] = if self.project.is_some() {
            "project"
        } else {
            "global"
        }
        .into();
        if let Some(path) = &self.project {
            plan["project_path"] = path.to_str().ok_or("Project path must be Unicode")?.into();
        }
        plan["install_codex_hook"] = (self.target == "codex" && self.hooks).into();
        plan["start_runtime"] = self.listen.into();
        plan["test_voice"] = self.test.into();
        Ok(plan)
    }

    fn review(&self, l: Locale) -> String {
        let answer = |v| {
            if v {
                l.t("Yes", "Evet")
            } else {
                l.t("No", "Hayır")
            }
        };
        let settings = &self.settings;
        let engine = l.label(&settings.tts);
        let download = if self.download {
            l.t(
                " · download with license approval",
                " · lisans onayıyla indir",
            )
        } else {
            ""
        };
        let scope = self
            .project
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| l.t("Global", "Genel").into());
        format!("{}  ·  {}{download}\r\n{}  ·  {} {}\r\n\r\n{}  ·  {}\r\n{}  ·  {scope}\r\n{}  ·  {}\r\n{}  ·  {}\r\n{}  ·  {}",
            l.label(&settings.line_language), engine, l.label(if settings.speech_enabled { &settings.speak_mode } else { "off" }), l.t("Attention alerts", "Dikkat uyarıları"), answer(settings.attention_enabled),
            l.t("Instruction template", "Talimat şablonu"), template(&self.target),
            l.t("Manual paste", "Elle yapıştır"), l.t("Install direct Codex hooks", "Doğrudan Codex kancalarını kur"), answer(self.hooks),
            l.t("Start listening", "Takibi başlat"), answer(self.listen), l.t("Play voice test", "Sesi dene"), answer(self.test))
    }
}

fn template(target: &str) -> &str {
    match target {
        "codex" => "Codex · AGENTS.md",
        "claude" => "CLAUDE.md",
        "gemini" => "GEMINI.md",
        _ => "AGENTS.md",
    }
}

#[derive(Deserialize)]
struct Guide {
    text: String,
    destination: String,
    filename: String,
    scope: String,
}

impl Guide {
    fn destination(&self) -> String {
        if self.scope == "project" {
            Path::new(&self.destination)
                .join(&self.filename)
                .display()
                .to_string()
        } else {
            self.destination.clone()
        }
    }
}

pub enum Command {
    Apply(Value),
    Close,
}

pub struct Assistant {
    pub window: nwg::Window,
    lang: Locale,
    step: Cell<Step>,
    quick: Cell<bool>,
    title: nwg::Label,
    intro: nwg::Label,
    detail: nwg::Label,
    headings: [nwg::Label; 2],
    picks: [Picker; 5], // language, voice, speech mode, template, scope
    custom: nwg::TextInput,
    quick_piper: nwg::Button,
    quick_system: nwg::Button,
    toggles: Vec<(nwg::Label, nwg::CheckBox)>, // attention, hooks, listen, test
    folder: nwg::Button,
    back: nwg::Button,
    cancel: nwg::Button,
    next: nwg::Button,
    copy: nwg::Button,
    project: RefCell<Option<PathBuf>>,
    guide: RefCell<Option<Guide>>,
    _fonts: Vec<nwg::Font>,
    handlers: Vec<nwg::RawEventHandler>,
}

impl Drop for Assistant {
    fn drop(&mut self) {
        for h in self.handlers.drain(..) {
            let _ = nwg::unbind_raw_event_handler(&h);
        }
    }
}

fn checked(c: &nwg::CheckBox) -> bool {
    c.check_state() == nwg::CheckBoxState::Checked
}
fn check(c: &nwg::CheckBox, on: bool) {
    c.set_check_state(if on {
        nwg::CheckBoxState::Checked
    } else {
        nwg::CheckBoxState::Unchecked
    });
}

impl Assistant {
    pub fn new(parent: &nwg::Window, l: Locale) -> Result<Self, nwg::NwgError> {
        let window = view::dialog(
            parent,
            l.t(
                "Jarvis Line Setup Assistant",
                "Jarvis Line Kurulum Asistanı",
            ),
            [680, 560],
        )?;
        let w = &window;
        let body = view::font("Segoe UI", 18, 400)?;
        let strong = view::font("Segoe UI", 18, 600)?;
        let heading = view::font("Segoe UI", 31, 650)?;
        let mut palette = Palette {
            page: Rc::new(Cell::new(Page::General)),
            labels: HashMap::new(),
            buttons: HashMap::new(),
            glyph_font: heading.handle,
        };
        let mut label = |s, r, font, color| {
            let c = view::label(w, s, r, font)?;
            palette.labels.insert(c.handle.hwnd().unwrap(), (color, BG));
            Ok::<_, nwg::NwgError>(c)
        };
        let title = label("", [30, 24, 615, 46], &heading, GOLD)?;
        let intro = label("", [30, 79, 615, 58], &body, MUTED)?;
        let detail = label("", [30, 142, 615, 322], &body, TEXT)?;
        let headings = [
            label("", [30, 154, 239, 37], &strong, TEXT)?,
            label("", [30, 212, 239, 37], &strong, TEXT)?,
        ];
        let picker = |y| {
            let mut c = Picker::default();
            Picker::builder()
                .parent(w)
                .position((compact(280), compact(y)))
                .size((compact(355), compact(250)))
                .font(Some(&body))
                .build(&mut c)?;
            Ok::<_, nwg::NwgError>(c)
        };
        let picks = [
            picker(150)?,
            picker(150)?,
            picker(150)?,
            picker(150)?,
            picker(208)?,
        ];
        let mut custom = nwg::TextInput::default();
        nwg::TextInput::builder()
            .parent(w)
            .font(Some(&body))
            .position((compact(280), compact(208)))
            .size((compact(355), compact(36)))
            .limit(160)
            .placeholder_text(Some(l.t("Full language name", "Dilin tam adı")))
            .build(&mut custom)?;
        let mut toggles = Vec::new();
        let mut handlers = Vec::new();
        for (en, tr, y) in [
            ("Attention alerts", "Dikkat uyarıları", 216),
            (
                "Install or refresh direct Codex hooks",
                "Doğrudan Codex kancalarını kur veya yenile",
                326,
            ),
            (
                "Start listening after setup",
                "Kurulumdan sonra oturumları izle",
                373,
            ),
            (
                "Play a voice test after setup",
                "Kurulumdan sonra sesi dene",
                420,
            ),
            ("Enable speech", "Konuşmayı aç", 274),
        ] {
            let s = l.t(en, tr);
            let text = label(s, [30, y, 534, 34], &body, TEXT)?;
            let mut toggle = nwg::CheckBox::default();
            nwg::CheckBox::builder()
                .parent(w)
                .text(s)
                .position((compact(586), compact(y - 4)))
                .size((compact(48), compact(35)))
                .build(&mut toggle)?;
            handlers.push(theme::style_switch(&toggle)?);
            toggles.push((text, toggle));
        }
        let mut button = |s, r, kind| {
            let b = view::button(w, s, r, &body)?;
            palette.buttons.insert(b.handle.hwnd().unwrap(), kind);
            Ok::<_, nwg::NwgError>(b)
        };
        let folder = button("", [30, 260, 605, 44], ButtonKind::Action)?;
        let quick_piper = button(
            l.t(
                "Quick start with English Piper",
                "İngilizce Piper ile hızlı kurulum",
            ),
            [30, 150, 605, 51],
            ButtonKind::Primary,
        )?;
        let quick_system = button(
            l.t(
                "Use the installed Windows voice",
                "Kurulu Windows sesini kullan",
            ),
            [30, 218, 605, 51],
            ButtonKind::Action,
        )?;
        let copy = button(
            l.t("Copy instructions", "Talimatları kopyala"),
            [30, 394, 246, 44],
            ButtonKind::Action,
        )?;
        let cancel = button(
            l.t("Cancel", "Vazgeç"),
            [30, 492, 120, 44],
            ButtonKind::Action,
        )?;
        let back = button(l.t("Back", "Geri"), [364, 492, 120, 44], ButtonKind::Action)?;
        let next = button("", [498, 492, 137, 44], ButtonKind::Primary)?;
        for p in &picks {
            handlers.push(theme::style_picker(p)?);
        }
        handlers.push(theme::bind_assistant(w, palette)?);
        Ok(Self {
            window,
            lang: l,
            step: Cell::new(Step::Welcome),
            quick: Cell::new(false),
            title,
            intro,
            detail,
            headings,
            picks,
            custom,
            quick_piper,
            quick_system,
            toggles,
            folder,
            back,
            cancel,
            next,
            copy,
            project: RefCell::new(None),
            guide: RefCell::new(None),
            _fonts: vec![body, strong, heading],
            handlers,
        })
    }

    pub fn open(&self, s: &Snapshot, initial: &Settings) {
        let l = self.lang;
        let mut languages = s.inspect.ui_options.line_language.clone();
        let standard = languages.contains(&initial.line_language);
        self.custom
            .set_text(if standard { "" } else { &initial.line_language });
        languages.push(OTHER.into());
        choices(
            &self.picks[0],
            languages
                .into_iter()
                .map(|id| Choice {
                    label: if id == OTHER {
                        l.t("Other…", "Diğer…").into()
                    } else {
                        l.label(&id)
                    },
                    id,
                })
                .collect(),
            if standard {
                &initial.line_language
            } else {
                OTHER
            },
        );
        self.voices(s, &initial.tts);
        self.set_choices(
            2,
            &["final_only", "commentary_and_final", "off"],
            &initial.speak_mode,
            |id| l.label(id),
        );
        self.set_choices(3, &["codex", "agents", "claude", "gemini"], "codex", |id| {
            template(id).into()
        });
        self.set_choices(4, &["global", "project"], "global", |id| {
            if id == "global" {
                l.t("Global", "Genel")
            } else {
                l.t("Project", "Proje")
            }
            .into()
        });
        for (i, value) in [
            initial.attention_enabled,
            false,
            !s.inspect.config_exists,
            false,
            initial.speech_enabled,
        ]
        .into_iter()
        .enumerate()
        {
            check(&self.toggles[i].1, value);
        }
        self.project.replace(None);
        self.guide.replace(None);
        self.quick.set(false);
        self.show(Step::Welcome, s);
        self.window.set_visible(true);
        self.next.set_focus();
    }

    fn language(&self) -> Option<String> {
        let selected = selection(&self.picks[0])?;
        names::language(
            if selected == OTHER {
                self.custom.text()
            } else {
                selected
            }
            .as_str(),
        )
        .ok()
    }

    fn set_choices(&self, index: usize, ids: &[&str], value: &str, label: impl Fn(&str) -> String) {
        choices(
            &self.picks[index],
            ids.iter()
                .map(|&id| Choice {
                    id: id.into(),
                    label: label(id),
                })
                .collect(),
            value,
        );
    }

    fn voices(&self, s: &Snapshot, selected: &str) {
        let english = self.language().as_deref() == Some("English");
        let rows: Vec<_> = s
            .inspect
            .backend_options
            .iter()
            .filter(|b| b.available && (english || !matches!(b.id.as_str(), "piper" | "kokoro")))
            .map(|b| {
                let mut label = self.lang.label(&b.id);
                if b.requires_install {
                    label.push_str(self.lang.t(" (download)", " (indir)"));
                }
                Choice {
                    id: b.id.clone(),
                    label,
                }
            })
            .collect();
        let id = [selected, "system"]
            .into_iter()
            .find(|id| rows.iter().any(|r| r.id == *id))
            .map(str::to_owned)
            .or_else(|| rows.first().map(|r| r.id.clone()))
            .unwrap_or_default();
        choices(&self.picks[1], rows, &id);
    }

    fn plan(&self, s: &Snapshot) -> Option<Plan> {
        let settings = Settings {
            line_language: self.language()?,
            tts: selection(&self.picks[1])?,
            speak_mode: selection(&self.picks[2])?,
            attention_enabled: checked(&self.toggles[0].1),
            speech_enabled: checked(&self.toggles[4].1),
            ..s.inspect.current.clone()
        };
        let voice = s
            .inspect
            .backend_options
            .iter()
            .find(|b| b.id == settings.tts && b.available && (b.ready || b.requires_install))?;
        let project = if selection(&self.picks[4])? == "project" {
            Some(self.project.borrow().clone()?)
        } else {
            None
        };
        let target = selection(&self.picks[3])?;
        Some(Plan {
            settings,
            download: voice.requires_install && !voice.ready,
            hooks: target == "codex" && checked(&self.toggles[1].1),
            target,
            project,
            listen: checked(&self.toggles[2].1),
            test: checked(&self.toggles[3].1),
        })
    }

    fn show(&self, step: Step, s: &Snapshot) {
        self.step.set(step);
        let l = self.lang;
        let language = step == Step::Language;
        let quick_review = step == Step::Review && self.quick.get();
        let voice = step == Step::Voice;
        let speech = step == Step::Speech;
        let agent = step == Step::Agent;
        let (title,intro) = match step {
            Step::Welcome if s.inspect.config_exists => (l.t("Review your setup","Kurulumunu gözden geçir"),l.t("Review your saved voice, speech preferences and agent connection before applying any changes.","Değişiklikleri uygulamadan önce kayıtlı sesini, bildirim tercihlerini ve ajan bağlantını gözden geçir.")),
            Step::Welcome => (l.t("Set up your voice","Sesini ayarla"),l.t("Use English Piper, start offline with a Windows voice, or customize each step. Review your choices before applying them.","İngilizce Piper’ı kullan, Windows sesiyle çevrimdışı başla veya adımları özelleştir. Uygulamadan önce tercihlerini gözden geçir.")),
            Step::Language => (l.t("Spoken language","Bildirim dili"),l.t("Choose a language or enter its full name. Piper and Kokoro use English. Other languages use a matching Windows or custom voice.","Bir dil seç veya tam adını gir. Piper ve Kokoro İngilizcedir. Diğer dillerde uyumlu bir Windows sesi ya da özel ses kullanılır.")),
            Step::Voice => (l.t("Choose a voice","Ses seç"),l.t("Choose the language and voice for spoken updates. Downloadable English models ask for license approval when you apply.", "Sesli bildirim dilini ve sesini seç. İndirilecek İngilizce modeller için Uygula adımında lisans onayı istenir.")),
            Step::Speech => (l.t("Speech behavior","Bildirim tercihleri"),l.t("Choose which updates to hear and whether Codex should announce questions and permission requests.","Hangi bildirimleri duyacağını ve Codex’in soru ve izin isteklerini seslendirip seslendirmeyeceğini seç.")),
            Step::Agent => (l.t("Connect your agent","Ajan bağlantısı"),l.t("Instructions are copied manually. If you use the Codex plugin, leave direct hooks off. Codex manages hook trust.","Talimatlar elle kopyalanır. Codex eklentisini kullanıyorsan doğrudan kancaları kapalı bırak. Kanca güvenini Codex yönetir.")),
            Step::Review => (l.t("Review setup","Kurulumu gözden geçir"),l.t("Apply saves these choices. You can still go back or cancel.","Uygula bu tercihleri kaydeder. Geri dönebilir veya vazgeçebilirsin.")),
            Step::Applying => (l.t("Applying setup…","Kurulum uygulanıyor…"),l.t("Checking your voice and applying the reviewed actions. A model download may take a few minutes.","Sesini kontrol edip onayladığın işlemleri uyguluyoruz. Modelin indirilmesi birkaç dakika sürebilir.")),
            Step::Complete => (l.t("Setup complete","Kurulum tamamlandı"),l.t("To enable spoken status lines, copy the instructions and paste them into the file below if needed.","Sesli durum satırlarını etkinleştirmek için gerekirse talimatları kopyalayıp aşağıdaki dosyaya ekle.")),
        };
        self.title.set_text(title);
        self.intro.set_text(intro);
        let other = language && selection(&self.picks[0]).as_deref() == Some(OTHER);
        let heads = if language {
            [
                l.t("Spoken language", "Bildirim dili"),
                l.t("Full language name", "Dilin tam adı"),
            ]
        } else if voice {
            [l.t("Voice engine", "Ses motoru"), ""]
        } else if agent {
            [
                l.t("Instruction template", "Talimat şablonu"),
                l.t("Scope", "Kapsam"),
            ]
        } else {
            [l.t("Speak updates", "Bildirimleri seslendir"), ""]
        };
        for (i, h) in self.headings.iter().enumerate() {
            h.set_text(heads[i]);
            h.set_visible(agent || (i == 0 && (language || voice || speech)) || (i == 1 && other));
        }
        self.custom.set_visible(other);
        let fresh = step == Step::Welcome && !s.inspect.config_exists;
        self.quick_piper.set_visible(
            fresh
                && s.inspect
                    .backend_options
                    .iter()
                    .any(|b| b.id == "piper" && b.available),
        );
        self.quick_system.set_visible(
            fresh
                && s.inspect
                    .backend_options
                    .iter()
                    .any(|b| b.id == "system" && b.ready),
        );
        for (p, visible) in self
            .picks
            .iter()
            .zip([language, voice, speech, agent, agent])
        {
            p.set_visible(visible);
        }
        let project = selection(&self.picks[4]).as_deref() == Some("project");
        self.folder.set_visible(agent && project);
        let selected_folder = self.project.borrow();
        self.folder.set_text(
            &selected_folder
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| l.t("Choose project folder…", "Proje klasörü seç…").into()),
        );
        drop(selected_folder);
        let codex = selection(&self.picks[3]).as_deref() == Some("codex");
        for (i, (lab, c)) in self.toggles.iter().enumerate() {
            let visible = if i == 0 || i == 4 {
                speech
            } else {
                (agent || quick_review) && (i != 1 || codex)
            };
            lab.set_visible(visible);
            c.set_visible(visible);
        }
        let plan = self.plan(s);
        let detail = match step {
            Step::Review if quick_review => plan.as_ref().map(|p| format!("{} · {}\r\n{}\r\n\r\n{}",l.label(&p.settings.line_language),l.label(&p.settings.tts), if p.download {l.t("Download after model license approval","Model lisansı onayından sonra indir")} else {l.t("Use the installed voice","Kurulu sesi kullan")},l.t("Codex · Global AGENTS.md, manual paste. For the plugin, leave direct hooks off.","Codex · Genel AGENTS.md, elle yapıştır. Eklenti için doğrudan kancaları kapalı bırak."))).unwrap_or_default(),
            Step::Review => plan.as_ref().map(|p| p.review(l)).unwrap_or_default(),
            Step::Complete => self.guide.borrow().as_ref().map(|g| {
                let mut text = g.destination();
                if codex && checked(&self.toggles[1].1) {
                    text.push_str(l.t("\r\n\r\nReview the two Jarvis commands in Codex /hooks, then open a new session.","\r\n\r\nCodex’te /hooks ile iki Jarvis komutunu incele ve yeni bir oturum aç."));
                } else if codex {
                    text.push_str(l.t("\r\n\r\nFor the optional plugin, open Settings → Codex → Copy plugin setup.", "\r\n\r\nİsteğe bağlı eklenti için Ayarlar → Codex → Eklenti kurulumunu kopyala öğesini aç."));
                }
                text
            }).unwrap_or_default(),
            _ => String::new(),
        };
        self.detail.set_text(&detail);
        self.detail.set_visible(!detail.is_empty());
        self.copy
            .set_visible(step == Step::Complete && self.guide.borrow().is_some());
        self.cancel
            .set_visible(!matches!(step, Step::Applying | Step::Complete));
        self.back.set_visible(matches!(
            step,
            Step::Language | Step::Voice | Step::Speech | Step::Agent | Step::Review
        ));
        self.next.set_text(match step {
            Step::Welcome if fresh => l.t("Customize…", "Özelleştir…"),
            Step::Review => l.t("Apply", "Uygula"),
            Step::Complete => l.t("Done", "Bitti"),
            _ => l.t("Continue", "İlerle"),
        });
        self.next.set_visible(step != Step::Applying);
        self.next.set_enabled(match step {
            Step::Language => self.language().is_some(),
            Step::Voice => selection(&self.picks[1]).is_some(),
            Step::Agent | Step::Review => plan.is_some(),
            Step::Applying => false,
            _ => true,
        });
        theme::repaint(&self.window);
    }

    pub fn event(
        &self,
        evt: nwg::Event,
        data: nwg::EventData,
        h: nwg::ControlHandle,
        s: &Snapshot,
    ) -> Option<Command> {
        use nwg::Event::*;
        let step = self.step.get();
        if evt == OnWindowClose && h == self.window {
            if let nwg::EventData::OnWindowClose(d) = data {
                d.close(false);
            }
            return (step != Step::Applying).then_some(Command::Close);
        }
        if step == Step::Applying {
            return None;
        }
        if evt == OnTextInput && h == self.custom && step == Step::Language {
            self.voices(s, &selection(&self.picks[1]).unwrap_or_default());
            self.next.set_enabled(self.language().is_some());
            return None;
        }
        if evt == OnComboxBoxSelection {
            if h == self.picks[0] {
                self.voices(s, &selection(&self.picks[1]).unwrap_or_default());
            }
            self.show(step, s);
            return None;
        }
        if evt != OnButtonClick {
            return None;
        }
        if h == self.cancel || (h == self.next && step == Step::Complete) {
            return Some(Command::Close);
        }
        if h == self.quick_piper || h == self.quick_system {
            let index = self.picks[0]
                .collection()
                .iter()
                .position(|x| x.id == "English");
            self.picks[0].set_selection(index);
            self.voices(
                s,
                if h == self.quick_piper {
                    "piper"
                } else {
                    "system"
                },
            );
            self.picks[3].set_selection(Some(0));
            self.picks[4].set_selection(Some(0));
            self.quick.set(true);
            self.show(Step::Review, s);
            self.next.set_focus();
        } else if h == self.folder {
            let mut dlg = nwg::FileDialog::default();
            match nwg::FileDialog::builder()
                .action(nwg::FileDialogAction::OpenDirectory)
                .title(self.lang.t("Choose project folder", "Proje klasörü seç"))
                .build(&mut dlg)
            {
                Ok(()) if dlg.run(Some(&self.window)) => {
                    if let Ok(path) = dlg.get_selected_item() {
                        self.project.replace(Some(path.into()));
                    }
                }
                Err(e) => {
                    nwg::modal_error_message(&self.window, "Jarvis Line", &e.to_string());
                }
                _ => (),
            }
            self.show(step, s);
        } else if h == self.copy {
            if let Some(guide) = self.guide.borrow().as_ref() {
                match clipboard_win::set_clipboard_string(&guide.text) {
                    Ok(()) => self.intro.set_text(self.lang.t(
                        "Instructions copied. Paste them into the file below.",
                        "Talimatlar kopyalandı. Aşağıdaki dosyaya yapıştır.",
                    )),
                    Err(e) => {
                        nwg::modal_error_message(&self.window, "Jarvis Line", &e.to_string());
                    }
                }
            }
        } else if h == self.back {
            self.show(
                match step {
                    Step::Review if self.quick.get() => Step::Welcome,
                    Step::Review => Step::Agent,
                    Step::Agent => Step::Speech,
                    Step::Speech => Step::Voice,
                    Step::Voice => Step::Language,
                    _ => Step::Welcome,
                },
                s,
            );
            self.next.set_focus();
        } else if h == self.next {
            if step == Step::Review {
                let plan = self.plan(s)?;
                let consent =
                    plan.download && confirm_download(&self.window, &plan.settings.tts, self.lang);
                let request = plan.request(consent).ok()?;
                self.show(Step::Applying, s);
                return Some(Command::Apply(request));
            }
            self.show(
                match step {
                    Step::Welcome => {
                        self.quick.set(false);
                        Step::Language
                    }
                    Step::Language => Step::Voice,
                    Step::Voice => Step::Speech,
                    Step::Speech => Step::Agent,
                    Step::Agent => Step::Review,
                    _ => return None,
                },
                s,
            );
            self.next.set_focus();
        }
        None
    }

    pub fn finished(&self, result: &Result<Option<String>, String>, s: &Snapshot) {
        let output = result.as_ref().ok().and_then(|r| r.as_ref());
        let guide = output
            .and_then(|text| serde_json::from_str::<Value>(text).ok())
            .and_then(|json| serde_json::from_value(json["instruction"].clone()).ok());
        self.guide.replace(guide);
        if let Err(e) = result {
            self.show(Step::Review, s);
            nwg::modal_error_message(&self.window, "Jarvis Line", e);
        } else {
            self.show(Step::Complete, s);
            if self.guide.borrow().is_none() {
                self.intro.set_text(self.lang.t(
                    "Settings were saved. Open Settings → Codex to copy the instructions.",
                    "Ayarlar kaydedildi. Talimatları kopyalamak için Ayarlar → Codex sayfasını aç.",
                ));
            }
            self.next.set_focus();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn snapshot() -> Snapshot {
        serde_json::from_value(json!({
            "version":1, "config_exists":true, "speech_enabled":false, "catalog":"fixtures",
            "current":{ "line_language":"English","tts":"system","speak_mode":"final_only",
                "speech_enabled":false,"quiet_hours":"22:00-08:00","max_spoken_chars":120,"max_queue_size":7,
                "speak_without_prefix":false,"command_editor":"","chime_volume_percent":20,"attention_enabled":true,
                "volume_percent":38,"final_chime_enabled":false },
            "backend_options":[{"id":"system","available":true,"ready":true,"requires_install":false},{"id":"piper","available":true,"ready":false,"requires_install":true}],
            "ui_options":{"line_language":["English","Turkish"],"quiet_hours":[null],"max_spoken_chars":[0],"max_queue_size":[7]},
            "status":{"watcher":{"ok":false},"audio_worker":{"running":false,"idle_ok":true},"queue_jobs":0,"codex_hook_installed":true}
        })).unwrap()
    }

    #[test]
    fn first_offer_persists_without_creating_speech_settings() {
        let local = std::env::temp_dir().join(format!(
            "jarvis-setup-offer-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        assert!(!first_offer(Some(local.clone()), true));
        assert!(!local.exists());
        assert!(first_offer(Some(local.clone()), false));
        assert!(!first_offer(Some(local.clone()), false));
        assert_eq!(
            std::fs::read_dir(local.join("Jarvis Line"))
                .unwrap()
                .count(),
            1
        );
        std::fs::remove_file(local.join("Jarvis Line/setup-assistant-offered")).unwrap();
        std::fs::remove_dir(local.join("Jarvis Line")).unwrap();
        std::fs::remove_dir(local).unwrap();
    }

    #[test]
    fn wizard_reviews_offline_settings_and_requires_explicit_hook_and_model_approval() {
        use winapi::um::winuser::{CloseDesktop, CreateDesktopW, SetThreadDesktop};
        let name: Vec<_> = format!("JarvisSetupQA-{}\0", std::process::id())
            .encode_utf16()
            .collect();
        let raw = unsafe {
            CreateDesktopW(
                name.as_ptr(),
                std::ptr::null(),
                std::ptr::null_mut(),
                0,
                0x1ff,
                std::ptr::null_mut(),
            )
        };
        assert!(!raw.is_null());
        let desktop = raw as usize;
        let result = std::thread::spawn(move || {
            assert_ne!(unsafe { SetThreadDesktop(desktop as _) }, 0);
            check_wizard();
        })
        .join();
        unsafe {
            CloseDesktop(raw);
        }
        result.unwrap();
    }

    fn check_wizard() {
        nwg::init().unwrap();
        let mut parent = nwg::Window::default();
        nwg::Window::builder()
            .flags(nwg::WindowFlags::WINDOW)
            .build(&mut parent)
            .unwrap();
        let locale = Locale::system(Some("en"));
        let a = Assistant::new(&parent, locale).unwrap();
        let center = crate::reliability::Center::new(&parent, locale).unwrap();
        let voice = crate::voice_settings::Sheet::new(&parent, locale).unwrap();
        // The bottom action row and its margin must fit inside the client area.
        for (window, bottom) in [
            (&a.window, 536),
            (&center.window, 656),
            (&voice.window, 571),
        ] {
            assert!(
                window.size().1 >= compact(bottom + 10) as u32,
                "{} clips its action row at {:?}",
                window.text(),
                window.size()
            );
        }
        let s = snapshot();
        let click = |control: &nwg::Button| {
            a.event(
                nwg::Event::OnButtonClick,
                nwg::EventData::NoData,
                control.handle,
                &s,
            )
        };
        a.open(&s, &s.inspect.current);
        assert_eq!(a.plan(&s).unwrap().settings, s.inspect.current);
        assert!(matches!(click(&a.cancel), Some(Command::Close)));
        click(&a.next);
        click(&a.next);
        click(&a.next);
        click(&a.next);
        assert!(a.toggles[1].1.visible());
        assert!(!checked(&a.toggles[1].1));
        assert!(!checked(&a.toggles[2].1));
        a.picks[4].set_selection(Some(1));
        a.show(Step::Agent, &s);
        assert!(!a.next.enabled());
        a.project
            .replace(Some(PathBuf::from(r"C:\selected project")));
        a.show(Step::Agent, &s);
        assert!(a.next.enabled());
        click(&a.next);
        assert!(a.detail.text().contains("selected project"));
        let Some(Command::Apply(request)) = click(&a.next) else {
            panic!("Offline request missing")
        };
        assert_eq!(request["install_codex_hook"], false);
        assert_eq!(request["speech_enabled"], false);
        assert_eq!(request["quiet_hours"], "22:00-08:00");
        assert_eq!(request["volume_percent"], 38);
        assert_eq!(request["install_piper"], false);
        assert_eq!(request["instruction_scope"], "project");
        assert_eq!(request["start_runtime"], false);
        assert_eq!(request["test_voice"], false);
        assert!(click(&a.cancel).is_none());
        a.finished(&Ok(Some(json!({"ok":true,"instruction":{"text":"Fixture text","filename":"AGENTS.md","scope":"project","destination":r"C:\selected project"}}).to_string())),&s);
        assert!(a.detail.text().contains(r"selected project\AGENTS.md"));
        assert!(a.copy.visible());
        assert!(matches!(click(&a.next), Some(Command::Close)));
        a.open(&s, &s.inspect.current);
        a.picks[1].set_selection(Some(1));
        check(&a.toggles[1].1, true);
        check(&a.toggles[2].1, true);
        check(&a.toggles[3].1, true);
        let plan = a.plan(&s).unwrap();
        assert!(plan.request(false).is_err());
        let enabled = plan.request(true).unwrap();
        for field in [
            "install_piper",
            "accept_piper_license",
            "install_codex_hook",
            "start_runtime",
            "test_voice",
        ] {
            assert_eq!(enabled[field], true, "{field}");
        }
        a.picks[3].set_selection(Some(2));
        assert_eq!(
            a.plan(&s).unwrap().request(true).unwrap()["install_codex_hook"],
            false
        );
        a.picks[0].set_selection(Some(1));
        a.event(
            nwg::Event::OnComboxBoxSelection,
            nwg::EventData::NoData,
            a.picks[0].handle,
            &s,
        );
        assert_eq!(selection(&a.picks[1]).as_deref(), Some("system"));
        assert_eq!(a.picks[1].collection().len(), 1);
        a.show(Step::Language, &s);
        let other = a.picks[0]
            .collection()
            .iter()
            .position(|c| c.id == OTHER)
            .unwrap();
        a.picks[0].set_selection(Some(other));
        a.custom.set_text("es");
        a.event(
            nwg::Event::OnComboxBoxSelection,
            nwg::EventData::NoData,
            a.picks[0].handle,
            &s,
        );
        assert!(!a.next.enabled());
        a.custom.set_text("Español");
        a.event(
            nwg::Event::OnTextInput,
            nwg::EventData::NoData,
            a.custom.handle,
            &s,
        );
        assert!(a.next.enabled());
        assert_eq!(a.plan(&s).unwrap().settings.line_language, "Español");
        let mut fresh = s.clone();
        fresh.inspect.config_exists = false;
        a.open(&fresh, &fresh.inspect.current);
        assert!(a.quick_piper.visible() && a.quick_system.visible());
        a.event(
            nwg::Event::OnButtonClick,
            nwg::EventData::NoData,
            a.quick_piper.handle,
            &fresh,
        );
        assert!(a.quick.get() && a.step.get() == Step::Review);
        assert!(a.detail.text().contains("license approval"));
        assert!(a.plan(&fresh).unwrap().request(false).is_err());
    }
}
