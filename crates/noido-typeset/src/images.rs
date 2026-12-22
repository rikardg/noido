//! The pictures of a book: where to find them and how big they are drawn.

use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

use image::RgbaImage;
use noido_engine::PdfBytes;

/// Points to a CSS pixel.
const POINT: f32 = 0.75;

/// One image of a book, by the order its size was first read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ImageId(u32);

#[cfg(test)]
impl ImageId {
    pub(crate) fn test(n: u32) -> Self {
        ImageId(n)
    }
}

/// An image and its size in pixels.
type Sized = (ImageId, (u32, u32));

/// What the cache of pixels may hold, in bytes of pixels.
const CACHE_BYTES: usize = 64 * 1024 * 1024;

/// A cached image: a decoded one (the whole image), or one resized to a
/// width and height.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Key {
    Decoded(ImageId),
    Sized(ImageId, u32, u32),
}

/// What is kept of the pictures drawn: decoded and resized images
/// together, the least recently used out first.
struct Cache {
    /// `None` is a decode that failed, remembered. The `u64` is the
    /// last use.
    held: HashMap<Key, (Option<Arc<RgbaImage>>, u64)>,
    clock: u64,
    bytes: usize,
    /// What it may hold, in bytes of pixels.
    budget: usize,
    /// The decodes under way, by image: whoever finds one waits on it
    /// instead of decoding again. Made outside the lock the cache is
    /// under, so that a slow decode holds up only those who want its
    /// image.
    deciding: HashMap<ImageId, Arc<Decoding>>,
}

/// A decode that one thread makes and the others wait for.
type Decoding = OnceLock<Option<Arc<RgbaImage>>>;

impl Default for Cache {
    fn default() -> Self {
        Cache::with_budget(CACHE_BYTES)
    }
}

impl Cache {
    fn with_budget(budget: usize) -> Self {
        Cache {
            held: HashMap::new(),
            clock: 0,
            bytes: 0,
            budget,
            deciding: HashMap::new(),
        }
    }

    fn get(&mut self, key: Key) -> Option<Option<Arc<RgbaImage>>> {
        self.clock += 1;
        let clock = self.clock;
        let (image, used) = self.held.get_mut(&key)?;
        *used = clock;
        Some(image.clone())
    }

    fn put(&mut self, key: Key, image: Option<Arc<RgbaImage>>) {
        self.clock += 1;
        self.bytes += image.as_ref().map_or(0, |i| bytes_of(i));
        // A key put again is counted once: the old image's bytes go.
        if let Some((Some(old), _)) = self.held.insert(key, (image, self.clock)) {
            self.bytes -= bytes_of(&old);
        }
        // The newest stays, even alone over the limit.
        while self.bytes > self.budget && self.held.len() > 1 {
            let oldest = self
                .held
                .iter()
                .min_by_key(|(_, (_, used))| *used)
                .map(|(key, _)| *key);
            if let Some((Some(gone), _)) = oldest.and_then(|key| self.held.remove(&key)) {
                self.bytes -= bytes_of(&gone);
            }
        }
    }
}

fn bytes_of(image: &RgbaImage) -> usize {
    image.width() as usize * image.height() as usize * 4
}

/// Where a document's images are.
enum Source {
    /// Nowhere: text opened without a folder.
    None,
    /// In the EPUB made of these bytes, by path in the archive.
    Epub(PdfBytes),
    /// In files, by path from the markdown file's folder.
    Folder(PathBuf),
}

/// The images of a book. Sizes are read while it is laid out, the first
/// time each is asked for; pixels when a page is drawn.
pub(crate) struct Images {
    source: Source,
    /// By path in the source; `None` for an image that cannot be read.
    known: HashMap<String, Option<Sized>>,
    /// Where each image is and its size in pixels, by id.
    found: Vec<(String, (u32, u32))>,
    cache: Mutex<Cache>,
    /// Decodes made, for the tests.
    #[cfg(test)]
    pub(crate) decodes: std::sync::atomic::AtomicUsize,
    /// Stands in for reading and decoding an image, for the tests.
    #[cfg(test)]
    decoder: Mutex<Option<TestDecoder>>,
    /// Where the pixels of the last resize were read from (0 for none
    /// yet), for the tests.
    #[cfg(test)]
    resized_from: std::sync::atomic::AtomicUsize,
}

