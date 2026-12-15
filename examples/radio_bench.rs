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
//!
//! `align-rules <sweep.csv>...` runs the evidence-rule study instead: it
//! replays each sweep under the shipped Align rule and the stricter
//! candidates, with the run gap fixed or following the read interval, and
//! prints counts only (no reading), so a local capture can be studied without
//! its values leaving the machine. No constant in `src/align.rs` moves.

use std::alloc::{GlobalAlloc, Layout, System};
use std::hint::black_box;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Instant;

use ratatui::{backend::TestBackend, Terminal};
use routwatch::align::{
    align_engine, same_cell, sweep_from_csv, AlignSample, Direction, ALIGN_MIN_COVER_MS,
    ALIGN_MIN_READS, ALIGN_WINDOW_SECS, HELD_GAP_MAX_MS, SINR_DEADBAND_DB,
};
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

/// One evidence rule: how many reads a window needs, how much time they must
/// span, and the longest silence a run may hold.
#[derive(Clone, Copy)]
struct Rule {
    min_reads: usize,
    min_cover_ms: u64,
    /// None: `HELD_GAP_MAX_MS`. Some(k): k read intervals, never under it.
    gap_intervals: Option<u64>,
}

const RULES: [Rule; 4] = [
    Rule {
        min_reads: ALIGN_MIN_READS,
        min_cover_ms: ALIGN_MIN_COVER_MS,
        gap_intervals: None,
    },
    Rule {
        min_reads: 3,
        min_cover_ms: 7500,
        gap_intervals: None,
    },
    Rule {
        min_reads: ALIGN_MIN_READS,
        min_cover_ms: ALIGN_MIN_COVER_MS,
        gap_intervals: Some(3),
    },
    Rule {
        min_reads: 3,
        min_cover_ms: 7500,
        gap_intervals: Some(3),
    },
];

impl Rule {
    /// The rule's name, from its own fields: reads/cover and the gap.
    fn name(&self) -> String {
        let gap = self
            .gap_intervals
            .map_or(format!("gap {HELD_GAP_MAX_MS}"), |k| format!("gap {k}x"));
        format!("{}/{} {gap}", self.min_reads, self.min_cover_ms)
    }
}

const W_MS: u64 = ALIGN_WINDOW_SECS * 1000;

/// What one rule reads at one instant: the direction, the hold time and
/// whether a peak exists, the three outputs the rule decides.
#[derive(Debug, PartialEq)]
struct RuleView {
    direction: Direction,
    held_ms: u64,
    peak: Option<f64>,
}

