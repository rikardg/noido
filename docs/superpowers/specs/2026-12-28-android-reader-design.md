# A reading app for Android

Date: 2026-12-28 · Status: agreed 2026-12-28

## The aim

A first noido for Android phones and tablets that is good to read in. It
opens documents, shows them with noido's own typesetting and rendering,
and remembers the reader's place. Highlights and notes come after it, on
top of the planned `noido-session` crate.

EPUBs and other text formats suit the phone form factor, and PDFs and
comics the tablet form factor. So typeset text must be at its best on a
small screen, and fixed pages on a large one.

Building it now also shows what else in the shared crates needs work
before Android is a full version of noido.

A throwaway app on a mid-range phone showed that this is feasible. The first
page came after 0.1 to 0.2 s for PDFs, 0.4 to 1.7 s for novels and 4.4 s
for a 3 MB markdown book. Scrolling and zooming felt good, and so did the
text size and margins of the EPUBs.

## Decided

- **UI:** Kotlin with Jetpack Compose. The pages are an Android View of our
  own inside it.
- **Android 9 (API 28)** or later. It may be raised if something needs it.
- **Documents are copied** into the app.
- **Page turning or scrolling** is remembered for each document. EPUBs and
  comics start with page turning, PDFs and markdown with scrolling. A tablet
  on its side starts with two pages side by side.
- **Taps:** see "Reading".
- **The application id** is `io.github.rikardg.noido` for now. It is settled
  for good before others get the app, and before anyone has notes in it:
  Android sees another id as another app, without the old documents.

## What the reader gets

### The list of documents

The app opens on a list of the documents in it, the last read first. Each
has its first page, its title (else its file name), how far the reader has
come, and its size.

- An Add button opens the Android file picker, for one or more files.
- noido is also offered under "Open with" and "Share" in other apps, for
  PDF, EPUB, markdown, plain text and CBZ.
- A document can be removed from the list. The question before it says that
  only the copy in noido goes, with the reading place.
- If a file can't be opened, the app says which one and why.

### Copies

- The same file added twice is one document: it is recognised by its
  contents.
- Every document stays until the reader removes it. Those opened from other
  apps are in a group of their own in the list, "Opened from other apps",
  so that invoices and tickets don't mix with the books. Each can be moved
  to the other documents, and one button removes the whole group, after a
  question. Once there are notes, the question says how many of the
  documents have some.
- The app keeps the link to the original where Android allows it. When a
  document is opened from the list and its original has changed, the app
  offers the new version. The document keeps its reading place. If the
  original can't be reached, nothing is said.
- A copy is written beside its final place and moved there when it is
  complete, so a copy that was cut short is never listed.

### Reading

The document fills the screen, without the system bars. The menu puts the
bars back and lies over the page, so showing it doesn't move the text. It
has the title, a way back to the list, the outline, a slider for the page,
and the choice between turning pages and scrolling. On a screen on its side
there are also pairs of pages: see `2026-12-29-android-two-pages-design.md`.

| Tap | Turning pages | Scrolling |
|---|---|---|
| Strip at the top | Menu | Menu |
| Left quarter | Previous page | Menu |
| Middle | Menu | Menu |
| Right quarter | Next page | Menu |

- The strip is a tenth of the height, but at least 48 dp below the camera
  cutout, so that it can be hit.
- With the menu open, a tap on the page closes it and does nothing else. A
  double tap zooms too, in the places where it does without the menu.
- A tap on a link follows it, wherever it is. Back returns to where the
  reader was before they followed a link or chose a heading in the
  outline, one jump at a time. If they have read on to another page since,
  Back first goes to where the jump led. The slider is for looking around,
  so Back doesn't return to where it was used.
- Without such a place, Back shows the menu, and Back with the menu open
  goes to the list. With gesture navigation, Back is a swipe in from the
  side, close to the one that turns a page, so a single one must not close
  the document. There is no question, as nothing is lost.
