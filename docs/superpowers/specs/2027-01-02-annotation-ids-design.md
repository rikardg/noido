# Ids and dates for highlights and notes

Save a permanent id with each highlight and note, and when it was made and
last changed. This is groundwork for an export that can be read back (#231)
and for sync (#446). The reader sees no difference yet.

## Problem

A saved highlight or note has its place, colour and text, but nothing that
says which one it is, or when it was made. An export that is read back can't
tell a note it already has from a new one. Dates that aren't saved are lost
for good.

## Approaches

- **Chosen:** ids and dates now. Change counters and deletion marks come with
  sync, as they only matter once notes have left the device.
- All of it now. The format would be settled once, but without any sync to
  test it with.
- Nothing until sync. The dates until then would be lost, and copies of the
  saved files on two devices would get ids that don't match.

The cost of waiting with deletion marks: if the saved files are copied to a
new device, and a note is deleted on one of the two before sync is switched
on, that note comes back at the first sync.

## What is saved

Three new fields on each highlight and note in the saved file:

    id = "3b241101-e2bb-4255-8caf-4136c566a962"
    created = 2027-01-02T14:05:09Z
    changed = 2027-01-03T08:30:00Z

- `id`: a random UUID (version 4). It depends on neither the document, the path
  nor the device. Version 7 has the time in it, which would be wrong for the
  highlights that are there already.
- `created` and `changed`: in UTC, to the second, by the clock of the device.

`AnnotationId`, the number the apps use while a document is open, stays as it
is. The saved id is a separate value on the annotation.

## Rules

What changes the dates:

| What happens | id | created | changed |
|---|---|---|---|
| A highlight or note is made | new | now | now |
| Its colour, text or range is changed, or a note is added to it or removed | kept | kept | now |
| Undo or Redo changes it or brings it back | kept | kept | now |
| Its card is moved or resized | kept | kept | kept |
| The document changes, and it is found at a new place or not at all | kept | kept | kept |

- A note that is being written is saved as it goes. It has its id from the
  first of those saves, and keeps it when it is finished. `created` is
  when it was begun, and `changed` when its text last changed. Neither is the
  time of the save: otherwise it would look changed all the time, and never be
  saved while it is open. Opening a note
  without changing it leaves its dates alone.
- Ids and dates alone never start a new search for the highlights in the text.
- A moved document takes its notes with it, and a copied one gets a copy of
  them, as today. The ids and dates go along.

Files from before this change:

- A highlight or note without an id gets a random one when the document is
  opened, like a new one. It is saved with the next timed save, also if the
  reader changes nothing.
- Two devices with copies of the same old file would give the same note
  different ids. That is accepted: there is no sync yet, and saved files aren't
  copied between devices today.
- It has no dates, as they aren't known. `changed` is set at its next change;
  `created` stays empty.

What can't be read or trusted:

- An id is any text, and is kept as it is. If two rows have the same one, the
  later row is treated as having none.
- A date that can't be read counts as unknown. It never costs the highlight.
- A wrong clock does no harm: nothing is sorted by the dates, and `changed`
  may be earlier than `created`.

An older noido keeps the new fields when it saves the document, as it does
with all it doesn't know. If it changes a highlight, the date isn't updated.
If it changes its range, the highlight loses its id and dates.

## Where

- `noido-core`: the fields on `Annotation`, and which changes touch them. It
  has no clock and no random numbers, so it only says what is to be updated.
- `noido-session`: gives the ids and times, also to the note being written and
  to those that were saved without an id.
- `noido-state`: reads and writes the fields.
  Where it compares notes, to tell whether any would be lost, the new fields
  don't count: a note is the same with or without them.

## Not included

- Change counters, deletion marks and a device id: with sync (#446).
- Pins. A pin is only a place, so the place says which one it is.
- Showing the dates.

For sync to settle, besides the note that comes back: removing a document on
one device must not delete its notes on the others.

## Checking

- Tests first, for each rule above, in the crate that it belongs to. Times
  come from a clock that the tests set.
- A note that is left open, without typing, is saved once and not again.
- The random tests of highlights in `noido-session` also check that no id or
  creation date is lost or changed, and that no two are the same.
- Files written by the version before this one are read, saved and read again.
