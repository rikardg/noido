# Images in markdown files

Issue #219. Draws `![alt](src)` from the image files beside a markdown
file. Placement, sizes, limits and the cache of pixels are those of the
EPUB images (`2026-11-21-epub-images-design.md`), unchanged.

## Decided by the user

- An image on the web is never downloaded. It shows as its alt text.
- An image outside the document's folder is drawn: `../pics/a.png`, an
  absolute path, a `file:` URL that names this machine.

## The document's folder

The typesetter is made with the folder of the document it is for:
`TypesetEngine::in_folder(dir)`. There is one engine per window, shared
by its threads and by the watcher that opens new versions, so the first
open and every reload know the folder, and the `PdfEngine` trait stays
as it is: bytes in, document out.

- `TypesetEngine::default()` has no folder. A document opened with it
  (from bytes, by a test or an example) keeps the alt text.
- A document opened through a symbolic link counts as being where the
  link points, not where the link is: its images were written beside the
  file itself. Its links and its watcher follow the same path.
- An EPUB's images come from its archive, folder or not.

## Which file

`src` is read as a URL reference, as on the web and on GitHub:

- `http:`, `https:`, `data:` and every other scheme but `file:` is not a
  local image. Nor is what starts with `//` (or `\\`): a web address
  without its scheme, or a Windows network share, which would be opened
  over the network.
- `file:///a/b.png`, `file:/a/b.png` and `file://localhost/a/b.png` are
  local; a `file:` URL with any other host is not, this machine's own
  name included.
- Anything else is a path, from the document's folder unless absolute. It
  is cut at its first `?` or `#`, then percent-decoded. A file whose name
  holds one of the two is written `%3F` or `%23`. A `%` that starts no
  escape is itself. A name that does not decode to UTF-8 is not found.
- `\` is `/`, so that notes written on Windows show their images
  elsewhere.
- A single letter before a colon is a Windows drive, not a scheme.
- `.` steps and doubled slashes are dropped, so `a.png` and `./a.png` are
  one image, read and cached once. `..` stays: after a symbolic link it
  is not the folder before it.

pulldown-cmark resolves the rest: spaces in `<my pic.png>`, reference
images (`![alt][ref]`), titles. An image in a link is drawn, and is the
link's area. A raw `<img>` stays undrawn: markdown's HTML is not read.
An image in a table cell keeps its alt text, and its file is not opened.

## Reading the files

- Only regular files are opened: not a folder, a FIFO, a socket or a
  device. It is looked at before it is opened, and again after, and
  opened without blocking, so one swapped in between hangs nothing.
- A file over 256 MB is not read, nor one that says it is empty. Formats
  and the pixel limit (32 M) are the EPUB images'. SVG is not one of them.
- **When.** Its size is read, from the header, when the document is laid
  out; its pixels when a page showing it is drawn. The document keeps
  each file's path and size, and no file's bytes. Decoded pixels live in
  the 64 MB cache the pages share.
- **Waiting.** The window waits for the layout, so it must not wait for a
  disk that is gone or slow. Sizes are read on a thread of their own, one
  for the layout, and the layout waits 5 s for it in all: when the time
  spent waiting has used that up, the image being waited for and those not
  read yet keep their alt text. A reload starts with a new 5 s.
  Pixels have no such limit: they are read on the document's one render
  thread, and on the one for its thumbnails, so a disk that goes away
  after the layout stops that document's pages from drawing until it
  answers. When the answer is an error, it is not asked again for a while
  (see "A disk that is away for a moment").

## An image that cannot be drawn

As in an EPUB:

- Missing, unreadable, too large, or no image by its header: its alt
  text, or `[image]` without one. The alt text says what the reader is
  missing, which an empty frame would not.
- Its header reads but its pixels do not: a grey frame of its size. The
  pages are laid out by then, and must not change shape.

## A disk that is away for a moment

- **While drawing.** Only what was read in full is remembered, a picture
  that can't be decoded included. A read that failed is not: the file is
  read again when a page showing it is next drawn, at another zoom or
  after it was dropped. Drawing a page tries each such image once,
  however often the page shows it, and a page drawn is kept, frame and
  all, so a page on screen doesn't read the file every frame.
- **A disk that is slow to say no.** A share that is gone can take half a
  minute to give an error, and each page, zoom and thumbnail with an image
  would wait for it again. So after a read that took 100 ms or more to
  fail, no image in that file's folder is read for four times as long as
  the failure took: 2 minutes after one of 30 s. Drawing then waits a
  fifth of the time at most, however slow the disk is. It is 5 minutes at
  the longest, since a clock that counts the time the computer slept, as
  Windows' does, can say a failure took all night. The images show as
  if their reads had failed, and one that is back shows when its page is
  next drawn after that; nothing is redrawn for it. It goes by folder,
  since a dead share fails for every file on it, and not by document,
  whose other images may be on a disk that answers. A quicker failure
  costs little, and is read again at the next draw.
- **When the document is laid out again.** The engine hands the same
  pages out again for the same bytes. Not when an image file could not be
  read for them, for a disk that failed or for want of time: a new
  version of the document is then laid out afresh, whatever its bytes.
- The threads of one version open clones of one read of the file, and
  always get the same pages, whatever its images did meanwhile. Otherwise
  each would wait its own 5 s, and one might lay out pages the others
  don't have.
- **A broken link** is no failed read, or a document with one would be
  laid out again each time. The disk's own answer tells them apart: no
  such file, a name no file can have, no permission, or a file that is
  no picture settle it. Any other error (timed out, host down, stale
  handle, input/output) is a failure to answer. A share that is not
  mounted answers "no such file", and counts as a broken link.
- **Missing or of another size by the time a page is drawn:** the pages
  are wrong either way, so they are not handed out again. The next layout
  takes the file as it then is, and settles it. Only its header counts
  here, as in the layout: a file whose pixels are broken would otherwise
  be laid out again each time.

## An image that changes

Images are not watched. A changed image shows when the document is next
laid out: when the markdown file itself changes, or is opened again, or
is reloaded unchanged after a page found the image to differ.
Until then its pixels may be read again (a page drawn at a new zoom). At
the same size, the new picture shows; at another, the grey frame, as it
would be drawn in the wrong shape.

## Places

An image stands for its source `![alt](src)` as its alt text did, so no
highlight or position moves. Pages do move, and now also when an image's
file appears, goes or changes size while the markdown stays the same. So
the layout key of a markdown document with drawn images gets a mark made
of their paths and sizes. A place saved before this change, or before an
image changed, is then found by its characters rather than its page.
`LAYOUT_KEY` itself stays: a document without drawn images is laid out
as it was, and an EPUB too.

## Not done

Watching images; `<img>`; images in table cells (#274); SVG; `data:`
URLs; sizes in the markdown (`=200x`, `{width=}`).

## Tests

- Paths, one by one: each rule above.
- Files: regular ones only (a FIFO, a folder, `/dev/zero`), the size
  limit, a broken header.
- Typeset: a figure, an inline image, a linked and a reference one, a
  missing and a remote one; a table cell; page text and runs agree; no
  folder, no images.
- A file that never answers does not hold up the layout, and slow ones
  hold it up for the 5 s in all, on a clock of the test's own.
- A file away while a page is drawn: read once by each drawing, drawn
  once it is back, and the next version laid out afresh, but not for a
  missing file or a broken picture. The reads are counted.
- A folder slow to fail is not read again until its time is up, on a
  clock of the test's own; another folder, or a quick failure, is.
- The layout key with and without images, and after one changes size.
- The app: a markdown file opened by path draws its image, through a
  symbolic link too, and shows a changed one after a reload.
