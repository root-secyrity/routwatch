//! The dashboard: seven regions over one time window.
//!
//! Presentation only. Every figure here is derived from `App` on the frame it
//! is drawn, and the two plots (the signal map and the throughput strip) read
//! the same clock: both call `chart::sample_slots`, so one sample cannot land in
//! one column above and another below. The window is fixed
//! (`app::WINDOW_SECS`); what adapts to the width is the width of a cell.
//!
//! A cell holds the worst sample it covers, not the average: a heatmap exists
//! to show the dip, and the average erases exactly that. A cell with no sample
//! is blank, never the neighbour's value and never a colour.
//!
//! The signal map encodes three separate channels: the row's identity (a chip
//! and its label, one fixed cool colour per metric), the magnitude (the bar
//! height on that metric's fixed range) and the state (the cell colour alone).
//! Height and colour both read one normalised value, so a cell cannot be tall
//! and red at the same time.

use crate::app::{App, WINDOW_SECS};
use crate::theme::{contrast, Theme, NONTEXT_FLOOR, RSRP_DOMAIN, RSRQ_DOMAIN, SINR_DOMAIN};
use crate::ui::adapt::{self, PanelSpec};
use crate::ui::chart::slot_of;
use crate::ui::hosts_view::HostRow;
use crate::ui::tabs::{panel, wrap_to_cells};
use crate::ui::widgets::{bitrate, dur, pad, rate_text, rate_tick};
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;
use std::collections::VecDeque;

/// Blank columns between a plot and the statistics field beside it.
pub(crate) const GAP_W: usize = 2;
/// The statistics field: "{min}..{max}  avg {avg}  now {state}". Thirty columns
/// is the widest the format can produce: a three digit negative minimum and
/// maximum ("-140..-140"), the same width average, and the longest state word.
/// A narrower field cuts the state word, which is the one word of the field a
/// reader looks for.
pub(crate) const STATS_W: usize = 30;
/// The gutter of every plot row: " ▍RSRP  ", one blank, the chip, four
/// letters, two blanks. The chip is the identity channel and is drawn even when
/// the row holds no sample.
pub(crate) const GUTTER_W: usize = 8;
/// Left field of a row: the gutter. The throughput rows keep the same field so
/// one sample lands in the same column in both plots.
const LABEL_W: usize = GUTTER_W;

/// The eight heights of the magnitude channel.
const BARS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

/// Identity colours: a metric keeps its chip and label colour on every frame,
/// whatever its readings say. The colours are the panel's own contract, so a
/// palette that leaves the background to the terminal gets them unchanged.
/// SINR is a neutral light grey: a hue far enough from the blue and cyan beside
/// it and from the state colours would read as a state of its own.
const ID_RSRP: Color = Color::Rgb(0x6c, 0xb2, 0xff);
const ID_RSRQ: Color = Color::Rgb(0x31, 0xc8, 0xde);
const ID_SINR: Color = Color::Rgb(0xd0, 0xd4, 0xdc);

/// The chip of one metric on this theme.
///
/// A palette that paints its own panel decides what is legible on it: on
/// `paper` these colours fall under the floor for a colour that carries
/// meaning (the dashboard tests assert it), so there the chip takes a theme
/// slot instead.
/// Each metric has its own slot, because two metrics sharing a colour would
/// lose the channel the chip exists to carry.
pub(crate) fn identity_color(t: &Theme, id: Color, slot: Color) -> Color {
    if !t.paints_bg() {
        return id;
    }
    match contrast(id, t.bg) {
        Some(ratio) if ratio >= NONTEXT_FLOOR => id,
        _ => slot,
    }
}

/// How a width decides what the dashboard can afford.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Mode {
    /// The min/avg/max column beside the map.
    pub stats: bool,
}

/// The window every plot draws, in milliseconds.
const WINDOW_MS: u64 = WINDOW_SECS * 1000;

/// The clock the plots share. A sample is placed by its read time measured
/// back from the newest read on the screen, so every plot on the dashboard
/// puts the same read in the same cell. A ring without one stamp per value
/// (a test filled it by hand) is spaced by the radio tier's cadence instead,
/// the interval the worker reads it at, never the poll interval rounded to
/// a second.
#[derive(Debug, Clone, Copy)]
struct Clock {
    newest_ms: Option<u64>,
    cadence_ms: u64,
}

fn clock(app: &App) -> Clock {
    let newest_ms = [
        (&app.history_at, app.history_dl.len()),
        (&app.history_rsrp_at, app.history_rsrp.len()),
        (&app.history_rsrq_at, app.history_rsrq.len()),
        (&app.history_sinr_at, app.history_sinr.len()),
    ]
    .into_iter()
    .filter(|(at, n)| at.len() == *n)
    .filter_map(|(at, _)| at.iter().max().copied())
    .max();
    Clock {
        newest_ms,
        cadence_ms: app.radio_cadence_ms().max(1),
    }
}

/// Each value of a ring with its age in milliseconds on the shared clock.
fn aged<'a>(
    values: &'a VecDeque<f64>,
    stamps: &'a VecDeque<u64>,
    clock: Clock,
) -> impl Iterator<Item = (u64, f64)> + 'a {
    let stamped = stamps.len() == values.len();
    let n = values.len();
    // A missing read (NaN) keeps its slot for the ages of its neighbours and
    // is dropped here: no plot draws it, as a zero or as anything else.
    values.iter().enumerate().filter_map(move |(i, v)| {
        let age = match clock.newest_ms {
            Some(newest) if stamped => newest.saturating_sub(stamps[i]),
            _ => ((n - 1 - i) as u64).saturating_mul(clock.cadence_ms),
        };
        v.is_finite().then_some((age, *v))
    })
}

/// The cell a sample of that age falls in, or none once it left the window.
/// The one map every plot uses: wrapping a sample across every cell its span
/// touches would draw readings that were never taken.
fn cell_of(age_ms: u64, cells: usize) -> Option<usize> {
    (age_ms < WINDOW_MS).then(|| slot_of(WINDOW_MS - age_ms - 1, WINDOW_MS, cells))
}

/// The cell grid of one plot: every column the width leaves is a cell, and the
/// window is spread over them, so a narrow terminal gets coarser cells instead
/// of a shorter window.
fn grid(width: usize, stats: bool) -> usize {
    let reserve = if stats { GAP_W + STATS_W } else { 0 };
    width.saturating_sub(LABEL_W + reserve).max(4)
}

/// One reading on its metric's fixed range: (bar height 0..7, state 2/1/0).
///
/// This is the only place the map turns a value into a drawing: the height and
/// the state colour both read this one `t`, so they cannot disagree.
fn channel(value: f32, domain: (f32, f32)) -> (usize, u8) {
    let (lo, hi) = domain;
    let span = (hi - lo).max(f32::MIN_POSITIVE);
    let t = ((value - lo) / span).clamp(0.0, 1.0);
    // A reading at the top of the range is the eighth bar, not a ninth one.
    let level = ((t * 8.0).floor() as usize).min(BARS.len() - 1);
    let state = if t < 0.33 {
        0
    } else if t < 0.66 {
        1
    } else {
        2
    };
    (level, state)
}

fn state_word_of(state: u8) -> &'static str {
    match state {
        2 => "good",
        1 => "fair",
        _ => "poor",
    }
}

/// Seconds one cell stands for: the window over the columns it landed on. The
/// legend prints this number, so it can never claim a span the columns do not
/// have.
fn cell_label(cells: usize) -> String {
    let secs = WINDOW_SECS as f64 / cells.max(1) as f64;
    if (secs - secs.round()).abs() < 0.05 {
        format!("1 cell = {}s", secs.round() as u64)
    } else {
        format!("1 cell = {secs:.1}s")
    }
}

/// One series resampled onto the cell grid, worst sample per cell.
fn worst_cells(
    values: &VecDeque<f64>,
    stamps: &VecDeque<u64>,
    clock: Clock,
    cells: usize,
) -> Vec<Option<f32>> {
    let mut out = vec![None; cells];
    if cells == 0 {
        return out;
    }
    for (age, v) in aged(values, stamps, clock) {
        let Some(slot) = cell_of(age, cells) else {
            continue;
        };
        out[slot] = Some(match out[slot] {
            Some(current) => current.min(v as f32),
            None => v as f32,
        });
    }
    out
}

/// A cell index back on the clock: seconds ago from the right edge.
fn age_of(slot: usize, cells: usize) -> u64 {
    (cells.saturating_sub(1 + slot)) as u64 * WINDOW_SECS / cells.max(1) as u64
}

/// The ruler on the cell grid: the ticks are placed over the columns the cells
/// occupy, so a tick sits under the sample it names instead of over the gutter.
fn axis_line(cells: usize) -> String {
    let ticks = super::chart::time_axis_window(cells as u16, WINDOW_SECS, WINDOW_SECS);
    format!("{:LABEL_W$}{ticks}", "")
}

