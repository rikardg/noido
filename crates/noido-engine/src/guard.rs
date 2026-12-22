//! A file mapped as it is, guarded: a page that can't be read any more (the
//! file truncated under it, a network share gone) reads as zeros and marks
//! the mapping broken, where it would otherwise kill the process with
//! SIGBUS. Whoever reads the bytes checks [`Guarded::readable`] after.

use std::ffi::{c_int, c_void};
use std::ops::Deref;
use std::os::fd::AsRawFd;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::{Mutex, OnceLock};

/// How many guarded mappings can be live at once: open documents and
/// reloads in flight.
pub(crate) const SLOTS: usize = 64;

/// Held by the crate's tests that keep a guarded mapping in this process:
/// the ones that fill the table count on having it to themselves.
#[cfg(test)]
pub(crate) static TABLE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// One guarded range. `start` is 0 while the slot is free and `CLAIMED`
/// while it is being mapped; the range is live while `len` is not 0.
struct Slot {
    start: AtomicUsize,
    len: AtomicUsize,
    broken: AtomicBool,
    /// Handlers working on this slot.
    busy: AtomicUsize,
}

const CLAIMED: usize = 1;

static TABLE: [Slot; SLOTS] = [const {
    Slot {
        start: AtomicUsize::new(0),
        len: AtomicUsize::new(0),
        broken: AtomicBool::new(false),
        busy: AtomicUsize::new(0),
    }
}; SLOTS];

/// Whether the handler is installed.
static INSTALLED: OnceLock<bool> = OnceLock::new();
/// What SIGBUS did before the guard, and the page size: set before the
/// handler is installed, read by it.
static PREVIOUS: OnceLock<libc::sigaction> = OnceLock::new();
static PAGE: AtomicUsize = AtomicUsize::new(0);

/// A file mapped read-only and shared, guarded. Public only to be held by
/// `PdfBytes::Guarded`; the module is private, so nothing outside can name it.
pub struct Guarded {
    ptr: usize,
    len: usize,
    slot: usize,
    over_a_network: bool,
    /// How many readers go through it here and there.
    scattered: Mutex<usize>,
    #[cfg(test)]
    advised: Mutex<Option<c_int>>,
}

/// `file`'s first `len` bytes, mapped and guarded: `None` if the guard
/// can't be installed, the table is full or the mapping fails.
pub(crate) fn map(file: &std::fs::File, len: usize) -> Option<Guarded> {
    if !*INSTALLED.get_or_init(install) || len == 0 {
        return None;
    }
    let slot = TABLE.iter().position(|slot| {
        slot.start
            .compare_exchange(0, CLAIMED, SeqCst, SeqCst)
            .is_ok()
    })?;
    // SAFETY: a new mapping at an address the kernel picks; nothing else
    // is touched. The file may change under it: that is what the guard is
    // for.
    #[allow(unsafe_code)]
    let ptr = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            len,
            libc::PROT_READ,
            libc::MAP_SHARED,
            file.as_raw_fd(),
            0,
        )
    };
    let entry = &TABLE[slot];
    if ptr == libc::MAP_FAILED {
        entry.start.store(0, SeqCst);
        return None;
    }
    entry.broken.store(false, SeqCst);
    entry.start.store(ptr as usize, SeqCst);
    entry.len.store(len, SeqCst);
    Some(Guarded {
        ptr: ptr as usize,
        len,
        slot,
        over_a_network: over_a_network(file),
        scattered: Mutex::new(0),
        #[cfg(test)]
        advised: Mutex::new(None),
    })
}

/// Whether `file` is on another computer, by the kind of its file system.
fn over_a_network(file: &std::fs::File) -> bool {
    let mut about = std::mem::MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: the file is open, and `about` is read only once it is filled.
    #[allow(unsafe_code)]
    let about = unsafe {
        if libc::fstatfs(file.as_raw_fd(), about.as_mut_ptr()) != 0 {
            return false;
        }
        about.assume_init()
    };
    #[cfg(target_os = "macos")]
    return about.f_flags & libc::MNT_LOCAL as u32 == 0;
    // NFS, SMB (its three kinds) and FUSE, as GNOME mounts shares.
    #[cfg(target_os = "linux")]
    return matches!(
        about.f_type as u32,
        0x6969 | 0x517b | 0xff53_4d42 | 0xfe53_4d42 | 0x6573_5546
    );
}

