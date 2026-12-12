use super::{
    Desktop, Intent, Overlay,
    controls::*,
    state::{Page, value_label},
};
use crate::runtime::Action;
use gpui::{Context, Div, FontWeight, Role, SharedString, Window, div, prelude::*, px, rgb};

impl Desktop {
    fn status_badge(&self) -> Div {
        let ink = if self.running() && self.online {
            GREEN
        } else {
            SECONDARY
        };
        row()
            .gap(px(6.))
            .rounded_full()
            .px_2()
            .py_1()
            .bg(rgb(if ink == GREEN { 0x16322e } else { SURFACE }))
            .child(div().size(px(7.)).bg(rgb(ink)).rounded_full())
            .child(
                hint(self.status())
                    .text_color(rgb(ink))
                    .font_weight(FontWeight::MEDIUM),
            )
    }
    fn header(&self, cx: &Context<Self>) -> Div {
        let title = row()
            .flex_1()
            .gap_3()
            .h_full()
            .child(waveform())
            .child(
                col()
                    .child(heading("Jarvis Line").text_size(px(17.)))
                    .child(hint(format!("Desktop  {}", env!("CARGO_PKG_VERSION")))),
            )
            .when(cfg!(windows), |el| {
                el.window_control_area(gpui::WindowControlArea::Drag)
            });
        let mut header = row()
            .flex_shrink_0()
            .bg(rgb(0x1b1f26))
            .h(px(66.))
            .px_5()
            .gap_4()
            .border_b_1()
            .border_color(rgb(LINE))
            .child(title)
            .child(self.status_badge());
        if cfg!(windows) {
            let buttons = [
                ("Minimize to tray", 0xffbd44, "−", Intent::Close),
                ("Maximize or restore", 0x32c85b, "+", Intent::Zoom),
                ("Close to tray", 0xff605c, "×", Intent::Close),
            ];
            header = header.child(row().gap_0().children(buttons.into_iter().map(
                |(name, color, glyph, event)| {
                    div()
                        .id(name)
                        .size(px(28.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .tab_stop(self.overlay.is_none())
                        .focusable()
                        .role(Role::Button)
                        .aria_label(name)
                        .rounded_md()
                        .border_1()
                        .border_color(rgb(0x1b1f26))
                        .focus_visible(|s| s.border_color(rgb(ACCENT)))
                        .hover(|s| s.bg(rgb(SURFACE)))
                        .child(
                            row()
                                .size(px(16.))
                                .rounded_full()
                                .justify_center()
                                .text_size(px(13.))
                                .line_height(px(15.))
                                .font_weight(FontWeight::BOLD)
                                .bg(rgb(color))
                                .text_color(rgb(0x302622))
                                .child(glyph),
                        )
                        .on_click(
                            cx.listener(move |view, _, w, cx| view.handle(event.clone(), w, cx)),
                        )
                },
            )));
        }
        header
    }
    fn sidebar(&self, cx: &Context<Self>) -> Div {
        let selected = self.page.parent();
        col()
            .w(px(184.))
            .flex_shrink_0()
            .bg(rgb(SIDE))
            .border_r_1()
            .border_color(rgb(LINE))
            .p_3()
            .gap_1()
            .child(hint("SETTINGS").px_2().py_2().text_size(px(12.)))
            .children(Page::NAV.into_iter().map(|page| {
                let on = page == selected;
                let tint = if on { ACCENT } else { 0x6d8199 };
                row()
                    .id(SharedString::from(format!("nav-{}", page.name())))
                    .focusable()
                    .tab_stop(true)
                    .role(Role::Button)
                    .aria_label(page.name())
                    .h(px(38.))
                    .px_3()
                    .gap_3()
                    .rounded_md()
                    .cursor_pointer()
                    .bg(rgb(if on { SELECTED } else { SIDE }))
                    .border_1()
                    .border_color(rgb(if on { 0x39648a } else { SIDE }))
                    .text_color(rgb(if on { INK } else { 0xc5cedb }))
                    .font_weight(FontWeight::MEDIUM)
                    .hover(move |s| s.bg(rgb(if on { 0x285275 } else { PANEL })))
                    .focus_visible(|s| s.border_color(rgb(ACCENT)))
                    .child(div().rounded_full().size(px(7.)).bg(rgb(tint)))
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
                    .gap_1()
                    .p_2()
                    .child(hint("DIRECT HOOKS").text_size(px(12.)))
                    .child(hint(if !self.online {
                        "Unavailable"
                    } else if self.info["status"]["codex_hook_installed"] == true {
                        "Codex on"
                    } else {
                        "Codex off"
                    }))
                    .when(
                        self.online
                            && self.integrations.values["claude"]["registered"].is_boolean(),
                        |view| {
                            view.child(hint(
                                if self.integrations.values["claude"]["registered"] == true {
                                    "Claude Code on"
                                } else {
                                    "Claude Code off"
                                },
                            ))
                        },
                    ),
            )
    }
    fn footer(&self, cx: &Context<Self>) -> Div {
        let dirty = self.current_dirty();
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
            Some(Action::Download(_)) => "Downloading and verifying the model…",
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
            .bg(rgb(0x191d24))
            .border_t_1()
            .border_color(rgb(LINE))
            .child(
                hint(text.chars().take(200).collect::<String>())
                    .flex_1()
                    .min_w_0()
                    .text_color(rgb(if self.error { RED } else { SECONDARY })),
            )
            .when(dirty && !self.busy(), |r| {
                r.child(button(cx, "revert", "Revert", Intent::Revert))
                    .child(primary(cx, "apply", "Apply", Intent::Save))
            })
            .when(setup && !self.busy(), |r| {
                let actions = row()
                    .flex_shrink_0()
                    .debug_selector(|| "setup-actions".into());
                r.child(if self.page == Page::Setup {
                    actions
                        .child(button(
                            cx,
                            "cancel-setup",
                            "Cancel",
                            Intent::Navigate(Page::General),
                        ))
                        .child(primary(
                            cx,
                            "review",
                            "Review setup",
                            Intent::Navigate(Page::Review),
                        ))
                } else {
                    actions
                        .child(button(cx, "back", "Back", Intent::Navigate(Page::Setup)))
                        .child(primary(
                            cx,
                            "apply-setup",
                            "Apply setup",
                            Intent::FinishSetup,
                        ))
                })
            })
    }
    fn quick(&self, compact: bool, cx: &Context<Self>) -> Div {
        let cfg = &self.info["current"];
        let status = &self.info["status"];
        let n = status["queue_jobs"].as_u64().unwrap_or(0);
        let mode = if cfg["speech_enabled"] == false {
            "Speech off".into()
        } else {
            value_label("speak_mode", &cfg["speak_mode"])
        };
        let attention = cfg["attention_enabled"] == true;
        let mut changes = cfg.clone();
        changes["attention_enabled"] = (!attention).into();
        let request = serde_json::json!({"before":cfg,"changes":changes});
        let item = |r: Div| r.min_h(px(if compact { 38. } else { 46. })).py(px(5.));
        let options = col()
            .flex_shrink_0()
            .bg(rgb(PANEL))
            .rounded_lg()
            .border_1()
            .border_color(rgb(LINE))
            .px_3()
            .child(item(setting(
                "Voice",
                "",
                hint(value_label("tts", &cfg["tts"])).text_color(rgb(ACCENT)),
            )))
            .child(
                item(setting("Speak mode", "", hint(mode)))
                    .border_t_1()
                    .border_color(rgb(LINE)),
            )
            .child(
                item(setting(
                    "Audio worker",
                    "",
                    hint(if status["audio_worker"]["running"] == true {
                        "Running"
                    } else if status["audio_worker"]["idle_ok"] == true {
                        "Idle"
                    } else {
                        "Stopped"
                    }),
                ))
                .border_t_1()
                .border_color(rgb(LINE)),
            )
            .child(
                item(setting(
                    "Queue",
                    "",
                    hint(if n == 0 {
                        "Empty".into()
                    } else {
                        format!("{n} pending")
                    }),
                ))
                .border_t_1()
                .border_color(rgb(LINE)),
            )
            .child(
                item(setting(
                    "Attention alerts",
                    "",
                    toggle(
                        cx,
                        "attention",
                        "Attention alerts",
                        attention,
                        Intent::Run(Action::Save(request)),
                    ),
                ))
                .border_t_1()
                .border_color(rgb(LINE)),
            );
        col()
            .min_h_full()
            .when(compact, |e| e.p_3().gap_2())
            .when(!compact, |e| e.p_4().gap_3())
            .bg(rgb(BG))
            .border_1()
            .border_color(rgb(LINE))
            .child(
                row()
                    .flex_shrink_0()
                    .child(waveform())
                    .child(
                        col()
                            .flex_1()
                            .child(heading("Jarvis Line"))
                            .child(hint(env!("CARGO_PKG_VERSION"))),
                    )
                    .child(self.status_badge()),
            )
            .when(self.online, |body| {
                body.child(options).child(
                    row()
                        .flex_shrink_0()
                        .child(
                            primary(cx, "test", "Test voice", Intent::Run(Action::TestVoice))
                                .flex_1(),
                        )
                        .child(
                            button(
                                cx,
                                "listen",
                                if self.running() { "Stop" } else { "Start" },
                                Intent::Run(Action::Listen(!self.running())),
                            )
                            .flex_1(),
                        )
                        .child(
                            button(
                                cx,
                                "restart",
                                "Restart",
                                Intent::Run(Action::Recover("restart-runtime".into())),
                            )
                            .flex_1(),
                        ),
                )
            })
            .child(
                col()
                    .flex_1()
                    .justify_center()
                    .when(!self.notice.is_empty(), |view| {
                        view.child(
                            hint(self.notice.chars().take(75).collect::<String>())
                                .text_color(rgb(if self.error { RED } else { SECONDARY }))
                                .flex_shrink_0(),
                        )
                    }),
            )
            .child(
                row()
                    .flex_shrink_0()
                    .debug_selector(|| "tray-actions".into())
                    .child(button(cx, "settings", "Settings", Intent::Settings).flex_1())
                    .child(button(cx, "quit", "Quit", Intent::Quit)),
            )
    }
    fn overlay(&self, overlay: &Overlay, cx: &Context<Self>) -> Div {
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
                                button(cx, "cancel", "Cancel", Intent::Cancel)
                                    .when_some(self.keyboard.dialog(), |el, h| el.track_focus(&h)),
                            )
                            .child(primary(cx, "approve", label, Intent::Approve)),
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
                            .child(button(cx, "cancel", "Close", Intent::Cancel)),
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
                                let value = value_label(key.rsplit('/').next().unwrap(), item);
                                button(
                                    cx,
                                    format!("option-{key}-{i}"),
                                    value,
                                    Intent::Select(picker.form, key, item.clone()),
                                )
                                .tab_stop(false)
                                .role(Role::ListBoxOption)
                                .aria_selected(item == current)
                                .justify_start()
                                .w_full()
                                .when(item == current, |r| r.bg(rgb(SELECTED)))
                                .when(i == picker.cursor, |r| {
                                    r.aria_active_descendant().border_color(rgb(ACCENT))
                                })
                            })),
                    )
            }
        };
        row().size_full().justify_center().bg(rgb(SIDE)).child(
            body.id("dialog")
                .role(Role::Dialog)
                .aria_label(SharedString::from(label))
                .w(px(420.))
                .max_h_full()
                .overflow_y_scroll()
                .bg(rgb(PANEL))
                .p_5()
                .border_1()
                .border_color(rgb(LINE))
                .rounded_xl(),
        )
    }
}

