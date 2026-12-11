#![windows_subsystem = "windows"]

mod panel;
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
    Poll(u64),
    Save(Settings, bool),
    FirstRunPiper(Settings, bool),
    Listen(bool),
    Restart,
    Repair,
    Attention(bool),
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
    panel: panel::Panel,
    lang: Locale,
    offer_piper: Cell<bool>,
    runtime: Runtime,
    state: RefCell<Option<Snapshot>>,
    form_base: RefCell<Option<Settings>>,
    busy: Cell<bool>,
    polling: Cell<bool>,
    generation: Cell<u64>,
    online: Cell<bool>,
    tx: Sender<Reply>,
    rx: Receiver<Reply>,
}

// Reconcile each control so a refresh can pick up changes from the tray or CLI
// without replacing a different setting the user is still editing.
fn merge_draft(saved: &Settings, draft: &Settings, incoming: &Settings) -> Settings {
    fn pick<T: PartialEq + Clone>(saved: &T, draft: &T, incoming: &T) -> T {
        if draft == saved {
            incoming.clone()
        } else {
            draft.clone()
        }
    }
    Settings {
        line_language: pick(
            &saved.line_language,
            &draft.line_language,
            &incoming.line_language,
        ),
        tts: pick(&saved.tts, &draft.tts, &incoming.tts),
        speak_mode: pick(&saved.speak_mode, &draft.speak_mode, &incoming.speak_mode),
        attention_enabled: pick(
            &saved.attention_enabled,
            &draft.attention_enabled,
            &incoming.attention_enabled,
        ),
        volume_percent: pick(
            &saved.volume_percent,
            &draft.volume_percent,
            &incoming.volume_percent,
        ),
        final_chime_enabled: pick(
            &saved.final_chime_enabled,
            &draft.final_chime_enabled,
            &incoming.final_chime_enabled,
        ),
    }
}

impl App {
    fn line<'a>(&self, en: &'a str, tr: &'a str) -> &'a str {
        self.lang.t(en, tr)
    }

