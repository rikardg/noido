//! Image files named by a document: any path at all, so only a regular
//! file is opened, and none is read past its limit.

use std::fs::{File, Metadata};
use std::io::{self, ErrorKind, Read};
use std::path::Path;

use crate::{MAX_ENTRY_BYTES, can_decode, read_header};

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

/// The size in `file`'s header, as [`file_size`] has it.
fn header_size(file: impl Read) -> io::Result<Option<(u32, u32)>> {
    let mut file = Noting { file, failed: None };
    let (data, size) = read_header(&mut file);
    match file.failed {
        // What was read before may lack the orientation.
        Some(error) => Err(error),
        None => Ok(size.filter(|&size| can_decode(&data, size))),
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
    use std::io::Cursor;
    use std::path::PathBuf;

    use super::*;
    use crate::test_util::jpeg_claiming;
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
        struct Fails<'a>(&'a [u8]);
        impl Read for Fails<'_> {
            fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
                match self.0.read(into)? {
                    0 => Err(ErrorKind::TimedOut.into()),
                    n => Ok(n),
                }
            }
        }
        let data = png(7, 5);
        assert_eq!(header_size(data.as_slice()).unwrap(), Some((7, 5)));
        assert_eq!(header_size(&data[..10]).unwrap(), None);
        for read in [0, 10, data.len()] {
            let error = header_size(Fails(&data[..read])).unwrap_err();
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
        let of = |width, height, tag| header_size(&jpeg_claiming(width, height, tag)[..]).unwrap();
        // 48 megapixels, and turned a quarter.
        assert_eq!(of(8000, 6000, None), Some((8000, 6000)));
        assert_eq!(of(8000, 6000, Some(6)), Some((6000, 8000)));
        let most = (MAX_JPEG_PIXELS / 8192) as u16;
        assert_eq!(of(8192, most, None), Some((8192, most.into())));
        assert_eq!(of(8192, most + 1, None), None);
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
