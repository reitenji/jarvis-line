use super::{
    Desktop,
    Form::{Settings, Voice},
    Intent::*,
    controls::*,
    state::{Page, release_text},
};
use crate::{
    runtime::{Action as A, Assistant},
    shell,
};
use gpui::{Context, Div, div, prelude::*, px, rgb};
use serde_json::Value;

fn last_seen(value: &Value, now: u64) -> String {
    let Some(stamp) = value.as_u64() else {
        return "none yet".into();
    };
    match now.saturating_sub(stamp) / 60_000 {
        0 => "just now".into(),
        n @ 1..60 => format!("{n} min ago"),
        n @ 60..1440 => format!("{} h ago", n / 60),
        n => format!("{} d ago", n / 1440),
    }
}

fn rows(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

const STORAGE_TITLE: &str = "Old runtime files";

impl Desktop {
    pub(super) fn content(&self, cx: &Context<Self>) -> Div {
        if !self.online {
            #[cfg(target_os = "macos")]
            if (self.ducking.requested()
                || self.ducking.stage == crate::ducking::Stage::RestartRequired)
                && self.page == Page::Sound
                && !self.quick
            {
                return self.ducking_panel(cx);
            }
            let (title, detail) = if self.inspect_failed && self.page == Page::Reliability {
                (
                    "Activity unavailable",
                    "Retry to check the listener and recent playback.",
                )
            } else if self.inspect_failed {
                (
                    "Speech runtime unavailable",
                    "Retry to check the service before editing settings.",
                )
            } else {
                (
                    "Checking the speech runtime…",
                    "Settings will appear when the service responds.",
                )
            };
            return col()
                .gap_5()
                .child(self.state_note(title, detail))
                .when(self.pending.is_none(), |v| {
                    v.child(row().child(self.primary(cx, "retry", "Retry", Run(A::Inspect))))
                });
        }
        match self.page {
            Page::General => self.general_page(cx),
            Page::Speech => self.profiles_page(cx),
            Page::Updates => self.updates_page(cx),
            Page::Reliability => self.health(cx),
            Page::Advanced => self.advanced_page(cx),
            Page::Sound => self.sound_page(cx),
            Page::Focus => col()
                .gap_5()
                .child(self.focus_settings(cx))
                .child(self.projects(cx)),
            Page::Setup => self.setup_page(cx),
            Page::Review => self.review_page(cx),
            Page::Complete => self.complete_page(cx),
            Page::Models => self.models(cx),
            Page::Settings => self.settings_page(cx),
            Page::Library => self.library_page(cx),
            Page::Storage => self.storage_page(cx),
        }
    }

    fn general_page(&self, cx: &Context<Self>) -> Div {
        let cfg = &self.info["current"];
        let p = self.palette;
        let state = self.readiness(crate::runtime::millis());
        let (readiness, detail) = self.readiness_copy(state);
        let (label, action) = self.listener_action();
        let fresh = self.snapshot_fresh(crate::runtime::millis());
        let missing_output = fresh && self.saved_output().is_none();
        let fix = match state {
            _ if missing_output => Some(("playback", "Sound", Navigate(Page::Sound))),
            super::Readiness::SpeechOff => Some(("playback", "Sound", Navigate(Page::Sound))),
            super::Readiness::Paused => Some(("resume", "Resume speech", Snooze(0))),
            super::Readiness::AssistantsMuted => {
                Some(("connections", "Assistants", Navigate(Page::Speech)))
            }
            _ => None,
        };
        let quiet_action =
            self.can_stop_speech() || state == super::Readiness::Listening && !missing_output;
        let command = |id: &str, name: &str, intent| {
            self.button_base(cx, id.into(), name.into(), intent)
                .px(px(if self.compact { 9. } else { 13. }))
                .bg(rgb(if quiet_action {
                    super::signal::EDGE
                } else {
                    super::signal::BRASS
                }))
                .border_color(rgb(if quiet_action {
                    super::signal::BUTTON_EDGE
                } else {
                    super::signal::BRASS
                }))
                .text_color(rgb(if quiet_action {
                    super::signal::FOREGROUND
                } else {
                    super::signal::FACE
                }))
                .hover(|s| {
                    s.bg(rgb(super::signal::BUTTON_HOVER))
                        .text_color(rgb(super::signal::FACE))
                })
                .active(|s| {
                    s.bg(rgb(super::signal::BUTTON_PRESSED))
                        .text_color(rgb(super::signal::FACE))
                })
                .focus_visible(|s| {
                    focus_ring(s, super::signal::FOREGROUND).border_color(rgb(super::signal::FACE))
                })
                .debug_selector(move || format!("overview-{id}"))
        };
        let controls = if let Some((id, name, intent)) = fix {
            row()
                .child(self.button(cx, "listen", label, action))
                .child(command(id, name, intent))
        } else {
            row()
                .when(fresh && self.speech_off(), |r| {
                    r.child(self.button(cx, "speech-settings", "Sound", Navigate(Page::Sound)))
                })
                .child(command("listen", label, action))
        };
        let needs = if state == super::Readiness::Listening && !missing_output && !self.speaking() {
            self.attention()
        } else {
            None
        };
        let title = match needs {
            _ if self.speaking() && fresh && !missing_output => "Speaking".into(),
            _ if missing_output => "Output unavailable".to_string(),
            None => readiness.to_string(),
            _ => "Listening".into(),
        };
        let lamp = if missing_output {
            super::signal::OUTPUT_ERROR
        } else if !fresh {
            super::signal::UNKNOWN
        } else if self.speaking() {
            super::signal::BRIGHT
        } else if needs.is_some() || state != super::Readiness::Listening {
            super::signal::BRASS
        } else {
            super::signal::LISTENING
        };
        let mut text = col()
            .flex_1()
            .min_w_0()
            .gap_1()
            .child(heading(title).text_size(px(24.)).line_height(px(29.)));
        if let Some(issue) = &needs {
            text = text.child(
                hint(issue.clone())
                    .text_color(rgb(super::signal::BRASS))
                    .opacity(1.),
            );
        }
        let main = row()
            .flex_1()
            .min_w_0()
            .gap(px(self.horizontal(8., 18.)))
            .when(needs.is_some(), |v| {
                v.debug_selector(|| "attention-needed".into())
            })
            .child(self.flow.beacon(
                lamp,
                self.compact,
                fresh
                    && !missing_output
                    && (self.speaking() || state == super::Readiness::Listening),
            ))
            .child(text);
        let primary = self
            .flow
            .instrument()
            .px(px(self.horizontal(14., 20.)))
            .py(px(if self.short {
                4.
            } else {
                self.vertical(8., 20.)
            }))
            .gap(px(if self.short {
                4.
            } else {
                self.vertical(7., 16.)
            }))
            .child(if self.reflow {
                col()
                    .gap_2()
                    .child(main.flex_none().flex_wrap())
                    .child(controls.flex_wrap())
            } else {
                row().child(main).child(controls)
            })
            .when(
                missing_output
                    || !matches!(
                        state,
                        super::Readiness::Listening | super::Readiness::Stopped
                    )
                    || state == super::Readiness::Stopped
                        && (self.pending_listening_changes().is_some() || self.speech_off()),
                |v| {
                    v.child(
                        hint(if missing_output {
                            "Reconnect the device or choose another in Settings."
                        } else {
                            detail
                        })
                        .text_color(rgb(super::signal::LABEL))
                        .opacity(1.),
                    )
                },
            )
            .when(fresh, |v| {
                v.child(
                    self.playback_strip(self.compact)
                        .border_t_1()
                        .border_color(rgb(super::signal::RULE))
                        .pt(px(if self.short {
                            3.
                        } else {
                            self.vertical(6., 15.)
                        })),
                )
            })
            .debug_selector(|| "readiness-summary".into());
        let mut live = Vec::new();
        let wide = !self.compact;
        for agent in super::profiles::assistants() {
            let id = agent.id();
            let status = &self.info["status"];
            let direct = status[format!("{id}_hook_installed")]
                .as_bool()
                .or_else(|| self.integrations.before[id]["registered"].as_bool());
            let observed = status["speech_hooks"][id]["current_session"] == true;
            let enabled = self.assistant_enabled(id);
            let error = status[format!("{id}_hook_error")] == true;
            if direct != Some(true)
                && !observed
                && !error
                && enabled != Some(true)
                && !crate::speech_profiles::selected(cfg, id).is_object()
            {
                continue;
            }
            let issue = if !fresh || enabled.is_none() {
                Some("Status unknown")
            } else if enabled == Some(false) {
                Some("Updates off")
            } else if !observed && direct != Some(true) {
                Some(if direct == Some(false) {
                    "No direct hooks"
                } else {
                    "Connection unknown"
                })
            } else {
                None
            };
            let (voice, events) = self.saved_profile_summary(agent);
            let edit = self
                .button(
                    cx,
                    format!("assistant-{id}"),
                    "Edit",
                    OpenAssistant(agent, false),
                )
                .aria_label(gpui::SharedString::from(format!(
                    "Edit voice and events for {}. {events}",
                    agent.label()
                )))
                .tooltip(move |_, cx| cx.new(|_| super::motion::FullName(events.clone())).into());
            let voice_line = div()
                .min_w_0()
                .flex_1()
                .when(self.compact, |v| v.text_size(px(14.)).line_height(px(18.)))
                .debug_selector(move || format!("overview-voice-{id}"))
                .child(voice);
            let edit = edit
                .when(wide, |b| {
                    b.gap_1()
                        .child(super::icons::navigation(Page::Settings, p.accent))
                })
                .px_2()
                .h(px(if self.compact { 24. } else { 32. }))
                .text_color(rgb(p.accent))
                .bg(rgb(p.surface))
                .border_color(rgb(p.surface))
                .debug_selector(move || format!("overview-edit-{id}"));
            let sample_label = self.saved_test_label(id);
            let sample = self
                .button(
                    cx,
                    format!("sample-{id}"),
                    if self.compact && sample_label == "Test voice…" {
                        "Test…"
                    } else {
                        sample_label
                    },
                    TestAssistant(agent),
                )
                .h(px(if wide { 32. } else { 28. }))
                .when(sample_label == "Test voice…", |button| {
                    button
                        .gap_1()
                        .child(super::icons::quick(super::icons::Quick::Play, p.accent))
                })
                .px_2()
                .text_size(px(13.))
                .aria_label(gpui::SharedString::from(format!(
                    "{} · {}",
                    sample_label,
                    agent.label()
                )))
                .debug_selector(move || format!("sample-{id}"));
            let source = super::signal::source(id, p.dark());
            let name = heading(agent.label()).text_size(px(if wide { 20. } else { 16. }));
            let actions = row()
                .when(self.reflow, |r| r.flex_wrap())
                .child(sample.when(self.reflow, |b| b.h_auto()))
                .child(edit.when(self.reflow, |b| b.h_auto()));
            let voice = voice_line.flex_none().text_color(rgb(p.muted));
            let mut info = col().min_w_0().gap(px(if self.short {
                1.
            } else if wide {
                14.
            } else {
                3.
            }));
            let show_delivery = state == super::Readiness::Listening || (fresh && error);
            let delivery = || {
                self.delivery_row(cx, agent)
                    .flex_none()
                    .w_full()
                    .debug_selector(move || format!("overview-delivery-{id}"))
            };
            info = if wide {
                info.child(row().gap_3().child(source).child(name))
                    .when(show_delivery, |v| {
                        v.child(delivery().min_h(px(32.)).flex_wrap())
                    })
                    .child(
                        col()
                            .border_t_1()
                            .border_color(rgb(p.line))
                            .pt_3()
                            .gap_3()
                            .child(voice)
                            .child(actions),
                    )
            } else {
                let title = row()
                    .when(self.reflow, |r| r.flex_wrap())
                    .child(name)
                    .child(div().flex_1())
                    .child(actions);
                info.flex_1().child(title).child(voice)
            };
            if state != super::Readiness::Listening
                && !error
                && let Some(issue) = issue
            {
                info = info.child(hint(issue).text_color(rgb(p.amber)).opacity(1.));
            }
            if !wide && show_delivery {
                info = info.child(delivery());
            }
            let card = if wide {
                info.flex_1()
                    .p(px(18.))
                    .bg(rgb(p.panel))
                    .border_1()
                    .border_color(rgb(p.line))
                    .rounded(px(20.))
            } else {
                row()
                    .items_start()
                    .gap(px(10.))
                    .py(px(if self.short { 2. } else { 7. }))
                    .child(super::signal::source(id, p.dark()))
                    .child(info)
            }
            .child(self.flow.measure(Some(agent)))
            .debug_selector(move || format!("saved-{id}"));
            live.push(card);
        }
        let secondary = |id, label, page| {
            let button = self.button(cx, id, label, Navigate(page));
            if live.is_empty() {
                button
            } else {
                button
                    .bg(rgb(p.bg))
                    .border_color(rgb(p.bg))
                    .text_color(rgb(p.accent))
                    .px_2()
            }
        };
        let actions = row()
            .justify_between()
            .when(self.reflow, |r| r.flex_wrap())
            .child(heading("Assistants").text_size(px(18.)))
            .child(div().flex_1())
            .child(secondary("setup", "Set up…", Page::Setup))
            .when(
                live.is_empty() && state != super::Readiness::AssistantsMuted,
                |r| {
                    r.child(
                        secondary("connection", "Connect assistant", Page::Speech)
                            .debug_selector(|| "overview-manage".into()),
                    )
                },
            );
        let agents = col()
            .gap(px(self.vertical(4., 8.)))
            .child(actions)
            .when(live.is_empty(), |section| {
                section.child(self.state_note(
                    "Connect your first assistant",
                    "Choose a voice in Assistants before connecting.",
                ))
            })
            .when(!live.is_empty(), |v| {
                if !wide {
                    return v.child(self.fields(live));
                }
                let mut cards = live.into_iter();
                let mut channels = col().gap_3();
                while let Some(first) = cards.next() {
                    let mut pair = row().items_stretch().gap_3().child(first);
                    if let Some(second) = cards.next() {
                        pair = pair.child(second);
                    }
                    channels = channels.child(pair);
                }
                v.child(channels)
            });
        col()
            .gap(px(if self.short {
                5.
            } else {
                self.vertical(10., 18.)
            }))
            .child(primary)
            .when(
                fresh && self.running() && !self.speech_off() && state != super::Readiness::Paused,
                |v| v.child(self.snooze_control(self.compact, cx)),
            )
            .child(agents)
            .when_some(self.library.transfer_summary(), |page, text| {
                page.child(self.block(
                    "Voices from an earlier version",
                    vec![setting(
                        text,
                        "The original files and your voice choices are unchanged.",
                        self.button(
                            cx,
                            "review-previous",
                            "Review voices",
                            Navigate(Page::Library),
                        ),
                    )],
                ))
            })
    }

    fn sound_page(&self, cx: &Context<Self>) -> Div {
        let cfg = &self.prefs.values;
        let on = cfg["speech_enabled"] == true && cfg["speak_mode"] != "off";
        let mut output = vec![
            setting(
                "Audio enabled",
                if self.prefs.before["speak_mode"] == "off" {
                    "Turning on restores final summaries for assistants using the previous default."
                } else {
                    "All assistants and previews."
                },
                self.toggle(
                    cx,
                    "speech_enabled",
                    "Audio enabled",
                    on,
                    Select(Settings, "speech_enabled", (!on).into()),
                ),
            ),
            self.output_setting(cx),
        ];
        if matches!(
            self.prefs.before["speak_mode"].as_str(),
            Some("requests_only" | "commentary_only")
        ) {
            output.push(self.picker(cx, Settings, "speak_mode", "Legacy mode"));
        }
        let audio = self.block("Output", output);
        let alerts = self.block(
            "Notification sounds",
            vec![self.volume(cx, "chime_volume_percent", "Chime volume · all assistants")],
        );
        let page = col().gap_5().child(audio);
        #[cfg(target_os = "macos")]
        let page = page.child(self.ducking_panel(cx));
        page.child(alerts)
    }

    #[cfg(target_os = "macos")]
    fn ducking_panel(&self, cx: &Context<Self>) -> Div {
        use crate::ducking::Stage;
        let status = match self.ducking.stage {
            Stage::RestartRequired => {
                return self.block(
                    "Background audio",
                    vec![setting(
                        "Could not verify audio shutdown",
                        "Quit the manager to release system audio before trying again.",
                        if self.ducking.requested() {
                            self.button(cx, "ducking-off", "Turn off ducking", Ducking)
                        } else {
                            self.button(cx, "ducking-quit", "Quit manager", Quit)
                        },
                    )],
                );
            }
            Stage::Review => "Other apps on the default output will get quieter, including calls.",
            Stage::Off | Stage::Starting | Stage::On => {
                "Lower other apps during Jarvis speech, including calls."
            }
            Stage::Stopping => "Stopping audio processing…",
            Stage::Unsupported => {
                "Paused. Requires macOS 14.2 or later and a stereo output without input channels."
            }
            Stage::DifferentOutput => {
                "Paused. Choose the default output, then switch ducking off and on."
            }
            Stage::Unavailable => {
                "Paused. Check system audio access and stereo output, then switch off and on."
            }
        };
        let mut rows = vec![setting(
            "Audio ducking",
            status,
            self.toggle(
                cx,
                "ducking",
                "Audio ducking",
                self.ducking.requested(),
                Ducking,
            ),
        )];
        if self.ducking.stage == Stage::Review {
            rows.push(col().py_2().gap_2()
                .child("macOS may ask for system audio access.")
                .child(hint("Jarvis processes other apps’ audio on this Mac, including calls. No audio is saved or sent."))
                .child(hint("Ducking resumes after restarts and updates until you switch it off."))
                .child(hint("Start at low volume. Balance Jarvis and other apps before a call."))
                .child(row().flex_wrap()
                    .child(self.primary(cx,"enable-ducking","Enable ducking", ConfirmDucking))
                    .child(self.button(cx,"cancel-ducking","Cancel", CancelDucking))));
        }
        rows.push(setting(
            "System audio access",
            "Revoke permission in macOS.",
            self.button(
                cx,
                "ducking-privacy",
                "Privacy settings",
                Link(
                    "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture",
                ),
            ),
        ));
        self.block("Background audio", rows)
    }

    fn defaults_panel(&self, cx: &Context<Self>) -> Div {
        let ink = self.palette.accent;
        let mut manual = vec![
            hint("For manual playback and assistants without their own voice."),
            row()
                .flex_wrap()
                .gap_2()
                .py_2()
                .child(
                    self.button(
                        cx,
                        "test",
                        if self.preview_gate().is_some() {
                            "View sample"
                        } else {
                            "Test voice…"
                        },
                        TestDefault,
                    )
                    .aria_label(self.manual_label())
                    .when(self.preview_gate().is_none(), |b| {
                        b.gap_1()
                            .child(super::icons::quick(super::icons::Quick::Play, ink))
                    }),
                )
                .child(self.button(
                    cx,
                    "manual-options",
                    if self.manual_options {
                        "Hide defaults"
                    } else {
                        "Edit defaults"
                    },
                    ToggleManual,
                )),
        ];
        if self.manual_options {
            manual.push(self.picker(cx, Settings, "tts", "Voice engine"));
            manual.push(self.picker(cx, Settings, "line_language", "Language"));
            manual.push(self.volume(cx, "volume_percent", "Default volume"));
        }
        self.block("Playback defaults", manual)
    }

    fn updates_page(&self, cx: &Context<Self>) -> Div {
        let runtime = self.info["runtime_version"]
            .as_str()
            .unwrap_or("Bundled runtime");
        let current = env!("JARVIS_VERSION");
        let update = self.release["latest"]
            .as_str()
            .filter(|s| crate::updater::newer(s));
        let detail = match update {
            Some(tag) => format!("Installed {current} → {tag}"),
            None if self.release["latest"] == current => format!("Installed version {current}"),
            None => match self.release["latest"].as_str() {
                Some(tag) => format!("Installed {current} · Latest {tag}"),
                None => format!("Installed {current} · No current check"),
            },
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
            .child(super::icons::navigation(Page::Updates, self.palette.accent))
            .child(
                col()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(heading(release_text(&self.release)))
                    .child(hint(detail))
                    .when(self.release["checked_ms"].is_u64(), |v| {
                        v.child(hint(format!(
                            "Checked {} in this session",
                            last_seen(&self.release["checked_ms"], crate::runtime::millis())
                        )))
                    }),
            )
            .child(action);
        let releases = self.block(
            "Software",
            vec![
                setting("Speech runtime", "", hint(runtime)),
                setting(
                    "Latest stable release",
                    "On GitHub",
                    self.button(
                        cx,
                        "downloads",
                        "View release",
                        Link(if cfg!(windows) {
                            "https://github.com/reitenji/jarvis-line/releases?q=windows-v"
                        } else {
                            "https://github.com/reitenji/jarvis-line/releases?q=macos-v"
                        }),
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

    fn settings_page(&self, cx: &Context<Self>) -> Div {
        self.block(
            "Application",
            vec![
                self.picker(cx, Settings, "desktop_theme", "Appearance"),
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
                    "Background controls",
                    if shell::has_tray(cx) {
                        "Closing Settings keeps Jarvis available."
                    } else {
                        "Tray unavailable. Closing Settings quits Jarvis Line."
                    },
                    self.button(cx, "quit", "Quit manager", Quit),
                ),
            ],
        )
    }

    fn advanced_page(&self, cx: &Context<Self>) -> Div {
        let queue = self.block(
            "Speech queue",
            vec![self.picker(cx, Settings, "max_queue_size", "Maximum queue")],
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
        col().gap_5().child(self.defaults_panel(cx)).child(queue).child(self.desktop_settings(cx)).child(custom)
            .child(hint("Keep secrets in environment variables. Choose Custom command in Playback defaults to enable the executable."))
    }

    pub(super) fn assistant_connection(&self, cx: &Context<Self>, agent: Assistant) -> Div {
        let id = agent.id();
        if !self.snapshot_fresh(crate::runtime::millis()) {
            return setting(
                "Connection status unknown",
                "",
                self.button(cx, "retry-listener", "Refresh", Run(A::Inspect)),
            );
        }
        let Some(registered) = self.info["status"][format!("{id}_hook_installed")]
            .as_bool()
            .or_else(|| self.integrations.before[id]["registered"].as_bool())
        else {
            return setting(
                "Connection not verified",
                "",
                self.button(
                    cx,
                    "retry-integrations",
                    "Check connection",
                    Run(A::Integrations),
                ),
            );
        };
        let enabled = match agent {
            Assistant::Codex => "integration_codex_enabled",
            Assistant::Claude => "integration_claude_enabled",
            Assistant::Antigravity => "integration_antigravity_enabled",
        };
        let label = if registered { "Disconnect" } else { "Connect" };
        let detail = match (agent, registered) {
            (Assistant::Codex, false) => {
                "Register the SessionStart and PermissionRequest hooks for this account and turn on spoken updates from Codex. Review the hooks in Codex with /hooks."
            }
            (Assistant::Codex, true) => {
                "Remove the direct Jarvis hooks for this account and turn off spoken updates from Codex. Other hooks and instructions stay in place. Review remaining hooks in Codex with /hooks."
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
        if !self.prefs.values[enabled].is_boolean()
            || self.info["status"][format!("{id}_hook_error")] == true
        {
            return setting(
                "Connection unavailable",
                "Check the runtime and hook status.",
                self.button(cx, "retry-state", "Refresh", Run(A::Inspect)),
            );
        }
        let name = format!("{} speech", agent.label());
        let on = self.prefs.values[enabled] == true;
        let status = if registered {
            "Hooks installed"
        } else {
            "No direct hooks"
        };
        let action = || {
            self.button(cx, format!("connect-{id}"), label, confirm.clone())
                .debug_selector(|| "connection-action".into())
                .aria_label(format!("{label} {}", agent.label()))
        };
        let bar = row()
            .flex_wrap()
            .gap_2()
            .py_1()
            .child(self.toggle(
                cx,
                enabled,
                &name,
                on,
                Select(Settings, enabled, (!on).into()),
            ))
            .child(heading(name))
            .child(div().flex_1())
            .child(hint(status))
            .child(self.details_toggle(cx, agent))
            .when(!registered, |r| r.child(action()));
        col()
            .gap_1()
            .child(bar)
            .when(self.connection_details == Some(agent), |v| {
                let mut rows = self.connection_rows(cx, agent);
                if agent == Assistant::Codex {
                    rows.push(setting(
                        "Optional Codex plugin",
                        "Use one connection per event.",
                        self.button(cx, "plugin", "Copy plugin setup", Run(A::PluginSetup)),
                    ));
                }
                if registered {
                    rows.push(setting(
                        format!("{} connection", agent.label()),
                        "Removes Jarvis hooks and turns off speech.",
                        action(),
                    ));
                }
                v.child(self.fields(rows))
            })
    }

    pub(super) fn details_toggle(
        &self,
        cx: &Context<Self>,
        agent: Assistant,
    ) -> gpui::Stateful<Div> {
        let label = match (self.page, self.connection_details == Some(agent)) {
            (Page::Speech, false) => "Connection",
            (_, true) => "Hide details",
            (_, false) => "Details",
        };
        self.button(
            cx,
            format!("connection-details-{}", agent.id()),
            label,
            ConnectionDetails(agent),
        )
        .min_w(px(128.))
        .debug_selector(|| "connection-toggle".into())
        .aria_label(format!("{label} settings for {}", agent.label()))
    }
    pub(super) fn connection_rows(&self, cx: &Context<Self>, agent: Assistant) -> Vec<Div> {
        let id = agent.id();
        let language = crate::speech_profiles::language(&self.info["current"], id);
        let mut items = Vec::new();
        if agent == Assistant::Codex {
            items.push(
                col()
                    .gap_1()
                    .py_2()
                    .child(
                        row()
                            .flex_wrap()
                            .gap_3()
                            .child(heading("Hook review"))
                            .child(self.button(
                                cx,
                                "check-hooks",
                                if self.hook_review.is_null() {
                                    "Check approval"
                                } else {
                                    "Check again"
                                },
                                Run(A::CheckHooks),
                            )),
                    )
                    .child(hint(self.hook_review["summary"].as_str().unwrap_or(
                        "Read-only check. Manage permissions in Codex /hooks.",
                    ))),
            );
        }
        let receipt = &self.info["status"]["speech_hooks"][id];
        let now = crate::runtime::millis();
        let played = last_seen(&receipt["played_ms"], now);
        let session = if agent == Assistant::Antigravity {
            String::new()
        } else {
            let sent = match receipt["sent"].as_bool() {
                Some(true) => " · instructions sent",
                Some(false) => " · no new instructions",
                None => "",
            };
            format!(
                "Session start · {}{sent}   /   ",
                last_seen(&receipt["session_ms"], now)
            )
        };
        items.push(hint(format!("{session}Last playback · {played}")).py_2());
        items.push(setting(
            agent.instruction_file(),
            format!(
                "{language} · Review the voice and instructions for {}.",
                agent.label()
            ),
            self.button(
                cx,
                format!("instructions-{id}"),
                "View instructions",
                OpenAssistant(agent, true),
            ),
        ));
        items
    }

    fn storage_page(&self, cx: &Context<Self>) -> Div {
        let summary = match self.storage["eligible_files"].as_u64() {
            None if self.error => {
                self.state_note("Storage unavailable", "Choose Refresh to check again.")
            }
            None => self.state_note(
                "Calculating size…",
                "Checking old jobs and temporary audio files.",
            ),
            Some(0) => self.state_note(
                "Nothing to clean up",
                "Settings, saved audio and voice models stay on disk.",
            ),
            Some(count) => {
                let confirm = Confirm(
                    format!("Remove {}?", STORAGE_TITLE.to_lowercase()),
                    "Remove abandoned audio jobs, temporary writes and rotated logs. Settings, saved audio and voice models stay on disk.".into(),
                    A::Storage(true),
                );
                let space = self.storage["eligible_bytes"]
                    .as_u64()
                    .map(|bytes| {
                        if bytes < 100_000 {
                            "Less than 0.1 MB".to_owned()
                        } else {
                            format!("About {:.1} MB", bytes as f64 / 1e6)
                        }
                    })
                    .unwrap_or_else(|| "Size unknown".to_owned());
                self.fields(vec![setting(
                    if count == 1 {
                        "1 eligible file".into()
                    } else {
                        format!("{count} eligible files")
                    },
                    format!("{space}. Settings, saved audio and voice models are kept."),
                    self.button(cx, "clean", "Clean up…", confirm),
                )])
            }
        };
        let back = self
            .button(
                cx,
                "storage-back",
                "Back to Activity",
                Navigate(Page::Reliability),
            )
            .debug_selector(|| "detail-back".into());
        col().gap_4().child(row().child(back)).child(
            col()
                .gap_2()
                .child(heading(STORAGE_TITLE).text_size(px(17.)))
                .child(summary),
        )
    }

    fn health(&self, cx: &Context<Self>) -> Div {
        let now = crate::runtime::millis();
        let current = self.snapshot_fresh(now)
            && self.diagnostic["deliveries"].is_array()
            && self.diagnostic["generated_at_ms"]
                .as_u64()
                .filter(|stamp| *stamp > 0)
                .and_then(|stamp| now.checked_sub(stamp))
                .is_some_and(|age| age <= 30_000);
        if !current {
            let checking = self.diagnostic.is_null()
                && (matches!(self.pending, Some(A::Inspect | A::Diagnostics))
                    || matches!(self.queued, Some(A::Inspect | A::Diagnostics)));
            return col()
                .gap_5()
                .child(
                    if checking {
                        self.state_note(
                            "Checking activity…",
                            "Reading recent events and playback status.",
                        )
                    } else {
                        self.state_note(
                            "Activity unknown",
                            "No current snapshot. Choose Refresh to check again.",
                        )
                    }
                    .debug_selector(|| "activity-unknown".into()),
                )
                .when(!checking, |r| r.child(self.storage_controls(cx)));
        }
        col()
            .gap_5()
            .child(
                self.delivery_history(cx)
                    .debug_selector(|| "activity-history".into()),
            )
            .child(self.runtime_health(cx))
            .child(self.storage_controls(cx))
    }

    fn runtime_health(&self, cx: &Context<Self>) -> Div {
        let d = &self.diagnostic;
        let mut items = vec![
            setting(
                "Listener",
                self.listener_status(),
                self.button(
                    cx,
                    "restart",
                    "Restart",
                    Run(A::Recover("restart-runtime".into())),
                ),
            ),
            setting("Player", "", hint(self.worker_status())),
            setting(
                "Queue",
                match d["health"].as_str() {
                    Some("healthy" | "Healthy") => "",
                    Some("degraded") => "Check the recommendations below",
                    Some("action_required") => "Action required",
                    _ => "Health unknown",
                },
                hint(self.queue_status()),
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
                        self.manual_label()
                    },
                    if action == "test-tts" {
                        TestDefault
                    } else {
                        Run(A::Recover(action.into()))
                    },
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

    fn delivery_history(&self, cx: &Context<Self>) -> Div {
        let p = self.palette;
        let recent = self.diagnostic["deliveries"]
            .as_array()
            .map_or(&[][..], |items| &items[..items.len().min(12)]);
        let entries = recent.iter().take(if self.history_expanded {
            recent.len()
        } else {
            4
        });
        let age = crate::runtime::millis()
            .saturating_sub(self.diagnostic["generated_at_ms"].as_u64().unwrap_or(0))
            / 1000;
        let busy = self.can_stop_speech();
        col()
            .gap_1()
            .when(busy, |v| {
                v.child(
                    self.flow
                        .instrument()
                        .px_4()
                        .py_3()
                        .mb_2()
                        .child(self.playback_strip(self.compact)),
                )
            })
            .child(
                row()
                    .justify_between()
                    .child(
                        row()
                            .gap_1()
                            .child(super::icons::quick(super::icons::Quick::Clock, p.accent))
                            .child(heading("Recent events").text_size(px(17.))),
                    )
                    .when(recent.len() > 4, |r| {
                        let label = if self.history_expanded {
                            "Show less".to_string()
                        } else {
                            format!("Show all {}", recent.len())
                        };
                        r.child(
                            self.button(cx, "toggle-activity-history", label, ToggleHistory)
                                .debug_selector(|| "toggle-activity-history".into())
                                .px_2()
                                .text_size(px(13.)),
                        )
                    }),
            )
            .child(hint(format!(
                "Updated {age}s ago · Local chat IDs · Playback can finish without sound."
            )))
            .when(
                self.diagnostic["deliveries"]
                    .as_array()
                    .is_some_and(Vec::is_empty),
                |r| {
                    r.child(
                        self.state_note(
                            "No recent activity",
                            "Completed, failed and skipped updates will appear here.",
                        )
                        .mt_2(),
                    )
                },
            )
            .children(entries.map(|item| super::preferences::decision(item, p, self.compact)))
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

    pub(super) fn speech_back(&self, cx: &Context<Self>) -> gpui::Stateful<Div> {
        self.button(
            cx,
            "voice-back",
            "Back to Voice Library",
            Navigate(Page::Library),
        )
        .debug_selector(|| "detail-back".into())
    }

    fn models(&self, cx: &Context<Self>) -> Div {
        let tts = &self.voices["tts"];
        let mut base = col().gap_4().child(row().child(self.speech_back(cx)));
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
                    gpui::div()
                        .id("active-model")
                        .max_w(gpui::px(250.))
                        .child(super::motion::ModelName(name.into())),
                ));
            }
            if let Some(scale) = self.voices["length_scale"].as_f64() {
                options.push(setting(
                    "Speech length",
                    "Higher values slow speech.",
                    hint(format!("{scale}×")),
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
            options.push(self.switch(
                cx,
                Voice,
                "warm_tts",
                "Keep model loaded",
                "Faster playback between updates uses more memory.",
            ))
        }
        if !options.is_empty() {
            base = base.child(self.block(
                match tts.as_str() {
                    Some("piper") => "Piper",
                    Some("kokoro") => "Kokoro",
                    Some("macos" | "system") => "System voice",
                    _ => "Settings",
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