#[cfg(test)]
type TestDecoder = Arc<dyn Fn(ImageId) -> Option<RgbaImage> + Send + Sync>;

impl Images {
    /// No images: those of text opened without a folder.
    pub(crate) fn none() -> Self {
        Self::of(Source::None)
    }

    /// The images of the EPUB made of `bytes`.
    pub(crate) fn of_epub(bytes: PdfBytes) -> Self {
        Self::of(Source::Epub(bytes))
    }

    /// The images of a markdown file in `folder`.
    pub(crate) fn in_folder(folder: PathBuf) -> Self {
        Self::of(Source::Folder(folder))
    }

    fn of(source: Source) -> Self {
        Images {
            source,
            known: HashMap::new(),
            found: Vec::new(),
            cache: Mutex::default(),
            #[cfg(test)]
            decodes: Default::default(),
            #[cfg(test)]
            decoder: Mutex::new(None),
            #[cfg(test)]
            resized_from: Default::default(),
        }
    }

    /// Whether the bytes images are read from still can be. Image files
    /// are read each on its own, and one that can't be is only not drawn.
    pub(crate) fn readable(&self) -> bool {
        match &self.source {
            Source::Epub(bytes) => bytes.readable(),
            Source::None | Source::Folder(_) => true,
        }
    }

    /// The image at `path` in the source and its size in pixels; `None`
    /// when there is none, or its header cannot be read.
    pub(crate) fn size(&mut self, path: &str) -> Option<Sized> {
        if let Some(known) = self.known.get(path) {
            return *known;
        }
        let size = match &self.source {
            Source::None => None,
            Source::Epub(bytes) => noido_epub::image_size(bytes, path),
            Source::Folder(folder) => noido_image::file_size(&folder.join(path)),
        };
        let found = size.map(|size| {
            self.found.push((path.to_string(), size));
            (ImageId(self.found.len() as u32 - 1), size)
        });
        self.known.insert(path.to_string(), found);
        found
    }

    /// A mark of the image files found and their sizes, for what is laid
    /// out from them; `None` when the pages come from the document's bytes
    /// alone. A hash that changes with a Rust version costs nothing but a
    /// place looked up by its text once.
    pub(crate) fn files_mark(&self) -> Option<u64> {
        if !matches!(self.source, Source::Folder(_)) || self.found.is_empty() {
            return None;
        }
        let mut hasher = DefaultHasher::new();
        self.found.hash(&mut hasher);
        Some(hasher.finish())
    }
}

impl Images {
    /// The image drawn `width` x `height` pixels, premultiplied; `None`
    /// when it cannot be decoded, which is remembered. Decoded once,
    /// from its full resolution, however many threads ask.
    pub(crate) fn pixels(&self, id: ImageId, width: u32, height: u32) -> Option<Arc<RgbaImage>> {
        let sized = Key::Sized(id, width, height);
        let whole = {
            let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(hit) = cache.get(sized) {
                return hit;
            }
            match cache.get(Key::Decoded(id)) {
                Some(held) => held,
                None => {
                    // One thread decodes, the others wait for it, and
                    // none holds the cache meanwhile.
                    let cell = cache.deciding.entry(id).or_default().clone();
                    drop(cache);
                    cell.get_or_init(|| {
                        let made = self.decode(id).map(Arc::new);
                        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
                        cache.put(Key::Decoded(id), made.clone());
                        cache.deciding.remove(&id);
                        made
                    })
                    .clone()
                }
            }
        }?;
        if whole.dimensions() == (width, height) {
            return Some(whole);
        }
        // Read from the held decode, not a copy of it: for the largest
        // images a copy would be another 128 MB, if briefly.
        let drawn = Arc::new(self.resize(&whole, width, height));
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        // Another thread may have made it meanwhile; keep that one.
        if let Some(Some(made)) = cache.get(sized) {
            return Some(made);
        }
        cache.put(sized, Some(drawn.clone()));
        Some(drawn)
    }

