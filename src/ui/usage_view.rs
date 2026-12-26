//! The Traffic tab: the router's rates, its four byte counters and the local
//! ledger, each in its own panel. The panels are sized by
//! [`adapt::fit_panels`], so a taller or wider terminal buys chart rows and
//! ledger days instead of blank space, and a small one keeps the rates and
//! the counters.
//!
//! Every figure names where it came from: the router's session, month and
//! lifetime counters are four different numbers, and the ledger only knows
//! the days routwatch was running. A day nobody watched is printed as
//! unwatched, never as zero.

use crate::app::{App, HISTORY};
use crate::model::Snapshot;
use crate::theme::Theme;
use crate::ui::adapt::{self, PanelSpec};
use crate::ui::tabs::{collecting, panel, truncate, wrap_words};
use crate::ui::widgets::{bps, bytes, dur, pad, rate_tick, width_of};
use crate::usage::{self, Usage};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Padding, Paragraph};
use ratatui::Frame;
use std::collections::VecDeque;

/// Watched time the tab needs before it prints a daily pace. A shorter window
/// lets one busy evening set the month's rate; the CLI `budget` report keeps
/// its own, shorter rule (`usage::MIN_RATE_SECS`).
pub(crate) const MIN_FORECAST_SECS: u64 = 3 * 86_400;

/// Columns at which the tab splits into two columns of panels.
const TWO_COL_W: u16 = 140;
/// Columns at which the ledger sits beside the counters in one column.
const LEDGER_BESIDE_W: u16 = 105;

/// The rate windows the RATE panel tries, in seconds, with their labels.
const WINDOWS: [(u64, &str); 3] = [(60, "60 s"), (300, "5 min"), (900, "15 min")];

/// Eight fill levels of one cell, lowest first.
const RAMP: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

/// The statistics of one rate window, in bytes per second.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct WindowStats {
    /// The newest read of the window; `None` when that read carried no rate.
    pub now: Option<f64>,
    pub avg: f64,
    pub p50: f64,
    pub p95: f64,
    pub peak: f64,
    /// Finite samples the figures were computed from.
    pub reads: usize,
}

/// Current, mean, nearest-rank P50 and P95, and peak of a window of rate
/// samples. `None` when the window holds no finite sample.
pub(crate) fn traffic_window_stats(samples: &[f64]) -> Option<WindowStats> {
    let mut sorted: Vec<f64> = samples.iter().copied().filter(|v| v.is_finite()).collect();
    if sorted.is_empty() {
        return None;
    }
    let now = samples.last().copied().filter(|v| v.is_finite());
    let avg = sorted.iter().sum::<f64>() / sorted.len() as f64;
    sorted.sort_by(|a, b| a.total_cmp(b));
    let rank = |p| crate::network::stats::nearest_rank_sorted(&sorted, p).unwrap_or(0.0);
    Some(WindowStats {
        now,
        avg,
        p50: rank(50),
        p95: rank(95),
        peak: *sorted.last().unwrap_or(&0.0),
        reads: sorted.len(),
    })
}

/// The panel rectangles of one frame; `None` is a panel the frame had no room
/// for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct TrafficAreas {
    pub head: Option<Rect>,
    pub rate: Option<Rect>,
    pub chart: Option<Rect>,
    pub counters: Option<Rect>,
    pub ledger: Option<Rect>,
    pub gaps: Option<Rect>,
    pub bars: Option<Rect>,
    pub cycle: Option<Rect>,
}

/// What the content of each panel asks for, so the layout is a pure function
/// of the area and these counts.
#[derive(Clone, Copy)]
pub(crate) struct TrafficNeeds<'a> {
    pub rate_rows: u16,
    pub ledger_rows: u16,
    pub gap_rows: u16,
    /// Rows the counters panel wants at a panel width, borders included: a
    /// source that does not fit its column takes a row of its own.
    pub counters: &'a dyn Fn(u16) -> u16,
    /// Lines of the cycle panel inside its border: an over-budget row and a
    /// baseline row join the five it always holds.
    pub cycle_rows: u16,
}

/// The Traffic C tree: two columns from [`TWO_COL_W`], the ledger beside the
/// counters from [`LEDGER_BESIDE_W`], one stacked column below that.
pub(crate) fn traffic_layout(area: Rect, n: TrafficNeeds<'_>) -> TrafficAreas {
    let mut out = TrafficAreas::default();
    let head_h = area.height.min(2);
    out.head = (head_h > 0).then_some(Rect {
        height: head_h,
        ..area
    });
    let body = Rect {
        y: area.y + head_h,
        height: area.height - head_h,
        ..area
    };
    if body.height == 0 {
        return out;
    }
    let rate = PanelSpec::content(5, n.rate_rows + 2, 0);
    let counters = |w: u16| PanelSpec::content(8, (n.counters)(w), 1);
    let chart = PanelSpec {
        min: 6,
        pref: 12,
        max: None,
        grow: 3,
        prio: 3,
        optional: true,
    };
    let ledger = PanelSpec::content(5, n.ledger_rows + 2, 2).optional();
    let gaps = PanelSpec::content(3, n.gap_rows + 2, 2).optional();
    let bars = PanelSpec {
        min: 6,
        pref: 10,
        max: Some(18),
        grow: 1,
        prio: 4,
        optional: true,
    };
    let cycle = PanelSpec::content(6, n.cycle_rows + 2, 5).optional();

    // Built only on the paths that stack: `counters` formats its rows.
    let one_col = || {
        [
            rate,
            counters(body.width),
            gaps,
            // Below the counters the gap list comes before the day ledger, and
            // the ledger's figures before the chart.
            PanelSpec { prio: 3, ..ledger },
            PanelSpec { prio: 4, ..chart },
            bars,
            cycle,
        ]
    };

    if body.width >= TWO_COL_W {
        // The left column asks no more than its minimum before the right
        // column has its own: the chart takes what is spare by its weight.
        let left = PanelSpec {
            min: 80,
            pref: 80,
            max: None,
            grow: 1,
            prio: 0,
            optional: false,
        };
        let right = PanelSpec {
            min: 56,
            pref: 64,
            max: Some(96),
            grow: 1,
            prio: 1,
            optional: true,
        };
        let c = adapt::cols(body, &[left, right], 1);
        if let Some(l) = c[0] {
            let r = adapt::rows(l, &[rate, chart, counters(l.width)], 0);
            (out.rate, out.chart, out.counters) = (r[0], r[1], r[2]);
        }
        if let Some(rc) = c[1] {
            let r = adapt::rows(rc, &[ledger, gaps, bars.grow(2).up_to(None), cycle], 0);
            (out.ledger, out.gaps, out.bars, out.cycle) = (r[0], r[1], r[2], r[3]);
        }
        return out;
    }

    if body.width >= LEDGER_BESIDE_W {
        let split = [
            PanelSpec {
                min: 46,
                pref: 60,
                max: Some(80),
                grow: 1,
                prio: 0,
                optional: false,
            },
            PanelSpec {
                min: 44,
                pref: 54,
                max: None,
                grow: 1,
                prio: 1,
                optional: true,
            },
        ];
        // Widths first: the row is as tall as the taller of its two panels
        // at the width each one gets.
        let counters_w = adapt::fit_panels(body.width, &split, 1).sizes[0].unwrap_or(body.width);
        let counters_need = (n.counters)(counters_w);
        let low_need = (n.ledger_rows + 2).max(counters_need);
        let low = PanelSpec::content(counters_need, low_need, 1);
        // The counters never cut a source here (the one column has room for
        // it); the ledger's rows compete with the gap list on equal terms, and
        // the chart and the day bars share a rank, as they do in one column.
        let r = adapt::rows(
            body,
            &[
                rate,
                low,
                PanelSpec { prio: 1, ..gaps },
                PanelSpec { prio: 4, ..chart },
                bars,
                cycle,
            ],
            0,
        );
        let mut beside = out;
        beside.rate = r[0];
        (beside.gaps, beside.chart, beside.bars, beside.cycle) = (r[2], r[3], r[4], r[5]);
        if let Some(low) = r[1] {
            let c = adapt::cols(low, &split, 1);
            beside.counters = c[0];
            beside.ledger = c[1];
        }
        // The pair sits side by side only where that costs nothing the one
        // column would draw: every panel of the column is there, and no
        // source is cut to fit the narrower counters.
        let stacked = stacked_layout(out, body, &one_col());
        let whole = beside.counters.is_some_and(|c| c.height >= counters_need);
        if whole && beside.covers(&stacked) {
            return beside;
        }
        return stacked;
    }

    stacked_layout(out, body, &one_col())
}

impl TrafficAreas {
    /// Every panel `other` draws is drawn here too.
    fn covers(&self, other: &TrafficAreas) -> bool {
        let pairs = [
            (self.rate, other.rate),
            (self.chart, other.chart),
            (self.counters, other.counters),
            (self.ledger, other.ledger),
            (self.gaps, other.gaps),
            (self.bars, other.bars),
            (self.cycle, other.cycle),
        ];
        pairs.iter().all(|(a, b)| a.is_some() || b.is_none())
    }
}

