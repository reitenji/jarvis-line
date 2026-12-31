use super::{Desktop, controls::row};
use gpui::{Animation, AnimationExt, Div, RenderImage, div, img, prelude::*, px, rgb};
use std::{
    f32::consts::TAU,
    sync::{Arc, OnceLock},
    time::Duration,
};

// The same navy Icon Composer export on both desktops, sampled up to 4x.
const BRAND_SIZE: f32 = 38.;
fn artwork(scale: f32) -> Arc<RenderImage> {
    // Downsample once per display scale to keep the mark sharp at 1x.
    // The cache covers 100% through 400% in 25% steps.
    static CACHE: [OnceLock<Arc<RenderImage>>; 13] = [const { OnceLock::new() }; 13];
    let step = (scale * 4.).round().clamp(4., 16.) as usize;
    Arc::clone(CACHE[step - 4].get_or_init(|| {
        let size = (BRAND_SIZE * step as f32 / 4.).round() as u32;
        let bytes = include_bytes!("../../../macos/JarvisLine/Resources/HeaderMark.png");
        let original = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
            .expect("valid embedded Jarvis Line artwork");
        let mut pixels = original
            .resize_exact(size, size, image::imageops::FilterType::Lanczos3)
            .into_rgba8();
        // RenderImage expects BGRA.
        for pixel in pixels.pixels_mut() {
            pixel.0.swap(0, 2);
        }
        Arc::new(RenderImage::new([image::Frame::new(pixels)]))
    }))
}

// This is a playback indicator. We never read, capture or sample the audio.
const WAVE: [f32; 13] = [4., 10., 7., 14., 9., 18., 26., 14., 20., 9., 12., 7., 4.];

fn height(i: usize, phase: Option<f32>) -> f32 {
    let resting = WAVE[i];
    let Some(t) = phase else { return resting };
    let offset = i as f32 * 1.3;
    let pulse = (TAU * t * 3. + offset).sin();
    let ripple = (TAU * t * 5. - offset * 0.6).sin();
    3. + (resting - 1.) * (0.7 + 0.36 * pulse + 0.24 * ripple)
}

impl Desktop {
    pub(super) fn speaking(&self) -> bool {
        self.online && self.info["status"]["speaking"] == true
    }

    pub(super) fn brand(&self, scale: f32) -> Div {
        div()
            .debug_selector(|| "jarvis-brand-mark".into())
            .size(px(BRAND_SIZE))
            .flex_shrink_0()
            .child(img(artwork(scale)).rounded(px(8.)).size_full())
    }

    pub(super) fn waveform(&self, id: &'static str) -> Div {
        self.wave(id, false)
    }

    pub(super) fn speaking_wave(&self) -> Div {
        self.wave("speaking-wave", true)
    }

    fn wave(&self, id: &'static str, compact: bool) -> Div {
        let color = rgb(self.speaker_ink(compact && !self.quick));
        let bars = move |phase| {
            let (range, scale) = if compact {
                (4..9, 0.45)
            } else {
                (0..WAVE.len(), 1.)
            };
            let mut bars = row()
                .justify_center()
                .gap(px(if compact { 1. } else { 2. }))
                .h(px(if compact { 16. } else { 36. }));
            for i in range {
                bars = bars.child(
                    div()
                        .when(i == 6, |bar| bar.debug_selector(|| id.into()))
                        .rounded_full()
                        .bg(color)
                        .w(px(if compact { 2. } else { 3. }))
                        .h(px((height(i, phase) * scale).round())),
                );
            }
            bars
        };
        if !self.animate_wave {
            return bars(None);
        }
        // One clock per waveform, never one timer per bar. GPUI respects
        // Reduce Motion and drops the schedule when this element disappears.
        div().flex_shrink_0().child(
            div().with_animation(
                id,
                Animation::new(Duration::from_millis(1460))
                    .repeat_synced()
                    .with_max_fps(20.),
                move |container, t| container.child(bars(Some(t))),
            ),
        )
    }
}

/// The scroll handle measures the rendered line, including fallback fonts.
/// Animate only the overflow, hold at the end until the pointer leaves.
#[derive(gpui::IntoElement)]
pub(super) struct ModelName(pub String);

pub(super) struct FullName(pub(super) String);

impl gpui::Render for FullName {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div()
            .bg(gpui::black())
            .text_color(gpui::white())
            .rounded_md()
            .p_2()
            .max_w(px(360.))
            .text_sm()
            .child(self.0.clone())
    }
}