fn inner_rows(area: Rect) -> usize {
    area.height.saturating_sub(2) as usize
}

/// The statistics field of one map row: the range the cells cover, their
/// average, and the state of the newest reading. It is derived from the cells,
/// so it describes what the row draws and nothing else.
fn stats_field(cells: &[Option<f32>], domain: (f32, f32)) -> Option<String> {
    let vals: Vec<f32> = cells.iter().filter_map(|v| *v).collect();
    if vals.is_empty() {
        return None;
    }
    let min = vals.iter().copied().fold(f32::INFINITY, f32::min);
    let max = vals.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let avg = vals.iter().sum::<f32>() / vals.len() as f32;
    let now = cells.iter().rev().find_map(|v| *v)?;
    let (_, state) = channel(now, domain);
    Some(format!(
        "{min:.0}..{max:.0}  avg {avg:.0}  now {}",
        state_word_of(state)
    ))
}

/// The legend of the map, in the widest form that fits: the three channel words
/// are the point of this panel, so they are the last thing dropped, and a word
/// is never cut in half by the panel edge.
fn map_legend(t: &Theme, width: usize, cells: usize, dim: Style, ascii: bool) -> Line<'static> {
    let head = format!(" last {WINDOW_SECS}s · {} · ", cell_label(cells));
    let build = |range_words: &'static str,
                 names: [&'static str; 3],
                 tail: &'static str|
     -> Line<'static> {
        // The legend and the cells read one source, so a word in the legend
        // cannot name a colour the grid never draws.
        let colours = [t.step_color(2), t.step_color(1), t.step_color(0)];
        let mut spans = vec![
            Span::styled(head.clone(), dim),
            Span::styled(super::chart::ascii_row("▁▂▃▄▅▆▇█", ascii), dim),
        ];
        if !range_words.is_empty() {
            spans.push(Span::styled(range_words, dim));
        }
        for (i, name) in names.iter().enumerate() {
            if name.is_empty() {
                continue;
            }
            spans.push(Span::styled(" · ", dim));
            spans.push(Span::styled(*name, Style::default().fg(colours[i])));
        }
        if !tail.is_empty() {
            spans.push(Span::styled(tail, dim));
        }
        Line::from(spans)
    };
    let variants = [
        build(
            " level in its own range",
            ["green good", "amber fair", "red poor"],
            " · blank = no sample",
        ),
        build(
            " level in its own range",
            ["good", "fair", "poor"],
            " · blank = no sample",
        ),
        build(" level", ["good", "fair", "poor"], " · blank"),
        build("", ["good", "fair", "poor"], ""),
    ];
    let mut last = build("", ["good", "fair", "poor"], "");
    for line in variants {
        if line.width() <= width {
            return line;
        }
        last = line;
    }
    last
}

/// ③ SIGNAL MAP: three metrics over the full width, one window, one clock.
pub(crate) fn signal_map(f: &mut Frame, area: Rect, app: &App, mode: Mode) {
    let t = &app.theme;
    let clock = clock(app);
    let width = area.width.saturating_sub(2) as usize;
    let cells = grid(width, mode.stats);
    let rows = inner_rows(area);

    let rsrp = worst_cells(&app.history_rsrp, &app.history_rsrp_at, clock, cells);
    let rsrq = worst_cells(&app.history_rsrq, &app.history_rsrq_at, clock, cells);
    let sinr = worst_cells(&app.history_sinr, &app.history_sinr_at, clock, cells);
    let filled = rsrp.iter().filter(|v| v.is_some()).count();

    let mut lines: Vec<Line> = Vec::new();
    let dim = Style::default().fg(t.dim);
    let legend = if filled == 0 {
        Line::from(Span::styled(
            format!(" waiting for the first sample · {}", cell_label(cells)),
            dim,
        ))
    } else {
        map_legend(t, width, cells, dim, app.graph.is_ascii())
    };
    // A narrow panel drops a metric before it drops the ruler: a metric with no
    // row is honest, an axis with no row is not. RSRQ goes first and SINR
    // second, because alignment is judged on SINR.
    let metrics = if rows >= 6 {
        3
    } else if rows >= 5 {
        2
    } else {
        1
    };
    let show_sinr = metrics >= 2;
    let show_rsrq = metrics >= 3;
    let metric = |label: &'static str,
                  id: Color,
                  domain: (f32, f32),
                  cells: &[Option<f32>]|
     -> Line<'static> {
        // The gutter is the identity channel: it is drawn on every frame, even
        // when the row has no sample and every cell is blank.
        let mut spans = vec![Span::styled(
            format!(" ▍{label}  "),
            Style::default().fg(id),
        )];
        for cell in cells {
            match cell {
                Some(v) => {
                    let (level, state) = channel(*v, domain);
                    spans.push(Span::styled(
                        super::chart::ascii_glyph_if(BARS[level], app.graph.is_ascii()).to_string(),
                        Style::default().fg(t.step_color(state)),
                    ));
                }
                None => spans.push(Span::raw(" ")),
            }
        }
        if mode.stats {
            let field = stats_field(cells, domain)
                .map(|s| s.chars().take(STATS_W).collect::<String>())
                .unwrap_or_default();
            spans.push(Span::styled(
                format!("  {field:<STATS_W$}"),
                Style::default().fg(t.dim),
            ));
        }
        Line::from(spans)
    };
    app.bars.rows(
        area,
        1 + GUTTER_W,
        2 + usize::from(rows >= metrics + 3),
        cells,
        metrics,
    );
    lines.push(legend);
    if rows >= metrics + 3 {
        lines.push(Line::from(""));
    }
    lines.push(metric(
        "RSRP",
        identity_color(t, ID_RSRP, t.accent),
        RSRP_DOMAIN,
        &rsrp,
    ));
    if show_rsrq {
        lines.push(metric(
            "RSRQ",
            identity_color(t, ID_RSRQ, t.value),
            RSRQ_DOMAIN,
            &rsrq,
        ));
    }
    if show_sinr {
        lines.push(metric(
            "SINR",
            identity_color(t, ID_SINR, t.title),
            SINR_DOMAIN,
            &sinr,
        ));
    }
    if rows >= metrics + 4 {
        lines.push(Line::from(""));
    }
    if rows >= metrics + 2 {
        lines.push(Line::from(Span::styled(
            axis_line(cells),
            Style::default().fg(t.dim),
        )));
    }
    if rows >= metrics + 5 {
        if let Some(insight) = insight_line(&rsrp, &sinr, cells) {
            lines.push(Line::from(Span::styled(
                format!(" {insight}"),
                Style::default().fg(t.fg),
            )));
        }
    }
    lines.truncate(rows);
    f.render_widget(
        Paragraph::new(lines).block(panel(format!("SIGNAL MAP · {WINDOW_SECS}s"), t)),
        area,
    );
}

/// The conclusion the samples actually support: the worst reading, how long the
/// SINR sat under zero, and how many separate poor runs there were. Short of
/// samples there is no line, because a window of three readings supports none.
fn insight_line(rsrp: &[Option<f32>], sinr: &[Option<f32>], cells: usize) -> Option<String> {
    let filled = rsrp.iter().filter(|v| v.is_some()).count();
    if filled < 10 {
        return None;
    }
    let (slot, worst) = rsrp
        .iter()
        .enumerate()
        .filter_map(|(i, v)| v.map(|v| (i, v)))
        .fold((0usize, f32::INFINITY), |acc, (i, v)| {
            if v < acc.1 {
                (i, v)
            } else {
                acc
            }
        });
    let age = age_of(slot, cells);
    let below = sinr.iter().filter(|v| v.is_some_and(|v| v < 0.0)).count() as u64 * WINDOW_SECS
        / cells.max(1) as u64;
    let mut dips = 0;
    let mut poor = false;
    for cell in rsrp.iter() {
        let is_poor = cell.is_some_and(|v| v <= -100.0);
        if is_poor && !poor {
            dips += 1;
        }
        poor = is_poor;
    }
    Some(format!(
        "worst {worst:.0} dBm {age}s ago · SINR < 0 for {below}s · {dips} dips"
    ))
}

/// The cells " INC " takes before an incident's own text.
const INC_PREFIX: usize = 5;
/// The cells the time and level prefix of an event row takes.
const EVENT_PREFIX: usize = 14;

