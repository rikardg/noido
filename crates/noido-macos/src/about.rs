//! About noido: AppKit's own panel, with every value passed to it, so it
//! says the same in noido.app and from a bare binary, which has no
//! Info.plist.

use objc2::AnyThread;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::{
    NSAboutPanelOptionApplicationIcon, NSAboutPanelOptionApplicationName,
    NSAboutPanelOptionApplicationVersion, NSAboutPanelOptionCredits, NSAboutPanelOptionKey,
    NSAboutPanelOptionVersion, NSApplication, NSBitmapFormat, NSBitmapImageRep, NSColor,
    NSDeviceRGBColorSpace, NSFont, NSFontAttributeName, NSForegroundColorAttributeName, NSImage,
    NSLinkAttributeName, NSMutableParagraphStyle, NSParagraphStyleAttributeName, NSTextAlignment,
};
use objc2_foundation::{
    MainThreadMarker, NSAttributedString, NSDictionary, NSMutableAttributedString, NSRange, NSSize,
    NSString, NSURL,
};

/// What the panel shows that only the binary knows.
pub struct About {
    /// The full version, `0.1.0+deadbeef`: the commit after the `+`.
    pub version: &'static str,
    /// The app icon, as in the Dock.
    pub icon: Icon,
}

/// An image: straight (not premultiplied) RGBA, row by row.
pub struct Icon {
    pub rgba: Vec<u8>,
    pub width: usize,
    pub height: usize,
}

/// The repository, which the credits link to.
const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");

/// The version and the build in `full`: what is before and after the
/// `+`. No build without a commit, which the binary's build script stamps
/// as `unknown`.
fn version_and_build(full: &str) -> (&str, Option<&str>) {
    let (version, build) = full.split_once('+').unwrap_or((full, ""));
    (
        version,
        Some(build).filter(|build| !matches!(*build, "" | "unknown")),
    )
}

/// The credits' text: what noido is, its licence, and [`REPOSITORY`] last.
fn credits_text() -> String {
    format!(
        "Reader and note taker for PDFs, comics, EPUB and markdown\nLicence: {}\n{REPOSITORY}",
        env!("CARGO_PKG_LICENSE")
    )
}

/// The credits: [`credits_text`], small and centred, with the repository
/// a link. The label colour follows light and dark mode (text with no
/// colour is black in both); the panel's text view colours the link.
fn credits() -> Retained<NSAttributedString> {
    let text = NSString::from_str(&credits_text());
    let link_length = NSString::from_str(REPOSITORY).length();
    let link = NSRange::new(text.length() - link_length, link_length);
    let centred = NSMutableParagraphStyle::new();
    centred.setAlignment(NSTextAlignment::Center);
    let font = NSFont::systemFontOfSize(NSFont::smallSystemFontSize());
    // SAFETY: The names are AppKit's constants, each with a value of the
    // type it wants, and the link's range is within the text.
    #[allow(unsafe_code)]
    unsafe {
        let attributes = NSDictionary::<NSString, AnyObject>::from_slices(
            &[
                NSForegroundColorAttributeName,
                NSFontAttributeName,
                NSParagraphStyleAttributeName,
            ],
            &[
                NSColor::labelColor().as_ref(),
                font.as_ref(),
                centred.as_ref(),
            ],
        );
        let credits = NSMutableAttributedString::initWithString_attributes(
            NSMutableAttributedString::alloc(),
            &text,
            Some(&attributes),
        );
        if let Some(url) = NSURL::URLWithString(&NSString::from_str(REPOSITORY)) {
            credits.addAttribute_value_range(NSLinkAttributeName, &url, link);
        }
        Retained::into_super(credits)
    }
}

