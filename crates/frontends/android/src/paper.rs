//! The page that text is laid out on for a screen.

use noido_core::Typography;

/// A screen held upright, in mm.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Screen {
    pub width: f64,
    pub height: f64,
    /// What the camera cutout takes at the top and at the bottom.
    pub inset_top: f64,
    pub inset_bottom: f64,
}

/// The narrowest paper there is, see [`Typography::range`]. A narrower
/// screen shows it a little smaller.
const NARROWEST: f64 = 70.0;
/// On a wider screen, lines across all of it are too long to read well.
const WIDEST: f64 = 110.0;
/// The margins at the sides, and at the top and bottom.
const SIDE: f64 = 5.0;
const END: f64 = 8.0;

/// How text is laid out for `screen`: over all of it, or as a paperback on
/// a wide one.
pub fn typography_for(screen: &Screen) -> Typography {
    let mut page = Typography::pocketbook();
    let sized = |side: f64| side.is_finite() && side > 0.0;
    if !sized(screen.width) || !sized(screen.height) || screen.width > WIDEST {
        return page;
    }
    let scale = (NARROWEST / screen.width).max(1.0);
    page.width = screen.width * scale;
    page.height = screen.height * scale;
    page.left = SIDE;
    page.right = SIDE;
    page.top = END + screen.inset_top * scale;
    page.bottom = END + screen.inset_bottom * scale;
    page.fitted()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(width: f64, height: f64) -> Screen {
        Screen {
            width,
            height,
            inset_top: 0.0,
            inset_bottom: 0.0,
        }
    }

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 0.01
    }

    #[test]
    fn a_page_has_the_size_of_the_screen() {
        let page = typography_for(&screen(80.0, 160.0));
        assert!(
            near(page.width, 80.0) && near(page.height, 160.0),
            "{page:?}"
        );
        assert!(near(page.left, 5.0) && near(page.right, 5.0), "{page:?}");
        assert!(near(page.top, 8.0) && near(page.bottom, 8.0), "{page:?}");
        assert_eq!((page.size, page.leading), (11.0, 14.0));
    }

    #[test]
    fn a_narrow_screen_gets_the_narrowest_paper_in_its_own_shape() {
        let page = typography_for(&screen(35.0, 80.0));
        assert!(
            near(page.width, 70.0) && near(page.height, 160.0),
            "{page:?}"
        );
    }

    #[test]
    fn the_cutout_is_added_to_the_margins_at_the_scale_of_the_page() {
        let page = typography_for(&Screen {
            inset_top: 3.0,
            inset_bottom: 1.0,
            ..screen(35.0, 80.0)
        });
        assert!(near(page.top, 14.0) && near(page.bottom, 10.0), "{page:?}");
    }

    #[test]
    fn a_wide_screen_gets_the_paperback() {
        assert_eq!(
            typography_for(&screen(150.0, 240.0)),
            Typography::pocketbook()
        );
    }

    #[test]
    fn a_screen_without_a_size_gets_the_paperback() {
        for (width, height) in [
            (0.0, 100.0),
            (65.0, 0.0),
            (f64::NAN, 100.0),
            (65.0, f64::NAN),
        ] {
            assert_eq!(
                typography_for(&screen(width, height)),
                Typography::pocketbook()
            );
        }
    }
}
