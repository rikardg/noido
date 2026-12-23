//! A quit that comes from macOS: ⌘Q, the app menu, the Dock, another app,
//! or the end of the session. AppKit asks the app delegate (winit's,
//! lacking the method; it is added to that class here, as `open_urls`
//! does) whether to go ahead. noido saves first, and holds the quit back
//! if something can't be saved, so that its shell can ask the reader. The
//! end of the session is never held back: that would stop the logout.

use std::ffi::CString;
use std::sync::OnceLock;

use objc2::encode::Encode;
use objc2::ffi::class_addMethod;
use objc2::runtime::{AnyObject, Imp, Sel};
use objc2::sel;
use objc2_app_kit::{NSApplication, NSApplicationTerminateReply};
use objc2_foundation::{MainThreadMarker, NSAppleEventDescriptor, NSAppleEventManager};

use crate::menu::{self, MenuCommand};

/// The Apple event that quits an app: its class and id.
const CORE_EVENT: u32 = u32::from_be_bytes(*b"aevt");
const QUIT: u32 = u32::from_be_bytes(*b"quit");
/// Where the event says why (`kAEQuitReason`). Most quits have nothing
/// there, and "quit all" (`kAEQuitAll`) is a quit like any other.
const REASON: u32 = u32::from_be_bytes(*b"why?");
/// The reasons that end the session: `kAEShutDown`, `kAERestart` and
/// `kAEReallyLogOut`.
const SESSION_ENDS: [u32; 3] = [
    u32::from_be_bytes(*b"shut"),
    u32::from_be_bytes(*b"rest"),
    u32::from_be_bytes(*b"rlgo"),
];

static SAVE: OnceLock<Box<dyn Fn() -> bool + Send + Sync>> = OnceLock::new();

/// Whether `event`, the one being handled, ends the session.
fn ends_session(event: &NSAppleEventDescriptor) -> bool {
    let reasons = [
        event.attributeDescriptorForKeyword(REASON),
        event.paramDescriptorForKeyword(REASON),
    ];
    event.eventClass() == CORE_EVENT
        && event.eventID() == QUIT
        && reasons.iter().flatten().any(|reason| {
            SESSION_ENDS.contains(&reason.enumCodeValue())
                || SESSION_ENDS.contains(&reason.typeCodeValue())
        })
}

/// Whether to quit now: at the end of a session, or if `save` says that
/// nothing worth asking about is lost.
fn go_ahead(session_ends: bool, save: impl FnOnce() -> bool) -> bool {
    session_ends || save()
}

extern "C-unwind" fn should_terminate(
    _this: &AnyObject,
    _cmd: Sel,
    _application: &NSApplication,
) -> NSApplicationTerminateReply {
    let session_ends = NSAppleEventManager::sharedAppleEventManager()
        .currentAppleEvent()
        .is_some_and(|event| ends_session(&event));
    if go_ahead(session_ends, || SAVE.get().is_none_or(|save| save())) {
        NSApplicationTerminateReply::TerminateNow
    } else {
        menu::queue(MenuCommand::Quit);
        NSApplicationTerminateReply::TerminateCancel
    }
}

/// Has a quit from macOS call `save` first, which says whether noido may
/// quit. If not, the app goes on and [`MenuCommand::Quit`] is queued.
/// Main thread only; call it after [`install_menu`](crate::install_menu).
/// A second call does nothing.
pub fn install_quit(save: impl Fn() -> bool + Send + Sync + 'static) {
    let mtm = MainThreadMarker::new().expect("the quit handler is installed on the main thread");
    if SAVE.set(Box::new(save)).is_err() {
        return;
    }
    let Some(delegate) = NSApplication::sharedApplication(mtm).delegate() else {
        eprintln!("noido: no app delegate; a quit will not ask about unsaved changes");
        return;
    };
    let object: &AnyObject = (*delegate).as_ref();
    let class = object.class();
    let types = CString::new(format!(
        "{}{}{}{}",
        NSApplicationTerminateReply::ENCODING,
        <&AnyObject>::ENCODING,
        Sel::ENCODING,
        <&AnyObject>::ENCODING,
    ))
    .unwrap_or_default();
    // SAFETY: `should_terminate` has the signature `types` describes
    // (NSUInteger; self, _cmd, application), and the class stays alive as
    // long as the delegate does.
    #[allow(unsafe_code)]
    let added = unsafe {
        class_addMethod(
            class as *const _ as *mut _,
            sel!(applicationShouldTerminate:),
            std::mem::transmute::<
                extern "C-unwind" fn(
                    &AnyObject,
                    Sel,
                    &NSApplication,
                ) -> NSApplicationTerminateReply,
                Imp,
            >(should_terminate),
            types.as_ptr(),
        )
    };
    if !added.as_bool() {
        eprintln!("noido: cannot add the quit handler; a quit will not ask about unsaved changes");
    }
}

#[cfg(test)]
mod tests {
    use objc2::rc::Retained;

    use super::*;

    fn event(class: u32, id: u32) -> Retained<NSAppleEventDescriptor> {
        NSAppleEventDescriptor::appleEventWithEventClass_eventID_targetDescriptor_returnID_transactionID(
            class, id, None, -1, 0,
        )
    }

    fn code(name: &[u8; 4]) -> u32 {
        u32::from_be_bytes(*name)
    }

    /// A quit event with `reason`, as an attribute or a parameter, and as a
    /// value or a type.
    fn quits_for(reason: u32) -> [Retained<NSAppleEventDescriptor>; 4] {
        let value = NSAppleEventDescriptor::descriptorWithEnumCode(reason);
        let kind = NSAppleEventDescriptor::descriptorWithTypeCode(reason);
        [
            (&value, true),
            (&value, false),
            (&kind, true),
            (&kind, false),
        ]
        .map(|(reason, attribute)| {
            let quit = event(CORE_EVENT, QUIT);
            if attribute {
                quit.setAttributeDescriptor_forKeyword(reason, REASON);
            } else {
                quit.setParamDescriptor_forKeyword(reason, REASON);
            }
            quit
        })
    }

    #[test]
    fn a_logout_a_restart_and_a_shutdown_end_the_session() {
        for reason in [b"rlgo", b"rest", b"shut"] {
            for quit in quits_for(code(reason)) {
                assert!(ends_session(&quit), "{reason:?}");
            }
        }
    }

    #[test]
    fn other_quits_do_not_end_the_session() {
        assert!(!ends_session(&event(CORE_EVENT, QUIT)));
        // "Quit all", and one that noido doesn't know.
        for reason in [b"quia", b"what"] {
            for quit in quits_for(code(reason)) {
                assert!(!ends_session(&quit), "{reason:?}");
            }
        }
        // Any other event under way when ⌘Q is pressed.
        let logout = NSAppleEventDescriptor::descriptorWithEnumCode(code(b"rlgo"));
        let other = event(CORE_EVENT, code(b"odoc"));
        other.setParamDescriptor_forKeyword(&logout, REASON);
        assert!(!ends_session(&other));
    }

    #[test]
    fn a_quit_waits_for_the_reader_only_with_changes_unsaved() {
        assert!(go_ahead(false, || true));
        assert!(!go_ahead(false, || false));
        assert!(go_ahead(true, || panic!("saved here, not on the way out")));
    }
}
