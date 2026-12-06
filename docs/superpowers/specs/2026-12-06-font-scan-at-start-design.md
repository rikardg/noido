# The system font scan runs alongside startup

- Date: 2026-12-06.
- From: the profiling round of 2026-12-06 (samply on macOS).

## Intent

The first window no longer waits for every system font to be scanned:
the scan starts on its own thread as the app launches, and is done, or
nearly, by the time the theme asks for its faces.

## Why

`configure` reads the system theme on the main thread, before the first
frame, and `Fonts::load` asks native-theme for the interface, monospace
and heading faces. Any family but macOS's interface font (which
native-theme reads from its own file) makes native-theme load its font
database: fontdb scans every system font. On a rulebook's start that is
12.8 ms of the 15.7 ms `Fonts::load` takes. The main thread reaches
`configure` about 170 ms after `run_app` starts (event loop, window,
wgpu), time enough for the scan on another core.

egui's own scan (fontique, for fallback glyphs) runs on egui's
`egui_system_font_provider` thread and holds up no window; it stays.

## Change

- **egui**: at the start of `run_app` (macOS) and `run` (Linux, Windows),
  before the event loop is built, a thread warms native-theme's font
  database by asking `native_theme::fonts::system_face` for a family no
  system has: the database loads, and nothing is found. The database is
  native-theme's, once per process and shared by every caller, so
  `configure`'s faces later come from it, or wait only for what is left
  of the scan. Only a launch of the window does this: `--version`,
  `--install` and the rest do not. The faces chosen do not change.

Not done:

- Turning off egui's fallback scan: it is off the startup path, and it
  gives the glyphs the interface font lacks.
- Reading the whole system theme off the main thread: native-theme asks
  AppKit, which is not safe to call from another thread before the app
  is up.

## Tests

- egui: the warm-up runs its work on a thread other than the caller's
  and returns without waiting for it, through a seam that takes the work
  as a closure. Written first and watched failing. The time saved shows
  in the profile only.

## Check

A second samply run on the rulebook: `load_system_fonts` is off the main
thread, and `Fonts::load` there drops from about 16 ms to about 3 ms.
