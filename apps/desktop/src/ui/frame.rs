use super::{
    Desktop, Intent, Overlay, controls::*, flow::Part, icons, state::Page, theme::Palette,
};
use crate::runtime::Action;
use gpui::{Context, Div, FontWeight, Role, SharedString, Window, div, prelude::*, px, rgb};

const RAIL_WIDTH: f32 = 110.;

// AppKit owns its traffic lights. An offscreen texture has no system titlebar.
fn draw_caption_buttons() -> bool {
    #[cfg(feature = "visual-tests")]
    {
        static PREVIEW: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if *PREVIEW.get_or_init(|| std::env::args_os().any(|a| a == "--render-fixtures")) {
            return true;
        }
    }
    cfg!(any(windows, test))
}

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
    pub(super) fn snoozed_minutes(&self) -> u64 {
        let until = self.info["current"]["snooze_until_ms"]
            .as_u64()
            .unwrap_or(0);
        minutes_remaining(until, crate::runtime::millis())
    }

    fn issue_button(&self, cx: &Context<Self>, issue: String) -> gpui::Stateful<Div> {
        let p = self.palette;
        self.button_base(
            cx,
            "review-assistants".into(),
            issue.clone(),
            Intent::Navigate(Page::General),
        )
        .debug_selector(|| "review-assistants".into())
        .aria_label(SharedString::from(format!(
            "{issue}. Review assistants in Overview"
        )))
        .text_size(px(13.))
        .px(px(10.))
        .gap_2()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(p.amber))
        .border_color(rgb(p.paused))
        .bg(rgb(p.paused))
        .hover(move |s| s.bg(rgb(p.surface)).border_color(rgb(p.amber)))
        .focus_visible(move |s| focus_ring(s, p.accent))
        .active(move |s| s.bg(rgb(p.panel)))
        .when(self.quick, |b| b.w_full().justify_between())
        .child(div().text_size(px(18.)).child("›"))
    }

    pub(super) fn visible_issue(&self) -> Option<String> {
        if self.status() == "Listening"
            && (!self.quick || self.notice.is_empty())
            && !self.can_stop_speech()
            && self.saved_output().is_some()
            && !self.output_unchecked()
        {
            self.attention()
        } else {
            None
        }
    }

    fn status_badge(&self) -> Div {
        let p = self.palette;
        let status = self.status();
        let speaking = self.speaking() && status == "Listening";
        let listening = status == "Listening" && self.snapshot_fresh(crate::runtime::millis());
        let (label, ink, fill) = if listening && self.saved_output().is_none() {
            ("No output", p.red, p.panel)
        } else if speaking {
            ("Speaking", p.accent, p.selected)
        } else {
            match status {
                "Listening" => ("Listening", p.green, p.success),
                "Paused" => ("Snoozed", p.amber, p.paused),
                s @ ("Speech off" | "Assistants muted") => (s, p.amber, p.paused),
                s => (s, p.muted, p.panel),
            }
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
            .child(if speaking && label == "Speaking" {
                self.speaking_wave()
            } else {
                div().size(px(7.)).bg(rgb(ink)).rounded_full()
            })
            .child(label.to_owned())
    }

    pub(super) fn can_stop_speech(&self) -> bool {
        self.info["config_exists"] == true
            && (self.speaking()
                || (self.snapshot_fresh(crate::runtime::millis())
                    && self.info["status"]["queue_jobs"]
                        .as_u64()
                        .is_some_and(|n| n > 0)))
    }

    fn stop_speech(&self, cx: &Context<Self>) -> gpui::Stateful<Div> {
        self.primary(cx, "silence", "Stop speaking", Intent::Silence)
            .debug_selector(|| "stop-active-speech".into())
    }

    pub(super) fn horizontal(&self, small: f32, large: f32) -> f32 {
        small + self.width_room * (large - small)
    }

    pub(super) fn vertical(&self, small: f32, large: f32) -> f32 {
        small + self.height_room * (large - small)
    }

    fn caption(&self, cx: &Context<Self>) -> Div {
        const GLYPH: u32 = 0x261e1b;
        let controls = [
            (
                "caption-close",
                "Close window",
                0xff6159,
                "×",
                Intent::Close,
            ),
            (
                "caption-minimize",
                "Minimize",
                0xffbd44,
                "−",
                Intent::Minimize,
            ),
            (
                "caption-zoom",
                "Maximize or restore",
                0x2acb50,
                "+",
                Intent::Zoom,
            ),
        ];
        row()
            .h(px(36.))
            .flex_shrink_0()
            .gap_0()
            .when(draw_caption_buttons(), |bar| {
                let mut bar = bar.group("caption");
                for (id, label, ink, glyph, action) in controls {
                    bar = bar.child(
                        div()
                            .id(id)
                            .debug_selector(move || id.into())
                            .role(Role::Button)
                            .aria_label(label)
                            .focusable()
                            .tab_stop(self.overlay.is_none())
                            .size(px(24.))
                            .flex()
                            .justify_center()
                            .items_center()
                            .cursor_pointer()
                            .rounded(px(6.))
                            .text_color(gpui::transparent_black())
                            .focus_visible(move |s| {
                                focus_ring(s, super::signal::BRIGHT).text_color(rgb(GLYPH))
                            })
                            .child(
                                div()
                                    .size(px(14.))
                                    .rounded_full()
                                    .bg(rgb(ink))
                                    .border_1()
                                    .border_color(gpui::rgba(0x00000035))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .font_weight(FontWeight::BOLD)
                                    .text_size(px(12.))
                                    .line_height(px(12.))
                                    .group_hover("caption", |s| s.text_color(rgb(GLYPH)))
                                    .child(glyph),
                            )
                            .on_click(cx.listener(move |view, _, w, cx| {
                                view.handle(action.clone(), w, cx)
                            })),
                    );
                }
                bar
            })
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .window_control_area(gpui::WindowControlArea::Drag),
            )
    }

    fn sidebar(&self, window: &Window, cx: &Context<Self>) -> Div {
        let categories = self.page.parent() == Page::Settings;
        let selected = if categories {
            self.page
        } else {
            self.page.parent()
        };
        let back = if self.settings_origin == Page::Library
            && (self.prefs.dirty() || self.voice.dirty())
        {
            Page::General
        } else {
            self.settings_origin
        };
        let pages = if categories {
            Page::SETTINGS_NAV.as_slice()
        } else {
            Page::NAV.as_slice()
        };
        let height = if self.short || self.reflow { 33. } else { 55. };
        let pad = 8.;
        let track = rgb(0x29486c);
        let glide = self.glide.as_ref().filter(|g| g.key.is_empty());
        let sliding = glide.is_some();
        // Keep the targets where the user learned them. Only compress the gaps
        // on screens shorter than the full 471 px stack plus bottom clearance.
        let fit = ((f32::from(window.viewport_size().height) - 426.) / 54.).clamp(0., 1.);
        let mut rail = col()
            .w(px(RAIL_WIDTH))
            .h_full()
            .flex_shrink_0()
            .px(px(pad))
            .gap(px(2. + fit * 3.))
            .when_some(glide, |r, g| {
                r.child(
                    div()
                        .absolute()
                        .left(px(pad))
                        .right(px(pad))
                        .debug_selector(|| "moving-selection".into())
                        .top(px(g.position - g.stretch() * 0.5))
                        .h(px(height + g.stretch()))
                        .rounded(px(14.))
                        .bg(track)
                        .border_1()
                        .border_color(gpui::rgba(0x96ccff65))
                        .shadow(rim()),
                )
            })
            .child(self.caption(cx))
            .child(
                row()
                    .h(px(42. + fit * 28.))
                    .justify_center()
                    .flex_shrink_0()
                    .window_control_area(gpui::WindowControlArea::Drag)
                    .child(self.brand(window.scale_factor())),
            );
        let mut indices = [0; Page::NAV.len()];
        let mut slot = 2 + usize::from(glide.is_some());
        for (i, page) in pages.iter().copied().enumerate() {
            let is_back = categories && page == Page::General;
            let target = if is_back { back } else { page };
            let badge = page == Page::Updates
                && self.release["latest"]
                    .as_str()
                    .is_some_and(crate::updater::newer);
            let label = match (categories, page) {
                (true, Page::General) => "‹  Back",
                (true, Page::Settings) => "General",
                (true, Page::Focus) => "Focus & rules",
                _ => page.name(),
            };
            let on = page == selected;
            let fg = if on { 0xffffff } else { 0xc6d5e9 };
            indices[i] = slot;
            slot += 1;
            let item = col()
                .justify_center()
                .items_center()
                .h(px(height))
                .gap(px(2.))
                .flex_shrink_0()
                .rounded(px(14.))
                .text_size(px(13.))
                .line_height(px(18.))
                .border_1()
                .border_color(gpui::transparent_black())
                .when(on && glide.is_none(), |v| {
                    v.bg(track)
                        .border_color(gpui::rgba(0x96ccff65))
                        .shadow(rim())
                })
                .when(
                    (!self.short || self.reflow) && !(categories && page == Page::General),
                    |r| {
                        let color = if on { super::signal::BRASS } else { fg };
                        match page {
                            Page::Sound => r.child(icons::quick(icons::Quick::Output, color)),
                            Page::Focus => r.child(icons::quick(icons::Quick::Clock, color)),
                            Page::Settings if categories => {
                                r.child(icons::navigation(Page::General, color))
                            }
                            _ => r.child(icons::navigation(page, color)),
                        }
                    },
                )
                .when(!self.reflow || (categories && page == Page::General), |r| {
                    r.child(label)
                })
                .when(badge, |r| {
                    r.child(
                        div()
                            .absolute()
                            .top(px(2.))
                            .right(px(4.))
                            .size(px(16.))
                            .rounded_full()
                            .bg(rgb(super::signal::BRASS))
                            .text_color(rgb(super::signal::FACE))
                            .text_size(px(12.))
                            .line_height(px(16.))
                            .text_center()
                            .font_weight(FontWeight::BOLD)
                            .debug_selector(|| "update-badge".into())
                            .child("!"),
                    )
                })
                .id(SharedString::from(format!("nav-{}", page.name())))
                .role(Role::Button)
                .debug_selector(move || format!("nav-{}", page.name()))
                .aria_label(if is_back {
                    SharedString::from(format!("Back to {}", target.name()))
                } else if badge {
                    "Updates, new version available".into()
                } else if categories && page == Page::Settings {
                    "General".into()
                } else {
                    page.name().into()
                })
                .aria_selected(on)
                .cursor_pointer()
                .focusable()
                .when(page == Page::General, |r| {
                    r.when_some(self.keyboard.first_nav(), |r, h| r.track_focus(h))
                })
                .tab_stop(self.overlay.is_none())
                .font_weight(if on {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(rgb(fg))
                .hover(move |s| {
                    if on || sliding {
                        s
                    } else {
                        s.bg(rgb(0x253a55))
                    }
                })
                .focus_visible(move |s| focus_ring(s, super::signal::BRIGHT))
                .on_click(cx.listener(move |view, event, w, cx| {
                    let old = view.page.parent();
                    view.handle(Intent::Navigate(target), w, cx);
                    view.follow_navigation(old, event, cx);
                }));
            rail = rail.child(self.flow.show(Part::Rail, item));
        }
        // Read real row positions so label spacing and compact layouts need no duplicate geometry.
        let y = self.nav_y.clone();
        rail.on_children_prepainted(move |bounds, _, _| {
            let mut rows = [0.; Page::NAV.len()];
            for i in 0..pages.len() {
                rows[i] = bounds[indices[i]].origin.y.into();
            }
            y.set(rows);
        })
        .child(div().flex_1())
    }
    fn feedback(&self, id: &'static str, text: String) -> gpui::Stateful<Div> {
        let error = self.error;
        // Never send dynamic runtime details to automatic screen-reader announcements.
        let message: SharedString = if self.private_notice && self.notice.starts_with(&text) {
            if error {
                "Request failed. Review the error in Settings."
            } else {
                "Status updated."
            }
            .into()
        } else {
            text.clone().into()
        };
        hint(text)
            .id(id)
            .role(if error { Role::Alert } else { Role::Status })
            .aria_label(message.clone())
            .aria_value(message)
            .a11y_synthetic_children(move |tree| {
                tree.parent_node().set_live(if error {
                    accesskit::Live::Assertive
                } else {
                    accesskit::Live::Polite
                });
            })
    }

    fn page_loading(&self) -> Option<&'static str> {
        if !self.online || !(Page::NAV.contains(&self.page) || self.page.parent() == Page::Settings)
        {
            return None;
        }
        match self.queued.as_ref().or(self.pending.as_ref()) {
            Some(Action::ProfileVoices) => Some("Loading assistant voices"),
            Some(Action::Devices) => Some("Checking output devices"),
            Some(Action::Integrations) => Some("Checking assistant connections"),
            Some(Action::Library(req)) if req["op"] == "list" => Some("Loading voice library"),
            _ => None,
        }
    }

    // Apply submits the draft, not necessarily the assistant currently on screen.
    pub(super) fn pending_scope(&self) -> Vec<&'static str> {
        use super::profiles::assistants;
        let before = &self.prefs.before;
        let draft = &self.prefs.values;
        let mut scopes = Vec::new();

        for a in assistants() {
            let id = a.id();
            let prefix = format!("integration_{id}_");
            let matching = |p: &&serde_json::Value| p["agent"] == id;
            let changed = before["speech_profiles"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(matching)
                .ne(draft["speech_profiles"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(matching));
            if changed
                || before[format!("{id}_piper_model")] != draft[format!("{id}_piper_model")]
                || draft
                    .as_object()
                    .into_iter()
                    .flatten()
                    .any(|(k, v)| k.starts_with(&prefix) && before[k] != *v)
            {
                scopes.push(a.label());
            }
        }
        for (k, v) in draft.as_object().into_iter().flatten() {
            if before[k] == *v
                || k == "speech_profiles"
                || k.starts_with("integration_")
                || matches!(k.as_str(), "codex_piper_model" | "claude_piper_model")
            {
                continue;
            }
            scopes.push("Settings");
            break;
        }
        scopes
    }

    fn footer(&self, cx: &Context<Self>) -> Div {
        let p = self.palette;
        let dirty = self.current_dirty();
        let preferences = !matches!(self.page, Page::Models | Page::Library);
        let scope = if dirty && preferences {
            self.pending_scope()
        } else {
            Vec::new()
        };
        let changes = if scope.is_empty() {
            "Changes are ready to apply.".to_string()
        } else {
            format!("Unsaved · {}", scope.join(" + "))
        };
        let progress = format!("Downloading model · {}%", self.library.percent);
        let text = match self.queued.as_ref().or(self.pending.as_ref()) {
            _ if self.page_loading().is_some() && !self.notice.is_empty() => &self.notice,
            Some(Action::InstallUpdate(_)) => "Downloading and verifying the update…",
            Some(Action::CheckUpdate) => "Checking GitHub for updates…",
            Some(Action::Inspect | Action::Maintenance | Action::Diagnostics) | None
                if !self.notice.is_empty() =>
            {
                &self.notice
            }
            Some(Action::Inspect | Action::Maintenance | Action::Diagnostics) | None if dirty => {
                &changes
            }
            Some(Action::Inspect | Action::Maintenance | Action::Diagnostics) | None => "",
            Some(Action::Download(_)) => &progress,
            Some(Action::PreviewVoice(_)) => "Playing the voice sample…",
            Some(Action::ProfileVoices) => "Loading assistant voices…",
            Some(Action::Devices) => "Checking output devices…",
            Some(Action::Integrations) => "Checking assistant connections…",
            Some(Action::Library(req)) if req["op"] == "list" => "Loading voice library…",
            Some(_) => "Working…",
        };
        let setup = self.online && matches!(self.page, Page::Setup | Page::Review);
        if !dirty
            && !setup
            && (text.is_empty() || (self.notice.is_empty() && self.page_loading().is_some()))
        {
            return div();
        }
        row()
            .flex_wrap()
            .flex_shrink_0()
            .debug_selector(|| "setup-footer".into())
            .when(self.reflow, |r| r.flex_col().items_start())
            .min_h(px(58.))
            .py_2()
            .px_5()
            .bg(rgb(p.panel))
            .border_t_1()
            .border_color(rgb(p.line))
            .child(
                col()
                    .flex_1()
                    .min_w(px(160.))
                    .when(self.reflow, |r| r.flex_none().w_full())
                    .when(setup, |v| {
                        v.child(
                            hint(if self.page == Page::Setup {
                                "No autoplay.".to_string()
                            } else {
                                self.setup_effects()
                            })
                            .opacity(1.)
                            .debug_selector(|| "setup-effects".into()),
                        )
                    })
                    .when(
                        dirty && !scope.is_empty() && text != changes && !self.busy(),
                        |v| v.child(hint(changes.clone()).opacity(1.)),
                    )
                    .when(!text.is_empty(), |v| {
                        let message = text.chars().take(200).collect::<String>();
                        v.child(
                            self.feedback("page-status", message)
                                .opacity(1.)
                                .text_color(rgb(if self.error { p.red } else { p.muted })),
                        )
                    }),
            )
            .when(self.error && !self.busy(), |r| {
                r.child(self.copy_error_button(cx))
            })
            .when(self.library.transfer.is_some(), |r| {
                r.child(self.button(cx, "cancel-download", "Cancel", Intent::CancelDownload))
            })
            .when(dirty && !self.busy(), |r| {
                let (revert, apply) = if scope.len() > 1 {
                    ("Revert all", "Apply all")
                } else {
                    ("Revert", "Apply")
                };
                r.child(self.button(cx, "revert", revert, Intent::Revert))
                    .child(self.primary(cx, "apply", apply, Intent::Save))
            })
            .when(setup && !self.busy(), |r| {
                let actions = row()
                    .flex_shrink_0()
                    .debug_selector(|| "setup-actions".into())
                    .when(self.reflow, |r| r.flex_wrap().max_w_full());
                r.child(if self.page == Page::Setup {
                    actions
                        .child(self.button(
                            cx,
                            "cancel-setup",
                            if self.setup["first_run"] == true {
                                "Finish later"
                            } else {
                                "Cancel"
                            },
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
                        .child(self.primary(
                            cx,
                            "apply-setup",
                            if !self.accepted_license && self.missing_model().is_some() {
                                "Review license"
                            } else {
                                "Apply setup"
                            },
                            Intent::FinishSetup,
                        ))
                })
            })
    }
    fn copy_error_button(&self, cx: &Context<Self>) -> gpui::Stateful<Div> {
        self.button(
            cx,
            "copy-error",
            if self.copied {
                "Copied"
            } else if self.error_copy.ends_with("Private details omitted.") {
                "Copy details"
            } else {
                "Copy error"
            },
            Intent::CopyError,
        )
        .debug_selector(|| "copy-error".into())
    }

    pub(super) fn snooze_control(&self, compact: bool, cx: &Context<Self>) -> Div {
        let p = self.palette;
        let remaining = self.snoozed_minutes();
        let mut line = row()
            .flex_wrap()
            .justify_between()
            .debug_selector(|| "snooze-controls".into())
            .min_h(px(if compact { 42. } else { 52. }));
        if remaining > 0 {
            return line.child(format!("Snoozed · {remaining}m left")).child(
                self.button(cx, "resume", "Resume", Intent::Snooze(0))
                    .rounded_full(),
            );
        }
        let mut track = row().gap_0().rounded_full().p(px(2.)).bg(rgb(p.surface));
        for minutes in [15, 30, 60] {
            if minutes != 15 {
                track = track.child(div().w(px(1.)).h(px(13.)).bg(rgb(p.outline)));
            }
            track = track.child(
                self.button(
                    cx,
                    format!("snooze-{minutes}"),
                    format!("{minutes}m"),
                    Intent::Snooze(minutes),
                )
                .aria_label(SharedString::from(format!(
                    "Mute all for {minutes} minutes"
                )))
                .w(px(if compact { 43. } else { 53. }))
                .h(px(28.))
                .text_size(px(13.))
                .px_1()
                .rounded_full()
                .border_0()
                .bg(gpui::transparent_black()),
            );
        }
        line = line.child(
            row()
                .gap_2()
                .child(icons::quick(icons::Quick::Clock, p.muted))
                .child("Mute all"),
        );
        line.child(track)
    }

    fn quick_header(&self, scale: f32, tight: bool, opening: bool, cx: &Context<Self>) -> Div {
        use super::signal::*;
        let fresh = self.snapshot_fresh(crate::runtime::millis());
        let active = fresh && self.speaking();
        let listening = self.running() || self.waiting_for_session();
        let (label, action) = self.listener_action();
        let title = match self.status() {
            "Paused" => "Snoozed",
            "Waiting for session" => "Waiting",
            _ if self.can_stop_speech() => "Speech queued",
            "Listening" if self.saved_output().is_none() => "No output",
            status => status,
        };
        let ink = if title == "Listening" {
            LISTENING
        } else {
            BRASS
        };
        let space = if !self.notice.is_empty() {
            6.
        } else if tight {
            10.
        } else {
            16.
        };
        let toggle =
            fresh && !self.can_stop_speech() && matches!(action, Intent::Run(Action::Listen(_)));
        let mut identity = col().min_w_0().flex_1().child(
            row()
                .gap(px(7.))
                .child(
                    heading(if active { "Speaking" } else { "Jarvis Line" })
                        .line_height(px(23.))
                        .text_size(px(19.)),
                )
                .when(active, |r| r.child(self.speaking_wave())),
        );
        if fresh {
            identity = if active {
                identity.child(self.speaker_caption().opacity(1.).text_color(rgb(LABEL)))
            } else {
                identity.child(
                    row()
                        .gap(px(6.))
                        .child(div().rounded_full().size(px(7.)).bg(rgb(ink)))
                        .child(hint(title).opacity(1.).text_color(rgb(LABEL))),
                )
            };
        }
        if opening {
            identity = identity.child(
                hint("Updating…")
                    .debug_selector(|| "quick-opening".into())
                    .opacity(1.)
                    .text_color(rgb(LABEL)),
            );
        }
        let top = row()
            .gap(px(11.))
            .child(self.brand(scale))
            .child(identity)
            .when(toggle, |r| {
                r.child(
                    self.toggle(cx, "listener", "Listening", listening, action.clone())
                        .bg(rgb(if listening { 0x1877ce } else { RULE }))
                        .border_color(rgb(BUTTON_EDGE))
                        .focus_visible(|b| focus_ring(b, FOREGROUND))
                        .tooltip(move |_, cx| {
                            cx.new(|_| super::motion::FullName(label.into())).into()
                        }),
                )
            })
            .when(fresh && self.can_stop_speech(), |r| {
                r.child(
                    self.primary(cx, "silence", "Stop", Intent::Silence)
                        .aria_label("Stop speaking")
                        .debug_selector(|| "stop-active-speech".into())
                        .text_size(px(14.)),
                )
            })
            .when(fresh && !toggle && !self.can_stop_speech(), |r| {
                r.child(
                    self.button_base(cx, "listen".into(), label.into(), action)
                        .text_size(px(13.))
                        .px(px(11.))
                        .rounded_full()
                        .bg(rgb(if listening { EDGE } else { BRASS }))
                        .text_color(rgb(if listening { FOREGROUND } else { FACE }))
                        .border_color(rgb(if listening { BUTTON_EDGE } else { BRASS }))
                        .hover(|b| b.bg(rgb(BUTTON_HOVER)).text_color(rgb(FACE)))
                        .active(|b| b.bg(rgb(BUTTON_PRESSED)).text_color(rgb(FACE)))
                        .focus_visible(|b| focus_ring(b, FOREGROUND)),
                )
            });
        col()
            .flex_shrink_0()
            .rounded_t(px(18.))
            .bg(rgb(FACE))
            .text_color(rgb(FOREGROUND))
            .px(px(if tight { 14. } else { 20. }))
            .py(px(space))
            .gap(px(space))
            .child(self.flow.show(Part::Title, top))
            .when(opening, |head| {
                head.child(
                    row()
                        .border_t_1()
                        .border_color(rgb(RULE))
                        .pt(px(9.))
                        .child(icons::quick(icons::Quick::Output, LABEL))
                        .child(hint("Output").opacity(1.).text_color(rgb(LABEL)))
                        .child(
                            div()
                                .h(px(32.))
                                .flex_1()
                                .flex()
                                .items_center()
                                .child(div().bg(rgb(RULE)).rounded_full().w(px(116.)).h(px(8.))),
                        ),
                )
            })
            .when(fresh, |head| {
                let auto = self.info["current"]["output_device"] == "";
                let missing = self.saved_output().is_none();
                let name = self.saved_output().unwrap_or("Unavailable");
                let route = if auto { "System" } else { "Output" };
                let name = if auto && name == "System default" {
                    "Default · unknown"
                } else {
                    name
                };
                let selector = self
                    .button_base(
                        cx,
                        "saved-output-value".into(),
                        name.into(),
                        Intent::ShowOptions(
                            super::Form::Settings,
                            "output_device",
                            "Output device",
                            self.output_options(),
                        ),
                    )
                    .aria_label(SharedString::from(format!("Output: {name}")))
                    .aria_description(if auto {
                        "Follows system default. Select to change."
                    } else {
                        "Select to change output."
                    })
                    .debug_selector(move || {
                        if missing {
                            "saved-output-unavailable".into()
                        } else {
                            "saved-output".into()
                        }
                    })
                    .track_focus(&self.keyboard.picker_handle(
                        super::Form::Settings,
                        "output_device",
                        cx,
                    ))
                    .flex_1()
                    .min_w_0()
                    .px_2()
                    .gap_1()
                    .text_size(px(13.))
                    .text_color(rgb(if missing { ERROR_TEXT } else { FOREGROUND }))
                    .bg(rgb(EDGE))
                    .border_0()
                    .rounded(px(8.))
                    .hover(|b| b.bg(rgb(RULE)))
                    .focus_visible(|b| focus_ring(b, BRIGHT))
                    .child("▾");
                head.child(
                    self.flow.show(
                        Part::Monitor,
                        row()
                            .border_t_1()
                            .border_color(rgb(RULE))
                            .pt(px(9.))
                            .debug_selector(|| "quick-output".into())
                            .child(icons::quick(icons::Quick::Output, LABEL))
                            .child(
                                hint(route)
                                    .opacity(1.)
                                    .text_color(rgb(LABEL))
                                    .flex_shrink_0(),
                            )
                            .child(selector),
                    ),
                )
            })
    }

    fn quick_details(&self, tight: bool, opening: bool, cx: &Context<Self>) -> Div {
        let p = self.palette;
        let mut rows = col().flex_shrink_0().gap(px(5.));
        let mut count = 0;
        for agent in super::profiles::assistants() {
            let Some(enabled) = self.quick_assistant(agent) else {
                continue;
            };
            count += 1;
            rows = rows.child(
                row()
                    .min_h(px(36.))
                    .child(super::signal::source(agent.id(), p.dark()))
                    .child(heading(agent.label()).flex_1())
                    .when(opening, |r| {
                        r.child(
                            div()
                                .debug_selector(move || format!("opening-{}", agent.id()))
                                .w(px(40.))
                                .h(px(10.))
                                .rounded_full()
                                .bg(rgb(p.outline)),
                        )
                    })
                    .when(!opening, |r| {
                        r.child(self.toggle(
                            cx,
                            &format!("quick-{}", agent.id()),
                            &format!("{} speech", agent.label()),
                            enabled,
                            Intent::QuickSpeech(agent, !enabled),
                        ))
                    }),
            );
        }
        if opening && (count == 0 || self.speech_off()) {
            rows = rows.child(
                row()
                    // Match the action button that replaces this placeholder.
                    .min_h(px(32.))
                    .child(div().w(px(108.)).h(px(10.)).rounded_full().bg(rgb(p.line))),
            );
        } else if count == 0 || self.speech_off() {
            rows = rows.child(self.button(
                cx,
                "speech-settings",
                if self.speech_off() {
                    "Review speech settings"
                } else {
                    "Connect an assistant"
                },
                Intent::Navigate(if self.speech_off() {
                    Page::Sound
                } else {
                    Page::Speech
                }),
            ));
        }
        if self.snoozed_minutes() > 0
            || (!self.speech_off()
                && !self.assistants_muted()
                && (self.running() || self.waiting_for_session() || self.can_stop_speech()))
        {
            rows = rows.child(
                if opening {
                    row()
                        .min_h(px(42.))
                        .justify_between()
                        .child(
                            row()
                                .child(icons::quick(icons::Quick::Clock, p.muted))
                                .child("Mute all"),
                        )
                        .child(
                            div()
                                .w(px(135.))
                                .h(px(10.))
                                .rounded_full()
                                .bg(rgb(p.outline)),
                        )
                } else {
                    self.snooze_control(tight, cx)
                }
                .border_t_1()
                .border_color(rgb(p.line)),
            );
        }
        if opening {
            return rows;
        }
        rows.when_some(self.visible_issue(), |v, issue| {
            v.child(self.issue_button(cx, issue))
        })
    }

    fn quick(&self, compact: bool, scale: f32, cx: &Context<Self>) -> Div {
        let p = self.palette;
        let fresh = self.snapshot_fresh(crate::runtime::millis());
        let tight = cfg!(target_os = "macos")
            || compact
            || !fresh
            || super::profiles::assistants()
                .filter(|&a| self.quick_assistant(a).is_some())
                .count()
                > 1
            || self.keyboard.output_focused
            || self.can_stop_speech()
            || self.saved_output().is_none()
            || self.output_unchecked()
            || !self.notice.is_empty();
        let fit = cfg!(target_os = "macos");
        let pad = if compact || fit { 14. } else { 20. };
        let mut body = col()
            .px(px(pad))
            .when(fit, |b| b.py(px(10.)).flex_shrink_0())
            .when(!fit, |b| {
                b.flex_1()
                    .when(fresh, |b| b.justify_center())
                    .when(!fresh, |b| b.pt(px(12.)))
            })
            .gap(px(if tight { 5. } else { 9. }));
        let opening = !fresh && self.pending == Some(Action::Inspect);
        if fresh || opening {
            body = body.child(
                self.flow
                    .show(Part::Controls, self.quick_details(tight, opening, cx)),
            );
        } else {
            let title = if self.inspect_failed {
                "Runtime unavailable"
            } else {
                "Status out of date"
            };
            body = body.child(
                col()
                    .gap_1()
                    .debug_selector(|| "quick-unverified".into())
                    .child(heading(title).text_size(px(18.)))
                    .child(hint("Refresh to check playback and restore the controls.")),
            );
        }
        if !self.notice.is_empty() {
            body = body.child(
                row()
                    .gap_2()
                    .child(
                        self.feedback("quick-status", self.notice.clone())
                            .debug_selector(|| "quick-notice".into())
                            .line_height(px(17.))
                            .line_clamp(3)
                            .opacity(1.)
                            .min_w_0()
                            .flex_1()
                            .text_color(rgb(if self.error { p.red } else { p.muted })),
                    )
                    .when(self.error, |r| {
                        r.child(self.copy_error_button(cx).text_size(px(13.)).px_2())
                    }),
            );
        }
        if !fresh && !opening {
            body = body
                .when(self.can_stop_speech(), |r| r.child(self.stop_speech(cx)))
                .child(
                    self.primary(cx, "quick-refresh", "Refresh", Intent::Run(Action::Inspect))
                        .debug_selector(|| "quick-refresh".into()),
                );
        }
        let action = |id: &'static str, label: &'static str, intent| {
            self.button(cx, id, label, intent)
                .bg(gpui::transparent_black())
                .border_0()
                .text_color(rgb(p.muted))
                .px(px(if compact { 5. } else { 8. }))
                .text_size(px(13.))
                .flex_row_reverse()
                .gap_1()
        };
        let footer = row()
            .flex_shrink_0()
            .gap(px(2.))
            .justify_between()
            .border_t_1()
            .border_color(rgb(p.line))
            .px(px(pad - 7.))
            // Keep click targets in place as the opening snapshot becomes live.
            .py(px(6.))
            .debug_selector(|| "tray-actions".into())
            .when(self.reflow, |r| r.flex_wrap())
            .child(
                action("settings", "Settings", Intent::Settings)
                    .child(icons::navigation(Page::Advanced, p.muted)),
            )
            .child(
                action("activity", "Activity", Intent::Navigate(Page::Reliability))
                    .child(icons::navigation(Page::Reliability, p.muted)),
            )
            .child(div().flex_1())
            .child(
                action("quit", "Quit manager", Intent::Quit)
                    .aria_description("Quitting the manager does not stop the listener.")
                    .tooltip(|_, cx| {
                        cx.new(|_| {
                            super::motion::FullName(
                                "Quitting the manager does not stop listening.".into(),
                            )
                        })
                        .into()
                    }),
            );
        col()
            .when(!fit, |b| b.min_h_full())
            .rounded(px(18.))
            .bg(p.chrome())
            .text_size(px(if compact { 14. } else { 15. }))
            .child(self.quick_header(scale, tight, opening, cx))
            .child(body)
            .child(footer)
            .when(
                fit && self.overlay.is_none()
                    && (fresh || opening || self.inspect_failed || self.pending.is_none()),
                |panel| {
                    // Measure the laid-out stack, independent of the current viewport and scroll offset.
                    panel.on_children_prepainted(|children, window, cx| {
                        let (Some(header), Some(footer)) = (children.first(), children.last())
                        else {
                            return;
                        };
                        let desired = (footer.bottom() - header.top()).ceil();
                        if desired == window.viewport_size().height {
                            return;
                        }
                        let bounds = window.bounds();
                        let room = window.display(cx).map_or(px(352.), |display| {
                            (display.visible_bounds().bottom() - bounds.top() - px(8.)).floor()
                        });
                        let height = desired.min(room);
                        if height > px(0.) && height != bounds.size.height {
                            window.resize(gpui::size(bounds.size.width, height));
                        }
                    })
                },
            )
    }
    fn voice_steps(&self, language: Option<&str>, cx: &Context<Self>) -> Div {
        let p = self.palette;
        let step = |number: &'static str, title: &str, current: bool| {
            row()
                .gap_1()
                .text_size(px(13.))
                .font_weight(if current {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(rgb(if current { p.accent } else { p.muted }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .flex_shrink_0()
                        .size(px(22.))
                        .rounded_full()
                        .bg(rgb(if current { p.primary } else { p.surface }))
                        .when(current, |d| d.text_color(rgb(0xffffff)))
                        .child(number),
                )
                .child(div().min_w_0().child(title.to_owned()))
        };
        row()
            .px_2()
            .py_1()
            .flex_shrink_0()
            .min_h(px(40.))
            .child(if let Some(lang) = language {
                let selector = format!("step-language-{lang}");
                self.button(
                    cx,
                    "back-to-language",
                    format!("‹  {lang}"),
                    Intent::BackToLanguage,
                )
                .track_focus(&self.keyboard.language_back(cx))
                .aria_label(SharedString::from(format!(
                    "Back to language selection, {lang}"
                )))
                .debug_selector(move || selector.clone())
                .px_2()
                .min_w_0()
                .flex_shrink(1.)
                .text_size(px(13.))
                .text_color(rgb(p.accent))
                .into_any_element()
            } else {
                step("1", "Language", true)
                    .min_w_0()
                    .debug_selector(|| "step-language".into())
                    .into_any_element()
            })
            .child(div().flex_1().min_w(px(10.)).h(px(1.)).bg(rgb(p.outline)))
            .child(
                step("2", "Voice model", language.is_some())
                    .flex_shrink_0()
                    .debug_selector({
                        let second = language.is_some();
                        move || {
                            if second {
                                "step-voice-current".into()
                            } else {
                                "step-voice".into()
                            }
                        }
                    }),
            )
    }

    fn overlay(&self, overlay: &Overlay, window: &Window, cx: &Context<Self>) -> Div {
        let p = self.palette;
        let label = match overlay {
            Overlay::Sample(_) => self.test_label().trim_end_matches('…').to_owned(),
            Overlay::Confirm(title, ..) => title.clone(),
            Overlay::Options(picker)
                if picker.form == super::Form::Speaker
                    || picker.key.ends_with("_max_spoken_chars") =>
            {
                format!("{} · {}", self.assistant().label(), picker.name)
            }
            Overlay::Options(picker) => picker.name.to_owned(),
        };
        let menu = !self.quick
            && !self.reflow
            && matches!(overlay, Overlay::Options(picker)
            if (picker.options.len() <= 8 || picker.key.starts_with("event/"))
            && !matches!(picker.key, "voice" | "system_voice" | "output_device" | "name" | "copy_from"));
        let width = match overlay {
            _ if self.quick => 420.,
            Overlay::Options(picker) if menu => {
                if picker.tone(0).is_some()
                    || picker.key.contains("_announce_")
                    || picker.key.ends_with("_voice_boost")
                    || picker.key.starts_with("event/")
                {
                    340.
                } else {
                    284.
                }
            }
            Overlay::Options(_) | Overlay::Sample(_) => 452.,
            _ => 408.,
        };
        let body = match overlay {
            Overlay::Sample(sample) => self.preview_panel(sample, cx),
            Overlay::Confirm(title, text, action) => {
                let label = match action {
                    Action::InstallUpdate(_) => "Download and install",
                    Action::Download(_) => "Accept and download",
                    Action::RemoveVoice(_) => "Remove",
                    Action::Library(req) => match req["op"].as_str() {
                        Some("copy") => "Copy files",
                        Some("delete_copy") => "Delete copy",
                        Some("import") => "Link files",
                        Some("forget") => "Unlink",
                        Some("relink") => "Relink",
                        _ => "Continue",
                    },
                    Action::Storage(true) => "Clean up",
                    Action::Connect(_, true) => "Connect",
                    Action::Connect(_, false) => "Disconnect",
                    Action::Save(_) => "Enable and apply",
                    Action::Setup(_) => "Connect and apply",
                    _ => "Continue",
                };
                col()
                    .gap_4()
                    .child(
                        row()
                            .child(icons::quick(icons::Quick::Shield, p.accent))
                            .child(heading(title.clone()).text_size(px(18.)).flex_1().min_w_0()),
                    )
                    .child(text.clone())
                    .child(
                        row()
                            .pt_3()
                            .border_t_1()
                            .border_color(rgb(p.line))
                            .flex_wrap()
                            .justify_end()
                            .child(
                                self.button(cx, "cancel", "Cancel", Intent::Cancel)
                                    .when_some(self.keyboard.dialog(), |el, h| el.track_focus(&h)),
                            )
                            .child(
                                self.primary(cx, "approve", label, Intent::Approve)
                                    .when_some(
                                        self.keyboard.other_dialog_button.clone(),
                                        |el, h| el.track_focus(&h),
                                    ),
                            ),
                    )
            }
            Overlay::Options(picker) => {
                let key = picker.key;
                let alert = self.notification_selected(key, &picker.options);
                let current = alert
                    .as_ref()
                    .unwrap_or_else(|| self.field(picker.form, key));
                let tones = picker.tone(0).is_some();
                let blocked = if tones { self.chime_gate() } else { None };
                let playing = self
                    .pending
                    .iter()
                    .chain(self.queued.iter())
                    .find_map(|a| match a {
                        Action::PreviewVoice(r) if r["op"] == "preview_chime" => r["tone"].as_str(),
                        _ => None,
                    });
                let title = if tones {
                    if picker.name == "Chime only" {
                        "Choose a chime"
                    } else {
                        "Chime before speech"
                    }
                } else {
                    &label
                };
                let header = col()
                    .min_w_0()
                    .flex_1()
                    .child(heading(title).text_size(px(if menu { 15. } else { 18. })))
                    .when_some(key.strip_prefix("notify/"), |head, event| {
                        let scope = if event.starts_with("subagent_") {
                            "Subagents"
                        } else {
                            "Main"
                        };
                        let detail = if tones {
                            let name = match event.trim_start_matches("subagent_") {
                                "progress" => "Progress",
                                "results" => "Final summaries",
                                "permissions" => "Permissions",
                                _ => "Questions",
                            };
                            format!("{} · {scope} · {name}", self.assistant().label())
                        } else {
                            let current = super::profiles::notification_label(
                                self.notification_choice(event),
                            );
                            format!("{scope} · {current}")
                        };
                        head.child(hint(detail).text_color(rgb(p.muted)).opacity(1.))
                    });
                col()
                    .gap_2()
                    .child(
                        row().flex_shrink_0().pb_2().border_b_1().border_color(rgb(p.line))
                            .when(menu, |r|r.pl_2().pr_1().pt_1())
                            .when(!menu && !self.quick, |r|r.child(icons::navigation(self.page,p.accent)))
                            .child(header).child(
                            self.button(cx, "cancel", "×", Intent::Cancel)
                                .aria_label("Close").rounded_full().border_0().px_0().size(px(30.)).text_size(px(19.))
                                .when_some(self.keyboard.other_dialog_button.clone(), |el, h| el.track_focus(&h)),
                        ),
                    )
                    .when(key.starts_with("event/"), |panel| {
                        panel.child(self.voice_steps(picker.event_language(),cx))
                    })
                    .when(key.ends_with("_voice_boost"), |panel| {
                        panel.child(hint("Lifts quieter speech for this assistant. Chimes stay the same.").px_2())
                    })
                    .when(key.ends_with("_announce_speaker"), |panel| {
                        panel.child(hint("Announce the assistant and chat number. On change includes switching chats.").px_2())
                    })
                    .when(key.ends_with("_announce_project"), |panel| {
                        panel.child(hint("Announce only the folder name. On change compares names across chats.").px_2())
                    })
                    .child(
                        col()
                            .id("picker-list")
                            .occlude().min_h_0()
                            .role(Role::ListBox)
                            .aria_label(SharedString::from(label.clone()))
                            .when(key.starts_with("event/"), |list| {
                                let step = match picker.event_language() {
                                    Some(lang) => format!("Step 2 of 2. Choose a voice model for {lang}. Left arrow returns to languages."),
                                    None => "Step 1 of 2. Choose a language or use the assistant voice.".into(),
                                };
                                list.aria_description(SharedString::from(step))
                            })
                            .when_some(self.keyboard.dialog(), |r, h| r.track_focus(&h))
                            .tab_stop(true)
                            .track_scroll(&picker.scroll)
                            .gap(px(if menu {2.} else {4.}))
                            .when(!self.quick, |r|r.mr(px(10.)))
                            .max_h(px(330.))
                            .overflow_y_scroll()
                            .children(picker.options.iter().enumerate().map(|(i, item)| {
                                let selected = if key.starts_with("event/") && item.is_string(){
                                    &current["language"]==item
                                } else if key == "output_device" {
                                    &item["id"] == current
                                } else {
                                    item == current
                                };
                                let value = &picker.labels[i];
                                let tone=picker.tone(i);
                                let focused=i==picker.cursor && self.keyboard.dialog().is_some_and(|h|h.is_focused(window));
                                let choice=self.button(
                                    cx,format!("option-{key}-{i}"),value.clone(),Intent::Select(picker.form,key,item.clone()),
                                )
                                .tab_stop(false)
                                .role(Role::ListBoxOption)
                                .aria_selected(selected)
                                .justify_start()
                                .min_w_0().flex_1().min_h(px(if tones{40.}else if menu {32.}else{36.}))
                                .when(menu,|r|r.px_2().rounded(px(8.)).h_auto().py(px(4.)).whitespace_normal())
                                .bg(rgb(p.panel)).border_color(rgb(p.panel))
                                .when(selected,|r|r.bg(rgb(p.selected)).text_color(rgb(p.accent)))
                                .when_some(tone,|r,t|{
                                    let note=match t {"rise"=>"Two rising notes","glass"=>"Bright ring","tap"=>"Short click",_=>"Two falling notes"};
                                    r.child(div().flex_1()).child(hint(note).w(px(126.)).text_color(rgb(p.muted)).opacity(1.))
                                })
                                .when(!self.quick, |r|r.justify_between().gap_2().child(
                                    div().size(px(22.)).flex_shrink_0().when(selected,|tick|tick.child(icons::quick(icons::Quick::Result,p.accent)))))
                                .when(self.quick && selected,|r|r.justify_between().gap_2().child("✓"))
                                .when(focused,|r|r.debug_selector(||"picker-cursor".into())
                                    .aria_active_descendant().border_color(rgb(p.accent)));
                                row().w_full().flex_shrink_0()
                                    .when_some(tone,|r,t|{
                                        let active=playing==Some(t);
                                        let disabled=blocked.is_some() || self.busy();
                                        let play=self.button(cx,format!("play-{i}"),"",Intent::PlayChime(i))
                                            .tab_stop(false).aria_label(SharedString::from(format!("Preview {value}")))
                                            .debug_selector(move ||format!("preview-tone-{i}"))
                                            .rounded_full().size(px(34.)).px_0().border_0()
                                            .when(active,|b|b.bg(rgb(p.selected)).child("•••"))
                                            .when(!active,|b|b.child(icons::quick(icons::Quick::Play,p.accent)))
                                            .when(disabled && !active,|b|b.opacity(0.45).cursor_default());
                                        r.child(play)
                                    }).child(choice)
                            })),
                    )
                    .when(!self.quick, |panel|panel.child(picker.scrollbar(p.track)))
                    .when(tones, |panel|{
                        let text=blocked.unwrap_or_else(|| if self.error { if self.private_notice {"Could not play the chime. Check your output."} else {&self.notice} } else {"Space to preview   ·   Return to choose"});
                        panel.child(hint(text).opacity(1.).text_color(rgb(if blocked.is_some()||self.error{p.amber}else{p.muted}))
                            .pt_2().border_t_1().border_color(rgb(p.line)).text_center())
                    })
            }
        };
        let sheet = self.flow.show(
            Part::Dialog,
            body.child(self.flow.measure(None))
                .id("dialog")
                .track_scroll(&self.keyboard.sheet)
                .occlude()
                .shadow(vec![
                    gpui::BoxShadow::new(px(0.), px(12.), gpui::rgba(0x020c2159).into())
                        .blur_radius(px(32.)),
                    gpui::BoxShadow::new(px(0.), px(2.), gpui::rgba(0x020c212b).into())
                        .blur_radius(px(6.)),
                ])
                .debug_selector(|| "options-panel".into())
                .on_mouse_down_out(
                    cx.listener(|view, _, window, cx| view.handle(Intent::Cancel, window, cx)),
                )
                .role(Role::Dialog)
                .aria_label(SharedString::from(label))
                .w(px(width))
                .max_w_full()
                .max_h_full()
                .when(
                    matches!(overlay, Overlay::Options(_)) && !self.reflow,
                    |d| d.max_h(window.viewport_size().height - px(24.)),
                )
                .overflow_y_scroll()
                .bg(rgb(p.panel))
                .p(px(if self.quick {
                    12.
                } else if menu {
                    8.
                } else {
                    20.
                }))
                .border_1()
                .border_color(rgb(p.outline))
                .rounded(px(if menu { 14. } else { 18. })),
        );
        let sheet = if menu {
            self.flow.place_menu(sheet)
        } else {
            sheet
        };
        // The outer hit target intercepts clicks on the rail. Only the page
        // participates in centering, painting shadows and clipping the sheet.
        row()
            .absolute()
            .inset_0()
            .occlude()
            .when(!self.quick, |layer| layer.pl(px(RAIL_WIDTH)))
            .child(
                row()
                    .h_full()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .justify_center()
                    .px(px(if self.quick { 8. } else { 16. }))
                    .when(!self.quick, |pane| {
                        pane.rounded_l(px(self.horizontal(15., 22.)))
                            .bg(rgb(p.bg).alpha(if menu { 0.12 } else { 0.57 }))
                    })
                    .child(sheet),
            )
    }
}

impl Render for Desktop {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Settings can be closed and reopened around the same Desktop.
        // Keep subscriptions scoped to the current window.
        let mut opening = false;
        window.use_state(cx, |window, _| {
            opening = true;
            (
                window.observe_window_appearance(|window, _| window.refresh()),
                window.observe_window_visibility(|_, window, _| window.refresh()),
            )
        });
        self.palette = Palette::resolve(
            self.prefs.values["desktop_theme"].as_str(),
            window.appearance(),
        );
        self.advance_glide(window, cx);
        self.advance_flow(opening, window, cx);
        // Both tracks repaint this same view. Schedule only one callback.
        if self.glide.is_some() || self.flow.animating() {
            window.request_animation_frame();
        }
        self.animate_wave = window.is_visible() && self.speaking() && !cx.reduce_motion();
        let p = self.palette;
        let focus = self.keyboard.root(
            self.page,
            self.quick,
            self.page == Page::Library && self.library.in_detail(),
            self.overlay.is_some(),
            window,
            cx,
        );
        let mut root = col()
            .size_full()
            .text_color(rgb(p.ink))
            .text_size(px(15.))
            .line_height(px(21.))
            .id("jarvis")
            .track_focus(&focus)
            .tab_stop(false)
            .role(Role::Application)
            .aria_label("Jarvis Line")
            .a11y_synthetic_children(|tree| tree.parent_node().set_language("en"))
            .on_mouse_move(cx.listener(|view, event: &gpui::MouseMoveEvent, _, cx| {
                if view.overlay.is_none()
                    && !cx.reduce_motion()
                    && view.flow.reflect(event.position)
                {
                    cx.notify();
                }
            }))
            .on_key_down(cx.listener(Self::key_down));
        let font = root
            .text_style()
            .font_size
            .unwrap()
            .to_pixels(window.rem_size());
        self.reflow = font > px(18.) || (!self.quick && window.viewport_size().width < px(560.));
        if self.quick {
            let compact = window.viewport_size().width < px(348.)
                || (!cfg!(target_os = "macos") && window.viewport_size().height < px(340.));
            self.compact = compact;
            return root
                .child(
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
                )
                .child(self.keyboard.settings_scroll(self.overlay.as_ref(), false))
                .when_some(self.overlay.as_ref(), |root, overlay| {
                    root.child(self.overlay(overlay, window, cx))
                });
        }
        let size = window.viewport_size();
        // Keep spacing continuous while dragging either edge. Only reflow columns when they no longer fit.
        self.width_room = ((f32::from(size.width) - 640.) / 184.).clamp(0., 1.);
        self.height_room = ((f32::from(size.height) - 440.) / 256.).clamp(0., 1.);
        // Keep the desktop layout down to the normal Settings minimum.
        let compact = self.reflow || size.width < px(700.);
        self.compact = compact;
        // Six full-size navigation buttons fit above the compact caption threshold.
        self.short = window.viewport_size().height < px(426.) && !self.reflow;
        let inset = px(self.horizontal(16., 26.));
        let home = self.page == Page::General;
        let content = col()
            .bg(rgb(p.bg))
            .rounded_l(px(self.horizontal(15., 22.)))
            .border_l_1()
            .border_color(rgb(p.line))
            .overflow_hidden()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(
                row()
                    .px(inset)
                    .when(self.reflow, |r| r.flex_wrap())
                    .pt(px(if self.short && self.page == Page::General {
                        4.
                    } else {
                        self.vertical(9., 21.)
                    }))
                    .pb(px(if self.short && self.page == Page::General {
                        4.
                    } else {
                        self.vertical(9., 16.)
                    }))
                    .flex_shrink_0()
                    .justify_between()
                    .child(
                        self.flow.show(
                            Part::Title,
                            heading(if self.page == Page::Settings {
                                "General"
                            } else if home {
                                "Jarvis Line"
                            } else {
                                self.page.name()
                            })
                            .debug_selector(|| "heading-motion".into())
                            .id("page-heading")
                            .role(Role::Heading)
                            .aria_label(if self.page == Page::Settings {
                                "General settings"
                            } else if home {
                                "Jarvis Line · Overview"
                            } else {
                                self.page.name()
                            })
                            .aria_description(
                                "F6 moves to page controls. Shift F6 returns to navigation.",
                            )
                            .window_control_area(gpui::WindowControlArea::Drag)
                            .flex_1()
                            .text_size(px(25.))
                            .line_height(px(32.))
                            .when(self.reflow, |v| v.flex_none().w_full()),
                        ),
                    )
                    .when(self.can_stop_speech(), |r| r.child(self.stop_speech(cx)))
                    .when(
                        self.page != Page::General
                            && (!self.can_stop_speech()
                                || (!compact && self.page != Page::Reliability)),
                        |r| {
                            if let Some(issue) = self.visible_issue() {
                                r.child(self.issue_button(cx, issue))
                            } else {
                                r.child(self.status_badge())
                            }
                        },
                    )
                    .when(
                        self.online
                            && self.page != Page::Updates
                            && (!matches!(self.page, Page::General | Page::Speech)
                                || self.snapshot_fresh(crate::runtime::millis())),
                        |r| {
                            if let Some(message) = self.page_loading() {
                                r.child(
                                    row()
                                        .id("page-loading")
                                        .role(Role::Status)
                                        .aria_label(message)
                                        .h(px(32.))
                                        .w(px(84.))
                                        .justify_center()
                                        .child(hint("Loading…")),
                                )
                            } else {
                                r.child(
                                    self.button(
                                        cx,
                                        "refresh",
                                        "",
                                        Intent::Run(self.refresh_action()),
                                    )
                                    .aria_label("Refresh")
                                    .tooltip(|_, cx| {
                                        cx.new(|_| super::motion::FullName("Refresh".into())).into()
                                    })
                                    .px_0()
                                    .w(px(34.))
                                    .child(icons::quick(icons::Quick::Refresh, self.palette.ink)),
                                )
                            }
                        },
                    )
                    .when(
                        self.online
                            && self.page == Page::Updates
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
                    .debug_selector(|| "active-settings-page".into())
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(inset)
                    .pb_5()
                    .child(self.flow.show(Part::Body, self.content(cx).flex_shrink_0()))
                    .when(self.reflow, |s| s.child(self.footer(cx))),
            )
            .when(!self.reflow, |s| {
                s.child(self.flow.show(Part::Footer, self.footer(cx)))
            });
        root.child(
            div()
                .flex()
                .flex_1()
                .min_h_0()
                .bg(super::theme::rail())
                .shadow(rim())
                .child(self.sidebar(window, cx))
                .child(content),
        )
        .child(
            self.keyboard
                .settings_scroll(self.overlay.as_ref(), self.page == Page::Reliability),
        )
        .children(self.flow.closing(p.panel, p.line))
        .when_some(self.overlay.as_ref(), |root, overlay| {
            root.child(self.overlay(overlay, window, cx))
        })
    }
}