/// ⑥ EVENTS / ERRORS: the errors panel folded into one line, the log beside it.
fn events(f: &mut Frame, area: Rect, app: &App, lines_wanted: usize) {
    let t = &app.theme;
    let errors = app.error_log.len();
    let mut warns = 0;
    for e in app.event_log.iter() {
        if matches!(e.level, crate::app::LogLevel::Warn) {
            warns += 1;
        }
    }
    let mut lines: Vec<Line> = vec![Line::from(Span::styled(
        format!(
            " errors {errors} · warnings {warns} · events {}",
            app.event_log.len()
        ),
        Style::default().fg(if errors > 0 { t.danger } else { t.dim }),
    ))];
    let room = lines_wanted.saturating_sub(2);
    if room > 0 {
        lines.push(Line::from(""));
    }
    // The newest incidents first: an incident is why this log reads the way it
    // does. A window, a row count and a confidence, never a cause.
    // The budget is the inner width less the prefix the row actually prints:
    // five cells for an incident, fourteen for an event. A flat subtraction
    // held nine cells back from the incident row and cost it the clause the
    // row exists for.
    let inner_w = area.width.saturating_sub(2) as usize;
    let inc_budget = inner_w.saturating_sub(INC_PREFIX);
    let msg_budget = inner_w.saturating_sub(EVENT_PREFIX);
    let mut left = room.saturating_sub(1);
    for inc in app.incidents.iter().rev().take(2) {
        if left == 0 {
            break;
        }
        let conf = match inc.confidence {
            crate::incidents::Confidence::Low => "low",
            crate::incidents::Confidence::Medium => "med",
            crate::incidents::Confidence::High => "high",
        };
        // An incident line that loses its "no cause" clause has lost the point
        // of being drawn, so a pane too narrow for it wraps rather than cuts.
        let text = format!("{} {}r {conf} · no cause", inc.id, inc.evidence);
        for (i, part) in wrap_to_cells(&text, inc_budget, left.min(2))
            .into_iter()
            .enumerate()
        {
            lines.push(Line::from(vec![
                Span::styled(
                    if i == 0 {
                        " INC ".to_string()
                    } else {
                        " ".repeat(INC_PREFIX)
                    },
                    Style::default().fg(t.warn),
                ),
                Span::styled(part, Style::default().fg(t.warn)),
            ]));
            left -= 1;
        }
    }
    let mut newest = true;
    let mut drawn = 0;
    for entry in app.event_log.iter() {
        if left == 0 {
            break;
        }
        drawn += 1;
        let colour = match entry.level {
            crate::app::LogLevel::Error => t.danger,
            crate::app::LogLevel::Warn => t.warn,
            crate::app::LogLevel::Info => t.fg,
        };
        let word = match entry.level {
            crate::app::LogLevel::Error => "error",
            crate::app::LogLevel::Warn => "warn ",
            crate::app::LogLevel::Info => "info ",
        };
        // Only the newest entry may spend extra rows on its tail: the panel's
        // rows are fixed, so wrapping every entry would hide the older ones
        // altogether.
        let rows = if newest { left.min(3) } else { 1 };
        newest = false;
        for (i, part) in wrap_to_cells(&entry.msg, msg_budget, rows)
            .into_iter()
            .enumerate()
        {
            let head = if i == 0 {
                vec![
                    Span::styled(format!(" {:>5}s ", entry.at), Style::default().fg(t.dim)),
                    Span::styled(format!("{word} "), Style::default().fg(colour)),
                ]
            } else {
                vec![Span::raw(" ".repeat(EVENT_PREFIX))]
            };
            let mut spans = head;
            spans.push(Span::styled(part, Style::default().fg(colour)));
            lines.push(Line::from(spans));
            left -= 1;
        }
    }
    app.panel_counts
        .set(crate::viewers::ListKind::Events, drawn);
    let total = app.event_log.len();
    let title = if drawn < total && app.view == crate::app::View::Full {
        crate::ui::dialog::with_hint(&["EVENTS / ERRORS"], drawn, total, area.width)
    } else {
        "EVENTS / ERRORS".to_string()
    };
    f.render_widget(Paragraph::new(lines).block(panel(title, t)), area);
}

/// The dashboard panels and the columns they take: one column under
/// `DASH_TWO_COL_W`, two up to `DASH_THREE_COL_W`, three on a wide and short
/// body, where stacking would leave the throughput chart a strip.
pub(crate) const DASH_TWO_COL_W: u16 = 130;
pub(crate) const DASH_THREE_COL_W: u16 = 200;
/// A body this tall keeps two columns at any width: the extra rows go to the
/// charts instead of a third column.
pub(crate) const DASH_THREE_COL_MAX_H: u16 = 42;

/// One row of the METRICS table: the newest reading, the spread of the ring
/// behind it and how many samples the ring holds.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MetricRow {
    pub label: &'static str,
    pub now: Option<f64>,
    pub unit: &'static str,
    pub class: Option<crate::radio::QualityClass>,
    pub stats: Option<RingStats>,
    /// Samples behind the spread, and the most the ring keeps.
    pub samples: usize,
    pub capacity: usize,
    /// `r` the router reported it, `n` the Network tab measured it.
    pub src: &'static str,
    /// Said in place of the spread when there is none.
    pub note: Option<String>,
    /// The ring, oldest first, for the trend column.
    pub trend: Vec<f64>,
}

/// The spread of a ring: smallest, nearest-rank median and 95th percentile,
/// largest.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct RingStats {
    pub min: f64,
    pub p50: f64,
    pub p95: f64,
    pub max: f64,
}