impl gpui::RenderOnce for ModelName {
    fn render(self, window: &mut gpui::Window, cx: &mut gpui::App) -> impl IntoElement {
        let hover = window.use_state(cx, |_, _| false);
        let scroll = window
            .use_state(cx, |_, _| gpui::ScrollHandle::new())
            .read(cx)
            .clone();
        let distance = scroll.max_offset().x;
        let running = *hover.read(cx) && distance > px(0.) && !cx.reduce_motion();
        let label = div()
            .id("model-name")
            .debug_selector(|| "name-clip".into())
            .flex()
            .min_w_0()
            .overflow_x_scroll()
            .track_scroll(&scroll)
            .when(cx.reduce_motion(), |label| {
                let name = self.0.clone();
                label.tooltip(move |_, cx| cx.new(|_| FullName(name.clone())).into())
            })
            .on_hover(move |over, _, cx| {
                hover.update(cx, |active, cx| {
                    *active = *over;
                    cx.notify();
                })
            })
            .child(
                div()
                    .debug_selector(|| "name-line".into())
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .when(!running, |line| line.opacity(0.))
                    .child(self.0.clone()),
            );
        if !running {
            scroll.set_offset(Default::default());
            // Keep the natural line in layout for accurate overflow measurement.
            return label
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .w_full()
                        .truncate()
                        .text_ellipsis_middle()
                        .debug_selector(|| "name-rest".into())
                        .child(self.0),
                )
                .into_any_element();
        }
        let delay = 0.5;
        let speed = 28.;
        let duration = Duration::from_secs_f32(delay + f32::from(distance) / speed);
        label
            .with_animation(
                "read-name",
                Animation::new(duration).with_max_fps(20.),
                move |line, t| {
                    let elapsed = (duration.as_secs_f32() * t - delay).max(0.);
                    scroll.set_offset(gpui::point(-px(elapsed * speed).min(distance), px(0.)));
                    line
                },
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brand_is_sampled_at_the_header_size_instead_of_skipping_fine_details() {
        for (scale, size) in [(1., 38), (1.25, 48), (1.5, 57), (2., 76)] {
            let icon = artwork(scale);
            assert_eq!(icon.as_bytes(0).unwrap().len(), size * size * 4);
            assert!(Arc::ptr_eq(&icon, &artwork(scale)));
        }
    }

    #[test]
    fn spring_keeps_entry_momentum_and_stops_on_time() {
        for velocity in [-2., 0., 2.] {
            assert_eq!(spring(0., 1., velocity), (1., velocity));
            assert_eq!(spring(1., 1., velocity), (0., 0.));
        }
        for i in 1..=60 {
            assert_eq!(
                spring(i as f32 / 60., 1., 0.),
                spring((i * 2) as f32 / 120., 1., 0.)
            );
        }
    }

    #[test]
    fn wave_has_a_seamless_loop_and_fits_the_header() {
        for (i, resting) in WAVE.into_iter().enumerate() {
            assert_eq!(height(i, None), resting);
            assert!((height(i, Some(0.)) - height(i, Some(1.))).abs() < 0.001);
            for tick in 0..100 {
                assert!((3.0..=36.).contains(&height(i, Some(tick as f32 / 100.))));
            }
        }
    }

    #[test]
    fn an_idle_worker_and_offline_cached_status_do_not_indicate_speech() {
        let mut view = Desktop {
            online: true,
            info: serde_json::json!({"status":{"audio_worker":{"running":true}}}),
            ..Default::default()
        };
        assert!(!view.speaking());
        view.info["status"]["speaking"] = true.into();
        assert!(view.speaking());
        view.online = false;
        assert!(!view.speaking());
    }
}

pub(super) const ASSISTANT_TABS: &str = "assistant-tabs";

// Measure after layout, then paint behind the buttons. The hit targets stay put
// even when the library uses narrower tabs than the assistant editor.
pub(super) fn tab_glide(row: Div, position: f32, face: u32, edge: u32) -> Div {
    let pill = std::rc::Rc::new(std::cell::Cell::new(None));
    let measured = pill.clone();
    row.child(
        gpui::canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                if let Some(bounds) = pill.get() {
                    window.paint_quad(
                        gpui::fill(bounds, rgb(face))
                            .corner_radii(px(10.))
                            .border_widths(px(1.))
                            .border_color(rgb(edge)),
                    );
                }
            },
        )
        .absolute()
        .inset_0(),
    )
    .on_children_prepainted(move |children, _, _| {
        let i = position.floor() as usize + 1; // first child is the canvas
        let Some(&a) = children.get(i) else { return };
        let b = children.get(i + 1).copied().unwrap_or(a);
        let t = position.fract();
        measured.set(Some(gpui::Bounds::from_corners(
            a.origin + (b.origin - a.origin) * t,
            a.bottom_right() + (b.bottom_right() - a.bottom_right()) * t,
        )));
    })
}

