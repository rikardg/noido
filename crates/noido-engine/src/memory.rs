//! How the process allocates, and what it has freed given back to the
//! system.

/// Has all threads allocate from one heap. glibc otherwise gives each thread
/// its own, and what one thread leaves free the others can't use, so memory
/// grows as a document is read. Threads that allocate at the same time then
/// wait for each other, which makes drawing slightly slower.
///
/// Call it before there are other threads: a heap that exists stays. Only on
/// Linux with glibc; elsewhere it does nothing.
pub fn share_one_heap() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: only sets a number that glibc reads when a thread needs a
    // heap; no memory in use is touched. glibc doesn't promise that it is
    // thread-safe, one more reason to call it before there are threads.
    #[allow(unsafe_code)]
    unsafe {
        libc::mallopt(libc::M_ARENA_MAX, 1)
    };
}

/// Gives the memory the process has freed back to the system. An allocator
/// keeps much of it for later. Takes a few milliseconds after much drawing,
/// so for a thread with nothing else to do.
///
/// Only on macOS and on Linux with glibc; elsewhere it does nothing.
pub fn give_back_memory() {
    #[cfg(target_os = "macos")]
    {
        #[allow(unsafe_code)]
        unsafe extern "C" {
            /// From `<malloc/malloc.h>`; the libc crate doesn't have it.
            fn malloc_zone_pressure_relief(
                zone: *mut std::ffi::c_void,
                goal: libc::size_t,
            ) -> libc::size_t;
        }
        // SAFETY: may be called from any thread at any time. No zone means
        // all of them, and a goal of 0 as much as possible. Only memory that
        // is free is given back.
        #[allow(unsafe_code)]
        unsafe {
            malloc_zone_pressure_relief(std::ptr::null_mut(), 0)
        };
    }
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: may be called from any thread at any time; only memory that is
    // free is given back.
    #[allow(unsafe_code)]
    unsafe {
        libc::malloc_trim(0)
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_in_use_stays_as_it_is() {
        let blocks: Vec<Vec<u8>> = (0..2000).map(|n| vec![n as u8; 16 + n * 7]).collect();
        let kept: Vec<_> = blocks.into_iter().step_by(2).collect();
        give_back_memory();
        for (at, block) in kept.iter().enumerate() {
            let n = at * 2;
            assert!(block.len() == 16 + n * 7 && block.iter().all(|&b| b == n as u8));
        }
    }
}
