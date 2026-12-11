#![windows_subsystem = "windows"]

mod runtime;
mod theme;
mod view;
mod window;

use native_windows_gui as nwg;
use runtime::{Runtime, Settings, Snapshot};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::mpsc::{channel, Receiver, Sender};
use view::{choices, selection, Choice, Locale, View};

enum Action {
    Refresh,
    Save(Settings, bool),
    FirstRunPiper(Settings, bool),
    Listen(bool),
    Hook(bool),
    Test(String),
    Copy(String),
}

#[derive(Default, serde::Deserialize)]
#[serde(default)]
struct Preferences {
    ui_language: Option<String>,
    first_run_piper: bool,
}

impl Preferences {
    fn load() -> Self {
        std::env::current_exe()
            .ok()
            .and_then(|mut path| {
                path.set_file_name("desktop.json");
                let contents = std::fs::read(path).ok()?;
                serde_json::from_slice(&contents).ok()
            })
            .unwrap_or_default()
    }
}

struct Reply {
    action: Action,
    result: Result<Option<String>, String>,
    snapshot: Option<Result<Snapshot, String>>,
}

struct App {
    ui: View,
    lang: Locale,
    offer_piper: Cell<bool>,
    runtime: Runtime,
    state: RefCell<Option<Snapshot>>,
    busy: Cell<bool>,
    tx: Sender<Reply>,
    rx: Receiver<Reply>,
}

impl App {
    fn line<'a>(&self, en: &'a str, tr: &'a str) -> &'a str {
        self.lang.t(en, tr)
    }

    fn launch(&self, action: Action) {
        if self.busy.replace(true) {
            return;
        }
        self.enable();
        self.ui.message.set_text(match &action {
            Action::Save(_, true) | Action::FirstRunPiper(_, true) => self.line(
                "Downloading and verifying the voice…",
                "Ses modeli indiriliyor ve doğrulanıyor…",
            ),
            Action::Test(_) => self.line("Playing the voice sample…", "Örnek ses oynatılıyor…"),
            _ => self.line("Working…", "İşlem sürüyor…"),
        });
        let runtime = self.runtime.clone();
        let tx = self.tx.clone();
        let notice = self.ui.notice.sender();
        std::thread::spawn(move || {
            let result = match &action {
                Action::Refresh => Ok(None),
                Action::Save(s, consent) => runtime.save(s, *consent).map(|_| None),
                Action::FirstRunPiper(s, consent) => runtime
                    .save(s, *consent)
                    .and_then(|_| runtime.listen(true))
                    .map(|_| None),
                Action::Listen(start) => runtime.listen(*start).map(|_| None),
                Action::Hook(on) => runtime.connect(*on).map(|_| None),
                Action::Test(lang) => runtime.test_voice(lang).map(|_| None),
                Action::Copy(lang) => runtime.instructions(lang).map(Some),
            };
            let snapshot = match action {
                Action::Copy(_) | Action::Test(_) => None,
                _ => Some(runtime.read()),
            };
            if tx
                .send(Reply {
                    action,
                    result,
                    snapshot,
                })
                .is_ok()
            {
                notice.notice();
            }
        });
    }

    fn values(&self) -> Option<Settings> {
        Some(Settings {
            line_language: selection(&self.ui.language)?,
            tts: selection(&self.ui.voice)?,
            speak_mode: selection(&self.ui.mode)?,
            attention_enabled: self.ui.attention.check_state() == nwg::CheckBoxState::Checked,
        })
    }

