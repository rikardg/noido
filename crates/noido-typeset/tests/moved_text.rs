//! Highlights and notes are where their text is after an edit, whatever the
//! layouts were before and after it.

mod laid_out;

use laid_out::{LaidOut, epub, presets};
use noido_core::{Annotation, HighlightColour, Location, Note, anchor, quote_in_flow};

impl LaidOut {
    /// Where `words` are first, without what the layout adds in them.
    fn find(&self, words: &str) -> Option<(Location, Location)> {
        let mut chars = Vec::new();
        for (page, text) in self.texts.iter().enumerate() {
            let text: Vec<char> = text.text().chars().collect();
            for (offset, run) in self.map.runs_on(page) {
                let char = |i| Location {
                    char: run.start.char + i,
                    ..run.start
                };
                chars.extend((0..run.chars).map(|i| (text[offset + i], char(i))));
            }
        }
        let words: Vec<char> = words.chars().collect();
        let found = |at: &[(char, Location)]| at.iter().map(|(c, _)| c).eq(&words);
        let on = chars.windows(words.len()).find(|at| found(at))?;
        let (first, last) = (on[0].1, on[words.len() - 1].1);
        let end = Location {
            char: last.char + 1,
            ..last
        };
        Some((first, end))
    }

    fn quoted(&self, mut made: Annotation) -> Annotation {
        made.quote = quote_in_flow(&made, &self.pages()).unwrap();
        assert!(made.quote.is_some());
        made
    }

    fn highlight(&self, words: &str) -> Annotation {
        let (start, end) = self.find(words).unwrap_or_else(|| panic!("no {words:?}"));
        self.quoted(Annotation::range(start, end, HighlightColour::Yellow))
    }

    /// A note right before `words`.
    fn note(&self, words: &str) -> Annotation {
        let (start, _) = self.find(words).unwrap_or_else(|| panic!("no {words:?}"));
        self.quoted(Annotation::spot(start, Note::new("n")))
    }

    /// `h` after its text was looked for here.
    fn anchored(&self, h: &Annotation) -> Annotation {
        let mut answer = anchor(std::slice::from_ref(h), &self.pages(), true, true);
        assert!(!answer.unsettled);
        answer.items.remove(0)
    }
}

type Make = fn(&LaidOut, &str) -> Annotation;

/// What `make` made at `words` in `old` is at `there` in `new`, or hidden
/// without, in every layout of both; and is found in place from then on.
fn goes(make: Make, words: &str, old: &[u8], new: &[u8], there: Option<&str>) {
    let layouts = |bytes: &[u8]| presets().map(|p| LaidOut::new(bytes.to_vec(), &p));
    let versions = layouts(new);
    for before in layouts(old) {
        let made = make(&before, words);
        for after in &versions {
            let found = after.anchored(&made);
            let expected = match there {
                Some(there) => make(after, there),
                None => Annotation {
                    orphaned: true,
                    ..made.clone()
                },
            };
            // A note may be at markup before the words, and is shown at them.
            let shown = |h: &Annotation| (h.carets(&after.map), h.quote.clone(), h.orphaned);
            assert_eq!(shown(&found), shown(&expected), "{words:?}");
            assert_eq!(after.anchored(&found), found, "{words:?} again");
        }
    }
}

fn follows(words: &str, old: &str, new: &str) {
    goes(
        LaidOut::highlight,
        words,
        old.as_bytes(),
        new.as_bytes(),
        Some(words),
    );
}

fn is_hidden(words: &str, old: &str, new: &str) {
    goes(
        LaidOut::highlight,
        words,
        old.as_bytes(),
        new.as_bytes(),
        None,
    );
}

const FOX: &str = "The first line is here, as it was.\n\nA fox jumps over the lazy dog today. \
                   It was *not* a cat.\n\n## A heading\n\nThe last words are said.\n";

#[test]
fn text_added_before_a_highlight_moves_it_along() {
    for new in [
        format!("Added.\n\n{FOX}"),
        format!("# Added\n\n- one\n- two\n\n{FOX}"),
        FOX.replace("A fox", "Here is something new. A fox"),
        FOX.replace("A fox", "**A** fox"),
        FOX.replace("fox", "very quick and very brown fox"),
        FOX.replace("The first line is here, as it was.\n\n", ""),
    ] {
        for words in [
            "lazy dog",
            "over the lazy dog today",
            "was not a",
            "last words",
        ] {
            follows(words, FOX, &new);
        }
        // Its own words are others: hidden, until they are back.
        is_hidden("lazy dog", FOX, &new.replace("lazy", "idle"));
    }
}

#[test]
fn a_note_at_a_paragraphs_start_stays_there() {
    for new in [
        format!("Added.\n\n{FOX}"),
        FOX.replace("A fox", "A third paragraph.\n\nA fox"),
        FOX.replace("The first line", "The very first line"),
        // As much as there is of a break.
        format!("I {FOX}"),
        FOX.replace("as it was.", "as it was.\n\n---"),
    ] {
        for words in ["A fox", "A heading", "The last", "words are"] {
            // With new text right before it, it stays after the old.
            let there = match words {
                "A fox" if new.contains("third") => "A third",
                _ => words,
            };
            goes(
                LaidOut::note,
                words,
                FOX.as_bytes(),
                new.as_bytes(),
                Some(there),
            );
        }
    }
}

