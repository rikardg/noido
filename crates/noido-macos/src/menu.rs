//! The menu bar: noido, File, Edit and Window, in place of winit's;
//! and the Dock icon's click with no window showing, which goes to the
//! app delegate (winit's, lacking the method; it is added to that class
//! here, as `open_urls` does).
//!
//! AppKit's actions (Quit, Close Window, the Edit and Window items) go
//! along the responder chain as in any Mac app: Quit reaches eframe's
//! `on_exit` through `applicationWillTerminate:`, unless `quit` holds it
//! back, Close Window becomes the window's close request. The Edit items find no taker in a document
//! window (winit's view has no `copy:`), so AppKit disables them there
//! and ⌘C and the rest go on to egui; in the Open panel's fields they
//! work. About noido shows its panel from here, with or without a
//! document. The rest is queued for the shell, which [`take_commands`]
//! drains; Settings, Edit Presets and Document Info, which go to the
//! focused document window, are disabled while none is key, and while the one that is has
//! no document yet or can't open it ([`set_document_shown`]). AppKit
//! takes an enabled item's key before the window sees it, so the keymap
//! doesn't act on it as well.

use std::cell::RefCell;
use std::ffi::{CStr, CString};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use objc2::encode::Encode;
use objc2::ffi::class_addMethod;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, Imp, Sel};
use objc2::{AnyThread, ClassType, DefinedClass, define_class, msg_send, sel};
use objc2_app_kit::{
    NSApplication, NSDocumentController, NSEventModifierFlags, NSMenu, NSMenuItem, NSPanel,
    NSWindow,
};
use objc2_foundation::{MainThreadMarker, NSObject, NSObjectProtocol, NSString, NSURL};

use crate::about::{self, About};

/// What a menu item asks of noido's shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuCommand {
    Settings,
    /// The page that makes and changes typeset presets.
    EditPresets,
    /// The document window's document info.
    DocumentInfo,
    Open,
    /// The Dock icon was clicked, or the app opened again, with no
    /// window showing.
    Reopen,
    /// The recent files' "Clear Menu" was chosen.
    ClearRecent,
    /// Quitting, by ⌘Q or any other way, found changes that can't be saved.
    Quit,
}

/// What a menu item does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Does {
    /// Asks the shell.
    Shell(MenuCommand),
    /// Shows the About panel.
    About,
    /// AppKit's own action, sent along the responder chain.
    AppKit(&'static CStr),
    /// A separator, not an item.
    Separator,
    /// AppKit's Services submenu.
    Services,
    /// The recently opened files' submenu, filled by [`set_recent`].
    Recent,
}

/// A modifier key that goes with ⌘ in an item's key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Also {
    Nothing,
    /// ⌥
    Option,
    /// ⌃
    Control,
}

/// One item of the menu bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Item {
    /// The menu it is in.
    pub menu: &'static str,
    pub title: &'static str,
    /// The key that goes with ⌘; empty for none.
    pub key: &'static str,
    /// What goes with ⌘ besides.
    pub also: Also,
    pub does: Does,
}

