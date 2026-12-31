//! Saved identities and observed runtime state. No transcript or audio input.
use super::{Desktop, controls::*};
use gpui::{Div, PathBuilder, canvas, div, point, prelude::*, px, rgb};
use std::f32::consts::TAU;

// A consistent instrument face in both appearances, like the app icon.
pub(super) const FACE: u32 = 0x10263e;
pub(super) const EDGE: u32 = 0x203f5f;
pub(super) const BRASS: u32 = 0xf2c886;
pub(super) const BRIGHT: u32 = 0x79d4ff;
pub(super) const LABEL: u32 = 0xd4d9db;
pub(super) const RULE: u32 = 0x364e64;

pub(super) const OUTPUT_ERROR: u32 = 0xff9784;
pub(super) const UNKNOWN: u32 = 0x8997a6;
pub(super) const LISTENING: u32 = 0x5bdbb3;
pub(super) const BUTTON_EDGE: u32 = 0x729bc1;
pub(super) const BUTTON_HOVER: u32 = 0xfff1da;
pub(super) const BUTTON_PRESSED: u32 = 0xdab785;
pub(super) const FOREGROUND: u32 = 0xffffff;
pub(super) const ERROR_TEXT: u32 = 0xffb6a5;

pub(super) fn monitor() -> Div {
    col()
        .rounded(px(19.))
        .shadow(rim())
        .bg(rgb(FACE))
        .border_1()
        .border_color(gpui::rgba(0xa5ddff75))
        .text_color(rgb(FOREGROUND))
}

// A radio beacon, never a live audio level. No independent animation clock.
pub(super) fn indicator(ink: u32, compact: bool, opening: f32, live: bool) -> Div {
    let side = if compact { 32. } else { 56. };
    div().size(px(side)).flex_shrink_0().child(
        canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let center = bounds.center();
                let scale = side / 62.;
                let mut rings = PathBuilder::stroke(px(if compact { 1.8 } else { 3. }));
                for radius in [12., 20., 28.] {
                    let r = radius * scale;
                    for dir in [-1., 1.] {
                        let a = (0.33 + 0.49 * opening) * dir;
                        let pt =
                            |y: f32| center + point(px(r * dir * a.cos()), px(y * r * a.sin()));
                        rings.move_to(pt(-1.));
                        rings.arc_to(point(px(r), px(r)), px(0.), false, true, pt(1.));
                    }
                }
                if let Ok(mark) = rings.build() {
                    window.paint_path(mark, rgb(ink).alpha(if live { 1. } else { 0.32 }));
                }
                let side = px(12. * scale);
                let dot = gpui::Bounds::centered_at(center, gpui::size(side, side));
                window.paint_quad(
                    gpui::fill(dot, rgb(ink)).corner_radii(side * if live { 0.5 } else { 0.13 }),
                );
            },
        )
        .size_full(),
    )
}

impl Desktop {
    pub(super) fn output_unchecked(&self) -> bool {
        self.info["current"]["output_device"]
            .as_str()
            .is_some_and(|id| !id.is_empty())
            && !self.devices.is_array()
    }

    // Show the saved route, independently of edits in Settings.
    pub(super) fn saved_output(&self) -> Option<&str> {
        let output = &self.info["current"]["output_device"];
        if output.as_str().is_none() {
            return Some("Unknown");
        }
        if self.output_unchecked() {
            return Some("Not checked");
        }
        self.output_name(output)
    }

    pub(super) fn active_chat(&self) -> Option<(&'static str, [u8; 12])> {
        match self.playback {
            Some(crate::playback_marker::Playback::Chat(name, hash))
                if self.speaking() && self.snapshot_fresh(crate::runtime::millis()) =>
            {
                Some((name, hash))
            }
            _ => None,
        }
    }

    pub(super) fn speaker_ink(&self, compact: bool) -> u32 {
        if let Some((name, _)) = self.active_chat()
            && let Some(agent) = super::profiles::assistants().find(|a| a.label() == name)
        {
            return source_style(agent.id(), !compact || self.palette.dark()).1;
        }
        if compact { self.palette.accent } else { BRIGHT }
    }

