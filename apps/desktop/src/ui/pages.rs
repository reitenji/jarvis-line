use super::{
    Desktop,
    Form::{Integrations, Settings, Setup, Voice},
    Intent::*,
    controls::*,
    state::{Page, release_text, value_label},
};
use crate::{
    runtime::{Action as A, Assistant},
    shell,
};
use gpui::{Context, Div, prelude::*};
use serde_json::Value;

fn rows(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

const STORAGE_TITLE: &str = if cfg!(windows) {
    "Old logs"
} else {
    "Old runtime files"
};

impl Desktop {
    pub(super) fn content(&self, cx: &Context<Self>) -> Div {
        if !self.online {
            let detail = if self.error {
                self.notice.as_str()
            } else {
                "Checking the bundled speech runtime…"
            };
            return col()
                .gap_5()
                .child(hint(detail))
                .child(row().child(self.button(cx, "retry", "Retry", Run(A::Inspect))));
        }
        match self.page {
            Page::General => self.general_page(cx),
            Page::Speech => self.speech_page(cx),
            Page::Voice => self.voice_page(cx),
            Page::Updates => self.updates_page(cx),
            Page::Reliability => self.health(cx),
            Page::Advanced => self.advanced_page(cx),
            Page::Integrations => self.integrations_page(cx),
            Page::Setup => self.setup_page(cx),
            Page::Review => self.review_page(cx),
            Page::Complete => self.complete_page(cx),
            Page::Models => self.models(cx),
            Page::Library => self.library_page(cx),
            Page::Storage => self.storage_page(cx),
        }
    }

    fn general_page(&self, cx: &Context<Self>) -> Div {
        let cfg = &self.prefs.values;
        let voice = value_label("tts", &cfg["tts"]);
        let language = value_label("line_language", &cfg["line_language"]);
        let mode = if cfg["speech_enabled"] == false {
            "Speech is off".into()
        } else {
            value_label("speak_mode", &cfg["speak_mode"])
        };
        let summary = row()
            .p_4()
            .rounded_lg()
            .bg(self.palette.summary())
            .gap_3()
            .child(self.waveform("summary-wave"))
            .child(
                col()
                    .flex_1()
                    .gap_1()
                    .child(heading(format!("{voice} · {language}")))
                    .child(hint(mode)),
            )
            .child(self.primary(cx, "sample", "Test voice", Run(A::TestVoice)));

        let running = self.running();
        let sessions = self.block(
            "Assistant sessions",
            vec![
                setting(
                    "Session watcher",
                    self.status(),
                    self.button(
                        cx,
                        "listen",
                        if running {
                            "Stop listening"
                        } else {
                            "Start listening"
                        },
                        Run(A::Listen(!running)),
                    ),
                ),
                setting(
                    "Integrations",
                    "Codex, Claude Code and Antigravity",
                    self.button(cx, "connection", "Manage", Navigate(Page::Integrations)),
                ),
            ],
        );

        let application = self.block(
            "Application",
            vec![
                setting(
                    if cfg!(windows) {
                        "Show in taskbar"
                    } else {
                        "Show in Dock"
                    },
                    "",
                    self.toggle(
                        cx,
                        "taskbar",
                        "Show application icon",
                        shell::shows_taskbar(cx),
                        Taskbar,
                    ),
                ),
                setting(
                    "Voice and assistant setup",
                    "",
                    self.button(cx, "setup", "Setup Assistant", Navigate(Page::Setup)),
                ),
                setting(
                    "Background controls",
                    if shell::has_tray(cx) {
                        "Closing Settings keeps Jarvis available."
                    } else {
                        "Tray unavailable. Closing Settings quits Jarvis Line."
                    },
                    self.button(cx, "quit", "Quit manager", Quit),
                ),
            ],
        );
        col()
            .gap_5()
            .child(summary)
            .child(sessions)
            .child(application)
    }

    fn speech_page(&self, cx: &Context<Self>) -> Div {
        let notifications = self.block(
            "Notifications",
            vec![
                self.switch(cx, Settings, "speech_enabled", "Speech enabled", ""),
                self.picker(cx, Settings, "speak_mode", "Speak mode"),
                self.switch(
                    cx,
                    Settings,
                    "attention_enabled",
                    "Attention alerts",
                    "Hear requests for input or permission.",
                ),
                self.switch(cx, Settings, "final_chime_enabled", "Completion chime", ""),
                self.volume(cx, "chime_volume_percent", "Chime volume"),
            ],
        );
        let updates = self.block(
            "Spoken updates",
            vec![
                self.picker(cx, Settings, "max_spoken_chars", "Spoken length"),
                self.picker(cx, Settings, "quiet_hours", "Quiet hours"),
            ],
        );
        col()
            .gap_5()
            .child(notifications)
            .child(self.focus_settings(cx))
            .child(updates)
            .child(self.projects(cx))
    }

    fn voice_page(&self, cx: &Context<Self>) -> Div {
        let playback = self.block(
            "Playback",
            vec![
                self.picker(cx, Settings, "tts", "Voice engine"),
                self.picker(cx, Settings, "line_language", "Spoken language"),
                setting(
                    "Voice options",
                    "Settings for the saved engine",
                    self.button(cx, "manage-models", "Settings…", Navigate(Page::Models)),
                ),
                setting(
                    "Voice Library",
                    "Installed models, downloads and imports",
                    self.button(cx, "open-library", "Browse…", Navigate(Page::Library)),
                ),
                self.volume(cx, "volume_percent", "Voice volume"),
                setting(
                    "Voice test",
                    "Uses your saved settings.",
                    self.primary(cx, "test", "Test voice", Run(A::TestVoice)),
                ),
            ],
        );
        col()
            .gap_5()
            .child(playback)
            .child(self.output_settings(cx))
    }

    fn updates_page(&self, cx: &Context<Self>) -> Div {
        let runtime = self.info["runtime_version"]
            .as_str()
            .unwrap_or("Bundled runtime");
        let current = env!("CARGO_PKG_VERSION");
        let update = self.release["latest"]
            .as_str()
            .filter(|s| crate::updater::newer(s));
        let detail = match update {
            Some(tag) => format!("Installed {current} → {tag}"),
            None if self.release["latest"] == current => format!("Installed version {current}"),
            None => format!(
                "Installed {current} · Latest: {}",
                self.release["latest"].as_str().unwrap_or("not checked")
            ),
        };
        let action = if let Some(tag) = update {
            self.primary(
                cx,
                "install",
                "Install update…",
                Confirm(
                    format!("Install Jarvis Line {tag}?"),
                    crate::updater::instructions().into(),
                    A::InstallUpdate(tag.into()),
                ),
            )
        } else {
            self.primary(cx, "check-now", "Check now", Run(A::CheckUpdate))
        };
        let summary = row()
            .flex_shrink_0()
            .rounded_lg()
            .p_4()
            .bg(self.palette.summary())
            .gap_3()
            .child(
                col()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(heading(release_text(&self.release)))
                    .child(hint(detail)),
            )
            .child(action);
        let releases = self.block(
            "Software",
            vec![
                setting("Speech runtime", "", hint(runtime)),
                setting(
                    "Latest stable release",
                    "Release notes and downloads on GitHub",
                    self.button(
                        cx,
                        "downloads",
                        "View release",
                        Link("https://github.com/reitenji/jarvis-line/releases/latest"),
                    ),
                ),
            ],
        );
        let schedule = self.block(
            "Schedule",
            vec![
                self.switch(
                    cx,
                    Settings,
                    "maintenance/update_check_enabled",
                    "Automatic checks",
                    "",
                ),
                self.picker(
                    cx,
                    Settings,
                    "maintenance/update_check_interval_hours",
                    "Check interval",
                ),
            ],
        );
        col().gap_5().child(summary).child(releases).child(schedule)
    }

    fn advanced_page(&self, cx: &Context<Self>) -> Div {
        let queue = self.block(
            "Queue and parsing",
            vec![
                self.picker(cx, Settings, "max_queue_size", "Maximum queue"),
                self.switch(
                    cx,
                    Settings,
                    "speak_without_prefix",
                    "Speak without prefix",
                    "Allow eligible lines without a Jarvis prefix.",
                ),
            ],
        );
        let command = self.prefs.values["command_editor"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or("No command configured.");
        let custom = self.block(
            "Custom speech command",
            vec![
                setting(
                    "Executable",
                    "Use only a program you trust.",
                    self.button(cx, "browse", "Choose file…", ChooseFile(false)),
                ),
                setting(
                    "Command arguments",
                    "Paste a JSON array with the executable and {text}.",
                    self.button(cx, "paste", "Paste JSON", PasteCommand),
                ),
                col()
                    .py_3()
                    .child(hint(command).overflow_hidden().text_ellipsis()),
            ],
        );
        col().gap_5().child(self.desktop_settings(cx)).child(queue).child(custom)
            .child(hint("Keep secrets in environment variables. Choose Custom command in Voice to enable the executable."))
    }

    fn integration_panel(&self, cx: &Context<Self>, agent: Assistant) -> Div {
        let id = agent.id();
        let registered = self.integrations.values[id]["registered"] == true;
        let (enabled, mode, subagents) = match agent {
            Assistant::Codex => ("codex/enabled", "codex/speak_mode", "codex/subagents"),
            Assistant::Claude => ("claude/enabled", "claude/speak_mode", "claude/subagents"),
            Assistant::Antigravity => (
                "antigravity/enabled",
                "antigravity/speak_mode",
                "antigravity/subagents",
            ),
        };
        let (state, label) = if registered {
            ("Registered", "Disconnect")
        } else {
            ("Not registered", "Connect")
        };
        let detail = match (agent, registered) {
            (Assistant::Codex, false) => {
                "Register the SessionStart and PermissionRequest commands for this account. Review them in Codex under /hooks."
            }
            (Assistant::Codex, true) => {
                "Remove the direct Jarvis hooks for this account. Your other hooks and instructions stay in place."
            }
            (Assistant::Claude, false) => {
                "Register Jarvis hooks for this account and enable spoken updates from local Claude Code sessions."
            }
            (Assistant::Claude, true) => {
                "Remove the Jarvis hooks from Claude Code and turn off its spoken updates. Your other hooks and instructions stay in place."
            }
            (Assistant::Antigravity, false) => {
                "Add the Jarvis Stop and PostInvocation hooks for this account and enable spoken updates from Antigravity conversations."
            }
            (Assistant::Antigravity, true) => {
                "Remove the Jarvis hooks from Antigravity and turn off its spoken updates. Your other hooks and instructions stay in place."
            }
        };
        let confirm = Confirm(
            format!("{label} {}?", agent.label()),
            detail.into(),
            A::Connect(agent, !registered),
        );
        let language = self.info["current"]["line_language"]
            .as_str()
            .unwrap_or("English")
            .to_owned();
        self.block(
            agent.label(),
            vec![
                setting(
                    "Direct hooks",
                    state,
                    self.button(cx, format!("connect-{id}"), label, confirm),
                ),
                self.switch(cx, Integrations, enabled, "Speak updates", ""),
                self.picker(cx, Integrations, mode, "Speak mode"),
                self.switch(cx, Integrations, subagents, "Include subagents", ""),
                setting(
                    agent.instruction_file(),
                    "Paste into your project or global instructions.",
                    self.button(
                        cx,
                        format!("instructions-{id}"),
                        "Copy instructions",
                        Run(A::Instructions(agent, language)),
                    ),
                ),
            ],
        )
    }

    fn integrations_page(&self, cx: &Context<Self>) -> Div {
        if self.integrations.values.is_null() {
            return col()
                .gap_3()
                .child(hint(if self.error {
                    "Integration settings unavailable."
                } else {
                    "Reading integration settings…"
                }))
                .when(self.error, |v| {
                    v.child(row().child(self.button(
                        cx,
                        "retry-integrations",
                        "Retry",
                        Run(A::Integrations),
                    )))
                });
        }
        let plugin = self.block(
            "Optional Codex plugin",
            vec![setting(
                "Local marketplace",
                "Use one connection per event to avoid duplicate alerts.",
                self.button(cx, "plugin", "Copy plugin setup", Run(A::PluginSetup)),
            )],
        );
        col()
            .gap_5()
            .child(self.integration_panel(cx, Assistant::Codex))
            .child(self.integration_panel(cx, Assistant::Claude))
            // Runtimes without the Antigravity integration do not report it.
            .when(
                self.integrations.values["antigravity"]["registered"].is_boolean(),
                |v| v.child(self.integration_panel(cx, Assistant::Antigravity)),
            )
            .child(plugin)
            .child(hint(
                "Start a new local session after changing hooks or instructions.",
            ))
    }

    fn storage_page(&self, cx: &Context<Self>) -> Div {
        let count = self.storage["eligible_files"].as_u64().unwrap_or(0);
        let bytes = self.storage["eligible_bytes"].as_u64().unwrap_or(0);
        let cleanup = if count > 0 {
            let description = if cfg!(windows) {
                "Permanently remove eligible rotated logs. Keep your configuration and downloaded voices."
            } else {
                "Permanently remove eligible generated audio, rotated logs, temporary files and stale locks. Keep your configuration and downloaded voices."
            };
            let confirm = Confirm(
                format!("Remove {}?", STORAGE_TITLE.to_lowercase()),
                description.into(),
                A::Storage(true),
            );
            self.button(cx, "clean", "Clean up…", confirm)
                .into_any_element()
        } else {
            hint("Nothing to remove").into_any_element()
        };
        let summary = setting(
            format!("{count} eligible files"),
            format!("About {:.1} MB can be reclaimed.", bytes as f64 / 1e6),
            cleanup,
        );
        let back = self.button(
            cx,
            "storage-back",
            "Back to Reliability",
            Navigate(Page::Reliability),
        );
        col()
            .gap_5()
            .child(self.block(STORAGE_TITLE, vec![summary]))
            .child(row().child(back))
    }

    fn health(&self, cx: &Context<Self>) -> Div {
        col()
            .gap_5()
            .child(self.runtime_health(cx))
            .child(self.storage_controls(cx))
            .child(self.delivery_history())
    }

    fn runtime_health(&self, cx: &Context<Self>) -> Div {
        let s = &self.info["status"];
        let d = &self.diagnostic;
        let queue = s["queue_jobs"].as_u64().unwrap_or(0);
        let mut items = vec![
            setting(
                "Session watcher",
                self.status(),
                self.button(
                    cx,
                    "restart",
                    "Restart",
                    Run(A::Recover("restart-runtime".into())),
                ),
            ),
            setting(
                "Audio worker",
                "",
                hint(if s["audio_worker"]["running"] == true {
                    "Running"
                } else if s["audio_worker"]["idle_ok"] == true {
                    "Idle"
                } else {
                    "Stopped"
                }),
            ),
            setting(
                format!("Queue · {queue} pending"),
                d["health"].as_str().unwrap_or("Reading diagnostics…"),
                self.button(cx, "health-refresh", "Refresh", Run(A::Diagnostics)),
            ),
        ];
        for item in rows(&d["recommendations"]).take(5) {
            let mut line = row();
            if let Some(action) = item["action"]
                .as_str()
                .filter(|s| matches!(*s, "prune-expired" | "test-tts"))
            {
                line = line.child(self.button(
                    cx,
                    format!("recover-{action}"),
                    if action == "prune-expired" {
                        "Remove expired"
                    } else {
                        "Test voice"
                    },
                    Run(A::Recover(action.into())),
                ));
            }
            items.push(setting(
                item["title"].as_str().unwrap_or("Check runtime"),
                item["detail"].as_str().unwrap_or_default(),
                line,
            ))
        }
        self.block("Runtime and queue", items)
    }

    fn delivery_history(&self) -> Div {
        let mut history = vec![];
        for item in rows(&self.diagnostic["deliveries"]).take(8) {
            history.push(super::preferences::decision(item));
        }
        if history.is_empty() {
            history.push(hint("No recent deliveries.").py_3())
        }
        self.block("Why Jarvis spoke or stayed silent", history)
    }

    fn storage_controls(&self, cx: &Context<Self>) -> Div {
        self.block(
            "Storage",
            vec![
                self.switch(
                    cx,
                    Settings,
                    "maintenance/cleanup_enabled",
                    "Automatic cleanup",
                    "",
                ),
                self.picker(
                    cx,
                    Settings,
                    "maintenance/cleanup_interval_hours",
                    "Cleanup interval",
                ),
                setting(
                    STORAGE_TITLE,
                    "",
                    self.button(cx, "storage", "Review storage", Navigate(Page::Storage)),
                ),
                row().flex_wrap().py_3().children(
                    [
                        ("watcher-file", "Watcher log"),
                        ("worker-file", "Worker log"),
                        ("config-file", "Config"),
                    ]
                    .into_iter()
                    .map(|(id, name)| self.button(cx, id, name, Run(A::File(id.into())))),
                ),
            ],
        )
    }

    fn complete_page(&self, cx: &Context<Self>) -> Div {
        let agent = Assistant::setup_target(&self.setup).unwrap_or(Assistant::Codex);
        let instructions = match agent {
            Assistant::Claude if self.setup[agent.hook_key()] == true => {
                "Paste the spoken-line instructions in CLAUDE.md. Start a new local Claude Code session to load the hooks."
            }
            Assistant::Claude => {
                "Paste the spoken-line instructions in CLAUDE.md. Check Claude Code in Integrations, then start a new local session."
            }
            Assistant::Codex => {
                "Paste the spoken-line instructions in AGENTS.md. Review any new commands in Codex under /hooks and start a new session."
            }
            Assistant::Antigravity if self.setup[agent.hook_key()] == true => {
                "Paste the spoken-line instructions in your project’s AGENTS.md, or in ~/.gemini/GEMINI.md for every project. Start a new Antigravity conversation to load the hooks."
            }
            Assistant::Antigravity => {
                "Paste the spoken-line instructions in your project’s AGENTS.md, or in ~/.gemini/GEMINI.md for every project. Connect Antigravity in Integrations, then start a new conversation."
            }
        };
        let actions = row()
            .when(!self.instructions.is_empty(), |r| {
                r.child(self.button(cx, "copy-setup", "Copy instructions", CopySetup))
            })
            .child(self.primary(cx, "done", "Done", Navigate(Page::General)));
        col()
            .gap_4()
            .child(heading("Your settings are saved."))
            .child(hint(instructions))
            .child(actions)
    }

    fn review_page(&self, cx: &Context<Self>) -> Div {
        let data = &self.setup;
        let agent = Assistant::setup_target(data).unwrap_or(Assistant::Codex);
        let mut base = col().gap_4();
        base = base.child(self.block(
            "Your choices",
            vec![
                setting("Assistant", agent.instruction_file(), hint(agent.label())),
                setting(
                    "Voice",
                    value_label("tts", &data["tts"]),
                    hint(value_label("line_language", &data["line_language"])),
                ),
                setting(
                    "Speech",
                    if data["attention_enabled"] == true {
                        "Attention alerts on"
                    } else {
                        "Attention alerts off"
                    },
                    hint(value_label("speak_mode", &data["speak_mode"])),
                ),
                setting(
                    "Instructions",
                    if data["instruction_scope"] == "project" {
                        data["project_path"].as_str().unwrap_or_default()
                    } else {
                        ""
                    },
                    hint(value_label("instruction_scope", &data["instruction_scope"])),
                ),
                setting(
                    format!("{} hooks", agent.label()),
                    "Applies to this account.",
                    hint(if data[agent.hook_key()] == true {
                        if agent == Assistant::Codex {
                            "Register"
                        } else {
                            "Register and enable speech"
                        }
                    } else {
                        "Keep unchanged"
                    }),
                ),
                setting(
                    "After setup",
                    "",
                    hint(format!(
                        "Start listening {} · Voice test {}",
                        if data["start_runtime"] == true {
                            "on"
                        } else {
                            "off"
                        },
                        if data["test_voice"] == true {
                            "on"
                        } else {
                            "off"
                        }
                    )),
                ),
            ],
        ));
        if let Some(id) = self.missing_model() {
            let (description, url) = license(id);
            base = base.child(self.block(
                "Voice download",
                vec![
                    setting(
                        description,
                        "",
                        self.button(cx, "license", "View license", Link(url)),
                    ),
                    setting(
                        "I accept the license",
                        "Download and verify this model when I apply.",
                        self.toggle(
                            cx,
                            "accept",
                            "Accept voice license",
                            self.accepted_license,
                            AcceptLicense,
                        ),
                    ),
                ],
            ));
        }
        base
    }

    fn setup_page(&self, cx: &Context<Self>) -> Div {
        let data = &self.setup;
        let agent = Assistant::setup_target(data).unwrap_or(Assistant::Codex);
        let base = col().gap_3();
        let project = data["instruction_scope"] == "project";
        let mut options = vec![
            self.picker(cx, Setup, "agent_target", "Assistant"),
            self.picker(cx, Setup, "instruction_scope", "Instruction scope"),
        ];
        if project {
            options.push(setting(
                "Project",
                data["project_path"]
                    .as_str()
                    .unwrap_or("No folder selected"),
                self.button(cx, "project", "Choose folder…", ChooseFile(true)),
            ))
        }
        options.extend([
            self.switch(
                cx,
                Setup,
                agent.hook_key(),
                match agent {
                    Assistant::Claude => "Connect Claude Code",
                    Assistant::Antigravity => "Connect Antigravity",
                    Assistant::Codex => "Register direct Codex hooks",
                },
                if agent == Assistant::Codex {
                    "Leave off if using the plugin."
                } else {
                    "Register hooks and enable speech for this account."
                },
            ),
            self.switch(
                cx,
                Setup,
                "start_runtime",
                "Start listening after setup",
                "",
            ),
            self.switch(cx, Setup, "test_voice", "Play a voice test after setup", ""),
        ]);
        let rows = |items: Vec<Div>| {
            items
                .into_iter()
                .map(|r| r.min_h(gpui::px(44.)).py(gpui::px(5.)))
                .collect()
        };
        base.child(self.block(
            "Speech",
            rows(vec![
                self.picker(cx, Setup, "line_language", "Language"),
                self.picker(cx, Setup, "tts", "Voice engine"),
                self.picker(cx, Setup, "speak_mode", "Speak mode"),
                self.switch(cx, Setup, "attention_enabled", "Attention alerts", ""),
            ]),
        ))
        .child(self.block("Connect and start", rows(options)))
    }

    fn models(&self, cx: &Context<Self>) -> Div {
        let tts = &self.voices["tts"];
        let mut base = col().gap_4().child(row().child(self.button(
            cx,
            "voice-back",
            "Back to Voice",
            Navigate(Page::Voice),
        )));
        if tts.is_null() || *tts != self.info["current"]["tts"] {
            return base.child(hint(if self.busy() {
                "Loading voice options…"
            } else {
                "Refresh to load the current voice."
            }));
        }
        let mut options = vec![];
        if *tts == "piper" {
            if let Some(name) = self.voices["model_name"].as_str() {
                options.push(setting(
                    "Model",
                    "",
                    hint(super::preferences::shorten(name, 34)),
                ));
            }
            if let Some(scale) = self.voices["length_scale"].as_f64() {
                options.push(setting(
                    "Length scale",
                    "Higher values slow speech.",
                    hint(scale.to_string()),
                ));
            }
        }
        for (key, title) in [
            ("voice", "Voice"),
            ("lang", "Pronunciation"),
            ("speed", "Speed"),
            ("warm_tts_text", "Warm-up text"),
            ("system_voice", "System voice"),
            ("system_rate", "System rate"),
            ("fallback_tts", "Playback fallback"),
        ] {
            if crate::runtime::voice_field(tts, key) && self.voices["options"][key].is_array() {
                options.push(self.picker(cx, Voice, key, title))
            }
        }
        if crate::runtime::voice_field(tts, "warm_tts")
            && self.voice.values["warm_tts"].is_boolean()
        {
            options.push(self.switch(cx, Voice, "warm_tts", "Keep model loaded", ""))
        }
        if !options.is_empty() {
            base = base.child(self.block(
                match tts.as_str() {
                    Some("piper") => "Piper",
                    Some("kokoro") => "Kokoro",
                    Some("macos" | "system") => "System voice",
                    _ => "Playback",
                },
                options,
            ));
        }
        if crate::runtime::voice_field(tts, "system_voice")
            && let Some(error) = self.voices["voice_list_error"].as_str()
        {
            base = base.child(hint(error.to_owned()))
        }
        base
    }
}
