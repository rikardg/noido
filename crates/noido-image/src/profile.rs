//! The colour profile an image carries, and its pixels in sRGB by it.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex, OnceLock};

use moxcms::{
    ColorProfile, DataColorSpace, Layout, ParsingOptions, Transform8BitExecutor, TransformOptions,
};

/// A larger profile is ignored. Its size bounds the work and the memory it
/// can take. Those for printing are the largest, with up to 3 MB.
const MAX_PROFILE_BYTES: usize = 4 * 1024 * 1024;

/// How many profiles are kept in the form used. The images of a book mostly
/// share one.
const MOST_KEPT: usize = 8;

/// How far a colour may be from itself, of 255, after a profile that is
/// sRGB: the tables of some are coarse.
const ROUNDING: u8 = 1;

/// What the numbers of a pixel are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Space {
    Grey,
    Rgb,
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
/// profile can't be used. Its alpha must not be premultiplied yet.
pub(crate) fn in_srgb(rgba: Vec<u8>, space: Space, profile: Option<&[u8]>) -> Vec<u8> {
    let turned = profile
        .and_then(|profile| KEPT.get(profile, space))
        .and_then(|to_srgb| to_srgb.turn(&rgba));
    turned.unwrap_or(rgba)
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
        let profile = ColorProfile::new_from_slice_with_options(profile, limits).ok()?;
        let (its, layout) = match space {
            Space::Grey => (DataColorSpace::Gray, Layout::Gray),
            Space::Rgb => (DataColorSpace::Rgb, Layout::Rgba),
        };
        if profile.color_space != its {
            return None;
        }
        let srgb = ColorProfile::new_srgb();
        let options = TransformOptions::default();
        let transform = profile
            .create_transform_8bit(layout, &srgb, Layout::Rgba, options)
            .ok()?;
        if space == Space::Grey {
            let mut levels = vec![0; 4 * 256];
            let grey: Vec<u8> = (0..=255).collect();
            transform.transform(&grey, &mut levels).ok()?;
            let levels = levels.as_chunks().0.to_vec();
            return Some(Self::Levels(levels).unless_same(&greys()));
        }
        Some(Self::Pixels(transform).unless_same(&some_colours()))
    }

    /// This, or that colours stay as they are, if `these` do but for a
    /// rounding: what makes a profile sRGB is what it does, as there are
    /// many of them.
    fn unless_same(self, these: &[u8]) -> Self {
        let same = |turned: Vec<u8>| {
            let mut both = turned.iter().zip(these);
            both.all(|(a, b)| a.abs_diff(*b) <= ROUNDING)
        };
        if self.turn(these).is_some_and(same) {
            return Self::AsTheyAre;
        }
        self
    }

    /// `pixels` in sRGB; `None` when they stay as they are.
    fn turn(&self, pixels: &[u8]) -> Option<Vec<u8>> {
        match self {
            Self::AsTheyAre => None,
            Self::Levels(levels) => {
                let turned = pixels.as_chunks::<4>().0.iter().flat_map(|pixel| {
                    let [r, g, b, _] = levels[usize::from(pixel[0])];
                    [r, g, b, pixel[3]]
                });
                Some(turned.collect())
            }
            Self::Pixels(transform) => {
                let mut turned = vec![0; pixels.len()];
                caught(|| transform.transform(pixels, &mut turned).ok())?;
                Some(turned)
            }
        }
    }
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
    use crate::test_util::with_app2;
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
}
