use super::{Desktop, controls::row, theme::gradient};
use gpui::{Animation, AnimationExt, Div, div, prelude::*, px, rgb};
use std::{f32::consts::TAU, time::Duration};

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

    pub(super) fn brand(&self) -> Div {
        row()
            .size(px(38.))
            .flex_shrink_0()
            .justify_center()
            .rounded(px(10.))
            .bg(gradient(145., 0x27bdfb, 0x1252e6))
            .child(self.wave("brand-wave", true))
    }

    pub(super) fn waveform(&self, id: &'static str) -> Div {
        self.wave(id, false)
    }

    fn wave(&self, id: &'static str, logo: bool) -> Div {
        let color = rgb(if logo { 0xffffff } else { self.palette.accent });
        let bars = move |phase| {
            let (range, scale) = if logo {
                (3..10, 0.82)
            } else {
                (0..WAVE.len(), 1.)
            };
            row()
                .justify_center()
                .gap(px(2.))
                .h(px(36.))
                .children(range.map(move |i| {
                    div()
                        .when(i == 6, |bar| bar.debug_selector(|| id.into()))
                        .rounded_full()
                        .bg(color)
                        .w(px(if logo { 2. } else { 3. }))
                        .h(px((height(i, phase) * scale).round()))
                }))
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
                    .with_max_fps(30.),
                move |container, t| container.child(bars(Some(t))),
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