/// The menu bar, menu by menu in order. AppKit lists the windows at the
/// end of the Window menu.
pub fn menu_items() -> Vec<Item> {
    use Does::{About, AppKit, Recent, Separator, Services, Shell};
    use MenuCommand::{DocumentInfo, EditPresets, Open, Settings};
    let item = |menu, title, key, does| Item {
        menu,
        title,
        key,
        also: Also::Nothing,
        does,
    };
    let separator = |menu| item(menu, "", "", Separator);
    vec![
        item("noido", "About noido", "", About),
        separator("noido"),
        item("noido", "Settings…", ",", Shell(Settings)),
        item("noido", "Edit Presets…", "", Shell(EditPresets)),
        separator("noido"),
        item("noido", "Services", "", Services),
        separator("noido"),
        item("noido", "Hide noido", "h", AppKit(c"hide:")),
        Item {
            also: Also::Option,
            ..item(
                "noido",
                "Hide Others",
                "h",
                AppKit(c"hideOtherApplications:"),
            )
        },
        item("noido", "Show All", "", AppKit(c"unhideAllApplications:")),
        separator("noido"),
        item("noido", "Quit noido", "q", AppKit(c"terminate:")),
        item("File", "Open…", "o", Shell(Open)),
        item("File", "Open Recent", "", Recent),
        item("File", "Document Info…", "i", Shell(DocumentInfo)),
        item("File", "Close Window", "w", AppKit(c"performClose:")),
        item("Edit", "Cut", "x", AppKit(c"cut:")),
        item("Edit", "Copy", "c", AppKit(c"copy:")),
        item("Edit", "Paste", "v", AppKit(c"paste:")),
        item("Edit", "Select All", "a", AppKit(c"selectAll:")),
        item("Window", "Minimize", "m", AppKit(c"performMiniaturize:")),
        item("Window", "Zoom", "", AppKit(c"performZoom:")),
        // AppKit retitles it Exit Full Screen while in full screen.
        Item {
            also: Also::Control,
            ..item(
                "Window",
                "Enter Full Screen",
                "f",
                AppKit(c"toggleFullScreen:"),
            )
        },
        separator("Window"),
        item(
            "Window",
            "Bring All to Front",
            "",
            AppKit(c"arrangeInFront:"),
        ),
    ]
}

/// The modifiers of `item`'s key: ⌘, and what goes with it.
fn modifier_mask(item: &Item) -> NSEventModifierFlags {
    match item.also {
        Also::Nothing => NSEventModifierFlags::Command,
        Also::Option => NSEventModifierFlags::Command | NSEventModifierFlags::Option,
        Also::Control => NSEventModifierFlags::Command | NSEventModifierFlags::Control,
    }
}

static QUEUE: Mutex<Vec<MenuCommand>> = Mutex::new(Vec::new());
static WAKE: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();
static INSTALLED: AtomicBool = AtomicBool::new(false);
/// What [`set_document_shown`] said last.
static DOCUMENT_SHOWN: AtomicBool = AtomicBool::new(false);

/// The commands a shell item can carry, by its tag.
const COMMANDS: [MenuCommand; 7] = [
    MenuCommand::Settings,
    MenuCommand::EditPresets,
    MenuCommand::DocumentInfo,
    MenuCommand::Open,
    MenuCommand::Reopen,
    MenuCommand::ClearRecent,
    MenuCommand::Quit,
];

/// The tag of an item that carries no command. Not 0, a new item's tag,
/// which is the first command's.
const NO_COMMAND: isize = -1;

/// The tag of an item that does `does`: its command's, if it has one.
fn tag_of(does: Does) -> isize {
    let Does::Shell(command) = does else {
        return NO_COMMAND;
    };
    COMMANDS
        .iter()
        .position(|c| *c == command)
        .map_or(NO_COMMAND, |tag| tag as isize)
}

/// The command of the item tagged `tag`.
fn command_of(tag: isize) -> Option<MenuCommand> {
    usize::try_from(tag)
        .ok()
        .and_then(|tag| COMMANDS.get(tag))
        .copied()
}

/// The item tagged `tag` was chosen: queues its command.
fn chosen(tag: isize) {
    if let Some(command) = command_of(tag) {
        queue(command);
    }
}

/// Whether the item tagged `tag` is enabled, with or without a document
/// window `key`, and that window with its `document` or not: Settings,
/// Edit Presets and Document Info are the document's.
fn enabled(tag: isize, key: bool, document: bool) -> bool {
    command_of(tag).is_none_or(|command| match command {
        MenuCommand::Settings | MenuCommand::EditPresets | MenuCommand::DocumentInfo => {
            key && document
        }
        MenuCommand::Open | MenuCommand::Reopen | MenuCommand::ClearRecent | MenuCommand::Quit => {
            true
        }
    })
}

/// Says whether the document window in focus shows its document, rather
/// than that it is opening or can't be opened.
pub fn set_document_shown(shown: bool) {
    DOCUMENT_SHOWN.store(shown, Ordering::SeqCst);
}

/// Whether a document window is key: the root is never shown, so any
/// key window but a panel (the Open panel) is one.
fn document_window_key() -> bool {
    let Some(mtm) = MainThreadMarker::new() else {
        return false;
    };
    NSApplication::sharedApplication(mtm)
        .keyWindow()
        .is_some_and(|window| !window.isKindOfClass(NSPanel::class()))
}

