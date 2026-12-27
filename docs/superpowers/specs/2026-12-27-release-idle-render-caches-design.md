# Release render caches when idle

Status: agreed

## Problem

An open PDF has three threads that draw: one for the pages, one for the
thumbnails and one for the sidebar. Each keeps a hayro render cache with
the fonts and images it has met. A cache is replaced after 64 pages, but
never released: it stays while the reader reads one page for ten minutes,
or leaves the window open for a week.

Measured on macOS, the caches after 64 pages, 64 thumbnails and 30 sidebar
pages, and what the next page costs with and without the cache (the median
of up to 30 pages):

| PDF | Pages | Thumbnails | Sidebar | Next page | Next thumbnail |
|---|---|---|---|---|---|
| Art-heavy rulebook | 23.7 MB | 10.0 MB | 6.1 MB | 28.0 → 29.3 ms | 4.8 → 5.5 ms |
| Another rulebook | 9.8 MB | 5.7 MB | 4.5 MB | 12.3 → 14.8 ms | 8.5 → 13.0 ms |
| Software manual | 6.4 MB | 3.7 MB | 3.5 MB | 1.8 → 4.3 ms | 0.8 → 2.6 ms |
| Programming book | 3.2 MB | 1.7 MB | 1.5 MB | 2.1 → 3.6 ms | 0.8 → 1.6 ms |
| Management book, scanned | 0.1 MB | 0.1 MB | 0.1 MB | 63.8 → 71.3 ms | 12.9 → 13.0 ms |

So a cache is worth much while many pages are drawn in a row, and little
for one page after a pause.

Releasing a cache isn't enough. The allocator keeps most of what is freed,
together with what drawing left behind. The memory of the process after the
three threads have drawn, without the finished pictures:

| PDF | System | All drawn | Caches released | Given back |
|---|---|---|---|---|
| Art-heavy rulebook | macOS | 107 MB | 89 MB | 38 MB |
| Software manual | macOS | 74 MB | 72 MB | 28 MB |
| Programming book | macOS | 43 MB | 43 MB | 17 MB |
| Art-heavy rulebook | Linux | 133 MB | 133 MB | 58 MB |
| Software manual | Linux | 95 MB | 95 MB | 75 MB |
| Programming book | Linux | 41 MB | 41 MB | 36 MB |

"Given back" is after asking the allocator to return what is free. Linux is
Debian 12 with glibc 2.36 on arm64, in a container.

## Change

A thread that has had nothing to do for 10 seconds releases its render
cache, and asks the allocator to give free memory back to the system. The
next page starts a new cache.

- `Document` gets a method `release_caches`, which does nothing by default.
  `HayroDocument` drops its render cache. `Transformed` passes the call on.
- The page and sidebar threads (`run` in noido-render's `lib.rs`) and the
  thumbnail thread wait for work with a time limit. When it runs out they
  call `release_caches` and `give_back_memory` once, and then wait without a
  limit, so an idle window doesn't wake up again.
- `give_back_memory` is new in noido-engine, which already makes system
  calls of its own. It calls `malloc_zone_pressure_relief` on
  macOS and `malloc_trim` on Linux with glibc. Elsewhere it does nothing.

## What stays the same

- Pages look the same.
- Drawing many pages in a row is as fast as now.
- Drawn pages and thumbnails are kept as now; only what hayro keeps to
  draw the next one goes.

## Alternatives

- **Only the thumbnails and the sidebar.** The page cache is the largest,
  and costs as little to start again. The pages next to the one being read
  are drawn ahead, so the reader rarely waits for the difference.
- **One cache for the three threads.** hayro's cache can't be shared
  between threads, and the three draw at different scales.
- **Release when the window loses focus.** Many windows stay in view
  without being used, and a reader who looks something up comes back soon.
- **An arena for the cache.** hayro allocates for itself and can't be given
  one, and the arena wouldn't hold what drawing leaves behind.

## Risks

- A reader who takes more than 10 seconds a page starts a new cache at
  most page turns: 1 to 8 ms more on the page thread for the PDFs above,
  and up to 28 ms for the slowest tenth of the pages.
- Giving memory back took 4 to 6 ms on macOS after much drawing, and next
  to nothing when little was free. Other threads can wait for that long when
  they allocate, also the one that draws the window. It happens at most once
  for each thread and pause.
- Data that stays can end up between the parts of a cache, and keep the
  memory around it from going back. Over 40 rounds of drawing and releasing
  on macOS, with such data added in every round, the process stayed within
  about 8 MB of what was in use; without giving back it was 25 to 45 MB over.

## Tests

- A thread releases once after a pause, and not again until it has drawn.
- It doesn't release while there is work.
- A thread that released draws the next page as before.
- `HayroDocument` starts a new cache after a release, and the page is the
  same.
- `Transformed` passes the call on.
- Memory in use is the same after `give_back_memory`.

The time limit is passed to the threads, so that the tests don't wait. How
much goes back is up to the system, and is measured by hand.
