//! Image files named by a document: any path at all, so only a regular
//! file is opened, and none is read past its limit.

use std::fs::{File, Metadata};
use std::io::{self, BufReader, Cursor, ErrorKind, Read, Seek, SeekFrom};
use std::path::Path;

use image::ImageFormat;

use crate::{
    MAX_ENTRY_BYTES, MAX_HEADER_BYTES, can_decode, read_header, shown_size, shown_size_in,
};

/// How much of a file is read first. Most headers are in it.
const FIRST_BYTES: u64 = 4096;

/// The size as shown of the image file at `path`, read from its header
/// alone. `None` when it is not there or may not be read, is no regular
/// file, is empty or over [`MAX_ENTRY_BYTES`], or when its header is no
/// image's, or gives a size that isn't decoded (see [`can_decode`]). An
/// error is the disk's, which told none of this: a share that is away, or
/// a read that failed.
pub fn file_size(path: &Path) -> io::Result<Option<(u32, u32)>> {
    match open(path) {
        Ok(Some(file)) => header_size(file),
        Ok(None) => Ok(None),
        Err(e) if is_an_answer(&e) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Whether `error` says something of the file, and not of the disk it
/// would be on: a link to it is broken, and stays so.
fn is_an_answer(error: &io::Error) -> bool {
    #[cfg(unix)]
    if error.raw_os_error() == Some(libc::ELOOP) {
        return true;
    }
    matches!(
        error.kind(),
        ErrorKind::NotFound
            | ErrorKind::NotADirectory
            | ErrorKind::PermissionDenied
            | ErrorKind::InvalidInput
            | ErrorKind::InvalidFilename
    )
}

/// The size [`file_size`] gives for a file that holds `data`: found in the
/// same way, so that a file that hasn't changed has the same.
pub fn size_as_file(data: &[u8]) -> Option<(u32, u32)> {
    header_size(Cursor::new(data)).ok()?
}

/// The size in `file`'s header, as [`file_size`] has it. Read as
/// [`read_header`] does, but for a TIFF or a WebP that its first bytes
/// don't settle: a TIFF's directory may be anywhere, and a WebP's EXIF is
/// after its pixels, so the decoder seeks in those.
fn header_size(file: impl Read + Seek) -> io::Result<Option<(u32, u32)>> {
    let mut file = Noting { file, failed: None };
    let mut start = Vec::new();
    let _ = file.by_ref().take(FIRST_BYTES).read_to_end(&mut start);
    let mut size = shown_size(&start);
    if !matches!(size, Some((_, true))) && file.failed.is_none() {
        size = match image::guess_format(&start) {
            Ok(ImageFormat::Tiff | ImageFormat::WebP) => sought_size(&mut file),
            _ => None,
        };
    }
    let size = match size {
        Some((size, true)) => Some(size),
        // As far as the start of it tells.
        _ if file.failed.is_none() => {
            let _ = file.seek(SeekFrom::Start(start.len() as u64));
            read_header(&mut start.chain(&mut file)).1
        }
        _ => None,
    };
    match file.failed {
        // What was read before may lack the orientation.
        Some(error) => Err(error),
        None => Ok(size.filter(|&size| can_decode(&start, size))),
    }
}

/// The size of the image in `file`, for its decoder to seek and read in it
/// up to a limit, and whether its orientation was read.
fn sought_size(file: &mut (impl Read + Seek)) -> Option<((u32, u32), bool)> {
    file.rewind().ok()?;
    shown_size_in(BufReader::new(Bounded {
        file,
        left: MAX_HEADER_BYTES,
    }))
}

/// Fails once so many bytes were read, however the reader seeks.
struct Bounded<R> {
    file: R,
    left: u64,
}

impl<R: Read> Read for Bounded<R> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        if self.left == 0 {
            return Err(io::Error::other("too much read for a size"));
        }
        let n = self.file.read(into)?;
        // A small one costs a disk as much, so that reads are counted too.
        self.left = self.left.saturating_sub((n as u64).max(4096));
        Ok(n)
    }
}

impl<R: Seek> Seek for Bounded<R> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.file.seek(to)
    }
}

/// Keeps the error a read failed with.
struct Noting<R> {
    file: R,
    failed: Option<io::Error>,
}

impl<R: Read> Read for Noting<R> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        self.file.read(into).map_err(|error| {
            let kind = error.kind();
            // An interrupted read is simply made again.
            if kind != ErrorKind::Interrupted {
                self.failed.get_or_insert(error);
            }
            kind.into()
        })
    }
}

impl<R: Seek> Seek for Noting<R> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.file.seek(to).map_err(|error| {
            let kind = error.kind();
            // A header can name a place that no file has.
            if kind != ErrorKind::InvalidInput {
                self.failed.get_or_insert(error);
            }
            kind.into()
        })
    }
}