- If another app sent the document, Back goes to that app instead of the
  list, as Android apps usually do. The arrow in the menu still goes to the
  list, and so does Back once the reader has opened noido from the home
  screen. Coming back through the recent apps doesn't change where Back
  goes. On a split screen, Back closes noido, and the other app is left.
- After a link, the outline or the slider, a button with "Back to page 87"
  is shown for a few seconds, and also when Back has left the page the
  reader had read on to.
- The first time a document is opened, the tap areas are shown over the
  page until the reader taps.
- When the page is taller than the screen, as on a phone on its side or
  when it is zoomed in, a tap at the side first moves it by almost a
  screen, and turns the page at its end. The steps to the end are even, so
  that a page doesn't end with one of just a few pixels. A tap on the left
  does the same upwards, and goes to the end of the previous page. Taps
  keep the zoom and how far the page is moved sideways.
- A swipe to the side turns the page, which follows the finger. It goes to
  the top of the page. With gesture navigation, a swipe in from the side of
  the screen is always Back from Android 12 on. An app can keep part of the
  sides for its own swipes, but then the same swipe would sometimes turn
  the page and sometimes be Back.
- The space beside the pages stays still in a turn. If the whole screen
  moved, the edges of the paper would sweep across it every time. After a tap the next page fades in over the other while it slides a
  short way into its place, and going back it does the reverse. In a swipe
  the pages follow the finger, but only inside the frame that they take up
  together, with the next page right behind the other.
- A swipe from the top or the bottom brings the system bars back, but not the
  menu, as it is often meant for Android: to go home or to another app. The
  bars are hidden again after three seconds. A swipe from the side can bring
  them too, but it is also Back. Before Android 12, the first swipe from the
  side only brings the bars, and the next one is Back.
- Pinching zooms, and a double tap zooms in and out. The page is drawn
  sharply again after a zoom. In a page that is zoomed in, a drag moves
  it, and only a tap turns the page.
- On a screen on its side, pinching also zooms out, until the whole page is
  on the screen. The zoom stays when pages are turned, and swipes still
  turn them. No page gets smaller than it has to be. A double tap goes
  back to the full width. The scrolling view has one zoom for all pages. It
  goes as far as the longest page needs, but not below a fifth of the width.
- On an upright screen a pinch zooms out to half the size, for either view.
- A pinch that comes to the size a page has at first is held there for a
  bit, with a light tick, and goes on when the fingers move 15 % further.
- A pinch that ends within 5 % of the whole page or the full width goes all
  the way.
- The zoom is remembered for each document, separately for an upright screen
  and one on its side, and is the same for turning and scrolling. How far the
  page was moved sideways isn't; it starts in the middle.
- When the camera is at a side of the screen, pages keep clear of it, with
  as much room on the other side. A page that is zoomed in covers that part
  too, but both its edges can be moved clear of it.
- A single tap in the middle has to wait for a possible second one, about
  0.3 s. A tap that turns the page must not wait, so double taps count only
  in the middle.

### Typeset documents

EPUB, markdown and text are laid out for the screen, with the margins and
the text size of the trial app: 5 mm at the sides, 8 mm at the top and
bottom, and 11 pt. The camera cutout is added to the margin it is in.

- The paper is the screen held upright. A paper can't be narrower than
  70 mm, and many phones are, so there the page is laid out at 70 mm and
  shown a little smaller. The trial app did the same, and it read well.
- A screen wider than 110 mm gets the desktop default instead, a paperback
  page. A line across a whole tablet is too long to read well.
- Turning the device doesn't lay out the text again. The page is fitted to
  the width and can be scrolled, also when turning pages.
- While a book is laid out, its cover is shown with "Opening…". Back
  leaves at once.

## How it is built

### Parts

- **`crates/frontends/android`**, the crate `noido-android`: the only Rust
  code that Kotlin calls. It opens documents, gives page sizes, outline and
  links, draws into bitmaps, and keeps places. It is a workspace member, so
  `just check` covers it. Calling Java needs unsafe code, so it has its own
  lint setting, as `noido-engine` has. Everything but the thin JNI layer is
  safe Rust that is tested on the desktop.