/// The spread of `values`, `None` for an empty ring. Non-finite samples are
/// no reading and are left out.
pub(crate) fn ring_stats<'a>(values: impl IntoIterator<Item = &'a f64>) -> Option<RingStats> {
    let mut v: Vec<f64> = values
        .into_iter()
        .copied()
        .filter(|x| x.is_finite())
        .collect();
    if v.is_empty() {
        return None;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    Some(RingStats {
        min: v[0],
        p50: crate::network::stats::nearest_rank_sorted(&v, 50)?,
        p95: crate::network::stats::nearest_rank_sorted(&v, 95)?,
        max: v[v.len() - 1],
    })
}

/// A METRICS row from a ring the poll loop fills. `scale` turns the stored
/// unit into the printed one (bytes per second to Mbps for the rates).
pub(crate) fn metric_row(
    label: &'static str,
    ring: &VecDeque<f64>,
    unit: &'static str,
    scale: f64,
    class: Option<crate::radio::QualityClass>,
) -> MetricRow {
    let trend: Vec<f64> = ring.iter().map(|v| v * scale).collect();
    MetricRow {
        label,
        // A missing newest read is no reading: NOW says n/a rather than
        // repeating an older sample or printing NaN.
        now: trend.last().copied().filter(|v| v.is_finite()),
        unit,
        class,
        stats: ring_stats(&trend),
        samples: trend.iter().filter(|v| v.is_finite()).count(),
        capacity: crate::app::HISTORY,
        src: "r",
        note: None,
        trend,
    }
}

pub(crate) fn metric_rows(app: &App) -> Vec<MetricRow> {
    use crate::radio::{classify_rsrp, classify_rsrq, classify_sinr};
    let sig = app.snap.as_ref().map(|s| &s.signal);
    let mbps = 8.0 / 1e6;
    let mut rows = vec![
        metric_row("↓ rate", &app.history_dl, "Mbps", mbps, None),
        metric_row("↑ rate", &app.history_ul, "Mbps", mbps, None),
        metric_row(
            "SINR",
            &app.history_sinr,
            "dB",
            1.0,
            sig.and_then(|s| s.sinr_db).map(classify_sinr),
        ),
        metric_row(
            "RSRP",
            &app.history_rsrp,
            "dBm",
            1.0,
            sig.and_then(|s| s.rsrp_dbm).map(classify_rsrp),
        ),
        metric_row(
            "RSRQ",
            &app.history_rsrq,
            "dB",
            1.0,
            sig.and_then(|s| s.rsrq_db).map(classify_rsrq),
        ),
    ];
    // `now` is the snapshot's own reading, the one the head line and the other
    // tabs print; a row whose reading is missing now says so instead of
    // repeating an older ring entry.
    let tr = app.snap.as_ref().map(|s| &s.traffic);
    for (row, now) in rows[..2].iter_mut().zip([
        tr.filter(|t| !t.dl_rate_missing)
            .map(|t| t.dl_rate_bytes as f64 * mbps),
        tr.filter(|t| !t.ul_rate_missing)
            .map(|t| t.ul_rate_bytes as f64 * mbps),
    ]) {
        row.now = now;
    }
    for (row, now) in rows[2..].iter_mut().zip([
        sig.and_then(|s| s.sinr_db),
        sig.and_then(|s| s.rsrp_dbm),
        sig.and_then(|s| s.rsrq_db),
    ]) {
        row.now = now.map(f64::from);
    }
    rows.push(MetricRow {
        label: "CQI",
        now: sig.and_then(|s| s.cqi).filter(|c| *c <= 15).map(f64::from),
        unit: "",
        class: None,
        stats: None,
        samples: 0,
        capacity: 0,
        src: "r",
        note: Some("no ring: the newest read only".into()),
        trend: Vec::new(),
    });
    let net = app.net.stats();
    rows.push(if net.attempts == 0 {
        MetricRow {
            label: "latency",
            now: None,
            unit: "ms",
            class: None,
            stats: None,
            samples: 0,
            capacity: 0,
            src: "n",
            note: Some("not measured · tab 4 measures on request".into()),
            trend: Vec::new(),
        }
    } else {
        let trend: Vec<f64> = app.net.visible().iter().filter_map(|s| s.rtt_ms).collect();
        MetricRow {
            label: "latency",
            now: net.current_ms,
            unit: "ms",
            class: None,
            stats: match (net.min_ms, net.p50_ms, net.p95_ms, net.max_ms) {
                (Some(min), Some(p50), Some(p95), Some(max)) => {
                    Some(RingStats { min, p50, p95, max })
                }
                _ => None,
            },
            samples: net.replies as usize,
            capacity: net.attempts as usize,
            src: "n",
            note: (net.replies == 0).then(|| "no reply in the Network window".to_string()),
            trend,
        }
    });
    rows
}

/// A number in a column: one decimal under a hundred, none above.
fn metric_num(v: f64, unit: &str) -> String {
    if unit.is_empty() || unit == "dBm" || v.abs() >= 100.0 {
        format!("{v:.0}")
    } else if unit == "Mbps" {
        format!("{v:.2}")
    } else {
        format!("{v:.1}")
    }
}

/// `values` squeezed or stretched to `cells` bars, each scaled between the
/// smallest and largest value of the row.
fn trend_bars(values: &[f64], cells: usize) -> String {
    if values.is_empty() || cells == 0 {
        return String::new();
    }
    let n = values.len().min(cells);
    // A missing read (NaN) is a gap: it takes no part in the scale and a cell
    // holding only gaps stays blank instead of drawing the floor bar.
    let finite = || values.iter().copied().filter(|v| v.is_finite());
    let lo = finite().fold(f64::INFINITY, f64::min);
    let hi = finite().fold(f64::NEG_INFINITY, f64::max);
    let span = (hi - lo).max(f64::MIN_POSITIVE);
    // A short ring draws one bar per sample, right-aligned: the time axis is
    // never stretched over samples that do not exist.
    let mut out = " ".repeat(cells - n);
    for i in 0..n {
        let a = i * values.len() / n;
        let b = ((i + 1) * values.len() / n).max(a + 1);
        let v = values[a..b]
            .iter()
            .copied()
            .filter(|v| v.is_finite())
            .fold(f64::NEG_INFINITY, f64::max);
        if !v.is_finite() {
            out.push(' ');
            continue;
        }
        let level = (((v - lo) / span) * 7.0).round().clamp(0.0, 7.0) as usize;
        out.push(BARS[level]);
    }
    out
}

const M_NAME: usize = 9;
const M_NUM: usize = 7;

fn metrics_panel(f: &mut Frame, area: Rect, app: &App, rows: &[MetricRow]) {
    let t = &app.theme;
    let w = area.width.saturating_sub(4) as usize;
    let fixed = 2 + M_NAME + M_NUM + 1 + 5 + 6 + 4 * M_NUM + 1;
    let src = w >= fixed + 12 + 9 + 4;
    let reads_w = 9;
    let trend_w = w.saturating_sub(fixed + reads_w + if src { 4 } else { 0 });
    app.bars.rows(
        area,
        2 + fixed,
        2,
        trend_w,
        rows.len().min(area.height.saturating_sub(3) as usize),
    );
    let dim = Style::default().fg(t.dim);
    let head = format!(
        "  {}{} {}{}{}{}{}{} {}{}{}",
        pad("metric", M_NAME),
        rpad_num("now", M_NUM),
        pad("unit", 5),
        pad("class", 6),
        rpad_num("min", M_NUM),
        rpad_num("p50", M_NUM),
        rpad_num("p95", M_NUM),
        rpad_num("max", M_NUM),
        pad("trend", trend_w),
        rpad_num("samples", reads_w),
        if src { " src" } else { "" },
    );
    let mut lines = vec![Line::from(Span::styled(
        crate::ui::tabs::truncate(&head, w),
        dim,
    ))];
    for r in rows {
        let now = r
            .now
            .map_or_else(|| "-".to_string(), |v| metric_num(v, r.unit));
        let class_colour = r.class.map_or(t.dim, |c| t.step_color(c.step()));
        let mut spans = vec![
            Span::styled(
                format!("  {}", pad(r.label, M_NAME)),
                Style::default().fg(t.fg),
            ),
            Span::styled(rpad_num(&now, M_NUM), Style::default().fg(t.value)),
            Span::styled(format!(" {}", pad(r.unit, 5)), dim),
            Span::styled(
                pad(r.class.map_or("", |c| c.word()), 6),
                Style::default().fg(class_colour),
            ),
        ];
        match (&r.stats, &r.note) {
            (Some(s), _) => {
                for v in [s.min, s.p50, s.p95, s.max] {
                    spans.push(Span::styled(
                        rpad_num(&metric_num(v, r.unit), M_NUM),
                        Style::default().fg(t.fg),
                    ));
                }
                spans.push(Span::raw(" "));
                spans.push(Span::styled(
                    super::chart::ascii_row(&trend_bars(&r.trend, trend_w), app.graph.is_ascii()),
                    Style::default().fg(t.accent),
                ));
                spans.push(Span::styled(
                    rpad_num(&format!("{}/{}", r.samples, r.capacity), reads_w),
                    dim,
                ));
            }
            (None, Some(note)) => spans.push(Span::styled(
                format!(
                    " {}",
                    pad(
                        &crate::ui::tabs::truncate(note, 4 * M_NUM + trend_w + reads_w),
                        4 * M_NUM + trend_w + reads_w
                    )
                ),
                dim,
            )),
            (None, None) => spans.push(Span::styled(
                format!(" {}", pad("collecting", 4 * M_NUM + trend_w + reads_w)),
                dim,
            )),
        }
        if src {
            spans.push(Span::styled(format!("  {}", r.src), dim));
        }
        lines.push(Line::from(spans));
    }
    // The time the kept reads span, from their own stamps when every read has
    // one; a ring filled without stamps counts one radio cadence per read.
    let cadence = app.radio_cadence_ms().max(1);
    let stamped = app.history_at.len() == app.history_dl.len();
    let span = match (app.history_at.iter().min(), app.history_at.iter().max()) {
        (Some(first), Some(last)) if stamped => {
            last.saturating_sub(*first).saturating_add(cadence) / 1000
        }
        _ => (app.history_dl.len() as u64).saturating_mul(cadence) / 1000,
    };
    // The latency row is the Network tab's window, not the router ring, so
    // the title names both spans; the source legend goes with its column.
    let word = crate::ui::usage_view::window_word;
    let title = format!(
        "METRICS · router {} · latency {} (Network tab){}",
        word(span),
        word(app.net.seconds()),
        if src {
            " · src r router, n Network"
        } else {
            ""
        }
    );
    f.render_widget(
        Paragraph::new(lines).block(crate::ui::usage_view::boxed(title, t)),
        area,
    );
}

fn rpad_num(s: &str, w: usize) -> String {
    let n = crate::ui::widgets::width_of(s);
    if n >= w {
        s.to_string()
    } else {
        format!("{}{s}", " ".repeat(w - n))
    }
}

/// A band as the firmware names it, with the `B` prefix added only when the
/// firmware sent a bare number.
fn band_word(b: &str) -> String {
    if b.starts_with(|c: char| c.is_ascii_digit()) {
        format!("B{b}")
    } else {
        b.to_string()
    }
}

/// The one line over the panels: the link, the rates, the device count and
/// the budget, each in the words the panels below use.
pub(crate) fn head_line(app: &App, width: usize, all: &[HostRow]) -> Line<'static> {
    let t = &app.theme;
    let Some(s) = app.snap.as_ref() else {
        return Line::from("");
    };
    let dim = Style::default().fg(t.dim);
    let val = Style::default().fg(t.value);
    let live = s.connection.status.to_lowercase().contains("connected")
        && !s.connection.status.to_lowercase().contains("dis");
    let mut pieces: Vec<Vec<Span<'static>>> = Vec::new();
    let mut link = vec![Span::styled(
        " ● ",
        Style::default().fg(if live { t.ok } else { t.warn }),
    )];
    link.push(Span::styled(s.connection.status.to_lowercase(), val));
    link.push(Span::styled(format!(" {}", s.connection.net_type), val));
    if let Some(b) = &s.signal.band {
        link.push(Span::styled(format!(" {}", band_word(b)), val));
    }
    if let Some(p) = s.signal.pci {
        link.push(Span::styled(format!(" PCI {p}"), val));
    }
    // ENDC is the firmware's flag that an NR leg may be added; it is no NR
    // reading, so the line names an NR band only when the snapshot has one.
    match s.signal.nr.as_ref().and_then(|n| n.band.clone()) {
        Some(b) => link.push(Span::styled(format!(" + NR {b}"), val)),
        None if s.connection.endc => link.push(Span::styled(" · ENDC on, no NR reading", dim)),
        None => {}
    }
    pieces.push(link);
    pieces.push(vec![
        Span::styled(
            format!(
                "  ↓{}",
                rate_text(s.traffic.dl_rate_bytes, s.traffic.dl_rate_missing)
            ),
            val,
        ),
        Span::styled(
            format!(
                " ↑{}",
                rate_text(s.traffic.ul_rate_bytes, s.traffic.ul_rate_missing)
            ),
            val,
        ),
    ]);
    let tally = crate::ui::hosts_view::Tally::of(s, all);
    pieces.push(vec![
        Span::styled("  devices ", dim),
        Span::styled(all.len().to_string(), val),
        Span::styled(
            format!(" ({} + {})", tally.wifi_word(), tally.lan_word()),
            dim,
        ),
    ]);
    if let Some(frac) = crate::ui::usage_view::budget_fraction(app, s) {
        pieces.push(vec![
            Span::styled("  budget ", dim),
            Span::styled(format!("{:.0}%", crate::usage::floor_percent(frac, 0)), val),
        ]);
    }
    if let Some(up) = s.device.uptime_secs {
        pieces.push(vec![
            Span::styled("  router up ", dim),
            Span::styled(dur(up), val),
        ]);
    }
    if !app.incidents.is_empty() {
        pieces.push(vec![
            Span::styled("  incidents ", dim),
            Span::styled(app.incidents.len().to_string(), Style::default().fg(t.warn)),
        ]);
    }
    let mut out = Vec::new();
    let mut used = 0;
    for p in pieces {
        let w: usize = p.iter().map(|s| s.width()).sum();
        if used + w > width {
            break;
        }
        used += w;
        out.extend(p);
    }
    Line::from(out)
}