    /// `source` resized to `width` x `height`, read where it is.
    fn resize(&self, source: &RgbaImage, width: u32, height: u32) -> RgbaImage {
        #[cfg(test)]
        self.resized_from.store(
            source.as_raw().as_ptr() as usize,
            std::sync::atomic::Ordering::SeqCst,
        );
        noido_image::resized_from(source, width, height)
    }

    fn decode(&self, id: ImageId) -> Option<RgbaImage> {
        #[cfg(test)]
        {
            self.decodes
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let decoder = self.decoder.lock().unwrap().clone();
            if let Some(decoder) = decoder {
                return decoder(id);
            }
        }
        let (path, size) = self.found.get(id.0 as usize)?;
        let data = match &self.source {
            Source::None => return None,
            Source::Epub(bytes) => noido_epub::image_data(bytes, path)?,
            Source::Folder(folder) => noido_image::file_data(&folder.join(path))?,
        };
        let image = noido_image::decode(&data).ok()?;
        // A file may have changed since the pages were laid out: one of
        // another size would be drawn out of shape.
        (image.dimensions() == *size).then_some(image)
    }
}

/// An image's size in points: its pixels as CSS pixels, unless the
/// `<img>` gave a width or a height (one alone keeps the aspect). `None`
/// when a side is 0.
pub(crate) fn natural(
    px: (u32, u32),
    width: Option<u32>,
    height: Option<u32>,
) -> Option<(f32, f32)> {
    if px.0 == 0 || px.1 == 0 {
        return None;
    }
    let (w, h) = (px.0 as f32, px.1 as f32);
    let (w, h) = match (width, height) {
        (Some(width), Some(height)) => (width as f32, height as f32),
        (Some(width), None) => (width as f32, width as f32 * h / w),
        (None, Some(height)) => (height as f32 * w / h, height as f32),
        (None, None) => (w, h),
    };
    Some((w * POINT, h * POINT))
}

