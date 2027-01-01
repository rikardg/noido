//! The stories in `stories/`: end-to-end tests that the Android app shares.
//! See `docs/superpowers/specs/2027-01-01-stories-design.md`.

mod driver;
mod reader;
mod window;

use super::*;
use driver::Noido;
use reader::{Steps, Story};

/// Makes a test of each story, which is in the file of that name with `-`
/// for `_`.
macro_rules! stories {
    ($($name:ident,)*) => {
        $(
            #[test]
            fn $name() {
                run(stringify!($name));
            }
        )*

        /// Reads the stories of both apps, so that each fails on a mistake in
        /// any, and a story without a test is noticed.
        #[test]
        fn all_stories_can_be_run() {
            let problems = reader::problems(&[$(stringify!($name)),*]);
            assert!(problems.is_empty(), "\n{}", problems.join("\n"));
        }
    };
}

stories! {
    closing_when_saving_fails,
    file_edited_just_before_quitting,
    file_edited_while_closed,
    file_edited_while_open,
    file_written_in_place_while_open,
    highlight_just_before_quitting,
    new_note_being_written_when_quitting,
    note_being_written_when_quitting,
    reading_place_after_quitting,
    reading_place_while_file_is_edited,
}

/// Carries out the story `name`, and says at which line it goes wrong.
fn run(name: &str) {
    let read = Steps::read().and_then(|steps| Story::read(&name.replace('_', "-"), &steps));
    let story = read.unwrap_or_else(|why| panic!("{why}"));
    // Shown if it fails, also where the app itself does.
    eprintln!("{}", story.title);
    let mut noido = started(&story);
    for step in &story.steps {
        let place = story.place(step);
        eprintln!("{place}");
        if let Err(why) = noido.carry_out(step) {
            panic!("{place}\n    {why}");
        }
    }
}

fn started(story: &Story) -> Noido {
    Noido::start(&story.document).unwrap_or_else(|why| panic!("{why}"))
}

/// Carries out `steps`, each with the start of what is wrong with it, or
/// nothing where it goes well.
#[track_caller]
fn go_wrong(steps: &[(&str, &str)]) {
    let lines: Vec<&str> = steps.iter().map(|(line, _)| *line).collect();
    let text = format!(
        "A title\napps: desktop\ndocument: garden.md\n{}",
        lines.join("\n")
    );
    let story = Story::parse("here", &text, &Steps::read().unwrap()).unwrap();
    let mut noido = started(&story);
    for (step, (line, expected)) in story.steps.iter().zip(steps) {
        let why = noido.carry_out(step).err().unwrap_or_default();
        let as_expected = why.starts_with(expected) && why.is_empty() == expected.is_empty();
        assert!(as_expected, "{line}: {why:?}, not {expected:?}");
    }
}

/// Otherwise a story could pass whatever the app does.
#[test]
fn highlights_that_are_not_as_expected_are_noticed() {
    go_wrong(&[
        (
            "expect highlights \"young ones alone\"",
            "not highlighted: young ones alone",
        ),
        ("highlight \"young ones\"", ""),
        (
            "expect highlights \"young ones alone\"",
            "not highlighted: young ones alone\n    highlighted on page 1: young ones",
        ),
        ("highlight \"alone until\"", ""),
        (
            "expect highlights \"young ones\"",
            "highlighted on page 1: alone",
        ),
        (
            "expect highlights \"young ones alone until\"",
            "not highlighted: young ones alone until\n    highlighted on page 1: young ones",
        ),
        ("expect highlights \"alone until\", \"young ones\"", ""),
        (
            "expect highlights \"old ones\"",
            "not in the document: old ones",
        ),
        (
            "expect highlights \"the\"",
            "more than once in the document: the",
        ),
    ]);
}

#[test]
fn notes_that_are_not_as_expected_are_noticed() {
    go_wrong(&[
        (
            "expect note \"One\" at \"Broad beans\"",
            "no step has written the note: One",
        ),
        ("write note before \"Broad beans\": \"One\"", ""),
        ("finish note", ""),
        ("expect note \"One\" at \"Broad beans\"", ""),
        ("finish note", "no note is being written"),
        ("write note before \"Snails come\": \"Two\"", ""),
        ("expect note \"One\" at \"Broad beans\"", ""),
        ("expect note \"Two\" at \"Snails come\"", ""),
        (
            "expect note \"Two\" at \"Broad beans\"",
            "the note at the words has another text",
        ),
        (
            "expect note \"One\" at \"Spinach\"",
            "no note is at the words",
        ),
    ]);
}

#[test]
fn a_question_or_a_window_that_is_not_as_expected_is_noticed() {
    go_wrong(&[
        ("expect closed", "the window is still open"),
        ("answer \"Cancel\"", "nothing is asked"),
        ("highlight \"young ones alone\"", ""),
        ("block saving", ""),
        ("quit at once", ""),
        ("open again", "noido is still open"),
        ("expect question \"Quit anyway?\"", ""),
        ("expect closed", "the window is still open"),
        ("answer \"Quit anyway\"", ""),
        ("expect closed", ""),
        ("see \"garden\"", "noido is closed"),
        ("allow saving", ""),
        ("quit", "noido is closed"),
        ("open again", ""),
        (
            "expect highlights \"young ones alone\"",
            "not highlighted: young ones alone",
        ),
    ]);
}

#[test]
fn a_note_is_written_on() {
    go_wrong(&[
        ("highlight \"young ones alone\"", ""),
        ("write note on \"young ones alone\": \"One\"", ""),
        ("finish note", ""),
        ("write note on \"young ones alone\": \", two\"", ""),
        ("expect note \"One, two\" at \"young ones alone\"", ""),
        (
            "expect note \"One\" at \"young ones alone\"",
            "no step has written the note: One",
        ),
    ]);
}

#[test]
fn another_place_than_the_one_shown_is_noticed() {
    go_wrong(&[
        ("expect reading at \"The gate stuck\"", ""),
        (
            "expect reading at \"lost their labels\"",
            "no whole line of the words is on the part that is shown",
        ),
        ("read on to \"lost their labels\"", ""),
        ("expect reading at \"lost their labels\"", ""),
        (
            "expect reading at \"The gate stuck\"",
            "no whole line of the words is on the part that is shown",
        ),
    ]);
}

/// When noido shows it, no step could tell.
#[test]
fn a_changed_file_is_to_be_seen_first() {
    go_wrong(&[
        ("add paragraph at top: \"A wet spring.\"", ""),
        (
            "highlight \"young ones alone\"",
            "the file has changed: `see` what is new in it first",
        ),
        ("see \"A wet spring.\"", ""),
        (
            "see \"A dry spring.\"",
            "not in the document: A dry spring.",
        ),
        ("highlight \"young ones alone\"", ""),
        ("expect highlights \"young ones alone\"", ""),
    ]);
}