/// The dashboard's device table: the Clients rows, under the dashboard's
/// band filter, with the dashboard cursor.
fn devices_panel(f: &mut Frame, area: Rect, app: &App, all: &[HostRow], rows: &[HostRow]) {
    let t = &app.theme;
    let mut title = match app.snap.as_ref() {
        Some(s) => {
            let tally = crate::ui::hosts_view::Tally::of(s, all);
            format!(
                "DEVICES · {} · {} · {}",
                all.len(),
                tally.wifi_word(),
                tally.lan_word()
            )
        }
        None => format!("DEVICES · {}", all.len()),
    };
    if rows.len() != all.len() {
        title += &format!(" · {} {}", rows.len(), app.dash_filter.name());
    }
    let block =
        crate::ui::usage_view::boxed(title, t).border_type(ratatui::widgets::BorderType::Thick);
    let w = area.width.saturating_sub(4) as usize;
    let sel = (!rows.is_empty()).then(|| app.dash_sel.min(rows.len() - 1));
    let mut lines = crate::ui::hosts_view::table_lines(
        app,
        rows,
        sel,
        w,
        area.height.saturating_sub(2) as usize,
    );
    if rows.is_empty() {
        lines.push(Line::from(Span::styled(
            if all.is_empty() {
                "no device in the lists the router sent"
            } else {
                "no device on this band · f changes the filter"
            },
            Style::default().fg(t.dim),
        )));
    }
    f.render_widget(Paragraph::new(lines).block(block), area);
}

/// What each count on the dashboard counts, and where it comes from.
fn counter_lines(app: &App, width: usize) -> Vec<Line<'static>> {
    let t = &app.theme;
    let Some(s) = app.snap.as_ref() else {
        return Vec::new();
    };
    let dim = Style::default().fg(t.dim);
    let mut rows: Vec<(&str, String, String)> = vec![(
        "session",
        format!(
            "{} · ↓{} ↑{}",
            dur(s.traffic.session_secs),
            crate::ui::widgets::counter_text(s.traffic.session_dl_bytes, s.traffic.session_missing),
            crate::ui::widgets::counter_text(s.traffic.session_ul_bytes, s.traffic.session_missing)
        ),
        "router, this dial".into(),
    )];
    // A set budget keeps its row while the month counter is unread, in the
    // Traffic tab's words, so the row does not come and go with the reads.
    match crate::ui::usage_view::budget_fraction(app, s) {
        Some(frac) => rows.push((
            "budget",
            format!(
                "{:.0}% of {:.0} GiB",
                crate::usage::floor_percent(frac, 0),
                app.budget_gb
            ),
            format!(
                "{} · 3 Traffic",
                crate::ui::usage_view::budget_source_of(app, s)
            ),
        )),
        None if app.budget_gb > 0.0 => rows.push((
            "budget",
            "unknown".into(),
            "until the month counter reads · 3 Traffic".into(),
        )),
        None => {}
    }
    rows.push((
        "watching",
        dur(app.watching_secs()),
        "this routwatch run".into(),
    ));
    let speed = match (&app.speed, crate::history::latest_saved(&app.history)) {
        (Some(r), _) => (
            format!("↓{} ↑{}", bitrate(r.download_bps), bitrate(r.upload_bps)),
            "this run · a test, not the live rate".to_string(),
        ),
        (None, Some(e)) => (
            format!("↓{} ↑{}", bitrate(e.download_bps), bitrate(e.upload_bps)),
            format!(
                "test of {} · not live",
                crate::signal_history::local_stamp(e.started_unix)
            ),
        ),
        (None, None) => (
            "no test recorded".to_string(),
            "T on tab 4 (Network) runs one".to_string(),
        ),
    };
    rows.push(("speed", speed.0, speed.1));
    let value_w = rows
        .iter()
        .map(|r| crate::ui::widgets::width_of(&r.1))
        .max()
        .unwrap_or(0)
        .min(width.saturating_sub(10));
    let source_w = rows
        .iter()
        .map(|r| crate::ui::widgets::width_of(&r.2))
        .max()
        .unwrap_or(0);
    // A column too narrow for value and source side by side puts the source on
    // its own row under the value, so neither is cut.
    let stacked = value_w + 12 + source_w > width;
    let mut out = Vec::new();
    for (label, value, source) in rows {
        let value = Span::styled(
            pad(&crate::ui::tabs::truncate(&value, value_w), value_w + 2),
            Style::default().fg(t.value),
        );
        if stacked {
            out.push(Line::from(vec![Span::styled(pad(label, 10), dim), value]));
            out.push(Line::from(Span::styled(
                format!(
                    "{}{}",
                    " ".repeat(10),
                    crate::ui::tabs::truncate(&source, width.saturating_sub(10))
                ),
                dim,
            )));
        } else {
            out.push(Line::from(vec![
                Span::styled(pad(label, 10), dim),
                value,
                Span::styled(source, dim),
            ]));
        }
    }
    out
}

fn counters_panel(f: &mut Frame, area: Rect, app: &App) {
    let t = &app.theme;
    let lines = counter_lines(app, area.width.saturating_sub(4) as usize);
    f.render_widget(
        Paragraph::new(lines).block(crate::ui::usage_view::boxed(
            "COUNTERS · what each number counts".into(),
            t,
        )),
        area,
    );
}

/// Where each dashboard panel landed; `None` when the body had no room.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DashAreas {
    pub head: Option<Rect>,
    pub metrics: Option<Rect>,
    pub devices: Option<Rect>,
    pub events: Option<Rect>,
    pub counters: Option<Rect>,
    pub fresh: Option<Rect>,
    pub tput: Option<Rect>,
    pub radio: Option<Rect>,
    /// 1, 2 or 3.
    pub columns: u8,
}

impl DashAreas {
    /// Whether this layout draws every panel `other` draws, the radio history
    /// under the map included.
    fn covers(&self, other: &DashAreas) -> bool {
        let drawn = |a: &DashAreas| {
            [
                a.metrics.is_some(),
                a.devices.is_some(),
                a.events.is_some(),
                a.counters.is_some(),
                a.fresh.is_some(),
                a.tput.is_some(),
                a.radio.is_some(),
                a.radio
                    .is_some_and(|r| r.height >= MAP_ROWS + HISTORY_MIN_ROWS),
            ]
        };
        drawn(self).iter().zip(drawn(other)).all(|(s, o)| *s || !o)
    }
}

/// Rows each content-bound panel wants.
#[derive(Clone, Copy)]
pub(crate) struct DashNeeds<'a> {
    pub metrics: u16,
    pub devices: u16,
    pub events: u16,
    /// Rows COUNTERS needs at a panel width: a narrow column stacks its
    /// sources under the values.
    pub counters: &'a dyn Fn(u16) -> u16,
    pub fresh: u16,
}

fn spec(min: u16, pref: u16, max: Option<u16>, grow: u16, prio: u8, optional: bool) -> PanelSpec {
    PanelSpec {
        min,
        pref: pref.max(min),
        max,
        grow,
        prio,
        optional,
    }
}