/// The whole of the image file at `path`, under the same limits, whatever
/// is in it.
pub fn file_data(path: &Path) -> Option<Vec<u8>> {
    let mut data = Vec::new();
    // A file that grows while it is read is read no further.
    open(path)
        .ok()??
        .take(MAX_ENTRY_BYTES)
        .read_to_end(&mut data)
        .ok()?;
    Some(data)
}

/// The file at `path`, if it may be read. Looked at before it is opened,
/// since opening a device can do something, and after: it may be another
/// file by then.
fn open(path: &Path) -> io::Result<Option<File>> {
    if !readable(&std::fs::metadata(path)?) {
        return Ok(None);
    }
    let file = open_at_once(path)?;
    Ok(readable(&file.metadata()?).then_some(file))
}

/// A regular file with something in it, but not too much. One that says it
/// is empty may be a kernel's, whose read waits.
fn readable(meta: &Metadata) -> bool {
    meta.is_file() && (1..=MAX_ENTRY_BYTES).contains(&meta.len())
}

/// Opens `path` without waiting, as for a FIFO's writer.
fn open_at_once(path: &Path) -> std::io::Result<File> {
    let mut options = File::options();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    options.open(path)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::test_util::{jpeg_claiming, tiff, webp_turned, webp_with_junk};
    use crate::{MAX_ENTRY_BYTES, MAX_JPEG_PIXELS, MAX_PIXELS};

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        image::RgbImage::new(width, height)
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
        out.into_inner()
    }

    /// The size of a file on a disk that can be read.
    fn size(path: &Path) -> Option<(u32, u32)> {
        file_size(path).expect("the disk answers")
    }

    fn file(dir: &tempfile::TempDir, name: &str, data: &[u8]) -> PathBuf {
        let path = dir.path().join(name);
        std::fs::write(&path, data).unwrap();
        path
    }

    #[test]
    fn an_image_file_gives_its_size_and_its_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let data = png(7, 5);
        let path = file(&dir, "a.png", &data);
        assert_eq!(size(&path), Some((7, 5)));
        assert_eq!(file_data(&path), Some(data));
    }

    #[test]
    fn a_missing_or_broken_file_has_no_size() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(size(&dir.path().join("no.png")), None);
        assert_eq!(size(&file(&dir, "text.png", b"not a picture")), None);
        assert_eq!(size(&file(&dir, "empty.png", b"")), None);
        assert_eq!(file_data(&file(&dir, "empty2.png", b"")), None);
    }

    #[test]
    fn a_disk_that_fails_is_told_from_a_broken_link() {
        /// Reads `data`, and then fails.
        struct Fails<'a>(Cursor<&'a [u8]>);
        impl Read for Fails<'_> {
            fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
                match self.0.read(into)? {
                    0 => Err(ErrorKind::TimedOut.into()),
                    n => Ok(n),
                }
            }
        }
        impl Seek for Fails<'_> {
            fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
                self.0.seek(to)
            }
        }
        let data = png(7, 5);
        assert_eq!(header_size(Cursor::new(&data)).unwrap(), Some((7, 5)));
        assert_eq!(header_size(Cursor::new(&data[..10])).unwrap(), None);
        for read in [0, 10, data.len()] {
            let error = header_size(Fails(Cursor::new(&data[..read]))).unwrap_err();
            assert_eq!(error.kind(), ErrorKind::TimedOut, "after {read}");
            assert!(!is_an_answer(&error));
        }
        // No name a file can have, and one through a file, not a folder.
        let dir = tempfile::tempdir().unwrap();
        let path = file(&dir, "a.png", &data);
        for link in [dir.path().join("a\0"), path.join("b.png")] {
            assert_eq!(size(&link), None, "{link:?}");
        }
    }

    #[test]
    fn an_image_of_too_many_pixels_has_no_size() {
        // A BMP is a header and rows: a header alone gives its size.
        let bmp = |width: i32, height: i32| {
            let mut data = b"BM".to_vec();
            for n in [54, 0, 54, 40, width, height, 1 | 24 << 16, 0, 0, 0, 0, 0, 0] {
                data.extend(i32::to_le_bytes(n));
            }
            data
        };
        let dir = tempfile::tempdir().unwrap();
        let side = (MAX_PIXELS / 8192) as i32;
        assert_eq!(
            size(&file(&dir, "most.bmp", &bmp(8192, side))),
            Some((8192, side as u32))
        );
        assert_eq!(size(&file(&dir, "over.bmp", &bmp(8192, side + 1))), None);
    }

    #[test]
    fn a_jpeg_has_its_size_up_to_the_limit_for_jpegs() {
        let of = |width, height, tag| {
            header_size(Cursor::new(jpeg_claiming(width, height, tag))).unwrap()
        };
        // 48 megapixels, and turned a quarter.
        assert_eq!(of(8000, 6000, None), Some((8000, 6000)));
        assert_eq!(of(8000, 6000, Some(6)), Some((6000, 8000)));
        let most = (MAX_JPEG_PIXELS / 8192) as u16;
        assert_eq!(of(8192, most, None), Some((8192, most.into())));
        assert_eq!(of(8192, most + 1, None), None);
    }

    /// Counts the reads made, and the bytes they gave.
    struct Counts {
        data: Cursor<Vec<u8>>,
        reads: u64,
        bytes: u64,
    }

    impl Read for Counts {
        fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
            let n = self.data.read(into)?;
            self.reads += 1;
            self.bytes += n as u64;
            Ok(n)
        }
    }

    impl Seek for Counts {
        fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
            self.data.seek(to)
        }
    }

    /// The size of the image file `data`, and the reads and bytes it took.
    fn counted(data: Vec<u8>) -> (Option<(u32, u32)>, u64, u64) {
        let mut file = Counts {
            data: Cursor::new(data),
            reads: 0,
            bytes: 0,
        };
        let size = header_size(&mut file).unwrap();
        (size, file.reads, file.bytes)
    }

    #[test]
    fn a_large_tiff_has_a_size() {
        let data = tiff(3000, 3000);
        assert!(data.len() as u64 > MAX_HEADER_BYTES);
        let (size, _, bytes) = counted(data);
        assert_eq!(size, Some((3000, 3000)));
        assert!(bytes < 100_000, "{bytes} bytes read");
    }

    #[test]
    fn a_large_webp_has_its_size_as_turned() {
        let data = webp_with_junk(&webp_turned(100), MAX_HEADER_BYTES as u32, 1);
        let (size, _, bytes) = counted(data);
        assert_eq!(size, Some((8, 16)));
        assert!(bytes < 100_000, "{bytes} bytes read");
    }

    #[test]
    fn a_size_is_looked_for_in_a_bounded_part_of_a_file() {
        // Nothing but small chunks, and ones just past what a read gets.
        for (size, count) in [(8, 1_500_000), (8 * 1024, 4_000)] {
            let data = webp_with_junk(&webp_turned(100), size, count);
            assert!(data.len() as u64 > 2 * MAX_HEADER_BYTES);
            let (found, reads, bytes) = counted(data);
            assert_eq!(found, None);
            assert!(bytes <= 2 * MAX_HEADER_BYTES + 4096, "{bytes} bytes read");
            assert!(reads < 5_000, "{reads} reads");
        }
    }

    #[test]
    fn an_ordinary_image_is_read_no_further_than_its_header() {
        // Noise, so that it stays large.
        let mut seed = 1u32;
        let noise = image::RgbImage::from_fn(300, 200, |_, _| {
            image::Rgb([(); 3].map(|()| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 24) as u8
            }))
        });
        use image::ImageFormat::*;
        for format in [Png, Jpeg, WebP, Bmp, Gif] {
            let mut data = Cursor::new(Vec::new());
            noise.write_to(&mut data, format).unwrap();
            let data = data.into_inner();
            assert!(data.len() > 40_000, "{format:?}");
            let (size, _, bytes) = counted(data);
            assert_eq!(size, Some((300, 200)), "{format:?}");
            assert_eq!(bytes, 4096, "{format:?}");
        }
    }

    #[test]
    fn a_file_over_the_limit_is_not_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = file(&dir, "big.png", &png(7, 5));
        // Sparse: no such bytes are written.
        let grown = File::options().write(true).open(&path).unwrap();
        grown.set_len(MAX_ENTRY_BYTES + 1).unwrap();
        assert_eq!(size(&path), None);
        assert_eq!(file_data(&path), None);
    }

    #[test]
    fn a_folder_is_not_an_image() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(size(dir.path()), None);
        assert_eq!(file_data(dir.path()), None);
    }

    /// What `read` gives, from a thread of its own: a read that hangs fails
    /// the test. The limit only stops a hang.
    #[cfg(unix)]
    fn in_time<T: Send + 'static>(read: impl FnOnce() -> T + Send + 'static) -> T {
        let (told, answer) = std::sync::mpsc::channel();
        std::thread::spawn(move || told.send(read()));
        answer
            .recv_timeout(std::time::Duration::from_secs(30))
            .expect("the read hung")
    }

    #[cfg(unix)]
    fn fifo(dir: &tempfile::TempDir) -> PathBuf {
        let path = dir.path().join("fifo.png");
        let made = std::process::Command::new("mkfifo").arg(&path).status();
        assert!(made.unwrap().success());
        path
    }

    #[cfg(unix)]
    #[test]
    fn a_fifo_or_a_device_is_not_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = fifo(&dir);
        assert_eq!(
            in_time(move || (size(&path), file_data(&path))),
            (None, None)
        );
        let device = Path::new("/dev/zero");
        assert_eq!(in_time(|| (size(device), file_data(device))), (None, None));
    }

    /// A FIFO put in a file's place after it was looked at: the open does
    /// not wait for a writer, and what it opened is not readable.
    #[cfg(unix)]
    #[test]
    fn opening_a_fifo_does_not_wait() {
        let dir = tempfile::tempdir().unwrap();
        let path = fifo(&dir);
        let opened = in_time(move || open_at_once(&path)).unwrap();
        assert!(!readable(&opened.metadata().unwrap()));
    }
}