- **`android/`**: the Gradle project with the Kotlin code. It builds with
  `just android-build` and needs no Android Studio.

The Kotlin side has no knowledge of formats. The Rust side has no knowledge
of gestures. Which part of a page is in view, which tap area was hit and
which pages to draw next are plain Kotlin classes without Android types, so
they are tested without a device.

### Calls between Kotlin and Rust

Few and coarse, with `jni`: no generated bindings while there are about ten
calls. A document is a handle that Kotlin closes. A closed or unknown
handle gives an error, not a crash. Errors and panics become Kotlin
exceptions, and the reader sees them as a message.

### Opening and drawing

- The copy is mapped, not read: nothing but the app can change it. A
  150 MB comic then doesn't take 150 MB of memory.
- Two threads draw. Pages in view come first, then the next two in the
  reading direction, then the previous one.
- Every page is first drawn small, so that a fast fling shows a blurry page
  rather than a white one. Comics take 120 ms a page on a mid-range
  phone, text 20 to 30 ms.
- Page images take at most an eighth of the memory of the device, and at
  most 256 MB. When the app goes to the background it lets go of them and
  of the engine's caches. In the trial the app would hold 300 to 560 MB
  then, and Android closes large background apps first.

### The reading place

- For text that reflows it is the first character in view, otherwise the
  page and the height on it. It survives another layout.
- It is saved a second after the reader stops moving, and when the app
  leaves the screen, as Android may close it after that without a word.
- Each document has a folder in the app with the copy and a small TOML file:
  title, original link, whether it was opened from another app, last read,
  place, zoom, and page turning or scrolling. `noido-session` takes over the
  place later. Moving old files along then isn't a goal.
- The path of the copy never changes, also when a new version replaces it.
  noido finds notes by the path first (#462), so notes will work the same
  way here as on the desktop.
- The open document lives outside the Activity, so turning the device
  doesn't open it again. The last one also stays open when the reader goes
  to the list, until another is opened or Android asks for memory. Going
  back into it is then immediate.

## Tests

- **Rust:** the crate on the desktop, with the documents in `fixtures/`:
  opening each format, damaged files, closed handles, places kept through
  another layout.
- **Kotlin, without a device:** tap areas, page geometry, the order pages
  are drawn in, memory limits, and adding, replacing and removing copies.
  Robolectric covers the page View and the screens.
- **On a phone:** gestures, "Open with", turning the device, being
  closed in the background, TalkBack, and the trial's measurements again.
  The same on a tablet, once the app is made for that form factor too.

TalkBack must be able to read the text of a page and turn pages from the
start. It is hard to add to a page View later.

## Steps

Each is a pull request of its own.

1. The crate `noido-android`, tested on the desktop, without the JNI layer.
2. The JNI layer and the Gradle project, with an app that opens one file
   from the picker and scrolls and zooms it.
3. Copies and the list of documents.
4. The reading place, and surviving a turned device and a closed app.
5. Turning pages, the tap areas and the menu.
6. Outline, links and Back.
7. "Open with", "Share", the group for documents from other apps, and new
   versions of a file.
8. TalkBack for the pages, and measurements on a phone.

A job in CI builds the app and runs the Kotlin tests from step 2 on, on
Linux only.

## Left out for now

- Highlights, notes, text selection and search: with `noido-session`.
- Text size, fonts, themes and a dark mode. They come right after this:
  they matter most for books on the phone, and the text size is also a
  matter of accessibility.
- A folder as a library, and sync (#446).
- Removing old documents from other apps automatically, if the group turns
  out to grow into a nuisance.
- Right-to-left comics and cropped margins. They matter for PDFs and comics
  on the tablet form factor. Two pages side by side have come since, in
  `2026-12-29-android-two-pages-design.md`.
- More formats than on the desktop. A format added to the shared crates
  comes to both.
- Volume keys and e-ink.
- Laying out in the background (#120). Until then a very long markdown book
  opens slowly.
- Google Play and F-Droid. The app is installed by hand until it is worth
  giving to others.
