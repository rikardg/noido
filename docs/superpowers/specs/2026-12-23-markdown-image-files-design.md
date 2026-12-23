# Markdown images: disks that hang, files half written, large TIFFs, /net

- Date: 2026-12-23.
- From: #393, the review of `2026-12-22-markdown-images-design.md`, whose
  "Reading the files" and "A disk that is away for a moment" this changes.

## Paths under /net

Where the automounter's `-hosts` map is on, looking at `/net/<host>/…`
contacts that host. A document must not be able to make noido do that, as
with `//host/…`. So an image whose path goes through `/net/<host>`, from
the document's folder and with `..` folded at each step, is not looked
for: it shows its alt text, as a remote image does.

- A document that is itself under `/net/<host>` finds its images on that
  host: it was contacted to open the document.
- On macOS, `/NET` and `/System/Volumes/Data/net` are the same folder.
  So is `/Volumes/<disk>/net`, as one of the disks is a link to the root.
  A folder `net` at the top of any other disk is refused with it.
  The case of these names is folded in full, as the file system does:
  `ſ` is an `s`, `ﬆ` is `st`.
- Nothing in `/proc` (Linux) or `/.vol`, `/.nofollow` and `/.resolve`
  (macOS) is looked for: these lead to the root and anywhere else.
- `/afs/<cell>` is as `/net/<host>`: the cell is looked up in the DNS.
  `/afs/.<cell>` is the same cell.
- So are `/home/<user>` and `/Network/Servers/<host>`, on macOS only, where
  they are the automounter's. On Linux, `/home` has the home folders.
- `..` is folded by the names alone, so another symbolic link can get round
  it.

## The size of a large TIFF or WebP

A size is read from the start of a file, 8 MB at most. A TIFF's directory
may be anywhere, and is often at the end, and a WebP keeps its EXIF, which
its header promises, after the pixels. When the first 4 KB don't settle
one of these two, the decoder now gets the file itself and seeks in it.

- It reads 8 MB at most there too, each read counting as 4 KB or more, so
  that the number of reads is bounded with the bytes. If that gives no
  size, the start of the file is read as before.
- Every other format is read as before: not a byte more. (`image`'s JPEG
  decoder would read the whole file.)
- When a page is drawn, the size of what was read is found in the same
  way, so that a file that hasn't changed never seems to have.
- Archives are not seekable: EPUBs and comics stay as they were.

## A disk that hangs while pixels are read

An image file is read on a thread of its own, and the page waits for it:
15 s for the first piece, as a disk may have to spin up, then until
nothing more has come for 5 to 10 s, and for 30 s in all. A disk that is
slow but answers thus still shows its images; one that is gone holds up a
page for 15 s. After that the image is a grey frame, and its folder is
left alone as after any read that was slow to fail: four times as long as
the wait, or until the read given up on has an answer after all. The image
shows when its page is next drawn after that, if the disk is back.

**Threads.** The thread of a read given up on ends when the disk answers,
or never. While it lives, no other read is begun in its folder, by any
document or version of it, and none anywhere once 16 such threads are
left. The thread that reads sizes for a layout counts too: today each
reload on a dead disk leaves one more. A read given up on stops at its
next piece rather than reading a file nobody waits for.

The sizes of all images share 5 s, so that running out of it says nothing
of the disk: the read then under way keeps pixels in its folder from being
read only once it has had no answer for 15 s.

Known costs: a file that takes over 30 s to read is not drawn. A disk let
go of while a read hangs for good (`umount -l`) shows no images from that
folder until noido is started again. Each folder on a dead share costs a
wait of its own, so a page with images from three holds up for 45 s, once.
The 16 threads are counted over all disks, so 16 folders that hang stop
images from healthy ones too. Neither goes by the disk instead of the
folder: a file that a cloud service has yet to download hangs alone, on
the disk where everything else is. The other images in its own folder do
pay for it: those not read yet are frames for as long as its thread
lives, which for a file in iCloud is until it is downloaded.

**Memory.** A read that hangs keeps what it has read and room for the rest
of the file, 256 MB at most (the limit for an image file): 4 GB for 16 of
them in theory, though only what was read is in use.

## A file read while it is written

A file read in full that is no picture is remembered, so that a broken
one isn't read for every drawing. With it are now kept the file's length
and modification time, as they were when it was opened. When a page
showing it is next drawn, the two are looked up, and the file is read
again if either differs. A broken file that stays as it is costs a look,
under the same limits as a read, and does not lay the document out again.

A picture may be a part of one too, and is then drawn as it is, and
looked up at each drawing in the same way:

- A JPEG that is cut off decodes as far as it goes, and is grey from
  there. It is known by libjpeg-turbo asking for more data than there is.
  One without the marker of its end is taken for one, though all of it is
  there, and so is one that only the fallback decoder takes: each costs
  the look. What follows the marker, and other warnings, don't count.
- Any file whose length or time is another right after it was read.

That second look is all that any other picture costs; it is not looked at
again.

A file finished within the clock tick of the file system it was read in,
at the same length, is taken for unchanged.

## Not done

Redrawing a page on screen when a disk is back or a file is finished: it
shows at the next drawing (another zoom, or coming back to the page).

A JPEG cut short: libjpeg-turbo decodes one, with grey where the rest
should be, so it counts as a picture and is not looked at again.

## Tests

- Paths: each rule for `/net`.
- Sizes: a TIFF over 8 MB with its directory at the end; a WebP over 8 MB
  that is turned; the bytes read of a hostile file, and of ordinary ones.
- A read that never answers gives a frame; its folder isn't read again
  while the thread hangs, whatever the clock says; another is; the image
  shows once the disk has answered. A clock of the test's own decides
  when to give up.
- A half-written file that is finished shows; a broken one is read once.
- So does a JPEG cut off, in one scan or progressive, which is decoded
  once while it stays so, and a file written while it was read. A whole
  one is looked at once, also with bytes after its end.