/// `icon` as an image with its own copy of the pixels, or `None` if they
/// are not as many as its size says. Not from a PNG: decoding one can load
/// a stray libpng and crash (emilk/egui#7155), so eframe avoids it too.
fn image(icon: &Icon) -> Option<Retained<NSImage>> {
    let row = icon.width.checked_mul(4)?;
    if icon.rgba.is_empty() || row.checked_mul(icon.height)? != icon.rgba.len() {
        return None;
    }
    // SAFETY: With no planes given AppKit allocates them: `height` rows of
    // `row` bytes, as many as `rgba` has, which nothing else refers to yet.
    #[allow(unsafe_code)]
    let pixels = unsafe {
        let pixels = NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bitmapFormat_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(),
            std::ptr::null_mut(),
            icon.width as isize,
            icon.height as isize,
            8,
            4,
            true,
            false,
            NSDeviceRGBColorSpace,
            NSBitmapFormat::AlphaNonpremultiplied,
            row as isize,
            32,
        )?;
        let data = pixels.bitmapData();
        if data.is_null() {
            return None;
        }
        std::ptr::copy_nonoverlapping(icon.rgba.as_ptr(), data, icon.rgba.len());
        pixels
    };
    let size = NSSize::new(icon.width as f64, icon.height as f64);
    let image = NSImage::initWithSize(NSImage::alloc(), size);
    image.addRepresentation(&pixels);
    Some(image)
}

/// The panel's values. AppKit fills in what is left out: no build when
/// there is none, and the app's own icon should noido's not become an
/// image.
fn options(about: &About) -> Retained<NSDictionary<NSAboutPanelOptionKey, AnyObject>> {
    let (version, build) = version_and_build(about.version);
    let string = |text: &str| -> Retained<AnyObject> { NSString::from_str(text).into() };
    // SAFETY: AppKit's constants.
    #[allow(unsafe_code)]
    let values: [(&NSAboutPanelOptionKey, Option<Retained<AnyObject>>); 5] = unsafe {
        [
            (NSAboutPanelOptionApplicationName, Some(string("noido"))),
            (NSAboutPanelOptionApplicationVersion, Some(string(version))),
            (NSAboutPanelOptionVersion, build.map(string)),
            (
                NSAboutPanelOptionApplicationIcon,
                image(&about.icon).map(Into::into),
            ),
            (NSAboutPanelOptionCredits, Some(credits().into())),
        ]
    };
    let (keys, values): (Vec<_>, Vec<_>) = values
        .into_iter()
        .filter_map(|(key, value)| Some((key, value?)))
        .unzip();
    NSDictionary::from_retained_objects(&keys, &values)
}

