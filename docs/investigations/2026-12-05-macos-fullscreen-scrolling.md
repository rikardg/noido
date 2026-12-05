# macOS fullscreen scrolling at 20 fps: investigation

Date: 2026-12-05

Status: fixed. `egui: three drawables so macOS fullscreen scrolling keeps
up` asks macOS for three drawables instead of two; see the end.

## Question

Scrolling a page in a green-button fullscreen window on macOS is choppy;
the same page in a window scrolls smoothly. Issue #80, open since
2026-11-13 and visible in builds from before the unified title bar. What
is slow, and why only in fullscreen?

## Answer

Not noido. The app's own work is 0.3-0.4 ms a frame in both cases, and
the frame interval is a metronomic 50.0 ms in fullscreen. The app is not
slow; it is not allowed to draw.

What a frame waits for is `CAMetalLayer.nextDrawable`: in a sample of the
process during a fullscreen scroll, 96% of main-thread samples sat in
`egui_wgpu::Painter::paint_and_update_textures` →
`wgpu Surface::get_current_texture` → `wgpu_hal::metal::Surface::
acquire_texture` → `-[CAMetalLayer nextDrawable]` →
`CAMetalLayerPrivateNextDrawableLocked` → `_dispatch_semaphore_wait_slow`.
The window server hands the layer a new drawable only every third refresh.

The layer has two drawables. eframe's `NativeOptions::default()` asks for
`egui_wgpu::SurfaceConfig::LOW_LATENCY`, whose frame latency is 1, and
wgpu-hal's Metal backend turns that into `CAMetalLayer.maximumDrawable
Count = frame latency + 1`. Two is a good default in a window. In
fullscreen it is not: macOS then presents a Metal layer's frames directly
to the display (Apple's documented "direct to display" fullscreen mode),
and two drawables starve that path. Three do not.

## What was measured

A temporary probe (since removed) logged every document window's frame
interval, the duration of noido's own pass, the pointer, the wheel events
and the current surface configuration to a CSV, and could drive the view
itself so scrolling could be measured without synthetic input.

- **Real scrolling, both window shapes.** A trackpad scroll in fullscreen
  ran at 20 fps: frame interval p50 49.9-50.0 ms, noido's pass p50
  0.36 ms, 22.6-25 wheel events a second, every frame carrying one. The
  same scroll in a window ran at 60 fps, 60 wheel events a second.
- **Hover alone.** With no wheel events at all, the app scrolling itself
  and the pointer over the page, fullscreen ran at 20.8 fps; the same
  self-scroll with the pointer elsewhere ran at 60. Whatever the pointer
  changes, the frame rate follows it — but only while the layer has two
  drawables (see below).
- **Asking to repaint every frame did not help.** In fullscreen with the
  app calling `request_repaint()` every frame, frames still came 50 ms
  apart: the wait is for a drawable, not for egui or winit to schedule a
  frame.
- **The drawable count, alone, in one session.** Switching only the
  surface configuration every 4 s while the app scrolled itself in
  fullscreen:

  | drawables | frames | frame interval p50 |
  | --- | --- | --- |
  | 3 | 174 | 16.7 ms |
  | 2 | 84 | 49.5 ms |
  | 3 | 238 | 16.7 ms |
  | 2 | 81 | 50.0 ms |
  | 3 | 236 | 16.7 ms |

  noido's own pass stayed at 0.27-0.43 ms throughout. A second session
  agreed: 2 drawables 27.5 ms, 3 drawables 16.7 ms.
- **Present mode is not the lever.** `Immediate` with two drawables was
  worse (49.7 ms); with three it ran uncapped (300-800 fps), which is not
  wanted here.
- **Not a fullscreen transition problem.** The stall follows the real
  fullscreen Space (the green button, or a window that is on screen when
  it goes fullscreen), and it does not appear in a window of any size.

Reported by the user while trying the fix, and not measured here: the
stall only happens with the built-in display as the only screen. That fits
a presentation path macOS only takes for a layer that covers the display:
with a second screen attached, the window server composites instead.

## The fix

`frontends/gui-egui/src/main.rs` now builds the macOS window's options
with `SurfaceConfig::HIGH_THROUGHPUT`: three drawables instead of
eframe's two. The cost is at most one frame of latency more, which a
reader does not feel, and the test `a_window_asks_for_three_drawables`
pins the configuration (a timing test would be a wall clock).

Only macOS takes it. The setting is not inert elsewhere: wgpu-hal's
Vulkan backend uses `maximum_frame_latency + 1` as `minImageCount`, and
DX12 uses it for `SetMaximumFrameLatency` and its buffer count; only GLES
ignores it. Raising it everywhere would buy nothing on those platforms
and cost a frame of latency.

## Still open

- egui-wgpu's low-latency default is the thing that starves fullscreen on
  macOS. It already raises the count to three while live-resizing there
  (`macos-window-resize-jitter-fix`), for the same reason: transaction
  presentation holds a drawable. A fix upstream, keyed on fullscreen
  rather than macOS generally, would spare every eframe app this.
- Whether three drawables also help scrolling on Linux, where the Vulkan
  backend sizes the swapchain from the same number, is unmeasured. If a
  Wayland session paces badly under load, that is the knob to try.

## Sources

- Apple, "Managing your game window for Metal in macOS": direct to
  display is a fullscreen mode, for an opaque layer on Apple silicon.
- MoltenVK issue #808, "Maximizing the window makes the app run very
  slow": fullscreen uses direct to display, and an app with two swapchain
  images runs very slowly where three do not.
- `egui-wgpu` 0.37 `SurfaceConfig::{LOW_LATENCY, HIGH_THROUGHPUT}`;
  `wgpu-hal` 30 `metal/surface.rs` (`setMaximumDrawableCount(latency + 1)`).