/// The one-column Traffic tree: rate, counters, gaps, ledger, chart, day
/// bars, cycle.
fn stacked_layout(mut out: TrafficAreas, body: Rect, specs: &[PanelSpec; 7]) -> TrafficAreas {
    let r = adapt::rows(body, specs, 0);
    (out.rate, out.counters, out.gaps, out.ledger) = (r[0], r[1], r[2], r[3]);
    (out.chart, out.bars, out.cycle) = (r[4], r[5], r[6]);
    out
}

pub fn traffic(f: &mut Frame, area: Rect, app: &App) {
    let t = &app.theme;
    let Some(s) = &app.snap else {
        collecting(f, area, "TRAFFIC", t);
        return;
    };
    let today = usage::local_day(s.generated_at).num;
    let days = ledger_days(&app.usage, today, Some(LEDGER_PANEL_DAYS));
    let gaps = gap_lines(&app.usage);
    let cadence = app.radio_cadence_ms().max(1);
    let budget = Budget::new(app, s);
    let counters = |w: u16| {
        counter_lines(app, s, &budget, w.saturating_sub(4) as usize, usize::MAX).len() as u16 + 2
    };
    let needs = TrafficNeeds {
        rate_rows: rate_rows(cadence),
        // Header, the days and the cycle row.
        ledger_rows: days.len() as u16 + 2,
        gap_rows: gaps.len() as u16,
        counters: &counters,
        cycle_rows: 5 + u16::from(budget.over_by().is_some()) + u16::from(budget.cycle.is_some()),
    };
    let a = traffic_layout(area, needs);
    if let Some(r) = a.head {
        head(f, r, app, s, &budget);
    }
    if let Some(r) = a.rate {
        rate_panel(f, r, app, cadence);
    }
    if let Some(r) = a.counters {
        counters_panel(f, r, app, s, &budget);
    }
    if let Some(r) = a.ledger {
        ledger_panel(f, r, app, &days, s);
    }
    if let Some(r) = a.gaps {
        let lines = gaps
            .iter()
            .map(|g| Line::from(Span::styled(g.clone(), Style::default().fg(t.fg))))
            .collect::<Vec<_>>();
        f.render_widget(
            Paragraph::new(lines)
                .block(boxed("GAPS · kept by the ledger · never filled".into(), t)),
            r,
        );
    }
    if let Some(r) = a.chart {
        chart_panel(f, r, app, cadence);
    }
    if let Some(r) = a.bars {
        bars_panel(f, r, app, &days);
    }
    if let Some(r) = a.cycle {
        cycle_panel(f, r, app, &budget, today);
    }
}

/// A panel with a one-cell margin inside its border, so a row never touches
/// the frame.
pub(crate) fn boxed(title: String, t: &Theme) -> Block<'static> {
    panel(title, t).padding(Padding::horizontal(1))
}

/// A ring of `vals` on a window of `width` cells that stands for `need`
/// samples, newest on the right. The record covers its share of the window at
/// the right edge and the older cells stay empty; inside that share a cell
/// keeps the largest sample of its bucket, and a sample is never repeated to
/// fill a cell the record does not reach.
/// A missing read (`None`) keeps its place on the time axis and draws
/// nothing; a cell that holds only missing reads stays blank.
pub(crate) fn window_cells(vals: &[Option<u64>], need: usize, width: usize) -> Vec<Option<u64>> {
    if width == 0 {
        return Vec::new();
    }
    let used = (width * vals.len())
        .div_ceil(need.max(1))
        .clamp(usize::from(!vals.is_empty()), width);
    let mut out = vec![None; width - used];
    out.extend(place_reads(vals, used));
    out
}

/// [`crate::ui::chart::place_samples`] for reads that may be missing: a short
/// record leaves the older cells empty, a longer one keeps the largest read of
/// each bucket, and a bucket of missing reads only is empty.
fn place_reads(vals: &[Option<u64>], cells: usize) -> Vec<Option<u64>> {
    if cells == 0 {
        return Vec::new();
    }
    if vals.len() <= cells {
        let mut out = vec![None; cells - vals.len()];
        out.extend_from_slice(vals);
        return out;
    }
    let mut out = vec![None; cells];
    for (i, v) in vals.iter().enumerate() {
        let slot = (i * cells / vals.len()).min(cells - 1);
        if let Some(v) = *v {
            out[slot] = Some(out[slot].map_or(v, |c: u64| c.max(v)));
        }
    }
    out
}

/// A rate sample in whole bytes per second for a plot cell: `None` for a
/// missing read (NaN) or any other non-finite value, 0 for a measured zero,
/// and at least 1 for a positive rate under one byte per second.
pub(crate) fn rate_cell(v: f64) -> Option<u64> {
    if !v.is_finite() {
        None
    } else if v > 0.0 {
        Some((v as u64).max(1))
    } else {
        Some(0)
    }
}

/// The cells of a `width`-cell plot over the last `window_ms`, each read placed
/// by its acquisition stamp and each cell the peak of the reads it holds, so a
/// pause or a failed read stays a blank run instead of being squeezed out.
/// `None` when the ring carries no stamp per value; the caller falls back to
/// [`window_cells`] and its sample-count domain.
pub(crate) fn stamped_cells(
    vals: &[Option<u64>],
    stamps: &VecDeque<u64>,
    window_ms: u64,
    width: usize,
) -> Option<Vec<Option<u64>>> {
    let newest = *stamps.back()?;
    if stamps.len() != vals.len() || width == 0 || window_ms == 0 {
        return None;
    }
    let mut out = vec![None; width];
    for (&v, &at) in vals.iter().zip(stamps) {
        let age = newest.saturating_sub(at);
        let Some(v) = v else {
            continue;
        };
        if age >= window_ms {
            continue;
        }
        let slot = crate::ui::chart::slot_of(window_ms - age - 1, window_ms, width);
        out[slot] = Some(out[slot].map_or(v, |c: u64| c.max(v)));
    }
    Some(out)
}

/// The budget figures every panel shares, computed once per frame.
struct Budget {
    /// Bytes counted since the baseline; `None` while the month counter the
    /// ledger runs on has not been read.
    used: Option<u64>,
    /// The router month counter for the whole cycle when the baseline was
    /// taken mid-cycle (`usage::cycle_beyond_baseline`). It is the figure
    /// compared with the budget whenever it exists: a fresh baseline must not
    /// make a spent month read as 0%.
    cycle: Option<u64>,
    limit: u64,
    proj: usage::Projection,
}

impl Budget {
    fn new(app: &App, s: &Snapshot) -> Self {
        let limit = (app.budget_gb.max(0.0) * 1024.0 * 1024.0 * 1024.0) as u64;
        let known = !app.quota_unknown(s);
        let used = known.then(|| usage::used(&s.traffic, s.quota.as_ref(), &app.usage));
        let cycle = known
            .then(|| usage::cycle_beyond_baseline(&app.usage, s.quota.as_ref()))
            .flatten();
        // The pace divides the bytes since the baseline by the seconds from it
        // to the read of those bytes (a held month counter keeps its own read
        // time); the verdict and what is left come from `usage::BudgetVerdict`,
        // the same figure `routwatch budget` and the log judge.
        let counted = usage::counted_at(s.quota.as_ref(), s.generated_at);
        let mut proj = usage::projection(&app.usage, counted, used.unwrap_or(0), limit);
        if let Some(v) = used.map(|u| usage::BudgetVerdict::new(u, cycle, limit)) {
            proj.over = v.over();
            proj.days_left = v.days_left(proj.per_day);
        }
        // A ledger with no baseline yet has no window: the epoch is not one.
        if app.usage.reset_at == 0 {
            proj.window_secs = 0;
            proj.watched_secs = 0;
            proj.coverage = usage::Coverage::Poor;
            proj.per_day = None;
            proj.days_left = None;
        }
        Self {
            used,
            cycle,
            limit,
            proj,
        }
    }

    /// The daily pace, once enough of the window was watched to print one.
    fn pace(&self) -> Option<u64> {
        self.proj
            .per_day
            .filter(|_| self.used.is_some() && self.proj.watched_secs >= MIN_FORECAST_SECS)
    }

    fn verdict(&self) -> Option<usage::BudgetVerdict> {
        self.used
            .map(|u| usage::BudgetVerdict::new(u, self.cycle, self.limit))
    }

    /// The figure compared with the budget.
    fn counted(&self) -> Option<u64> {
        self.verdict().map(|v| v.counted)
    }

    fn fraction(&self) -> Option<f64> {
        self.verdict()?.fraction()
    }

    /// Bytes beyond the budget, uncapped by the bar.
    fn over_by(&self) -> Option<u64> {
        self.verdict().map(|v| v.over_by()).filter(|o| *o > 0)
    }
}

/// What the budget figure counts, in the words every surface prints.
fn budget_source(app: &App, s: &Snapshot, b: &Budget) -> &'static str {
    if b.cycle.is_some() {
        "router month, whole cycle"
    } else if s.quota.is_some() || app.usage.source == 1 {
        "router month since the baseline"
    } else {
        "router total since the baseline"
    }
}

fn budget_colour(t: &Theme, frac: f64) -> Color {
    if frac > 0.8 {
        t.danger
    } else if frac > 0.5 {
        t.warn
    } else {
        t.ok
    }
}

