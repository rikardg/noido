//! What a reader is told when a PDF can't be opened.

use engine_hayro::HayroEngine;
use hayro::hayro_syntax::Pdf;
use noido_engine::{PdfBytes, PdfEngine};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Barrier, Mutex};
use std::thread::ThreadId;

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(format!(
        "{}/../../fixtures/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

/// The message `HayroEngine::open` gives for the fixture `name`.
fn open_message(name: &str) -> String {
    match HayroEngine::default().open(PdfBytes::from(fixture(name))) {
        Err(error) => error.to_string(),
        Ok(_) => panic!("{name} opened"),
    }
}

#[test]
fn a_non_pdf_is_not_a_readable_pdf() {
    assert_eq!(open_message("not-a-pdf.txt"), "not a readable PDF");
}

#[test]
fn a_password_protected_pdf_says_it_is_password_protected() {
    assert_eq!(
        open_message("encrypted.pdf"),
        "this PDF is password-protected"
    );
}

#[test]
fn an_encryption_noido_cannot_read_says_so() {
    assert_eq!(
        open_message("encrypted-pubkey.pdf"),
        "this PDF is encrypted in a way noido cannot read"
    );
}

#[test]
fn damaged_encryption_says_so() {
    assert_eq!(
        open_message("encrypted-damaged.pdf"),
        "this PDF's encryption is damaged"
    );
}

#[test]
fn the_encrypted_fixture_opens_with_its_password() {
    // Not merely a broken file: the password it was made with opens it, so
    // the message above is about the one it is missing, not a damage.
    let pdf = Pdf::new_with_password(fixture("encrypted.pdf"), "noido")
        .expect("the fixture's own password opens it");
    assert_eq!(pdf.pages().len(), 1);
    // The page's content is encrypted with its own object's key too, so a
    // wrong derivation shows here rather than in a page of garbage.
    assert_eq!(
        pdf.pages()[0].page_stream(),
        Some(&b"0 0 0 rg 100 100 100 100 re f"[..])
    );
}

/// A PDF that keeps which threads read it.
struct Read(Vec<u8>, Mutex<Vec<ThreadId>>);

impl AsRef<[u8]> for Read {
    fn as_ref(&self) -> &[u8] {
        self.1.lock().unwrap().push(std::thread::current().id());
        &self.0
    }
}

/// Our own change to hayro. With an unchanged hayro everything works, only a
/// large PDF on a share opens in seconds: a `[patch]` in Cargo.toml that no
/// longer fits hayro's version is no more than a warning from cargo.
#[test]
fn the_hayro_used_fetches_the_pages_in_parallel() {
    let bytes = Arc::new(Read(fixture("mixed-sizes.pdf"), Mutex::default()));
    Pdf::new(bytes.clone()).unwrap();
    let me = std::thread::current().id();
    assert!(bytes.1.lock().unwrap().iter().any(|&thread| thread != me));
}

/// The bytes of the fixture `name`, and what counts who has them.
fn counted(name: &str) -> (PdfBytes, Arc<Vec<u8>>) {
    let bytes = Arc::new(fixture(name));
    (PdfBytes::Memory(bytes.clone()), bytes)
}

/// Each thread of a window opens the PDF for itself.
#[test]
fn a_pdf_opened_again_is_not_read_again() {
    let engine = HayroEngine::default();
    let (bytes, held) = counted("two-pages.pdf");
    let first = engine.open(bytes.clone()).unwrap();
    let once = Arc::strong_count(&held);
    let second = engine.open(bytes.clone()).unwrap();
    assert_eq!(Arc::strong_count(&held), once, "read again");
    assert_eq!(first.page_count(), second.page_count());
    // One thread ending takes nothing from the others.
    drop(first);
    let third = engine.open(bytes).unwrap();
    assert_eq!(Arc::strong_count(&held), once - 1, "read again");
    assert_eq!(second.links(0).unwrap(), third.links(0).unwrap());
}

#[test]
fn a_pdf_is_let_go_with_its_last_document() {
    let engine = HayroEngine::default();
    let (bytes, held) = counted("two-pages.pdf");
    let documents = [(); 2].map(|()| engine.open(bytes.clone()).unwrap());
    drop(bytes);
    assert!(Arc::strong_count(&held) > 1);
    drop(documents);
    assert_eq!(Arc::strong_count(&held), 1, "the engine keeps the PDF");
}

/// A new version of the file is another read of it.
#[test]
fn another_read_is_another_pdf() {
    let engine = HayroEngine::default();
    let old = engine
        .open(PdfBytes::from(fixture("two-pages.pdf")))
        .unwrap();
    let new = engine.open(PdfBytes::from(fixture("text.pdf"))).unwrap();
    assert_ne!(old.text(0).unwrap(), new.text(0).unwrap());
    let same = engine.open(PdfBytes::from(fixture("text.pdf"))).unwrap();
    assert_eq!(same.text(0).unwrap(), new.text(0).unwrap());
}

/// The text thread opens the file when it first has something to do, which
/// can be after a new version was opened for the next threads.
#[test]
fn a_late_thread_finds_the_version_it_asks_for() {
    let engine = HayroEngine::default();
    let (old, held_old) = counted("two-pages.pdf");
    let (new, held_new) = counted("text.pdf");
    let _old = engine.open(old.clone()).unwrap();
    let _new = engine.open(new.clone()).unwrap();
    let counts = || (Arc::strong_count(&held_old), Arc::strong_count(&held_new));
    let once = counts();
    let _late = engine.open(old.clone()).unwrap();
    assert_eq!(counts(), once, "the old version was read again");
    let _next = engine.open(new.clone()).unwrap();
    assert_eq!(counts(), once, "the new version was read again");
}

#[test]
fn threads_that_open_at_once_read_the_pdf_once() {
    let engine = HayroEngine::default();
    let (bytes, held) = counted("links.pdf");
    let first = engine.open(bytes.clone()).unwrap();
    let once = Arc::strong_count(&held);
    drop(first);
    let (ready, opened) = (Barrier::new(6), Barrier::new(6));
    let read = AtomicUsize::new(0);
    std::thread::scope(|threads| {
        for _ in 0..6 {
            threads.spawn(|| {
                ready.wait();
                let _document = engine.open(bytes.clone()).unwrap();
                if opened.wait().is_leader() {
                    read.store(Arc::strong_count(&held), Ordering::SeqCst);
                }
                // Kept until the count is taken.
                opened.wait();
            });
        }
    });
    assert_eq!(read.into_inner(), once);
}

/// `pdf` with its table wrong about where one object is, for each object:
/// hayro finds out when it reads that object, and repairs the table then.
fn misplaced(pdf: &[u8]) -> Vec<Vec<u8>> {
    let entry = b" 00000 n";
    let places = (pdf.windows(entry.len()).enumerate())
        .filter(|(_, window)| window == entry)
        .map(|(at, _)| at);
    places
        .map(|at| {
            let mut damaged = pdf.to_vec();
            let digit = &mut damaged[at - 1];
            *digit = if *digit == b'0' { b'9' } else { *digit - 1 };
            damaged
        })
        .collect()
}

/// The threads of a window draw, read text and look for links at once.
#[test]
fn threads_share_a_pdf_without_a_difference() {
    let look = |engine: &HayroEngine, bytes: PdfBytes, scale: f32| {
        let document = engine.open(bytes).unwrap();
        (0..document.page_count())
            .map(|page| {
                let size = document.page_size(page).unwrap();
                let (width, height) = (size.width * scale, size.height * scale);
                let image = document.render_page(page, width as u32, height as u32);
                (
                    image.unwrap().pixels().to_vec(),
                    document.text(page).unwrap(),
                    document.links(page).unwrap(),
                )
            })
            .collect::<Vec<_>>()
    };
    let sound = ["links.pdf", "text.pdf"].map(fixture);
    let damaged = misplaced(&fixture("text.pdf"));
    assert!(damaged.len() > 3, "no table to damage");
    for (n, file) in sound.into_iter().chain(damaged).enumerate() {
        let engine = HayroEngine::default();
        let bytes = PdfBytes::from(file);
        std::thread::scope(|threads| {
            for thread in 0u8..6 {
                let (engine, bytes, look) = (&engine, bytes.clone(), &look);
                threads.spawn(move || {
                    let scale = 0.5 + 0.25 * f32::from(thread);
                    let alone = look(&HayroEngine::default(), bytes.clone(), scale);
                    let shared = look(engine, bytes, scale);
                    assert!(shared == alone, "file {n} at {scale}");
                });
            }
        });
    }
}
