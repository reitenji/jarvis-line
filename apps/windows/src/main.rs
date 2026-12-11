#![windows_subsystem = "windows"]

mod general;
mod maintenance;
mod panel;
mod reliability;
mod runtime;
mod setup;
mod theme;
mod view;
mod voice_settings;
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
    Setup(serde_json::Value),
    Voice(voice_settings::Operation),
    Listen(bool),
    Restart,
    CheckUpdate,
    Diagnostics(Option<&'static str>),
    Storage(bool),
    RemovalReview,
    RemoveData(general::Removal, serde_json::Value),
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
    maintenance_monitor: maintenance::Monitor,
    center: reliability::Center,
    ui: View,
    panel: panel::Panel,
    assistant: setup::Assistant,
    voice_sheet: voice_settings::Sheet,
    lang: Locale,
    prefer_piper: bool,
    first_inspection: Cell<bool>,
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
        maintenance: runtime::Maintenance {
            update_check_enabled: pick(
                &saved.maintenance.update_check_enabled,
                &draft.maintenance.update_check_enabled,
                &incoming.maintenance.update_check_enabled,
            ),
            update_check_interval_hours: pick(
                &saved.maintenance.update_check_interval_hours,
                &draft.maintenance.update_check_interval_hours,
                &incoming.maintenance.update_check_interval_hours,
            ),
            cleanup_enabled: pick(
                &saved.maintenance.cleanup_enabled,
                &draft.maintenance.cleanup_enabled,
                &incoming.maintenance.cleanup_enabled,
            ),
            cleanup_interval_hours: pick(
                &saved.maintenance.cleanup_interval_hours,
                &draft.maintenance.cleanup_interval_hours,
                &incoming.maintenance.cleanup_interval_hours,
            ),
        },
        line_language: pick(
            &saved.line_language,
            &draft.line_language,
            &incoming.line_language,
        ),
        tts: pick(&saved.tts, &draft.tts, &incoming.tts),
        speak_mode: pick(&saved.speak_mode, &draft.speak_mode, &incoming.speak_mode),
        speech_enabled: pick(
            &saved.speech_enabled,
            &draft.speech_enabled,
            &incoming.speech_enabled,
        ),
        quiet_hours: pick(
            &saved.quiet_hours,
            &draft.quiet_hours,
            &incoming.quiet_hours,
        ),
        max_spoken_chars: pick(
            &saved.max_spoken_chars,
            &draft.max_spoken_chars,
            &incoming.max_spoken_chars,
        ),
        chime_volume_percent: pick(
            &saved.chime_volume_percent,
            &draft.chime_volume_percent,
            &incoming.chime_volume_percent,
        ),
        max_queue_size: pick(
            &saved.max_queue_size,
            &draft.max_queue_size,
            &incoming.max_queue_size,
        ),
        speak_without_prefix: pick(
            &saved.speak_without_prefix,
            &draft.speak_without_prefix,
            &incoming.speak_without_prefix,
        ),
        command_editor: pick(
            &saved.command_editor,
            &draft.command_editor,
            &incoming.command_editor,
        ),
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
                Action::Save(_, true) => self.line(
                    "Downloading and verifying the voice…",
                    "Ses modeli indiriliyor ve doğrulanıyor…",
                ),
                Action::Test(_) => self.line("Playing the voice sample…", "Örnek ses oynatılıyor…"),
                Action::CheckUpdate => {
                    self.line("Checking for updates…", "Güncellemeler denetleniyor…")
                }
                _ => self.line("Working…", "İşlem sürüyor…"),
            });
        }
        let runtime = self.runtime.clone();
        let locale = self.lang;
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
                Action::Setup(plan) => runtime.apply_setup(plan.clone()).map(Some),
                Action::Voice(op) => op.run(&runtime).map(Some),
                Action::Listen(start) => runtime.listen(*start).map(|_| None),
                Action::Restart => runtime.restart().map(|_| None),
                Action::Diagnostics(op) => runtime.diagnostics(*op).map(Some),
                Action::Storage(clean) => runtime.storage(*clean).map(Some),
                Action::RemovalReview => runtime
                    .run(&["voice", "uninstall-data", "--review", "--json"], None)
                    .map(Some),
                Action::RemoveData(_, review) => runtime
                    .run(
                        &["voice", "uninstall-data", "--yes", "--stdin", "--json"],
                        Some(serde_json::json!({"review":review})),
                    )
                    .map(Some),
                Action::CheckUpdate => runtime.check_update().map(|(latest, available)| {
                    Some(maintenance::release_label(locale, &latest, available))
                }),
                Action::Repair => runtime.repair().map(|_| None),
                Action::Attention(value) => runtime.set_attention(*value).map(|_| None),
                Action::Hook(on) => runtime.connect(*on).map(|_| None),
                Action::Test(lang) => runtime.test_voice(lang).map(|_| None),
                Action::Copy(lang) => runtime.instructions(lang).map(Some),
            };
            let snapshot = match action {
                Action::Copy(_)
                | Action::Test(_)
                | Action::CheckUpdate
                | Action::RemovalReview
                | Action::RemoveData(..) => None,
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
            maintenance: runtime::Maintenance {
                update_check_enabled: self.ui.auto_update.check_state()
                    == nwg::CheckBoxState::Checked,
                update_check_interval_hours: selection(&self.ui.update_interval)?.parse().ok()?,
                cleanup_enabled: self.ui.auto_cleanup.check_state() == nwg::CheckBoxState::Checked,
                cleanup_interval_hours: selection(&self.ui.cleanup_interval)?.parse().ok()?,
            },
            line_language: selection(&self.ui.language)?,
            tts: selection(&self.ui.voice)?,
            speak_mode: selection(&self.ui.mode)?,
            speech_enabled: self.ui.speech_enabled.check_state() == nwg::CheckBoxState::Checked,
            quiet_hours: selection(&self.ui.quiet_hours)?,
            max_spoken_chars: selection(&self.ui.spoken_length)?.parse().ok()?,
            chime_volume_percent: self.ui.chime_volume.pos().min(100) as u8,
            max_queue_size: selection(&self.ui.queue_size)?.parse().ok()?,
            speak_without_prefix: self.ui.speak_without_prefix.check_state()
                == nwg::CheckBoxState::Checked,
            command_editor: self.ui.command_editor.text(),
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
        let speech = editable
            && values
                .as_ref()
                .is_some_and(|v| v.speech_enabled && v.speak_mode != "off");
        self.ui.speech_enabled.set_enabled(editable);
        self.ui.quiet_hours.set_enabled(editable);
        self.ui.spoken_length.set_enabled(editable);
        self.ui.queue_size.set_enabled(editable);
        self.ui.speak_without_prefix.set_enabled(editable);
        self.ui.command_editor.set_enabled(editable);
        self.ui.choose_command.set_enabled(editable);
        self.ui.attention.set_enabled(speech);
        self.ui.chime.set_enabled(speech);
        self.ui
            .chime_volume
            .set_enabled(speech && self.ui.chime.check_state() == nwg::CheckBoxState::Checked);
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
        self.ui.voice_options.set_enabled(editable && saved);
        self.ui.runtime.set_enabled(editable && (saved || running));
        self.ui.hook.set_enabled(editable && (saved || hooked));
        self.ui.copy.set_enabled(editable && saved);
        self.ui.refresh.set_enabled(ready);
        self.ui.setup.set_enabled(editable);
        let dirty = values.as_ref() != self.form_base.borrow().as_ref();
        self.ui.remove.set_enabled(ready && !dirty);
        self.ui.check_update.set_enabled(ready);
        self.ui.auto_update.set_enabled(editable);
        self.ui.auto_cleanup.set_enabled(editable);
        self.ui.update_interval.set_enabled(
            editable && self.ui.auto_update.check_state() == nwg::CheckBoxState::Checked,
        );
        self.ui.cleanup_interval.set_enabled(
            editable && self.ui.auto_cleanup.check_state() == nwg::CheckBoxState::Checked,
        );
        self.ui
            .reliability_details
            .set_enabled(ready && state.is_some());
        self.ui.review_storage.set_enabled(ready && state.is_some());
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
                (b.available || b.id == "command")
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
        let m = &cfg.maintenance;
        let checked = |on| {
            if on {
                nwg::CheckBoxState::Checked
            } else {
                nwg::CheckBoxState::Unchecked
            }
        };
        self.ui
            .auto_update
            .set_check_state(checked(m.update_check_enabled));
        self.ui
            .auto_cleanup
            .set_check_state(checked(m.cleanup_enabled));
        for (control, value, options) in [
            (
                &self.ui.update_interval,
                m.update_check_interval_hours,
                &[6, 12, 24, 48, 168][..],
            ),
            (
                &self.ui.cleanup_interval,
                m.cleanup_interval_hours,
                &[24, 168][..],
            ),
        ] {
            let mut hours = options.to_vec();
            if !hours.contains(&value) {
                hours.push(value);
            }
            let rows = hours
                .into_iter()
                .map(|n| Choice {
                    id: n.to_string(),
                    label: match n {
                        24 => self.line("Daily", "Her gün").into(),
                        168 => self.line("Weekly", "Her hafta").into(),
                        _ => format!("{n} {}", self.line("hours", "saat")),
                    },
                })
                .collect();
            choices(control, rows, &value.to_string());
        }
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
        let options = &s.inspect.ui_options;
        let mut sizes = options.max_queue_size.clone();
        if !sizes.contains(&cfg.max_queue_size) {
            sizes.push(cfg.max_queue_size);
        }
        choices(
            &self.ui.queue_size,
            sizes
                .into_iter()
                .map(|size| Choice {
                    label: format!("{} {}", size, self.line("lines", "satır")),
                    id: size.to_string(),
                })
                .collect(),
            &cfg.max_queue_size.to_string(),
        );
        self.ui
            .speak_without_prefix
            .set_check_state(if cfg.speak_without_prefix {
                nwg::CheckBoxState::Checked
            } else {
                nwg::CheckBoxState::Unchecked
            });
        if self.ui.command_editor.text() != cfg.command_editor {
            self.ui.command_editor.set_text(&cfg.command_editor);
        }
        let mut hours: Vec<String> = options
            .quiet_hours
            .iter()
            .map(|s| s.clone().unwrap_or_default())
            .collect();
        if !hours.contains(&cfg.quiet_hours) {
            hours.push(cfg.quiet_hours.clone());
        }
        choices(
            &self.ui.quiet_hours,
            hours
                .into_iter()
                .map(|id| Choice {
                    label: if id.is_empty() {
                        self.lang.label("off")
                    } else {
                        id.clone()
                    },
                    id,
                })
                .collect(),
            &cfg.quiet_hours,
        );
        let mut lengths = options.max_spoken_chars.clone();
        if !lengths.contains(&cfg.max_spoken_chars) {
            lengths.push(cfg.max_spoken_chars);
        }
        choices(
            &self.ui.spoken_length,
            lengths
                .into_iter()
                .map(|length| Choice {
                    label: if length == 0 {
                        self.line("Unlimited", "Sınırsız").to_string()
                    } else {
                        format!("{} {}", length, self.line("characters", "karakter"))
                    },
                    id: length.to_string(),
                })
                .collect(),
            &cfg.max_spoken_chars.to_string(),
        );
        self.ui
            .speech_enabled
            .set_check_state(if cfg.speech_enabled {
                nwg::CheckBoxState::Checked
            } else {
                nwg::CheckBoxState::Unchecked
            });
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
        self.ui
            .set_volume_percents(cfg.volume_percent, cfg.chime_volume_percent);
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
            } else if self.prefer_piper {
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
            self.line("App hooks registered", "Uygulama kancaları kayıtlı")
        } else {
            self.line("No direct app hooks", "Doğrudan uygulama kancası yok")
        });
        self.ui.hook.set_text(if installed {
            self.line("Disconnect Codex", "Bağlantıyı kaldır")
        } else {
            self.line("Connect Codex", "Codex’i bağla")
        });
        self.ui.general_hook.set_text(&self.ui.connected.text());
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
                    let apply = matches!(reply.action, Action::Save(..)) && result.is_ok();
                    self.replace(s, apply);
                }
                Err(e) => {
                    self.unavailable();
                    if result.is_ok() && !matches!(reply.action, Action::Setup(..)) {
                        result = Err(e);
                    }
                }
            }
        }
        if matches!(reply.action, Action::CheckUpdate) {
            self.ui.update_status.set_text(match &result {
                Ok(Some(summary)) => summary,
                _ => self.line("Check failed", "Denetim başarısız"),
            });
        } else if let (Action::Copy(_), Ok(Some(text))) = (&reply.action, &result) {
            if let Err(e) = clipboard_win::set_clipboard_string(text) {
                result = Err(e.to_string());
            }
        }
        self.busy.set(false);
        // Dialog actions may return before the regular completion message.
        self.ui.message.set_text("");
        self.enable();
        if matches!(reply.action, Action::RemovalReview) {
            if !self.ui.window.visible() {
                self.ui
                    .message
                    .set_text(self.line("Removal cancelled.", "Kaldırma iptal edildi."));
                return;
            }
            let review = result.as_ref().ok().and_then(|out| out.as_deref());
            match general::review(&self.ui.window, self.lang, review) {
                Ok(Some((target, Some(data)))) => self.launch(Action::RemoveData(target, data)),
                Ok(Some((target, None))) => self.finish_removal(&target),
                Ok(None) => self
                    .ui
                    .message
                    .set_text(self.line("Removal cancelled.", "Kaldırma iptal edildi.")),
                Err(e) => {
                    nwg::modal_error_message(&self.ui.window, "Jarvis Line", &e.to_string());
                }
            }
            return;
        }
        if let Action::RemoveData(target, _) = &reply.action {
            if let Ok(Some(text)) = &result {
                if serde_json::from_str::<serde_json::Value>(text).is_ok_and(|v| v["ok"] == true) {
                    self.finish_removal(target);
                    return;
                }
                result = Err(self
                    .line(
                        "Data removal could not be verified.",
                        "Verilerin kaldırılması doğrulanamadı.",
                    )
                    .into());
            }
        }
        if let Action::Diagnostics(_) = reply.action {
            let report = result.as_ref().map_err(Clone::clone).and_then(|text| {
                serde_json::from_str::<reliability::Report>(text.as_deref().unwrap_or(""))
                    .map_err(|e| e.to_string())
            });
            match report {
                Ok(report) => self.center.display(&report),
                Err(e) => {
                    self.center.failed();
                    if self.center.window.visible() {
                        nwg::modal_error_message(&self.center.window, "Reliability Center", &e);
                    }
                }
            }
            return;
        }
        if let (Action::Storage(clean), Ok(Some(text))) = (&reply.action, &result) {
            match serde_json::from_str::<reliability::Storage>(text) {
                Ok(storage) => {
                    if self.ui.window.visible()
                        && storage.review(&self.ui.window, *clean, self.lang)
                    {
                        self.launch(Action::Storage(true));
                    }
                    return;
                }
                Err(e) => result = Err(e.to_string()),
            }
        }
        if matches!(reply.action, Action::Voice(..)) {
            self.voice_sheet.finished(&result);
            return;
        }
        if matches!(reply.action, Action::Setup(..)) {
            if let Some(s) = self.state.borrow().as_ref() {
                self.assistant.finished(&result, s);
            }
            self.ui.message.set_text(if result.is_ok() {
                self.line("Setup complete.", "Kurulum tamamlandı.")
            } else {
                self.line("Review the setup result.", "Kurulum sonucunu incele.")
            });
            return;
        }
        if result.is_ok()
            && matches!(reply.action, Action::Refresh)
            && self.first_inspection.replace(false)
            && self.ui.window.visible()
            && self.state.borrow().as_ref().is_some_and(|s| {
                setup::first_offer(
                    std::env::var_os("LOCALAPPDATA").map(Into::into),
                    s.inspect.config_exists,
                )
            })
        {
            self.open_assistant();
            return;
        }
        match result {
            Err(e) => {
                self.ui.message.set_text(self.line(
                    "Operation failed. Check the details and retry.",
                    "İşlem tamamlanamadı. Ayrıntıyı kontrol edip tekrar dene.",
                ));
                if self.ui.window.visible() {
                    nwg::modal_error_message(&self.ui.window, "Jarvis Line", &e);
                } else {
                    self.ui.message.set_text(&e);
                }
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
                Action::CheckUpdate => {
                    self.line("Update check complete.", "Sürüm denetimi tamamlandı.")
                }
                Action::Diagnostics(_)
                | Action::Storage(_)
                | Action::RemovalReview
                | Action::RemoveData(..) => "",
                Action::Attention(true) => {
                    self.line("Attention alerts enabled.", "Dikkat uyarıları açıldı.")
                }
                Action::Attention(false) => {
                    self.line("Attention alerts disabled.", "Dikkat uyarıları kapatıldı.")
                }
                Action::Save(..) => self.line("Settings saved.", "Ayarlar kaydedildi."),
                Action::Setup(..) | Action::Voice(..) => unreachable!(),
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
        self.ui.general_hook.set_text("—");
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

    fn open_assistant(&self) {
        if let (Some(s), Some(initial)) = (
            self.state.borrow().as_ref(),
            self.form_base.borrow().as_ref(),
        ) {
            self.panel.hide();
            self.assistant.open(s, initial);
            self.ui.window.set_enabled(false);
        }
    }

    fn finish_removal(&self, target: &general::Removal) {
        match general::finish(&self.ui.window, self.lang, target) {
            Ok(()) => nwg::stop_thread_dispatch(),
            Err(e) => {
                nwg::modal_error_message(&self.ui.window, "Jarvis Line", &e.to_string());
            }
        }
    }

    fn setup_event(&self, evt: nwg::Event, data: nwg::EventData, h: nwg::ControlHandle) {
        // Creating, showing and hiding controls can send synchronous messages.
        // Dispatch only input and let the runtime callback own worker completion.
        if !matches!(
            evt,
            nwg::Event::OnWindowClose
                | nwg::Event::OnButtonClick
                | nwg::Event::OnComboxBoxSelection
                | nwg::Event::OnTextInput
        ) {
            return;
        }
        let snapshot = self.state.borrow().clone();
        let action = snapshot
            .as_ref()
            .and_then(|s| self.assistant.event(evt, data, h, s));
        match action {
            Some(setup::Command::Close) => {
                self.ui.window.set_enabled(true);
                self.assistant.window.set_visible(false);
                self.ui.setup.set_focus();
            }
            Some(setup::Command::Apply(plan)) => self.launch(Action::Setup(plan)),
            None => {}
        }
    }

    fn save(&self) {
        let Some(settings) = self.values() else {
            return;
        };
        let download = self.state.borrow().as_ref().is_some_and(|s| {
            s.inspect
                .backend_options
                .iter()
                .any(|b| b.id == settings.tts && !b.ready && b.requires_install)
        });
        if download && !setup::confirm_download(&self.ui.window, &settings.tts, self.lang) {
            self.ui.message.set_text(self.line(
                "Select Save settings when you are ready to install the voice.",
                "Sesi kurmak istediğinde Ayarları kaydet’i seç.",
            ));
            return;
        }
        self.launch(Action::Save(settings, download));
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
            OnTextInput if h == u.command_editor => self.enable(),
            OnButtonClick if h == u.choose_command => {
                if let Err(message) = u.pick_command() {
                    nwg::modal_error_message(&u.window, "Jarvis Line", &message);
                }
            }
            OnHorizontalScroll if h == u.volume || h == u.chime_volume => {
                u.update_volume_label();
                self.enable();
            }
            OnButtonClick
                if h == u.attention
                    || h == u.chime
                    || h == u.speech_enabled
                    || h == u.speak_without_prefix =>
            {
                self.enable()
            }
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
            OnButtonClick if h == u.check_update => self.launch(Action::CheckUpdate),
            OnButtonClick if h == u.reliability_details => {
                self.center.window.set_visible(true);
                self.center.loading();
                self.launch(Action::Diagnostics(None));
            }
            OnButtonClick if h == u.review_storage => self.launch(Action::Storage(false)),
            OnButtonClick if h == u.auto_update || h == u.auto_cleanup => self.enable(),
            OnButtonClick if h == u.plugin_setup => {
                match self.runtime.plugin_commands().and_then(|commands| {
                    clipboard_win::set_clipboard_string(&commands).map_err(|e| e.to_string())
                }) {
                    Ok(()) => u.message.set_text(self.line("Paste the plugin setup into PowerShell, then review /hooks in Codex.", "Eklenti kurulumunu PowerShell’e yapıştır, ardından Codex’te /hooks’u incele.")),
                    Err(e) => { nwg::modal_error_message(&u.window, "Jarvis Line", &e); }
                }
            }
            OnButtonClick if h == u.save => self.save(),
            OnButtonClick if h == u.setup => self.open_assistant(),
            OnButtonClick if h == u.voice_options => {
                self.panel.hide();
                self.ui.window.set_enabled(false);
                self.voice_sheet.open();
                self.launch(Action::Voice(voice_settings::Operation::Read));
            }
            OnButtonClick if h == u.taskbar => {
                let visible = u.taskbar.check_state() == nwg::CheckBoxState::Checked;
                match general::save_taskbar(visible) {
                    Ok(()) => window::show_taskbar(&u.window, visible),
                    Err(e) => {
                        u.taskbar.set_check_state(if visible {
                            nwg::CheckBoxState::Unchecked
                        } else {
                            nwg::CheckBoxState::Checked
                        });
                        nwg::modal_error_message(&u.window, "Jarvis Line", &e.to_string());
                    }
                }
            }
            OnButtonClick if h == u.remove => self.launch(Action::RemovalReview),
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

fn start(tray_only: bool) -> Result<(), String> {
    if window::activate_existing(!tray_only) {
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
    let show_taskbar = general::shows_taskbar();
    ui.taskbar.set_check_state(if show_taskbar {
        nwg::CheckBoxState::Checked
    } else {
        nwg::CheckBoxState::Unchecked
    });
    window::show_taskbar(&ui.window, show_taskbar);
    let hwnd = ui.window.handle.hwnd().unwrap();
    let panel = panel::Panel::new(hwnd, lang).map_err(|e| e.to_string())?;
    let assistant = setup::Assistant::new(&ui.window, lang).map_err(|e| e.to_string())?;
    let voice_sheet = voice_settings::Sheet::new(&ui.window, lang).map_err(|e| e.to_string())?;
    let app = Rc::new(App {
        maintenance_monitor: maintenance::Monitor::default(),
        center: reliability::Center::new(&ui.window, lang).map_err(|e| e.to_string())?,
        ui,
        panel,
        assistant,
        voice_sheet,
        lang,
        prefer_piper: preferences.first_run_piper,
        first_inspection: Cell::new(!tray_only),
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
    let events = Rc::clone(&app);
    let setup_handler =
        nwg::full_bind_event_handler(&app.assistant.window.handle, move |evt, data, h| {
            events.setup_event(evt, data, h);
        });
    let events = Rc::clone(&app);
    let center_handler =
        nwg::full_bind_event_handler(&app.center.window.handle, move |evt, data, h| {
            if evt == nwg::Event::OnWindowClose && h == events.center.window.handle {
                if let nwg::EventData::OnWindowClose(close) = data {
                    close.close(false);
                }
                events.center.window.set_visible(false);
            } else if evt == nwg::Event::OnButtonClick && !events.busy.get() {
                if let Some(key) = events.center.button(h) {
                    if key.ends_with("-file") {
                        if let Err(e) = events.runtime.open_file(key) {
                            nwg::modal_error_message(&events.center.window, "Jarvis Line", &e);
                        }
                    } else {
                        events.center.loading();
                        events.launch(Action::Diagnostics((key != "refresh").then_some(key)));
                    }
                }
            }
        });
    let events = Rc::clone(&app);
    let voice_handler =
        nwg::full_bind_event_handler(&app.voice_sheet.window.handle, move |evt, data, h| {
            if !matches!(
                evt,
                nwg::Event::OnWindowClose
                    | nwg::Event::OnButtonClick
                    | nwg::Event::OnComboxBoxSelection
            ) {
                return;
            }
            if events.busy.get() && evt != nwg::Event::OnWindowClose {
                return;
            }
            if let Some(op) = events.voice_sheet.event(evt, data, h) {
                events.voice_sheet.start();
                events.launch(Action::Voice(op));
            } else if !events.voice_sheet.window.visible() {
                events.ui.window.set_enabled(true);
                events.ui.voice_options.set_focus();
            }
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
                    events.maintenance_monitor.tick(&events);
                    if !events.assistant.window.visible()
                        && (events.panel.visible()
                            || (events.ui.window.visible()
                                && matches!(
                                    events.ui.page(),
                                    theme::Page::General | theme::Page::Reliability
                                )))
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
    if !tray_only {
        app.ui.window.set_visible(true);
    }
    app.launch(Action::Refresh);
    nwg::dispatch_thread_events();
    unsafe {
        KillTimer(hwnd, STATUS_TIMER);
    }
    let _ = nwg::unbind_raw_event_handler(&tray);
    nwg::unbind_event_handler(&handler);
    nwg::unbind_event_handler(&setup_handler);
    nwg::unbind_event_handler(&center_handler);
    nwg::unbind_event_handler(&voice_handler);
    Ok(())
}

fn main() {
    let tray_only = std::env::args_os().skip(1).any(|arg| arg == "--tray");
    if let Err(e) = start(tray_only) {
        if tray_only {
            eprintln!("{e}");
        } else {
            nwg::error_message("Jarvis Line", &e);
        }
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refresh_updates_untouched_fields_and_preserves_local_edits() {
        let saved = Settings {
            maintenance: Default::default(),
            line_language: "English".into(),
            tts: "piper".into(),
            speak_mode: "final_only".into(),
            speech_enabled: true,
            quiet_hours: String::new(),
            max_spoken_chars: 240,
            chime_volume_percent: 100,
            max_queue_size: 8,
            speak_without_prefix: false,
            command_editor: String::new(),
            attention_enabled: true,
            volume_percent: 70,
            final_chime_enabled: true,
        };
        let mut draft = saved.clone();
        draft.volume_percent = 65;
        draft.quiet_hours = "22:00-08:00".into();
        draft.chime_volume_percent = 25;
        draft.command_editor = "partial typing".into();
        draft.speak_mode = "commentary_and_final".into();
        let mut external = saved.clone();
        external.attention_enabled = false;
        external.volume_percent = 40;
        external.speech_enabled = false;
        external.max_spoken_chars = 120;
        external.max_queue_size = 4;
        external.speak_without_prefix = true;
        external.chime_volume_percent = 50;
        let reconciled = merge_draft(&saved, &draft, &external);
        assert_eq!(reconciled.volume_percent, 65);
        assert_eq!(reconciled.quiet_hours, "22:00-08:00");
        assert_eq!(reconciled.chime_volume_percent, 25);
        assert!(!reconciled.speech_enabled);
        assert_eq!(reconciled.max_spoken_chars, 120);
        assert_eq!(reconciled.max_queue_size, 4);
        assert!(reconciled.speak_without_prefix);
        assert_eq!(reconciled.command_editor, "partial typing");
        assert_eq!(reconciled.speak_mode, "commentary_and_final");
        assert!(!reconciled.attention_enabled);
        assert_eq!(reconciled.tts, "piper");
    }
}