/// Two rows: the live rates and the budget in one line, the resolver in the
/// next. The resolver row is the Traffic tab's door to tab 8 and keeps its
/// text and its `d` and `D` keys.
fn head(f: &mut Frame, area: Rect, app: &App, s: &Snapshot, b: &Budget) {
    let t = &app.theme;
    let dim = Style::default().fg(t.dim);
    let val = Style::default().fg(t.value);
    let tr = &s.traffic;
    let budget = match (b.counted(), b.fraction()) {
        (Some(used), Some(frac)) => {
            let over = b
                .over_by()
                .map(|o| format!(" +{} over", bytes(o)))
                .unwrap_or_default();
            // The cycle figure is named so a 0 B baseline beside it cannot
            // pass for the month.
            let what = if b.cycle.is_some() { "month " } else { "" };
            Span::styled(
                format!(
                    "{what}{}/{:.0} GiB {:.0}%{over}",
                    bytes(used),
                    app.budget_gb,
                    usage::floor_percent(frac, 0)
                ),
                Style::default().fg(budget_colour(t, frac)),
            )
        }
        (Some(used), None) => Span::styled(format!("{} · no budget set", bytes(used)), val),
        (None, _) => Span::styled(
            "unknown until the month counter reads",
            Style::default().fg(t.warn),
        ),
    };
    let watched = if b.proj.window_secs == 0 {
        "no window yet".to_string()
    } else {
        format!(
            "{}/{}",
            usage::span(b.proj.watched_secs),
            usage::span(b.proj.window_secs)
        )
    };
    // Pieces in reading order with the order they leave a narrow line in:
    // the rates and the budget stay, the session goes first.
    let pieces: [(u8, Vec<Span>); 5] = [
        (
            0,
            vec![
                Span::styled(
                    format!(
                        "↓{}",
                        crate::ui::widgets::rate_text(tr.dl_rate_bytes, tr.dl_rate_missing)
                    ),
                    Style::default().fg(t.ok).add_modifier(Modifier::BOLD),
                ),
                Span::raw(" "),
                Span::styled(
                    format!(
                        "↑{}",
                        crate::ui::widgets::rate_text(tr.ul_rate_bytes, tr.ul_rate_missing)
                    ),
                    Style::default().fg(t.accent).add_modifier(Modifier::BOLD),
                ),
            ],
        ),
        (0, vec![Span::styled("  budget ", dim), budget]),
        (
            1,
            vec![
                Span::styled("  pace ", dim),
                match b.pace() {
                    Some(p) => Span::styled(format!("{}/d", bytes(p)), val),
                    None => Span::styled("withheld", dim),
                },
            ],
        ),
        (
            2,
            vec![Span::styled("  watched ", dim), Span::styled(watched, val)],
        ),
        (
            3,
            vec![
                Span::styled("  session ", dim),
                Span::styled(dur(tr.session_secs), val),
            ],
        ),
    ];
    let room = area.width.saturating_sub(1) as usize;
    let width = |p: &[Span]| p.iter().map(|s| s.width()).sum::<usize>();
    let mut keep = 3u8;
    loop {
        let total: usize = pieces
            .iter()
            .filter(|(k, _)| *k <= keep)
            .map(|(_, p)| width(p))
            .sum();
        if total <= room || keep == 0 {
            break;
        }
        keep -= 1;
    }
    let spans: Vec<Span> = pieces
        .into_iter()
        .filter(|(k, _)| *k <= keep)
        .flat_map(|(_, p)| p)
        .collect();
    let lines = vec![
        Line::from(spans),
        Line::from(vec![
            Span::styled("dns ", dim),
            Span::styled(dns_row(s), Style::default().fg(t.fg)),
        ]),
    ];
    let pad_area = Rect {
        x: area.x + 1,
        width: area.width.saturating_sub(1),
        ..area
    };
    f.render_widget(Paragraph::new(lines), pad_area);
}

/// The resolver in one row, with the tab that writes it: the servers, the
/// presets and the write log belong to tab 8.
fn dns_row(s: &Snapshot) -> String {
    match &s.dns {
        Some(d) => {
            let mode = if d.editable == Some(false) {
                "no LAN DHCP DNS setting on this firmware"
            } else if d.is_manual() {
                "manual"
            } else {
                "router as resolver"
            };
            let servers = match (&d.primary, &d.secondary) {
                (Some(p), Some(sec)) => format!("{p} / {sec}"),
                (Some(p), None) | (None, Some(p)) => p.clone(),
                (None, None) => "-".to_string(),
            };
            format!("{mode} · {servers} · tab 8 writes it")
        }
        None => "dhcp/settings unavailable · tab 8 writes it".to_string(),
    }
}

/// Ring samples a window of `secs` needs at the radio cadence.
fn window_reads(secs: u64, cadence_ms: u64) -> usize {
    usize::try_from(secs.saturating_mul(1000).div_ceil(cadence_ms.max(1))).unwrap_or(usize::MAX)
}

/// The reads of `ring` inside the last `secs`. Each read carries the time it
/// was taken, so a late read or a pause leaves the window holding fewer reads
/// instead of reaching back past it; a ring without one stamp per read (an
/// old recording) falls back to the newest `need` reads.
fn window_samples(
    ring: &VecDeque<f64>,
    stamps: &VecDeque<u64>,
    secs: u64,
    need: usize,
) -> Vec<f64> {
    match stamps.back() {
        Some(&newest) if stamps.len() == ring.len() => {
            let window_ms = secs.saturating_mul(1000);
            ring.iter()
                .zip(stamps)
                .filter(|(_, &at)| newest.saturating_sub(at) < window_ms)
                .map(|(v, _)| *v)
                .collect()
        }
        _ => ring
            .iter()
            .skip(ring.len().saturating_sub(need))
            .copied()
            .collect(),
    }
}

/// Rows the RATE panel draws inside its border: a header, two rows per window
/// the ring can hold, and one row per window it cannot.
fn rate_rows(cadence_ms: u64) -> u16 {
    1 + WINDOWS
        .iter()
        .map(|(secs, _)| {
            if window_reads(*secs, cadence_ms) <= HISTORY {
                2
            } else {
                1
            }
        })
        .sum::<u16>()
}

/// A byte rate in Mbps for the RATE table. A positive rate under the last
/// printed digit reads `<0.01`, so a quiet link never reads as a dead one.
fn mbps(v: f64) -> String {
    let m = v * 8.0 / 1e6;
    if m > 0.0 && m < 0.005 {
        "<0.01".into()
    } else {
        format!("{m:.2}")
    }
}

/// NOW, AVG and PEAK of one direction over the last `secs`, as printed text.
/// NOW is the newest read and says `stale` once the radio read is late; AVG
/// is the plain mean of the reads in the window (the reads come at one
/// cadence, so each stands for the same span of time); PEAK is the largest
/// read, never a scale ceiling. A window with no read prints `n/a`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RateFigures {
    pub now: String,
    pub avg: String,
    pub peak: String,
}

pub(crate) fn rate_figures(app: &App, ring: &VecDeque<f64>, secs: u64) -> RateFigures {
    let need = window_reads(secs, app.radio_cadence_ms().max(1));
    let win = window_samples(ring, &app.history_at, secs, need);
    match traffic_window_stats(&win) {
        Some(w) => RateFigures {
            now: match w.now {
                None => "n/a".into(),
                Some(now) if app.stale() => format!("{} stale", bps(now)),
                Some(now) => bps(now),
            },
            avg: bps(w.avg),
            peak: bps(w.peak),
        },
        None => RateFigures {
            now: "n/a".into(),
            avg: "n/a".into(),
            peak: "n/a".into(),
        },
    }
}

impl RateFigures {
    /// The three figures on one line, for a panel too narrow for a column.
    pub(crate) fn inline(&self) -> String {
        format!("now {} · avg {} · peak {}", self.now, self.avg, self.peak)
    }
}

/// A one-row trend of `samples` in `width` cells. A window the ring has only
/// partly filled draws its reads at their true place on the right and leaves
/// the older cells blank. A measured zero draws [`ZERO_MARK`], a small positive
/// read the lowest bar.
fn trend(samples: &[f64], need: usize, width: usize) -> String {
    if width == 0 || samples.is_empty() {
        return String::new();
    }
    let vals: Vec<Option<u64>> = samples.iter().map(|&v| rate_cell(v)).collect();
    let cells = window_cells(&vals, need, width);
    let top = cells.iter().flatten().copied().max().unwrap_or(0) as f64;
    let mut out = String::with_capacity(width);
    for v in cells {
        let Some(v) = v else {
            out.push(' ');
            continue;
        };
        if v == 0 {
            out.push(ZERO_MARK);
            continue;
        }
        let idx = ((v as f64 / top) * 7.0).round() as usize;
        out.push(RAMP[idx.min(7)]);
    }
    out
}

