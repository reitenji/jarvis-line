//! Window-local colors. A pending preference previews in Settings without
//! changing the appearance of a separate tray popup or the operating system.
use gpui::{Background, WindowAppearance, linear_color_stop, linear_gradient, rgb};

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
    summary_start: u32,
}

const DARK: Palette = Palette {
    ink: 0xf6f7fb,
    muted: 0xc0c4ce,
    bg: 0x202126,
    sidebar: 0x191a1f,
    panel: 0x2b2c32,
    line: 0x3b3d44,
    surface: 0x404249,
    outline: 0x51545c,
    hover: 0x51535d,
    accent: 0x83c3ff,
    primary: 0x096cde,
    primary_hover: 0x1375e7,
    selected: 0x294a70,
    track: 0x626671,
    green: 0x72e6ac,
    success: 0x19382f,
    amber: 0xffca75,
    paused: 0x47371f,
    red: 0xff9d9b,
    summary_start: 0x233f61,
};
const LIGHT: Palette = Palette {
    ink: 0x191a20,
    muted: 0x515665,
    bg: 0xf6f6f8,
    sidebar: 0xeaecef,
    panel: 0xffffff,
    line: 0xdedfe4,
    surface: 0xffffff,
    outline: 0xd2d4dc,
    hover: 0xefeff4,
    accent: 0x0057ba,
    primary: 0x0067d9,
    primary_hover: 0x005bbf,
    selected: 0xd5e8ff,
    track: 0xb2b6c1,
    green: 0x116642,
    success: 0xd7f4e5,
    amber: 0x855000,
    paused: 0xffebc7,
    red: 0xb3262b,
    summary_start: 0xd7ebff,
};

pub(super) fn gradient(degrees: f32, from: u32, to: u32) -> Background {
    linear_gradient(
        degrees,
        linear_color_stop(rgb(from), 0.),
        linear_color_stop(rgb(to), 1.),
    )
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

    pub(super) fn summary(self) -> Background {
        gradient(108., self.summary_start, self.panel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use WindowAppearance::*;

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