/// The app was opened again (a click on the Dock icon), with or without
/// a window `visible`: with none, the shell decides what to show.
fn reopened(visible: bool) {
    if !visible {
        queue(MenuCommand::Reopen);
    }
}

/// Queues `command` for [`take_commands`] and wakes the shell.
pub(crate) fn queue(command: MenuCommand) {
    if let Ok(mut queue) = QUEUE.lock() {
        queue.push(command);
    }
    if let Some(wake) = WAKE.get() {
        wake();
    }
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements and Target has no
    // Drop.
    #[unsafe(super = NSObject)]
    #[ivars = About]
    struct Target;

    // SAFETY: NSObjectProtocol has no safety requirements.
    unsafe impl NSObjectProtocol for Target {}

    impl Target {
        /// Queues the command the item's tag names.
        // SAFETY: A menu item sends its action with itself as the sender.
        #[unsafe(method(noidoCommand:))]
        fn command(&self, sender: &NSMenuItem) {
            chosen(sender.tag());
        }

        /// Shows the About panel.
        // SAFETY: A menu item sends its action with itself as the sender.
        #[unsafe(method(noidoAbout:))]
        fn about(&self, _sender: &NSMenuItem) {
            if let Some(mtm) = MainThreadMarker::new() {
                about::show(mtm, self.ivars());
            }
        }

        /// Opens the file the item carries, as Finder's would: through
        /// the opened-URL queue.
        // SAFETY: A menu item sends its action with itself as the sender.
        #[unsafe(method(noidoOpenRecent:))]
        fn open_recent(&self, sender: &NSMenuItem) {
            let Some(object) = sender.representedObject() else {
                return;
            };
            let Ok(url) = object.downcast::<NSURL>() else {
                return;
            };
            if let Some(text) = url.absoluteString() {
                crate::open_urls::hand_over(text.to_string());
            }
        }

        /// Disables Settings, Edit Presets and Document Info with no document to carry
        /// them out; AppKit asks before showing the menu and before a key
        /// equivalent.
        #[unsafe(method(validateMenuItem:))]
        fn validate(&self, item: &NSMenuItem) -> bool {
            let document = DOCUMENT_SHOWN.load(Ordering::SeqCst);
            enabled(item.tag(), document_window_key(), document)
        }
    }
);

impl Target {
    fn new(about: About) -> Retained<Self> {
        let this = Self::alloc().set_ivars(about);
        // SAFETY: The signature of NSObject's init is correct.
        #[allow(unsafe_code)]
        unsafe {
            msg_send![super(this), init]
        }
    }
}

/// `applicationShouldHandleReopen:hasVisibleWindows:`: with no window
/// showing, the shell decides what a click on the Dock icon brings.
/// AppKit goes on with its own handling (bringing back a minimized
/// window) either way.
extern "C-unwind" fn should_handle_reopen(
    _this: &AnyObject,
    _cmd: Sel,
    _application: &NSApplication,
    visible: Bool,
) -> Bool {
    reopened(visible.as_bool());
    Bool::YES
}