pub(crate) fn dash_layout(area: Rect, n: DashNeeds) -> DashAreas {
    if area.height == 0 || area.width == 0 {
        return DashAreas::default();
    }
    let head = Rect { height: 1, ..area };
    let body = Rect {
        y: area.y + 1,
        height: area.height - 1,
        ..area
    };
    let metrics = spec(n.metrics.min(6), n.metrics, Some(n.metrics), 0, 0, false);
    let devices = spec(4, n.devices.min(8), Some(n.devices), 1, 1, false);
    let events = spec(3, n.events.min(8), Some(n.events), 1, 2, false);
    let counters = |w: u16| {
        // All rows or none: a cut list would hide which count is missing.
        let need = (n.counters)(w);
        spec(need, need, Some(need), 0, 3, true)
    };
    let fresh = spec(n.fresh, n.fresh, Some(n.fresh), 0, 4, true);
    let tput = spec(7, 10, None, 3, 3, true);
    let radio = spec(6, MAP_ROWS, None, 2, 5, true);
    let rows = |r: Option<Rect>| r.map_or(0, |r| r.height);
    let three = || {
        let mut a = DashAreas {
            head: Some(head),
            columns: 3,
            ..DashAreas::default()
        };
        let c = adapt::cols(
            body,
            &[
                spec(80, 86, None, 2, 0, false),
                spec(52, 60, Some(96), 1, 1, false),
                spec(50, 50, None, 3, 2, true),
            ],
            1,
        );
        if let Some(r) = c[0] {
            let v = with_radio(r, [metrics, events, radio], 2);
            (a.metrics, a.events, a.radio) = (v[0], v[1], v[2]);
        }
        if let Some(r) = c[1] {
            let v = phased(r, [devices, counters(r.width), fresh], &[0], &[1, 2]);
            (a.devices, a.counters, a.fresh) = (v[0], v[1], v[2]);
        }
        a.tput = c[2];
        a
    };
    let two = || {
        let mut a = DashAreas {
            head: Some(head),
            columns: 2,
            ..DashAreas::default()
        };
        let c = adapt::cols(
            body,
            &[
                spec(80, 92, None, 1, 0, false),
                spec(48, 60, None, 1, 1, false),
            ],
            1,
        );
        if let Some(r) = c[0] {
            let v = with_radio(r, [metrics, events, fresh, radio], 3);
            (a.metrics, a.events, a.fresh, a.radio) = (v[0], v[1], v[2], v[3]);
        }
        if let Some(r) = c[1] {
            let v = phased(r, [devices, counters(r.width), tput], &[0], &[1, 2]);
            (a.devices, a.counters, a.tput) = (v[0], v[1], v[2]);
        }
        a
    };
    // One column, the map right above THROUGHPUT so the two time axes line
    // up. The history under the map comes last, once both lists show
    // everything.
    let one = || {
        let mut a = DashAreas {
            head: Some(head),
            columns: 1,
            ..DashAreas::default()
        };
        // The smallest THROUGHPUT that still draws both directions and the
        // axis, so the chart comes in soon after the map instead of leaving
        // those rows blank.
        let tput = PanelSpec {
            prio: 4,
            min: 5,
            pref: 7,
            ..tput
        };
        let mut c = counters(body.width);
        c.prio = 5;
        let mut specs = [
            metrics,
            devices,
            spec(
                3,
                n.events.min(5 + NEWEST_WRAP_ROWS),
                Some(n.events),
                4,
                2,
                false,
            ),
            spec(6, MAP_ROWS, Some(MAP_ROWS), 0, 3, true),
            tput,
            c,
            PanelSpec { prio: 6, ..fresh },
        ];
        let mut v = phased(body, specs, &[1, 2], &[3, 4, 5, 6]);
        let complete = |v: &[Option<Rect>]| {
            v.iter().all(Option::is_some) && rows(v[1]) >= n.devices && rows(v[2]) >= n.events
        };
        if complete(&v) {
            specs[3] = PanelSpec { prio: 3, ..radio };
            let tall = with_radio(body, specs, 3);
            if complete(&tall) {
                v = tall;
            }
        }
        (
            a.metrics, a.devices, a.events, a.radio, a.tput, a.counters, a.fresh,
        ) = (v[0], v[1], v[2], v[3], v[4], v[5], v[6]);
        a
    };
    if body.width >= DASH_THREE_COL_W {
        let wide = three();
        if body.height < DASH_THREE_COL_MAX_H {
            return wide;
        }
        // A taller body takes two columns only once they draw everything the
        // three do and list as many devices and events: a long event list
        // would otherwise take the rows the radio history needs, and a taller
        // terminal would show less.
        let tall = two();
        let keeps_rows =
            rows(tall.devices) >= rows(wide.devices) && rows(tall.events) >= rows(wide.events);
        if tall.covers(&wide) && keeps_rows {
            tall
        } else {
            wide
        }
    } else if body.width >= DASH_TWO_COL_W {
        two()
    } else {
        one()
    }
}

/// Fits one column so a taller column never shows less. The optional panels
/// at `order` come in one at a time, in that order, while every list at
/// `lists` holds its preferred rows: a panel that entered beside a list
/// still growing would take that list's rows, and one more terminal row
/// would show fewer devices or events. The lists grow past their preferred
/// rows, to their own `max` and by their own weight, once every optional
/// panel is in.
fn phased<const N: usize>(
    area: Rect,
    specs: [PanelSpec; N],
    lists: &[usize],
    order: &[usize],
) -> Vec<Option<Rect>> {
    let height = |r: Option<Rect>| r.map_or(0, |r| r.height);
    let mut held = specs;
    for &i in lists {
        held[i] = PanelSpec { grow: 0, ..held[i] }.up_to(Some(held[i].pref));
    }
    let mut v = adapt::rows(area, &held, 0);
    loop {
        let first_out = order.iter().position(|&i| v[i].is_none());
        let late = first_out.and_then(|p| {
            order[p + 1..]
                .iter()
                .rev()
                .copied()
                .find(|&i| v[i].is_some())
        });
        let short = lists.iter().any(|&i| height(v[i]) < held[i].pref);
        let drop = match late {
            Some(i) => i,
            None if short => match order.iter().rev().copied().find(|&i| v[i].is_some()) {
                Some(i) => i,
                None => break,
            },
            None => break,
        };
        // An optional panel larger than any column is dropped by the fit.
        held[drop].min = u16::MAX;
        v = adapt::rows(area, &held, 0);
    }
    if order.iter().all(|&i| v[i].is_some()) {
        let mut grown = held;
        for &i in lists {
            grown[i] = specs[i];
        }
        let grown = adapt::rows(area, &grown, 0);
        if order.iter().all(|&i| grown[i].is_some()) {
            v = grown;
        }
    }
    v
}

/// Places one column holding the radio panel at `radio`. A height between the
/// map and the map plus its history would only pad the map with blank rows, so
/// the panel is refitted at the map's own height and the rows go elsewhere.
fn with_radio<const N: usize>(
    area: Rect,
    mut specs: [PanelSpec; N],
    radio: usize,
) -> Vec<Option<Rect>> {
    let v = adapt::rows(area, &specs, 0);
    match v[radio] {
        Some(r) if r.height > MAP_ROWS && r.height < MAP_ROWS + HISTORY_MIN_ROWS => {
            specs[radio] = specs[radio].up_to(Some(MAP_ROWS));
            adapt::rows(area, &specs, 0)
        }
        _ => v,
    }
}

/// Rows the newest event may wrap onto: it is the one a reader is looking at,
/// so it keeps its tail.
const NEWEST_WRAP_ROWS: u16 = 2;

fn dash_needs(app: &App, devices: usize) -> (u16, u16, u16, u16) {
    let events =
        (app.incidents.len().min(2) + app.event_log.len() + 2) as u16 + 2 + NEWEST_WRAP_ROWS;
    (
        7 + 3,
        devices.max(1) as u16 + 3,
        events.max(4),
        crate::ui::device_view::freshness_rows(app).len() as u16 + 2,
    )
}

/// Rows the signal map draws; a taller radio panel puts the history under it.
pub(crate) const MAP_ROWS: u16 = 10;
/// The fewest rows worth giving the radio history under the map.
pub(crate) const HISTORY_MIN_ROWS: u16 = 6;

/// One rate series resampled onto the cell grid, peak sample per cell.
fn peak_cells(
    values: &VecDeque<f64>,
    stamps: &VecDeque<u64>,
    clock: Clock,
    cells: usize,
) -> Vec<Option<f64>> {
    let mut out = vec![None; cells];
    if cells == 0 {
        return out;
    }
    for (age, v) in aged(values, stamps, clock) {
        let Some(slot) = cell_of(age, cells) else {
            continue;
        };
        out[slot] = Some(match out[slot] {
            Some(current) => current.max(v),
            None => v,
        });
    }
    out
}