    fn enable(&self) {
        let state = self.state.borrow();
        let values = self.values();
        let ready = !self.busy.get();
        let editable = ready && state.is_some();
        self.ui.language.set_enabled(editable);
        self.ui.voice.set_enabled(editable);
        self.ui.mode.set_enabled(editable);
        self.ui.attention.set_enabled(editable);
        let saved = state.as_ref().is_some_and(|s| {
            s.inspect.config_exists && values.as_ref() == Some(&s.inspect.current)
        });
        let running = state.as_ref().is_some_and(|s| s.status.watcher.ok);
        let hooked = state
            .as_ref()
            .is_some_and(|s| s.status.codex_hook_installed);
        self.ui
            .save
            .set_enabled(editable && values.is_some() && !saved);
        self.ui.test.set_enabled(ready && saved);
        self.ui.runtime.set_enabled(ready && (saved || running));
        self.ui.hook.set_enabled(ready && (saved || hooked));
        self.ui.copy.set_enabled(ready && saved);
        self.ui.refresh.set_enabled(ready);
    }

    fn load_voice_choices(&self, s: &Snapshot, language: &str, selected: &str) {
        let rows: Vec<_> = s
            .inspect
            .backend_options
            .iter()
            .filter(|b| {
                b.available
                    && (language == "English" || !matches!(b.id.as_str(), "piper" | "kokoro"))
            })
            .map(|b| {
                let mut label = self.lang.label(&b.id);
                if b.requires_install {
                    label.push_str(self.line(" (download)", " (indir)"));
                }
                Choice {
                    id: b.id.clone(),
                    label,
                }
            })
            .collect();
        let pick = if rows.iter().any(|c| c.id == selected) {
            selected
        } else {
            "system"
        };
        choices(&self.ui.voice, rows, pick);
    }

    fn replace(&self, s: Snapshot, apply_form: bool) {
        let cfg = &s.inspect.current;
        if apply_form || self.state.borrow().is_none() {
            let lang = if s.inspect.config_exists {
                &cfg.line_language
            } else if self.offer_piper.get() {
                "English"
            } else {
                self.line("English", "Turkish")
            };
            let mut langs = s.inspect.ui_options.line_language.clone();
            if !langs.iter().any(|x| x == lang) {
                langs.push(lang.into());
            }
            choices(
                &self.ui.language,
                langs
                    .into_iter()
                    .map(|id| Choice {
                        label: self.lang.label(&id),
                        id,
                    })
                    .collect(),
                lang,
            );
            let first_voice = if self.offer_piper.get() && !s.inspect.config_exists {
                "piper"
            } else {
                &cfg.tts
            };
            self.load_voice_choices(&s, lang, first_voice);
            choices(
                &self.ui.mode,
                ["final_only", "commentary_and_final", "off"]
                    .iter()
                    .map(|&id| Choice {
                        label: self.lang.label(id),
                        id: id.into(),
                    })
                    .collect(),
                &cfg.speak_mode,
            );
            self.ui.attention.set_check_state(if cfg.attention_enabled {
                nwg::CheckBoxState::Checked
            } else {
                nwg::CheckBoxState::Unchecked
            });
        }
        let running = s.status.watcher.ok;
        let status = if running {
            self.line("Listening", "Oturumlar izleniyor")
        } else {
            self.line("Listening stopped", "Oturum takibi kapalı")
        };
        self.ui.status.set_text(status);
        self.ui.update_overview(&s, self.lang);
        self.ui.runtime.set_text(if running {
            self.line("Stop listening", "Takibi durdur")
        } else {
            self.line("Start listening", "Takibi başlat")
        });
        let installed = s.status.codex_hook_installed;
        self.ui.connected.set_text(if installed {
            self.line("Hooks registered", "Kancalar kayıtlı")
        } else {
            self.line("Hooks not registered", "Kancalar henüz kayıtlı değil")
        });
        self.ui.hook.set_text(if installed {
            self.line("Disconnect Codex", "Bağlantıyı kaldır")
        } else {
            self.line("Connect Codex", "Codex’i bağla")
        });
        *self.state.borrow_mut() = Some(s);
    }

