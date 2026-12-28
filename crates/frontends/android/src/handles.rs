//! The open books and the shelves, by the number that Kotlin has for each,
//! and the pixels it is given.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use noido_engine::Rgba8Image;

use crate::{Book, Shelf};

struct Books {
    open: HashMap<i64, Arc<Book>>,
    /// The number given last. None is given twice, so an old one can't
    /// reach another book.
    last: i64,
}

static BOOKS: Mutex<Option<Books>> = Mutex::new(None);

fn with_books<T>(run: impl FnOnce(&mut Books) -> T) -> T {
    let mut books = BOOKS.lock().unwrap_or_else(PoisonError::into_inner);
    run(books.get_or_insert_with(|| Books {
        open: HashMap::new(),
        last: 0,
    }))
}

/// Keeps `book` open until [`close`], under a number that is never 0.
pub(crate) fn add(book: Book) -> i64 {
    with_books(|books| {
        books.last += 1;
        books.open.insert(books.last, Arc::new(book));
        books.last
    })
}

pub(crate) fn book(handle: i64) -> Result<Arc<Book>, String> {
    with_books(|books| books.open.get(&handle).cloned())
        .ok_or_else(|| "the document is closed".into())
}

/// Closes a book, also for those who are waiting for a page of it. Does
/// nothing if it is closed.
pub(crate) fn close(handle: i64) {
    let closed = with_books(|books| books.open.remove(&handle));
    if let Some(book) = closed {
        book.close();
    }
}

/// The app has one, for as long as it runs. Tests have one each.
static SHELVES: Mutex<Vec<Arc<Shelf>>> = Mutex::new(Vec::new());

pub(crate) fn add_shelf(shelf: Shelf) -> i64 {
    let mut shelves = SHELVES.lock().unwrap_or_else(PoisonError::into_inner);
    shelves.push(Arc::new(shelf));
    shelves.len() as i64
}

pub(crate) fn shelf(handle: i64) -> Result<Arc<Shelf>, String> {
    let shelves = SHELVES.lock().unwrap_or_else(PoisonError::into_inner);
    let place = usize::try_from(handle)
        .ok()
        .and_then(|at| at.checked_sub(1));
    (place.and_then(|at| shelves.get(at).cloned())).ok_or_else(|| "no such shelf".into())
}

/// Copies `image` to the start of `buffer`, and gives its size as one
/// number: the width in the upper half, the height in the lower.
pub(crate) fn hand_over(image: &Rgba8Image, buffer: &mut [u8]) -> Result<i64, String> {
    let pixels = image.pixels();
    buffer
        .get_mut(..pixels.len())
        .ok_or("the buffer is too small for the page")?
        .copy_from_slice(pixels);
    Ok(i64::from(image.width()) << 32 | i64::from(image.height()))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use noido_core::Typography;

    use super::*;

    fn open() -> i64 {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../fixtures/two-pages.pdf");
        add(Book::open(&path, &Typography::pocketbook()).unwrap())
    }

    fn why(handle: i64) -> String {
        book(handle).err().expect("it is open")
    }

    #[test]
    fn a_book_is_found_until_it_is_closed() {
        let handle = open();
        assert_eq!(book(handle).unwrap().page_sizes().len(), 2);
        close(handle);
        assert_eq!(why(handle), "the document is closed");
        close(handle);
        assert_eq!(why(handle), "the document is closed");
    }

    #[test]
    fn numbers_are_not_used_again() {
        let first = open();
        close(first);
        let second = open();
        assert_ne!(first, second);
        assert_eq!(why(first), "the document is closed");
        close(second);
    }

    #[test]
    fn no_book_has_the_number_nought() {
        assert_ne!(open(), 0);
        assert_eq!(why(0), "the document is closed");
        assert_eq!(why(-1), "the document is closed");
    }

    #[test]
    fn closing_reaches_those_who_have_the_book() {
        let handle = open();
        let mine = book(handle).unwrap();
        close(handle);
        assert_eq!(
            mine.draw_page(0, 10, 10).unwrap_err(),
            "the document is closed"
        );
    }

    fn image() -> Rgba8Image {
        Rgba8Image::from_premultiplied(2, 1, vec![1, 2, 3, 4, 5, 6, 7, 8]).unwrap()
    }

    #[test]
    fn an_image_is_at_the_start_of_the_buffer_with_its_size() {
        let mut buffer = [0; 10];
        assert_eq!(hand_over(&image(), &mut buffer), Ok(2 << 32 | 1));
        assert_eq!(buffer, [1, 2, 3, 4, 5, 6, 7, 8, 0, 0]);
    }

    #[test]
    fn a_buffer_that_is_too_small_is_left_alone() {
        let mut buffer = [0; 7];
        assert!(hand_over(&image(), &mut buffer).is_err());
        assert_eq!(buffer, [0; 7]);
    }
}
