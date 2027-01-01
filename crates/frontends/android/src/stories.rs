//! Where words are in a document, for the tests of the app that carry out
//! the stories in `stories/`. Not in the app itself.

use noido_engine::EngineError;
use noido_text::{Joined, PageText, Place, Query, Rect};

use crate::Book;

/// The page and the area of each line of `words`, which are to be in the
/// document once.
pub(crate) fn lines_of(book: &Book, words: &str) -> Result<Vec<(usize, Rect)>, String> {
    let query = Query::new(words).ok_or("no words")?;
    let pages = texts(book)?;
    let passage = Joined::new(pages.iter().enumerate().collect()).into_passage();
    let whole: std::ops::Range<Place> = (0, 0)..(usize::MAX, 0);
    let found = match passage.find_within(whole, &query)[..] {
        [found] => found,
        [] => return Err(format!("not in the document: {words}")),
        _ => return Err(format!("more than once in the document: {words}")),
    };
    let ((first, from), (last, to)) = (found.start, found.end);
    let on = |page: usize| {
        let text = &pages[page];
        let start = if page == first { from } else { 0 };
        let end = if page == last { to } else { text.char_count() };
        text.rects(start..end)
            .into_iter()
            .map(move |line| (page, line))
    };
    Ok((first..=last).flat_map(on).collect())
}

/// The text of each page.
fn texts(book: &Book) -> Result<Vec<PageText>, String> {
    let marked = book.locations.reflows();
    book.ask(move |document| {
        let text = |page| -> Result<PageText, EngineError> {
            let size = document.page_size(page)?;
            let glyphs = noido_text::on_page(document.text(page)?, size.width, size.height);
            Ok(match marked {
                true => PageText::with_marked_hyphens(glyphs),
                false => PageText::new(glyphs),
            })
        };
        (0..document.page_count()).map(text).collect()
    })
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use noido_core::Typography;

    use super::*;

    fn garden() -> Book {
        let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../fixtures/garden.md");
        Book::open(&file, &Typography::pocketbook()).unwrap()
    }

    #[test]
    fn words_are_found_on_their_lines() {
        let book = garden();
        let one = lines_of(&book, "the GATE stuck").unwrap();
        assert_eq!(one.len(), 1);
        let (page, line) = one[0];
        assert_eq!(page, 0);
        assert!(line.width > line.height && line.height > 5.0, "{line:?}");
        let sentence = "The gate stuck again this year, and it took two of us to lift it over";
        let many = lines_of(&book, sentence).unwrap();
        assert!(many.len() > 1, "{many:?}");
        assert_eq!(many[0].1.y, line.y);
        assert!(many[1].1.y > line.y);
    }

    #[test]
    fn words_that_are_not_there_once_are_an_error() {
        let why = |words| lines_of(&garden(), words).unwrap_err();
        assert_eq!(why("old ones"), "not in the document: old ones");
        assert_eq!(why("the"), "more than once in the document: the");
    }
}
