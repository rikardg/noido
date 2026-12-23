//! The colour profile an image carries, and its pixels in sRGB by it.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, LazyLock, Mutex, OnceLock};

use moxcms::{
    ColorProfile, DataColorSpace, Layout, ParsingOptions, Transform8BitExecutor, TransformOptions,
};

/// A larger profile is ignored. Its size bounds the work and the memory it
/// can take. Those for printing are the largest, with up to 3 MB.
pub(crate) const MAX_PROFILE_BYTES: usize = 4 * 1024 * 1024;

/// How many profiles are kept in the form used. The images of a book mostly
/// share one.
const MOST_KEPT: usize = 8;

/// How far a colour may be from itself, of 255, after a profile that is
/// sRGB: the tables of some are coarse.
const ROUNDING: u8 = 1;

/// How many bytes of an image are turned at a time: whole pixels, and far
/// more than are turned at once with SIMD, so that what is left over for
/// other code is left at the end of the image alone.
const PIECE: usize = 64 * 1024;

/// What the numbers of a pixel are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Space {
    Grey,
    Rgb,
    /// Four inks, 255 where one is solid.
    Cmyk,
}

/// How the colours of a profile become sRGB.
pub(crate) enum ToSrgb {
    /// They are sRGB.
    AsTheyAre,
    /// By a grey level's own.
    Levels(Vec<[u8; 4]>),
    /// Four channels to RGBA.
    Pixels(Arc<Transform8BitExecutor>),
}

/// `rgba`, an image whose colours are in `space`, grey ones as RGB too, in
/// sRGB by the `profile` it carries. As it is without one, or when the
/// profile can't be used; `None` when that shows only half way. Its alpha
/// must not be premultiplied yet.
pub(crate) fn in_srgb(mut rgba: Vec<u8>, space: Space, profile: Option<&[u8]>) -> Option<Vec<u8>> {
    if let Some(to_srgb) = profile.and_then(|profile| KEPT.get(profile, space)) {
        to_srgb.turn(&mut rgba)?;
    }
    Some(rgba)
}

/// A CMYK JPEG's pixels as RGBA in sRGB, by the `profile` it carries, or in
/// the colours typical inks have on paper: by the profile hayro uses for a
/// PDF's, so a comic looks the same as both. The JPEG has its inks the
/// other way round, 0 where one is solid, as Adobe's programs write them.
pub(crate) fn inks_in_srgb(mut inks: Vec<u8>, profile: Option<&[u8]>) -> Option<Vec<u8>> {
    static TYPICAL: LazyLock<Option<ToSrgb>> = LazyLock::new(|| {
        let profile = include_bytes!("../assets/CGATS001Compat-v2-micro.icc");
        ToSrgb::new(profile, Space::Cmyk)
    });
    for ink in &mut inks {
        *ink = 255 - *ink;
    }
    let its_own = profile.and_then(|profile| KEPT.get(profile, Space::Cmyk));
    match &its_own {
        Some(to_srgb) => to_srgb.turn(&mut inks)?,
        None => TYPICAL.as_ref()?.turn(&mut inks)?,
    }
    Some(inks)
}

impl ToSrgb {
    /// What `profile` does to colours in `space`; `None` when it is for
    /// others, or broken.
    fn new(profile: &[u8], space: Space) -> Option<Self> {
        let limits = ParsingOptions {
            max_profile_size: MAX_PROFILE_BYTES + 1,
            max_allowed_clut_size: MAX_PROFILE_BYTES,
            ..Default::default()
        };
        let profile = with_tags_used(profile)?;
        let profile = ColorProfile::new_from_slice_with_options(&profile, limits).ok()?;
        let (its, layout) = match space {
            Space::Grey => (DataColorSpace::Gray, Layout::Gray),
            Space::Rgb => (DataColorSpace::Rgb, Layout::Rgba),
            // Four channels, whatever they are.
            Space::Cmyk => (DataColorSpace::Cmyk, Layout::Rgba),
        };
        if profile.color_space != its {
            return None;
        }
        let srgb = ColorProfile::new_srgb();
        let options = TransformOptions {
            // Its curves count, whatever standard one it names.
            allow_use_cicp_transfer: false,
            ..Default::default()
        };
        let transform = profile
            .create_transform_8bit(layout, &srgb, Layout::Rgba, options)
            .ok()?;
        // Each is tried first: one that fails is not to do so half way
        // through an image.
        match space {
            Space::Grey => {
                let mut levels = vec![0; 4 * 256];
                let grey: Vec<u8> = (0..=255).collect();
                transform.transform(&grey, &mut levels).ok()?;
                Self::Levels(levels.as_chunks().0.to_vec()).unless_same(&greys())
            }
            Space::Rgb => Self::Pixels(transform).unless_same(&some_colours()),
            Space::Cmyk => {
                let to_srgb = Self::Pixels(transform);
                to_srgb.turn(&mut some_inks())?;
                Some(to_srgb)
            }
        }
    }

