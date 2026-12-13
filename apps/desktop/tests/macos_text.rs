fn main() {
    #[cfg(target_os = "macos")]
    {
        // GPUI's fallback can measure labels even when it draws no text.
        let platform = gpui_platform::current_platform(true);
        let text = platform.text_system();
        let font_id = text.font_id(&gpui::Font::default()).unwrap();
        let glyph = gpui::RenderGlyphParams {
            font_id,
            glyph_id: text.glyph_for_char(font_id, 'J').unwrap(),
            font_size: gpui::px(15.),
            scale_factor: 2.,
            subpixel_variant: gpui::point(0, 0),
            is_emoji: false,
            subpixel_rendering: false,
            dilation: 0,
        };
        let bounds = text.glyph_raster_bounds(&glyph).unwrap();
        let (_, pixels) = text.rasterize_glyph(&glyph, bounds).unwrap();
        assert!(
            pixels.iter().any(|&alpha| alpha != 0),
            "macOS system font produced no visible pixels"
        );
    }
}
