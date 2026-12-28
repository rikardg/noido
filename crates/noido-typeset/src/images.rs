//! The pictures of a book: where to find them and how big they are drawn.

use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender, SyncSender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use image::RgbaImage;
use noido_engine::PdfBytes;
use noido_image::FileStamp;

use crate::local::contacts_a_host;
use crate::patience::{Patience, Reading, STUCK, Silence, Stuck, read_within};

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

/// A cached image: a decoded one (the whole image, a very large JPEG at a
/// part of its size), or one resized to a width and height.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Key {
    Decoded(ImageId),
    Sized(ImageId, u32, u32),
}

/// What is kept of the pictures drawn: decoded and resized images
/// together, the least recently used out first.
struct Cache {
    /// The `u64` is the last use.
    held: HashMap<Key, (Decoded, u64)>,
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

/// What was made of an image, remembered.
#[derive(Clone)]
struct Decoded {
    /// `None` when it can't be drawn.
    image: Option<Arc<RgbaImage>>,
    /// The stamp of a file that may have been read while it was written:
    /// it was no picture, or one cut off, or its stamp was another after it
    /// was read. When it is next drawn, the file is read again if it has
    /// another stamp than this. `None` when what was read stands.
    doubted: Option<FileStamp>,
}

/// A decode that one thread makes and the others wait for.
type Decoding = OnceLock<Result<Decoded, Unread>>;

/// An image's pixels: `None` when what was read is no picture to draw,
/// and an error when it could not be read.
type Pixels = Result<Option<Arc<RgbaImage>>, Unread>;

/// An image file could not be read in full. It may be the next time: a
/// disk or a share can be away for a moment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Unread;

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

    fn get(&mut self, key: Key) -> Option<Decoded> {
        self.clock += 1;
        let clock = self.clock;
        let (image, used) = self.held.get_mut(&key)?;
        *used = clock;
        Some(image.clone())
    }

    fn put(&mut self, key: Key, image: Decoded) {
        self.clock += 1;
        self.bytes += bytes_of(&image);
        // A key put again is counted once: the old image's bytes go.
        if let Some((old, _)) = self.held.insert(key, (image, self.clock)) {
            self.bytes -= bytes_of(&old);
        }
        // The newest stays, even alone over the limit.
        while self.bytes > self.budget && self.held.len() > 1 {
            let oldest = self
                .held
                .iter()
                .min_by_key(|(_, (_, used))| *used)
                .map(|(key, _)| *key);
            if let Some((gone, _)) = oldest.and_then(|key| self.held.remove(&key)) {
                self.bytes -= bytes_of(&gone);
            }
        }
    }
}

impl Cache {
    /// The stamp of `id`'s file, if what is held to draw it from at `sized`
    /// is in doubt.
    fn doubted(&mut self, id: ImageId, sized: Key) -> Option<FileStamp> {
        let held = self.get(sized).or_else(|| self.get(Key::Decoded(id)))?;
        held.doubted
    }

    /// Lets go of all that was made of `id` when its file had the stamp
    /// `was`.
    fn forget(&mut self, id: ImageId, was: FileStamp) {
        self.held.retain(|key, (held, _)| {
            let (Key::Decoded(its) | Key::Sized(its, ..)) = *key;
            let stays = its != id || held.doubted != Some(was);
            if !stays {
                self.bytes -= bytes_of(held);
            }
            stays
        });
    }
}

fn bytes_of(decoded: &Decoded) -> usize {
    let image = decoded.image.as_ref();
    image.map_or(0, |i| i.width() as usize * i.height() as usize * 4)
}

/// Where a document's images are.
enum Source {
    /// Nowhere: text opened without a folder.
    None,
    /// In the EPUB made of these bytes, by path in the archive.
    Epub(PdfBytes),
    /// In files, by path from the markdown file's folder.
    Folder(Box<Folder>),
}

/// A read of an image file that took this long to fail was waited for. A
/// quicker one may be made again at the next draw.
const SLOW_TO_FAIL: Duration = Duration::from_millis(100);

/// How long a folder that was slow to fail is left alone, in times of what
/// the failure took: drawing pages waits for a disk that is away a fifth
/// of the time at most, whether it says no after a second or a minute.
/// Not for longer than [`LEFT_ALONE_AT_MOST`].
const LEFT_ALONE: u32 = 4;

/// The longest a folder is left alone. A clock that counts the time the
/// computer slept, as Windows' does, can say a failure took all night.
const LEFT_ALONE_AT_MOST: Duration = Duration::from_secs(5 * 60);

/// How long a window waits for image files in all, while their sizes are
/// read: a disk that is gone or slow, or a network one that hangs, must
/// not keep it from opening.
const PATIENCE: Duration = Duration::from_secs(5);

/// How long a page waits for an image file's bytes: a disk that is gone
/// must not keep the document's other pages from drawing, while one that is
/// slow, or was asleep, may take its time.
const PIXELS_PATIENCE: Patience = Patience {
    first: Duration::from_secs(15),
    quiet: Duration::from_secs(5),
    in_all: Duration::from_secs(30),
};

/// An image file's size as the disk told it: `None` for no image there, an
/// error when it could not tell.
type FileSize = io::Result<Option<(u32, u32)>>;

/// Reads an image file's size.
type ReadSize = Arc<dyn Fn(&Path) -> FileSize + Send + Sync>;

/// Reads the whole of an image file; `None` when it can't.
type ReadData = Arc<dyn Fn(&Path, &Reading) -> Option<(Vec<u8>, FileStamp)> + Send + Sync>;

/// Looks up an image file's stamp; `None` when it can't.
type ReadStamp = Arc<dyn Fn(&Path) -> Option<FileStamp> + Send + Sync>;

/// The clock.
type Now = Box<dyn Fn() -> Instant + Send + Sync>;

/// A file to read the size of, and where to tell it.
type Question = (PathBuf, SyncSender<FileSize>);

/// A markdown file's folder, and how the images named there are read.
struct Folder {
    dir: PathBuf,
    read_size: ReadSize,
    read_data: ReadData,
    read_stamp: ReadStamp,
    patience: Patience,
    /// The threads left behind in reads that never ended.
    stuck: &'static Stuck,
    /// The folders whose files were slow to fail when a page was drawn.
    away: Mutex<HashMap<PathBuf, Away>>,
    now: Now,
    /// What is left of the wait for all the files; none, and no more are
    /// asked.
    left: Duration,
    /// Whether some file's size is not known, for want of time or because
    /// the disk could not tell. The next layout may find it.
    unread: bool,
    /// Asks the thread that reads the sizes, from the first one on. The
    /// thread ends when this is dropped.
    reader: Option<Reader>,
}

