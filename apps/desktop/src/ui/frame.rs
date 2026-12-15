use super::{
    Desktop, Intent, Overlay,
    controls::*,
    icons,
    state::{Page, value_label},
    theme::Palette,
};
use crate::runtime::Action;
use gpui::{Context, Div, FontWeight, Role, SharedString, Window, div, prelude::*, px, rgb};

fn minutes_remaining(until_ms: u64, now_ms: u64) -> u64 {
    until_ms.saturating_sub(now_ms).div_ceil(60_000)
}

#[test]
fn snooze_counts_partial_minutes_until_expiration() {
    let now = 6_000_000;
    assert_eq!(minutes_remaining(now + 900_000, now), 15);
    assert_eq!(minutes_remaining(now + 1, now), 1);
    assert_eq!(minutes_remaining(now, now), 0);
    assert_eq!(minutes_remaining(0, now), 0);
}

impl Desktop {
    fn snoozed_minutes(&self) -> u64 {
        let until = self.info["current"]["snooze_until_ms"]
            .as_u64()
            .unwrap_or(0);
        minutes_remaining(until, crate::runtime::millis())
    }

    fn status_badge(&self) -> Div {
        let p = self.palette;
        let (label, ink, fill) = if self.speaking() {
            ("Speaking", p.accent, p.selected)
        } else if self.online && self.snoozed_minutes() > 0 {
            ("Snoozed", p.amber, p.paused)
        } else if self.running() && self.online {
            (self.status(), p.green, p.success)
        } else {
            (self.status(), p.muted, p.panel)
        };
        row()
            .gap(px(6.))
            .flex_shrink_0()
            .rounded_full()
            .px(px(10.))
            .py(px(4.))
            .bg(rgb(fill))
            .text_color(rgb(ink))
            .font_weight(FontWeight::SEMIBOLD)
            .text_size(px(13.))
            .line_height(px(19.))
            .child(if self.speaking() {
                self.speaking_wave()
            } else {
                div().size(px(7.)).bg(rgb(ink)).rounded_full()
            })
            .child(label)
    }

    fn title(&self, scale: f32) -> Div {
        row()
            .flex_1()
            .gap(px(10.))
            .h_full()
            .child(self.brand(scale))
            .child(
                col()
                    .child(heading("Jarvis Line").text_size(px(17.)))
                    .child(
                        hint(format!("Version {}", env!("CARGO_PKG_VERSION"))).text_size(px(12.)),
                    ),
            )
    }

