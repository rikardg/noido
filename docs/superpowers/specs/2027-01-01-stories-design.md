# Stories: the same end-to-end tests in both apps

Date: 2027-01-01 · Status: agreed

## The problem

Much of what noido does is checked by hand, with a list of steps for each
change. Many of those steps don't need a person: highlight something, quit,
edit the file, open it again, look whether the highlight is on its words.

The tests there are cover the parts well, but seldom a whole session. In the
desktop tests the document is mostly a fake one, the app is put together by
the test, and changes to the file are handed to it. The Android app now gets
the same features, and would need the same checks by hand again.

## Goals

- A case that goes over several parts of noido, from opening a file to
  opening it again, is written once and runs in both apps.
- Anyone who uses noido can read a story and do the same by hand.
- A new check by hand needs a reason why it can't be a story.

It has failed if stories fail now and then for no reason, if they pass while
the app is broken, or if the steps grow into a programming language.

## Not included

- How things look, and what has changed in the look. Comparing pictures of
  two versions comes next, with a design of its own.
- Random sessions. They can use the same drivers later.
- Trackpads, the Dock, Finder, GNOME, and starting noido or handing a file to
  a running one.
- Tests on an Android emulator or device. The last section has what is
  decided about them.

## A story

A text file in `stories/`, one step on each line:

```
A highlight made just before quitting is saved

apps: desktop
document: garden.md

highlight "young ones alone"
quit at once
open again
expect highlights "young ones alone"
```

- The first line says what must be true. It is the name in the test report.
- `apps:` says where it runs: `desktop`, `android` or both.
- `document:` is a file in `fixtures/`. Each run has its own copy.
- Text is named by its words, never by page or position, so that a story
  holds for every window size and layout. Words that occur twice in the
  document are an error.
- There are no conditions, variables or loops. A case that needs them is an
  ordinary test.

### Steps

| Step | Apps | What it does |
|---|---|---|
| `highlight "…"` | desktop | selects the words and highlights them |
| `write note on "…": "…"` | desktop | opens the note of a highlight and types; the note stays open |
| `write note before "…": "…"` | desktop | the same for a note between words |
| `finish note` | desktop | ends the writing with a click beside the text |
| `add paragraph at top: "…"` | both | changes the file on the disk, as an editor does |
| `add paragraph at top in place: "…"` | desktop | the same, written into the file there is |
| `quit` | both | waits until the last change is saved by itself, then quits |
| `quit at once` | desktop | quits without waiting for anything |
| `close window` | desktop | presses the button that closes the window |
| `answer "…"` | desktop | presses that button in the question that is shown |
| `block saving`, `allow saving` | desktop | makes saving fail, and work again |
| `read on to "…"` | both | goes to the page with these words |
| `leave app` | android | goes to another app |
| `Android closes the app`, `come back` | android | the app is made again from what Android kept |
| `turn device` | android | from upright to sideways, or back |
| `take new version` | android | accepts the changed file that the app offers |
| `open again` | both | starts anew with the same files, opens the document, and waits until it is open |
| `see "…"` | both | waits until the file as it is now, with these words, is shown, and the pages in view are drawn from it |
| `expect highlights "…", "…"` | desktop | exactly these words are highlighted, each as one highlight |
| `expect note "…" at "…"` | desktop | the note is at the end of these words, or right before them if it was written there |
| `expect question "…"`, `expect closed` | desktop | the question is shown; the app has closed |
| `expect reading at "…"` | both | a whole line of the words is on the part that is shown |

The steps for highlights and notes are for both apps once Android has them.
Until then a story for both can read on, quit, change the file and open it
again. `expect highlights` and `expect note` also fail on notes that no step
has written.

Android has no Quit. There `quit` leaves the app, which saves; the driver
waits until that is written, and the activity ends without its saved state.
`open again` makes a new list of documents on the same folder and a new
activity, and opens the document from the list. `Android closes the app` and
`come back` are another case: Android ends the app in the background, and
brings the document back by itself. Whether Android lets the save finish is
for the emulator to show.

The list is in `stories/steps.txt`, with the apps that have each step. Both
apps read all the stories, also those for the other app, and fail on an app
or a step that isn't in the list, a step that an app in `apps:` doesn't
have, `open again` without a step before it that closes noido, and a story
that expects nothing. Otherwise a misspelt `apps:` would give a story that
never runs.