fn rate_panel(f: &mut Frame, area: Rect, app: &App, cadence: u64) {
    let t = &app.theme;
    let dim = Style::default().fg(t.dim);
    let inner_w = area.width.saturating_sub(4) as usize;
    let mut lines = vec![Line::from(Span::styled(
        format!(
            "{:<7}{:<2}{:>7}{:>7}{:>7}{:>7}{:>7}{:>8} trend",
            "window", "", "now", "avg", "p50", "p95", "peak", "reads"
        ),
        dim,
    ))];
    let fixed = 7 + 2 + 35 + 8 + 1;
    let spark_w = inner_w.saturating_sub(fixed);
    app.bars.rows(
        area,
        2 + fixed,
        2,
        spark_w,
        area.height.saturating_sub(3) as usize,
    );
    let ring_secs = (HISTORY as u64).saturating_mul(cadence) / 1000;
    for (secs, label) in WINDOWS {
        let need = window_reads(secs, cadence);
        if need > HISTORY {
            lines.push(Line::from(vec![
                Span::styled(format!("{label:<9}"), dim),
                Span::styled(
                    format!(
                        "beyond the read ring: it holds {} at {cadence} ms reads",
                        usage::span(ring_secs)
                    ),
                    dim,
                ),
            ]));
            continue;
        }
        for (i, (ring, arrow, colour)) in [
            (&app.history_dl, "↓", t.ok),
            (&app.history_ul, "↑", t.accent),
        ]
        .into_iter()
        .enumerate()
        {
            let win = window_samples(ring, &app.history_at, secs, need);
            let lead = if i == 0 { label } else { "" };
            let mut spans = vec![
                Span::styled(format!("{lead:<7}"), dim),
                Span::styled(format!("{arrow:<2}"), Style::default().fg(colour)),
            ];
            match traffic_window_stats(&win) {
                Some(w) => {
                    spans.push(Span::styled(
                        format!(
                            "{:>7}{:>7}{:>7}{:>7}{:>7}",
                            w.now.map_or_else(|| "n/a".into(), mbps),
                            mbps(w.avg),
                            mbps(w.p50),
                            mbps(w.p95),
                            mbps(w.peak)
                        ),
                        Style::default().fg(t.value),
                    ));
                    spans.push(Span::styled(
                        format!("{:>8} ", format!("{}/{need}", w.reads)),
                        dim,
                    ));
                    spans.push(Span::styled(
                        super::chart::ascii_row(&trend(&win, need, spark_w), app.graph.is_ascii()),
                        Style::default().fg(colour),
                    ));
                }
                None => spans.push(Span::styled("no reads yet", dim)),
            }
            lines.push(Line::from(spans));
        }
    }
    f.render_widget(
        Paragraph::new(lines).block(boxed(
            format!("RATE · Mbps · the router's rate at {cadence} ms reads"),
            t,
        )),
        area,
    );
}

/// The counters. Each one restarts at a different moment, so each gets its
/// own row and the words that say which.
/// The counters panel's lines at an inner width, in at most `room` rows: a
/// source that does not fit its column gets a row of its own while rows are
/// left, and is cut after that.
fn counter_lines(
    app: &App,
    s: &Snapshot,
    b: &Budget,
    inner_w: usize,
    room: usize,
) -> Vec<Line<'static>> {
    let t = &app.theme;
    let dim = Style::default().fg(t.dim);
    let val = Style::default().fg(t.value);
    let what_w = inner_w.saturating_sub(42);
    let tr = &s.traffic;
    let cell = |v: Option<u64>| v.map(bytes).unwrap_or_else(|| "-".into());
    // (name, ↓, ↑, ↓+↑, what it counts)
    type Row<'a> = (&'a str, Option<u64>, Option<u64>, Option<u64>, String);
    let mut rows: Vec<Row> = vec![(
        "session",
        (!tr.session_missing).then_some(tr.session_dl_bytes),
        (!tr.session_missing).then_some(tr.session_ul_bytes),
        (!tr.session_missing).then(|| tr.session_dl_bytes.saturating_add(tr.session_ul_bytes)),
        if tr.session_missing {
            format!(
                "router, this dial · {} · counter not read",
                dur(tr.session_secs)
            )
        } else {
            format!("router, this dial · {}", dur(tr.session_secs))
        },
    )];
    rows.push(match &s.quota {
        Some(q) if q.month_missing => (
            "month",
            None,
            None,
            None,
            "router month · counter not read".to_string(),
        ),
        Some(q) => (
            "month",
            Some(q.month_dl_bytes),
            Some(q.month_ul_bytes),
            Some(q.month_dl_bytes.saturating_add(q.month_ul_bytes)),
            if let Some(limit) = q.data_limit_bytes.filter(|&l| l > 0) {
                format!(
                    "router month · its limit {} · cycle day {}",
                    bytes(limit),
                    q.start_day
                )
            } else {
                format!("router month · cycle day {}", q.start_day)
            },
        ),
        None => (
            "month",
            None,
            None,
            None,
            if s.unsupported.iter().any(|id| id == "quota") {
                "not reported by this firmware".to_string()
            } else {
                "not read yet".to_string()
            },
        ),
    });
    let source = budget_source(app, s, b);
    let share = match (b.fraction(), b.over_by()) {
        (Some(f), Some(o)) => format!(" · {:.0}% · {} over", usage::floor_percent(f, 0), bytes(o)),
        (Some(f), None) => format!(" · {:.0}%", usage::floor_percent(f, 0)),
        (None, _) => String::new(),
    };
    rows.push((
        "budget",
        None,
        None,
        b.counted(),
        match b.counted() {
            Some(_) => format!("{source}{share}"),
            None => "unknown until the month counter reads".to_string(),
        },
    ));
    if b.cycle.is_some() {
        rows.push((
            "baseline",
            None,
            None,
            b.used,
            "since the baseline · the router counted the cycle before it".to_string(),
        ));
    }
    // An unread lifetime total is shown as n/a, not as a measured 0 B.
    let total = (!tr.totals_missing).then_some((tr.total_dl_bytes, tr.total_ul_bytes));
    rows.push((
        "total",
        total.map(|t| t.0),
        total.map(|t| t.1),
        total.map(|(d, u)| d.saturating_add(u)),
        format!("router since its reset · {}", dur(tr.total_secs)),
    ));
    let notes = [
        // At zero the baseline is set by the first sample; printing a date
        // there would say 1970.
        if app.usage.reset_at == 0 {
            "baseline starts with the first sample · b resets the baseline".to_string()
        } else {
            format!(
                "reset {} · b resets the baseline · auto at cycle start",
                usage::date_label(app.usage.reset_at)
            )
        },
        "a ledger gap is missing, never zero · the session restarts per dial".to_string(),
    ];
    // Rows the panel holds beyond one line per counter and per note: a text
    // that does not fit its column takes one of them before it is cut.
    let mut spare = room.saturating_sub(1 + rows.len() + notes.len());
    let mut lines = vec![Line::from(Span::styled(
        format!(
            "{:<8}{:>11}{:>11}{:>11} {}",
            "counter",
            "↓",
            "↑",
            "↓+↑",
            truncate("what it counts", what_w)
        ),
        dim,
    ))];
    for (name, dl, ul, sum, what) in rows {
        let figures = Span::styled(
            format!("{:>11}{:>11}{:>11}", cell(dl), cell(ul), cell(sum)),
            val,
        );
        let fits = width_of(&what) <= what_w;
        let own_row = !fits && spare > 0;
        lines.push(Line::from(vec![
            Span::styled(format!("{name:<8}"), dim),
            figures,
            Span::raw(" "),
            Span::styled(
                if own_row {
                    String::new()
                } else {
                    truncate(&what, what_w)
                },
                dim,
            ),
        ]));
        if own_row {
            spare -= 1;
            lines.push(Line::from(Span::styled(
                format!("{:8}{}", "", truncate(&what, inner_w.saturating_sub(8))),
                dim,
            )));
        }
    }
    for note in notes {
        let mut wrapped = wrap_words(&note, inner_w.max(1));
        let keep = wrapped.len().min(1 + spare);
        spare = spare.saturating_sub(keep.saturating_sub(1));
        if keep < wrapped.len() {
            wrapped.truncate(keep);
            let last = wrapped.pop().unwrap_or_default();
            wrapped.push(truncate(&format!("{last} …"), inner_w));
        }
        lines.extend(
            wrapped
                .into_iter()
                .map(|l| Line::from(Span::styled(l, dim))),
        );
    }
    lines
}

fn counters_panel(f: &mut Frame, area: Rect, app: &App, s: &Snapshot, b: &Budget) {
    let lines = counter_lines(
        app,
        s,
        b,
        area.width.saturating_sub(4) as usize,
        area.height.saturating_sub(2) as usize,
    );
    f.render_widget(
        Paragraph::new(lines).block(boxed("COUNTERS · what each one counts".into(), &app.theme)),
        area,
    );
}

/// One ledger day as the panels print it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LedgerDay {
    pub day: i64,
    /// `None` when no read covered the day: unwatched, not zero.
    pub bytes: Option<(u64, u64)>,
    pub watched: &'static str,
}

/// Seconds of `[from, to)` the ledger's gaps cover.
fn gap_overlap(u: &Usage, from: u64, to: u64) -> u64 {
    u.gaps
        .iter()
        .map(|g| g.to.min(to).saturating_sub(g.from.max(from)))
        .sum()
}

/// The days the Traffic panel's ledger goes back; the list viewer shows them
/// all.
pub(crate) const LEDGER_PANEL_DAYS: i64 = 40;

