//! Window-local colors. A pending preference previews in Settings without
//! changing the appearance of a separate tray popup or the operating system.
use gpui::{Rgba, WindowAppearance, rgb, rgba};

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Palette {
    pub ink: u32,
    pub muted: u32,
    pub bg: u32,
    pub sidebar: u32,
    pub panel: u32,
    pub line: u32,
    pub surface: u32,
    pub outline: u32,
    pub hover: u32,
    pub accent: u32,
    pub primary: u32,
    pub primary_hover: u32,
    pub selected: u32,
    pub track: u32,
    pub green: u32,
    pub success: u32,
    pub amber: u32,
    pub paused: u32,
    pub red: u32,
    pub brass: u32,
    summary_fill: u32,
}

// Use graphite and porcelain for the surfaces, blue for actions and
// brass for orientation so playback, warnings and failures stay distinct.
const DARK: Palette = Palette {
    ink: 0xf8faff,
    muted: 0xc8d5ea,
    bg: 0x101820,
    sidebar: 0x060e21,
    panel: 0x192632,
    line: 0x324353,
    surface: 0x26394c,
    outline: 0x455d71,
    hover: 0x304c70,
    accent: 0x81d9ff,
    primary: 0x1672dc,
    primary_hover: 0x396dca,
    selected: 0x184d88,
    track: 0x838e95,
    green: 0x66f0c1,
    success: 0x113f38,
    amber: 0xffd085,
    paused: 0x49331b,
    red: 0xffbdb7,
    brass: super::signal::BRASS,
    summary_fill: 0x1d334f,
};
const LIGHT: Palette = Palette {
    ink: 0x10253a,
    muted: 0x273d54,
    bg: 0xf5f7f9,
    sidebar: 0xf4f9ff,
    panel: 0xffffff,
    line: 0xdbe2e9,
    surface: 0xebf0f6,
    outline: 0xc6d2df,
    hover: 0xdbeafb,
    accent: 0x003971,
    primary: 0x005ebc,
    primary_hover: 0x0355b9,
    selected: 0xc5e1ff,
    track: 0x717c83,
    green: 0x006344,
    success: 0xcff6e7,
    amber: 0x8a4000,
    paused: 0xffebc8,
    red: 0x77192d,
    brass: 0x573910,
    summary_fill: 0xdfeeff,
};

pub(super) fn rail() -> Rgba {
    rgba(0x09192edb)
}

impl Default for Palette {
    fn default() -> Self {
        DARK
    }
}

impl Palette {
    pub(super) fn resolve(preference: Option<&str>, appearance: WindowAppearance) -> Self {
        match preference {
            Some("light") => LIGHT,
            Some("dark") => DARK,
            _ => match appearance {
                WindowAppearance::Light | WindowAppearance::VibrantLight => LIGHT,
                WindowAppearance::Dark | WindowAppearance::VibrantDark => DARK,
            },
        }
    }

    pub(super) fn dark(self) -> bool {
        self == DARK
    }
    // The pane behind text stays opaque. Only window chrome admits the backdrop.
    pub(super) fn chrome(self) -> Rgba {
        rgba((self.bg << 8) | 0xe6)
    }
    pub(super) fn summary(self) -> Rgba {
        rgb(self.summary_fill)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use WindowAppearance::*;

    #[test]
    fn status_text_actions_and_switches_keep_contrast_in_both_themes() {
        fn luminance(rgb: u32) -> f64 {
            let linear = |channel: u32| {
                let s = (channel & 255) as f64 / 255.;
                if s <= 0.04045 {
                    s / 12.92
                } else {
                    ((s + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * linear(rgb >> 16) + 0.7152 * linear(rgb >> 8) + 0.0722 * linear(rgb)
        }
        let check = |fg, bg, limit| {
            let (a, b) = (luminance(fg), luminance(bg));
            let ratio = (a.max(b) + 0.05) / (a.min(b) + 0.05);
            assert!(ratio >= limit, "{fg:06x} on {bg:06x} gives {ratio:.2}");
        };
        let rail = rail();
        for backdrop in [0., 1.] {
            let mix = |v: f32| ((v * rail.a + backdrop * (1. - rail.a)) * 255.).round() as u32;
            let bg = mix(rail.r) << 16 | mix(rail.g) << 8 | mix(rail.b);
            check(super::super::signal::BRIGHT, bg, 3.);
            check(0xc6d5e9, bg, 4.5);
        }
        for p in [LIGHT, DARK] {
            for (fg, bg) in [
                (0xffffff, p.primary),
                (0xffffff, p.primary_hover),
                (p.green, p.success),
                (p.amber, p.paused),
                (p.red, p.sidebar),
                (p.muted, p.panel),
                (p.accent, p.selected),
                (p.brass, p.sidebar),
                (p.muted, p.surface),
                (p.muted, p.summary_fill),
                (p.ink, p.hover),
                (p.ink, p.selected),
                (p.muted, p.sidebar),
                (p.accent, p.hover),
                (p.red, p.panel),
            ] {
                check(fg, bg, 4.5);
            }
            // Check the extremes behind the system material as well as the palette.
            let chrome = p.chrome();
            for backdrop in [0., 1.] {
                let mix =
                    |c: f32| ((c * chrome.a + backdrop * (1. - chrome.a)) * 255.).round() as u32;
                let bg = mix(chrome.r) << 16 | mix(chrome.g) << 8 | mix(chrome.b);
                for text in [p.ink, p.muted, p.brass, p.red, p.accent] {
                    check(text, bg, 4.5);
                }
            }
            check(p.track, p.panel, 3.);
            check(p.primary, p.panel, 3.);
            check(p.primary_hover, p.panel, 3.);
            check(p.accent, p.panel, 3.);
            use crate::ui::signal::*;
            for bg in [FACE, EDGE] {
                for ink in [BRIGHT, LABEL, FOREGROUND, ERROR_TEXT, BRASS] {
                    check(ink, bg, 4.5);
                }
            }
            for ink in [OUTPUT_ERROR, UNKNOWN, LISTENING, BUTTON_EDGE] {
                check(ink, FACE, 3.);
            }
            for bg in [BUTTON_HOVER, BUTTON_PRESSED] {
                check(FACE, bg, 4.5);
            }
            check(0xffffff, p.track, 3.);
        }
    }

    #[test]
    fn chrome_keeps_backdrop_visible_and_text_legible() {
        for p in [DARK, LIGHT] {
            let alpha = p.chrome().a;
            assert!((0.89..=0.91).contains(&alpha));
        }
    }

    #[test]
    fn system_tracks_both_standard_and_vibrant_appearances() {
        for (appearance, palette) in [
            (Light, LIGHT),
            (VibrantLight, LIGHT),
            (Dark, DARK),
            (VibrantDark, DARK),
        ] {
            assert_eq!(Palette::resolve(None, appearance), palette);
            assert_eq!(Palette::resolve(Some("system"), appearance), palette);
            assert_eq!(Palette::resolve(Some("light"), appearance), LIGHT);
            assert_eq!(Palette::resolve(Some("dark"), appearance), DARK);
        }
    }
}
