use std::sync::Arc;
use std::sync::mpsc;
use std::time::Duration;

use engine_hayro::HayroEngine;
use noido_engine::{Document, EngineError, PdfBytes, PdfEngine, Properties};
use noido_render::read_properties;

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures");

#[test]
fn properties_arrive_and_wake_the_app() {
    let bytes = PdfBytes::from(std::fs::read(format!("{FIXTURES}/properties.pdf")).unwrap());
    let (wake, woken) = mpsc::channel();
    let reply = read_properties(
        Arc::new(HayroEngine::default()),
        bytes,
        Box::new(move || {
            let _ = wake.send(());
        }),
    );
    let properties = reply.recv_timeout(Duration::from_secs(30)).unwrap();
    assert_eq!(properties.title.as_deref(), Some("Info Title"));
    assert_eq!(properties.fonts.len(), 4);
    woken
        .recv_timeout(Duration::from_secs(30))
        .expect("the reply did not wake the app");
}

#[test]
fn a_document_that_does_not_open_has_no_properties() {
    let reply = read_properties(
        Arc::new(HayroEngine::default()),
        PdfBytes::from(b"not a pdf".to_vec()),
        Box::new(|| {}),
    );
    assert_eq!(
        reply.recv_timeout(Duration::from_secs(30)).unwrap(),
        Properties::default()
    );
}

/// An engine that panics as it opens a document.
struct Panics;

impl PdfEngine for Panics {
    fn open(&self, _bytes: PdfBytes) -> Result<Box<dyn Document>, EngineError> {
        panic!("the engine fell over");
    }
}

#[test]
fn a_thread_that_panics_hangs_up_and_wakes_the_app() {
    let (wake, woken) = mpsc::channel();
    let reply = read_properties(
        Arc::new(Panics),
        PdfBytes::from(b"%PDF".to_vec()),
        Box::new(move || {
            let _ = wake.send(());
        }),
    );
    woken
        .recv_timeout(Duration::from_secs(30))
        .expect("the panic did not wake the app");
    // Woken, the app looks once: the hang-up must be there already.
    assert_eq!(reply.try_recv(), Err(mpsc::TryRecvError::Disconnected));
}

#[test]
fn a_broken_file_has_nothing_to_say() {
    let bytes = std::fs::read(format!("{FIXTURES}/properties.pdf")).unwrap();
    let (bytes, breaker) = PdfBytes::breakable(bytes);
    breaker.break_now();
    let reply = read_properties(Arc::new(HayroEngine::default()), bytes, Box::new(|| {}));
    assert_eq!(
        reply.recv_timeout(Duration::from_secs(30)),
        Err(mpsc::RecvTimeoutError::Disconnected)
    );
}
