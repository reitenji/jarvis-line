//! Keep a reviewed setup separate from both the Speech draft and live polling.
use super::{
    Desktop,
    Form::Setup,
    Intent::*,
    controls::*,
    setup_defaults,
    state::{Page, value_label},
};
use crate::{
    runtime::{self, Assistant},
    speech_profiles,
};
use gpui::{Context, Div, prelude::*, px};
use serde_json::{Value, json};

#[test]
fn setup_discloses_assistant_speech_and_only_enabled_update_checks() {
    let mut app = Desktop {
        info: json!({"config_exists":false,"current":{"maintenance":{"update_check_enabled":true}}}),
        ..Default::default()
    };
    app.begin_setup();
    let effects = app.setup_effects();
    assert!(effects.contains("Enable Codex speech"));
    assert!(effects.contains("Automatic update checks on"));
    assert!(effects.contains("Keep listening off"));
    app.info["current"]["maintenance"]["update_check_enabled"] = false.into();
    app.setup_agent(Assistant::Claude);
    let effects = app.setup_effects();
    assert!(effects.contains("Enable Claude Code speech"));
    assert!(!effects.contains("Codex") && !effects.contains("update checks"));
    app.setup["install_claude_hook"] = false.into();
    assert!(!app.setup_effects().contains("Enable Claude Code speech"));
}

#[test]
fn setup_review_limits_automatic_instructions_to_eligible_chats() {
    let mut app = Desktop {
        info: json!({"config_exists":false}),
        ..Default::default()
    };
    app.begin_setup();
    for start in [false, true] {
        app.setup["start_runtime"] = start.into();
        let note = app.review_instruction();
        assert!(note.contains("Eligible sessions"), "{note}");
        assert!(
            note.contains("only when listening and speech are on"),
            "{note}"
        );
        assert!(note.contains("files stay unchanged"), "{note}");
    }
    app.setup["instruction_mode"] = "manual".into();
    assert!(
        app.review_instruction()
            .contains("global instructions file")
    );
    app.setup["instruction_scope"] = "project".into();
    app.setup["project_path"] = "/example".into();
    assert_eq!(app.review_instruction(), "/example");
    app.setup["instruction_mode"] = "off".into();
    assert_eq!(app.review_instruction(), "No instructions will be sent.");
}

impl Desktop {
    pub(super) fn begin_setup(&mut self) {
        self.setup = setup_defaults(&self.info["current"]);
        let fresh = self.info["config_exists"] == false;
        self.setup["first_run"] = fresh.into();
        // Starting the listener is a visible, opt-in action, even on first run.
        self.setup["start_runtime"] = false.into();
        self.setup_agent(Assistant::Codex);
    }

    fn setup_agent(&mut self, agent: Assistant) {
        let fresh = self.setup["first_run"] == true;
        for a in [Assistant::Codex, Assistant::Claude, Assistant::Antigravity] {
            self.setup[a.hook_key()] = (fresh && a == agent).into();
        }
        self.setup["agent_target"] = agent.id().into();
        self.setup["instruction_scope"] = "global".into();
        self.setup.as_object_mut().unwrap().remove("project_path");
        let mode = if agent == Assistant::Antigravity {
            "manual"
        } else if fresh {
            "automatic"
        } else {
            self.setup["before"][format!("integration_{}_instruction_mode", agent.id())]
                .as_str()
                .unwrap_or("manual")
        };
        self.setup["instruction_mode"] = mode.into();
        self.setup["line_language"] =
            speech_profiles::language(&self.setup["before"], agent.id()).into();
        self.setup["voice"] = Value::Null;
        self.accepted_license = false;
        if !self.profile_voices.is_null() {
            self.choose_setup_voice();
        }
    }

    pub(super) fn setup_voices(&self) -> Vec<Value> {
        let lang = &self.setup["line_language"];
        let mut choices = self.available_voices(lang);
        if lang == "English" {
            let downloads = self.profile_voices["items"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|m| m["managed"] == true && m["installable"] == true && m["ready"] != true)
                .filter_map(runtime::model_voice);
            choices.splice(1..1, downloads);
        }
        let current = &self.setup["voice"];
        if current.is_object() && !choices.contains(current) {
            choices.insert(1, current.clone());
        }
        choices
    }