#[test]
fn a_copy_is_not_taken_for_the_sentence_that_is_gone() {
    let copy = "The harbour wall was built to last a hundred years.";
    let old = format!("Before the one.\n\n{copy}\n\nBetween the two.\n\n{copy}\n\nAt the end.\n");
    // The highlight is on the first.
    is_hidden(copy, &old, &old.replacen(&format!("{copy}\n\n"), "", 1));
    let left = old.replace(&format!("two.\n\n{copy}"), "two.");
    follows(copy, &old, &format!("Added.\n\n{left}"));
}

#[test]
fn a_short_word_is_not_put_on_another_one() {
    let old = "They sat on the old wall by the grey sea and ate.\n";
    let new = "New.\n\nThere is a wall around some garden and it is high.\n";
    is_hidden("wall", old, new);
    follows("wall", old, &format!("Added.\n\n{old}\n{new}"));
}

/// The few letters next to it are beside other words too.
#[test]
fn a_short_neighbour_at_the_edge_of_the_text_moves_nothing_to_other_text() {
    let note = |words: &str, old: &str, new: &str, there: Option<&str>| {
        goes(LaidOut::note, words, old.as_bytes(), new.as_bytes(), there);
    };
    let body = "Buy the milk today and the bread.\n\nThings we have to do later: paint.\n";
    let old = format!("# To do\n\n{body}");
    // The title has another name, and then its text is gone too.
    let renamed = format!("# Tasks for the week\n\n{body}");
    note("Buy", &old, &renamed, Some("Buy"));
    follows("Buy", &old, &renamed);
    let gone = "# Plan\n\nWe have to do it. Nothing else.\n";
    note("Buy", &old, gone, None);
    note(
        "Buy",
        "I\n\nBuy the milk.\n",
        "# Diary\n\nI was here.\n",
        None,
    );
    // The text starts there still.
    note("Buy", &old, "To do\n\nPaint.\n", Some("Paint"));

    let old = "The cat is black and sleeps.\n\nIn spring all is well.\n";
    is_hidden(
        "cat",
        old,
        "In spring all is well. Then came the cat of my aunt.\n",
    );
    follows("cat", old, &format!("Added.\n\n{old}"));
    let old = "Read this. Things to do: all done.\n";
    is_hidden(
        "done",
        old,
        "Read this. I was done. Then more things came along.\n",
    );
    follows("done", old, &format!("Added.\n\n{old}"));
}

/// There is nothing before it to go by, and what is after it is other text.
/// Enough of the old text right after it is.
#[test]
fn a_short_highlight_at_the_very_start_is_hidden_by_new_text_after_it() {
    let old = "Harbour walls are built to last for a hundred years.\n";
    let with = |added: &str, before: &str| old.replacen(before, &format!("{added}{before}"), 1);
    is_hidden("Harbour", old, &with(" and garden", " walls"));
    follows("Harbour", old, &with("still ", "built"));
    // One that is long is found by its own words.
    let long = "Harbour walls are built to last";
    follows(long, old, &with(" not", " for a hundred"));
}

#[test]
fn text_in_lists_tables_and_broken_words_is_found() {
    let mut rows = String::from("| Name | Remark |\n|---|---|\n");
    for n in 0..40 {
        rows += &format!("| tree {n} | internationalization{n} |\n");
    }
    let old = format!(
        "- buy the milk today\n- buy the eggs today\n  1. of the incomprehensibilities\n\n{rows}\n\
         Representational considerations characteristically matter.\n"
    );
    let new = format!(
        "Added.\n\n- buy the tea\n{}",
        old.replace("| tree 3 ", "| tree x | y |\n| tree 3 ")
    );
    for words in [
        "buy the eggs today",
        "eggs",
        "incomprehensibilities",
        "tree 1",
        "tree 21",
        "internationalization33",
        "representational considerations characteristically",
    ] {
        let words = words.replace("representational", "Representational");
        follows(&words, &old, &new);
        follows(&words, &new, &old);
    }
}

#[test]
fn a_chapter_may_be_added_changed_or_moved() {
    let one = "<p>The first line is here.</p><p>A fox jumps over the lazy dog today.</p>";
    let two = "<h1>Harbour</h1><p>The wall was built to last a hundred years.</p>";
    let three = "<p>The last words are said by the keeper.</p>";
    let old = epub(&[one, two, three]);
    for new in [
        epub(&["<p>A preface.</p>", one, two, three]),
        epub(&[two, three, one]),
        epub(&[three, &format!("{two}<p>More.</p>{one}")]),
        epub(&[
            one,
            &two.replace("<p>", "<p>It was a good old one. "),
            three,
        ]),
        epub(&[&format!("{one}{two}"), three]),
    ] {
        for words in ["over the lazy dog", "built to last", "Harbour", "words are"] {
            goes(LaidOut::highlight, words, &old, &new, Some(words));
        }
    }
}