/// The menu item for `item`, sent to `target` if noido answers it.
fn menu_item(
    mtm: MainThreadMarker,
    item: &Item,
    target: &Retained<Target>,
) -> Retained<NSMenuItem> {
    let action = match item.does {
        Does::Separator => return NSMenuItem::separatorItem(mtm),
        Does::Recent => {
            let submenu = NSMenu::initWithTitle(mtm.alloc(), &NSString::from_str(item.title));
            let holder = NSMenuItem::new(mtm);
            holder.setTitle(&NSString::from_str(item.title));
            holder.setSubmenu(Some(&submenu));
            // Nothing to offer until set_recent fills it.
            holder.setEnabled(false);
            RECENT.with(|recent| {
                *recent.borrow_mut() = Some(RecentMenu {
                    holder: holder.clone(),
                    submenu,
                    target: target.clone(),
                });
            });
            return holder;
        }
        Does::Services => {
            let services = NSMenu::initWithTitle(mtm.alloc(), &NSString::from_str(item.title));
            let holder = NSMenuItem::new(mtm);
            holder.setTitle(&NSString::from_str(item.title));
            holder.setSubmenu(Some(&services));
            // AppKit fills it.
            NSApplication::sharedApplication(mtm).setServicesMenu(Some(&services));
            return holder;
        }
        Does::Shell(_) => sel!(noidoCommand:),
        Does::About => sel!(noidoAbout:),
        Does::AppKit(name) => Sel::register(name),
    };
    // SAFETY: The action is a selector taking the sender, which the
    // target (or the responder chain, for AppKit's) answers.
    #[allow(unsafe_code)]
    let menu_item = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            mtm.alloc(),
            &NSString::from_str(item.title),
            Some(action),
            &NSString::from_str(item.key),
        )
    };
    menu_item.setKeyEquivalentModifierMask(modifier_mask(item));
    if let Does::Shell(_) | Does::About = item.does {
        menu_item.setTag(tag_of(item.does));
        // SAFETY: The target answers `noidoCommand:` and `noidoAbout:`; it
        // lives as long as the process.
        #[allow(unsafe_code)]
        unsafe {
            menu_item.setTarget(Some(target));
        }
    }
    menu_item
}

/// The File menu's Open Recent item and its submenu, and the target that
/// answers them. Main thread only, so a thread-local.
struct RecentMenu {
    holder: Retained<NSMenuItem>,
    submenu: Retained<NSMenu>,
    target: Retained<Target>,
}

thread_local! {
    static RECENT: RefCell<Option<RecentMenu>> = const { RefCell::new(None) };
}

/// The URL of the document at `path`. Not left to find out whether it is a
/// folder: that would ask the file system, which can take seconds on a
/// share.
fn url_of(path: &Path) -> Retained<NSURL> {
    NSURL::fileURLWithPath_isDirectory(&NSString::from_str(&path.to_string_lossy()), false)
}

/// Fills the File menu's Open Recent submenu with `entries`, newest
/// first, and `Clear Menu` last; with none, the item is disabled. Main
/// thread only; before [`install_menu`] it does nothing.
pub fn set_recent(entries: &[(String, PathBuf)]) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    RECENT.with(|recent| {
        let Ok(recent) = recent.try_borrow() else {
            return;
        };
        let Some(menu) = recent.as_ref() else {
            return;
        };
        menu.submenu.removeAllItems();
        for (label, path) in entries {
            // SAFETY: The target answers `noidoOpenRecent:`, and keeps
            // the URL it is given; both live as long as the process.
            #[allow(unsafe_code)]
            let item = unsafe {
                let item = NSMenuItem::initWithTitle_action_keyEquivalent(
                    mtm.alloc(),
                    &NSString::from_str(label),
                    Some(sel!(noidoOpenRecent:)),
                    &NSString::from_str(""),
                );
                let url = url_of(path);
                item.setRepresentedObject(Some(&url));
                item.setTarget(Some(&menu.target));
                item
            };
            // Not a shell command: `validateMenuItem:` leaves it be.
            item.setTag(NO_COMMAND);
            menu.submenu.addItem(&item);
        }
        if !entries.is_empty() {
            menu.submenu.addItem(&NSMenuItem::separatorItem(mtm));
            // SAFETY: The target answers `noidoCommand:`.
            #[allow(unsafe_code)]
            let clear = unsafe {
                let clear = NSMenuItem::initWithTitle_action_keyEquivalent(
                    mtm.alloc(),
                    &NSString::from_str("Clear Menu"),
                    Some(sel!(noidoCommand:)),
                    &NSString::from_str(""),
                );
                clear.setTarget(Some(&menu.target));
                clear
            };
            clear.setTag(tag_of(Does::Shell(MenuCommand::ClearRecent)));
            menu.submenu.addItem(&clear);
        }
        menu.holder.setEnabled(!entries.is_empty());
    });
}

/// Tells the system the file was opened, so the Dock icon's recents and
/// the system's Recent Items list it. Main thread only.
pub fn note_recent(path: &Path) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let url = url_of(path);
    NSDocumentController::sharedDocumentController(mtm).noteNewRecentDocumentURL(&url);
}