    pub(super) fn speaker_caption(&self) -> gpui::Stateful<Div> {
        let caption = |text: String| {
            hint(text.clone())
                .id("speaker-caption")
                .role(gpui::Role::Status)
                .aria_label(gpui::SharedString::from(text))
        };
        if let Some((name, hash)) = self.active_chat() {
            let id = String::from_utf8_lossy(&hash);
            let text = if self.quick {
                format!("{name} · {}", &id[..6])
            } else {
                format!("{name}  ·  Chat {id}")
            };
            return caption(text).debug_selector(|| "playback-source-live".into());
        }
        caption(if self.quick {
            "Source unknown".into()
        } else {
            "Playback source unknown".into()
        })
        .debug_selector(|| "playback-source-unknown".into())
    }

    pub(super) fn playback_strip(&self, small: bool) -> Div {
        let gate = if self.speech_off() {
            "Off"
        } else if self.snoozed_minutes() > 0 {
            "Snoozed"
        } else {
            "On"
        };
        let playing = self.speaking();
        let route = self.saved_output();
        let output = route.unwrap_or("Unavailable");
        let missing = route.is_none();
        let named_device = self.info["current"]["output_device"]
            .as_str()
            .is_some_and(|id| !id.is_empty())
            && self.devices.is_array()
            && !missing;
        let output_value = div()
            .id("saved-output-value")
            .min_w_0()
            .debug_selector(move || {
                if missing {
                    "saved-output-unavailable".into()
                } else {
                    "saved-output".into()
                }
            })
            .text_color(rgb(if route.is_none() {
                ERROR_TEXT
            } else {
                FOREGROUND
            }))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_size(px(if small { 14. } else { 16. }))
            .when(small, |v| v.line_height(px(18.)))
            .child(output.to_owned());
        // Activity owns the idle diagnostics. Never hide an unknown queue or worker.
        let idle =
            self.worker_status() == "Idle" && self.info["status"]["queue_jobs"].as_u64() == Some(0);
        if idle && !self.reflow && !named_device && !missing && !self.output_unchecked() {
            let ink = if gate == "On" { LISTENING } else { BRASS };
            return row()
                .debug_selector(|| "quiet-route".into())
                .flex_wrap()
                .justify_between()
                .gap_2()
                .child(
                    row()
                        .gap(px(7.))
                        .child(super::icons::navigation(super::Page::Speech, ink))
                        .child(
                            heading(format!("Speech {}", gate.to_lowercase()))
                                .text_size(px(14.))
                                .text_color(rgb(ink)),
                        ),
                )
                .child(
                    row()
                        .gap(px(6.))
                        .child(super::icons::quick(super::icons::Quick::Output, LABEL))
                        .child(output_value),
                );
        }
        let title = |name| hint(name).opacity(1.).text_color(rgb(LABEL));
        let cell = || col().min_w_0().gap(px(2.));
        let divider = || {
            div()
                .w(px(1.))
                .h(px(35.))
                .bg(rgb(RULE))
                .mx(px(if small { 8. } else { 15. }))
        };
        let items = [
            ("Speech", gate.to_string()),
            ("Player", self.worker_status().to_string()),
            ("Queue", self.queue_status()),
        ];
        let mut meters = row()
            .gap_0()
            .when(self.reflow, |r| r.flex_col().items_start());
        for (index, (label, value)) in items.into_iter().enumerate() {
            meters = meters
                .when(!self.reflow && index > 0, |r| r.child(divider()))
                .child(
                    cell()
                        .flex_1()
                        .when(self.reflow, |r| {
                            r.flex_none()
                                .w_full()
                                .flex_row()
                                .flex_wrap()
                                .justify_between()
                        })
                        .child(title(label))
                        .child(
                            heading(value)
                                .text_size(px(if small { 14. } else { 16. }))
                                .when(index == 0, |e| {
                                    e.text_color(rgb(if gate == "On" { LISTENING } else { BRASS }))
                                })
                                .when(index == 1 && playing, |e| e.text_color(rgb(BRIGHT))),
                        ),
                );
        }
        let mut strip = col().gap(px(6.));
        if self.reflow {
            strip = strip.child(meters).child(
                row()
                    .flex_wrap()
                    .justify_between()
                    .child(title("Output"))
                    .child(output_value),
            );
        } else if named_device {
            strip = strip.child(meters).child(
                row()
                    .items_start()
                    .border_t_1()
                    .border_color(rgb(RULE))
                    .pt(px(6.))
                    .child(title("Output").flex_shrink_0())
                    .child(output_value.flex_1()),
            );
        } else {
            strip = strip.child(
                meters.child(divider()).child(
                    cell()
                        .w(px(if small { 124. } else { 155. }))
                        .child(title("Output"))
                        .child(output_value),
                ),
            );
        }
        strip.when(playing, |s| {
            s.child(
                row().child(self.waveform("summary-wave")).child(
                    self.speaker_caption()
                        .text_color(rgb(self.speaker_ink(false)))
                        .opacity(1.),
                ),
            )
        })
    }
}

