//! Reading the story files, and what makes one wrong.

use std::path::{Path, PathBuf};

const APPS: [&str; 2] = ["desktop", "android"];

/// The steps that close noido, one of which `open again` needs before it.
const CLOSING: [&str; 3] = ["quit", "quit at once", "close window"];
const OPENING: &str = "open again";

/// The steps there are, from `stories/steps.txt`.
pub(super) struct Steps(Vec<Known>);

/// A step in the list.
struct Known {
    /// Its text with `"…"` for each text in it: see [`Step::shape`].
    shape: String,
    apps: Vec<String>,
}

pub(super) struct Story {
    /// The file, as errors name it.
    file: String,
    pub(super) title: String,
    pub(super) apps: Vec<String>,
    pub(super) document: String,
    pub(super) steps: Vec<Step>,
}

/// One line of a story.
#[derive(Debug, PartialEq)]
pub(super) struct Step {
    line: usize,
    text: String,
    /// The step as it is in the list.
    pub(super) shape: String,
    /// The texts in it.
    pub(super) texts: Vec<String>,
}

impl Steps {
    pub(super) fn read() -> Result<Steps, String> {
        let text = std::fs::read_to_string(repo().join("stories/steps.txt"));
        Steps::parse(&text.map_err(|e| format!("stories/steps.txt: {e}"))?)
    }

    fn parse(text: &str) -> Result<Steps, String> {
        let mut steps = Steps(Vec::new());
        for (line, text) in numbered(text).filter(|(_, text)| !text.starts_with('#')) {
            let wrong = |why: String| format!("stories/steps.txt:{line}: {why}");
            let (apps, shape) = (text.split_once('|'))
                .ok_or_else(|| wrong("no | between the apps and the step".to_owned()))?;
            let shape = shape.trim().to_owned();
            if steps.0.iter().any(|known| known.shape == shape) {
                return Err(wrong(format!("there already: {shape}")));
            }
            let apps = apps_in(apps).map_err(wrong)?;
            steps.0.push(Known { shape, apps });
        }
        Ok(steps)
    }

    /// The step with the shape of `text`, and the texts in it.
    fn find(&self, text: &str) -> Result<(&Known, Vec<String>), String> {
        // What is between quotes is every second piece.
        let pieces: Vec<&str> = text.split('"').collect();
        if pieces.len().is_multiple_of(2) {
            return Err(format!("a \" is missing: {text}"));
        }
        let texts = pieces.iter().skip(1).step_by(2);
        let texts: Vec<String> = texts.map(|text| (*text).to_owned()).collect();
        if texts.iter().any(|text| text.trim().is_empty()) {
            return Err(format!("an empty text: {text}"));
        }
        let around: Vec<&str> = pieces.into_iter().step_by(2).collect();
        let shape = around.join("\"…\"");
        // Any number of texts at the end.
        let mut one = shape.as_str();
        while let Some(fewer) = one.strip_suffix(", \"…\"") {
            one = fewer;
        }
        let many = format!("{one}, …");
        let known = |known: &&Known| known.shape == shape || known.shape == many;
        let found = self.0.iter().find(known);
        let found = found.ok_or_else(|| format!("no such step in steps.txt: {text}"))?;
        Ok((found, texts))
    }
}

/// The lines of `text` with something in them, and their numbers.
fn numbered(text: &str) -> impl Iterator<Item = (usize, &str)> {
    (1..)
        .zip(text.lines().map(str::trim))
        .filter(|(_, line)| !line.is_empty())
}

fn apps_in(list: &str) -> Result<Vec<String>, String> {
    let apps = list.split(',').map(str::trim);
    apps.map(|app| match APPS.contains(&app) {
        true => Ok(app.to_owned()),
        false => Err(format!("unknown app: {app}")),
    })
    .collect()
}

impl Story {
    /// The file and line of `step`, and what it says.
    pub(super) fn place(&self, step: &Step) -> String {
        format!("{}:{}: {}", self.file, step.line, step.text)
    }

    /// The story in the file `stories/<name>.story`.
    pub(super) fn read(name: &str, known: &Steps) -> Result<Story, String> {
        let file = format!("stories/{name}.story");
        let text = std::fs::read_to_string(repo().join(&file));
        Story::parse(&file, &text.map_err(|e| format!("{file}: {e}"))?, known)
    }