    fn header(&self, scale: f32, cx: &Context<Self>) -> Div {
        let p = self.palette;
        let title = self.title(scale).when(cfg!(windows), |el| {
            el.window_control_area(gpui::WindowControlArea::Drag)
        });
        let mut header = row()
            .flex_shrink_0()
            .bg(rgb(p.sidebar))
            .h(px(62.))
            .px_5()
            .gap_4()
            .border_b_1()
            .border_color(rgb(p.line))
            .child(title)
            .child(self.status_badge());
        if cfg!(windows) {
            let buttons = [
                ("Minimize to tray", 0xffbd44, "−", Intent::Close),
                ("Maximize or restore", 0x32c85b, "+", Intent::Zoom),
                ("Close to tray", 0xff605c, "×", Intent::Close),
            ];
            header =
                header.child(
                    row()
                        .group("lights")
                        .gap_0()
                        .children(buttons.into_iter().map(|(name, color, glyph, event)| {
                            div()
                                .id(name)
                                .size(px(26.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .tab_stop(self.overlay.is_none())
                                .focusable()
                                .role(Role::Button)
                                .aria_label(name)
                                .rounded_full()
                                .border_1()
                                .border_color(rgb(p.sidebar))
                                .focus_visible(|s| s.border_color(rgb(p.accent)))
                                .child(
                                    row()
                                        .size(px(14.))
                                        .rounded_full()
                                        .justify_center()
                                        .text_size(px(12.))
                                        .line_height(px(13.))
                                        .font_weight(FontWeight::BOLD)
                                        .bg(rgb(color))
                                        .text_color(rgb(color))
                                        .group_hover("lights", |s| s.text_color(rgb(0x302622)))
                                        .child(glyph),
                                )
                                .on_click(cx.listener(move |view, _, w, cx| {
                                    view.handle(event.clone(), w, cx)
                                }))
                        })),
                );
        }
        header
    }

    fn sidebar(&self, compact: bool, cx: &Context<Self>) -> Div {
        let selected = self.page.parent();
        let p = self.palette;
        let hook = |label, enabled| {
            row()
                .justify_between()
                .text_size(px(13.))
                .line_height(px(18.))
                .child(label)
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(if enabled { p.green } else { p.muted }))
                        .child(if enabled { "On" } else { "Off" }),
                )
        };
        col()
            .w(px(if compact { 168. } else { 188. }))
            .flex_shrink_0()
            .bg(rgb(p.sidebar))
            .border_r_1()
            .border_color(rgb(p.line))
            .p(px(if compact { 8. } else { 12. }))
            .gap(px(if compact { 2. } else { 4. }))
            .child(
                hint("Settings")
                    .px_2()
                    .py_1()
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .children(Page::NAV.into_iter().map(|page| {
                let on = page == selected;
                let bg = if on { p.primary } else { p.sidebar };
                row()
                    .id(SharedString::from(format!("nav-{}", page.name())))
                    .focusable()
                    .tab_stop(true)
                    .role(Role::Button)
                    .aria_label(page.name())
                    .aria_selected(on)
                    .h(px(if compact { 33. } else { 38. }))
                    .px_2()
                    .gap(px(10.))
                    .rounded(px(8.))
                    .cursor_pointer()
                    .bg(rgb(bg))
                    .border_1()
                    .border_color(rgb(bg))
                    .text_color(rgb(if on { 0xffffff } else { p.ink }))
                    .font_weight(if on {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .hover(move |s| s.bg(rgb(if on { p.primary_hover } else { p.panel })))
                    .focus_visible(|s| s.border_color(rgb(p.accent)))
                    .child(icons::navigation(page))
                    .child(page.name())
                    .on_click(
                        cx.listener(move |view, _, w, cx| {
                            view.handle(Intent::Navigate(page), w, cx)
                        }),
                    )
            }))
            .child(div().flex_1())
            .child(
                col()
                    .gap(px(3.))
                    .mx_2()
                    .pt_2()
                    .pb_1()
                    .border_t_1()
                    .border_color(rgb(p.line))
                    .child(hint("Direct hooks").font_weight(FontWeight::SEMIBOLD))
                    .when(!self.online, |v| v.child(hint("Unavailable")))
                    .when(self.online, |v| {
                        v.child(hook(
                            "Codex",
                            self.info["status"]["codex_hook_installed"] == true,
                        ))
                    })
                    .when(
                        self.online
                            && self.integrations.values["claude"]["registered"].is_boolean(),
                        |v| {
                            v.child(hook(
                                "Claude Code",
                                self.integrations.values["claude"]["registered"] == true,
                            ))
                        },
                    )
                    .when(
                        self.online
                            && self.integrations.values["antigravity"]["registered"].is_boolean(),
                        |v| {
                            v.child(hook(
                                "Antigravity",
                                self.integrations.values["antigravity"]["registered"] == true,
                            ))
                        },
                    ),
            )
    }
    fn footer(&self, cx: &Context<Self>) -> Div {
        let p = self.palette;
        let dirty = self.current_dirty();
        let progress = format!("Downloading model · {}%", self.library.percent);
        let text = match self.queued.as_ref().or(self.pending.as_ref()) {
            Some(Action::InstallUpdate(_)) => "Downloading and verifying the update…",
            Some(Action::CheckUpdate) => "Checking GitHub for updates…",
            Some(Action::Inspect | Action::Maintenance) | None if !self.notice.is_empty() => {
                &self.notice
            }
            Some(Action::Inspect | Action::Maintenance) | None if dirty => {
                "Changes are ready to apply."
            }
            Some(Action::Inspect | Action::Maintenance) | None => "",
            Some(Action::Download(_)) => &progress,
            Some(Action::TestVoice) => "Playing the voice sample…",
            Some(_) => "Working…",
        };
        let setup = self.online && matches!(self.page, Page::Setup | Page::Review);
        if !dirty && text.is_empty() && !setup {
            return div();
        }
        row()
            .flex_shrink_0()
            .min_h(px(58.))
            .py_2()
            .px_5()
            .bg(rgb(p.sidebar))
            .border_t_1()
            .border_color(rgb(p.line))
            .child(
                hint(text.chars().take(200).collect::<String>())
                    .flex_1()
                    .min_w_0()
                    .opacity(1.)
                    .text_color(rgb(if self.error { p.red } else { p.muted })),
            )
            .when(self.library.transfer.is_some(), |r| {
                r.child(self.button(cx, "cancel-download", "Cancel", Intent::CancelDownload))
            })
            .when(dirty && !self.busy(), |r| {
                r.child(self.button(cx, "revert", "Revert", Intent::Revert))
                    .child(self.primary(cx, "apply", "Apply", Intent::Save))
            })
            .when(setup && !self.busy(), |r| {
                let actions = row()
                    .flex_shrink_0()
                    .debug_selector(|| "setup-actions".into());
                r.child(if self.page == Page::Setup {
                    actions
                        .child(self.button(
                            cx,
                            "cancel-setup",
                            "Cancel",
                            Intent::Navigate(Page::General),
                        ))
                        .child(self.primary(
                            cx,
                            "review",
                            "Review setup",
                            Intent::Navigate(Page::Review),
                        ))
                } else {
                    actions
                        .child(self.button(cx, "back", "Back", Intent::Navigate(Page::Setup)))
                        .child(self.primary(cx, "apply-setup", "Apply setup", Intent::FinishSetup))
                })
            })
    }
    fn snooze_control(&self, compact: bool, cx: &Context<Self>) -> Div {
        let remaining = self.snoozed_minutes();
        let items = if remaining > 0 {
            setting(
                format!("Snoozed · {remaining} min left"),
                "",
                self.button(cx, "resume", "Resume", Intent::Snooze(0))
                    .h(px(27.)),
            )
        } else {
            let durations = [15, 30, 60];
            let buttons = row().gap(px(5.)).children(durations.map(|minutes| {
                self.button(
                    cx,
                    format!("snooze-{minutes}"),
                    format!("{minutes}m"),
                    Intent::Snooze(minutes),
                )
                .aria_label(SharedString::from(format!("Snooze for {minutes} minutes")))
                .text_size(px(13.))
                .w(px(if compact { 45. } else { 51. }))
                .px_1()
                .h(px(27.))
            }));
            setting("Snooze", "", buttons)
        };
        items
            .debug_selector(|| "snooze-controls".into())
            .border_t_1()
            .border_color(rgb(self.palette.line))
            .min_h(px(if compact { 38. } else { 44. }))
            .py(px(4.))
    }

    fn quick_details(&self, compact: bool, cx: &Context<Self>) -> Div {
        let p = self.palette;
        let cfg = &self.info["current"];
        let status = &self.info["status"];
        let n = status["queue_jobs"].as_u64().unwrap_or(0);
        let mode = if cfg["speech_enabled"] == false {
            "Speech off".into()
        } else if compact && cfg["speak_mode"] == "commentary_and_final" {
            "Progress + finals".into()
        } else {
            value_label("speak_mode", &cfg["speak_mode"])
        };
        let worker = if self.speaking() {
            "Playing"
        } else if status["audio_worker"]["running"] == true {
            "Running"
        } else if status["audio_worker"]["idle_ok"] == true {
            "Idle"
        } else {
            "Stopped"
        };
        let queue = if n == 0 {
            "Empty".into()
        } else {
            format!("{n} pending")
        };
        let attention = cfg["attention_enabled"] == true;
        let mut changes = cfg.clone();
        changes["attention_enabled"] = (!attention).into();
        let request = serde_json::json!({"before":cfg,"changes":changes});
        let items = [
            setting(
                "Voice",
                "",
                hint(value_label("tts", &cfg["tts"]))
                    .opacity(1.)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(p.accent)),
            ),
            setting("Speak mode", "", hint(mode)),
            setting("Audio worker", "", hint(worker)),
            setting("Queue", "", hint(queue)),
            setting(
                "Attention alerts",
                "",
                self.toggle(
                    cx,
                    "attention",
                    "Attention alerts",
                    attention,
                    Intent::Run(Action::Save(request)),
                ),
            ),
        ];
        let height = if compact { 30. } else { 38. } + if self.notice.is_empty() { 8. } else { 0. };
        col()
            .flex_shrink_0()
            .bg(rgb(p.panel))
            .rounded(px(12.))
            .border_1()
            .border_color(rgb(p.line))
            .px_3()
            .children(items.into_iter().enumerate().map(|(i, item)| {
                item.min_h(px(height))
                    .py(px(2.))
                    .when(i > 0, |r| r.border_t_1().border_color(rgb(p.line)))
            }))
            .child(self.snooze_control(compact, cx))
    }

    fn quick_controls(&self, compact: bool, cx: &Context<Self>) -> Div {
        let playback = if self.speaking() {
            self.primary(cx, "silence", "Stop speaking", Intent::Silence)
        } else {
            self.primary(cx, "test", "Test voice", Intent::Run(Action::TestVoice))
        };
        let controls = [
            playback,
            self.button(
                cx,
                "listen",
                if self.running() {
                    "Stop listening"
                } else {
                    "Start listening"
                },
                Intent::Run(Action::Listen(!self.running())),
            ),
            self.button(
                cx,
                "restart",
                "Restart",
                Intent::Run(Action::Recover("restart-runtime".into())),
            ),
        ];
        row()
            .debug_selector(|| "playback-controls".into())
            .flex_shrink_0()
            .gap(px(if compact { 5. } else { 8. }))
            .children(controls.map(|button| {
                button
                    .flex_auto()
                    .px(px(if compact { 5. } else { 8. }))
                    .when(compact, |b| b.text_size(px(13.)).h(px(30.)))
            }))
    }

    fn quick(&self, compact: bool, scale: f32, cx: &Context<Self>) -> Div {
        let p = self.palette;
        col()
            .min_h_full()
            .when(compact, |e| e.p(px(10.)).gap(px(7.)).text_size(px(14.)))
            .when(!compact, |e| e.p(px(14.)).gap(px(10.)))
            .bg(rgb(p.bg))
            .border_1()
            .border_color(rgb(p.line))
            .child(
                row()
                    .flex_shrink_0()
                    .h(px(40.))
                    .child(self.title(scale))
                    .child(self.status_badge()),
            )
            .when(self.online, |body| {
                body.child(self.quick_details(compact, cx))
            })
            .child(
                col()
                    .flex_1()
                    .justify_center()
                    .when(!self.notice.is_empty(), |view| {
                        view.child(
                            hint(self.notice.clone())
                                .debug_selector(|| "quick-notice".into())
                                .line_height(px(if compact { 17. } else { 19. }))
                                .line_clamp(2)
                                .opacity(1.)
                                .text_color(rgb(if self.error { p.red } else { p.muted }))
                                .flex_shrink_0(),
                        )
                    }),
            )
            .when(self.online, |body| {
                body.child(self.quick_controls(compact, cx))
            })
            .child(
                row()
                    .flex_shrink_0()
                    .debug_selector(|| "tray-actions".into())
                    .child(
                        self.button(cx, "settings", "Settings", Intent::Settings)
                            .flex_1(),
                    )
                    .child(self.button(cx, "quit", "Quit", Intent::Quit)),
            )
    }
    fn overlay(&self, overlay: &Overlay, cx: &Context<Self>) -> Div {
        let p = self.palette;
        let label = match overlay {
            Overlay::Confirm(title, ..) => title.clone(),
            Overlay::Options(picker) => picker.name.to_owned(),
        };
        let body = match overlay {
            Overlay::Confirm(title, text, action) => {
                let label = match action {
                    Action::InstallUpdate(_) => "Download and install",
                    Action::Download(_) => "Accept and download",
                    Action::RemoveVoice(_) => "Remove",
                    Action::Storage(true) => "Clean up",
                    Action::Connect(_, true) => "Connect",
                    Action::Connect(_, false) => "Disconnect",
                    Action::SaveIntegrations(_) => "Enable and apply",
                    Action::Setup(_) => "Connect and apply",
                    _ => "Continue",
                };
                col()
                    .gap_4()
                    .child(heading(title.clone()).text_size(px(20.)))
                    .child(text.clone())
                    .child(
                        row()
                            .justify_end()
                            .child(
                                self.button(cx, "cancel", "Cancel", Intent::Cancel)
                                    .when_some(self.keyboard.dialog(), |el, h| el.track_focus(&h)),
                            )
                            .child(self.primary(cx, "approve", label, Intent::Approve)),
                    )
            }
            Overlay::Options(picker) => {
                let key = picker.key;
                let current = get(self.form(picker.form), key);
                col()
                    .gap_3()
                    .child(
                        row()
                            .justify_between()
                            .child(heading(picker.name))
                            .child(self.button(cx, "cancel", "Close", Intent::Cancel)),
                    )
                    .child(
                        col()
                            .id("picker-list")
                            .role(Role::ListBox)
                            .aria_label(picker.name)
                            .when_some(self.keyboard.dialog(), |r, h| r.track_focus(&h))
                            .tab_stop(true)
                            .track_scroll(&picker.scroll)
                            .gap_1()
                            .max_h(px(330.))
                            .overflow_y_scroll()
                            .children(picker.options.iter().enumerate().map(|(i, item)| {
                                let selected = if key == "output_device" {
                                    &item["id"] == current
                                } else {
                                    item == current
                                };
                                let value = value_label(key.rsplit('/').next().unwrap(), item);
                                self.button(
                                    cx,
                                    format!("option-{key}-{i}"),
                                    value,
                                    Intent::Select(picker.form, key, item.clone()),
                                )
                                .tab_stop(false)
                                .role(Role::ListBoxOption)
                                .aria_selected(selected)
                                .justify_start()
                                .w_full()
                                .when(selected, |r| r.bg(rgb(p.selected)))
                                .when(i == picker.cursor, |r| {
                                    r.aria_active_descendant().border_color(rgb(p.accent))
                                })
                            })),
                    )
            }
        };
        row().size_full().justify_center().bg(rgb(p.sidebar)).child(
            body.id("dialog")
                .role(Role::Dialog)
                .aria_label(SharedString::from(label))
                .w(px(420.))
                .max_h_full()
                .overflow_y_scroll()
                .bg(rgb(p.panel))
                .p_5()
                .border_1()
                .border_color(rgb(p.line))
                .rounded_xl(),
        )
    }
}

impl Render for Desktop {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Settings can be closed and reopened around the same Desktop.
        // Keep subscriptions scoped to the current window.
        window.use_state(cx, |window, _| {
            (
                window.observe_window_appearance(|window, _| window.refresh()),
                window.observe_window_visibility(|_, window, _| window.refresh()),
            )
        });
        self.palette = Palette::resolve(
            self.prefs.values["desktop_theme"].as_str(),
            window.appearance(),
        );
        self.animate_wave = window.is_visible() && self.speaking();
        let p = self.palette;
        let focus = self
            .keyboard
            .root(self.page, self.overlay.is_some(), window, cx);
        let root = col()
            .size_full()
            .text_color(rgb(p.ink))
            .bg(rgb(p.bg))
            .text_size(px(15.))
            .line_height(px(21.))
            .id("jarvis")
            .track_focus(&focus)
            .tab_stop(false)
            .role(Role::Application)
            .aria_label("Jarvis Line")
            .on_key_down(cx.listener(Self::key_down));
        if self.quick {
            let compact =
                window.viewport_size().height < px(450.) || window.viewport_size().width < px(348.);
            return root.child(
                col()
                    .id("quick-panel")
                    .track_focus(&self.keyboard.region(cx))
                    .tab_stop(false)
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.keyboard.content)
                    .child(
                        self.quick(compact, window.scale_factor(), cx)
                            .flex_shrink_0(),
                    ),
            );
        }
        let root = root.child(self.header(window.scale_factor(), cx));
        if let Some(overlay) = &self.overlay {
            return root.child(self.overlay(overlay, cx));
        }
        let compact =
            window.viewport_size().height < px(540.) || window.viewport_size().width < px(720.);
        let inset = px(if compact { 16. } else { 24. });
        let content = col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(
                row()
                    .px(inset)
                    .pt(px(if compact { 12. } else { 18. }))
                    .pb(px(if compact { 12. } else { 16. }))
                    .flex_shrink_0()
                    .justify_between()
                    .child(
                        heading(self.page.name())
                            .text_size(px(25.))
                            .line_height(px(32.)),
                    )
                    .when(self.page != Page::Updates, |r| {
                        r.child(self.button(
                            cx,
                            "refresh",
                            "Refresh",
                            Intent::Run(self.refresh_action()),
                        ))
                    })
                    .when(
                        self.page == Page::Updates
                            && self.release["latest"]
                                .as_str()
                                .is_some_and(crate::updater::newer),
                        |r| {
                            r.child(self.button(
                                cx,
                                "check-now",
                                "Check again",
                                Intent::Run(Action::CheckUpdate),
                            ))
                        },
                    ),
            )
            .child(
                col()
                    .id(SharedString::from(format!("content-{}", self.page.name())))
                    .track_focus(&self.keyboard.region(cx))
                    .tab_stop(false)
                    .track_scroll(&self.keyboard.content)
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(inset)
                    .pb_5()
                    .child(self.content(cx).flex_shrink_0()),
            )
            .child(self.footer(cx));
        root.child(
            div()
                .flex()
                .flex_1()
                .min_h_0()
                .child(self.sidebar(compact, cx))
                .child(content),
        )
    }
}