    /// This, or that colours stay as they are, if `these` do but for a
    /// rounding: what makes a profile sRGB is what it does, as there are
    /// many of them. `None` when it fails.
    fn unless_same(self, these: &[u8]) -> Option<Self> {
        let mut turned = these.to_vec();
        self.turn(&mut turned)?;
        let mut both = turned.iter().zip(these);
        let same = both.all(|(a, b)| a.abs_diff(*b) <= ROUNDING);
        Some(if same { Self::AsTheyAre } else { self })
    }

    /// Turns `pixels` into sRGB where they are, as a second buffer for a
    /// large image would be another 128 MB. `None` when it fails: they are
    /// then of no use, as some may have been turned.
    fn turn(&self, pixels: &mut [u8]) -> Option<()> {
        match self {
            Self::AsTheyAre => {}
            Self::Levels(levels) => {
                for pixel in pixels.as_chunks_mut::<4>().0 {
                    let [r, g, b, _] = levels[usize::from(pixel[0])];
                    pixel[..3].copy_from_slice(&[r, g, b]);
                }
            }
            Self::Pixels(transform) => {
                // moxcms refuses such a length: here before any is turned.
                if !pixels.len().is_multiple_of(4) {
                    return None;
                }
                let mut turned = vec![0; pixels.len().min(PIECE)];
                caught(|| {
                    pixels.chunks_mut(PIECE).try_for_each(|piece| {
                        let turned = &mut turned[..piece.len()];
                        transform.transform(piece, turned).ok()?;
                        piece.copy_from_slice(turned);
                        Some(())
                    })
                })?;
            }
        }
        Some(())
    }
}

/// The tags of a profile that its colours are turned by.
const TAGS_USED: [&[u8; 4]; 10] = [
    b"rXYZ", b"gXYZ", b"bXYZ", b"rTRC", b"gTRC", b"bTRC", b"kTRC", b"wtpt", b"chad", b"A2B0",
];

/// `profile` with each of [`TAGS_USED`] once and no other. moxcms reads
/// every tag there is, and many can share their bytes, each a copy: names
/// in thousands of languages took gigabytes.
fn with_tags_used(profile: &[u8]) -> Option<Vec<u8>> {
    let mut profile = profile.to_vec();
    let count = u32::from_be_bytes(*profile.get(128..)?.first_chunk()?) as usize;
    let table = profile.get_mut(132..)?.get_mut(..count.checked_mul(12)?)?;
    let mut left = TAGS_USED.to_vec();
    for entry in table.chunks_mut(12) {
        match left.iter().position(|&tag| entry.starts_with(tag)) {
            Some(at) => {
                left.swap_remove(at);
            }
            // A name moxcms doesn't know, so it passes over it.
            None => entry[..4].fill(0),
        }
    }
    Some(profile)
}

/// Every grey, as RGBA.
fn greys() -> Vec<u8> {
    (0..=255)
        .flat_map(|level| [level, level, level, 255])
        .collect()
}

/// Every grey, and colours from all over the RGB cube, as RGBA.
fn some_colours() -> Vec<u8> {
    let step = |n: usize| (n * 255 / 8) as u8;
    let cube = (0..9 * 9 * 9).flat_map(|n| [step(n % 9), step(n / 9 % 9), step(n / 81), 255]);
    greys().into_iter().chain(cube).collect()
}