/// The Align engine's decision path with the rule as a parameter. Under the
/// shipped rule it must give what `align_engine` gives at every instant; the
/// study checks that before it prints anything.
fn rule_view(samples: &[AlignSample], now_ms: u64, rule: Rule, gap_ms: u64) -> RuleView {
    let mut start = 0;
    if let Some(first) = samples.first() {
        let mut known = *first;
        for (i, s) in samples.iter().enumerate().skip(1) {
            if !same_cell(&known, s) {
                start = i;
                known = *s;
            } else {
                known.pci = s.pci.or(known.pci);
                known.earfcn_dl = s.earfcn_dl.or(known.earfcn_dl);
                known.band = s.band.or(known.band);
            }
        }
    }
    let seg = &samples[start..];
    let window = |end: u64| -> Vec<&AlignSample> {
        seg.iter()
            .filter(|s| s.at_ms <= end && end - s.at_ms < W_MS)
            .collect()
    };
    let evidenced = |end: Option<u64>| -> Option<f64> {
        let w = window(end?);
        let cover = match (w.first(), w.last()) {
            (Some(a), Some(b)) => b.at_ms - a.at_ms,
            _ => 0,
        };
        (w.len() >= rule.min_reads && cover >= rule.min_cover_ms)
            .then(|| w.iter().fold(0.0, |sum, s| sum + s.sinr_db) / w.len() as f64)
    };
    let direction_at = |t: u64| match (evidenced(Some(t)), evidenced(t.checked_sub(W_MS))) {
        (Some(now), Some(was)) if now - was > SINR_DEADBAND_DB => Direction::Rising,
        (Some(now), Some(was)) if was - now > SINR_DEADBAND_DB => Direction::Falling,
        (Some(_), Some(_)) => Direction::Steady,
        _ => Direction::NotComparable,
    };
    let broken = |t: u64| {
        window(t)
            .windows(2)
            .any(|p| p[1].at_ms - p[0].at_ms > gap_ms)
    };
    let direction = direction_at(now_ms);
    let mut held_ms = 0;
    if direction != Direction::NotComparable {
        let mut oldest: Option<u64> = None;
        for s in seg.iter().rev() {
            if s.at_ms > now_ms || direction_at(s.at_ms) != direction {
                break;
            }
            if oldest.is_some_and(|newer| newer - s.at_ms > gap_ms) {
                break;
            }
            oldest = Some(s.at_ms);
        }
        held_ms = oldest.map_or(0, |at| now_ms - at);
    }
    let mut peak: Option<f64> = None;
    for s in seg {
        if let Some(avg) = evidenced(Some(s.at_ms)).filter(|_| !broken(s.at_ms)) {
            if peak.is_none_or(|best| avg > best) {
                peak = Some(avg);
            }
        }
    }
    RuleView {
        direction,
        held_ms,
        peak,
    }
}

/// The direction the designed signal itself takes at `t`: every read of the
/// sweep joined by straight lines, its value at `t` against its value one
/// window earlier, by the deadband. It reads points, not window means, so a
/// rule that averages over the window is late by what the averaging costs.
/// A sweep named `stationary` is steady by design.
fn truth_at(samples: &[AlignSample], t: u64, stationary: bool) -> Direction {
    if t < 2 * W_MS || samples.first().is_none_or(|s| s.at_ms > t - 2 * W_MS) {
        return Direction::NotComparable;
    }
    if stationary {
        return Direction::Steady;
    }
    let at = |x: u64| {
        let i = samples.partition_point(|s| s.at_ms <= x);
        match (samples.get(i.wrapping_sub(1)), samples.get(i)) {
            (Some(a), Some(b)) if b.at_ms > a.at_ms => {
                a.sinr_db
                    + (b.sinr_db - a.sinr_db) * (x - a.at_ms) as f64 / (b.at_ms - a.at_ms) as f64
            }
            (Some(a), _) => a.sinr_db,
            (None, Some(b)) => b.sinr_db,
            (None, None) => 0.0,
        }
    };
    let (now, was) = (at(t), at(t - W_MS));
    if now - was > SINR_DEADBAND_DB {
        Direction::Rising
    } else if was - now > SINR_DEADBAND_DB {
        Direction::Falling
    } else {
        Direction::Steady
    }
}