/// The ledger's days, newest first, from today back to the first day it holds
/// (at most `back` days when given). `midnight` places today's start; a day
/// before the oldest kept gap cannot be called fully watched, so it says `-`.
pub(crate) fn ledger_days_at(
    u: &Usage,
    today: i64,
    midnight: u64,
    back: Option<i64>,
) -> Vec<LedgerDay> {
    let Some(first) = u.days.iter().map(|b| b.day).filter(|d| *d <= today).min() else {
        return Vec::new();
    };
    let oldest_known = if u.gaps.len() >= usage::KEEP_GAPS {
        u.gaps.first().map(|g| g.from).unwrap_or(0)
    } else {
        0
    };
    let first = back.map_or(first, |b| first.max(today - b));
    (first..=today)
        .rev()
        .map(|day| {
            let back = (today - day) as u64;
            let start = midnight.saturating_sub(back * 86_400);
            let end = start + 86_400;
            let gap = gap_overlap(u, start, end);
            let bucket = u.days.iter().find(|b| b.day == day);
            let watched = if day == today {
                "so far"
            } else if gap >= 86_400 {
                "unwatched"
            } else if gap > 0 {
                "partial"
            } else if day == first {
                "first"
            } else if start < oldest_known {
                "-"
            } else {
                "full"
            };
            let bytes = match bucket {
                Some(b) => Some((b.dl, b.ul)),
                None if watched == "unwatched" => None,
                None => Some((0, 0)),
            };
            LedgerDay {
                day,
                bytes,
                watched,
            }
        })
        .collect()
}

pub(crate) fn ledger_days(u: &Usage, today: i64, back: Option<i64>) -> Vec<LedgerDay> {
    let now = u.last_at.max(1);
    let (_, _, _, hh, mm, ss) = crate::signal_history::local_parts(now);
    let into = u64::from(hh) * 3600 + u64::from(mm) * 60 + u64::from(ss);
    ledger_days_at(u, today, now.saturating_sub(into), back)
}

fn day_label(day: i64) -> String {
    let (_, m, d) = usage::civil_from_days(day);
    format!("{m:02}-{d:02}")
}

fn ledger_panel(f: &mut Frame, area: Rect, app: &App, days: &[LedgerDay], s: &Snapshot) {
    let t = &app.theme;
    let dim = Style::default().fg(t.dim);
    let inner = area.height.saturating_sub(2) as usize;
    let mut lines = vec![Line::from(Span::styled(
        format!(
            "{:<6}{:>11}{:>11}{:>11} {}",
            "day", "↓", "↑", "total", "watched"
        ),
        dim,
    ))];
    // The cycle row closes the panel, so the days get what is left.
    let room = inner.saturating_sub(2);
    let shown = days.len().min(room);
    app.panel_counts
        .set(crate::viewers::ListKind::Ledger, shown);
    for d in days.iter().take(room) {
        let (a, b, c) = match d.bytes {
            Some((dl, ul)) => (bytes(dl), bytes(ul), bytes(dl.saturating_add(ul))),
            None => ("-".into(), "-".into(), "-".into()),
        };
        let style = if d.bytes.is_none() {
            dim
        } else {
            Style::default().fg(t.fg)
        };
        lines.push(Line::from(vec![
            Span::styled(format!("{:<6}", day_label(d.day)), dim),
            Span::styled(format!("{a:>11}{b:>11}{c:>11} "), style),
            Span::styled(d.watched, dim),
        ]));
    }
    if days.is_empty() {
        lines.push(Line::from(Span::styled("no day recorded yet", dim)));
    }
    let today = usage::local_day(s.generated_at);
    let tot = usage::totals(&app.usage, today);
    let (dl, ul) = tot.month;
    lines.push(Line::from(vec![
        Span::styled(format!("{:<6}", "cycle"), dim),
        Span::styled(
            format!(
                "{:>11}{:>11}{:>11} ",
                bytes(dl),
                bytes(ul),
                bytes(dl.saturating_add(ul))
            ),
            Style::default().fg(t.accent),
        ),
        Span::styled(
            if app.usage.cycle_start == 0 {
                "ledger".to_string()
            } else {
                format!("from {}", day_label(app.usage.cycle_start))
            },
            dim,
        ),
    ]));
    let total = crate::viewers::ledger_len(app);
    let parts = ["LEDGER", "local", "per day"];
    let title = if shown < total && app.view == crate::app::View::Full {
        crate::ui::dialog::with_hint(&parts, shown, total, area.width)
    } else {
        parts.join(" · ")
    };
    f.render_widget(Paragraph::new(lines).block(boxed(title, t)), area);
}

/// The kept gaps, newest first, and where the ledger starts.
fn gap_lines(u: &Usage) -> Vec<String> {
    let mut out: Vec<String> = u
        .gaps
        .iter()
        .rev()
        .map(|g| {
            let at = crate::signal_history::local_stamp(g.from);
            format!(
                "{}  {} without reads",
                at.get(5..).unwrap_or(&at),
                usage::span(g.to.saturating_sub(g.from))
            )
        })
        .collect();
    if out.is_empty() {
        out.push(format!(
            "no gap over {} among the kept reads",
            usage::span(usage::GAP_SECS)
        ));
    }
    if let Some(first) = u.days.iter().map(|b| b.day).min() {
        out.push(format!(
            "ledger starts {} · nothing before it is assumed",
            day_label(first)
        ));
    }
    out
}

/// The mark a measured zero leaves on the bottom row of a quantity chart: a
/// reading of nothing, kept apart from the blank of no reading and from the
/// minimum-height bar of a small positive value. It is text, not a bar, so
/// the Kitty layer leaves it as a glyph.
pub(crate) const ZERO_MARK: char = '·';

/// One column of `rows` cells for the quantity `v` against `top`, top cell
/// first. A measured zero draws [`ZERO_MARK`] on the bottom row; any positive
/// value draws at least the lowest bar, so a small reading never reads as
/// zero; a caller with no sample draws blanks instead of calling this.
pub(crate) fn column(v: f64, top: f64, rows: usize) -> Vec<char> {
    // A missing read is no reading at all: blank, never the zero mark.
    if !v.is_finite() {
        return vec![' '; rows];
    }
    if v <= 0.0 {
        return (0..rows)
            .map(|i| if i + 1 == rows { ZERO_MARK } else { ' ' })
            .collect();
    }
    level_column(v, top, rows)
}

/// One column of `rows` cells for `v` on an offset scale (the lowest value
/// of the window at zero), top cell first. The lowest value keeps the floor
/// bar: it is a reading at the bottom of the range, not a reading of nothing.
pub(crate) fn level_column(v: f64, top: f64, rows: usize) -> Vec<char> {
    let eighths = if top <= 0.0 {
        1
    } else {
        ((v / top) * (rows * 8) as f64).round().max(1.0) as usize
    };
    (0..rows)
        .map(|i| {
            let below = (rows - 1 - i) * 8;
            match eighths.saturating_sub(below) {
                0 => ' ',
                n => RAMP[n.min(8) - 1],
            }
        })
        .collect()
}

/// A window length in the words its time axis uses: whole minutes as minutes,
/// anything else in seconds, so the title and the `-288s` tick agree.
pub(crate) fn window_word(secs: u64) -> String {
    if secs >= 3_600 {
        usage::span(secs)
    } else if secs >= 60 && secs.is_multiple_of(60) {
        format!("{} min", secs / 60)
    } else {
        format!("{secs} s")
    }
}

/// The share of the budget used, `None` with no budget set or while the
/// month counter the ledger runs on is unknown.
pub(crate) fn budget_fraction(app: &App, s: &Snapshot) -> Option<f64> {
    (app.budget_gb > 0.0)
        .then(|| Budget::new(app, s).fraction())
        .flatten()
}

/// What the budget share counts, for a surface outside this tab.
pub(crate) fn budget_source_of(app: &App, s: &Snapshot) -> &'static str {
    budget_source(app, s, &Budget::new(app, s))
}