    fn finished(&self) {
        let Ok(reply) = self.rx.try_recv() else {
            return;
        };
        let mut result = reply.result;
        if let Some(update) = reply.snapshot {
            match update {
                Ok(s) => {
                    let apply = matches!(reply.action, Action::Refresh)
                        || (matches!(reply.action, Action::Save(..) | Action::FirstRunPiper(..))
                            && result.is_ok());
                    self.replace(s, apply);
                }
                Err(e) => {
                    self.state.replace(None);
                    self.ui
                        .status
                        .set_text(self.line("Status unavailable", "Durum okunamadı"));
                    self.ui.connected.set_text("—");
                    if result.is_ok() {
                        result = Err(e);
                    }
                }
            }
        }
        if let Ok(Some(text)) = &result {
            if let Err(e) = clipboard_win::set_clipboard_string(text) {
                result = Err(e.to_string());
            }
        }
        self.busy.set(false);
        self.enable();
        if result.is_ok()
            && matches!(reply.action, Action::Refresh)
            && self.offer_piper.replace(false)
            && self
                .state
                .borrow()
                .as_ref()
                .is_some_and(|s| !s.inspect.config_exists)
            && selection(&self.ui.voice).as_deref() == Some("piper")
        {
            self.save(true);
            return;
        }
        match result {
            Err(e) => {
                self.ui.message.set_text(self.line(
                    "Operation failed. Check the details and retry.",
                    "İşlem tamamlanamadı. Ayrıntıyı kontrol edip tekrar dene.",
                ));
                nwg::modal_error_message(&self.ui.window, "Jarvis Line", &e);
            }
            Ok(_) => self.ui.message.set_text(match reply.action {
                Action::Refresh
                    if self
                        .state
                        .borrow()
                        .as_ref()
                        .is_some_and(|s| !s.inspect.config_exists) =>
                {
                    self.line(
                        "Choose a voice and save your settings to get started.",
                        "Başlamak için sesini seçip ayarlarını kaydet.",
                    )
                }
                Action::Refresh => self.line(
                    "Settings and status refreshed.",
                    "Ayarlar ve durum güncellendi.",
                ),
                Action::Save(..) => self.line("Settings saved.", "Ayarlar kaydedildi."),
                Action::FirstRunPiper(..) => self.line(
                    "Piper is ready. Listening started.",
                    "Piper hazır. Oturum takibi başlatıldı.",
                ),
                Action::Listen(true) => {
                    self.line("Listening started.", "Oturum takibi başlatıldı.")
                }
                Action::Listen(false) => {
                    self.line("Listening stopped.", "Oturum takibi durduruldu.")
                }
                Action::Hook(true) => self.line(
                    "Review the hooks in Codex, then open a new session.",
                    "Codex’te kancaları onayla, ardından yeni bir oturum aç.",
                ),
                Action::Hook(false) => self.line("Hooks removed.", "Bağlantı kaldırıldı."),
                Action::Copy(_) => self.line(
                    "Instructions copied. Paste them into AGENTS.md.",
                    "Talimat kopyalandı. AGENTS.md dosyana yapıştır.",
                ),
                Action::Test(_) => self.line("Voice test finished.", "Ses denemesi tamamlandı."),
            }),
        }
    }

    fn save(&self, first_run: bool) {
        let Some(settings) = self.values() else {
            return;
        };
        let download = self.state.borrow().as_ref().is_some_and(|s| {
            s.inspect
                .backend_options
                .iter()
                .any(|b| b.id == settings.tts && !b.ready && b.requires_install)
        });
        if download {
            let license = if settings.tts == "piper" {
                "Piper · MIT\nhttps://huggingface.co/vishalrao8/piper-jarvis-high"
            } else {
                "Kokoro · Apache-2.0\nhttps://github.com/thewh1teagle/kokoro-onnx/releases/tag/model-files-v1.0"
            };
            let question = format!(
                "{}\n\n{}",
                license,
                self.line(
                    "Accept the model license and download the English voice?",
                    "Model lisansını kabul edip İngilizce sesi indirmek istiyor musun?"
                )
            );
            let answer = nwg::modal_message(
                &self.ui.window,
                &nwg::MessageParams {
                    title: "Jarvis Line",
                    content: &question,
                    buttons: nwg::MessageButtons::YesNo,
                    icons: nwg::MessageIcons::Question,
                },
            );
            if answer != nwg::MessageChoice::Yes {
                self.ui.message.set_text(self.line(
                    "Select Save settings when you are ready to install the voice.",
                    "Sesi kurmak istediğinde Ayarları kaydet’i seç.",
                ));
                return;
            }
        }
        self.launch(if first_run {
            Action::FirstRunPiper(settings, download)
        } else {
            Action::Save(settings, download)
        });
    }

