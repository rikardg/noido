//! The pointer's moves while a button is held.
//!
//! With a button held, the pointer's own moves come as "dragged" events,
//! not as plain ones. AppKit sends plain ones all the same after a press
//! in the top 44 pt of a fullscreen window, where it keeps a transparent
//! window of its own. One of them has a place near the window's bottom,
//! and egui then takes the click for a drag. This is a workaround for that:
//! <https://github.com/rust-windowing/winit/issues/4295>. When winit leaves
//! these moves out itself, it can go.

use std::cell::RefCell;
use std::ptr::{NonNull, null_mut};
use std::sync::OnceLock;

use block2::RcBlock;
use objc2_app_kit::{NSEvent, NSEventMask, NSEventType};
use objc2_foundation::MainThreadMarker;

/// How long after the last press a move is still left out when no button
/// is down any more, in seconds. The press of a quick tap is handled when
/// the button is already up; a release that never comes (a menu or a
/// window drag may take it) must not stop the moves for longer than this.
const RELEASE_DUE: f64 = 0.5;

/// What an event says of the mouse.
#[derive(Clone, Copy)]
enum Mouse {
    Down(isize),
    Up(isize),
    Move,
}

/// The buttons pressed and not yet released, as the events tell.
#[derive(Default)]
struct Held {
    buttons: Vec<isize>,
    /// When the last press was made.
    pressed_at: f64,
}

impl Held {
    /// Takes in what happened at `time`, in seconds, and says whether to
    /// leave it out. `down_now` is whether a button is down at this moment,
    /// which can be ahead of the events.
    fn leaves_out(&mut self, mouse: Mouse, time: f64, down_now: bool) -> bool {
        match mouse {
            Mouse::Down(button) => {
                self.buttons.push(button);
                self.pressed_at = time;
                false
            }
            Mouse::Up(button) => {
                self.buttons.retain(|held| *held != button);
                false
            }
            Mouse::Move => {
                if !down_now && time > self.pressed_at + RELEASE_DUE {
                    self.buttons.clear();
                }
                !self.buttons.is_empty()
            }
        }
    }
}

/// The mouse event `event` is, if the buttons or plain moves are in it.
fn mouse(event: &NSEvent) -> Option<Mouse> {
    match event.r#type() {
        NSEventType::LeftMouseDown | NSEventType::RightMouseDown | NSEventType::OtherMouseDown => {
            Some(Mouse::Down(event.buttonNumber()))
        }
        NSEventType::LeftMouseUp | NSEventType::RightMouseUp | NSEventType::OtherMouseUp => {
            Some(Mouse::Up(event.buttonNumber()))
        }
        NSEventType::MouseMoved => Some(Mouse::Move),
        _ => None,
    }
}

/// Leaves plain moves out of noido's events while a button is held. Called
/// on every frame; it acts once. Off the main thread it does nothing.
pub fn leave_out_moves_while_pressed() {
    static INSTALLED: OnceLock<()> = OnceLock::new();
    if MainThreadMarker::new().is_none() || INSTALLED.set(()).is_err() {
        return;
    }
    let held = RefCell::new(Held::default());
    let handler = RcBlock::new(move |event: NonNull<NSEvent>| -> *mut NSEvent {
        // SAFETY: AppKit hands the monitor an event that is valid for the
        // length of the call.
        #[allow(unsafe_code)]
        let seen = unsafe { event.as_ref() };
        let left_out = mouse(seen).is_some_and(|mouse| {
            let down_now = NSEvent::pressedMouseButtons() != 0;
            held.borrow_mut()
                .leaves_out(mouse, seen.timestamp(), down_now)
        });
        if left_out { null_mut() } else { event.as_ptr() }
    });
    let mask = NSEventMask::LeftMouseDown
        | NSEventMask::LeftMouseUp
        | NSEventMask::RightMouseDown
        | NSEventMask::RightMouseUp
        | NSEventMask::OtherMouseDown
        | NSEventMask::OtherMouseUp
        | NSEventMask::MouseMoved;
    // SAFETY: The block returns the event it was given, or null.
    #[allow(unsafe_code)]
    let monitor = unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask, &handler) };
    // It is there for as long as noido runs.
    std::mem::forget(monitor);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The order logged for a click on the search field in fullscreen.
    #[test]
    fn moves_between_a_press_and_its_release_are_left_out() {
        let mut held = Held::default();
        assert!(!held.leaves_out(Mouse::Move, 10.0, false));
        assert!(!held.leaves_out(Mouse::Down(0), 10.1, true));
        assert!(held.leaves_out(Mouse::Move, 10.1, true));
        assert!(held.leaves_out(Mouse::Move, 10.1, true));
        assert!(!held.leaves_out(Mouse::Up(0), 10.2, false));
        assert!(!held.leaves_out(Mouse::Move, 10.3, false));
    }

    #[test]
    fn a_long_press_leaves_moves_out_to_its_end() {
        let mut held = Held::default();
        held.leaves_out(Mouse::Down(0), 10.0, true);
        assert!(held.leaves_out(Mouse::Move, 60.0, true));
    }

    /// The finger is up again before noido gets to the press.
    #[test]
    fn a_quick_taps_moves_are_left_out() {
        let mut held = Held::default();
        assert!(!held.leaves_out(Mouse::Down(0), 10.0, false));
        assert!(held.leaves_out(Mouse::Move, 10.1, false));
        // An event made by AppKit may have no time.
        assert!(held.leaves_out(Mouse::Move, 0.0, false));
        held.leaves_out(Mouse::Up(0), 10.1, false);
        // Nor do those of the next one get through.
        held.leaves_out(Mouse::Down(0), 20.0, false);
        assert!(held.leaves_out(Mouse::Move, 20.1, false));
    }

    #[test]
    fn moves_come_back_after_a_release_that_was_not_seen() {
        let mut held = Held::default();
        held.leaves_out(Mouse::Down(0), 10.0, true);
        assert!(!held.leaves_out(Mouse::Move, 11.0, false));
        // For good, and not only while no button is down.
        assert!(!held.leaves_out(Mouse::Move, 11.1, true));
    }

    #[test]
    fn one_button_of_two_released_still_holds() {
        let mut held = Held::default();
        held.leaves_out(Mouse::Down(0), 10.0, true);
        held.leaves_out(Mouse::Down(1), 10.1, true);
        held.leaves_out(Mouse::Up(1), 10.2, true);
        assert!(held.leaves_out(Mouse::Move, 10.3, true));
        held.leaves_out(Mouse::Up(0), 10.4, false);
        assert!(!held.leaves_out(Mouse::Move, 10.5, false));
    }
}