fn chart_panel(f: &mut Frame, area: Rect, app: &App, cadence: u64) {
    let t = &app.theme;
    let dim = Style::default().fg(t.dim);
    let inner_w = area.width.saturating_sub(4) as usize;
    let inner_h = area.height.saturating_sub(2) as usize;
    const GUTTER: usize = 8;
    /// The NOW/AVG/PEAK column beside the plot on a wide panel.
    const FIGS: usize = 30;
    let window_secs = (HISTORY as u64).saturating_mul(cadence) / 1000;
    let figs = [
        rate_figures(app, &app.history_dl, window_secs),
        rate_figures(app, &app.history_ul, window_secs),
    ];
    // Wide: the figures stand in a column beside each band. Medium: one line
    // above the plots. Small: the newest download read in the title.
    let beside = inner_w >= 100;
    let above = !beside && inner_h >= 8;
    let plot_w = inner_w.saturating_sub(GUTTER + if beside { FIGS } else { 0 });
    let mut title = format!(
        "THROUGHPUT · last {} · bit/s · ↓ download ↑ upload · each to its own scale",
        window_word(window_secs)
    );
    if !beside && !above {
        title = format!(
            "THROUGHPUT ↓ {} · last {} · bit/s",
            figs[0].now,
            window_word(window_secs)
        );
    }
    let mut lines = Vec::new();
    let len = app.history_dl.len();
    if plot_w == 0 || inner_h < 2 {
        lines.push(Line::from(Span::styled(
            "waiting for the first sample",
            dim,
        )));
    } else {
        if above {
            lines.push(Line::from(vec![
                Span::styled(format!("↓ {}", figs[0].inline()), Style::default().fg(t.ok)),
                Span::styled("   ", dim),
                Span::styled(
                    format!("↑ {}", figs[1].inline()),
                    Style::default().fg(t.accent),
                ),
            ]));
        }
        // Download and upload share the time axis and get even heights, a
        // separator row between them once both keep two rows. The plot rects
        // and the grid are fixed by the panel size, never by the record, so
        // they stand at their final place before the first sample.
        let bands = inner_h - 1 - usize::from(above);
        let (dl_rows, ul_rows, sep) = super::chart::split_even(bands);
        for (i, (ring, rows, arrow, colour)) in [
            (&app.history_dl, dl_rows, "↓", t.ok),
            (&app.history_ul, ul_rows, "↑", t.accent),
        ]
        .into_iter()
        .enumerate()
        {
            if rows == 0 {
                continue;
            }
            if i == 1 && sep {
                lines.push(Line::from(Span::styled(
                    format!(
                        "{}{}",
                        " ".repeat(GUTTER),
                        if app.graph.is_ascii() { "-" } else { "─" }.repeat(plot_w)
                    ),
                    dim,
                )));
            }
            let vals: Vec<Option<u64>> = ring.iter().map(|&v| rate_cell(v)).collect();
            let cells = stamped_cells(&vals, &app.history_at, window_secs * 1000, plot_w)
                .unwrap_or_else(|| window_cells(&vals, HISTORY, plot_w));
            let peak = cells.iter().flatten().copied().max().unwrap_or(0) as f64;
            // A round ceiling in bits per second at or above the peak, so the
            // top label is the real top of the band and every tick between
            // names the value of its guide.
            let top_bits = super::chart::nice_ceiling(peak * 8.0);
            let top = top_bits / 8.0;
            app.bars
                .band(area, 2 + GUTTER, 1 + lines.len(), plot_w, rows);
            let cols: Vec<Vec<char>> = cells
                .iter()
                .map(|v| match v {
                    Some(v) => column(*v as f64, top, rows),
                    None => vec![' '; rows],
                })
                .collect();
            let ticks = super::chart::value_ticks(top_bits, rows);
            let chart =
                super::chart::UnifiedChart::new(plot_w, rows).with_rows(ticks.iter().map(|t| t.0));
            let fig = &figs[i];
            let side = if rows >= 3 {
                vec![
                    format!("{arrow} now  {}", fig.now),
                    format!("  avg  {}", fig.avg),
                    format!("  peak {}", fig.peak),
                ]
            } else if rows == 2 {
                vec![
                    format!("{arrow} now  {}", fig.now),
                    format!("  avg {} pk {}", fig.avg, fig.peak),
                ]
            } else {
                vec![format!("{arrow} {} pk {}", fig.now, fig.peak)]
            };
            for r in 0..rows {
                // The floor row names the zero the bars stand on: a baseline
                // label, not a reading.
                let gutter = if r == 0 {
                    pad(&format!("{arrow} {}", rate_tick(top_bits)), GUTTER)
                } else if r + 1 == rows && rows >= 2 {
                    pad("  0", GUTTER)
                } else if let Some((_, v)) = ticks.iter().find(|t| t.0 == r && top > 0.0) {
                    pad(&format!("  {}", rate_tick(*v)), GUTTER)
                } else {
                    " ".repeat(GUTTER)
                };
                let s: String = cols.iter().map(|c| c[r]).collect();
                let mut spans = vec![Span::styled(gutter, dim)];
                spans.extend(chart.band(&s, r, colour, dim, app.graph.is_ascii()));
                if beside {
                    let text = side.get(r).map(String::as_str).unwrap_or("");
                    spans.push(Span::styled(
                        format!("  {}", pad(&truncate(text, FIGS - 2), FIGS - 2)),
                        if r == 0 {
                            Style::default().fg(colour)
                        } else {
                            dim
                        },
                    ));
                }
                lines.push(Line::from(spans));
            }
        }
        let axis = if len == 0 {
            "waiting for the first sample".to_string()
        } else {
            // The record is the stamped span when every read carries a stamp,
            // so the axis and the plot agree on where the oldest read sits.
            let record = match (app.history_at.front(), app.history_at.back()) {
                (Some(&first), Some(&last)) if app.history_at.len() == len => {
                    last.saturating_sub(first).saturating_add(cadence) / 1000
                }
                _ => (len as u64).saturating_mul(cadence) / 1000,
            };
            crate::ui::chart::time_axis_window(plot_w as u16, window_secs, record)
        };
        lines.push(Line::from(Span::styled(
            format!("{}{axis}", " ".repeat(GUTTER)),
            dim,
        )));
    }
    f.render_widget(Paragraph::new(lines).block(boxed(title, t)), area);
}

/// Zero-based columns, one per ledger day, newest on the right.
fn bars_panel(f: &mut Frame, area: Rect, app: &App, days: &[LedgerDay]) {
    let t = &app.theme;
    let dim = Style::default().fg(t.dim);
    let inner_w = area.width.saturating_sub(4) as usize;
    let inner_h = area.height.saturating_sub(2) as usize;
    const COL: usize = 6;
    let n = (inner_w / COL).min(days.len());
    let shown: Vec<&LedgerDay> = days.iter().take(n).rev().collect();
    let total = |d: &LedgerDay| d.bytes.map(|(a, b)| a.saturating_add(b));
    let top = shown.iter().filter_map(|d| total(d)).max().unwrap_or(0);
    let mut lines = vec![Line::from(Span::styled(
        format!("peak {} · ↓+↑ per day · zero-based", bytes(top)),
        dim,
    ))];
    let rows = inner_h.saturating_sub(2);
    if rows > 0 && !shown.is_empty() {
        let cols: Vec<Option<Vec<char>>> = shown
            .iter()
            .map(|d| total(d).map(|v| column(v as f64, top as f64, rows)))
            .collect();
        for r in 0..rows {
            let mut s = String::new();
            for c in &cols {
                let ch = match c {
                    Some(c) => c[r],
                    None => ' ',
                };
                s.push(' ');
                for _ in 0..4 {
                    s.push(ch);
                }
                s.push(' ');
            }
            lines.push(Line::from(Span::styled(
                super::chart::ascii_row(&s, app.graph.is_ascii()),
                Style::default().fg(t.ok),
            )));
        }
        lines.push(Line::from(Span::styled(
            shown
                .iter()
                .map(|d| format!("{} ", day_label(d.day)))
                .collect::<String>(),
            dim,
        )));
    }
    f.render_widget(
        Paragraph::new(lines).block(boxed("DAILY USAGE · ledger".into(), t)),
        area,
    );
}

fn share_bar(label: &str, frac: f64, width: usize, colour: Color, app: &App) -> Line<'static> {
    let t = &app.theme;
    let mut spans = vec![Span::styled(
        format!("{label:<9}"),
        Style::default().fg(t.dim),
    )];
    spans.extend(crate::ui::widgets::bar(frac, width, colour, t.dim, app.graph.is_ascii()).spans);
    Line::from(spans)
}