impl Guarded {
    pub(crate) fn over_a_network(&self) -> bool {
        self.over_a_network
    }

    /// False once a fault hit the mapping: some of its bytes read as zeros.
    pub(crate) fn readable(&self) -> bool {
        !TABLE[self.slot].broken.load(SeqCst)
    }

    /// A reader that goes through the mapping here and there begins, or is
    /// done. While there is one, macOS doesn't read ahead. Linux isn't told:
    /// it would fetch 4 KB at a time, which may well cost more than it saves,
    /// and maps local files this way too. To be measured first.
    pub(crate) fn scatter(&self, begins: bool) {
        let mut readers = self.scattered.lock().unwrap_or_else(|e| e.into_inner());
        let advice = match (*readers, begins) {
            (0, true) => Some(libc::MADV_RANDOM),
            (1, false) => Some(libc::MADV_NORMAL),
            _ => None,
        }
        .filter(|_| cfg!(target_os = "macos"));
        *readers = if begins { *readers + 1 } else { *readers - 1 };
        if let Some(advice) = advice {
            // SAFETY: the mapping is ours; the advice only says how to
            // fetch it, and one not taken changes nothing.
            #[allow(unsafe_code)]
            let _taken = unsafe { libc::madvise(self.ptr as *mut c_void, self.len, advice) } == 0;
            #[cfg(test)]
            if _taken {
                *self.advised.lock().unwrap() = Some(advice);
            }
        }
    }

    /// The advice the system last took.
    #[cfg(test)]
    pub(crate) fn advised(&self) -> Option<c_int> {
        *self.advised.lock().unwrap()
    }
}

impl Deref for Guarded {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        // SAFETY: `len` bytes mapped readable at `ptr` until the drop; a
        // page that faults is replaced by zeros, still readable.
        #[allow(unsafe_code)]
        unsafe {
            std::slice::from_raw_parts(self.ptr as *const u8, self.len)
        }
    }
}

impl Drop for Guarded {
    /// The handler must never `MAP_FIXED` over this range once it is
    /// unmapped: the addresses may by then belong to something else. The
    /// drop sets `len` to 0, then waits for `busy` to be 0; the handler
    /// raises `busy`, then reads `len`. All four are `SeqCst`, so they
    /// fall in one order: if the handler's raise comes before the drop's
    /// wait reads `busy`, the drop waits for it to finish; if after, the
    /// handler's read of `len` comes after the drop's store and sees 0, and
    /// it leaves the slot alone. Either way no handler is inside the slot
    /// once the wait ends, and none enters it after.
    fn drop(&mut self) {
        let slot = &TABLE[self.slot];
        slot.len.store(0, SeqCst);
        while slot.busy.load(SeqCst) != 0 {
            std::hint::spin_loop();
        }
        // SAFETY: the mapping is ours, and with `self` gone nothing borrows it.
        #[allow(unsafe_code)]
        unsafe {
            libc::munmap(self.ptr as *mut c_void, self.len);
        }
        slot.start.store(0, SeqCst);
    }
}

/// Keeps the previous action and installs the handler: false if either
/// fails.
fn install() -> bool {
    // SAFETY: libc calls on values we own. The previous action and the
    // page size are stored before the handler that reads them can run.
    #[allow(unsafe_code)]
    unsafe {
        let Ok(page) = usize::try_from(libc::sysconf(libc::_SC_PAGESIZE)) else {
            return false;
        };
        PAGE.store(page, SeqCst);
        let mut previous: libc::sigaction = std::mem::zeroed();
        if libc::sigaction(libc::SIGBUS, std::ptr::null(), &mut previous) != 0 {
            return false;
        }
        let _ = PREVIOUS.set(previous);
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = on_fault as *const () as usize;
        action.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK;
        libc::sigemptyset(&mut action.sa_mask);
        libc::sigaction(libc::SIGBUS, &action, std::ptr::null_mut()) == 0
    }
}

