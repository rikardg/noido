//! The colours of the hits on the pages.

use eframe::egui::Color32;

/// The alpha of the fill over a match, and over the current one.
const HIGHLIGHT_ALPHA: u8 = 90;
const CURRENT_ALPHA: u8 = 140;

/// The fill over a match on the page, from the theme's warning colour.
pub fn highlight_fill(warning: Color32) -> Color32 {
    Color32::from_rgba_unmultiplied(warning.r(), warning.g(), warning.b(), HIGHLIGHT_ALPHA)
}

/// The fill over the current match, from the theme's warning colour.
pub fn current_fill(warning: Color32) -> Color32 {
    Color32::from_rgba_unmultiplied(warning.r(), warning.g(), warning.b(), CURRENT_ALPHA)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hits_use_the_warning_colour() {
        let warning = Color32::from_rgb(0xe5, 0xa5, 0x0a);
        assert_eq!(
            highlight_fill(warning),
            Color32::from_rgba_unmultiplied(0xe5, 0xa5, 0x0a, 90)
        );
        assert_eq!(
            current_fill(warning),
            Color32::from_rgba_unmultiplied(0xe5, 0xa5, 0x0a, 140)
        );
    }
}
