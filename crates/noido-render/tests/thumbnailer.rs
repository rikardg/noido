use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use noido_core::Direction;
use noido_engine::{Document, EngineError, PdfBytes, PdfEngine, PixelRect, Rgba8Image, Size};
use noido_render::Thumbnailer;

/// A passing test never waits for it: it only stops a hang.
const HANG: Duration = Duration::from_secs(30);

/// Letter pages that log each render; with a gate, each render waits for a
/// token (or for the gate's sender to be dropped).
struct LogEngine {
    pages: usize,
    log: Arc<Mutex<Vec<usize>>>,
    gate: Option<Arc<Mutex<Receiver<()>>>>,
    fail_open: bool,
    /// A page whose render panics.
    panic_on: Option<usize>,
}

struct LogDocument {
    pages: usize,
    log: Arc<Mutex<Vec<usize>>>,
    gate: Option<Arc<Mutex<Receiver<()>>>>,
    panic_on: Option<usize>,
}

impl PdfEngine for LogEngine {
    fn open(&self, _bytes: PdfBytes) -> Result<Box<dyn Document>, EngineError> {
        if self.fail_open {
            return Err(EngineError::Open("broken".into()));
        }
        Ok(Box::new(LogDocument {
            pages: self.pages,
            log: self.log.clone(),
            gate: self.gate.clone(),
            panic_on: self.panic_on,
        }))
    }
}

impl Document for LogDocument {
    fn page_count(&self) -> usize {
        self.pages
    }
    fn page_size(&self, _page: usize) -> Result<Size, EngineError> {
        Ok(Size {
            width: 612.0,
            height: 792.0,
        })
    }
    fn render_tile(&self, page: usize, _: f32, _: PixelRect) -> Result<Rgba8Image, EngineError> {
        assert_ne!(self.panic_on, Some(page), "the page that cannot be drawn");
        self.log.lock().unwrap().push(page);
        if let Some(gate) = &self.gate {
            let _ = gate.lock().unwrap().recv();
        }
        Ok(Rgba8Image::from_premultiplied(1, 1, vec![255; 4]).unwrap())
    }
}

struct Setup {
    thumbnailer: Thumbnailer,
    log: Arc<Mutex<Vec<usize>>>,
    gate: Option<Sender<()>>,
}

fn start(pages: usize, gated: bool) -> Setup {
    start_with(pages, gated, PdfBytes::default())
}

/// [`start`], for a file on a network.
fn start_on_a_share(pages: usize, gated: bool) -> Setup {
    start_with(pages, gated, PdfBytes::breakable(Vec::new()).0)
}

fn start_with(pages: usize, gated: bool, bytes: PdfBytes) -> Setup {
    let log = Arc::new(Mutex::new(vec![]));
    let (gate_tx, gate_rx) = mpsc::channel();
    let engine = LogEngine {
        pages,
        log: log.clone(),
        gate: gated.then(|| Arc::new(Mutex::new(gate_rx))),
        fail_open: false,
        panic_on: None,
    };
    let thumbnailer = Thumbnailer::start(
        Arc::new(engine),
        bytes,
        noido_render::Transforms::default(),
        Box::new(|| {}),
    );
    Setup {
        thumbnailer,
        log,
        gate: gated.then_some(gate_tx),
    }
}