/// The range `slot` holds, if it is live and holds `addr`.
fn covers(slot: &Slot, addr: usize) -> Option<(usize, usize)> {
    let len = slot.len.load(SeqCst);
    let start = slot.start.load(SeqCst);
    (len != 0 && addr.wrapping_sub(start) < len).then_some((start, len))
}

/// The handler. Only atomics, `mmap` and `sigaction`: all
/// async-signal-safe. A fault in a live slot gets zeros from its page to
/// the end of the mapping, so the load is retried and reads them; the
/// mapping can fault again only below that page. Any other fault goes to
/// the previous action.
extern "C" fn on_fault(signal: c_int, info: *mut libc::siginfo_t, context: *mut c_void) {
    // SAFETY: the kernel hands an `info` for SIGBUS, which has an address.
    #[allow(unsafe_code)]
    let addr = unsafe { (*info).si_addr() } as usize;
    for slot in &TABLE {
        if covers(slot, addr).is_none() {
            continue;
        }
        // Raised before `covers` is asked again: see `Guarded::drop`.
        slot.busy.fetch_add(1, SeqCst);
        let fixed = covers(slot, addr).is_some_and(|range| zero_from(slot, range, addr));
        slot.busy.fetch_sub(1, SeqCst);
        if fixed {
            return;
        }
    }
    hand_on(signal, info, context);
}

/// Zeros over `slot`'s mapping, `start..start + len`, from `addr`'s page
/// to its end; false if `mmap` fails.
fn zero_from(slot: &Slot, (start, len): (usize, usize), addr: usize) -> bool {
    let from = addr & !(PAGE.load(SeqCst) - 1);
    let end = start + len;
    // SAFETY: `from..end` is inside the slot's mapping, which `busy` keeps
    // from being unmapped until this returns. errno is put back: the
    // interrupted code may be about to read it.
    #[allow(unsafe_code)]
    unsafe {
        let saved = *errno();
        let zeros = libc::mmap(
            from as *mut c_void,
            end - from,
            libc::PROT_READ,
            libc::MAP_FIXED | libc::MAP_PRIVATE | libc::MAP_ANON,
            -1,
            0,
        );
        *errno() = saved;
        if zeros == libc::MAP_FAILED {
            return false;
        }
    }
    slot.broken.store(true, SeqCst);
    true
}

#[cfg(target_os = "linux")]
use libc::__errno_location as errno;
#[cfg(target_os = "macos")]
use libc::__error as errno;