fn source_style(id: &str, dark: bool) -> (u32, u32, u8) {
    match id {
        "codex" => {
            if dark {
                (0x124d79, 0x99e0ff, 0)
            } else {
                (0xc7eaff, 0x005598, 0)
            }
        }
        "claude" => {
            if dark {
                (0x672f30, 0xffbe92, 1)
            } else {
                (0xffdec9, 0xa43a14, 1)
            }
        }
        "antigravity" => {
            if dark {
                (0x3d3355, 0xd5bfff, 2)
            } else {
                (0xede5ff, 0x604297, 2)
            }
        }
        "kokoro" => {
            if dark {
                (0x243a51, 0x83daff, 3)
            } else {
                (0xe2effb, 0x005b97, 3)
            }
        }
        _ => {
            if dark {
                (0x3c322a, 0xe4cca9, 4)
            } else {
                (0xf7eee2, 0x79522d, 4)
            }
        }
    }
}

pub(super) fn source(id: &str, dark: bool) -> Div {
    let (bg, ink, shape) = source_style(id, dark);
    div()
        .size(px(36.))
        .flex_shrink_0()
        .rounded(px(10.))
        .bg(rgb(bg))
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    let p = |x: f32, y: f32| point(bounds.left() + px(x), bounds.top() + px(y));
                    let mut pen = PathBuilder::stroke(px(1.9));
                    match shape {
                        0 => {
                            pen.add_polygon(&[p(9., 12.), p(15., 18.), p(9., 24.)], false);
                            pen.add_polygon(&[p(17., 24.), p(27., 24.)], false);
                        }
                        1 => {
                            for i in 0..12 {
                                let a = i as f32 * TAU / 12. + 0.16;
                                let r = if i % 3 == 1 { 8. } else { 10. };
                                pen.add_polygon(
                                    &[
                                        p(18. + a.cos() * 2., 18. + a.sin() * 2.),
                                        p(18. + a.cos() * r, 18. + a.sin() * r),
                                    ],
                                    false,
                                );
                            }
                        }
                        2 => {
                            pen.add_polygon(&[p(8., 24.), p(18., 10.), p(28., 24.)], false);
                            pen.add_polygon(&[p(14., 24.), p(18., 18.), p(22., 24.)], false);
                        }
                        3 => {
                            pen.add_polygon(&[p(12., 10.), p(12., 26.)], false);
                            pen.add_polygon(&[p(24., 10.), p(13., 18.), p(24., 26.)], false);
                        }
                        _ => {
                            pen.add_polygon(&[p(13., 26.), p(13., 10.), p(19., 10.)], false);
                            pen.arc_to(point(px(5.), px(5.)), px(0.), false, true, p(19., 20.));
                            pen.line_to(p(13., 20.));
                        }
                    }
                    if let Ok(path) = pen.build() {
                        window.paint_path(path, rgb(ink));
                    }
                },
            )
            .size_full(),
        )
}