/// Forgets the recent files, in the system's list too. Main thread only.
pub fn clear_recent() {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    // SAFETY: The sender is only passed on to the delegate, and there is
    // none.
    #[allow(unsafe_code)]
    unsafe {
        NSDocumentController::sharedDocumentController(mtm).clearRecentDocuments(None);
    }
}

/// Puts noido's menu bar in place of winit's (build the event loop
/// without winit's default menu), turns window tabbing off, and has a
/// click on the Dock icon with no window showing queue
/// [`MenuCommand::Reopen`]. Each queued command calls `wake`; `about` is
/// what the About panel shows. Main thread only; call it before the first
/// window, so AppKit lists every window in the Window menu (and the
/// Dock's), and after winit's event loop is built, which sets the app
/// delegate. A second call does nothing.
pub fn install_menu(about: About, wake: impl Fn() + Send + Sync + 'static) {
    let mtm = MainThreadMarker::new().expect("the menu is installed on the main thread");
    if INSTALLED.swap(true, Ordering::SeqCst) {
        return;
    }
    let _ = WAKE.set(Box::new(wake));
    let app = NSApplication::sharedApplication(mtm);
    NSWindow::setAllowsAutomaticWindowTabbing(false, mtm);

    let target = Target::new(about);
    let bar = NSMenu::new(mtm);
    let mut menus: Vec<(&'static str, Retained<NSMenu>)> = Vec::new();
    for item in menu_items() {
        if menus.last().is_none_or(|(name, _)| *name != item.menu) {
            let menu = NSMenu::initWithTitle(mtm.alloc(), &NSString::from_str(item.menu));
            let holder = NSMenuItem::new(mtm);
            holder.setSubmenu(Some(&menu));
            bar.addItem(&holder);
            menus.push((item.menu, menu));
        }
        if let Some((_, menu)) = menus.last() {
            menu.addItem(&menu_item(mtm, &item, &target));
        }
    }
    // A menu item does not retain its target; this one lives as long as
    // the process.
    std::mem::forget(target);
    app.setMainMenu(Some(&bar));
    if let Some((_, window)) = menus.iter().find(|(name, _)| *name == "Window") {
        app.setWindowsMenu(Some(window));
    }

    let Some(delegate) = app.delegate() else {
        eprintln!("noido: no app delegate; a click on the Dock icon will not open anything");
        return;
    };
    let object: &AnyObject = (*delegate).as_ref();
    let class = object.class();
    let types = CString::new(format!(
        "{}{}{}{}{}",
        Bool::ENCODING,
        <&AnyObject>::ENCODING,
        Sel::ENCODING,
        <&AnyObject>::ENCODING,
        Bool::ENCODING
    ))
    .unwrap_or_default();
    // SAFETY: `should_handle_reopen` has the signature `types` describes
    // (BOOL; self, _cmd, application, BOOL), and the class stays alive as
    // long as the delegate does.
    #[allow(unsafe_code)]
    let added = unsafe {
        class_addMethod(
            class as *const _ as *mut _,
            sel!(applicationShouldHandleReopen:hasVisibleWindows:),
            std::mem::transmute::<
                extern "C-unwind" fn(&AnyObject, Sel, &NSApplication, Bool) -> Bool,
                Imp,
            >(should_handle_reopen),
            types.as_ptr(),
        )
    };
    if !added.as_bool() {
        eprintln!("noido: cannot add the reopen handler; a click on the Dock icon will do nothing");
    }
}

/// The commands queued since the last call, in order.
pub fn take_commands() -> Vec<MenuCommand> {
    QUEUE
        .lock()
        .map(|mut queue| std::mem::take(&mut *queue))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(menu: &'static str, title: &'static str, key: &'static str, does: Does) -> Item {
        Item {
            menu,
            title,
            key,
            also: Also::Nothing,
            does,
        }
    }

    /// `item` with ⌥ as well as ⌘.
    fn with_option(item: Item) -> Item {
        Item {
            also: Also::Option,
            ..item
        }
    }

    /// `item` with ⌃ as well as ⌘.
    fn with_control(item: Item) -> Item {
        Item {
            also: Also::Control,
            ..item
        }
    }

    fn separator(menu: &'static str) -> Item {
        item(menu, "", "", Does::Separator)
    }

    #[test]
    fn shell_items_and_a_reopen_with_no_window_queue_their_command() {
        // Off the main thread here, so without AppKit: what the item's
        // action and the delegate method call.
        chosen(tag_of(Does::Shell(MenuCommand::Settings)));
        chosen(NO_COMMAND);
        chosen(COMMANDS.len() as isize);
        reopened(true);
        reopened(false);
        assert_eq!(
            take_commands(),
            [MenuCommand::Settings, MenuCommand::Reopen]
        );
        assert!(take_commands().is_empty());
    }

    #[test]
    fn settings_presets_and_document_info_need_a_window_with_its_document() {
        for item in menu_items() {
            let tag = tag_of(item.does);
            assert!(enabled(tag, true, true), "{}", item.title);
            let windows = matches!(
                item.does,
                Does::Shell(
                    MenuCommand::Settings | MenuCommand::EditPresets | MenuCommand::DocumentInfo
                )
            );
            // No window, or one whose document is opening or couldn't be.
            for (key, document) in [(false, true), (true, false), (false, false)] {
                assert_eq!(enabled(tag, key, document), !windows, "{}", item.title);
            }
        }
        assert!(enabled(
            tag_of(Does::Shell(MenuCommand::ClearRecent)),
            false,
            false
        ));
    }

    #[test]
    fn about_asks_nothing_of_the_shell() {
        let about = menu_items()[0];
        assert_eq!((about.title, about.does), ("About noido", Does::About));
        assert_eq!(command_of(tag_of(about.does)), None);
    }

    #[test]
    fn menu_items_are_the_minimal_menu() {
        use Does::{AppKit, Shell};
        use MenuCommand::{DocumentInfo, EditPresets, Open, Settings};
        assert_eq!(
            menu_items(),
            vec![
                item("noido", "About noido", "", Does::About),
                separator("noido"),
                item("noido", "Settings…", ",", Shell(Settings)),
                item("noido", "Edit Presets…", "", Shell(EditPresets)),
                separator("noido"),
                item("noido", "Services", "", Does::Services),
                separator("noido"),
                item("noido", "Hide noido", "h", AppKit(c"hide:")),
                with_option(item(
                    "noido",
                    "Hide Others",
                    "h",
                    AppKit(c"hideOtherApplications:")
                )),
                item("noido", "Show All", "", AppKit(c"unhideAllApplications:")),
                separator("noido"),
                item("noido", "Quit noido", "q", AppKit(c"terminate:")),
                item("File", "Open…", "o", Shell(Open)),
                item("File", "Open Recent", "", Does::Recent),
                item("File", "Document Info…", "i", Shell(DocumentInfo)),
                item("File", "Close Window", "w", AppKit(c"performClose:")),
                item("Edit", "Cut", "x", AppKit(c"cut:")),
                item("Edit", "Copy", "c", AppKit(c"copy:")),
                item("Edit", "Paste", "v", AppKit(c"paste:")),
                item("Edit", "Select All", "a", AppKit(c"selectAll:")),
                item("Window", "Minimize", "m", AppKit(c"performMiniaturize:")),
                item("Window", "Zoom", "", AppKit(c"performZoom:")),
                // AppKit retitles it Exit Full Screen while in full screen.
                with_control(item(
                    "Window",
                    "Enter Full Screen",
                    "f",
                    AppKit(c"toggleFullScreen:")
                )),
                separator("Window"),
                item(
                    "Window",
                    "Bring All to Front",
                    "",
                    AppKit(c"arrangeInFront:")
                ),
            ]
        );
    }

    #[test]
    fn modifier_masks_are_command_and_the_extra_key() {
        use NSEventModifierFlags as M;
        let plain = item("File", "Open…", "o", Does::Shell(MenuCommand::Open));
        assert_eq!(modifier_mask(&plain), M::Command);
        assert_eq!(modifier_mask(&with_option(plain)), M::Command | M::Option);
        assert_eq!(modifier_mask(&with_control(plain)), M::Command | M::Control);
    }
}
