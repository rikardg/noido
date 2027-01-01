//! The stories in `stories/`: end-to-end tests that the Android app shares.
//! See `docs/superpowers/specs/2027-01-01-stories-design.md`.

mod reader;

/// Reads the stories of both apps, so that each fails on a mistake in any.
#[test]
fn all_stories_can_be_run() {
    let problems = reader::problems(&[]);
    assert!(problems.is_empty(), "\n{}", problems.join("\n"));
}