    fn event(&self, evt: nwg::Event, data: nwg::EventData, h: nwg::ControlHandle) {
        use nwg::Event::*;
        let u = &self.ui;
        if evt == OnButtonClick && (u.window_action(h) || u.navigate(h)) {
            return;
        }
        match evt {
            OnWindowClose if h == u.window => {
                if self.busy.get() {
                    if let nwg::EventData::OnWindowClose(d) = data {
                        d.close(false);
                    }
                    self.ui.message.set_text(self.line(
                        "Finishing the current operation…",
                        "Önce açık işlem tamamlanacak…",
                    ));
                } else {
                    nwg::stop_thread_dispatch();
                }
            }
            OnNotice if h == u.notice => self.finished(),
            _ if self.busy.get() => {}
            OnComboxBoxSelection if h == u.language => {
                if let (Some(s), Some(lang)) =
                    (self.state.borrow().as_ref(), selection(&u.language))
                {
                    self.load_voice_choices(
                        s,
                        &lang,
                        selection(&u.voice).as_deref().unwrap_or("system"),
                    );
                }
                self.enable();
            }
            OnComboxBoxSelection => self.enable(),
            OnButtonClick if h == u.attention => self.enable(),
            OnButtonClick if h == u.refresh => self.launch(Action::Refresh),
            OnButtonClick if h == u.save => self.save(false),
            OnButtonClick => {
                let action = {
                    let state = self.state.borrow();
                    let Some(s) = state.as_ref() else { return };
                    let lang = &s.inspect.current.line_language;
                    if h == u.runtime {
                        Action::Listen(!s.status.watcher.ok)
                    } else if h == u.hook {
                        Action::Hook(!s.status.codex_hook_installed)
                    } else if h == u.test {
                        Action::Test(lang.clone())
                    } else if h == u.copy {
                        Action::Copy(lang.clone())
                    } else {
                        return;
                    }
                };
                self.launch(action);
            }
            _ => {}
        }
    }
}

fn start() -> Result<(), String> {
    if window::activate_existing() {
        return Ok(());
    }
    // MinGW supplies the executable manifest. Establish system DPI awareness
    // before NWG creates any windows on older MinGW toolchains.
    #[cfg(target_env = "gnu")]
    #[allow(deprecated)]
    unsafe {
        nwg::set_dpi_awareness()
    };
    nwg::init().map_err(|e| e.to_string())?;
    let preferences = Preferences::load();
    let lang = Locale::system(preferences.ui_language.as_deref());
    let (tx, rx) = channel();
    let app = Rc::new(App {
        ui: View::new(lang).map_err(|e| e.to_string())?,
        lang,
        offer_piper: Cell::new(preferences.first_run_piper),
        runtime: Runtime::bundled()?,
        state: RefCell::new(None),
        busy: Cell::new(false),
        tx,
        rx,
    });
    let events = Rc::clone(&app);
    let handler = nwg::full_bind_event_handler(&app.ui.window.handle, move |evt, data, h| {
        events.event(evt, data, h)
    });
    app.ui.window.set_visible(true);
    app.launch(Action::Refresh);
    nwg::dispatch_thread_events();
    nwg::unbind_event_handler(&handler);
    Ok(())
}

fn main() {
    if let Err(e) = start() {
        nwg::error_message("Jarvis Line", &e);
    }
}