/// Hands a fault that isn't ours to the action SIGBUS had before: its
/// handler is called; a default or ignored action is put back and the
/// fault left to repeat under it, which kills as it would have.
///
/// The previous action's `sa_mask`, `SA_RESETHAND` and `SA_NODEFER` are
/// not applied when its handler is called from here. What this meets is
/// std's stack-overflow handler, which needs none of them, or the default
/// action, which is put back whole.
fn hand_on(signal: c_int, info: *mut libc::siginfo_t, context: *mut c_void) {
    // SAFETY: `PREVIOUS` is a valid action, kept from `sigaction`; a
    // handler is called with the arguments its flags say it takes.
    #[allow(unsafe_code)]
    unsafe {
        let previous = PREVIOUS.get().copied().unwrap_or(std::mem::zeroed());
        let handler = previous.sa_sigaction;
        if handler == libc::SIG_DFL || handler == libc::SIG_IGN {
            libc::sigaction(signal, &previous, std::ptr::null_mut());
        } else if previous.sa_flags & libc::SA_SIGINFO != 0 {
            let handler: extern "C" fn(c_int, *mut libc::siginfo_t, *mut c_void) =
                std::mem::transmute(handler);
            handler(signal, info, context);
        } else {
            let handler: extern "C" fn(c_int) = std::mem::transmute(handler);
            handler(signal);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::os::unix::process::ExitStatusExt;
    use std::process::{Command, Output, Stdio};

    /// In the child, runs `work` and gives `None`; in the parent, runs the
    /// test `name` again in a child process and gives its output. A fault
    /// the guard fails to catch then fails the test, not the whole run.
    fn in_child(name: &str, work: impl FnOnce()) -> Option<Output> {
        if std::env::var_os("NOIDO_GUARD_CHILD").is_some() {
            work();
            return None;
        }
        let module = module_path!().split_once("::").unwrap().1;
        let child = Command::new(std::env::current_exe().unwrap())
            .args([&format!("{module}::{name}"), "--exact", "--nocapture"])
            .env("NOIDO_GUARD_CHILD", "1")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // A handler that returns on a fault it can't mend loops the child
        // forever: a bound against a hang, not a speed test.
        let pid = child.id();
        let (send, receive) = std::sync::mpsc::channel();
        std::thread::spawn(move || send.send(child.wait_with_output()));
        match receive.recv_timeout(std::time::Duration::from_secs(30)) {
            Ok(output) => Some(output.unwrap()),
            Err(_) => {
                // SAFETY: a signal to the child we started.
                #[allow(unsafe_code)]
                unsafe {
                    libc::kill(pid as libc::pid_t, libc::SIGKILL);
                }
                panic!("the child {name} hung");
            }
        }
    }

    /// Asserts the child ran its one test and it passed: a filter that
    /// matches nothing also exits 0.
    fn assert_passed(output: &Output) {
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "child: {:?}\n{stdout}\n{}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        );
    }

    /// A file of `len` bytes of `b'a'`, open for reading and writing.
    fn file(dir: &tempfile::TempDir, name: &str, len: usize) -> std::fs::File {
        let path = dir.path().join(name);
        std::fs::File::create(&path)
            .unwrap()
            .write_all(&vec![b'a'; len])
            .unwrap();
        std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .unwrap()
    }

    const MIB: usize = 1 << 20;

    #[test]
    fn a_truncated_file_reads_zeros_and_turns_unreadable() {
        let Some(output) = in_child("a_truncated_file_reads_zeros_and_turns_unreadable", || {
            let dir = tempfile::tempdir().unwrap();
            let file = file(&dir, "doc", MIB);
            let guarded = map(&file, MIB).expect("a guarded mapping");
            assert!(guarded.readable());
            file.set_len(4096).unwrap();
            assert_eq!(guarded[MIB / 2], 0);
            assert!(!guarded.readable());
        }) else {
            return;
        };
        assert_passed(&output);
    }

    #[test]
    fn a_fault_outside_any_guarded_mapping_still_kills() {
        let Some(output) = in_child("a_fault_outside_any_guarded_mapping_still_kills", || {
            let dir = tempfile::tempdir().unwrap();
            let _guarded = map(&file(&dir, "small", 4096), 4096).expect("a guarded mapping");
            let file = file(&dir, "plain", MIB);
            // SAFETY: none; the point is the fault.
            #[allow(unsafe_code)]
            let plain = unsafe { memmap2::Mmap::map(&file) }.unwrap();
            file.set_len(4096).unwrap();
            std::hint::black_box(plain[MIB / 2]);
        }) else {
            return;
        };
        assert!(!output.status.success());
        assert_eq!(output.status.signal(), Some(libc::SIGBUS));
    }

    #[test]
    fn a_fault_outside_goes_to_the_previous_handler() {
        extern "C" fn previous(_: c_int, _: *mut libc::siginfo_t, _: *mut c_void) {
            // SAFETY: `_exit` is async-signal-safe.
            #[allow(unsafe_code)]
            unsafe {
                libc::_exit(42)
            }
        }
        let Some(output) = in_child("a_fault_outside_goes_to_the_previous_handler", || {
            // SAFETY: an action we own, installed before anything faults.
            #[allow(unsafe_code)]
            unsafe {
                let mut action: libc::sigaction = std::mem::zeroed();
                action.sa_sigaction = previous as *const () as usize;
                action.sa_flags = libc::SA_SIGINFO;
                assert_eq!(
                    libc::sigaction(libc::SIGBUS, &action, std::ptr::null_mut()),
                    0
                );
            }
            let dir = tempfile::tempdir().unwrap();
            let _guarded = map(&file(&dir, "small", 4096), 4096).expect("a guarded mapping");
            let file = file(&dir, "plain", MIB);
            // SAFETY: none; the point is the fault.
            #[allow(unsafe_code)]
            let plain = unsafe { memmap2::Mmap::map(&file) }.unwrap();
            file.set_len(4096).unwrap();
            std::hint::black_box(plain[MIB / 2]);
        }) else {
            return;
        };
        assert_eq!(output.status.code(), Some(42), "{output:?}");
    }

    #[test]
    fn a_fault_outside_still_kills_when_sigbus_was_default() {
        let Some(output) = in_child(
            "a_fault_outside_still_kills_when_sigbus_was_default",
            || {
                // SAFETY: an action set before anything faults; the guard keeps
                // it as the one to hand on to.
                #[allow(unsafe_code)]
                unsafe {
                    assert_ne!(libc::signal(libc::SIGBUS, libc::SIG_DFL), libc::SIG_ERR);
                }
                let dir = tempfile::tempdir().unwrap();
                let _guarded = map(&file(&dir, "small", 4096), 4096).expect("a guarded mapping");
                let file = file(&dir, "plain", MIB);
                // SAFETY: none; the point is the fault.
                #[allow(unsafe_code)]
                let plain = unsafe { memmap2::Mmap::map(&file) }.unwrap();
                file.set_len(4096).unwrap();
                std::hint::black_box(plain[MIB / 2]);
            },
        ) else {
            return;
        };
        assert_eq!(output.status.signal(), Some(libc::SIGBUS), "{output:?}");
    }

    #[test]
    fn stack_overflow_still_reported() {
        fn deeper(depth: u64) -> u64 {
            let frame = std::hint::black_box([depth; 64]);
            if frame[0] == u64::MAX {
                return 0;
            }
            deeper(frame[1] + 1) + frame[2]
        }
        let Some(output) = in_child("stack_overflow_still_reported", || {
            let dir = tempfile::tempdir().unwrap();
            let _guarded = map(&file(&dir, "small", 4096), 4096).expect("a guarded mapping");
            std::hint::black_box(deeper(0));
        }) else {
            return;
        };
        assert!(!output.status.success());
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("has overflowed its stack"), "{stderr}");
    }

    #[test]
    fn slots_come_back_after_drop() {
        let _lock = TABLE_LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let file = file(&dir, "small", 4096);
        for round in 0..3 * SLOTS {
            assert!(map(&file, 4096).is_some(), "round {round}");
        }
    }

    #[test]
    fn a_full_table_maps_nothing() {
        let _lock = TABLE_LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let file = file(&dir, "small", 4096);
        let mut held: Vec<_> = (0..SLOTS).map(|_| map(&file, 4096).unwrap()).collect();
        assert!(map(&file, 4096).is_none());
        held.pop();
        assert!(map(&file, 4096).is_some());
    }

    #[test]
    fn dropping_a_broken_mapping_is_safe() {
        let Some(output) = in_child("dropping_a_broken_mapping_is_safe", || {
            let dir = tempfile::tempdir().unwrap();
            let file1 = file(&dir, "broken", MIB);
            let broken = map(&file1, MIB).unwrap();
            file1.set_len(4096).unwrap();
            assert_eq!(broken[MIB / 2], 0);
            drop(broken);
            let path = dir.path().join("fresh");
            let bytes: Vec<u8> = (0..MIB).map(|i| (i % 251) as u8).collect();
            std::fs::write(&path, &bytes).unwrap();
            let fresh = map(&std::fs::File::open(&path).unwrap(), MIB).unwrap();
            assert_eq!(&fresh[..], &bytes[..]);
            assert!(fresh.readable());
        }) else {
            return;
        };
        assert_passed(&output);
    }
}