/// Shows the panel, or brings it forward.
pub(crate) fn show(mtm: MainThreadMarker, about: &About) {
    // SAFETY: Each option has a value of the type its key wants.
    #[allow(unsafe_code)]
    unsafe {
        NSApplication::sharedApplication(mtm)
            .orderFrontStandardAboutPanelWithOptions(&options(about));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 2 × 1 icon: a half-transparent dark red pixel and a blue one.
    fn about(version: &'static str) -> About {
        About {
            version,
            icon: Icon {
                rgba: vec![100, 0, 0, 128, 0, 0, 255, 255],
                width: 2,
                height: 1,
            },
        }
    }

    /// The text under `key` in `options`.
    fn text(
        options: &NSDictionary<NSAboutPanelOptionKey, AnyObject>,
        key: &NSAboutPanelOptionKey,
    ) -> Option<String> {
        let value = options.objectForKey(key)?;
        Some(value.downcast::<NSString>().unwrap().to_string())
    }

    /// The credits' attribute `name` at the UTF-16 offset `at`.
    #[allow(unsafe_code)]
    fn attribute(
        credits: &NSAttributedString,
        name: &NSString,
        at: usize,
    ) -> Option<Retained<AnyObject>> {
        // SAFETY: A null range pointer is allowed.
        unsafe { credits.attribute_atIndex_effectiveRange(name, at, std::ptr::null_mut()) }
    }

    #[test]
    fn the_commit_after_the_plus_is_the_build() {
        assert_eq!(
            version_and_build("0.1.0+3d8775b0"),
            ("0.1.0", Some("3d8775b0"))
        );
    }

    #[test]
    fn a_version_with_no_commit_has_no_build() {
        // `unknown` is what the build script stamps without one.
        for full in ["0.1.0", "0.1.0+", "0.1.0+unknown"] {
            assert_eq!(version_and_build(full), ("0.1.0", None), "{full}");
        }
    }

    #[test]
    fn the_credits_say_what_noido_is_its_licence_and_where_it_lives() {
        assert_eq!(
            credits_text(),
            "Reader and note taker for PDFs, comics, EPUB and markdown\n\
             Licence: GPL-3.0-or-later\n\
             https://github.com/rikardg/noido"
        );
    }

    #[test]
    #[allow(unsafe_code)]
    fn the_credits_link_the_repository_and_nothing_else() {
        let credits = credits();
        let text = credits.string().to_string();
        assert_eq!(text, credits_text());
        let start = text.find("https://").expect("a link in the credits");
        // ASCII, so bytes are UTF-16 units.
        assert!(text.is_ascii());
        for at in 0..text.len() {
            // SAFETY: AppKit's constant.
            let link = attribute(&credits, unsafe { NSLinkAttributeName }, at)
                .map(|url| url.downcast::<NSURL>().unwrap())
                .and_then(|url| url.absoluteString())
                .map(|url| url.to_string());
            let wanted = (at >= start).then_some("https://github.com/rikardg/noido");
            assert_eq!(link.as_deref(), wanted, "at {at}");
        }
    }

    #[test]
    #[allow(unsafe_code)]
    fn the_credits_are_centred_in_the_colour_that_follows_the_appearance() {
        let credits = credits();
        assert!(credits.length() > 0);
        for at in [0, credits.length() - 1] {
            // SAFETY: AppKit's constants.
            let (colour, style) = unsafe {
                (
                    attribute(&credits, NSForegroundColorAttributeName, at),
                    attribute(&credits, NSParagraphStyleAttributeName, at),
                )
            };
            let colour = colour.unwrap().downcast::<NSColor>().unwrap();
            assert_eq!(colour, NSColor::labelColor());
            let style = style
                .unwrap()
                .downcast::<objc2_app_kit::NSParagraphStyle>()
                .unwrap();
            assert_eq!(style.alignment(), NSTextAlignment::Center);
        }
    }

    #[test]
    #[allow(unsafe_code)]
    fn the_icon_keeps_its_size_and_pixels() {
        let image = image(&about("0.1.0").icon).expect("an image");
        assert_eq!(image.size(), NSSize::new(2.0, 1.0));
        let rep = image.representations().objectAtIndex(0);
        let rep = rep.downcast::<NSBitmapImageRep>().unwrap();
        let red = rep.colorAtX_y(0, 0).unwrap();
        // Not full red, which stays 1.0 even if taken as premultiplied.
        assert!((red.redComponent() - 100.0 / 255.0).abs() < 0.01);
        assert_eq!(red.blueComponent(), 0.0);
        assert!((red.alphaComponent() - 128.0 / 255.0).abs() < 0.01);
        let blue = rep.colorAtX_y(1, 0).unwrap();
        assert_eq!((blue.redComponent(), blue.blueComponent()), (0.0, 1.0));
        assert_eq!(blue.alphaComponent(), 1.0);
    }

    #[test]
    fn an_icon_with_too_few_pixels_is_no_image() {
        let mut icon = about("0.1.0").icon;
        icon.rgba.pop();
        assert!(image(&icon).is_none());
    }

    #[test]
    #[allow(unsafe_code)]
    fn the_options_carry_every_value() {
        let options = options(&about("0.1.0+3d8775b0"));
        // SAFETY: AppKit's constants.
        let (name, version, build, icon, credits) = unsafe {
            (
                NSAboutPanelOptionApplicationName,
                NSAboutPanelOptionApplicationVersion,
                NSAboutPanelOptionVersion,
                NSAboutPanelOptionApplicationIcon,
                NSAboutPanelOptionCredits,
            )
        };
        assert_eq!(text(&options, name).as_deref(), Some("noido"));
        assert_eq!(text(&options, version).as_deref(), Some("0.1.0"));
        assert_eq!(text(&options, build).as_deref(), Some("3d8775b0"));
        let icon = options.objectForKey(icon).expect("an icon");
        assert!(icon.downcast::<NSImage>().is_ok());
        let credits = options.objectForKey(credits).expect("credits");
        let credits = credits.downcast::<NSAttributedString>().unwrap();
        assert_eq!(credits.string().to_string(), credits_text());
    }

    #[test]
    #[allow(unsafe_code)]
    fn the_options_leave_the_build_out_when_there_is_none() {
        let options = options(&about("0.1.0+unknown"));
        // SAFETY: AppKit's constants.
        let (version, build) = unsafe {
            (
                NSAboutPanelOptionApplicationVersion,
                NSAboutPanelOptionVersion,
            )
        };
        assert_eq!(text(&options, version).as_deref(), Some("0.1.0"));
        assert_eq!(text(&options, build), None);
    }
}