/// Waits until `count` renders were logged; returns the log.
fn wait_for(log: &Mutex<Vec<usize>>, count: usize) -> Vec<usize> {
    let deadline = Instant::now() + HANG;
    loop {
        let current = log.lock().unwrap().clone();
        if current.len() >= count {
            return current;
        }
        assert!(
            Instant::now() < deadline,
            "only {current:?} within {HANG:?}"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn renders_nearest_first_from_focus() {
    let s = start(20, false);
    s.thumbnailer.set_focus(10, Direction::Forward);
    let log = wait_for(&s.log, 20);
    assert_eq!(log[..4], [10, 11, 12, 9]);

    let deadline = Instant::now() + HANG;
    let mut received = vec![];
    while received.len() < 20 && Instant::now() < deadline {
        match s.thumbnailer.try_recv() {
            Some(thumbnail) => {
                assert!(thumbnail.result.is_ok());
                received.push(thumbnail.page);
            }
            None => std::thread::sleep(Duration::from_millis(2)),
        }
    }
    received.sort();
    assert!(
        Instant::now() < deadline,
        "only {} of 20 thumbnails within {HANG:?}",
        received.len()
    );
    assert_eq!(received, (0..20).collect::<Vec<_>>());
}

#[test]
fn new_focus_retargets() {
    let s = start(400, true);
    let gate = s.gate.as_ref().unwrap();
    s.thumbnailer.set_focus(0, Direction::Forward);
    wait_for(&s.log, 1);
    s.thumbnailer.set_focus(300, Direction::Forward);
    gate.send(()).unwrap();
    let log = wait_for(&s.log, 2);
    assert_eq!(log[..2], [0, 300]);
}

#[test]
fn delivered_pages_not_rendered_again() {
    let s = start(20, false);
    s.thumbnailer.set_focus(5, Direction::Forward);
    wait_for(&s.log, 20);
    s.thumbnailer.set_focus(6, Direction::Backward);
    std::thread::sleep(Duration::from_millis(100));
    let mut log = s.log.lock().unwrap().clone();
    assert_eq!(log.len(), 20);
    log.sort();
    log.dedup();
    assert_eq!(log.len(), 20);
}

#[test]
fn evicted_pages_render_again() {
    let s = start(400, false);
    s.thumbnailer.set_focus(0, Direction::Forward);
    wait_for(&s.log, 100);
    s.thumbnailer.set_focus(399, Direction::Forward);
    wait_for(&s.log, 200);
    s.thumbnailer.set_focus(0, Direction::Forward);
    let log = wait_for(&s.log, 300);
    assert_eq!(log.iter().filter(|&&page| page == 0).count(), 2);
}

#[test]
fn a_panicking_page_does_not_end_the_thumbnails() {
    // Page 1 cannot be drawn; the ones after it still arrive, so the sidebar
    // and the pages behind a slow render keep filling in.
    let engine = LogEngine {
        pages: 4,
        log: Arc::new(Mutex::new(vec![])),
        gate: None,
        fail_open: false,
        panic_on: Some(1),
    };
    let thumbnailer = Thumbnailer::start(
        Arc::new(engine),
        PdfBytes::default(),
        noido_render::Transforms::default(),
        Box::new(|| {}),
    );
    thumbnailer.set_focus(0, Direction::Forward);

    let deadline = Instant::now() + HANG;
    let mut received = Vec::new();
    while received.len() < 3 {
        match thumbnailer.try_recv() {
            Some(thumbnail) => received.push(thumbnail),
            None => {
                assert!(
                    Instant::now() < deadline,
                    "only {} thumbnails within {HANG:?}",
                    received.len()
                );
                std::thread::sleep(Duration::from_millis(2));
            }
        }
    }
    assert_eq!(received[1].page, 1);
    match &received[1].result {
        Err(EngineError::Render(message)) => {
            assert!(message.contains("the engine panicked"), "{message}")
        }
        Ok(_) => panic!("the panicking page was drawn"),
        Err(other) => panic!("{other}, not a panic"),
    }
    assert_eq!(received[2].page, 2);
    assert!(received[2].result.is_ok(), "page 2 failed");
}

#[test]
fn open_failure_stops_quietly() {
    let engine = LogEngine {
        pages: 3,
        log: Arc::new(Mutex::new(vec![])),
        gate: None,
        fail_open: true,
        panic_on: None,
    };
    let thumbnailer = Thumbnailer::start(
        Arc::new(engine),
        PdfBytes::default(),
        noido_render::Transforms::default(),
        Box::new(|| {}),
    );
    thumbnailer.set_focus(0, Direction::Forward);
    std::thread::sleep(Duration::from_millis(50));
    assert!(thumbnailer.try_recv().is_none());
}

#[test]
fn every_focus_evicts_even_when_read_together() {
    // The frontend drops textures for each focus it sends; a focus far away
    // read in the same drain as a later one must still make the thread forget
    // what it delivered, or those pages never get a thumbnail again.
    let mut s = start(1000, true);
    let gate = s.gate.take().unwrap();
    s.thumbnailer.set_focus(500, Direction::Forward);
    for _ in 0..49 {
        gate.send(()).unwrap();
    }
    wait_for(&s.log, 50);
    s.thumbnailer.set_focus(900, Direction::Forward);
    s.thumbnailer.set_focus(505, Direction::Backward);
    drop(gate);
    let log = wait_for(&s.log, 150);
    assert_eq!(log.iter().filter(|&&page| page == 499).count(), 2);
}

#[test]
fn thumbnails_have_no_light_edge() {
    // Letter 120 px wide is 155.29 px tall.
    let black = PdfBytes::from(
        std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/black.pdf"
        ))
        .unwrap(),
    );
    let thumbnailer = Thumbnailer::start(
        Arc::new(engine_hayro::HayroEngine::default()),
        black,
        noido_render::Transforms::default(),
        Box::new(|| {}),
    );
    thumbnailer.set_focus(0, Direction::Forward);
    let deadline = Instant::now() + HANG;
    let image = loop {
        if let Some(thumbnail) = thumbnailer.try_recv() {
            break thumbnail.result.unwrap();
        }
        assert!(Instant::now() < deadline, "no thumbnail within {HANG:?}");
        std::thread::sleep(Duration::from_millis(2));
    };
    assert_eq!((image.width(), image.height()), (120, 155));
    let bottom = image.height() - 1;
    assert!(
        image.pixel(60, bottom)[0] < 8,
        "{:?}",
        image.pixel(60, bottom)
    );
}

#[test]
fn thumbnail_refresh_renders_again_with_its_stamp() {
    use noido_core::{PageTransform, Rotation};
    let log = Arc::new(Mutex::new(vec![]));
    let engine = LogEngine {
        pages: 3,
        log: log.clone(),
        gate: None,
        fail_open: false,
        panic_on: None,
    };
    let transforms = noido_render::Transforms::default();
    let thumbnailer = Thumbnailer::start(
        Arc::new(engine),
        PdfBytes::default(),
        transforms.clone(),
        Box::new(|| {}),
    );
    thumbnailer.set_focus(0, Direction::Forward);
    wait_for(&log, 3);
    transforms.set(
        1,
        PageTransform {
            rotation: Rotation::R90,
            ..PageTransform::default()
        },
    );
    thumbnailer.refresh(1);
    let log = wait_for(&log, 4);
    assert_eq!(log[3], 1);
    let deadline = Instant::now() + HANG;
    let mut stamps = vec![];
    while stamps.len() < 4 && Instant::now() < deadline {
        if let Some(t) = thumbnailer.try_recv() {
            stamps.push((t.page, t.transform.rotation));
        }
    }
    assert!(
        Instant::now() < deadline,
        "only {} of 4 stamps within {HANG:?}",
        stamps.len()
    );
    assert_eq!(stamps.last(), Some(&(1, Rotation::R90)));
}

#[test]
fn only_the_pages_waited_for_until_they_are_there() {
    let s = start_on_a_share(10, false);
    s.thumbnailer.set_loading(vec![0, 7]);
    s.thumbnailer.set_focus(0, Direction::Forward);
    assert_eq!(wait_for(&s.log, 2), [0, 7]);
    s.thumbnailer.set_loading(vec![]);
    assert_eq!(wait_for(&s.log, 10)[..4], [0, 7, 1, 2]);
}

#[test]
fn a_page_waited_for_meanwhile_is_next() {
    let s = start_on_a_share(10, true);
    s.thumbnailer.set_focus(0, Direction::Forward);
    wait_for(&s.log, 1);
    s.thumbnailer.set_loading(vec![8]);
    drop(s.gate);
    assert_eq!(wait_for(&s.log, 2), [0, 8]);
    s.thumbnailer.set_loading(vec![]);
    assert_eq!(wait_for(&s.log, 10)[..3], [0, 8, 1]);
}

/// There is no line to share: a page slow to draw holds up no others.
#[test]
fn a_file_in_memory_waits_for_no_page() {
    let s = start(10, false);
    s.thumbnailer.set_loading(vec![0]);
    s.thumbnailer.set_focus(0, Direction::Forward);
    assert_eq!(wait_for(&s.log, 10)[..3], [0, 1, 2]);
}
