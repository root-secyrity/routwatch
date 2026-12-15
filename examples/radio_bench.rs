//! Radio benchmark: the cost of one radio read and of one frame of each radio
//! tab, measured offline.
//!
//! No router, no network, no new dependency. The input is a snapshot fixture
//! replayed as a deterministic series of frames one second apart, so two runs
//! on two trees see the same data in the same order. Build it in release:
//!
//! ```sh
//! cargo run --locked --release --example radio_bench -- --fixture fixtures/sample-snapshot.json
//! ```
//!
//! Every timed row prints p50 and p95 in microseconds, then the allocations
//! and the bytes allocated per iteration, counted by a wrapping allocator.
//! The last rows print the process RSS and its high-water mark as Linux
//! reports them in `/proc/self/status`.

use std::alloc::{GlobalAlloc, Layout, System};
use std::hint::black_box;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Instant;

use ratatui::{backend::TestBackend, Terminal};
use routwatch::align::{align_engine, sweep_from_csv};
use routwatch::app::{App, Tab, View};
use routwatch::model::Snapshot;
use routwatch::theme::{GraphStyle, Theme};
use routwatch::ui;

struct Counting;

static ALLOCS: AtomicU64 = AtomicU64::new(0);
static BYTES: AtomicU64 = AtomicU64::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Relaxed);
        BYTES.fetch_add(layout.size() as u64, Relaxed);
        // SAFETY: the layout is passed through unchanged.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: the pointer came from `System.alloc` with this layout.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ALLOCS.fetch_add(1, Relaxed);
        BYTES.fetch_add(new_size as u64, Relaxed);
        // SAFETY: the pointer and layout came from this allocator.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

/// Iterations thrown away before timing, so caches and lazy buffers settle.
const WARMUP: usize = 8;
/// Timed iterations per row.
const ITERS: usize = 100;
/// Radio reads replayed before any frame is drawn: the Signal history ring
/// holds this many, so every chart is full.
const READS: u64 = 480;
/// The five terminal sizes the radio tabs are checked at.
const SIZES: [(u16, u16); 5] = [(80, 24), (100, 30), (120, 40), (160, 45), (200, 55)];

struct Row {
    p50_us: f64,
    p95_us: f64,
    allocs: f64,
    bytes: f64,
}

/// Times `f` and counts what it allocates, per call.
fn measure(mut f: impl FnMut()) -> Row {
    for _ in 0..WARMUP {
        f();
    }
    let mut times = Vec::with_capacity(ITERS);
    let mut spent_allocs = 0;
    let mut spent_bytes = 0;
    for _ in 0..ITERS {
        let (a, b) = (ALLOCS.load(Relaxed), BYTES.load(Relaxed));
        let t = Instant::now();
        f();
        times.push(t.elapsed().as_nanos());
        spent_allocs += ALLOCS.load(Relaxed) - a;
        spent_bytes += BYTES.load(Relaxed) - b;
    }
    times.sort_unstable();
    Row {
        p50_us: times[ITERS / 2 - 1] as f64 / 1000.0,
        p95_us: times[ITERS * 95 / 100 - 1] as f64 / 1000.0,
        allocs: spent_allocs as f64 / ITERS as f64,
        bytes: spent_bytes as f64 / ITERS as f64,
    }
}

fn print(label: &str, row: &Row) {
    println!(
        "{label:<18} p50_us {:>10.2} p95_us {:>10.2} allocs {:>9.1} bytes {:>11.1}",
        row.p50_us, row.p95_us, row.allocs, row.bytes
    );
}

/// The `i`th replayed read: the fixture with SINR, RSRP and RSRQ moved along
/// a fixed pattern, so the averages, the peak and the charts all have shape.
fn read(base: &Snapshot, i: u64) -> Snapshot {
    let mut snap = base.clone();
    let wave = (i % 40) as f32;
    let tri = if wave < 20.0 { wave } else { 40.0 - wave };
    snap.signal.sinr_db = Some(tri * 0.9 - 2.0);
    snap.signal.rsrp_dbm = Some(-112.0 + tri);
    snap.signal.rsrq_db = Some(-16.0 + tri * 0.4);
    snap
}

fn app() -> App {
    let mut app = App::new(
        Theme::get("terminal"),
        GraphStyle::Braille,
        View::Full,
        0,
        1000,
    );
    app.net.preview = true;
    app
}

/// An app that has replayed `READS` reads one second apart.
fn replayed(base: &Snapshot) -> App {
    let mut app = app();
    for i in 0..READS {
        app.net.replay_frame(1_700_000_000 + i, None);
        app.on_snapshot(read(base, i), 0);
    }
    app
}

fn rss() -> (u64, u64) {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let field = |name: &str| {
        status
            .lines()
            .find_map(|l| l.strip_prefix(name))
            .and_then(|v| v.split_whitespace().next()?.parse().ok())
            .unwrap_or(0)
    };
    (field("VmRSS:"), field("VmHWM:"))
}

fn main() {
    let mut args = std::env::args().skip(1);
    let mut fixture = String::from("fixtures/sample-snapshot.json");
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--fixture" => fixture = args.next().expect("--fixture needs a path"),
            other => panic!("unknown argument {other:?}"),
        }
    }
    let text = std::fs::read_to_string(&fixture).expect("read the fixture");
    let base: Snapshot = serde_json::from_str(&text).expect("parse the fixture");

    println!(
        "# radio_bench {} fixture {fixture}",
        env!("CARGO_PKG_VERSION")
    );
    println!("# warmup {WARMUP} iters {ITERS} reads {READS}");

    // One radio read: the replay clock moves, the snapshot lands, and the
    // Align view is asked for, as the tab does after every read.
    let mut warm = replayed(&base);
    let mut i = READS;
    print(
        "sample",
        &measure(|| {
            warm.net.replay_frame(1_700_000_000 + i, None);
            warm.on_snapshot(read(&base, i), 0);
            black_box(warm.align_view());
            i += 1;
        }),
    );

    // The Align engine alone, over a ring of each length.
    for n in [30u64, 120, 480] {
        let csv: String = (0..n)
            .map(|k| format!("{},{},1\n", k * 1000, (k % 20) as f64 * 0.5))
            .collect();
        let samples = sweep_from_csv(&csv).expect("synthetic sweep");
        let now = (n - 1) * 1000;
        print(
            &format!("engine{n}"),
            &measure(|| {
                black_box(align_engine(black_box(&samples), now));
            }),
        );
    }

    // One frame of each radio tab at each size, over the same replayed state.
    for tab in [Tab::Align, Tab::Signal, Tab::Bands] {
        let mut app = replayed(&base);
        app.tab = tab;
        let name = format!("{tab:?}").to_lowercase();
        for (w, h) in SIZES {
            let mut term = Terminal::new(TestBackend::new(w, h)).expect("test backend");
            let row = measure(|| {
                term.draw(|f| ui::draw(f, &app)).expect("draw");
            });
            print(&format!("{name} {w}x{h}"), &row);
        }
    }

    let (rss, hwm) = rss();
    println!("rss_kib {rss}");
    println!("hwm_kib {hwm}");
}
