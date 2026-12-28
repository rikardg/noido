//! Its own test binary: the setting is for the whole process.
#![cfg(all(target_os = "linux", target_env = "gnu"))]

use std::sync::Barrier;

/// The heaps glibc has now.
fn heaps() -> usize {
    let mut text = std::ptr::null_mut();
    let mut len = 0;
    // SAFETY: `text` and `len` outlive the stream, and are set once it is
    // closed. The text is then ours to read and free.
    #[allow(unsafe_code)]
    unsafe {
        let stream = libc::open_memstream(&mut text, &mut len);
        assert!(!stream.is_null());
        assert_eq!(libc::malloc_info(0, stream), 0);
        assert_eq!(libc::fclose(stream), 0);
        let info = std::slice::from_raw_parts(text.cast::<u8>(), len);
        let heaps = String::from_utf8_lossy(info).matches("<heap nr=").count();
        libc::free(text.cast());
        heaps
    }
}

#[test]
fn threads_get_no_heaps_of_their_own() {
    noido_engine::share_one_heap();
    // The thread of the test may have got one before the call.
    let before = heaps();
    let all_allocated = Barrier::new(8);
    std::thread::scope(|s| {
        for _ in 0..8 {
            s.spawn(|| {
                let block = std::hint::black_box(vec![1u8; 5000]);
                // A thread that ends leaves its heap to the next one.
                all_allocated.wait();
                drop(block);
            });
        }
    });
    assert_eq!(heaps(), before);
}
