# Deciding which page images to make, apart from the window

## The problem

While the desktop app draws the pages, it also decides which page images to
make, in what order, how sharp, and which ones to keep in memory. That is about
170 lines in the middle of `pages()` in `app.rs`, which has 640. Only a test
that runs the whole window can reach them. A mistake there gives blurry pages,
or takes too much memory.

## Goals

- The decisions are in `noido-core`, and have tests without a window.
- `pages()` gets shorter, as a first step to splitting `show()` (C13).
- Nothing changes for the reader: the same images are asked for, in the same
  order, at the same scale, and the same ones are kept.

## Not included

- Any change to the limits or the rules.
- The text that is asked for, and the thumbnails: they stay in `pages()`.
- Android. It has simpler rules of its own, in Kotlin.
- The rest of `pages()` and `show()`, which is C13.

## Approaches

- **A function in `noido-core`** that is given what matters and returns a plan.
  This one is chosen. The view and the page layout are there already.
- **An object in the desktop app** that owns the images and the limits. It is
  quicker to make, but still needs the window to be tested.
- **Sharing it with Android now.** That changes what Android does, for no known
  problem.

## The design

A new module, `noido_core::render_plan`:

```rust
/// What the plan depends on, beside the view.
pub struct Situation {
    /// The top and bottom of what is shown, in the coordinates of the layout.
    pub shown: (f32, f32),
    /// The page area with no scroll bar, and the room that a bar takes.
    pub outer: (f32, f32),
    pub bar: Option<f32>,
    pub pixels_per_point: f32,
    /// The most pixels that an image may have on a side.
    pub max_side: u32,
    /// The page that the reader is at, if it isn't the first one shown.
    pub focus: Option<usize>,
    pub direction: Direction,
    /// The pages of the next and the previous search hit.
    pub hits: Vec<usize>,
    /// Where Back and Forward go.
    pub history: Vec<DocPoint>,
    /// The page in the pagelet, and how wide it is there, in points.
    pub pagelet: Option<(usize, f32)>,
    /// How many bytes of images to keep.
    pub budget: u64,
    /// What a million pixels take to render, in milliseconds, once known, and
    /// how long a frame lasts.
    pub cost_per_megapixel: Option<f32>,
    pub frame_ms: f32,
}

pub struct RenderPlan {
    /// The pages shown, with the whole of each spread.
    pub visible: Range<usize>,
    pub keep: Keep,
    /// The pages to render and at which scale, the most urgent first.
    pub renders: Vec<(usize, f32)>,
}

pub fn plan(view: &View, now: &Situation) -> RenderPlan;
```

The limits move there too: how many spreads are rendered ahead, and how many
are kept at most and at least. The memory budget stays in the app, as tests
change it.

The app collects the situation, asks for the plan, and carries it out in the
order it does now. It tells the render thread what to keep before it asks for
anything, as that thread skips what isn't kept. The tracker forgets the rest
after that.

## Tests

- In `noido-core`, without a window: the order of the pages; what is kept under
  a small budget, and for pages that render quickly; hits, history and the
  pagelet, near and far; a page that is both shown and in the pagelet; one and
  two pages side by side; scales in paged mode; a document without pages.
- The desktop tests stay as they are.
- While this is built, the old code stays beside the new, and each frame of
  every desktop test checks that both decide the same. So does a test, which
  is not kept, that uses the app at random: other pages, zooms, modes, window
  sizes, searches and pagelets. The old code is removed once both agree.
