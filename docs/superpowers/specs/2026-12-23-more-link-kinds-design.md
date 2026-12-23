# More link kinds: page buttons and other files

- Issue: #176. The scope was decided by the user: named actions and GoToR,
  no Launch.
- Builds on `2026-10-26-links-design.md` and
  `2026-10-30-links-into-noido-design.md`.

## Why

A link with a named action (a "next page" button) or a GoToR action (a place
in another PDF) shows no hand and does nothing. Both are common in slides
and in papers that come as several files.

## Page buttons

A `/Named` action with the name NextPage, PrevPage, FirstPage or LastPage is
a link. A click goes there as a click on that page's thumbnail does: to the
page's top, at the zoom the view has, with a Back entry if anything moved.

- First and last page are what Home and End show. noido has no key for the
  next *page* (Page Down scrolls a screen), so next and previous are counted
  from the current page, the one the sidebar goes by: a page clicked there,
  until the view is moved, else the page at the centre of the view, which is
  the one the title bar always has. Not from the page the button is on, nor
  the pinned page it is clicked in.
- With two pages side by side, next and previous go by the spread.
- At the first or last page a button that leads further does nothing.
- Any other name (Print, SaveAs, …) is no link: no hand, no outline.

## Links to other files

A `/GoToR` action opens its file in a window of its own, or brings forward
the window that has it, as opening it from the menu does. There is no
question first, as there is none for a web link.

**The file.** `/F` is a string or a file specification, whose `/UF` goes
before its `/F`. The PDF is not trusted, so the name decides whether it is a
link at all, without looking at the disk:

| The name | |
| --- | --- |
| relative, also with `..` | from the folder the document is really in, as a markdown file's images |
| absolute, or `file:///…` | taken as it is, as in markdown |
| not ending in `.pdf` (any case) | no link: GoToR is for PDFs |
| `//host/…`, `\\host\…`, `file://host/…` | no link: a share on the network |
| `/net/host/…` and its other names, `/afs/cell/…`, on macOS `/home/user/…` | no link, by markdown's rule: the system would contact a host |
| any other `scheme://…`, `noido://` too, or `/FS /URL` | no link |
| holding a control character, also as an escape in `file:///…` | no link |
| longer than 4096 bytes | no link |

A backslash counts as a slash, as Windows programs write them.

A click is needed for anything to be read, and what is read is only ever
opened in noido: by the shell on macOS, elsewhere by noido's own program. A
file that is missing, a folder, or no document noido can read is said to be
so in the window that opens for it, as for a `noido:` link: "…/other.pdf: no
such file".

**The place.** A page number (`/D [3 /Fit]`, from 0) or a named destination
goes along as in a `noido:` link: `#page=4`, `#nameddest=…`. The jump leaves
a Back entry in a window that was already open.

**The tooltip**, on the pages, says the file as the link has it, and the
page: "other.pdf, page 4". Of a very long one the end is shown, where the
file's name is. Links in the pin preview and entries of the outline have
none, as those to the web have none there.

Entries of the outline can have these actions too, and go to the same
places.

## Launch stays out

A Launch action opens a file with whatever program the system has for it, or
starts a program: a PDF from anywhere could run something with one click.
Such links go on doing nothing, on purpose, and don't look like links. Nor
is a chain of actions (`/Next`) followed: only what the link itself says.

## Limits

- The height on the page is dropped: the other file opens at the page's top,
  as for every link into a document.
- A place that can't be handed over (a name that is no UTF-8 or is longer
  than 127 bytes, a page given in another way than by its number) is left
  out, and an unknown name is not found: the file then opens as it does from
  the menu, where the reader left it.
- `/NewWindow` is not read: noido has a window per file.
- `/C/dir/x.pdf`, the old way to write a Windows drive, is read as it stands.
- A symbolic link can lead to a network share all the same.
- A step up (`..`) after a symbolic link is taken by the names, when a place
  goes along to a new process.
- Out of scope: embedded files (GoToE), encrypted files, other actions.

## The code

- `noido-engine`: `LinkTarget` gains `Step(PageStep)` and `File { file,
  place }`; `Target` (a page or a named place) moves here from `noido-core`,
  which still exports it.
- `engine-hayro`: reads both actions. The file's name is passed on as it is.
- `noido-core`: `View::page_after_step`, and `place_link`, a `noido:` link to
  any place.
- `gui-egui`: `links::opened_file` holds the table above, by names alone.
  Links and outline entries whose file it refuses are dropped as they arrive
  from the links thread, so they never look like links. What opens a
  document takes a place along.
- `noido-typeset`: `contacts_a_host` is made public for it.

## Tests

- engine-hayro: each name, each form of `/F` and `/D`, `/Next`, Launch.
- noido-core: steps in single and dual, paged and continuous, at the ends;
  links to named places parse back.
- gui-egui, by the harness: a click on each button, its Back entry, and none
  at the ends; the table; the tooltip; what is handed over; a refused link
  has no hand. A missing file, a folder and a file that is no document each
  say so.