    pub(super) fn parse(file: &str, text: &str, known: &Steps) -> Result<Story, String> {
        let at = |line: usize, why: String| format!("{file}:{line}: {why}");
        let mut lines = numbered(text);
        let title = (lines.next())
            .filter(|(line, text)| *line == 1 && header(text).is_none())
            .ok_or_else(|| at(1, "no title".to_owned()))?;
        let (mut apps, mut document) = (None, None);
        let mut steps = Vec::new();
        let mut end = title.0;
        let mut closed = false;
        for (line, text) in lines {
            end = line;
            match header(text).filter(|_| steps.is_empty()) {
                Some(("apps", _)) if apps.is_some() => {
                    return Err(at(line, "a second apps:".to_owned()));
                }
                Some(("apps", list)) => {
                    apps = Some(apps_in(list).map_err(|why| at(line, why))?);
                }
                Some((_, _)) if document.is_some() => {
                    return Err(at(line, "a second document:".to_owned()));
                }
                Some((_, name)) => {
                    if !fixture(name).is_file() {
                        return Err(at(line, format!("no such file in fixtures/: {name}")));
                    }
                    document = Some(name.to_owned());
                }
                None => {
                    let missing =
                        |what: &str| at(line, format!("no {what}: before the first step"));
                    let apps = apps.as_ref().ok_or_else(|| missing("apps"))?;
                    document.as_ref().ok_or_else(|| missing("document"))?;
                    let (step, texts) = known.find(text).map_err(|why| at(line, why))?;
                    if let Some(app) = apps.iter().find(|app| !step.apps.contains(app)) {
                        return Err(at(line, format!("{app} doesn't have the step: {text}")));
                    }
                    if step.shape == OPENING && !closed {
                        let why = format!("nothing closes noido before this: {text}");
                        return Err(at(line, why));
                    }
                    if CLOSING.contains(&step.shape.as_str()) || step.shape == OPENING {
                        closed = step.shape != OPENING;
                    }
                    steps.push(Step {
                        line,
                        text: text.to_owned(),
                        shape: step.shape.clone(),
                        texts,
                    });
                }
            }
        }
        if !steps.iter().any(|step| step.shape.starts_with("expect")) {
            return Err(at(end, "it expects nothing".to_owned()));
        }
        Ok(Story {
            file: file.to_owned(),
            title: title.1.to_owned(),
            apps: apps.expect("before the first step"),
            document: document.expect("before the first step"),
            steps,
        })
    }

    fn is_for(&self, app: &str) -> bool {
        self.apps.iter().any(|a| a == app)
    }
}

/// The name and the value of a line with what a story needs before its steps.
fn header(line: &str) -> Option<(&str, &str)> {
    let (name, value) = line.split_once(':')?;
    matches!(name, "apps" | "document").then_some((name, value.trim()))
}

/// The names of all files with a story, without `.story`.
fn names() -> Result<Vec<String>, String> {
    let folder = std::fs::read_dir(repo().join("stories")).map_err(|e| format!("stories: {e}"))?;
    let mut names = Vec::new();
    for entry in folder {
        let name = entry.map_err(|e| format!("stories: {e}"))?.file_name();
        let name = name.to_string_lossy();
        match name.strip_suffix(".story") {
            Some(name) => names.push(name.to_owned()),
            // A story under another name would never run.
            None if name == "steps.txt" || name.starts_with('.') => {}
            None => return Err(format!("stories/{name}: not a .story file")),
        }
    }
    names.sort();
    Ok(names)
}

/// What is wrong with the stories, those for the other app included, given
/// the names of the tests that run them.
pub(super) fn problems(tests: &[&str]) -> Vec<String> {
    let (known, names) = match (Steps::read(), names()) {
        (Ok(known), Ok(names)) => (known, names),
        (known, names) => return known.err().into_iter().chain(names.err()).collect(),
    };
    let mut problems = Vec::new();
    let mut stories = Vec::new();
    for name in names {
        match Story::read(&name, &known) {
            Ok(story) => stories.push((name, story)),
            Err(why) => problems.push(why),
        }
    }
    // One that can't be read may well have its test.
    if problems.is_empty() {
        problems = untested(&stories, tests);
    }
    problems
}

