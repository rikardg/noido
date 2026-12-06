# A failed page looks failed, not loading

Issue #144. Follow-up to the non-goal in
`2026-11-07-engine-panic-render-threads-design.md`.

## Problem

A page whose render failed and a page still loading both draw as blank
paper (or as their thumbnail, if one came). The app drops the texture and
calls `RenderTracker::mark_failed`, but nothing reads the failure back, so
a broken page looks like one that never finishes loading.

## Change

- **core:** `RenderTracker::failed(page) -> bool`: the page's last render
  failed and no newer request is pending. A zoom that asks for the page
  again makes it loading until that render answers; a later success
  clears the failure (`mark_ready` already does). Pages out of range are
  not failed.
- **egui:** `image::paint_failure(painter, rect, stand_in, visuals)`,
  painted over the page after `paint_page` in the document view and in the
  pagelet when the tracker says the page failed:
  - no stand-in: a translucent grey over the paper, so the page is
    visibly not blank paper, and the label in the middle;
  - with a thumbnail as stand-in: the thumbnail stays (it is the page's
    content, only soft), with the label at the page's foot.
  - The label is "This page could not be drawn" in the weak text colour on
    a small rounded plate in the window fill, clipped to the page (the
    existing clip intersected). A page smaller than the label gets no
    label, only the shade: cut off, it would not read.

## Tests

- tracker: failed after `mark_failed`; not failed after a new request at
  another scale; not failed after `mark_ready`; out of range is false.
- harness, `FailingEngine`: the page draws the label and a page of a
  working engine does not (also while it is still loading, with
  `GatedEngine`).

## Out of scope

Failed thumbnails in the sidebar; retrying a failed render.