/// `rows` lines of solid columns over the cell grid, top line first. A cell
/// with no sample stays blank. On a quantity scale (`quantity`, a rate from
/// zero) a measured zero draws the zero mark; on a level scale the lowest
/// value of the window keeps the floor bar.
fn grid_columns(
    cells: &[Option<f64>],
    (lo, hi): (f64, f64),
    rows: usize,
    quantity: bool,
) -> Vec<String> {
    let top = (hi - lo).max(f64::MIN_POSITIVE);
    let draw = if quantity {
        crate::ui::usage_view::column
    } else {
        crate::ui::usage_view::level_column
    };
    let cols: Vec<Vec<char>> = cells
        .iter()
        .map(|c| match c {
            Some(v) => draw(v - lo, top, rows),
            None => vec![' '; rows],
        })
        .collect();
    (0..rows)
        .map(|r| cols.iter().map(|c| c[r]).collect())
        .collect()
}

/// Splits `bands` plot rows between two series, the first taking the larger
/// share and the second keeping at least one row while there are two.
fn split_rows(bands: usize) -> (usize, usize, bool) {
    super::chart::split_even(bands)
}

/// The dim rule between two stacked plots of one panel: it spans the plot
/// columns only, so the gutter labels and the statistics field stay clear.
fn separator(cells: usize, ascii: bool, dim: Style) -> Line<'static> {
    Line::from(Span::styled(
        format!(
            "{:LABEL_W$}{}",
            "",
            if ascii { "-" } else { "─" }.repeat(cells)
        ),
        dim,
    ))
}

/// One time plot of the dashboard: a gutter, the cells of the map's grid and,
/// when the map shows one, a statistics field, so a sample sits in the same
/// column as in the signal map at the same panel width.
#[allow(clippy::too_many_arguments)]
fn grid_plot(
    lines: &mut Vec<Line<'static>>,
    gutter: [String; 2],
    mid: &[(usize, String)],
    stats: &[String],
    rows: &[String],
    colour: Color,
    (mode, ascii): (Mode, bool),
    dim: Style,
) {
    // A value scale puts its guides on the rows it labels, so every guide
    // names a value; a plot without one keeps the geometric guides.
    let chart = |width| {
        let c = super::chart::UnifiedChart::new(width, rows.len());
        if mid.is_empty() {
            c
        } else {
            c.with_rows(mid.iter().map(|m| m.0))
        }
    };
    for (r, row) in rows.iter().enumerate() {
        let label = match r {
            0 => gutter[0].clone(),
            _ if r + 1 == rows.len() => gutter[1].clone(),
            _ => mid
                .iter()
                .find(|m| m.0 == r)
                .map(|m| m.1.clone())
                .unwrap_or_default(),
        };
        let mut spans = vec![Span::styled(pad(&label, LABEL_W), dim)];
        spans.extend(chart(row.chars().count()).band(row, r, colour, dim, ascii));
        if mode.stats {
            let field = stats.get(r).map(String::as_str).unwrap_or("");
            spans.push(Span::styled(
                format!("  {:<STATS_W$}", crate::ui::tabs::truncate(field, STATS_W)),
                dim,
            ));
        }
        lines.push(Line::from(spans));
    }
}

/// THROUGHPUT on the dashboard: download and upload over the signal map's
/// window and grid, each series to its own round ceiling in bits per second,
/// with NOW, AVG and PEAK beside the plot when the map shows its statistics
/// and NOW in the title when it does not.
pub(crate) fn dash_throughput(f: &mut Frame, area: Rect, app: &App) {
    let t = &app.theme;
    let dim = Style::default().fg(t.dim);
    let width = area.width.saturating_sub(2) as usize;
    let mode = Mode {
        stats: area.width >= 110,
    };
    let cells = grid(width, mode.stats);
    let rows = inner_rows(area);
    let clock = clock(app);
    let dl = peak_cells(&app.history_dl, &app.history_at, clock, cells);
    let ul = peak_cells(&app.history_ul, &app.history_at, clock, cells);
    let figs = [
        crate::ui::usage_view::rate_figures(app, &app.history_dl, WINDOW_SECS),
        crate::ui::usage_view::rate_figures(app, &app.history_ul, WINDOW_SECS),
    ];
    let filled = dl.iter().filter(|v| v.is_some()).count();
    let mut lines: Vec<Line> = Vec::new();
    if filled == 0 || rows < 3 {
        lines.push(Line::from(Span::styled(
            " waiting for the first sample",
            dim,
        )));
    } else {
        let (dl_rows, ul_rows, sep) = split_rows(rows - 1);
        for (i, (series, n, arrow, colour)) in
            [(&dl, dl_rows, "↓", t.ok), (&ul, ul_rows, "↑", t.accent)]
                .into_iter()
                .enumerate()
        {
            if n == 0 {
                continue;
            }
            if sep && !lines.is_empty() {
                lines.push(separator(cells, app.graph.is_ascii(), dim));
            }
            let peak = series.iter().flatten().copied().fold(0.0, f64::max);
            // Zero-based: a rate is a quantity, so its bar starts at nothing,
            // and the top is a round value in the unit the gutter prints.
            let top_bits = super::chart::nice_ceiling(peak * 8.0);
            let plot = grid_columns(series, (0.0, top_bits / 8.0), n, true);
            let mid: Vec<(usize, String)> = if top_bits > 0.0 {
                super::chart::value_ticks(top_bits, n)
                    .into_iter()
                    .map(|(r, v)| (r, format!("  {}", rate_tick(v))))
                    .collect()
            } else {
                Vec::new()
            };
            app.bars.band(area, 1 + LABEL_W, 1 + lines.len(), cells, n);
            let fig = &figs[i];
            grid_plot(
                &mut lines,
                [format!(" {arrow} {}", rate_tick(top_bits)), "  0".into()],
                &mid,
                &if n >= 3 {
                    vec![
                        format!("{arrow} now  {}", fig.now),
                        format!("  avg  {}", fig.avg),
                        format!("  peak {}", fig.peak),
                    ]
                } else {
                    // Two rows: AVG and PEAK share the second.
                    vec![
                        format!("{arrow} now  {}", fig.now),
                        format!("  avg {} pk {}", fig.avg, fig.peak),
                    ]
                },
                &plot,
                colour,
                (mode, app.graph.is_ascii()),
                dim,
            );
        }
        lines.push(Line::from(Span::styled(axis_line(cells), dim)));
    }
    lines.truncate(rows);
    let title = if mode.stats {
        format!("THROUGHPUT · {WINDOW_SECS}s · bit/s · each band to its own scale")
    } else {
        format!(
            "THROUGHPUT · {WINDOW_SECS}s · bit/s · ↓ {} ↑ {}",
            figs[0].now, figs[1].now
        )
    };
    f.render_widget(Paragraph::new(lines).block(panel(title, t)), area);
}

/// SINR and RSRP as solid columns over the signal map's window and grid, each
/// to its own observed range, worst read per cell: the map's three rows, told
/// with height.
fn radio_history(f: &mut Frame, area: Rect, app: &App, mode: Mode) {
    let t = &app.theme;
    let dim = Style::default().fg(t.dim);
    let width = area.width.saturating_sub(2) as usize;
    let cells = grid(width, mode.stats);
    let rows = inner_rows(area);
    let clock = clock(app);
    let sinr: Vec<Option<f64>> = worst_cells(&app.history_sinr, &app.history_sinr_at, clock, cells)
        .into_iter()
        .map(|v| v.map(f64::from))
        .collect();
    let rsrp: Vec<Option<f64>> = worst_cells(&app.history_rsrp, &app.history_rsrp_at, clock, cells)
        .into_iter()
        .map(|v| v.map(f64::from))
        .collect();
    let filled = sinr.iter().filter(|v| v.is_some()).count();
    let mut lines: Vec<Line> = Vec::new();
    if filled == 0 || rows < 3 {
        lines.push(Line::from(Span::styled(
            " waiting for the first sample",
            dim,
        )));
    } else {
        let (sinr_rows, rsrp_rows, sep) = split_rows(rows - 1);
        for (series, n, name, unit, colour) in [
            (
                &sinr,
                sinr_rows,
                "SINR",
                "dB",
                identity_color(t, ID_SINR, t.title),
            ),
            (
                &rsrp,
                rsrp_rows,
                "RSRP",
                "dBm",
                identity_color(t, ID_RSRP, t.accent),
            ),
        ] {
            if n == 0 {
                continue;
            }
            if sep && !lines.is_empty() {
                lines.push(separator(cells, app.graph.is_ascii(), dim));
            }
            let lo = series
                .iter()
                .flatten()
                .copied()
                .fold(f64::INFINITY, f64::min);
            let hi = series
                .iter()
                .flatten()
                .copied()
                .fold(f64::NEG_INFINITY, f64::max);
            let plot = grid_columns(series, (lo, hi), n, false);
            app.bars.band(area, 1 + LABEL_W, 1 + lines.len(), cells, n);
            grid_plot(
                &mut lines,
                [format!(" {name}"), format!(" {lo:.0}")],
                &[],
                &[
                    format!("{lo:.0}..{hi:.0} {unit}"),
                    "worst read per cell".into(),
                ],
                &plot,
                colour,
                (mode, app.graph.is_ascii()),
                dim,
            );
        }
        lines.push(Line::from(Span::styled(axis_line(cells), dim)));
    }
    lines.truncate(rows);
    f.render_widget(
        Paragraph::new(lines).block(panel(
            format!("RADIO · SINR dB · RSRP dBm · {WINDOW_SECS}s · height in each own range"),
            t,
        )),
        area,
    );
}