// One short pointer response per window. The empty key is the navigation rail.
pub(super) struct Glide {
    pub key: gpui::SharedString,
    start: std::time::Instant,
    from: f32,
    target: f32,
    pub position: f32,
    initial_speed: f32,
    speed: f32,
}
// Analytic critically damped travel. Units are fractions of the transition, independent of refresh rate.
// A short tail removes the last fraction of a pixel before the clock sleeps.
pub(super) fn spring(t: f32, delta: f32, velocity: f32) -> (f32, f32) {
    let k = 8.;
    let b = velocity + k * delta;
    let decay = (-k * t).exp();
    let x = (delta + b * t) * decay;
    let tail = 1. - t.powi(4);
    (
        x * tail * tail,
        ((b * decay - k * x) * tail - 8. * t.powi(3) * x) * tail,
    )
}
impl Glide {
    // Keep the center on the selected row's path and release the stretch at rest.
    pub(super) fn stretch(&self) -> f32 {
        let distance = self.target - self.from;
        if distance.abs() < 1. {
            return 0.;
        }
        let t = ((self.position - self.from) / distance).clamp(0., 1.);
        4. * t * (1. - t) * (distance.abs() * 0.16).min(14.)
    }
}
impl Desktop {
    // In-page links and rail clicks follow the same committed route.
    pub(super) fn follow_navigation(
        &mut self,
        old: super::Page,
        event: &gpui::ClickEvent,
        cx: &gpui::App,
    ) {
        let next = self.page.parent();
        if self.quick || old == next {
            return;
        }
        if old == super::Page::Settings || next == super::Page::Settings {
            self.glide = None;
            return;
        }
        let index = |p| super::Page::NAV.iter().position(|&item| item == p);
        if let (Some(from), Some(to)) = (index(old), index(next)) {
            let y = self.nav_y.get();
            self.glide_to("".into(), y[from], y[to], event, cx);
        }
    }

    pub(super) fn glide_to(
        &mut self,
        key: gpui::SharedString,
        from: f32,
        target: f32,
        event: &gpui::ClickEvent,
        cx: &gpui::App,
    ) {
        let (from, speed) = self
            .glide
            .take()
            .filter(|g| g.key == key)
            .map_or((from, 0.), |g| (g.position, g.speed));
        if from != target && !matches!(event, gpui::ClickEvent::Keyboard(_)) && !cx.reduce_motion()
        {
            self.glide = Some(Glide {
                key,
                start: cx.background_executor().now(),
                from,
                target,
                position: from,
                initial_speed: speed,
                speed,
            });
        }
    }
    pub(super) fn advance_glide(&mut self, w: &gpui::Window, cx: &gpui::App) {
        let Some(g) = &mut self.glide else { return };
        let duration = match g.key.as_ref() {
            "" => 0.20,
            ASSISTANT_TABS => 0.18,
            _ => 0.16,
        };
        let t = cx
            .background_executor()
            .now()
            .duration_since(g.start)
            .as_secs_f32()
            / duration;
        if t >= 1.
            || w.last_input_was_keyboard()
            || !w.is_visible()
            || cx.reduce_motion()
            || self.overlay.is_some()
        {
            self.glide = None;
            return;
        }
        let (delta, speed) = spring(t, g.from - g.target, g.initial_speed);
        // Stay inside the switch track, tab strip or navigation rail even on a reversal.
        let position = g.target + delta;
        g.position = if g.key.is_empty() {
            let y = self.nav_y.get();
            position.clamp(y[0], y[y.len() - 1].max(y[0]))
        } else {
            position.clamp(
                0.,
                if g.key == ASSISTANT_TABS {
                    (super::profiles::assistants().count() - 1) as f32
                } else {
                    1.
                },
            )
        };
        g.speed = if g.position == position { speed } else { 0. };
    }
}
