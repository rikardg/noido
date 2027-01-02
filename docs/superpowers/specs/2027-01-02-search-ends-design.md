# End a search when the document can't be read

## Problem

noido opens a document once more to read its text. If that fails, as when the
file has become unreadable, nothing reads the text. A search then says
"Searching… page 0 of 300" and never ends.

The same would happen once an app closes idle documents to save memory, and
can't open one again. `noido-session` can do that, but no app uses it yet.

## Approaches

- **Chosen:** the session ends the search, as it knows when no more answers
  come. Every app gets this.
- Each app checks that itself. The desktop and Android would each need it.
- Try to open the document again. That hides a lasting problem, and a reload
  does it already.

## What happens

- The search ends. If there are matches already, they stay.
- The line above the results says "The document couldn't be read". The counter
  beside the search field says "Incomplete", or the count with a "+" if there
  are matches, as it does when some pages can't be read.
- A new search ends at once and says the same. A reload of the document reads
  it anew, and searching works again.
- For apps with words of their own, `Progress` has `unreadable`, and
  `finished` is set too.

## Checking

Tests in `noido-session`, with a document that can't be opened again after it
was closed.