/// The cycle as two shares side by side, the time gone and the budget used,
/// then the pace and the coverage it was measured over. No verdict: the
/// reader compares the two bars.
fn cycle_panel(f: &mut Frame, area: Rect, app: &App, b: &Budget, today: i64) {
    let t = &app.theme;
    let dim = Style::default().fg(t.dim);
    let bar_w = (area.width as usize).saturating_sub(4 + 9 + 6).min(40);
    let mut lines = Vec::new();
    let start = app.usage.cycle_start;
    if start > 0 && start <= today {
        let (y, m, d) = usage::civil_from_days(start);
        let next = if m == 12 {
            usage::days_from_civil(y + 1, 1, d)
        } else {
            usage::days_from_civil(y, m + 1, d)
        };
        let len = (next - start).max(1);
        let gone = today - start + 1;
        lines.push(Line::from(vec![
            Span::styled(format!("{:<9}", "cycle"), dim),
            Span::styled(
                format!(
                    "{} → {} · day {gone} of {len}",
                    day_label(start),
                    day_label(next)
                ),
                Style::default().fg(t.value),
            ),
        ]));
        app.bars.meters(
            Rect::new(
                area.x + 11,
                area.y + 1 + lines.len() as u16,
                bar_w as u16,
                1,
            )
            .intersection(area),
        );
        lines.push(share_bar(
            "time",
            gone as f64 / len as f64,
            bar_w,
            t.dim,
            app,
        ));
    } else {
        lines.push(Line::from(Span::styled("cycle start not known yet", dim)));
    }
    match (b.counted(), b.fraction()) {
        (Some(_), Some(frac)) => {
            app.bars.meters(
                Rect::new(
                    area.x + 11,
                    area.y + 1 + lines.len() as u16,
                    bar_w as u16,
                    1,
                )
                .intersection(area),
            );
            lines.push(share_bar(
                "budget",
                frac,
                bar_w,
                budget_colour(t, frac),
                app,
            ));
            // The bar stops at its end; the figure beyond it is printed.
            if let Some(o) = b.over_by() {
                lines.push(Line::from(vec![
                    Span::styled(format!("{:<9}", "over"), dim),
                    Span::styled(
                        format!("{} beyond {:.0} GiB", bytes(o), app.budget_gb),
                        Style::default().fg(t.danger),
                    ),
                ]));
            }
            if let (Some(_), Some(since)) = (b.cycle, b.used) {
                lines.push(Line::from(Span::styled(
                    format!("{:<9}{} since the baseline", "baseline", bytes(since)),
                    dim,
                )));
            }
        }
        (Some(used), None) => lines.push(Line::from(Span::styled(
            format!("budget   {} used · no budget set", bytes(used)),
            dim,
        ))),
        (None, _) => lines.push(Line::from(Span::styled(
            "budget   unknown until the month counter reads",
            Style::default().fg(t.warn),
        ))),
    }
    let p = &b.proj;
    lines.push(Line::from(vec![
        Span::styled(format!("{:<9}", "pace"), dim),
        match b.pace() {
            Some(rate) => Span::styled(
                match p.days_left {
                    Some(d) => format!("{} /day · {d} days left", bytes(rate)),
                    None => format!("{} /day", bytes(rate)),
                },
                Style::default().fg(t.value),
            ),
            None => Span::styled(
                format!(
                    "withheld · {} watched, a pace needs {}",
                    usage::span(p.watched_secs),
                    usage::span(MIN_FORECAST_SECS)
                ),
                dim,
            ),
        },
    ]));
    lines.push(Line::from(Span::styled(
        format!(
            "coverage {} · {}",
            usage::coverage_word(p.coverage),
            usage::watched_of(p.watched_secs, p.window_secs)
        ),
        dim,
    )));
    f.render_widget(
        Paragraph::new(lines).block(boxed("CYCLE · time gone against budget used".into(), t)),
        area,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Tab;
    use crate::theme::{GraphStyle, Theme};

    fn fixture_app() -> App {
        let snap: Snapshot =
            serde_json::from_str(include_str!("../../fixtures/sample-snapshot.json"))
                .expect("fixture snapshot");
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            crate::app::View::Full,
            100,
            1000,
        );
        app.on_snapshot(snap, 432);
        app.tab = Tab::Traffic;
        app
    }

    /// A stamped ring places each read at its acquisition time: a pause in the
    /// reads stays a blank run of cells, never squeezed out or filled, and a
    /// ring without a stamp per value falls back to the sample-count domain.
    #[test]
    fn stamped_cells_keep_a_pause_blank() {
        let stamps: VecDeque<u64> = [0, 1_000, 2_000, 7_000, 8_000, 9_000].into();
        let vals = [5, 6, 7, 0, 9, 4].map(Some);
        let cells = stamped_cells(&vals, &stamps, 10_000, 10).expect("stamped");
        assert_eq!(
            cells,
            vec![
                Some(5),
                Some(6),
                Some(7),
                None,
                None,
                None,
                None,
                Some(0),
                Some(9),
                Some(4)
            ]
        );
        let unstamped: VecDeque<u64> = [0, 1_000].into();
        assert!(stamped_cells(&vals, &unstamped, 10_000, 10).is_none());
        // Two reads in one cell keep the peak.
        let stamps: VecDeque<u64> = [0, 100].into();
        assert_eq!(
            stamped_cells(&[Some(3), Some(8)], &stamps, 1_000, 1),
            Some(vec![Some(8)])
        );
    }

    /// A missing read, a measured zero, a small positive read and a full read
    /// draw four different things: blank, the zero mark, the lowest bar, a
    /// full column.
    #[test]
    fn zero_missing_and_small_positive_stay_apart() {
        assert_eq!(column(0.0, 100.0, 3), vec![' ', ' ', ZERO_MARK]);
        assert_eq!(column(0.4, 100.0, 3), vec![' ', ' ', '▁']);
        assert_eq!(column(100.0, 100.0, 3), vec!['█', '█', '█']);
        assert_eq!(column(f64::NAN, 100.0, 2), vec![' ', ' ']);
        // A level scale keeps its floor bar for the lowest value.
        assert_eq!(level_column(0.0, 10.0, 2), vec![' ', '▁']);
        let row = trend(&[0.0, 0.3, 1000.0], 3, 3);
        assert_eq!(row.chars().collect::<Vec<_>>(), vec![ZERO_MARK, '▁', '█']);
        // A window the ring has not filled leaves its older cells blank.
        let row = trend(&[0.0, 1000.0], 4, 4);
        assert_eq!(row, format!("  {ZERO_MARK}█"));
    }

    /// Download and upload get even bands, a rule between them, and the grid
    /// stands before the first sample at the same place it keeps afterwards.
    #[test]
    fn traffic_bands_are_even_and_fixed_before_the_first_sample() {
        let mut app = fixture_app();
        app.history_dl.clear();
        app.history_ul.clear();
        app.history_at.clear();
        let empty = crate::ui::render_to_string(&app, 160, 45);
        let full = crate::ui::render_to_string(&fixture_app(), 160, 45);
        let band = |frame: &str, arrow: &str| -> usize {
            let lines: Vec<&str> = frame.lines().collect();
            let start = lines.iter().position(|l| l.contains(arrow)).unwrap();
            lines[start..]
                .iter()
                .take_while(|l| !l.contains('─') || l.contains(arrow))
                .take_while(|l| !l.contains("now") && !l.contains("waiting"))
                .count()
        };
        for frame in [&empty, &full] {
            let dl = band(frame, "↓ ");
            let ul = band(frame, "↑ ");
            assert!(dl >= ul && dl - ul <= 1, "{dl}/{ul}\n{frame}");
        }
        let guides = |frame: &str| -> Vec<(usize, usize)> {
            frame
                .lines()
                .enumerate()
                .flat_map(|(y, l)| {
                    l.chars()
                        .enumerate()
                        .filter(|(_, c)| *c == '┼')
                        .map(move |(x, _)| (x, y))
                })
                .collect()
        };
        assert!(
            !guides(&empty).is_empty(),
            "no grid before the first sample\n{empty}"
        );
        for g in guides(&empty) {
            let row = full.lines().nth(g.1).unwrap_or("");
            let c = row.chars().nth(g.0).unwrap_or(' ');
            assert!(
                c == '┼' || "▁▂▃▄▅▆▇█".contains(c),
                "guide {g:?} moved: {c:?}"
            );
        }
    }

    /// The band top is a round number in bits per second: a 0.20 Mbps upload
    /// peak is labelled 200k, not a byte-rounded 400k.
    #[test]
    fn traffic_band_tops_are_round_in_mbps() {
        let frame = crate::ui::render_to_string(&fixture_app(), 200, 55);
        assert!(frame.contains("↑ 200k"), "{frame}");
        assert!(!frame.contains("↑ 0.40"), "{frame}");
    }

    fn rows_of(text: &str, title: &str) -> usize {
        let lines: Vec<&str> = text.lines().collect();
        let Some(top) = lines.iter().position(|l| l.contains(title)) else {
            return 0;
        };
        let col = lines[top].find('┌').unwrap_or(0);
        lines[top + 1..]
            .iter()
            .take_while(|l| l.get(col..).is_some_and(|s| s.starts_with('│')))
            .count()
    }

    /// A window is time, not a read count: reads 600 ms apart fill 60 s with
    /// 100 of them, a pause leaves the window holding fewer, and a ring with no
    /// stamps (an old recording) keeps the newest reads the window needs.
    #[test]
    fn a_rate_window_holds_the_reads_of_its_seconds() {
        let ring: VecDeque<f64> = (0..200).map(f64::from).collect();
        let steady: VecDeque<u64> = (0..200).map(|i| 1_000_000 + i * 600).collect();
        let need = window_reads(60, 600);
        assert_eq!(need, 100);
        let win = window_samples(&ring, &steady, 60, need);
        assert_eq!(win.len(), 100);
        assert_eq!(win.first(), Some(&100.0));
        let mut paused = steady.clone();
        for at in paused.iter_mut().skip(150) {
            *at += 40_000;
        }
        let win = window_samples(&ring, &paused, 60, need);
        assert_eq!(win.len(), 50, "the last read before the pause is 70 s old");
        assert_eq!(win.first(), Some(&150.0));
        let win = window_samples(&ring, &VecDeque::new(), 60, need);
        assert_eq!(win.len(), 100);
        assert_eq!(win.first(), Some(&100.0));
    }

    #[test]
    fn traffic_window_stats_reads_nearest_rank() {
        let w = traffic_window_stats(&[1.0, 2.0, 3.0, 4.0, f64::NAN, 10.0]).expect("stats");
        assert_eq!(w.reads, 5, "a NaN is not a read");
        assert_eq!(w.now, Some(10.0));
        assert_eq!(w.peak, 10.0);
        assert_eq!(w.p50, 3.0);
        assert_eq!(w.p95, 10.0);
        assert!((w.avg - 4.0).abs() < 1e-9);
        assert_eq!(traffic_window_stats(&[]), None);
        let w = traffic_window_stats(&[4.0, 6.0, f64::NAN]).expect("stats");
        assert_eq!(w.now, None, "a newest read without a rate has no NOW");
        assert_eq!((w.reads, w.peak), (2, 6.0));
        assert_eq!(traffic_window_stats(&[f64::NAN, f64::NAN]), None);
    }

    /// A router month counter that appears mid-cycle sets a fresh baseline.
    /// The head, the counters and the cycle panel compare the router month
    /// with the budget instead of the 0 B since the baseline, keep the share
    /// uncapped, and print the excess beside a bar that stops at its end.
    #[test]
    fn traffic_budget_counts_the_router_month_past_a_fresh_baseline() {
        const GIB: u64 = 1024 * 1024 * 1024;
        let mut app = fixture_app();
        app.budget_gb = 100.0;
        let mut s = app.snap.clone().expect("snapshot");
        s.generated_at += 2;
        s.quota = Some(crate::model::Quota {
            month_dl_bytes: 110 * GIB,
            month_ul_bytes: 9 * GIB,
            start_day: 1,
            ..Default::default()
        });
        app.on_snapshot(s, 432);
        assert_eq!(app.usage.source, 1);
        for (w, h) in [(80, 24), (120, 36), (200, 55)] {
            let text = crate::ui::render_to_string(&app, w, h);
            assert!(
                text.contains("month 119.00 GiB/100 GiB 119%"),
                "{w}x{h}\n{text}"
            );
            assert!(
                !text.contains("GiB 0%"),
                "a fresh baseline is not the cycle: {w}x{h}\n{text}"
            );
        }
        let text = crate::ui::render_to_string(&app, 200, 55);
        assert!(text.contains("+19.00 GiB over"), "{text}");
        assert!(
            text.contains("router month, whole cycle · 119% · 19.00 GiB over"),
            "{text}"
        );
        assert!(text.contains("19.00 GiB beyond 100 GiB"), "{text}");
        assert!(text.contains("0 B since the baseline"), "{text}");
        assert!(
            text.contains("119%"),
            "the bar's share is not capped: {text}"
        );
    }

    #[test]
    fn traffic_chart_grows_with_height() {
        let mut app = fixture_app();
        app.demo_history(HISTORY);
        let h36 = rows_of(&crate::ui::render_to_string(&app, 120, 36), "THROUGHPUT");
        let h70 = rows_of(&crate::ui::render_to_string(&app, 120, 70), "THROUGHPUT");
        let w70 = rows_of(&crate::ui::render_to_string(&app, 240, 70), "THROUGHPUT");
        assert!(
            h70 > h36,
            "a taller terminal draws a taller chart: {h36} -> {h70}"
        );
        assert!(w70 > h36, "240x70 keeps a tall chart: {w70}");
    }

    #[test]
    fn the_four_counters_keep_their_sources_apart() {
        let app = fixture_app();
        let text = crate::ui::render_to_string(&app, 160, 45);
        for (name, words) in [
            ("session", "router, this dial"),
            ("month", "not read yet"),
            ("budget", "router total since the baseline"),
            ("total", "router since its reset"),
        ] {
            let row = text
                .lines()
                .find(|l| l.contains(&format!("│ {name:<8}")))
                .unwrap_or_else(|| panic!("no {name} row\n{text}"));
            assert!(row.contains(words), "{name}: {row}");
        }
    }

    #[test]
    fn pace_is_withheld_below_three_watched_days() {
        let mut app = fixture_app();
        let now = app.snap.as_ref().expect("snapshot").generated_at;
        app.usage.base_bytes = 0;
        app.usage.last_at = now;
        app.usage.last_total = 2_000_000_000;
        app.usage.reset_at = now - 2 * 86_400;
        let text = crate::ui::render_to_string(&app, 200, 55);
        assert!(text.contains("pace withheld"), "{text}");
        assert!(!text.contains("/day"), "no pace from two days: {text}");
        app.usage.reset_at = now - 4 * 86_400;
        let text = crate::ui::render_to_string(&app, 200, 55);
        assert!(!text.contains("pace withheld"), "{text}");
        assert!(
            text.contains("/day"),
            "four watched days carry a pace: {text}"
        );
        assert!(text.contains("days left"), "{text}");
    }

    #[test]
    fn an_unwatched_day_is_not_zero() {
        let mut u = Usage::default();
        let midnight = 20_486 * 86_400;
        u.days = vec![
            usage::DayBucket {
                day: 20_483,
                dl: 5,
                ul: 1,
            },
            usage::DayBucket {
                day: 20_486,
                dl: 7,
                ul: 0,
            },
        ];
        // 20484 lies wholly inside a gap; 20485 was watched and moved nothing.
        u.gaps = vec![usage::Gap {
            from: midnight - 2 * 86_400 - 60,
            to: midnight - 86_400,
        }];
        let days = ledger_days_at(&u, 20_486, midnight, Some(LEDGER_PANEL_DAYS));
        let by_day = |d: i64| days.iter().find(|x| x.day == d).expect("day").clone();
        assert_eq!(by_day(20_484).bytes, None, "{days:?}");
        assert_eq!(by_day(20_484).watched, "unwatched");
        assert_eq!(
            by_day(20_485).bytes,
            Some((0, 0)),
            "a watched quiet day is a zero"
        );
        assert_eq!(by_day(20_485).watched, "full");
        assert_eq!(by_day(20_486).watched, "so far");
        assert_eq!(
            by_day(20_483).watched,
            "partial",
            "the gap starts that evening"
        );
    }

    #[test]
    fn a_quota_unknown_frame_prints_no_budget_figure() {
        let mut app = fixture_app();
        app.usage.source = 1;
        let s = app.snap.as_ref().expect("snapshot");
        assert!(app.quota_unknown(s), "fixture has no quota");
        let text = crate::ui::render_to_string(&app, 160, 45);
        assert!(
            text.contains("unknown until the month counter reads"),
            "{text}"
        );
        let head = text.lines().nth(2).unwrap_or_default();
        assert!(!head.contains('%'), "no share of an unknown figure: {head}");
    }

    /// The Traffic tab paces a held month counter as of its own read, the
    /// figure `routwatch budget` prints: later frames that could not read the
    /// counter do not stretch the window under the same bytes.
    #[test]
    fn a_held_month_counter_keeps_the_tab_pace_of_its_own_read() {
        let mut app = fixture_app();
        let mut s = app.snap.clone().expect("snapshot");
        let read = s.generated_at;
        s.quota = Some(crate::model::Quota {
            month_dl_bytes: 1024 * 1024 * 1024,
            start_day: 1,
            read_at: read,
            ..Default::default()
        });
        app.budget_gb = 100.0;
        app.usage.source = 1;
        app.usage.base_bytes = 0;
        app.usage.manual = false;
        app.usage.gaps.clear();
        app.usage.reset_at = read - 3_600;
        let fresh = Budget::new(&app, &s).proj;
        assert_eq!(fresh.per_day, Some(24 * 1024 * 1024 * 1024));
        s.generated_at = read + 10_800;
        let held = Budget::new(&app, &s).proj;
        assert_eq!(
            (held.per_day, held.days_left, held.window_secs),
            (fresh.per_day, fresh.days_left, fresh.window_secs)
        );
    }

    #[test]
    fn the_cycle_panel_names_its_coverage() {
        let mut app = fixture_app();
        let cycle = |app: &App| {
            let text = crate::ui::render_to_string(app, 200, 55);
            text.lines()
                .find(|l| l.contains("coverage "))
                .unwrap_or_else(|| panic!("no coverage row\n{text}"))
                .to_string()
        };
        // A cycle that has not started has no window, and the row says that
        // instead of printing "0m watched of 0m" as if it were measured.
        app.usage.reset_at = 0;
        assert!(cycle(&app).contains("no window yet"), "{}", cycle(&app));
        app.usage.reset_at = app.snap.as_ref().expect("snapshot").generated_at;
        assert!(cycle(&app).contains("no window yet"), "{}", cycle(&app));

        let now = app.snap.as_ref().expect("snapshot").generated_at;
        app.usage.base_bytes = 0;
        app.usage.reset_at = now - 4 * 86_400;
        app.usage.last_at = now;
        app.usage.last_total = 2_000_000_000;
        let row = cycle(&app);
        assert!(row.contains("coverage measured"), "{row}");
        assert!(row.contains("4.0d watched of 4.0d"), "{row}");

        // A window that was entirely a gap has no pace to print.
        app.usage.gaps = vec![usage::Gap {
            from: app.usage.reset_at,
            to: now,
        }];
        let text = crate::ui::render_to_string(&app, 200, 55);
        assert!(cycle(&app).contains("coverage insufficient"), "{text}");
        assert!(!text.contains("/day"), "no pace from no window: {text}");
        for word in ["good", "bad", "fine", "healthy"] {
            assert!(!cycle(&app).contains(word), "{word}");
        }
    }

    #[test]
    fn a_short_traffic_tab_keeps_rates_counters_and_reset() {
        let app = fixture_app();
        for (w, h) in [(80, 24), (120, 24), (100, 20)] {
            let text = crate::ui::render_to_string(&app, w, h);
            assert!(text.contains("RATE"), "{w}x{h}\n{text}");
            assert!(text.contains("COUNTERS"), "{w}x{h}\n{text}");
            assert!(
                text.contains("reset ") || text.contains("baseline starts"),
                "{w}x{h}: the reset row survived\n{text}"
            );
            for line in text.lines() {
                assert!(line.chars().count() <= w as usize, "overflow: {line:?}");
            }
        }
    }
}
