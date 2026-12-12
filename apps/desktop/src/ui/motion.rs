use super::{Desktop, controls::row};
use gpui::{Animation, AnimationExt, Div, RenderImage, div, img, prelude::*, px, rgb};
use std::{
    f32::consts::TAU,
    sync::{Arc, OnceLock},
    time::Duration,
};

// Use the same artwork as the original Mac setup and settings windows. Embed
// it so portable copies and the first frame never depend on a resource path.
const BRAND_SIZE: f32 = 38.;
fn artwork(scale: f32) -> Arc<RenderImage> {
    // Downsample once per display scale. GPU minification alone skips the
    // fine gold strokes at 1x. The cache covers 100% through 400% in 25% steps.
    static CACHE: [OnceLock<Arc<RenderImage>>; 13] = [const { OnceLock::new() }; 13];
    let step = (scale * 4.).round().clamp(4., 16.) as usize;
    Arc::clone(CACHE[step - 4].get_or_init(|| {
        let size = (BRAND_SIZE * step as f32 / 4.).round() as u32;
        let bytes = include_bytes!("../../../macos/JarvisLine/Resources/BrandMark.png");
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
        let color = rgb(self.palette.accent);
        let bars = move |phase| {
            let (range, scale) = if compact {
                (4..9, 0.45)
            } else {
                (0..WAVE.len(), 1.)
            };
            row()
                .justify_center()
                .gap(px(if compact { 1. } else { 2. }))
                .h(px(if compact { 16. } else { 36. }))
                .children(range.map(move |i| {
                    div()
                        .when(i == 6, |bar| bar.debug_selector(|| id.into()))
                        .rounded_full()
                        .bg(color)
                        .w(px(if compact { 2. } else { 3. }))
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
    fn brand_is_sampled_at_the_header_size_instead_of_skipping_fine_details() {
        for (scale, size) in [(1., 38), (1.25, 48), (1.5, 57), (2., 76)] {
            let icon = artwork(scale);
            assert_eq!(icon.as_bytes(0).unwrap().len(), size * size * 4);
            assert!(Arc::ptr_eq(&icon, &artwork(scale)));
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