/// How long no image file in a folder is read.
struct Away {
    until: Instant,
    /// Or until the disk answers the read that was given up on.
    silence: Option<Silence>,
}

/// The thread that reads sizes, until this is dropped.
struct Reader {
    questions: Sender<Question>,
    /// It holds this too.
    reading: Arc<Reading>,
}

impl Folder {
    fn new(dir: PathBuf, read_size: ReadSize, now: Now) -> Self {
        Folder {
            dir,
            read_size,
            read_data: Arc::new(|path, reading| noido_image::file_data(path, || reading.go_on())),
            read_stamp: Arc::new(noido_image::file_stamp),
            patience: PIXELS_PATIENCE,
            stuck: &STUCK,
            away: Mutex::default(),
            now,
            left: PATIENCE,
            unread: false,
            reader: None,
        }
    }

    fn size(&mut self, path: &str) -> Option<(u32, u32)> {
        if contacts_a_host(&self.dir, path) {
            return None;
        }
        self.ask(path).unwrap_or_else(|Unread| {
            self.unread = true;
            None
        })
    }

    fn ask(&mut self, path: &str) -> Result<Option<(u32, u32)>, Unread> {
        let path = self.dir.join(path);
        let folder = path.parent().unwrap_or(&path).to_path_buf();
        if self.left.is_zero() || self.stuck.bars(&folder) {
            return Err(Unread);
        }
        let reader = match self.reader.take() {
            Some(reader) => reader,
            None => start_reader(self.read_size.clone()).ok_or(Unread)?,
        };
        let (told, answer) = mpsc::sync_channel(1);
        let asked = (self.now)();
        reader.questions.send((path, told)).map_err(|_| Unread)?;
        let answer = answer.recv_timeout(self.left);
        let waited = (self.now)().saturating_duration_since(asked);
        self.left = self.left.saturating_sub(waited);
        match answer {
            Ok(size) => {
                self.reader = Some(reader);
                size.map_err(|_| Unread)
            }
            // The reader is left behind, and ends when the disk answers.
            Err(RecvTimeoutError::Timeout) => {
                self.left = Duration::ZERO;
                // This says that all of them took long, not that this disk
                // is silent: it is only once it had time to wake.
                let hangs = asked + self.patience.first;
                self.stuck.leave(&folder, &reader.reading, hangs);
                Err(Unread)
            }
            // The reader panicked: this image's failure alone, and it
            // would do so again. The next gets a new one.
            Err(RecvTimeoutError::Disconnected) => Ok(None),
        }
    }
}

impl Folder {
    /// The bytes of the image file at `path`, its stamp from before they
    /// were read, and whether it had the same after.
    fn data(&self, path: &str) -> Result<(Vec<u8>, FileStamp, bool), Unread> {
        let (read, read_stamp) = (self.read_data.clone(), self.read_stamp.clone());
        self.wait_for(path, move |path, reading| {
            let (data, stamp) = read(path, reading)?;
            Some((data, stamp, read_stamp(path) == Some(stamp)))
        })
    }

    /// Whether the image file at `path` has another stamp than `was`. Not
    /// when that can't be told.
    fn changed(&self, path: &str, was: FileStamp) -> bool {
        let read = self.read_stamp.clone();
        self.wait_for(path, move |path, _| read(path))
            .is_ok_and(|now| now != was)
    }

    /// What `read` gives for the file at `path`. A page waits for it, but not
    /// for good, and after a read that was slow to fail, or that was given
    /// up on, no other is tried in that folder for a while: a disk that is
    /// away fails for every file on it. Nor while a thread hangs there; but
    /// once that has had an answer, the disk is back.
    fn wait_for<T: Send + 'static>(
        &self,
        path: &str,
        read: impl FnOnce(&Path, &Reading) -> Option<T> + Send + 'static,
    ) -> Result<T, Unread> {
        let path = self.dir.join(path);
        let folder = path.parent().unwrap_or(&path);
        let asked = (self.now)();
        let away = || self.away.lock().unwrap_or_else(|e| e.into_inner());
        let is_away = |away: &Away| {
            asked < away.until && !away.silence.as_ref().is_some_and(Silence::is_broken)
        };
        if away().get(folder).is_some_and(is_away) {
            return Err(Unread);
        }
        if self.stuck.hangs(folder, asked) {
            return Err(Unread);
        }
        // Not under the lock: another thread's image may be elsewhere.
        let file = path.clone();
        let made = read_within(self.patience, &*self.now, self.stuck, folder, move |r| {
            let made = read(&file, r);
            if made.is_some() {
                r.go_on();
            }
            made
        });
        let silence = match made {
            Ok(Some(made)) => return Ok(made),
            Ok(None) => None,
            Err(silence) => silence,
        };
        let failed = (self.now)();
        let took = failed.saturating_duration_since(asked);
        if took >= SLOW_TO_FAIL {
            let alone = took.saturating_mul(LEFT_ALONE).min(LEFT_ALONE_AT_MOST);
            let until = failed + alone;
            away().insert(folder.to_path_buf(), Away { until, silence });
        }
        Err(Unread)
    }
}