/// What is wrong with `tests`, the names of the stories that have a test:
/// each of `stories` for the desktop is to be among them.
fn untested(stories: &[(String, Story)], tests: &[&str]) -> Vec<String> {
    let desktop = stories.iter().filter(|(_, story)| story.is_for("desktop"));
    let names: Vec<String> = desktop.map(|(name, _)| name.replace('-', "_")).collect();
    let missing = (names.iter().filter(|name| !tests.contains(&name.as_str()))).map(|name| {
        let file = name.replace('_', "-");
        format!("stories/{file}.story has no test: add {name} to stories!")
    });
    let gone = (tests
        .iter()
        .filter(|test| !names.iter().any(|name| name == *test)))
    .map(|test| format!("{test} is no story for the desktop"));
    missing.chain(gone).collect()
}

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

pub(super) fn fixture(name: &str) -> PathBuf {
    repo().join("fixtures").join(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str = "\
# A comment.
desktop | highlight \"…\"

desktop, android | see \"…\"
desktop | add note \"…\": \"…\"
desktop, android | quit
desktop | quit at once
desktop | close window
desktop, android | open again
android | turn device
desktop | expect highlights \"…\", …
";

    fn read(text: &str) -> Result<Story, String> {
        Story::parse("stories/a.story", text, &Steps::parse(LIST).unwrap())
    }

    /// A story with `lines` as its steps, the first of them on line 6.
    fn with_steps(lines: &str) -> Result<Story, String> {
        read(&format!(
            "A title\n\napps: desktop\ndocument: sample.md\n\n{lines}"
        ))
    }

    #[track_caller]
    fn wrong(story: Result<Story, String>, why: &str) {
        assert_eq!(story.err().as_deref(), Some(why));
    }

    #[test]
    fn a_story_is_read() {
        let story = with_steps("see \"one, two\"\n\nquit\nexpect highlights \"a\", \"b c\"\n");
        let story = story.unwrap();
        assert_eq!(story.title, "A title");
        assert_eq!(story.apps, ["desktop"]);
        assert_eq!(story.document, "sample.md");
        let steps: Vec<_> = (story.steps.iter())
            .map(|s| (s.line, s.shape.as_str(), s.texts.join("|")))
            .collect();
        assert_eq!(
            steps,
            [
                (6, "see \"…\"", "one, two".to_owned()),
                (8, "quit", String::new()),
                (9, "expect highlights \"…\", …", "a|b c".to_owned()),
            ]
        );
    }

    #[test]
    fn one_text_is_enough_where_more_can_be() {
        let story = with_steps("expect highlights \"a\"\n").unwrap();
        assert_eq!(story.steps[0].texts, ["a"]);
    }

    #[test]
    fn a_colon_in_a_step_makes_no_header() {
        let story = with_steps("add note \"a\": \"b: c\"\nexpect highlights \"a\"\n").unwrap();
        assert_eq!(story.steps[0].texts, ["a", "b: c"]);
    }

    #[test]
    fn a_story_needs_its_title_apps_and_document() {
        wrong(read(""), "stories/a.story:1: no title");
        wrong(
            read("\nA title\napps: desktop\n"),
            "stories/a.story:1: no title",
        );
        wrong(
            read("apps: desktop\ndocument: sample.md\nexpect highlights \"a\"\n"),
            "stories/a.story:1: no title",
        );
        wrong(
            read("A title\n\ndocument: sample.md\n\nexpect highlights \"a\"\n"),
            "stories/a.story:5: no apps: before the first step",
        );
        wrong(
            read("A title\n\napps: desktop\n\nexpect highlights \"a\"\n"),
            "stories/a.story:5: no document: before the first step",
        );
        wrong(
            read("A title\napps:\ndocument: sample.md\nexpect highlights \"a\"\n"),
            "stories/a.story:2: unknown app: ",
        );
        wrong(
            read("A title\napps: desktop\napps: android\n"),
            "stories/a.story:3: a second apps:",
        );
    }

    #[test]
    fn an_unknown_app_is_wrong() {
        wrong(
            read("A title\n\napps: desktop, andriod\ndocument: sample.md\n"),
            "stories/a.story:3: unknown app: andriod",
        );
    }

    #[test]
    fn a_missing_document_is_wrong() {
        wrong(
            read("A title\n\napps: desktop\ndocument: none.md\n"),
            "stories/a.story:4: no such file in fixtures/: none.md",
        );
    }

    #[test]
    fn an_unknown_step_is_wrong() {
        for step in [
            "hilight \"a\"",
            "highlight",
            "highlight a",
            "highlight \"a\", \"b\"",
            "open again \"a\"",
            "expect highlights",
            "expect highlights \"a\" \"b\"",
            "document: sample.md",
        ] {
            wrong(
                with_steps(&format!("expect highlights \"a\"\n{step}\n")),
                &format!("stories/a.story:7: no such step in steps.txt: {step}"),
            );
        }
    }

    #[test]
    fn a_step_of_the_other_app_is_wrong() {
        wrong(
            with_steps("turn device\n"),
            "stories/a.story:6: desktop doesn't have the step: turn device",
        );
        wrong(
            read("A title\napps: android, desktop\ndocument: sample.md\nhighlight \"a\"\n"),
            "stories/a.story:4: android doesn't have the step: highlight \"a\"",
        );
    }

    #[test]
    fn a_text_without_an_end_or_with_nothing_in_it_is_wrong() {
        wrong(
            with_steps("see \"a\n"),
            "stories/a.story:6: a \" is missing: see \"a",
        );
        wrong(
            with_steps("see \"\"\n"),
            "stories/a.story:6: an empty text: see \"\"",
        );
    }

    #[test]
    fn a_story_that_expects_nothing_is_wrong() {
        wrong(
            with_steps("see \"a\"\nquit\n\n"),
            "stories/a.story:7: it expects nothing",
        );
        wrong(read("A title\n"), "stories/a.story:1: it expects nothing");
    }

    #[test]
    fn opening_again_needs_noido_closed_since_the_last_time() {
        for close in ["quit", "quit at once", "close window"] {
            let story = with_steps(&format!(
                "{close}\nsee \"a\"\nopen again\nexpect highlights \"a\"\n"
            ));
            assert!(story.is_ok(), "{close}");
        }
        wrong(
            with_steps("see \"a\"\nopen again\nquit\nexpect highlights \"a\"\n"),
            "stories/a.story:7: nothing closes noido before this: open again",
        );
        wrong(
            with_steps("quit\nopen again\nopen again\nexpect highlights \"a\"\n"),
            "stories/a.story:8: nothing closes noido before this: open again",
        );
    }

    #[test]
    fn a_list_with_a_line_that_cannot_be_read_is_wrong() {
        let error = |list| Steps::parse(list).err().unwrap();
        assert_eq!(
            error("# A\nhighlight \"…\"\n"),
            "stories/steps.txt:2: no | between the apps and the step"
        );
        assert_eq!(
            error("desktp | open again\n"),
            "stories/steps.txt:1: unknown app: desktp"
        );
        assert_eq!(
            error("desktop | quit\nandroid | quit\n"),
            "stories/steps.txt:2: there already: quit"
        );
    }

    #[test]
    fn a_story_without_a_test_is_noticed() {
        let story = |apps: &str| {
            let text = format!("A\napps: {apps}\ndocument: sample.md\nsee \"a\"\n");
            let list = "desktop, android | see \"…\"\ndesktop, android | expect\n";
            Story::parse(
                "stories/x.story",
                &(text + "expect\n"),
                &Steps::parse(list).unwrap(),
            )
            .unwrap()
        };
        let stories = [
            ("one-two".to_owned(), story("desktop")),
            ("three".to_owned(), story("android")),
            ("four".to_owned(), story("desktop, android")),
        ];
        assert_eq!(untested(&stories, &["one_two", "four"]), [""; 0]);
        assert_eq!(
            untested(&stories, &["four"]),
            ["stories/one-two.story has no test: add one_two to stories!"]
        );
        assert_eq!(
            untested(&stories, &["one_two", "four", "three", "five"]),
            [
                "three is no story for the desktop",
                "five is no story for the desktop"
            ]
        );
    }
}