/// `size` shrunk to fit within `max`, the aspect kept; enlarged to fill
/// it when `enlarge`.
pub(crate) fn fit(size: (f32, f32), max: (f32, f32), enlarge: bool) -> (f32, f32) {
    let (w, h) = size;
    let (across, down) = (max.0 / w, max.1 / h);
    if across.min(down) >= 1.0 && !enlarge {
        return size;
    }
    // The side that limits is the maximum itself, not a product that
    // might miss it by a rounding.
    if across <= down {
        (max.0, h * max.0 / w)
    } else {
        (w * max.1 / h, max.1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_is_three_quarters_of_a_pixel() {
        assert_eq!(natural((800, 100), None, None), Some((600.0, 75.0)));
    }

    #[test]
    fn one_attribute_keeps_the_aspect() {
        assert_eq!(natural((20, 20), Some(40), None), Some((30.0, 30.0)));
    }

    #[test]
    fn a_zero_side_has_no_size() {
        assert_eq!(natural((0, 5), None, None), None);
    }

    #[test]
    fn fit_shrinks_and_never_enlarges() {
        assert_eq!(fit((600.0, 75.0), (270.0, 434.0), false), (270.0, 33.75));
        assert_eq!(fit((15.0, 15.0), (270.0, 434.0), false), (15.0, 15.0));
    }

    fn image(side: u32) -> Option<Arc<RgbaImage>> {
        Some(Arc::new(RgbaImage::new(side, side)))
    }

    #[test]
    fn a_replaced_entry_is_counted_once() {
        let mut cache = Cache::with_budget(1000);
        let key = Key::Sized(ImageId(0), 4, 4);
        cache.put(key, image(4));
        cache.put(key, image(4));
        assert_eq!(cache.bytes, 64);
        cache.put(key, None);
        assert_eq!(cache.bytes, 0);
    }

    #[test]
    fn the_least_recently_used_goes_first_and_the_newest_stays() {
        // Each 4 x 4 image is 64 bytes; room for two.
        let mut cache = Cache::with_budget(150);
        let key = |n| Key::Sized(ImageId(n), 4, 4);
        cache.put(key(0), image(4));
        cache.put(key(1), image(4));
        // A use makes 0 newer than 1.
        assert!(cache.get(key(0)).is_some());
        cache.put(key(2), image(4));
        assert!(cache.get(key(1)).is_none(), "1 was the least recently used");
        assert!(cache.get(key(0)).is_some() && cache.get(key(2)).is_some());
        assert_eq!(cache.bytes, 128);
        // One alone over the budget is kept, and the rest go.
        cache.put(key(3), image(10));
        assert!(cache.get(key(3)).is_some());
        assert_eq!(cache.held.len(), 1);
        assert_eq!(cache.bytes, 400);
    }

    fn side(n: u32) -> RgbaImage {
        RgbaImage::new(n, n)
    }

    #[test]
    fn a_decode_in_progress_does_not_hold_the_cache() {
        use std::sync::atomic::Ordering;
        use std::sync::mpsc::channel;
        use std::time::Duration;
        let images = Images::none();
        let (entered, entered_rx) = channel();
        let (release, release_rx) = channel::<()>();
        let release_rx = Mutex::new(release_rx);
        *images.decoder.lock().unwrap() = Some(Arc::new(move |id| {
            if id == ImageId(0) {
                // The slow one: say so, and wait to be let go.
                entered.send(()).unwrap();
                release_rx.lock().unwrap().recv().unwrap();
            }
            Some(side(8))
        }));
        // Image 1 is held, whole and at a size.
        assert!(images.pixels(ImageId(1), 8, 8).is_some());
        assert!(images.pixels(ImageId(1), 4, 4).is_some());
        std::thread::scope(|s| {
            let slow: Vec<_> = (0..2)
                .map(|_| s.spawn(|| images.pixels(ImageId(0), 8, 8)))
                .collect();
            // A decode that never asked would hang the test rather than
            // fail it; the limit only stops a hang.
            entered_rx
                .recv_timeout(Duration::from_secs(30))
                .expect("the decode was not asked for");
            // Image 0 is mid-decode, so a hit, a size of the same one and a
            // decode of another image all get through, in a thread whose
            // answer is waited for: a decode holding the cache would keep
            // it waiting until the slow one is let go. The limit only
            // stops a hang.
            let (answered, answer) = channel();
            let probe_images = &images;
            s.spawn(move || {
                let hit = probe_images.pixels(ImageId(1), 4, 4).unwrap().dimensions();
                let smaller = probe_images.pixels(ImageId(1), 2, 2).unwrap().dimensions();
                let fresh = probe_images.pixels(ImageId(2), 8, 8).is_some();
                answered.send((hit, smaller, fresh)).unwrap();
            });
            let probe = answer.recv_timeout(Duration::from_secs(30));
            // Let go, and join, before deciding: a test that fails while the
            // slow decode waits would hang on the scoped thread instead. One
            // token each, so that a dedup gone wrong fails the count below
            // rather than leaving a thread here for good.
            for _ in &slow {
                release.send(()).unwrap();
            }
            for t in slow {
                assert!(t.join().unwrap().is_some());
            }
            let Ok(probe) = probe else {
                panic!("the cache was held by a decode");
            };
            assert_eq!(probe, ((4, 4), (2, 2), true));
        });
        // One decode of each image, however many asked.
        assert_eq!(images.decodes.load(Ordering::SeqCst), 3);
        assert!(images.cache.lock().unwrap().deciding.is_empty());
    }

    #[test]
    fn a_size_is_made_from_the_decode_without_copying_it() {
        let images = Images::none();
        *images.decoder.lock().unwrap() = Some(Arc::new(|_| Some(side(64))));
        let whole = images.pixels(ImageId(0), 64, 64).unwrap();
        let small = images.pixels(ImageId(0), 16, 16).unwrap();
        assert_eq!(small.dimensions(), (16, 16));
        // The resize read the held decode's own pixels, not a copy.
        assert_eq!(
            images
                .resized_from
                .load(std::sync::atomic::Ordering::SeqCst),
            whole.as_raw().as_ptr() as usize
        );
    }

    #[test]
    fn a_failed_decode_is_remembered() {
        use std::sync::atomic::Ordering;
        let images = Images::none();
        *images.decoder.lock().unwrap() = Some(Arc::new(|_| None));
        assert!(images.pixels(ImageId(0), 8, 8).is_none());
        assert!(images.pixels(ImageId(0), 4, 4).is_none());
        assert_eq!(images.decodes.load(Ordering::SeqCst), 1);
    }
}