fn align_rule_study(paths: &[String]) {
    println!("# align-rules: window {ALIGN_WINDOW_SECS} s, deadband {SINR_DEADBAND_DB} dB, shipped gap {HELD_GAP_MAX_MS} ms");
    println!("# truth = every read of the sweep joined by straight lines, its value now against one window earlier, by the deadband");
    println!("# compared = reads with a direction; false = a direction the design does not have; moves = designed moves; late = worst delay to the first correct direction of a move; flips = changes between directions; held = reads with a hold time; peak = reads with a stable peak");
    for path in paths {
        let text = std::fs::read_to_string(path).expect("read the sweep");
        let mut all = sweep_from_csv(&text).expect("parse the sweep");
        all.sort_by_key(|s| s.at_ms);
        let stationary = path.contains("stationary");
        let mut intervals: Vec<u64> = all.windows(2).map(|p| p[1].at_ms - p[0].at_ms).collect();
        intervals.sort_unstable();
        let base = intervals.get(intervals.len() / 2).copied().unwrap_or(1000);
        for thin in [1usize, 2, 3] {
            let samples: Vec<AlignSample> = all.iter().step_by(thin).copied().collect();
            let interval = base * thin as u64;
            // The shipped rule, replicated, must read what the engine reads.
            for s in &samples {
                let prefix: Vec<AlignSample> = samples
                    .iter()
                    .filter(|x| x.at_ms <= s.at_ms)
                    .copied()
                    .collect();
                let engine = align_engine(&prefix, s.at_ms);
                let replica = rule_view(&prefix, s.at_ms, RULES[0], HELD_GAP_MAX_MS);
                let peak = engine.peak.map(|p| p.sinr_db);
                assert_eq!(
                    (engine.direction, engine.held_ms, peak),
                    (replica.direction, replica.held_ms, replica.peak),
                    "the replica left the engine at {} in {path}",
                    s.at_ms
                );
            }
            println!(
                "{path} reads {} interval {interval} ms truth {}",
                samples.len(),
                if stationary { "steady" } else { "designed" }
            );
            for rule in RULES {
                let gap_ms = rule
                    .gap_intervals
                    .map_or(HELD_GAP_MAX_MS, |k| (k * interval).max(HELD_GAP_MAX_MS));
                let (mut false_dirs, mut compared, mut held, mut peaks, mut flips) =
                    (0, 0, 0, 0, 0);
                let mut last: Option<Direction> = None;
                let mut episode: Option<(Direction, u64, bool)> = None;
                let mut late: Option<u64> = Some(0);
                let mut moves = 0;
                for s in &samples {
                    let prefix: Vec<AlignSample> = samples
                        .iter()
                        .filter(|x| x.at_ms <= s.at_ms)
                        .copied()
                        .collect();
                    let v = rule_view(&prefix, s.at_ms, rule, gap_ms);
                    let truth = truth_at(&all, s.at_ms, stationary);
                    let moving = matches!(v.direction, Direction::Rising | Direction::Falling);
                    if v.direction != Direction::NotComparable {
                        compared += 1;
                        if last.is_some_and(|l| l != v.direction) {
                            flips += 1;
                        }
                        last = Some(v.direction);
                    }
                    if moving && truth != Direction::NotComparable && v.direction != truth {
                        false_dirs += 1;
                    }
                    held += usize::from(v.held_ms > 0);
                    peaks += usize::from(v.peak.is_some());
                    if matches!(truth, Direction::Rising | Direction::Falling) {
                        if episode.is_none_or(|(d, _, _)| d != truth) {
                            if let Some((_, _, false)) = episode {
                                late = None;
                            }
                            episode = Some((truth, s.at_ms, false));
                            moves += 1;
                        }
                        if let Some((d, began, found)) = episode.as_mut() {
                            if !*found && v.direction == *d {
                                *found = true;
                                late = late.map(|l| l.max(s.at_ms - *began));
                            }
                        }
                    } else if let Some((_, _, false)) = episode.take() {
                        late = None;
                    }
                }
                if let Some((_, _, false)) = episode {
                    late = None;
                }
                let late = if stationary || moves == 0 {
                    "-".to_string()
                } else {
                    late.map_or("never".into(), |l| format!("{l} ms"))
                };
                println!(
                    "  {:<16} gap {gap_ms:>5} ms  compared {compared:>3}/{}  false {false_dirs:>3}  moves {moves}  late {late:>8}  flips {flips:>3}  held {held:>3}  peak {peaks:>3}",
                    rule.name(),
                    samples.len()
                );
            }
        }
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let mut fixture = String::from("fixtures/sample-snapshot.json");
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--fixture" => fixture = args.next().expect("--fixture needs a path"),
            "align-rules" => {
                let mut paths: Vec<String> = args.by_ref().collect();
                if paths.is_empty() {
                    paths = ["align-sweep", "stationary", "align-gap"]
                        .map(|f| format!("fixtures/{f}.csv"))
                        .to_vec();
                }
                align_rule_study(&paths);
                return;
            }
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