    pub(super) fn missing_model(&self) -> Option<&'static str> {
        let row = self.model_row(&self.setup["voice"])?;
        if row["managed"] != true || row["installable"] != true || row["ready"] == true {
            return None;
        }
        match row["engine"].as_str()? {
            "piper" => Some("piper"),
            "kokoro" => Some("kokoro"),
            _ => None,
        }
    }

    pub(super) fn choose_setup_voice(&mut self) {
        let before = &self.setup["before"];
        let lang = &self.setup["line_language"];
        let agent = self.setup["agent_target"].as_str().unwrap_or("codex");
        let matches_language = |v: &Value| {
            v.as_str()
                .zip(lang.as_str())
                .is_some_and(|(a, b)| speech_profiles::same_language(a, b))
        };
        let saved = speech_profiles::for_language(before, agent, lang.as_str().unwrap_or_default())
            .get("voice")
            .filter(|voice| voice.is_object());
        let voice = if let Some(voice) = saved {
            voice.clone()
        } else if matches_language(&before["line_language"])
            && self.setup["first_run"] != true
            && self.profile_voices["initial"][agent].is_object()
        {
            self.profile_voices["initial"][agent].clone()
        } else if lang == "English" && before["tts"] == "piper" && self.setup["first_run"] == true {
            self.setup_voices()
                .into_iter()
                .find(|v| v["piper_managed"] == true)
                .unwrap_or_else(|| json!({"tts":"system","system_voice":null}))
        } else {
            let name = self.profile_voices["system"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .find(|name| {
                    !matches_language(&before["line_language"])
                        && matches_language(&self.profile_voices["languages"][*name])
                });
            json!({"tts":"system","system_voice":name})
        };
        self.setup["tts"] = voice["tts"].clone();
        self.setup["voice"] = voice;
        self.accepted_license = false;
    }

    pub(super) fn select_setup(&mut self, key: &str, value: Value) {
        if self.setup[key] == value {
            return;
        }
        self.message("", false);
        self.setup[key] = value;
        match key {
            "agent_target" => {
                if let Ok(agent) = Assistant::setup_target(&self.setup) {
                    self.setup_agent(agent);
                }
            }
            "line_language" => self.choose_setup_voice(),
            "voice" => {
                self.setup["tts"] = self.setup["voice"]["tts"].clone();
                self.accepted_license = false;
            }
            "instruction_mode" if self.setup[key] != "manual" => {
                self.setup["instruction_scope"] = "global".into();
                self.setup.as_object_mut().unwrap().remove("project_path");
            }
            _ => {}
        }
    }

    pub(super) fn setup_instructions(&self) -> String {
        let data = &self.setup;
        let manual = match data["instruction_mode"].as_str() {
            Some("manual") => true,
            Some("automatic") => false,
            _ => return String::new(),
        };
        let agent = data["agent_target"].as_str().unwrap_or("codex");
        let lang = data["line_language"].as_str().unwrap_or("English");
        let profile = speech_profiles::for_language(&data["before"], agent, lang);
        speech_profiles::render_instructions(profile, lang, manual)
    }

    pub(super) fn codex_hook_warning(&self) -> Option<&'static str> {
        (self.info["status"]["codex_hook_error"] == true).then_some(
            "Could not read ~/.codex/hooks.json. Check the file before connecting Codex.",
        )
    }

    fn setup_notice(&self) -> Option<String> {
        let data = &self.setup;
        let agent = Assistant::setup_target(data).ok()?;
        if agent == Assistant::Codex
            && let Some(warning) = self.codex_hook_warning()
        {
            return Some(warning.to_owned());
        }
        let rules = &self.profile_voices["account_rules"][agent.id()];
        if data["instruction_mode"] == "automatic" && !rules.is_null() {
            let file = rules["file"].as_str().unwrap_or(agent.instruction_file());
            return Some(format!(
                "Check {file} for existing speech rules before using Automatic. Keep your personal instructions. Setup leaves the file unchanged."
            ));
        }
        None
    }

    fn setup_progress(&self, step: usize) -> Div {
        let p = self.palette;
        let steps = ["Choose voice", "Review", "Check delivery"];
        if self.reflow {
            return row()
                .flex_wrap()
                .debug_selector(|| "setup-progress".into())
                .child(
                    hint(format!(
                        "Step {} of {} · {}",
                        step + 1,
                        steps.len(),
                        steps[step]
                    ))
                    .opacity(1.)
                    .text_color(gpui::rgb(p.accent)),
                );
        }
        let mut progress = row().debug_selector(|| "setup-progress".into()).gap(px(7.));
        for (i, name) in steps.into_iter().enumerate() {
            let current = step == i;
            let ink = if current { p.accent } else { p.muted };
            if i > 0 {
                let fill = self.flow.step_fill(step, i);
                progress = progress.child(
                    gpui::div()
                        .flex_1()
                        .h(px(1.))
                        .bg(gpui::rgb(p.outline))
                        .child(
                            gpui::canvas(
                                |_, _, _| (),
                                move |mut bounds, _, w, _| {
                                    if fill > 0. {
                                        bounds.size.width *= fill;
                                        w.paint_quad(gpui::fill(bounds, gpui::rgb(p.brass)));
                                    }
                                },
                            )
                            .size_full(),
                        ),
                );
            }
            progress = progress
                .child(
                    row()
                        .size(px(24.))
                        .flex_shrink_0()
                        .justify_center()
                        .rounded_full()
                        .bg(gpui::rgb(if current { p.primary } else { p.surface }))
                        .text_color(gpui::rgb(if current { 0xffffff } else { ink }))
                        .text_size(px(13.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child((i + 1).to_string()),
                )
                .child(
                    hint(name)
                        .opacity(1.)
                        .text_color(gpui::rgb(ink))
                        .font_weight(if current {
                            gpui::FontWeight::SEMIBOLD
                        } else {
                            gpui::FontWeight::MEDIUM
                        }),
                );
        }
        progress
    }

    pub(super) fn setup_page(&self, cx: &Context<Self>) -> Div {
        let data = &self.setup;
        let agent = Assistant::setup_target(data).unwrap_or(Assistant::Codex);
        let lang = data["line_language"].as_str().unwrap_or("English");
        let mut rows = vec![
            self.picker(cx, Setup, "agent_target", "Assistant"),
            self.picker(cx, Setup, "line_language", "Spoken language"),
        ];
        if data["voice"].is_null() {
            rows.push(setting("Voice and model", "", hint("Loading voices…")));
        } else {
            rows.push(self.picker(cx, Setup, "voice", "Voice and model"));
            if self.missing_model().is_some() {
                rows.push(hint("Review the license before downloading this voice.").py_2());
            } else {
                let volume =
                    &self.info["current"][format!("integration_{}_volume_percent", agent.id())];
                rows.push(
                    row()
                        .py_2()
                        .flex_wrap()
                        .child(
                            self.button(
                                cx,
                                "preview-setup",
                                self.voice_test_label(&data["voice"]),
                                TestDraft(
                                    data["voice"].clone(),
                                    lang.into(),
                                    volume.clone(),
                                    crate::speech_profiles::assistant_boost(
                                        &self.info["current"],
                                        agent.id(),
                                    )
                                    .into(),
                                ),
                            ),
                        )
                        .when_some(self.voice_notice(&data["voice"], lang), |r, msg| {
                            r.child(hint(msg).min_w_0().flex_1())
                        }),
                );
            }
            if self.profile_voices["voice_list_error"] == true {
                rows.push(hint("System voices could not be listed. Refresh to try again.").py_2());
            }
        }
        let advanced = data["advanced"] == true;
        let connect = data[agent.hook_key()] == true;
        let summary = match (connect, data["instruction_mode"].as_str()) {
            (true, Some("automatic")) => {
                "Allow local chat updates in your assistant. Automatic instructions require listening and speech to be on."
            }
            (false, Some("automatic")) => {
                "Your existing connection stays in place. To connect an assistant, open Advanced settings."
            }
            (_, Some("off")) => {
                "No instructions will be sent. Only replies with an existing summary line can be read aloud."
            }
            _ => {
                "Manual instructions need a one-time copy into your assistant’s instructions file."
            }
        };
        let after = vec![
            self.switch(
                cx,
                Setup,
                "start_runtime",
                if self.compact {
                    "Start listening after setup"
                } else {
                    "Start listening"
                },
                if self.compact {
                    ""
                } else {
                    self.setup_listener_effect()
                },
            )
            .debug_selector(|| "setup-listening".into()),
            self.switch(
                cx,
                Setup,
                "test_voice",
                if self.compact {
                    "Review a sample after setup"
                } else {
                    "Review a sample"
                },
                if self.compact {
                    ""
                } else {
                    "Nothing plays until you choose Play sample."
                },
            )
            .debug_selector(|| "setup-preview-choice".into()),
        ];
        let section = |name: &str, rows: Vec<Div>, height: f32, padding: f32| {
            if self.compact {
                self.fields(
                    rows.into_iter()
                        .map(|r| r.min_h(px(height)).py(px(padding)))
                        .collect(),
                )
            } else {
                self.block(name, rows)
            }
        };
        let mut page = col()
            .gap(px(if self.compact { 7. } else { 12. }))
            .child(self.setup_progress(0))
            .child(section("Assistant voice", rows, 36., 2.))
            .child(section("After setup", after, 35., 3.))
            .child(
                col()
                    .gap_2()
                    .px_1()
                    .child(hint(summary))
                    .when(connect && agent == Assistant::Codex, |r| {
                        r.child(hint(
                            "Using the Codex plugin? Turn off direct hooks in Advanced settings.",
                        ))
                    })
                    .when_some(self.setup_notice(), |r, msg| {
                        r.child(
                            hint(msg)
                                .text_color(gpui::rgb(self.palette.amber))
                                .opacity(1.),
                        )
                    }),
            )
            .child(row().child(self.button(
                cx,
                "setup-details",
                if advanced {
                    "Hide advanced settings"
                } else {
                    "Advanced settings"
                },
                ToggleAdvanced,
            )));
        if advanced {
            let mut options = vec![self.custom_language(cx, Setup)];
            if agent != Assistant::Antigravity {
                options.push(self.picker(cx, Setup, "instruction_mode", "Instructions"));
            }
            if data["instruction_mode"] == "manual" {
                options.push(self.picker(cx, Setup, "instruction_scope", "Instruction scope"));
                if data["instruction_scope"] == "project" {
                    options.push(setting(
                        "Project",
                        data["project_path"]
                            .as_str()
                            .unwrap_or("No folder selected"),
                        self.button(cx, "project", "Choose folder…", ChooseFile(true)),
                    ));
                }
            }
            options.extend([self.switch(
                cx,
                Setup,
                agent.hook_key(),
                match agent {
                    Assistant::Codex => "Register direct Codex hooks",
                    Assistant::Claude => "Connect Claude Code",
                    Assistant::Antigravity => "Connect Antigravity",
                },
                if agent == Assistant::Codex {
                    "Enable Codex speech. Leave off if using the plugin."
                } else {
                    "Register hooks and enable speech for this account."
                },
            )]);
            page = page.child(self.block("Language and connection", options));
        }
        page.child(
            hint("Change when this assistant speaks, its style or its voice in Assistants.").px_1(),
        )
    }

    fn setup_listener_effect(&self) -> &'static str {
        if self.setup["start_runtime"] == true {
            "Start listening"
        } else if self.setup["first_run"] == true && !self.running() && !self.waiting_for_session()
        {
            "Keep listening off"
        } else {
            "Listener unchanged"
        }
    }

    pub(super) fn setup_effects(&self) -> String {
        let data = &self.setup;
        let agent = Assistant::setup_target(data).unwrap_or(Assistant::Codex);
        let mut effects = vec![];
        if self.missing_model().is_some() {
            effects.push("Download model");
        }
        let speech = format!("Enable {} speech", agent.label());
        if data[agent.hook_key()] == true {
            effects.push("Register hooks");
            effects.push(&speech);
        } else {
            effects.push("Keep hooks");
        }
        effects.push(match data["instruction_mode"].as_str() {
            Some("automatic") => "Auto instructions",
            Some("manual") => "Manual instructions",
            _ => "Instructions off",
        });
        effects.push(self.setup_listener_effect());
        effects.push(if data["test_voice"] == true {
            "Review sample"
        } else {
            "No sample"
        });
        if self.info["current"]["maintenance"]["update_check_enabled"] == true {
            effects.push("Automatic update checks on");
        }
        effects.join(" · ")
    }

    fn review_instruction(&self) -> &str {
        let data = &self.setup;
        match data["instruction_mode"].as_str() {
            Some("automatic") => {
                "Eligible sessions receive language, style and summary rules only when listening and speech are on. Instruction files stay unchanged."
            }
            Some("off") => "No instructions will be sent.",
            _ if data["instruction_scope"] == "project" => data["project_path"]
                .as_str()
                .unwrap_or("Choose a project folder."),
            _ => {
                "Copy the instructions into your assistant’s global instructions file after setup."
            }
        }
    }

    pub(super) fn review_page(&self, cx: &Context<Self>) -> Div {
        let data = &self.setup;
        let agent = Assistant::setup_target(data).unwrap_or(Assistant::Codex);
        let connect = data[agent.hook_key()] == true;
        let access = match agent {
            Assistant::Codex => {
                "Hooks let the app read local chat events for this account. Review them in Codex with /hooks."
            }
            Assistant::Claude => {
                "Read this account’s local Claude Code sessions for spoken updates."
            }
            Assistant::Antigravity => {
                "Read the newest reply from local Antigravity conversation logs."
            }
        };
        let mut base = col()
            .gap(px(if self.compact { 6. } else { 16. }))
            .child(self.setup_progress(1))
            .child(self.block(
                format!(
                    "{} · {}",
                    agent.label(),
                    value_label("line_language", &data["line_language"])
                ),
                vec![
                    setting(
                        if connect {
                            "Connection and assistant speech"
                        } else {
                            "Connection"
                        },
                        if connect {
                            access
                        } else {
                            "Keep existing connections and permissions."
                        },
                        hint(if connect {
                            "Register hooks"
                        } else {
                            "Unchanged"
                        }),
                    ).debug_selector(|| "review-connection".into()),
                    setting(
                        "Voice and model",
                        self.voice_label(&data["voice"]),
                        hint(if self.missing_model().is_some() {
                            "Download"
                        } else {
                            "Local"
                        }),
                    ),
                    setting(
                        "Instructions",
                        self.review_instruction(),
                        hint(value_label("instruction_mode", &data["instruction_mode"])),
                    ),
                    setting(
                        "After setup",
                        if data["test_voice"] == true {
                            "Review the text before playing a sample."
                        } else {
                            "No sample will play."
                        },
                        hint(self.setup_listener_effect()),
                    ),
                ],
            ))
            .when(
                self.info["current"]["maintenance"]["update_check_enabled"] == true,
                |r| {
                    r.child(hint(
                        "The app checks online for updates automatically. Change this in Updates.",
                    ))
                },
            )
            .when_some(self.setup_notice(), |r, msg| {
                r.child(
                    hint(msg)
                        .text_color(gpui::rgb(self.palette.amber))
                        .opacity(1.),
                )
            });
        if data["instruction_mode"] != "off" {
            let show = data["show_instructions"] == true;
            base = base.child(row().child(self.button(
                cx,
                "review-instructions",
                if show {
                    "Hide instructions"
                } else {
                    "Show instructions"
                },
                Select(Setup, "show_instructions", json!(!show)),
            )));
            if show {
                base = base.child(hint(self.setup_instructions()).line_height(px(20.)));
            }
        }
        if let Some(id) = self.missing_model() {
            let (description, url) = license(id);
            base = base.child(
                self.block(
                    "Voice download",
                    vec![
                        setting(
                            description,
                            "",
                            self.button(cx, "license", "View license", Link(url))
                                .track_focus(&self.keyboard.picker_handle(Setup, "license", cx)),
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
                )
                .debug_selector(|| "voice-terms".into()),
            );
        }
        base
    }

    pub(super) fn complete_page(&self, cx: &Context<Self>) -> Div {
        let data = &self.setup;
        let agent = Assistant::setup_target(data).unwrap_or(Assistant::Codex);
        let lang = data["line_language"].as_str().unwrap_or("English");
        let manual = data["instruction_mode"] == "manual";
        let completed = self.chat_playback_completed(agent);
        let mut page = col()
            .gap_3()
            .child(self.setup_progress(2))
            .child(
                row()
                    .gap_3()
                    .p_4()
                    .rounded_xl()
                    .bg(self.palette.summary())
                    .child(super::signal::source(agent.id(), self.palette.dark()))
                    .child(
                        col()
                            .gap_1()
                            .flex_1()
                            .min_w_0()
                            .child(heading(format!("{} voice saved", agent.label())))
                            .child(hint(format!(
                                "{lang} · {}",
                                value_label("voice", &data["voice"])
                            ))),
                    ),
            )
            .child(self.delivery_row(cx, agent));
        let try_chat = self.waiting_for_summary(agent);
        if manual && (try_chat || self.connection_details == Some(agent)) {
            let target = if let Some(folder) = data["project_path"]
                .as_str()
                .filter(|_| data["instruction_scope"] == "project")
            {
                std::path::Path::new(folder)
                    .join(agent.instruction_file())
                    .display()
                    .to_string()
            } else {
                match agent {
                    Assistant::Codex => "~/.codex/AGENTS.md",
                    Assistant::Claude => "~/.claude/CLAUDE.md",
                    Assistant::Antigravity => "~/.gemini/GEMINI.md",
                }
                .to_owned()
            };
            page = page.child(hint(if completed {
                format!("Manual instructions for {target}.")
            } else {
                format!(
                    "Copy these instructions into {target}. Existing chats may keep earlier rules."
                )
            }));
            page = page
                .child(row().child(self.button(cx, "copy-setup", "Copy instructions", CopySetup)))
                .child(hint(self.setup_instructions()).line_height(px(20.)));
        }
        page = page
            .when(!completed, |p| {
                let (text, id) = if try_chat {
                    let prompt = if data["instruction_mode"] == "off" || self.info["status"]["speech_hooks"][agent.id()]["current_session"] != true {
                        "Ask “What’s 2 + 2? End with a visible Jarvis line: followed by the answer.” Listen for the answer once."
                    } else {
                        "Ask “What’s 2 + 2? Include the answer in your spoken summary.” Listen for the answer once."
                    };
                    (prompt, "setup-first-reply")
                } else {
                    ("A sample only checks the voice. Chat playback still needs confirmation.", "setup-incomplete")
                };
                p.child(hint(text).debug_selector(move || id.into()))
            })
            .child(
                row()
                    .flex_wrap()
                    .child(
                        self.button(
                            cx,
                            "done",
                            if completed {
                                "Finish setup"
                            } else {
                                "Finish later"
                            },
                            Navigate(Page::General),
                        )
                        .when(completed, |b| b.debug_selector(|| "setup-finished".into())),
                    )
                    .child(self.details_toggle(cx, agent)),
            );
        if self.connection_details != Some(agent) {
            return page;
        }
        page.child(
            row()
                .debug_selector(|| "setup-preview".into())
                .flex_wrap()
                .child(self.button(
                    cx,
                    "test-setup",
                    self.saved_test_label(agent.id()),
                    TestAssistant(agent),
                ))
                .child(self.button(
                    cx,
                    "setup-speech",
                    "Assistant settings",
                    OpenAssistant(agent, false),
                )),
        )
        .child(self.block("Connection details", self.connection_rows(cx, agent)))
        .when_some(self.setup_notice(), |r, msg| r.child(hint(msg)))
    }
}

#[test]
fn onboarding_distinguishes_dormant_session_launch_from_stopped() {
    let mut app = Desktop {
        online: true,
        inspected_ms: Some(runtime::millis()),
        info: json!({"config_exists":false,"current":{"speech_enabled":true,"speak_mode":"final_only"},
            "status":{"watcher":{"ok":false,"stopped":false,"waiting":false}}}),
        ..Default::default()
    };
    app.begin_setup();
    assert!(app.setup_effects().contains("Keep listening off"));
    app.info["status"]["watcher"]["waiting"] = true.into();
    assert_eq!(app.status(), "Waiting for session");
    assert!(matches!(
        app.listener_action().1,
        Run(runtime::Action::Listen(false))
    ));
    assert!(app.setup_effects().contains("Listener unchanged"));
    app.info["status"]["watcher"]["stopped"] = true.into();
    assert_eq!(app.status(), "Stopped");
    assert!(matches!(
        app.listener_action().1,
        Run(runtime::Action::Listen(true))
    ));
}