/// The radio panel: the signal map, and the SINR / RSRP history under it once
/// the panel has rows to spare for one.
pub(crate) fn radio_panel(f: &mut Frame, area: Rect, app: &App) {
    let mode = Mode {
        stats: area.width >= 110,
    };
    if area.height < MAP_ROWS + HISTORY_MIN_ROWS {
        signal_map(f, area, app, mode);
        return;
    }
    let map = Rect {
        height: MAP_ROWS,
        ..area
    };
    let rest = Rect {
        y: area.y + MAP_ROWS,
        height: area.height - MAP_ROWS,
        ..area
    };
    signal_map(f, map, app, mode);
    radio_history(f, rest, app, mode);
}

/// The dashboard body: a head line, then METRICS, DEVICES, EVENTS, COUNTERS,
/// FRESHNESS, THROUGHPUT and the signal map, placed by `adapt` in one, two or
/// three columns.
pub fn dashboard(f: &mut Frame, area: Rect, app: &App) {
    let t = &app.theme;
    if app.snap.is_none() {
        crate::ui::tabs::collecting(f, area, "DASHBOARD", t);
        return;
    }
    // Every panel below reads the same device rows; they are built once a frame.
    let all = crate::ui::hosts_view::all_host_rows(app);
    let rows = crate::ui::hosts_view::dash_rows_of(app, &all);
    let (metrics, devices, events_need, fresh) = dash_needs(app, rows.len());
    let counters = |w: u16| counter_lines(app, w.saturating_sub(4) as usize).len() as u16 + 2;
    let a = dash_layout(
        area,
        DashNeeds {
            metrics,
            devices,
            events: events_need,
            counters: &counters,
            fresh,
        },
    );
    if let Some(r) = a.head {
        f.render_widget(Paragraph::new(head_line(app, r.width as usize, &all)), r);
    }
    if let Some(r) = a.metrics {
        metrics_panel(f, r, app, &metric_rows(app));
    }
    if let Some(r) = a.devices {
        devices_panel(f, r, app, &all, &rows);
    }
    if let Some(r) = a.events {
        // `events` spends one row on its count line and one on a spacer.
        events(f, r, app, r.height.saturating_sub(1) as usize);
    }
    if let Some(r) = a.counters {
        counters_panel(f, r, app);
    }
    if let Some(r) = a.fresh {
        crate::ui::device_view::freshness_panel(f, r, app);
    }
    if let Some(r) = a.tput {
        dash_throughput(f, r, app);
    }
    if let Some(r) = a.radio {
        radio_panel(f, r, app);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_app() -> App {
        App::new(
            crate::theme::Theme::get("terminal"),
            crate::theme::GraphStyle::Braille,
            crate::app::View::Full,
            0,
            2000,
        )
    }

    #[test]
    fn one_sample_lands_in_the_same_column_above_and_below() {
        let mut app = test_app();
        for i in 0..40u64 {
            app.history_dl.push_back(i as f64 * 1000.0);
            app.history_rsrp.push_back(-80.0 - i as f64);
        }
        let cells = grid(100, true);
        let clock = clock(&app);
        let dl = peak_cells(&app.history_dl, &app.history_at, clock, cells);
        let rsrp = worst_cells(&app.history_rsrp, &app.history_rsrp_at, clock, cells);
        let a = dl.iter().position(|v| v.is_some()).unwrap();
        let b = rsrp.iter().position(|v| v.is_some()).unwrap();
        assert_eq!(a, b);
    }

    /// `n` reads `step_ms` apart ending at `end`, every ring stamped, the
    /// radio rings skipping the reads `skip` names as a ring does when a
    /// value is out of range.
    fn stamped(n: u64, step_ms: u64, end: u64, skip: impl Fn(u64) -> bool) -> App {
        let mut app = test_app();
        for i in 0..n {
            let at = end - (n - 1 - i) * step_ms;
            app.history_dl.push_back(1_000.0 + i as f64);
            app.history_ul.push_back(100.0);
            app.history_at.push_back(at);
            if !skip(i) {
                app.history_rsrp.push_back(-90.0 - (i % 7) as f64);
                app.history_rsrp_at.push_back(at);
                app.history_sinr.push_back(5.0);
                app.history_sinr_at.push_back(at);
            }
        }
        app
    }

    fn first_filled<T>(cells: &[Option<T>]) -> usize {
        cells.iter().position(Option::is_some).unwrap()
    }

    #[test]
    fn the_window_is_measured_time_not_a_sample_count() {
        let cells = 120;
        // 120 s of reads fill the right half of the 240 s window whatever the
        // interval: the window is time, and the count of samples follows it.
        for step in [600, 1000, 2000] {
            let n = 120_000 / step;
            let app = stamped(n, step, 10_000_000, |_| false);
            let c = clock(&app);
            let dl = peak_cells(&app.history_dl, &app.history_at, c, cells);
            let rsrp = worst_cells(&app.history_rsrp, &app.history_rsrp_at, c, cells);
            let first = first_filled(&dl);
            assert!(
                (cells / 2 - 1..=cells / 2).contains(&first),
                "{step} ms: first drawn cell {first} of {cells}"
            );
            assert_eq!(first, first_filled(&rsrp), "{step} ms: one clock");
            assert!(
                dl[cells - 1].is_some(),
                "{step} ms: the newest read is at now"
            );
        }
        // 480 reads 600 ms apart are 288 s: the oldest 48 s fall off the left.
        let app = stamped(480, 600, 10_000_000, |_| false);
        let c = clock(&app);
        let kept = aged(&app.history_dl, &app.history_at, c)
            .filter(|(age, _)| cell_of(*age, cells).is_some())
            .count();
        assert_eq!(kept, 400, "240 s / 0.6 s");
    }

    #[test]
    fn a_late_read_leaves_a_gap_and_the_plots_keep_one_column_per_read() {
        let cells = 240;
        // Reads 1 s apart, then nothing for 60 s, then reads again: the minute
        // the poll lost is a blank span, not a slide of the older reads.
        let mut app = test_app();
        let mut at = 1_000_000u64;
        for i in 0..120u64 {
            at += if i == 60 { 61_000 } else { 1_000 };
            app.history_dl.push_back(1_000.0);
            app.history_ul.push_back(1_000.0);
            app.history_at.push_back(at);
            // The radio ring loses every third read to an out-of-range value.
            if i % 3 != 0 {
                app.history_sinr.push_back(3.0);
                app.history_sinr_at.push_back(at);
            }
        }
        let c = clock(&app);
        let dl = peak_cells(&app.history_dl, &app.history_at, c, cells);
        let sinr = worst_cells(&app.history_sinr, &app.history_sinr_at, c, cells);
        let blank = dl
            .iter()
            .rev()
            .skip_while(|v| v.is_some())
            .take_while(|v| v.is_none())
            .count();
        assert!(
            (59..=61).contains(&blank),
            "a 60 s hole, found {blank} cells"
        );
        // Every radio read sits in the cell of the rate read taken with it.
        for (slot, v) in sinr.iter().enumerate() {
            if v.is_some() {
                assert!(
                    dl[slot].is_some(),
                    "SINR in cell {slot} without its rate read"
                );
            }
        }
        assert!(
            sinr.iter().filter(|v| v.is_some()).count() < dl.iter().filter(|v| v.is_some()).count(),
            "the skipped radio reads stay blank"
        );
    }

    #[test]
    fn an_unstamped_ring_is_spaced_by_the_radio_cadence() {
        // A ring filled without stamps falls back to the cadence the worker
        // reads the radio tier at: 600 ms here, not one second per sample.
        let mut app = App::new(
            crate::theme::Theme::get("terminal"),
            crate::theme::GraphStyle::Braille,
            crate::app::View::Full,
            0,
            600,
        );
        for _ in 0..200 {
            app.history_dl.push_back(1.0);
        }
        let c = clock(&app);
        assert_eq!(c.newest_ms, None);
        let dl = peak_cells(&app.history_dl, &app.history_at, c, 240);
        // 200 x 0.6 s = 120 s: the right half.
        assert_eq!(first_filled(&dl), 120);
    }
}