impl Render for Desktop {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focus = self
            .keyboard
            .root(self.page, self.overlay.is_some(), window, cx);
        let root = col()
            .size_full()
            .text_color(rgb(INK))
            .bg(rgb(BG))
            .text_size(px(15.))
            .line_height(px(21.))
            .id("jarvis")
            .track_focus(&focus)
            .tab_stop(false)
            .role(Role::Application)
            .aria_label("Jarvis Line")
            .on_key_down(cx.listener(Self::key_down));
        if self.quick {
            let compact = window.viewport_size().height < px(440.);
            return root.child(
                col()
                    .id("quick-panel")
                    .track_focus(&self.keyboard.region(cx))
                    .tab_stop(false)
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.keyboard.content)
                    .child(self.quick(compact, cx).flex_shrink_0()),
            );
        }
        let root = root.child(self.header(cx));
        if let Some(overlay) = &self.overlay {
            return root.child(self.overlay(overlay, cx));
        }
        let content = col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(
                row()
                    .px_6()
                    .pt_5()
                    .pb_4()
                    .flex_shrink_0()
                    .justify_between()
                    .child(
                        heading(self.page.name())
                            .text_size(px(25.))
                            .line_height(px(32.)),
                    )
                    .child(button(
                        cx,
                        "refresh",
                        "Refresh",
                        Intent::Run(self.refresh_action()),
                    )),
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
                    .px_6()
                    .pb_5()
                    .child(self.content(cx).flex_shrink_0()),
            )
            .child(self.footer(cx));
        root.child(
            div()
                .flex()
                .flex_1()
                .min_h_0()
                .child(self.sidebar(cx))
                .child(content),
        )
    }
}