    fn launch(&self, action: Action) {
        if matches!(action, Action::Poll(_)) {
            if self.busy.get() || self.polling.replace(true) {
                return;
            }
        } else {
            if self.busy.replace(true) {
                return;
            }
            self.generation.set(self.generation.get().wrapping_add(1));
            self.enable();
            self.ui.message.set_text(match &action {
                Action::Save(_, true) | Action::FirstRunPiper(_, true) => self.line(
                    "Downloading and verifying the voice…",
                    "Ses modeli indiriliyor ve doğrulanıyor…",
                ),
                Action::Test(_) => self.line("Playing the voice sample…", "Örnek ses oynatılıyor…"),
                _ => self.line("Working…", "İşlem sürüyor…"),
            });
        }
        let runtime = self.runtime.clone();
        let tx = self.tx.clone();
        let notice = self.ui.notice.sender();
        let baseline = if matches!(action, Action::Poll(_)) {
            self.state.borrow().clone()
        } else {
            None
        };
        std::thread::spawn(move || {
            let result = match &action {
                Action::Refresh | Action::Poll(_) => Ok(None),
                Action::Save(s, consent) => runtime.save(s, *consent).map(|_| None),
                Action::FirstRunPiper(s, consent) => runtime
                    .save(s, *consent)
                    .and_then(|_| runtime.listen(true))
                    .map(|_| None),
                Action::Listen(start) => runtime.listen(*start).map(|_| None),
                Action::Restart => runtime.restart().map(|_| None),
                Action::Repair => runtime.repair().map(|_| None),
                Action::Attention(value) => runtime.set_attention(*value).map(|_| None),
                Action::Hook(on) => runtime.connect(*on).map(|_| None),
                Action::Test(lang) => runtime.test_voice(lang).map(|_| None),
                Action::Copy(lang) => runtime.instructions(lang).map(Some),
            };
            let snapshot = match action {
                Action::Copy(_) | Action::Test(_) => None,
                Action::Poll(_) if baseline.is_some() => {
                    Some(runtime.poll(baseline.as_ref().unwrap()))
                }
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
            volume_percent: self.ui.volume_percent(),
            final_chime_enabled: self.ui.chime.check_state() == nwg::CheckBoxState::Checked,
        })
    }

    fn enable(&self) {
        let state = self.state.borrow();
        let values = self.values();
        let ready = !self.busy.get();
        let editable = ready && state.is_some() && self.online.get();
        self.ui.language.set_enabled(editable);
        self.ui.voice.set_enabled(editable);
        self.ui.mode.set_enabled(editable);
        self.ui.attention.set_enabled(editable);
        self.ui.chime.set_enabled(editable);
        self.ui.volume.set_enabled(editable);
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
        self.ui.revert.set_enabled(
            editable && values.is_some() && values.as_ref() != self.form_base.borrow().as_ref(),
        );
        self.ui.set_draft_actions(values.is_some() && !saved);
        self.ui.test.set_enabled(editable && saved);
        self.ui.runtime.set_enabled(editable && (saved || running));
        self.ui.hook.set_enabled(editable && (saved || hooked));
        self.ui.copy.set_enabled(editable && saved);
        self.ui.refresh.set_enabled(ready);
        self.update_panel(state.as_ref());
    }

    fn update_panel(&self, state: Option<&Snapshot>) {
        let mut display = panel::PanelState {
            busy: self.busy.get(),
            ..Default::default()
        };
        if let Some(s) = state {
            let cfg = &s.inspect.current;
            display.available = self.online.get() && s.inspect.config_exists;
            display.voice = self.lang.label(&cfg.tts);
            display.mode = if s.inspect.speech_enabled {
                self.lang.label(&cfg.speak_mode)
            } else {
                self.line("Speech off", "Ses kapalı").into()
            };
            display.watcher = if s.status.watcher.ok {
                self.line("Running", "Çalışıyor")
            } else {
                self.line("Stopped", "Durdu")
            }
            .into();
            display.worker = if s.status.audio_worker.running {
                self.line("Running", "Çalışıyor")
            } else if s.status.audio_worker.idle_ok {
                self.line("Idle", "Boşta")
            } else {
                self.line("Stopped", "Durdu")
            }
            .into();
            display.queue = if s.status.queue_jobs == 1 {
                self.line("1 line", "1 satır").into()
            } else {
                format!("{} {}", s.status.queue_jobs, self.line("lines", "satır"))
            };
            display.attention = cfg.attention_enabled;
            display.running = s.status.watcher.ok;
            display.hooked = s.status.codex_hook_installed;
        }
        self.panel.update(&display);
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

    fn populate(&self, s: &Snapshot, cfg: &Settings) {
        let lang = cfg.line_language.as_str();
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
        self.load_voice_choices(s, lang, &cfg.tts);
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
        self.ui.chime.set_check_state(if cfg.final_chime_enabled {
            nwg::CheckBoxState::Checked
        } else {
            nwg::CheckBoxState::Unchecked
        });
        self.ui.set_volume_percent(cfg.volume_percent);
    }

    fn replace(&self, s: Snapshot, apply_form: bool) {
        let original = self.state.borrow();
        let mut base = self.form_base.borrow_mut();
        let draft = self.values();
        let mut incoming = s.inspect.current.clone();
        if !s.inspect.config_exists {
            if let Some(previous) = base.as_ref().filter(|_| {
                original
                    .as_ref()
                    .is_some_and(|old| !old.inspect.config_exists)
            }) {
                incoming = previous.clone();
            } else if self.offer_piper.get() {
                incoming.line_language = "English".into();
                incoming.tts = "piper".into();
            } else {
                incoming.line_language = self.line("English", "Turkish").into();
            }
        }
        let target = match (apply_form, base.as_ref(), draft.as_ref()) {
            (false, Some(old), Some(draft)) => merge_draft(old, draft, &incoming),
            _ => incoming.clone(),
        };
        let populate = apply_form || original.is_none() || draft.as_ref() != Some(&target);
        let catalog_changed = original.as_ref().is_some_and(|old| old.catalog_changed(&s));
        *base = Some(incoming);
        drop(base);
        drop(original);
        if populate {
            self.populate(&s, &target);
        } else if catalog_changed {
            self.load_voice_choices(&s, &target.line_language, &target.tts);
        }
        self.online.set(true);
        let running = s.status.watcher.ok;
        let status = if running {
            self.line("Listening", "Oturumlar izleniyor")
        } else {
            self.line("Listening stopped", "Oturum takibi kapalı")
        };
        self.ui.status.set_text(status);
        self.ui.update_overview(&s, self.lang);
        self.ui.set_last_delivery(
            s.last_delivery
                .as_deref()
                .unwrap_or(self.line("No recent delivery", "Yakın zamanda seslendirme yok")),
        );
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
        if let Action::Poll(version) = reply.action {
            self.polling.set(false);
            if self.generation.get() == version && !self.busy.get() {
                match reply.snapshot {
                    Some(Ok(s)) => self.replace(s, false),
                    _ => self.unavailable(),
                }
                self.enable();
            }
            return;
        }
        let mut result = reply.result;
        if let Some(update) = reply.snapshot {
            match update {
                Ok(s) => {
                    let apply =
                        matches!(reply.action, Action::Save(..) | Action::FirstRunPiper(..))
                            && result.is_ok();
                    self.replace(s, apply);
                }
                Err(e) => {
                    self.unavailable();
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
                Action::Poll(_) => unreachable!(),
                Action::Restart => {
                    self.line("Listening restarted.", "Oturum takibi yeniden başlatıldı.")
                }
                Action::Repair => self.line("Runtime repair finished.", "Çalışma zamanı onarıldı."),
                Action::Attention(true) => {
                    self.line("Attention alerts enabled.", "Dikkat uyarıları açıldı.")
                }
                Action::Attention(false) => {
                    self.line("Attention alerts disabled.", "Dikkat uyarıları kapatıldı.")
                }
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

    fn unavailable(&self) {
        self.online.set(false);
        self.ui
            .status
            .set_text(self.line("Status unavailable", "Durum okunamadı"));
        self.ui.connected.set_text("—");
        self.ui.set_last_delivery("—");
    }

    fn panel_command(&self, id: usize) {
        let hwnd = self.ui.window.handle.hwnd().unwrap();
        use winapi::um::winuser::*;
        match id {
            panel::SETTINGS => {
                self.panel.hide();
                unsafe {
                    PostMessageW(hwnd, window::OPEN_WINDOW, 0, 0);
                }
            }
            panel::QUIT => {
                self.panel.hide();
                unsafe {
                    PostMessageW(hwnd, WM_CLOSE, 0, 0);
                }
            }
            panel::REFRESH => self.launch(Action::Poll(self.generation.get())),
            _ if !self.busy.get() && self.online.get() => {
                let action = {
                    let state = self.state.borrow();
                    let Some(s) = state.as_ref() else { return };
                    match id {
                        panel::LISTEN => Action::Listen(true),
                        panel::STOP => Action::Listen(false),
                        panel::RESTART => Action::Restart,
                        panel::REPAIR => Action::Repair,
                        panel::TEST => Action::Test(s.inspect.current.line_language.clone()),
                        panel::ATTENTION => Action::Attention(!s.inspect.current.attention_enabled),
                        panel::HOOK if !s.status.codex_hook_installed => Action::Hook(true),
                        _ => return,
                    }
                };
                self.launch(action);
            }
            _ => {}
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
            OnHorizontalScroll if h == u.volume => {
                u.update_volume_label();
                self.enable();
            }
            OnButtonClick if h == u.attention || h == u.chime => self.enable(),
            OnButtonClick if h == u.revert => {
                if let (Some(s), Some(base)) = (
                    self.state.borrow().as_ref(),
                    self.form_base.borrow().as_ref(),
                ) {
                    self.populate(s, base);
                }
                self.enable();
                u.message
                    .set_text(self.line("Changes reverted.", "Değişiklikler geri alındı."));
            }
            OnButtonClick if h == u.releases => {
                use winapi::um::{shellapi::ShellExecuteW, winuser::SW_SHOWNORMAL};
                let url: Vec<u16> = "https://github.com/reitenji/jarvis-line/releases\0"
                    .encode_utf16()
                    .collect();
                let null = std::ptr::null();
                if unsafe {
                    ShellExecuteW(
                        u.window.handle.hwnd().unwrap(),
                        null,
                        url.as_ptr(),
                        null,
                        null,
                        SW_SHOWNORMAL,
                    )
                } as isize
                    <= 32
                {
                    u.message.set_text(self.line(
                        "The releases page could not be opened.",
                        "Sürümler sayfası açılamadı.",
                    ));
                }
            }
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
    let ui = View::new(lang).map_err(|e| e.to_string())?;
    let hwnd = ui.window.handle.hwnd().unwrap();
    let panel = panel::Panel::new(hwnd, lang).map_err(|e| e.to_string())?;
    let app = Rc::new(App {
        ui,
        panel,
        lang,
        offer_piper: Cell::new(preferences.first_run_piper),
        runtime: Runtime::bundled()?,
        state: RefCell::new(None),
        form_base: RefCell::new(None),
        busy: Cell::new(false),
        generation: Cell::new(0),
        polling: Cell::new(false),
        online: Cell::new(false),
        tx,
        rx,
    });
    let events = Rc::clone(&app);
    let handler = nwg::full_bind_event_handler(&app.ui.window.handle, move |evt, data, h| {
        events.event(evt, data, h)
    });
    use winapi::um::winuser::{KillTimer, SetTimer, WM_TIMER};
    const STATUS_TIMER: usize = 0x434a;
    let events = Rc::clone(&app);
    let tray =
        nwg::bind_raw_event_handler(
            &app.ui.window.handle,
            0x10026,
            move |_, msg, wp, _| match msg {
                panel::TOGGLE => {
                    if wp == 1 {
                        events.panel.toggle_from_keyboard();
                    } else {
                        events.panel.toggle();
                    }
                    if events.panel.visible() {
                        events.launch(Action::Poll(events.generation.get()));
                    }
                    Some(0)
                }
                panel::COMMAND => {
                    events.panel_command(wp);
                    Some(0)
                }
                WM_TIMER if wp == STATUS_TIMER => {
                    if events.panel.visible()
                        || (events.ui.window.visible()
                            && matches!(
                                events.ui.page(),
                                theme::Page::General | theme::Page::Reliability
                            ))
                    {
                        events.launch(Action::Poll(events.generation.get()));
                    }
                    Some(0)
                }
                _ => None,
            },
        )
        .map_err(|e| e.to_string())?;
    unsafe {
        SetTimer(hwnd, STATUS_TIMER, 5000, None);
    }
    app.ui.window.set_visible(true);
    app.launch(Action::Refresh);
    nwg::dispatch_thread_events();
    unsafe {
        KillTimer(hwnd, STATUS_TIMER);
    }
    let _ = nwg::unbind_raw_event_handler(&tray);
    nwg::unbind_event_handler(&handler);
    Ok(())
}

fn main() {
    if let Err(e) = start() {
        nwg::error_message("Jarvis Line", &e);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refresh_updates_untouched_fields_and_preserves_local_edits() {
        let saved = Settings {
            line_language: "English".into(),
            tts: "piper".into(),
            speak_mode: "final_only".into(),
            attention_enabled: true,
            volume_percent: 70,
            final_chime_enabled: true,
        };
        let mut draft = saved.clone();
        draft.volume_percent = 65;
        draft.speak_mode = "commentary_and_final".into();
        let mut external = saved.clone();
        external.attention_enabled = false;
        external.volume_percent = 40;
        let reconciled = merge_draft(&saved, &draft, &external);
        assert_eq!(reconciled.volume_percent, 65);
        assert_eq!(reconciled.speak_mode, "commentary_and_final");
        assert!(!reconciled.attention_enabled);
        assert_eq!(reconciled.tts, "piper");
    }
}