## Drivers

Each app has a driver in its own tests, which carries out the steps:

- **Desktop:** in Rust, in the tests of `gui-egui`. It opens files with
  `document::open`, as noido does, with the real engine, a real store in a
  folder of its own and the real file watcher. It runs the window through
  `Single`, which also has the question asked when saving fails, and plays
  the part of eframe when the window closes. It gets a window of its own, with
  room for the cards of the notes beside the page; the helpers for input and
  for what was painted are shared with the other tests. Each story is a test
  of its own in the report.
- **Android:** in Kotlin, in the tests that run on the desktop with
  Robolectric. It starts `MainActivity` and goes through its view models,
  with the real Rust library. Compose only redraws reliably in the first
  test of a class, so the driver can't press buttons or look at the pages.
  The tests of each screen cover those.

On macOS noido has several windows in one app (`Shell`). That needs more of
a driver, so the stories don't cover it to begin with.

Each driver reads the story files itself. The format is a few lines of code
to read, so a crate that both share isn't worth its bridge to Kotlin.

Four rules keep the stories honest:

1. **A driver does what a reader does.** It drags over the words instead of
   calling the function that adds a highlight. Where it can't, as with
   touches in Robolectric, it calls what the touch would have called.
2. **It looks at the result from outside:** on the desktop at what is drawn,
   compared with what the driver itself reads in the file; on Android at the
   document after it is opened again. It never asks the app for its list of
   highlights. What is painted over, or hardly shows, isn't there.
3. **Opening again shares nothing** with the app before it: a new app, store
   and settings on the same folder. Otherwise the answer could come from
   memory instead of the disk.
4. **Every step waits for what it needs,** never for a length of time. A
   limit of 30 seconds is only there against a hang. `expect highlights` and
   `expect note` first wait until noido has finished looking for moved
   highlights, or they could see them in their old place. `quit at once` is
   the exception: it doesn't wait for anything, as that is what it tests.

`block saving` moves the folder with what is saved aside and puts a file in
its place. A folder that is only made read-only would still take files when
the tests run as root.

An editor can write into the file or put a new one in its place. `add
paragraph at top` does the second; the first has a step and a story of its
own.

## The first stories

The checks by hand of 1 January, all but one for the desktop only:

1. A highlight made just before quitting is saved.
2. A note that is being written when noido quits is saved.
3. Highlights and notes stay on their words when the file is edited while
   noido is closed.
4. The same when it is edited while noido is open, both with `quit at once`
   after the edit and with `see` before it.
5. noido asks before closing when it can't save. Cancel keeps the window and
   the note, noido asks again at the next close, and closing works once
   saving does.
6. The reader is at the same words when the document is opened again. This
   one is for both apps.
7. The reader stays at the same place on the page when the open file is
   edited. That is what noido keeps today, not the words (issue #223): if the
   page breaks move, the words do too. So the story first adds one paragraph,
   and the next one leaves the page breaks where they are.

For each of them, break the code on purpose and see the story fail before it
counts. That is the proof that a story tests something.

## Order

1. The desktop driver and the stories above.
2. Go through the list of checks by hand and turn those into stories that can
   be, mainly the ones about highlights, notes and files that change.
3. The Android driver, with what the app can do today: open a file, leave
   and come back to the same place, turn the device, take in a new version
   of the file. The Android session builds it. The driver needs a way to
   find words in the document, and one to start the library anew on the
   same folder. Stories about highlights and notes wait for the feature, and
   are its first tests.
4. In CLAUDE.md: a check by hand says why it isn't a story.

The desktop stories run in `just test`, for each pull request. The Android
ones run in `just android-check`. On GitHub that is only for changes to the
Android app, and once a week; changes to `stories/` and `noido-session` are
added to that.

## Later: an emulator, and devices

A design of its own, after step 3. Decided so far:

- Only what Robolectric can't show: Android closing the app in the
  background, files from other apps, the release library on the oldest and
  newest Android, and later real touches.
- **The app under test has an id and a name of its own.** Android's test run
  uninstalls the app it has tested, and the library goes with it. The test
  run stops if it finds the normal id.
- It runs on an emulator made for noido. On a real device only when the user
  asks for it, and only on the one they name.
- GitHub's emulators need a build for x86_64, which isn't tried yet.