/// Colours from all over what four inks make.
fn some_inks() -> Vec<u8> {
    let step = |n: usize| (n % 9 * 255 / 8) as u8;
    let all = (0..9usize.pow(4)).flat_map(|n| [1, 9, 81, 729].map(|by| step(n / by)));
    all.collect()
}

/// What `make` gives, or `None` when it panics: a profile may be anything.
fn caught<T>(make: impl FnOnce() -> Option<T>) -> Option<T> {
    catch_unwind(AssertUnwindSafe(make)).ok().flatten()
}

/// What was made of the last profiles seen, the last used at the end.
struct Kept {
    held: Mutex<Vec<Entry>>,
    /// Profiles made, for the tests.
    #[cfg(test)]
    made: std::sync::atomic::AtomicUsize,
}

/// What was made of a profile: `None` when it can't be used.
type Made = OnceLock<Option<Arc<ToSrgb>>>;

struct Entry {
    profile: Box<[u8]>,
    space: Space,
    /// Made outside the lock, by one thread: the others that need it wait.
    to_srgb: Arc<Made>,
}

/// Those of the whole program.
static KEPT: Kept = Kept::new();

impl Kept {
    const fn new() -> Self {
        Kept {
            held: Mutex::new(Vec::new()),
            #[cfg(test)]
            made: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    /// What `profile` does to colours in `space`, if it can be used.
    fn get(&self, profile: &[u8], space: Space) -> Option<Arc<ToSrgb>> {
        if profile.len() > MAX_PROFILE_BYTES {
            return None;
        }
        let to_srgb = self.entry(profile, space);
        to_srgb
            .get_or_init(|| {
                #[cfg(test)]
                self.made.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                caught(|| ToSrgb::new(profile, space)).map(Arc::new)
            })
            .clone()
    }

    /// Where what is made of `profile` is, or will be.
    fn entry(&self, profile: &[u8], space: Space) -> Arc<Made> {
        let mut held = self.held.lock().unwrap_or_else(|e| e.into_inner());
        let is_it = |entry: &Entry| entry.space == space && *entry.profile == *profile;
        let entry = match held.iter().position(is_it) {
            Some(at) => held.remove(at),
            None => {
                if held.len() == MOST_KEPT {
                    held.remove(0);
                }
                Entry {
                    profile: profile.into(),
                    space,
                    to_srgb: Arc::default(),
                }
            }
        };
        let to_srgb = entry.to_srgb.clone();
        held.push(entry);
        to_srgb
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{jpeg_of_inks, with_app2};
    use crate::{decode, decode_at_least, decode_whole};
    use image::{ExtendedColorType, ImageEncoder};
    use std::sync::atomic::Ordering;

    fn p3() -> Vec<u8> {
        ColorProfile::new_display_p3().encode().unwrap()
    }

    fn png(pixel: &[u8], color: ExtendedColorType, profile: Option<Vec<u8>>) -> Vec<u8> {
        let mut out = Vec::new();
        let mut encoder = image::codecs::png::PngEncoder::new(&mut out);
        if let Some(profile) = profile {
            encoder.set_icc_profile(profile).unwrap();
        }
        encoder.write_image(pixel, 1, 1, color).unwrap();
        out
    }

    /// A 16 x 16 JPEG of one colour.
    fn jpeg(pixel: &[u8], color: ExtendedColorType) -> Vec<u8> {
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 100)
            .write_image(&pixel.repeat(256), 16, 16, color)
            .unwrap();
        out
    }

    /// `profile` as the parts of it in a JPEG: number, count, and bytes.
    fn part(number: u8, count: u8, profile: &[u8]) -> Vec<u8> {
        [b"ICC_PROFILE\0", &[number, count][..], profile].concat()
    }

    fn jpeg_in(pixel: &[u8], color: ExtendedColorType, profile: &[u8]) -> Vec<u8> {
        with_app2(&jpeg(pixel, color), &[part(1, 1, profile)])
    }

    #[track_caller]
    fn assert_near(image: &image::RgbaImage, want: [u8; 4], by: u8) {
        let got = image.get_pixel(0, 0).0;
        let near = got.iter().zip(want).all(|(&g, w)| g.abs_diff(w) <= by);
        assert!(near, "{got:?} is not {want:?}");
    }

    #[test]
    fn a_png_in_display_p3_or_adobe_rgb_is_shown_in_srgb() {
        let adobe = ColorProfile::new_adobe_rgb().encode().unwrap();
        for (profile, want) in [(p3(), [215, 93, 31]), (adobe, [227, 100, 42])] {
            let [r, g, b] = want;
            let opaque = png(
                &[200, 100, 50],
                ExtendedColorType::Rgb8,
                Some(profile.clone()),
            );
            assert_near(&decode(&opaque).unwrap(), [r, g, b, 255], 1);
            // Turned first, premultiplied after.
            let data = png(
                &[200, 100, 50, 128],
                ExtendedColorType::Rgba8,
                Some(profile),
            );
            assert_near(&decode(&data).unwrap(), [r / 2, g / 2, b / 2, 128], 1);
        }
    }

    #[test]
    fn a_jpeg_in_display_p3_has_its_colours_at_any_size() {
        let data = jpeg_in(&[200, 100, 50], ExtendedColorType::Rgb8, &p3());
        for image in [
            decode(&data),
            decode_at_least(&data, 2, 2),
            // What is left for the few that libjpeg-turbo doesn't take.
            decode_whole(&data),
        ] {
            assert_near(&image.unwrap(), [215, 93, 31, 255], 3);
        }
    }

    #[test]
    fn a_profile_that_names_another_curve_is_used_by_its_own() {
        let mut named = ColorProfile::new_display_p3();
        named.cicp.as_mut().unwrap().transfer_characteristics =
            moxcms::TransferCharacteristics::Smpte2084;
        let named = named.encode().unwrap();
        assert!(tags(&named).contains(&&b"cicp"[..]));
        let data = png(&[200, 100, 50], ExtendedColorType::Rgb8, Some(named));
        assert_near(&decode(&data).unwrap(), [215, 93, 31, 255], 1);
    }

    #[test]
    fn a_grey_image_has_the_levels_of_its_profile() {
        let grey = ColorProfile::new_gray_with_gamma(1.8).encode().unwrap();
        for (level, want) in [(0, 0), (64, 81), (128, 146), (200, 210), (255, 255)] {
            let want = [want, want, want, 255];
            let data = png(&[level], ExtendedColorType::L8, Some(grey.clone()));
            assert_near(&decode(&data).unwrap(), want, 1);
            let data = jpeg_in(&[level], ExtendedColorType::L8, &grey);
            assert_near(&decode(&data).unwrap(), want, 2);
        }
    }

    #[test]
    fn pixels_are_turned_where_they_are() {
        let grey = ColorProfile::new_gray_with_gamma(1.8).encode().unwrap();
        for (space, profile) in [(Space::Rgb, p3()), (Space::Grey, grey)] {
            let pixels = [200, 100, 50, 255].repeat(100_000);
            let at = pixels.as_ptr();
            let turned = in_srgb(pixels, space, Some(&profile)).unwrap();
            assert_ne!(turned[0], 200, "{space:?}");
            assert_eq!(turned.as_ptr(), at, "{space:?}");
        }
        let inks = vec![90; 4 * 100_000];
        let at = inks.as_ptr();
        let turned = inks_in_srgb(inks, None).unwrap();
        assert_eq!(turned.as_ptr(), at);
    }

    /// The transform moxcms makes of an RGB or a CMYK profile.
    fn transform(profile: &[u8]) -> Arc<Transform8BitExecutor> {
        let profile = ColorProfile::new_from_slice(profile).unwrap();
        let (srgb, options) = (ColorProfile::new_srgb(), TransformOptions::default());
        profile
            .create_transform_8bit(Layout::Rgba, &srgb, Layout::Rgba, options)
            .unwrap()
    }

    #[test]
    fn pixels_turned_in_pieces_are_as_if_turned_at_once() {
        for profile in [
            p3(),
            include_bytes!("../assets/CGATS001Compat-v2-micro.icc").to_vec(),
        ] {
            let transform = transform(&profile);
            for pixels in [0, 1, 7, PIECE / 4 - 1, PIECE / 4, 2 * PIECE / 4 + 13] {
                let mut seed = 1u32;
                let noise = (0..4 * pixels).map(|_| {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    (seed >> 24) as u8
                });
                let mut turned: Vec<u8> = noise.collect();
                let mut at_once = vec![0; turned.len()];
                transform.transform(&turned, &mut at_once).unwrap();
                ToSrgb::Pixels(transform.clone()).turn(&mut turned).unwrap();
                assert!(turned == at_once, "{pixels} pixels");
            }
        }
    }

    #[test]
    fn an_image_is_not_left_turned_in_part() {
        struct Panics;
        impl moxcms::TransformExecutor<u8> for Panics {
            fn transform(&self, from: &[u8], to: &mut [u8]) -> Result<(), moxcms::CmsError> {
                assert!(!from.contains(&9), "a panic for the test");
                to.fill(1);
                Ok(())
            }
        }
        let to_srgb = ToSrgb::Pixels(Arc::new(Panics));
        let mut pixels = vec![7; 3 * PIECE];
        assert!(to_srgb.turn(&mut pixels).is_some());
        assert!(pixels == vec![1; 3 * PIECE]);
        pixels[2 * PIECE] = 9;
        assert!(to_srgb.turn(&mut pixels).is_none(), "it is said to be fine");
        // Nor begun, for one that isn't whole pixels.
        let mut pixels = vec![7; PIECE + 3];
        assert!(to_srgb.turn(&mut pixels).is_none());
        assert!(pixels == vec![7; PIECE + 3]);
        // One that fails is ignored, before any image.
        assert!(to_srgb.unless_same(&[9; 4]).is_none());
    }

    #[test]
    fn an_image_in_srgb_is_as_without_a_profile() {
        let srgb = ColorProfile::new_srgb().encode().unwrap();
        let noise = image::RgbaImage::from_fn(64, 64, |x, y| {
            image::Rgba([x * 4, y * 4, (x * y) % 256, 255 - x].map(|c| c as u8))
        });
        let encoded = |profile: Option<&Vec<u8>>| {
            let mut out = Vec::new();
            let mut encoder = image::codecs::png::PngEncoder::new(&mut out);
            if let Some(profile) = profile {
                encoder.set_icc_profile(profile.clone()).unwrap();
            }
            let color = ExtendedColorType::Rgba8;
            encoder.write_image(&noise, 64, 64, color).unwrap();
            decode(&out).unwrap()
        };
        assert!(encoded(Some(&srgb)) == encoded(None));
        assert!(encoded(Some(&p3())) != encoded(None));
    }

    #[test]
    fn a_profile_in_parts_is_put_together() {
        let profile = p3();
        let (a, b) = profile.split_at(200);
        let plain = jpeg(&[200, 100, 50], ExtendedColorType::Rgb8);
        let (first, second) = (part(1, 2, a), part(2, 2, b));
        let turned = [215, 93, 31, 255];
        let as_it_is = [200, 100, 50, 255];
        for (parts, want) in [
            (vec![first.clone(), second.clone()], turned),
            (vec![second.clone(), first.clone()], turned),
            (vec![first.clone()], as_it_is),
            (vec![second.clone()], as_it_is),
            (vec![first.clone(), first, second], as_it_is),
        ] {
            assert_near(&decode(&with_app2(&plain, &parts)).unwrap(), want, 3);
        }
    }

    #[test]
    fn a_profile_that_cannot_be_used_is_ignored() {
        let grey = ColorProfile::new_gray_with_gamma(1.8).encode().unwrap();
        let cmyk = include_bytes!("../assets/CGATS001Compat-v2-micro.icc").to_vec();
        let mut large = p3();
        large.resize(MAX_PROFILE_BYTES + 1, 0);
        for profile in [
            grey,
            cmyk,
            large,
            p3()[..300].to_vec(),
            vec![7; 500],
            vec![0],
        ] {
            let data = png(&[200, 100, 50], ExtendedColorType::Rgb8, Some(profile));
            assert_near(&decode(&data).unwrap(), [200, 100, 50, 255], 0);
        }
        let data = png(&[90], ExtendedColorType::L8, Some(p3()));
        assert_near(&decode(&data).unwrap(), [90, 90, 90, 255], 0);
    }

    /// `len` bytes of nothing for a profile, which pack to a thousandth.
    #[test]
    fn a_profile_is_not_unpacked_far_past_the_limit() {
        let unpacked = |len: usize| {
            let data = png(&[90], ExtendedColorType::L8, Some(vec![0; len]));
            assert!(data.len() < len / 100, "{} bytes", data.len());
            assert_near(&decode(&data).unwrap(), [90, 90, 90, 255], 0);
            let (_, profile) = crate::orientation_and_profile(&data);
            profile.map(|profile| profile.len())
        };
        assert_eq!(unpacked(MAX_PROFILE_BYTES), Some(MAX_PROFILE_BYTES));
        assert_eq!(unpacked(8 * MAX_PROFILE_BYTES), None);
    }

    /// Text of all kinds is kept in a header, from comments to how a
    /// picture was made, so there can be much of it.
    #[test]
    fn a_png_with_much_text_and_a_profile_is_drawn_by_it() {
        let mut large = p3();
        large.resize(MAX_PROFILE_BYTES, 0);
        let plain = png(&[200, 100, 50], ExtendedColorType::Rgb8, Some(large));
        let text = [b"tEXtComment\0", &vec![b'a'; 20 << 20][..]].concat();
        let len = (text.len() as u32 - 4).to_be_bytes();
        let chunk = [
            &len,
            &text[..],
            &crate::test_util::crc32(&text).to_be_bytes(),
        ]
        .concat();
        let idat = plain.windows(4).position(|w| w == b"IDAT").unwrap() - 4;
        // Before the profile, right after the header, and after it.
        for at in [33, idat] {
            let mut data = plain.clone();
            data.splice(at..at, chunk.repeat(2));
            assert_eq!(crate::dimensions(&data), Some((1, 1)));
            assert_near(&decode(&data).unwrap(), [215, 93, 31, 255], 1);
        }
    }

    #[test]
    fn what_was_made_of_a_profile_is_kept_for_the_last_few() {
        let kept = Kept::new();
        let made = || kept.made.swap(0, Ordering::SeqCst);
        let mut gamma = 1.0;
        // Each made once: they carry the time they were made.
        let profiles = [(); MOST_KEPT + 1].map(|()| {
            gamma += 0.1;
            ColorProfile::new_gray_with_gamma(gamma).encode().unwrap()
        });
        let get = |n: usize| kept.get(&profiles[n], Space::Grey).is_some();
        // From many threads at once, it is made by one.
        std::thread::scope(|s| {
            for _ in 0..8 {
                s.spawn(|| assert!(get(0)));
            }
        });
        assert_eq!(made(), 1);
        // One that is broken is remembered too, and so is one for others.
        for _ in 0..2 {
            assert!(kept.get(&[7; 500], Space::Rgb).is_none());
            assert!(kept.get(&profiles[0], Space::Rgb).is_none());
        }
        assert_eq!(made(), 2);
        assert!((0..MOST_KEPT).all(get));
        assert_eq!(made(), MOST_KEPT - 1);
        // The first is the last used now, so the next takes the second's
        // place.
        assert!(get(0) && get(MOST_KEPT) && get(0));
        assert_eq!(made(), 1);
        assert!(get(1));
        assert_eq!(made(), 1);
        assert_eq!(kept.held.lock().unwrap().len(), MOST_KEPT);
    }

    /// A CMYK profile for printing by which paper is white, cyan ink is red
    /// and any other is black.
    fn red_for_cyan() -> Vec<u8> {
        let tag = {
            // Tables of 8 bits, from 4 inks to 3 of Lab, 2 points a side.
            let mut tag = b"mft1\0\0\0\0\x04\x03\x02\0".to_vec();
            for n in [1, 0, 0, 0, 1, 0, 0, 0, 1u32] {
                tag.extend((n << 16).to_be_bytes());
            }
            let straight: Vec<u8> = (0..=255).collect();
            tag.extend(straight.repeat(4));
            for inks in 0..16 {
                // The first ink is the slowest to change.
                tag.extend(match inks {
                    0 => [255, 128, 128],
                    0b1000 => [138, 208, 195],
                    _ => [0, 128, 128],
                });
            }
            tag.extend(straight.repeat(3));
            tag
        };
        let mut out = vec![0; 128];
        out[8..12].copy_from_slice(&[2, 0x40, 0, 0]);
        out[12..24].copy_from_slice(b"prtrCMYKLab ");
        out[36..40].copy_from_slice(b"acsp");
        for (at, n) in [(68, 0xf6d6u32), (72, 0x10000), (76, 0xd32d)] {
            out[at..at + 4].copy_from_slice(&n.to_be_bytes());
        }
        out.extend(1u32.to_be_bytes());
        out.extend(b"A2B0");
        out.extend(144u32.to_be_bytes());
        out.extend((tag.len() as u32).to_be_bytes());
        out.extend(tag);
        let len = out.len() as u32;
        out[..4].copy_from_slice(&len.to_be_bytes());
        out
    }

    /// The names of the tags in `profile`.
    fn tags(profile: &[u8]) -> Vec<&[u8]> {
        let count = u32::from_be_bytes(profile[128..132].try_into().unwrap());
        let tags = profile[132..].as_chunks::<12>().0;
        tags.iter().take(count as usize).map(|t| &t[..4]).collect()
    }

    #[test]
    fn a_tag_is_read_once_and_only_if_it_is_used() {
        let mut profile = red_for_cyan();
        let entry = profile[132..144].to_vec();
        let count = 1000u32;
        profile[128..132].copy_from_slice(&(2 * count + 1).to_be_bytes());
        for name in [b"A2B0", b"desc"] {
            let again = [name, &entry[4..]].concat().repeat(count as usize);
            profile.splice(144..144, again);
        }
        let read = with_tags_used(&profile).unwrap();
        let used = |tag: &&[u8]| !tag.iter().all(|&b| b == 0);
        assert_eq!(
            tags(&read).into_iter().filter(used).collect::<Vec<_>>(),
            [b"A2B0"]
        );
        assert_eq!(read.len(), profile.len(), "the tags are where they were");
        // One whose tags are said to go on past its end.
        profile.truncate(1000);
        assert!(with_tags_used(&profile).is_none());
        assert!(with_tags_used(&[7; 100]).is_none());
    }

    #[test]
    fn a_cmyk_jpeg_has_the_colours_of_its_own_inks() {
        for stored_as in [mozjpeg::ColorSpace::JCS_CMYK, mozjpeg::ColorSpace::JCS_YCCK] {
            for (inks, want) in [
                ([255, 0, 0, 0], [255, 0, 0, 255]),
                ([0, 0, 0, 0], [255, 255, 255, 255]),
                ([0, 0, 0, 255], [0, 0, 0, 255]),
            ] {
                let plain = jpeg_of_inks(16, 16, inks, stored_as);
                let data = with_app2(&plain, &[part(1, 1, &red_for_cyan())]);
                assert_near(&decode(&data).unwrap(), want, 12);
                assert_near(&decode_at_least(&data, 2, 2).unwrap(), want, 12);
            }
        }
    }

    #[test]
    fn a_cmyk_jpeg_with_a_profile_that_cannot_be_used_has_typical_inks() {
        let cyan = jpeg_of_inks(16, 16, [255, 0, 0, 0], mozjpeg::ColorSpace::JCS_CMYK);
        let typical = decode(&cyan).unwrap();
        for profile in [p3(), red_for_cyan()[..500].to_vec(), vec![7; 500]] {
            let data = with_app2(&cyan, &[part(1, 1, &profile)]);
            assert!(decode(&data).unwrap() == typical);
        }
    }
}