/// A thread that reads the sizes it is asked for, until nobody can ask.
fn start_reader(read_size: ReadSize) -> Option<Reader> {
    let (asked, questions) = mpsc::channel::<Question>();
    let reading = Arc::new(Reading::default());
    let its = reading.clone();
    std::thread::Builder::new()
        .name("noido-image-size".into())
        .spawn(move || {
            let _held = its;
            for (path, told) in questions {
                // Nobody waits any more for one that took too long.
                let _ = told.send(read_size(&path));
            }
        })
        .ok()?;
    Some(Reader {
        questions: asked,
        reading,
    })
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
    /// Whether a page drawn found an image file that could not be read, or
    /// one of another size than it was laid out with.
    outdated: AtomicBool,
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
        Self::of(Source::Folder(Box::new(Folder::new(
            folder,
            Arc::new(noido_image::file_size),
            Box::new(Instant::now),
        ))))
    }

    /// Images that only have a size, each named by its height in points
    /// ("200.png"), 270 pt wide.
    #[cfg(test)]
    pub(crate) fn of_heights(heights: &[u32]) -> Self {
        let mut images = Self::none();
        for (i, h) in heights.iter().enumerate() {
            let size = (360, h * 4 / 3);
            images.found.push((format!("{h}.png"), size));
            let id = ImageId(i as u32);
            images.known.insert(format!("{h}.png"), Some((id, size)));
        }
        images
    }

    /// Those of a folder on a disk that can't be read now.
    #[cfg(test)]
    pub(crate) fn of_a_disk_away() -> Self {
        let away = |_: &Path| Err(io::ErrorKind::TimedOut.into());
        Self::of(Source::Folder(Box::new(Folder::new(
            PathBuf::new(),
            Arc::new(away),
            Box::new(Instant::now),
        ))))
    }

    fn of(source: Source) -> Self {
        Images {
            source,
            known: HashMap::new(),
            found: Vec::new(),
            cache: Mutex::default(),
            outdated: AtomicBool::new(false),
            #[cfg(test)]
            decodes: Default::default(),
            #[cfg(test)]
            decoder: Mutex::new(None),
            #[cfg(test)]
            resized_from: Default::default(),
        }
    }

    /// Lets go of all that is held for the next draw. Decodes under way go
    /// on, for those who wait for them.
    pub(crate) fn release(&self) {
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        cache.held = HashMap::new();
        cache.bytes = 0;
    }

    /// What the cache holds.
    #[cfg(test)]
    pub(crate) fn kept_bytes(&self) -> usize {
        self.cache.lock().unwrap_or_else(|e| e.into_inner()).bytes
    }

    /// Whether the bytes images are read from still can be. Image files
    /// are read each on its own, and one that can't be is only not drawn.
    pub(crate) fn readable(&self) -> bool {
        match &self.source {
            Source::Epub(bytes) => bytes.readable(),
            Source::None | Source::Folder(_) => true,
        }
    }

    /// Whether laying the document out again would give the same pages, as
    /// far as reading its image files has shown: each was read or, by the
    /// disk's own word, is not there or no image. A file that is missing
    /// must not count against it, or a document with one broken link would
    /// be laid out each time it is opened. One found missing by a page that
    /// shows it does: it was there for the layout, and the next one does
    /// without it.
    pub(crate) fn up_to_date(&self) -> bool {
        match &self.source {
            Source::Folder(folder) => !folder.unread && !self.outdated.load(Ordering::Relaxed),
            Source::None | Source::Epub(_) => true,
        }
    }

    /// The image at `path` in the source and its size in pixels; `None`
    /// when there is none, or its header cannot be read.
    pub(crate) fn size(&mut self, path: &str) -> Option<Sized> {
        if let Some(known) = self.known.get(path) {
            return *known;
        }
        let size = match &mut self.source {
            Source::None => None,
            Source::Epub(bytes) => noido_epub::image_size(bytes, path),
            Source::Folder(folder) => folder.size(path),
        };
        let found = size.map(|size| {
            self.found.push((path.to_string(), size));
            (ImageId(self.found.len() as u32 - 1), size)
        });
        self.known.insert(path.to_string(), found);
        found
    }

    /// Every size has been asked for: the thread that read them ends.
    pub(crate) fn laid_out(&mut self) {
        if let Source::Folder(folder) = &mut self.source {
            folder.reader = None;
        }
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
    /// when it cannot be decoded. What was made of it is remembered; if its
    /// file may have been read while it was written, until that is seen to
    /// have been written since. Decoded once, as large as it can be,
    /// however many threads ask. One that could not be read is read again
    /// each time it is asked for, unless its folder was slow to fail: it is
    /// the caller that keeps a page from asking more than once.
    pub(crate) fn pixels(&self, id: ImageId, width: u32, height: u32) -> Pixels {
        let sized = Key::Sized(id, width, height);
        let whole = {
            let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(was) = cache.doubted(id, sized) {
                // Not under the lock: the disk may be slow.
                drop(cache);
                let changed = self.changed(id, was);
                cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
                // What another thread has read meanwhile stays.
                if changed {
                    cache.forget(id, was);
                }
            }
            if let Some(hit) = cache.get(sized) {
                return Ok(hit.image);
            }
            match cache.get(Key::Decoded(id)) {
                Some(held) => Ok(held),
                None => {
                    // One thread decodes, the others wait for it, and
                    // none holds the cache meanwhile.
                    let cell = cache.deciding.entry(id).or_default().clone();
                    drop(cache);
                    cell.get_or_init(|| {
                        let made = self.decode(id);
                        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
                        if let Ok(made) = &made {
                            cache.put(Key::Decoded(id), made.clone());
                        }
                        cache.deciding.remove(&id);
                        made
                    })
                    .clone()
                }
            }
        }?;
        let Decoded { image, doubted } = whole;
        let Some(whole) = image else {
            return Ok(None);
        };
        if whole.dimensions() == (width, height) {
            return Ok(Some(whole));
        }
        // Read from the held decode, not a copy of it: for the largest
        // images a copy would be another 128 MB, if briefly.
        let drawn = Arc::new(self.resize(&whole, width, height));
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        // Another thread may have made it meanwhile; keep that one.
        if let Some(made) = cache.get(sized) {
            return Ok(made.image);
        }
        let image = Some(drawn.clone());
        cache.put(sized, Decoded { image, doubted });
        Ok(Some(drawn))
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

    /// Whether `id`'s file was written since it had the stamp `was`.
    fn changed(&self, id: ImageId, was: FileStamp) -> bool {
        match (&self.source, self.found.get(id.0 as usize)) {
            (Source::Folder(folder), Some((path, _))) => folder.changed(path, was),
            _ => false,
        }
    }

    fn decode(&self, id: ImageId) -> Result<Decoded, Unread> {
        let none = |doubted| Decoded {
            image: None,
            doubted,
        };
        #[cfg(test)]
        {
            self.decodes
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let decoder = self.decoder.lock().unwrap().clone();
            if let Some(decoder) = decoder {
                let image = decoder(id).map(Arc::new);
                return Ok(Decoded {
                    image,
                    doubted: None,
                });
            }
        }
        let Some((path, size)) = self.found.get(id.0 as usize) else {
            return Ok(none(None));
        };
        let (data, stamp, settled) = match &self.source {
            Source::None => return Ok(none(None)),
            // The archive's bytes do not come back: once they break, the
            // book is made anew from others (see `readable`).
            Source::Epub(bytes) => match noido_epub::image_data(bytes, path) {
                Some(data) => (data, None, true),
                None => return Ok(none(None)),
            },
            Source::Folder(folder) => {
                let data = folder.data(path);
                // By its header, as for the layout: whatever else is wrong
                // with a file, the next layout must find it changed or
                // leave it be.
                let same = data
                    .as_ref()
                    .is_ok_and(|(data, ..)| noido_image::size_as_file(data) == Some(*size));
                if !same {
                    self.outdated.store(true, Ordering::Relaxed);
                }
                let (data, stamp, settled) = data?;
                (data, Some(stamp), settled)
            }
        };
        // A file may have changed since the pages were laid out: one of
        // another size would be drawn out of shape. By its header, as a
        // large JPEG is decoded at a part of its size.
        if noido_image::dimensions(&data) != Some(*size) {
            return Ok(none(stamp));
        }
        let Ok(decoded) = noido_image::decode_file(&data) else {
            return Ok(none(stamp));
        };
        Ok(Decoded {
            image: Some(Arc::new(decoded.image)),
            doubted: stamp.filter(|_| decoded.cut_off || !settled),
        })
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
    use crate::typeset_in;
    use noido_image::test_util::jpeg_claiming;
    use std::sync::atomic::AtomicU64;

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

    fn image(side: u32) -> Decoded {
        Decoded {
            image: Some(Arc::new(RgbaImage::new(side, side))),
            doubted: None,
        }
    }

    #[test]
    fn a_replaced_entry_is_counted_once() {
        let mut cache = Cache::with_budget(1000);
        let key = Key::Sized(ImageId(0), 4, 4);
        cache.put(key, image(4));
        cache.put(key, image(4));
        assert_eq!(cache.bytes, 64);
        let none = Decoded {
            image: None,
            doubted: None,
        };
        cache.put(key, none);
        assert_eq!(cache.bytes, 0);
    }

    #[test]
    fn what_was_made_of_a_file_that_changed_is_let_go() {
        let mut cache = Cache::with_budget(1000);
        let doubted = |side| Decoded {
            doubted: Some(stamp()),
            ..image(side)
        };
        let (id, other) = (ImageId(0), ImageId(1));
        cache.put(Key::Decoded(id), doubted(8));
        cache.put(Key::Sized(id, 4, 4), doubted(4));
        // Read again meanwhile, and another image.
        cache.put(Key::Sized(id, 2, 2), image(2));
        cache.put(Key::Decoded(other), doubted(3));
        cache.forget(id, stamp());
        assert_eq!(cache.bytes, 16 + 36);
        assert_eq!(cache.held.len(), 2);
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

    /// A folder whose files are read by `read_size`, on the real clock.
    fn folder(read_size: impl Fn(&Path) -> Option<(u32, u32)> + Send + Sync + 'static) -> Folder {
        let read_size = move |path: &Path| Ok(read_size(path));
        let mut folder = Folder::new("/d".into(), Arc::new(read_size), Box::new(Instant::now));
        // Only stops a hang, whatever a test's clock does.
        folder.patience = Patience {
            first: Duration::from_secs(30),
            quiet: Duration::from_secs(30),
            in_all: Duration::from_secs(365 * 24 * 60 * 60),
        };
        folder.stuck = Box::leak(Box::new(Stuck::none()));
        folder
    }

    #[test]
    fn a_slow_disk_is_waited_for_within_one_budget() {
        use std::sync::atomic::{AtomicU64, Ordering};
        // A clock that only reading a file moves, 5 minutes for each: so
        // much that no wait on the real one comes near its end.
        const EACH: u64 = 300;
        let start = Instant::now();
        let clock = Arc::new(AtomicU64::new(0));
        let asked = Arc::new(AtomicU64::new(0));
        let (reads, counted) = (clock.clone(), asked.clone());
        let mut folder = Folder::new(
            "/d".into(),
            Arc::new(move |_| {
                counted.fetch_add(1, Ordering::SeqCst);
                reads.fetch_add(EACH, Ordering::SeqCst);
                Ok(Some((1, 2)))
            }),
            Box::new(move || start + Duration::from_secs(clock.load(Ordering::SeqCst))),
        );
        folder.left = Duration::from_secs(10 * EACH);
        let sizes: Vec<_> = (0..40).map(|n| folder.size(&format!("{n}.png"))).collect();
        // Those that answered in time are drawn, the rest not asked for.
        assert_eq!(asked.load(Ordering::SeqCst), 10);
        assert_eq!(sizes[..10], [Some((1, 2)); 10]);
        assert_eq!(sizes[10..], [None; 30]);
        assert!(folder.unread);
    }

    #[test]
    fn a_file_that_does_not_answer_is_waited_for_once() {
        use std::sync::mpsc::channel;
        let (asked, was_asked) = channel();
        let (_release, released) = channel::<()>();
        let released = Mutex::new(released);
        let mut folder = folder(move |path| {
            let _ = asked.send(path.to_path_buf());
            if path.ends_with("stuck.png") {
                // Until the test ends.
                let _ = released.lock().unwrap().recv();
            }
            Some((1, 2))
        });
        // Generous: only the stuck one takes all of it.
        folder.left = Duration::from_secs(30);
        assert_eq!(folder.size("a.png"), Some((1, 2)));
        assert_eq!(was_asked.try_recv().unwrap(), Path::new("/d/a.png"));
        folder.left = Duration::from_millis(10);
        // In a thread of its own, so that waiting for good fails the test;
        // the limit only stops a hang.
        let (told, answer) = channel();
        std::thread::spawn(move || {
            let sizes = [folder.size("stuck.png"), folder.size("b.png")];
            let _ = told.send((sizes, folder.unread));
        });
        let (sizes, unread) = answer
            .recv_timeout(Duration::from_secs(30))
            .expect("the layout waits for the file");
        assert_eq!(sizes, [None, None]);
        assert!(unread);
        // Whether or not the first was asked before the wait ran out, the
        // next was not.
        assert!(was_asked.try_iter().all(|path| path.ends_with("stuck.png")));
    }

    #[test]
    fn one_thread_reads_the_sizes_and_ends_with_the_layout() {
        use std::cell::RefCell;
        use std::sync::mpsc::channel;
        /// Says when the thread it is kept in ends.
        struct Ends(Sender<()>);
        impl Drop for Ends {
            fn drop(&mut self) {
                let _ = self.0.send(());
            }
        }
        thread_local!(static ENDS: RefCell<Option<Ends>> = const { RefCell::new(None) });
        let (ends, ended) = channel();
        let (reads, reader) = channel();
        let mut folder = folder(move |_| {
            ENDS.with_borrow_mut(|kept| {
                kept.get_or_insert_with(|| Ends(ends.clone()));
            });
            reads.send(std::thread::current().id()).unwrap();
            Some((1, 2))
        });
        folder.left = Duration::from_secs(30);
        let book = crate::book::typeset_markdown(
            "![a](a.png)\n\n![b](b.png)\n\n![c](c.png)\n",
            Images::of(Source::Folder(Box::new(folder))),
        );
        let readers: Vec<_> = reader.try_iter().collect();
        assert_eq!(readers, [readers[0]; 3]);
        // The book lives on, the reader does not. The limit only stops a
        // hang.
        ended
            .recv_timeout(Duration::from_secs(30))
            .expect("the reader outlives the layout");
        drop(book);
    }

    #[test]
    fn a_reader_that_panics_fails_one_image() {
        let mut folder = folder(|path| {
            assert!(!path.ends_with("bad.png"), "a panic for the test");
            Some((1, 2))
        });
        folder.left = Duration::from_secs(30);
        assert_eq!(folder.size("a.png"), Some((1, 2)));
        assert_eq!(folder.size("bad.png"), None);
        assert_eq!(folder.size("b.png"), Some((1, 2)));
        assert!(!folder.unread, "it would panic again");
    }

    #[cfg(unix)]
    #[test]
    fn a_file_under_net_is_not_looked_for() {
        let mut folder = folder(|_| Some((1, 2)));
        folder.left = Duration::from_secs(30);
        assert_eq!(folder.size("/net/host/a.png"), None);
        assert_eq!(folder.size("../net/host/a.png"), None);
        assert!(!folder.unread, "it is as if it weren't there");
        assert_eq!(folder.size("a.png"), Some((1, 2)));
    }

    #[test]
    fn a_disk_that_cannot_tell_is_no_file_that_is_missing() {
        let mut folder = folder(|_| None);
        assert_eq!(folder.size("a.png"), None);
        assert!(!folder.unread);
        folder.read_size = Arc::new(|_| Err(io::ErrorKind::HostUnreachable.into()));
        folder.reader = None;
        assert_eq!(folder.size("b.png"), None);
        assert!(folder.unread);
    }

    /// Some file's stamp, always the same.
    fn stamp() -> FileStamp {
        noido_image::file_stamp(Path::new(env!("CARGO_MANIFEST_DIR"))).expect("a folder")
    }

    /// `id`'s pixels, for an image that can be read.
    fn pixels(images: &Images, id: ImageId, width: u32, height: u32) -> Option<Arc<RgbaImage>> {
        images.pixels(id, width, height).expect("read")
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
        assert!(pixels(&images, ImageId(1), 8, 8).is_some());
        assert!(pixels(&images, ImageId(1), 4, 4).is_some());
        std::thread::scope(|s| {
            let slow: Vec<_> = (0..2)
                .map(|_| s.spawn(|| pixels(&images, ImageId(0), 8, 8)))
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
                let hit = pixels(probe_images, ImageId(1), 4, 4).unwrap().dimensions();
                let smaller = pixels(probe_images, ImageId(1), 2, 2).unwrap().dimensions();
                let fresh = pixels(probe_images, ImageId(2), 8, 8).is_some();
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
        let whole = pixels(&images, ImageId(0), 64, 64).unwrap();
        let small = pixels(&images, ImageId(0), 16, 16).unwrap();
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
        assert!(pixels(&images, ImageId(0), 8, 8).is_none());
        assert!(pixels(&images, ImageId(0), 4, 4).is_none());
        assert_eq!(images.decodes.load(Ordering::SeqCst), 1);
    }

    /// A folder with the image `a.png`, 40 x 20 and blue.
    fn with_image() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.png");
        image::RgbImage::from_pixel(40, 20, image::Rgb([0, 0, 200]))
            .save(&path)
            .unwrap();
        (dir, path)
    }

    /// Whether the first page shows blue, drawn at `scale`.
    fn shows_blue(book: &crate::Book, scale: f32) -> bool {
        let rect = noido_engine::PixelRect {
            x: 0,
            y: 0,
            width: (365.0 * scale) as u32,
            height: (561.0 * scale) as u32,
        };
        let page = book.render_tile(0, scale, rect).unwrap();
        page.pixels().chunks(4).any(|px| px == [0, 0, 200, 255])
    }

    /// Has `book`'s clock stand still, so that no read is slow to fail.
    fn stop_the_clock(book: &mut crate::Book) {
        let now = Instant::now();
        folder_of(&mut book.images).now = Box::new(move || now);
    }

    #[test]
    fn a_file_that_was_away_is_drawn_once_it_is_back() {
        use std::sync::atomic::Ordering;
        let (dir, path) = with_image();
        let away = dir.path().join("away");
        // Three on the page, of one file.
        let source = "![a](a.png) ![a](a.png) ![a](a.png)\n";
        let mut book = typeset_in(source, dir.path());
        stop_the_clock(&mut book);
        let reads = || book.images.decodes.swap(0, Ordering::SeqCst);
        std::fs::rename(&path, &away).unwrap();
        assert!(!shows_blue(&book, 1.0));
        // Asked for once by a page drawn, however often it shows it.
        assert_eq!(reads(), 1);
        assert!(!shows_blue(&book, 1.0));
        assert_eq!(reads(), 1);
        std::fs::rename(&away, &path).unwrap();
        assert!(shows_blue(&book, 1.0), "the failed read was remembered");
        assert_eq!(reads(), 1);
        // Held from now on.
        assert!(shows_blue(&book, 2.0));
        assert_eq!(reads(), 0);
    }

    #[test]
    fn a_file_read_in_full_that_is_no_picture_is_read_once() {
        use std::sync::atomic::Ordering;
        let (dir, path) = with_image();
        let book = typeset_in("![a](a.png)\n", dir.path());
        // Its header still tells its size, but the pixels are cut off.
        let whole = std::fs::read(&path).unwrap();
        std::fs::write(&path, &whole[..60]).unwrap();
        assert!(!shows_blue(&book, 1.0));
        assert!(!shows_blue(&book, 2.0));
        assert_eq!(book.images.decodes.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_file_read_while_half_written_is_drawn_once_it_is_finished() {
        use std::sync::atomic::Ordering;
        let (dir, path) = with_image();
        let mut book = typeset_in("![a](a.png)\n", dir.path());
        stop_the_clock(&mut book);
        let reads = || book.images.decodes.swap(0, Ordering::SeqCst);
        let whole = std::fs::read(&path).unwrap();
        for half in [60, 90] {
            std::fs::write(&path, &whole[..half]).unwrap();
            assert!(!shows_blue(&book, 1.0));
            assert!(!shows_blue(&book, 1.0));
            assert_eq!(reads(), 1, "{half} bytes");
        }
        // Gone for a moment, as when it is replaced.
        std::fs::remove_file(&path).unwrap();
        assert!(!shows_blue(&book, 1.0));
        assert_eq!(reads(), 0);
        std::fs::write(&path, &whole).unwrap();
        assert!(shows_blue(&book, 1.0), "the half file was remembered");
        assert_eq!(reads(), 1);
        assert!(book.images.up_to_date(), "its size was right all the time");
    }

    #[test]
    fn only_a_broken_file_is_looked_at_at_each_drawing() {
        use std::sync::atomic::Ordering;
        let (dir, path) = with_image();
        let source = "![a](a.png) ![a](a.png)\n";
        let whole = std::fs::read(&path).unwrap();
        for (len, looks_each) in [(whole.len(), 0), (60, 1)] {
            std::fs::write(&path, &whole[..len]).unwrap();
            let mut book = typeset_in(source, dir.path());
            let looks = Arc::new(AtomicU64::new(0));
            let counted = looks.clone();
            folder_of(&mut book.images).read_stamp = Arc::new(move |path| {
                counted.fetch_add(1, Ordering::SeqCst);
                noido_image::file_stamp(path)
            });
            shows_blue(&book, 1.0);
            assert_eq!(looks.load(Ordering::SeqCst), 1, "after it was read");
            for n in 1..=3 {
                // At another size each time, so that none is held.
                shows_blue(&book, 1.0 + n as f32);
                let looks = looks.load(Ordering::SeqCst);
                assert_eq!(looks, 1 + n * looks_each, "{len} bytes");
            }
            assert_eq!(book.images.decodes.load(Ordering::SeqCst), 1);
        }
    }

    #[test]
    fn a_broken_file_of_the_same_length_is_read_again_by_its_time() {
        use std::sync::atomic::Ordering;
        let (dir, path) = with_image();
        let book = typeset_in("![a](a.png)\n", dir.path());
        let whole = std::fs::read(&path).unwrap();
        // As one made at its full length and filled in.
        let mut half = whole.clone();
        half[60..].fill(0);
        std::fs::write(&path, half).unwrap();
        assert!(!shows_blue(&book, 1.0));
        std::fs::write(&path, &whole).unwrap();
        let later = std::time::SystemTime::now() + Duration::from_secs(60);
        let file = std::fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(later).unwrap();
        assert!(shows_blue(&book, 1.0));
        assert_eq!(book.images.decodes.load(Ordering::SeqCst), 2);
    }

    /// The image file `name` in a new folder, holding `data`, on a clock
    /// that stands still, and the count of the looks at its stamp.
    fn a_file(name: &str, data: &[u8]) -> (tempfile::TempDir, Images, ImageId, Arc<AtomicU64>) {
        use std::sync::atomic::Ordering;
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(name), data).unwrap();
        let mut images = Images::in_folder(dir.path().to_path_buf());
        let (now, looks) = (Instant::now(), Arc::new(AtomicU64::new(0)));
        let counted = looks.clone();
        let folder = folder_of(&mut images);
        folder.now = Box::new(move || now);
        folder.read_stamp = Arc::new(move |path| {
            counted.fetch_add(1, Ordering::SeqCst);
            noido_image::file_stamp(path)
        });
        let (id, _) = images.size(name).unwrap();
        (dir, images, id, looks)
    }

    #[test]
    fn a_jpeg_read_while_half_written_is_drawn_in_full_once_it_is_finished() {
        use std::sync::atomic::Ordering;
        for progressive in [false, true] {
            let whole = noido_image::test_util::jpeg_of_a_pattern(progressive);
            let finished = noido_image::decode(&whole).unwrap();
            let half = &whole[..whole.len() * 2 / 3];
            let (dir, images, id, looks) = a_file("a.jpg", half);
            let counts = || {
                let decodes = images.decodes.swap(0, Ordering::SeqCst);
                (decodes, looks.swap(0, Ordering::SeqCst))
            };
            // As far as it goes, at its size and at another.
            let part = pixels(&images, id, 64, 64).expect("it is drawn");
            assert!(*part != finished, "progressive: {progressive}");
            assert!(pixels(&images, id, 32, 32).is_some());
            counts();
            // One that stays so is looked at, and not decoded again.
            for side in [64, 32, 16] {
                assert!(pixels(&images, id, side, side).is_some());
                assert_eq!(counts(), (0, 1), "progressive: {progressive}");
            }
            std::fs::write(dir.path().join("a.jpg"), &whole).unwrap();
            let small = pixels(&images, id, 32, 32).unwrap();
            assert!(*small == noido_image::resized_from(&finished, 32, 32));
            assert_eq!(counts(), (1, 2));
            assert!(*pixels(&images, id, 64, 64).unwrap() == finished);
            assert_eq!(counts(), (0, 0), "it is whole");
        }
    }

    #[test]
    fn a_whole_file_is_looked_at_once_after_it_is_read() {
        use std::sync::atomic::Ordering;
        let mut png = std::io::Cursor::new(Vec::new());
        side(64)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let jpeg = noido_image::test_util::jpeg_of_a_pattern(true);
        // As many are, with something after its end.
        let trailed = [&jpeg[..], b"more"].concat();
        for (name, data) in [
            ("a.png", png.into_inner()),
            ("a.jpg", jpeg),
            ("a.jpg", trailed),
        ] {
            let (_dir, images, id, looks) = a_file(name, &data);
            for side in [64, 32, 64, 16] {
                assert!(pixels(&images, id, side, side).is_some());
            }
            assert_eq!(looks.load(Ordering::SeqCst), 1, "{name}");
            assert_eq!(images.decodes.load(Ordering::SeqCst), 1, "{name}");
        }
    }

    #[test]
    fn a_file_written_while_it_was_read_is_read_again() {
        use std::sync::atomic::Ordering;
        let png = |level| {
            let mut out = std::io::Cursor::new(Vec::new());
            // Another length for another level.
            image::RgbaImage::from_fn(8, 8, |x, y| image::Rgba([(x * y * level) as u8; 4]))
                .write_to(&mut out, image::ImageFormat::Png)
                .unwrap();
            out.into_inner()
        };
        let (before, after) = (png(0), png(5));
        assert_ne!(before.len(), after.len());
        let (_dir, mut images, id, _) = a_file("a.png", &before);
        let written = after.clone();
        folder_of(&mut images).read_data = Arc::new(move |path, _| {
            let read = noido_image::file_data(path, || true);
            std::fs::write(path, &written).unwrap();
            read
        });
        let decoded = |data: &[u8]| noido_image::decode(data).unwrap();
        // It can be read, but may be a part of the old and the new.
        assert!(*pixels(&images, id, 8, 8).unwrap() == decoded(&before));
        assert!(*pixels(&images, id, 8, 8).unwrap() == decoded(&after));
        assert_eq!(images.decodes.load(Ordering::SeqCst), 2);
    }

    /// The pixels drawn 8 x 8 of the image file `data`, when it was laid
    /// out as `laid_out` pixels, and whether the pages are up to date.
    fn drawn_from(laid_out: (u32, u32), data: Vec<u8>) -> (Option<Arc<RgbaImage>>, bool) {
        let mut folder = folder(move |_| Some(laid_out));
        // Generous: the size is read at once.
        folder.left = Duration::from_secs(30);
        folder.read_data = Arc::new(move |_, _| Some((data.clone(), stamp())));
        let mut images = Images::of(Source::Folder(Box::new(folder)));
        let (id, _) = images.size("a.jpg").unwrap();
        (pixels(&images, id, 8, 8), images.up_to_date())
    }

    #[test]
    fn a_jpeg_decoded_at_a_part_of_its_size_is_drawn() {
        // 48 megapixels, the second turned a quarter.
        for (tag, size) in [(None, (8000, 6000)), (Some(6), (6000, 8000))] {
            let (drawn, current) = drawn_from(size, jpeg_claiming(8000, 6000, tag));
            assert!(drawn.is_some(), "{tag:?}");
            assert!(current, "{tag:?}");
        }
    }

    #[test]
    fn a_large_jpeg_that_changed_since_the_layout_is_not_drawn() {
        for (now, tag) in [((8000, 5000), None), ((8000, 6000), Some(6))] {
            let (drawn, current) = drawn_from((8000, 6000), jpeg_claiming(now.0, now.1, tag));
            assert!(drawn.is_none(), "{now:?} {tag:?}");
            assert!(!current, "{now:?} {tag:?}");
        }
        // Nor one that has the size the image laid out was decoded at.
        let (large, _) = drawn_from((8000, 6000), jpeg_claiming(6000, 4500, None));
        assert!(large.is_none());
    }

    #[test]
    fn a_large_tiff_is_drawn_and_does_not_lay_the_document_out_again() {
        // Its directory is past what is read of other images for a size.
        let data = noido_image::test_util::tiff(3000, 3000);
        assert_eq!(noido_image::size_as_file(&data), Some((3000, 3000)));
        let (drawn, current) = drawn_from((3000, 3000), data);
        assert!(drawn.is_some());
        assert!(current);
    }

    /// `a.png` and `b.png` in a folder and `c.png` in another, on a clock
    /// that only a read moves, by `each`. The first `fails` reads fail,
    /// those of `c.png` aside. The clock in milliseconds and the count of
    /// the reads come with them.
    fn files_slow_to_fail(
        each: Duration,
        fails: u64,
    ) -> (Images, [ImageId; 3], Arc<AtomicU64>, Arc<AtomicU64>) {
        use std::sync::atomic::Ordering;
        let start = Instant::now();
        let (clock, reads) = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicU64::new(0)));
        let (moved, counted, now) = (clock.clone(), reads.clone(), clock.clone());
        let mut folder = folder(|_| Some((8, 8)));
        // Generous: the sizes are read at once.
        folder.left = Duration::from_secs(30);
        folder.now = Box::new(move || start + Duration::from_millis(now.load(Ordering::SeqCst)));
        let mut png = std::io::Cursor::new(Vec::new());
        side(8).write_to(&mut png, image::ImageFormat::Png).unwrap();
        folder.read_data = Arc::new(move |path, _| {
            moved.fetch_add(each.as_millis() as u64, Ordering::SeqCst);
            let nth = counted.fetch_add(1, Ordering::SeqCst);
            (nth >= fails || path.ends_with("c.png")).then(|| (png.get_ref().clone(), stamp()))
        });
        let mut images = Images::of(Source::Folder(Box::new(folder)));
        let ids = ["a.png", "b.png", "../e/c.png"].map(|path| images.size(path).unwrap().0);
        (images, ids, clock, reads)
    }

    #[test]
    fn a_folder_that_was_slow_to_fail_is_left_alone_for_a_while() {
        use std::sync::atomic::Ordering;
        let (images, [a, b, c], clock, reads) = files_slow_to_fail(Duration::from_secs(30), 1);
        assert_eq!(images.pixels(a, 8, 8), Err(Unread));
        assert_eq!(reads.load(Ordering::SeqCst), 1);
        // Neither the same image nor another there, at any size.
        for (id, side) in [(a, 8), (a, 4), (b, 8)] {
            assert_eq!(images.pixels(id, side, side), Err(Unread));
        }
        assert_eq!(reads.load(Ordering::SeqCst), 1, "a page waits again");
        // Another folder may be on a disk that answers.
        assert!(pixels(&images, c, 8, 8).is_some());
        assert_eq!(reads.load(Ordering::SeqCst), 2);
        // Four times the 30 s it took, from when it failed.
        clock.store(149_999, Ordering::SeqCst);
        assert_eq!(images.pixels(a, 8, 8), Err(Unread));
        assert_eq!(reads.load(Ordering::SeqCst), 2);
        clock.store(150_000, Ordering::SeqCst);
        assert!(pixels(&images, a, 8, 8).is_some());
        assert!(pixels(&images, b, 8, 8).is_some());
        assert_eq!(reads.load(Ordering::SeqCst), 4);
    }

    /// The folder `images` are in.
    fn folder_of(images: &mut Images) -> &mut Folder {
        match &mut images.source {
            Source::Folder(folder) => folder,
            _ => unreachable!("they are in a folder"),
        }
    }

    #[test]
    fn a_disk_that_hangs_gives_a_frame_and_leaves_one_thread_behind() {
        use std::sync::atomic::Ordering;
        use std::sync::mpsc::channel;
        const HANG: Duration = Duration::from_secs(30);
        let (mut images, [a, b, c], clock, reads) = files_slow_to_fail(Duration::ZERO, 0);
        let (release, released) = channel::<()>();
        let released = Mutex::new(released);
        let folder = folder_of(&mut images);
        let read = folder.read_data.clone();
        let (begun, has_begun) = channel();
        folder.read_data = Arc::new(move |path, reading| {
            let data = read(path, reading);
            if path.ends_with("a.png") {
                let _ = begun.send(());
                // Until it is let go, and at once from then on.
                let _ = released.lock().unwrap().recv();
            }
            data
        });
        folder.patience.first = Duration::from_millis(10);
        // In a thread of its own, so that waiting for good fails the test.
        let (told, answer) = channel();
        std::thread::spawn(move || {
            let drawn = images.pixels(a, 8, 8);
            let _ = told.send((images, drawn));
        });
        let (mut images, drawn) = answer.recv_timeout(HANG).expect("the page waits for it");
        assert_eq!(drawn, Err(Unread));
        // The page may have given up before the thread ran.
        has_begun.recv_timeout(HANG).expect("it is read");
        assert!(!images.up_to_date(), "the next layout looks again");
        folder_of(&mut images).patience.first = HANG;
        // However long after, none is read there while the thread hangs.
        clock.store(24 * 60 * 60 * 1000, Ordering::SeqCst);
        for id in [a, b] {
            assert_eq!(images.pixels(id, 8, 8), Err(Unread));
        }
        assert_eq!(reads.load(Ordering::SeqCst), 1);
        assert!(pixels(&images, c, 8, 8).is_some(), "it is on another disk");
        // Nor is a size asked for there, by a layout.
        assert_eq!(folder_of(&mut images).ask("d.png"), Err(Unread));
        drop(release);
        crate::patience::tests::wait_for(folder_of(&mut images).stuck, "/d");
        assert!(pixels(&images, a, 8, 8).is_some(), "the disk is back");
        assert!(pixels(&images, b, 8, 8).is_some());
    }

    /// Draws `a.png` from a disk that is asleep for longer than a page waits,
    /// and answers then. `read` is what the reading thread does once it is
    /// awake.
    fn drawn_after_waking(
        read: impl Fn(&Reading) -> bool + Send + Sync + 'static,
    ) -> (Images, ImageId) {
        use std::sync::atomic::Ordering;
        use std::sync::mpsc::channel;
        let (mut images, [a, ..], clock, _) = files_slow_to_fail(Duration::ZERO, 0);
        let start = Instant::now();
        // A second passes each time the clock is looked at.
        let now = move || start + Duration::from_secs(clock.fetch_add(1, Ordering::SeqCst));
        let (wake, asleep) = channel::<()>();
        let asleep = Mutex::new(asleep);
        let folder = folder_of(&mut images);
        folder.now = Box::new(now);
        let data = folder.read_data.clone();
        let nth = AtomicU64::new(0);
        folder.read_data = Arc::new(move |path, reading| {
            if nth.fetch_add(1, Ordering::SeqCst) == 0 {
                let _ = asleep.lock().unwrap().recv();
                if !read(reading) {
                    return None;
                }
            }
            data(path, reading)
        });
        folder.patience.first = Duration::from_millis(10);
        assert_eq!(images.pixels(a, 8, 8), Err(Unread));
        folder_of(&mut images).patience.first = Duration::from_secs(30);
        // Not while it sleeps.
        assert_eq!(images.pixels(a, 8, 8), Err(Unread));
        drop(wake);
        crate::patience::tests::wait_for(folder_of(&mut images).stuck, "/d");
        (images, a)
    }

    #[test]
    fn a_disk_that_wakes_after_a_page_gave_up_is_read_at_the_next_drawing() {
        // The read stops at its first piece, as nobody waits for it.
        let (images, a) = drawn_after_waking(|reading| reading.go_on());
        assert!(pixels(&images, a, 8, 8).is_some(), "it is left alone");
        // Or gives all of it, as a look at a file's stamp does.
        let (images, a) = drawn_after_waking(|_| true);
        assert!(pixels(&images, a, 8, 8).is_some(), "it is left alone");
    }

    #[test]
    fn a_disk_that_says_no_after_a_page_gave_up_is_left_alone() {
        let (images, a) = drawn_after_waking(|_| false);
        assert_eq!(images.pixels(a, 8, 8), Err(Unread));
    }

    /// Two images whose sizes are asked for with 200 ms in all: `a.png`,
    /// told at once, and `b.png`, not told until the sender is dropped.
    /// The clock stands still, and gives what the counter has on top.
    fn out_of_time_for_sizes() -> (Images, ImageId, Arc<AtomicU64>, Sender<()>) {
        use std::sync::atomic::Ordering;
        let (release, released) = mpsc::channel::<()>();
        let released = Mutex::new(released);
        let mut folder = folder(move |path| {
            if path.ends_with("b.png") {
                let _ = released.lock().unwrap().recv();
            }
            Some((8, 8))
        });
        let (start, clock) = (Instant::now(), Arc::new(AtomicU64::new(0)));
        let now = clock.clone();
        folder.now = Box::new(move || start + Duration::from_secs(now.load(Ordering::SeqCst)));
        let mut png = std::io::Cursor::new(Vec::new());
        side(8).write_to(&mut png, image::ImageFormat::Png).unwrap();
        folder.read_data = Arc::new(move |_, _| Some((png.get_ref().clone(), stamp())));
        folder.left = Duration::from_secs(30);
        let mut images = Images::of(Source::Folder(Box::new(folder)));
        let (a, _) = images.size("a.png").unwrap();
        folder_of(&mut images).left = Duration::from_millis(200);
        assert_eq!(images.size("b.png"), None);
        assert_eq!(images.size("c.png"), None);
        images.laid_out();
        (images, a, clock, release)
    }

    #[test]
    fn running_out_of_time_for_sizes_says_nothing_of_the_disk() {
        let (images, a, _clock, _release) = out_of_time_for_sizes();
        assert!(pixels(&images, a, 8, 8).is_some(), "the first page is grey");
    }

    #[test]
    fn a_size_not_told_for_long_bars_the_folder() {
        use std::sync::atomic::Ordering;
        let (mut images, a, clock, release) = out_of_time_for_sizes();
        clock.store(30, Ordering::SeqCst);
        assert_eq!(images.pixels(a, 8, 8), Err(Unread));
        drop(release);
        crate::patience::tests::wait_for(folder_of(&mut images).stuck, "/d");
        assert!(pixels(&images, a, 8, 8).is_some());
    }

    #[test]
    fn a_size_that_never_comes_leaves_one_thread_behind() {
        use std::sync::mpsc::channel;
        let (release, released) = channel::<()>();
        let released = Mutex::new(released);
        let mut first = folder(move |_| {
            let _ = released.lock().unwrap().recv();
            Some((1, 2))
        });
        first.left = Duration::from_millis(10);
        assert_eq!(first.size("a.png"), None);
        // The next version of the document, on the same disk.
        let mut next = folder(|_| Some((1, 2)));
        next.stuck = first.stuck;
        next.left = Duration::from_secs(30);
        assert_eq!(next.size("a.png"), None);
        assert!(next.unread);
        assert!(next.reader.is_none(), "another thread was begun");
        drop(release);
        crate::patience::tests::wait_for(next.stuck, "/d");
        assert_eq!(next.size("a.png"), Some((1, 2)));
    }

    #[test]
    fn a_read_the_computer_slept_through_leaves_its_folder_alone_for_minutes() {
        use std::sync::atomic::Ordering;
        // Windows counts the time asleep as time.
        let night = 8 * 60 * 60;
        let (images, [a, ..], clock, reads) = files_slow_to_fail(Duration::from_secs(night), 1);
        assert_eq!(images.pixels(a, 8, 8), Err(Unread));
        clock.store((night + 5 * 60) * 1000 - 1, Ordering::SeqCst);
        assert_eq!(images.pixels(a, 8, 8), Err(Unread));
        assert_eq!(reads.load(Ordering::SeqCst), 1);
        clock.store((night + 5 * 60) * 1000, Ordering::SeqCst);
        assert!(pixels(&images, a, 8, 8).is_some(), "left alone for longer");
    }

    #[test]
    fn a_file_that_fails_quickly_is_read_again_at_once() {
        use std::sync::atomic::Ordering;
        let (images, [a, ..], _, reads) = files_slow_to_fail(Duration::from_millis(99), 2);
        assert_eq!(images.pixels(a, 8, 8), Err(Unread));
        assert_eq!(images.pixels(a, 8, 8), Err(Unread));
        assert!(pixels(&images, a, 8, 8).is_some());
        assert_eq!(reads.load(Ordering::SeqCst), 3);
    }
}
