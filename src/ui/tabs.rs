//! The nine tab bodies, plus the Lite and Dense views.
//!
//! Every panel is built from `App` only; nothing here touches the network, which
//! is what makes the render tests possible.

use crate::align::{AlignView, Direction, ALIGN_WINDOW_SECS};
use crate::app::{App, View};
use crate::model::Snapshot;
use crate::theme::Theme;
use crate::ui::active_text_colour;
use crate::ui::widgets::{
    bar, bitrate, bps, bytes, dur, kv, opt_f, opt_s, pad, title_style, width_of,
};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear, Paragraph, Wrap};
use ratatui::Frame;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// `s` cut to `n` cells with `…` as the last one; empty when `n` is 0, so
/// the result never takes more cells than it was given.
pub(crate) fn truncate(s: &str, n: usize) -> String {
    if width_of(s) <= n {
        return s.to_string();
    }
    if n == 0 {
        return String::new();
    }
    let mut out = String::new();
    let mut w = 0usize;
    let room = n - 1;
    for (g, cw) in crate::ui::widgets::graphemes(s) {
        if w + cw > room {
            break;
        }
        out.push_str(&g);
        w += cw;
    }
    out + "…"
}

/// Display cells the long form of a tab's too small notice needs: the widest
/// of them is "terminal too small for gauges - press V". A notice is the one
/// line a reader has left when a tab cannot draw itself, so below this budget
/// the short form is printed whole instead of the long one cut.
pub(crate) const NOTICE_MIN_W: usize = 39;

/// The short form, which has to hold inside the panel border on the 24x6 floor.
const NOTICE_SHORT: &str = "too small - press V";

/// What a tab says when it has no room to draw itself. `budget` is the cells
/// the text may use, which is the panel interior where the notice sits inside a
/// border. Both tabs switch at the same width so the floor is one rule.
pub(crate) fn size_notice(tab: &str, budget: usize) -> String {
    if budget >= NOTICE_MIN_W {
        format!("terminal too small for {tab} - press V")
    } else {
        NOTICE_SHORT.to_string()
    }
}

/// A long line as the rows it needs, counted in display cells and capped at
/// `rows`: the last row carries the ellipsis when there is still text left, so
/// a wrap that runs out of room says so the way a truncation does.
///
/// Cells, not characters: a CJK or emoji message counts two per glyph, and a
/// wrap that counted characters would draw past the panel it was given. The
/// width is clamped to at least one cell and the loop always consumes a
/// character, because the guards that render every tab at twenty four columns
/// drive these budgets to zero and a wrap that cannot finish there hangs the
/// whole suite instead of failing one test.
pub(crate) fn wrap_to_cells(s: &str, n: usize, rows: usize) -> Vec<String> {
    if rows == 0 {
        return Vec::new();
    }
    let n = n.max(1);
    if UnicodeWidthStr::width(s) <= n {
        return vec![s.to_string()];
    }
    if rows == 1 {
        // One row allowed is a truncation: the caller gets the ellipsis, not a
        // second row it has no space for.
        return vec![truncate(s, n)];
    }
    let chars: Vec<char> = s.chars().collect();
    let mut out: Vec<String> = Vec::new();
    let mut line = String::new();
    let mut w = 0usize;
    let mut i = 0usize;
    while i < chars.len() {
        let ch = chars[i];
        let cw = UnicodeWidthChar::width(ch).unwrap_or(0);
        if w + cw > n && !line.is_empty() {
            // Break on the last space of the row when the word after it fits a
            // row of its own: a sentence cut mid-word reads worse than a short
            // row. A word wider than the whole row is split where it stands,
            // because no boundary would ever come.
            let mut carry = String::new();
            if let Some(pos) = line.rfind(' ') {
                let tail = &line[pos + 1..];
                if UnicodeWidthStr::width(tail) < n {
                    carry = tail.to_string();
                    line.truncate(pos);
                }
            }
            out.push(std::mem::take(&mut line));
            if out.len() + 1 >= rows {
                // The last row the caller allowed: whatever is left is named by
                // the ellipsis rather than dropped in silence.
                let mut rest = carry;
                rest.extend(chars[i..].iter());
                out.push(truncate(rest.trim_start(), n));
                return out;
            }
            line = carry;
            w = UnicodeWidthStr::width(line.as_str());
            continue;
        }
        if line.is_empty() && ch == ' ' {
            // A row never opens on the space a break left behind.
            i += 1;
            continue;
        }
        line.push(ch);
        w += cw;
        i += 1;
    }
    if !line.is_empty() {
        out.push(line);
    }
    out
}

pub(crate) fn panel(title: String, theme: &Theme) -> Block<'static> {
    Block::bordered()
        .title(Span::styled(format!(" {title} "), title_style(theme.title)))
        .border_style(Style::default().fg(theme.border))
}

/// A panel whose content is a decision: the Align verdict and the Bands write
/// safety. The thick border is the only thing that sets it apart, so it keeps
/// no background of its own and a transparent terminal shows through it.
pub(crate) fn decision_panel(title: String, theme: &Theme) -> Block<'static> {
    panel(title, theme).border_type(BorderType::Thick)
}

/// One band of rows in a radio tab: a panel, or panels side by side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RadioZone {
    /// The rows the zone needs to be drawn at all, borders included.
    pub min: u16,
    /// The rows it is drawn with when the height allows.
    pub want: u16,
    /// The order a short screen drops zones in: 0 is never dropped, and a
    /// higher number goes first. A dropped zone goes whole, never clipped;
    /// only a screen below the never-dropped minimums shortens a zone.
    pub drop: u8,
    /// Whether it takes the rows left once every zone has what it wants.
    pub grow: bool,
}

/// The height of each zone, 0 for a dropped one. Zones are dropped by their
/// `drop` order until the minimums fit; the spare rows then raise the zones
/// toward what they want, the least droppable first, and what is left goes
/// to the growing zones (or the last zone, so the tab ends on its bottom row
/// unless its caller clamps a zone afterwards).
pub(crate) fn radio_zones(zones: &[RadioZone], avail: u16) -> Vec<u16> {
    let mut kept = vec![true; zones.len()];
    let need = |kept: &[bool]| -> u32 {
        zones
            .iter()
            .zip(kept)
            .filter(|(_, k)| **k)
            .map(|(z, _)| u32::from(z.min))
            .sum()
    };
    while need(&kept) > u32::from(avail) {
        let victim = zones
            .iter()
            .enumerate()
            .filter(|(i, z)| kept[*i] && z.drop > 0)
            .max_by_key(|(i, z)| (z.drop, *i))
            .map(|(i, _)| i);
        match victim {
            Some(i) => kept[i] = false,
            None => break,
        }
    }
    let mut h: Vec<u16> = zones
        .iter()
        .zip(&kept)
        .map(|(z, k)| if *k { z.min } else { 0 })
        .collect();
    // Below the minimums of the zones that are never dropped, the growing
    // zones give up rows first, so the column still ends on the last row
    // instead of running past it.
    let mut over = h.iter().sum::<u16>().saturating_sub(avail);
    let shrink_order: Vec<usize> = (0..zones.len())
        .filter(|i| kept[*i] && zones[*i].grow)
        .chain(
            (0..zones.len())
                .rev()
                .filter(|i| kept[*i] && !zones[*i].grow),
        )
        .collect();
    for i in shrink_order {
        let cut = h[i].min(over);
        h[i] -= cut;
        over -= cut;
    }
    let mut spare = avail.saturating_sub(h.iter().sum());
    let mut order: Vec<usize> = (0..zones.len()).filter(|i| kept[*i]).collect();
    order.sort_by_key(|i| (zones[*i].drop, *i));
    for i in order {
        let add = zones[i].want.saturating_sub(h[i]).min(spare);
        h[i] += add;
        spare -= add;
    }
    let growing: Vec<usize> = (0..zones.len())
        .filter(|i| kept[*i] && zones[*i].grow)
        .collect();
    let takers = if growing.is_empty() {
        (0..zones.len()).rfind(|i| kept[*i]).into_iter().collect()
    } else {
        growing
    };
    if let Some(n) = u16::try_from(takers.len()).ok().filter(|n| *n > 0) {
        let (each, rest) = (spare / n, spare % n);
        for (k, i) in takers.into_iter().enumerate() {
            h[i] += each + u16::from((k as u16) < rest);
        }
    }
    h
}

/// The areas of a column of zones, top to bottom; a dropped zone gets none.
pub(crate) fn zone_areas(area: Rect, heights: &[u16]) -> Vec<Option<Rect>> {
    let mut y = area.y;
    heights
        .iter()
        .map(|h| {
            if *h == 0 || y >= area.bottom() {
                return None;
            }
            let h = (*h).min(area.bottom() - y);
            let r = Rect::new(area.x, y, area.width, h);
            y += h;
            Some(r)
        })
        .collect()
}

/// Panels side by side in one zone, one cell apart, sharing the width by
/// weight.
pub(crate) fn zone_row(area: Rect, weights: &[u16]) -> Vec<Rect> {
    Layout::horizontal(weights.iter().map(|w| Constraint::Fill(*w)))
        .spacing(1)
        .split(area)
        .to_vec()
}

/// The boot frame: no sample has arrived yet, so the panel says what it is
/// doing. Every field stays `-` until one lands; a zero here would be a value
/// the router never sent.
pub(crate) fn collecting(f: &mut Frame, area: Rect, title: &str, theme: &Theme) {
    let text = vec![
        Line::from(Span::styled(
            "collecting the first sample…",
            Style::default().fg(theme.accent),
        )),
        Line::from(Span::styled(
            "-  every field stays - until it arrives",
            Style::default().fg(theme.dim),
        )),
    ];
    f.render_widget(
        Paragraph::new(text).block(panel(title.to_string(), theme)),
        area,
    );
}

pub fn body(f: &mut Frame, area: Rect, app: &App) {
    // Every view owns the body on every tab, the Signal tab included: its Full
    // layout is its own body, and Lite, Dense and Gauges still take over so
    // `v` does something there.
    match app.view {
        View::Lite => lite(f, area, app),
        View::Dense => dense(f, area, app),
        View::Gauges => gauges(f, area, app),
        View::Full => match app.tab {
            crate::app::Tab::Dashboard => dashboard(f, area, app),
            crate::app::Tab::Bands => bands_tab(f, area, app),
            crate::app::Tab::Traffic => traffic_tab(f, area, app),
            crate::app::Tab::Network => super::network::draw(f, area, app),
            crate::app::Tab::Clients => clients_tab(f, area, app),
            crate::app::Tab::Sms => sms_tab(f, area, app),
            crate::app::Tab::Device => device_tab(f, area, app),
            crate::app::Tab::Dns => dns_tab(f, area, app),
            crate::app::Tab::Signal => signal_body(f, area, app),
            crate::app::Tab::Align => align_body(f, area, app),
        },
    }
}

// ---------------------------------------------------------------- align tab

/// What the strip to the left of the newest read covers. SIGNAL MAP keeps a
/// four minute window because a trend needs one; this tab asks about the last
/// half minute, which is the span the 15 s average is read against.
const ALIGN_STRIP_SECS: u64 = 30;

/// Below this the tab cannot hold a five row face plus its four facts, and a
/// squeezed version would be a worse lie than the size notice.
const ALIGN_MIN_W: u16 = 60;
const ALIGN_MIN_H: u16 = 12;

/// What a row of the face is, so the theme follows the meaning of a row and
/// never its position in the vector.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum AlignRow {
    State,
    Fact,
    Gauge,
}

/// The fewest cells the hold band axis draws; it grows to fill its zone (see
/// `hold_band_span`). An odd span puts zero on the middle cell exactly, so a
/// move of nothing cannot read as a move to one side.
const GAUGE_SPAN: usize = 21;

/// The Align body's zones, top to bottom: the verdict beside the evidence it
/// rests on, the three readings, the SINR history, stability beside the
/// serving cell, and the cells on file. A short terminal drops the cells
/// first, as the 80x24 frame does, then the stability row, then the cards;
/// the verdict and the history are never dropped, and the history takes the
/// spare rows.
const ALIGN_ZONES: [RadioZone; 5] = [
    RadioZone {
        min: 5,
        want: 7,
        drop: 0,
        grow: false,
    },
    RadioZone {
        min: 3,
        want: 4,
        drop: 1,
        grow: false,
    },
    RadioZone {
        min: 8,
        want: 8,
        drop: 0,
        grow: true,
    },
    RadioZone {
        min: 4,
        want: 7,
        drop: 2,
        grow: false,
    },
    RadioZone {
        min: 5,
        want: 8,
        drop: 3,
        grow: false,
    },
];

/// The alignment tab, laid out as Design A: the verdict and the evidence it
/// rests on side by side, the three readings, the SINR history of the two
/// windows, how steady the signal is beside the cell that serves it, and the
/// cells on file. Everything is read from the same snapshot the other tabs
/// print; the verdict comes from the cache (one build per radio read) and the
/// statistics from the radio ring's own cache, never from the frame clock.
pub fn align_body(f: &mut Frame, area: Rect, app: &App) {
    let t = &app.theme;
    let Some(s) = &app.snap else {
        f.render_widget(
            Paragraph::new(Span::styled(
                "align · waiting for the first radio read",
                Style::default().fg(t.dim),
            ))
            .block(panel("ALIGN".into(), t)),
            area,
        );
        return;
    };
    if area.width < ALIGN_MIN_W || area.height < ALIGN_MIN_H {
        f.render_widget(
            Paragraph::new(size_notice("align", area.width.saturating_sub(2) as usize))
                .block(panel("ALIGN".into(), t)),
            area,
        );
        return;
    }
    let sig = &s.signal;
    let view = app.align_view();
    let serving = serving_cell(sig, app);
    let dim = Style::default().fg(t.dim);
    let heights = radio_zones(&ALIGN_ZONES, area.height);
    let zones = zone_areas(area, &heights);
    let inner_w = |r: Rect| r.width.saturating_sub(2) as usize;
    let inner_h = |r: Rect| r.height.saturating_sub(2) as usize;
    let plain =
        |rows: Vec<String>| -> Vec<Line<'static>> { rows.into_iter().map(Line::from).collect() };

    if let Some(top) = zones[0] {
        let [left, right] = zone_row(top, &[1, 1])[..] else {
            return;
        };
        let colour = view
            .average
            .map(|v| t.sinr_color(v as f32))
            .unwrap_or(t.dim);
        let mut rows: Vec<Line<'static>> = Vec::new();
        for (kind, text) in align_verdict_rows(&view, inner_w(left), inner_h(left)) {
            let style = match kind {
                AlignRow::State => Style::default().fg(colour).add_modifier(Modifier::BOLD),
                AlignRow::Gauge => dim,
                _ => Style::default(),
            };
            rows.push(Line::from(Span::styled(text, style)));
        }
        f.render_widget(
            Paragraph::new(rows).block(decision_panel(
                format!("ALIGN VERDICT · two {ALIGN_WINDOW_SECS} s windows"),
                t,
            )),
            left,
        );
        let title = if right.width >= 50 {
            "MEASUREMENT EVIDENCE · is the comparison valid"
        } else {
            "MEASUREMENT EVIDENCE"
        };
        f.render_widget(
            Paragraph::new(plain(align_evidence_rows(
                app,
                &view,
                &serving,
                inner_w(right),
                inner_h(right),
            )))
            .block(panel(title.into(), t)),
            right,
        );
    }
    if let Some(cards) = zones[1] {
        let stats = app.net.radio.stats(app.radio_cadence_ms());
        let window = stats.window(crate::network::radio::RADIO_STATS_WINDOWS[0]);
        for (slot, (title, rows)) in zone_row(cards, &[1, 1, 1]).into_iter().zip(align_cards(
            sig,
            &view,
            window,
            (cards.width / 3).saturating_sub(3) as usize,
            inner_h(cards),
        )) {
            f.render_widget(Paragraph::new(plain(rows)).block(panel(title, t)), slot);
        }
    }
    if let Some(history) = zones[2] {
        let w = inner_w(history);
        let rows = inner_h(history);
        let reads = usize::from(rows >= 3);
        let strip_rows = rows - reads;
        let axis = strip_rows >= 3;
        // The axis row is part of the block, so the ink takes the rest.
        let ink_rows = strip_rows - usize::from(axis);
        let mut lines: Vec<Line<'static>> = strip_lines(app, w, ink_rows, axis)
            .into_iter()
            .map(|text| Line::from(Span::styled(text, Style::default().fg(t.accent))))
            .collect();
        if reads == 1 {
            let slots = align_strip(app, strip_width(w));
            let flat = matches!(
                strip_scale(app, &slots),
                Some((lo, hi)) if hi - lo < ALIGN_FLAT_EPS
            );
            let head = if axis {
                Some(ALIGN_STRIP_LABEL_W)
            } else if flat {
                None
            } else {
                Some(ALIGN_STRIP_HEAD_W)
            };
            lines.extend(
                reads_row(app, w, head.map(|h| (h, strip_ink_w(w, h))))
                    .into_iter()
                    .take(1)
                    .map(Line::from),
            );
        }
        f.render_widget(
            Paragraph::new(lines).block(panel(align_history_title(app, w), t)),
            history,
        );
    }
    if let Some(lower) = zones[3] {
        let [left, right] = zone_row(lower, &[1, 1])[..] else {
            return;
        };
        let stats = app.net.radio.stats(app.radio_cadence_ms());
        let window = stats.window(crate::network::radio::RADIO_STATS_WINDOWS[0]);
        f.render_widget(
            Paragraph::new(plain(align_stability_rows(
                window,
                inner_w(left),
                inner_h(left),
            )))
            .block(panel(
                format!(
                    "SIGNAL STABILITY · last {} s",
                    crate::network::radio::RADIO_STATS_WINDOWS[0]
                ),
                t,
            )),
            left,
        );
        let endc = s.connection.endc;
        // Said where an aim is read, because a locked cell is what an aimer
        // would ask for next; nothing is drawn while the firmware has not
        // answered.
        let lock = (app.extras.as_ref().and_then(|x| x.cell_lock) == Some(false))
            .then_some(" cell lock: not offered by this firmware");
        let context = align_context_rows(sig, endc, lock, inner_w(right), inner_h(right));
        f.render_widget(
            Paragraph::new(plain(context)).block(panel("SERVING CELL · RADIO CONTEXT".into(), t)),
            right,
        );
    }
    if let Some(cells) = zones[4] {
        let rows = ledger_table_rows(
            app,
            sig,
            serving.2,
            app.net
                .replay
                .map_or_else(crate::app::unix_now, |ms| ms / 1000),
            inner_h(cells),
            inner_w(cells),
        );
        let lines: Vec<Line<'static>> = rows
            .into_iter()
            .enumerate()
            .map(|(i, text)| {
                // The header is a label, so it carries the dim of a rule.
                if i == 0 {
                    Line::from(Span::styled(text, dim))
                } else {
                    Line::from(text)
                }
            })
            .collect();
        f.render_widget(
            Paragraph::new(lines).block(panel("CELLS SEEN · newest first · not ranked".into(), t)),
            cells,
        );
    }
}

/// The first of `forms` that fits `width`, longest first; the shortest is cut
/// when none does, so a narrow panel reads a short sentence rather than half of
/// a long one.
fn fit_form(width: usize, forms: &[String]) -> String {
    forms
        .iter()
        .find(|f| f.chars().count() <= width)
        .cloned()
        .unwrap_or_else(|| truncate(forms.last().map_or("", |f| f.as_str()), width))
}

/// The verdict panel's rows, most important first, cut to the rows the panel
/// has: the state with its number, the two windows it compares, the hold band
/// the move is read against, and how long the state has held beside the peak.
fn align_verdict_rows(view: &AlignView, inner_w: usize, rows: usize) -> Vec<(AlignRow, String)> {
    let quality = quality_label("SINR", view.average.map(|v| v as f32));
    let partial = view.direction == Direction::NotComparable;
    let (arrow, word) = (view.direction.arrow(), view.direction.as_str());
    let delta = match (partial, view.previous, view.average) {
        (false, Some(p), Some(a)) => Some(a - p),
        _ => None,
    };
    let state = match (delta, view.average) {
        (Some(d), Some(a)) => vec![
            format!(" {arrow}  {word}   {a:.1} dB · SINR average · {quality}   moved {d:+.1} dB"),
            format!(" {arrow}  {word}   {a:.1} dB · SINR average · {quality}"),
            format!(" {arrow}  {word}   {a:.1} dB · {quality}   moved {d:+.1} dB"),
            format!(" {arrow} {word}   {d:+.1} dB · now {a:.1} dB"),
            format!(" {arrow} {word}   {d:+.1} dB"),
        ],
        (None, Some(a)) => vec![
            format!(" {arrow}  {word}   {a:.1} dB now · SINR average · {quality}"),
            format!(" {arrow}  {word}   {a:.1} dB now · {quality}"),
            format!(" {arrow} {word}   {a:.1} dB now"),
        ],
        (_, None) => vec![format!(" {arrow}  {word}   no read")],
    };
    let windows = if partial {
        let covered_s = view.covered_ms / 1000;
        let more = ALIGN_WINDOW_SECS.saturating_sub(covered_s);
        vec![
            format!(" need {more} s more of reads · {covered_s} s so far"),
            format!(" need {more} s more · {covered_s} s so far"),
        ]
    } else {
        match (view.previous, view.average) {
            (Some(p), Some(a)) => vec![
                format!(
                    " SINR {p:.1} → {a:.1} dB   previous → current · {} reads",
                    view.window_reads
                ),
                format!(" SINR {p:.1} → {a:.1} dB   previous → current"),
                format!(" SINR {p:.1} → {a:.1} dB  prev → cur"),
            ],
            _ => Vec::new(),
        }
    };
    let deadband = crate::align::SINR_DEADBAND_DB;
    let gauge_at = |w: usize| {
        hold_band_rows(view, w)
            .into_iter()
            .next()
            .map(|g| g.trim().to_string())
    };
    let gauge = match (
        gauge_at(inner_w.saturating_sub(14)),
        gauge_at(inner_w.saturating_sub(2)),
    ) {
        (Some(long), Some(short)) => vec![
            format!(" hold ±{deadband:.1} dB {long}"),
            format!(" {short}"),
        ],
        _ => Vec::new(),
    };
    let held = held_text(view.held_ms);
    let held_short = format!("held {}", held.trim_start_matches("holding "));
    let held = match (partial, view.peak) {
        (true, Some(p)) => vec![
            format!(
                " no {ALIGN_WINDOW_SECS} s before it yet · peak this session {:.1} dB · {} ago",
                p.sinr_db,
                age_text(view.newest_ms, p.at_ms)
            ),
            format!(
                " no {ALIGN_WINDOW_SECS} s before it yet · peak this session {:.1} dB",
                p.sinr_db
            ),
            format!(
                " no {ALIGN_WINDOW_SECS} s before it yet · peak {:.1} dB",
                p.sinr_db
            ),
            format!(" no window before it yet · peak {:.1} dB", p.sinr_db),
        ],
        (true, None) => vec![format!(" no {ALIGN_WINDOW_SECS} s before it yet")],
        (false, Some(p)) => {
            let ago = age_text(view.newest_ms, p.at_ms);
            vec![
                format!(
                    " {held}   peak this session {:.1} dB · {ago} ago",
                    p.sinr_db
                ),
                format!(
                    " {held_short}  peak this session {:.1} dB · {ago} ago",
                    p.sinr_db
                ),
                format!(" {held_short}  peak this session {:.1} dB", p.sinr_db),
                format!(" {held_short}  peak {:.1} dB {ago} ago", p.sinr_db),
                format!(" {held_short}  peak {:.1} dB", p.sinr_db),
            ]
        }
        (false, None) => vec![format!(" {held}   no peak this session")],
    };
    let note = match (view.cleared_at.is_some(), view.prev_pci) {
        (true, Some(pci)) => vec![
            format!("    peak cleared at the cell change · from pci {pci}"),
            "    peak cleared at the cell change".to_string(),
            format!("    peak cleared · from pci {pci}"),
            format!(" peak cleared · from pci {pci}"),
        ],
        (true, None) => vec!["    peak cleared at the cell change".to_string()],
        (false, _) => Vec::new(),
    };
    // What a short panel keeps: the state, then the peak and the hold time,
    // then the windows, then the band, then the note on a cleared peak.
    let all = [
        (0, AlignRow::State, state),
        (2, AlignRow::Fact, windows),
        (3, AlignRow::Gauge, gauge),
        (1, AlignRow::Fact, held),
        (4, AlignRow::Fact, note),
    ];
    let mut kept: Vec<_> = all.iter().filter(|(_, _, f)| !f.is_empty()).collect();
    let mut order: Vec<usize> = kept.iter().map(|(p, _, _)| *p).collect();
    order.sort_unstable();
    order.truncate(rows);
    kept.retain(|(p, _, _)| order.contains(p));
    kept.into_iter()
        .map(|(_, kind, forms)| (*kind, fit_form(inner_w, forms)))
        .collect()
}

/// The evidence panel: whether the two windows can be compared at all. The
/// rule the engine applies is printed beside what the window holds, so a
/// NOT COMPARABLE YET says what is missing.
fn align_evidence_rows(
    app: &App,
    view: &AlignView,
    serving: &(Option<String>, Option<u32>, Option<u32>),
    inner_w: usize,
    rows: usize,
) -> Vec<String> {
    let cadence = app.radio_cadence_ms();
    let stats = app.net.radio.stats(cadence);
    let window = stats.window(crate::network::radio::RADIO_STATS_WINDOWS[0]);
    let need_reads = crate::align::ALIGN_MIN_READS;
    let need_cover = crate::align::ALIGN_MIN_COVER_MS as f64 / 1000.0;
    let covered = view.covered_ms as f64 / 1000.0;
    let reads = vec![
        format!(
            " reads       {} in the current {ALIGN_WINDOW_SECS} s · need ≥ {need_reads}",
            view.window_reads
        ),
        format!(" reads       {} · need ≥ {need_reads}", view.window_reads),
    ];
    let cover = vec![
        format!(" cover       {covered:.1} s of {ALIGN_WINDOW_SECS} s · need ≥ {need_cover:.1} s"),
        format!(" cover       {covered:.1} of {ALIGN_WINDOW_SECS} s · need {need_cover:.1}"),
    ];
    let gaps = match window {
        Some(w) if w.gaps > 0 => vec![
            format!(
                " gaps        {} in the last {} s · longest {:.1} s",
                w.gaps,
                w.secs,
                w.longest_gap_ms as f64 / 1000.0
            ),
            format!(
                " gaps        {} · longest {:.1} s",
                w.gaps,
                w.longest_gap_ms as f64 / 1000.0
            ),
        ],
        Some(w) => vec![
            format!(" gaps        none in the last {} s", w.secs),
            " gaps        none".to_string(),
        ],
        None => vec![" gaps        no radio read yet".to_string()],
    };
    // The two windows the verdict compares reach this far back; a cell
    // change inside them means the averages mix two cells.
    let span_ms = 2 * ALIGN_WINDOW_SECS * 1000;
    let changed = view
        .cleared_at
        .is_some_and(|at| view.newest_ms.saturating_sub(at) < span_ms);
    let same = match (changed, view.prev_pci) {
        // The link moved and the new cell has sent no SINR yet: the windows
        // hold the old cell's reads, so the cell that serves now is named.
        _ if app.align_cell_gap => vec![
            format!(" same cell   ✗ no read yet from {}", cell_line(serving)),
            format!(
                " same cell   ✗ no read from pci {}",
                serving.2.map_or("-".to_string(), |p| p.to_string())
            ),
        ],
        (true, Some(pci)) => {
            let now = serving.2.map_or("-".to_string(), |p| p.to_string());
            vec![
                format!(" same cell   ✗ the cell changed · pci {pci} → pci {now}"),
                format!(" same cell   ✗ changed · pci {pci} → pci {now}"),
                format!(" same cell   ✗ pci {pci} → {now}"),
            ]
        }
        (true, None) => vec![" same cell   ✗ the cell changed".to_string()],
        (false, _) => vec![
            format!(" same cell   ✓ {}", cell_line(serving)),
            format!(
                " same cell   ✓ pci {}",
                serving.2.map_or("-".to_string(), |p| p.to_string())
            ),
        ],
    };
    let newest = match stats.age_ms(app.radio_clock().unwrap_or(0)) {
        Some(age) => vec![
            format!(
                " newest      {:.1} s ago · every {:.1} s",
                age as f64 / 1000.0,
                cadence as f64 / 1000.0
            ),
            format!(" newest      {:.1} s ago", age as f64 / 1000.0),
        ],
        None => vec![" newest      no radio read yet".to_string()],
    };
    let mut out: Vec<String> = [reads, cover, same, gaps, newest]
        .iter()
        .map(|forms| fit_form(inner_w, forms))
        .collect();
    out.truncate(rows);
    out
}

/// The three reading cards: the value now with its quality word, and the
/// figure it is read against. SINR is compared with the window before; RSRP
/// and RSRQ carry their median over the shortest statistics window, because
/// the engine compares SINR alone.
fn align_cards(
    sig: &crate::model::Signal,
    view: &AlignView,
    window: Option<&crate::network::radio::WindowStats>,
    inner_w: usize,
    rows: usize,
) -> Vec<(String, Vec<String>)> {
    use crate::network::radio::RadioMetric;
    let secs = window.map_or(0, |w| w.secs);
    let median = |m: RadioMetric, unit: &str, digits: usize| -> (String, String) {
        match window.and_then(|w| w.metric(m).p50) {
            Some(v) => (
                format!("median {v:.digits$} {unit} · {secs} s"),
                format!("med {v:.digits$}"),
            ),
            None => ("no median yet".to_string(), String::new()),
        }
    };
    let sinr_now = match sig.sinr_db {
        Some(v) => format!("{v:.1} dB  {}", crate::radio::classify_sinr(v).word()),
        None => "-".to_string(),
    };
    let delta = match (view.direction, view.previous, view.average) {
        (Direction::NotComparable, _, _) | (_, None, _) | (_, _, None) => {
            ("no window before it yet".to_string(), String::new())
        }
        (_, Some(p), Some(a)) => (
            format!("Δ {:+.1} dB  vs previous {ALIGN_WINDOW_SECS} s", a - p),
            format!("Δ {:+.1}", a - p),
        ),
    };
    let rsrp_now = match sig.rsrp_dbm {
        Some(v) => format!("{v:.0} dBm  {}", crate::radio::classify_rsrp(v).word()),
        None => "-".to_string(),
    };
    let rsrq_now = match sig.rsrq_db {
        Some(v) => format!("{v:.0} dB  {}", crate::radio::classify_rsrq(v).word()),
        None => "-".to_string(),
    };
    let card = |now: String, (long, short): (String, String)| -> Vec<String> {
        if rows >= 2 {
            vec![
                fit_form(inner_w, &[format!(" {now}")]),
                fit_form(inner_w, &[format!(" {long}"), format!(" {short}")]),
            ]
        } else {
            let tight = now.replace("  ", " ");
            vec![fit_form(
                inner_w,
                &[
                    format!(" {now} · {long}"),
                    format!(" {tight} {short}"),
                    format!(" {tight}"),
                ],
            )]
        }
    };
    vec![
        ("SINR · now".to_string(), card(sinr_now, delta)),
        (
            "RSRP · now".to_string(),
            card(rsrp_now, median(RadioMetric::Rsrp, "dBm", 0)),
        ),
        (
            "RSRQ · now".to_string(),
            card(rsrq_now, median(RadioMetric::Rsrq, "dB", 1)),
        ),
    ]
}

/// What the router says about the serving carrier, as the Design A context
/// panel lists it: the LTE carrier first, then the NR leg, then the frequency,
/// the cell and the secondary carrier while rows remain. Every line is a field
/// the snapshot carries, printed as reported; a missing one is a dash.
fn align_context_rows(
    sig: &crate::model::Signal,
    endc: bool,
    lock: Option<&str>,
    inner_w: usize,
    rows: usize,
) -> Vec<String> {
    let dash = || "-".to_string();
    let band = sig.band.clone().unwrap_or_else(dash);
    let duplex = sig
        .band
        .as_deref()
        .and_then(crate::align::band_number)
        .and_then(|b| u8::try_from(b).ok())
        .and_then(band_radio)
        .map(|(_, d)| format!(" · {d}"))
        .unwrap_or_default();
    let width = sig
        .dl_bw
        .as_deref()
        .map(|w| format!(" · {}", w.replace("MHz", " MHz")))
        .unwrap_or_default();
    let lte = format!(" LTE  {band}{duplex}{width}");
    let nr = match &sig.nr {
        Some(n) if n.has_figure() => format!(
            " NR   {} · ENDC {}",
            n.band.clone().unwrap_or_else(|| "band not named".into()),
            if endc { "on" } else { "off" }
        ),
        Some(_) => format!(
            " NR   no NR figure in this read · ENDC {}",
            if endc { "on" } else { "off" }
        ),
        None => format!(
            " NR   not reported · ENDC {}",
            if endc { "on" } else { "off" }
        ),
    };
    let earfcn = sig
        .earfcn
        .as_deref()
        .and_then(|e| crate::signal_history::parse_earfcn(e).0);
    let dl = format!(
        "      DL {} · EARFCN {}",
        sig.dl_mhz.map_or_else(dash, |m| format!("{m} MHz")),
        earfcn.map_or_else(dash, |e| e.to_string())
    );
    let pci = sig.pci.map_or_else(dash, |p| p.to_string());
    let tm = sig.tm.clone().unwrap_or_else(dash);
    let cqi = cqi_label(sig.cqi);
    let cell = fit_form(
        inner_w,
        &[
            format!(
                "      PCI {pci} · TAC {} · {tm} · CQI {cqi}",
                sig.tac.map_or_else(dash, |t| t.to_string()),
            ),
            format!("      PCI {pci} · {tm} · CQI {cqi}"),
            format!(" PCI {pci} · {tm} · CQI {cqi}"),
        ],
    );
    let ca = sig
        .dl_mcs_secondary
        .map(|_| " CA   secondary DL reported".to_string());
    // The readings with their words share one row when it fits; a narrower
    // panel leaves them to the cards above, which carry them at every width.
    let (rsrp, rsrq) = context_groups(sig);
    let groups = format!(" {rsrp}   {rsrq}");
    let groups = (groups.chars().count() <= inner_w).then_some(groups);
    // The order a short panel keeps them in: the carrier, what the firmware
    // offers to lock, the NR leg, the cell and the frequency, then the
    // readings the cards already carry and the secondary carrier.
    let mut keep: Vec<(u8, String)> = vec![(0, lte)];
    if let Some(groups) = groups {
        keep.push((5, groups));
    }
    keep.extend([(4, dl), (3, cell)]);
    if let Some(ca) = ca {
        keep.push((6, ca));
    }
    keep.push((2, nr));
    if let Some(lock) = lock {
        keep.push((1, truncate(lock, inner_w)));
    }
    let mut ranks: Vec<u8> = keep.iter().map(|(r, _)| *r).collect();
    ranks.sort_unstable();
    ranks.truncate(rows);
    keep.into_iter()
        .filter(|(r, _)| ranks.contains(r))
        .map(|(_, text)| truncate(&text, inner_w))
        .collect()
}

/// The two readings the serving cell panel names with their meaning. RSRP is
/// the only one with a verdict, and it comes from the advisor's own fair
/// threshold so the tab and the advisor cannot disagree about a link. RSRQ is
/// named as the cell load it measures, because a loaded cell is not a fault.
fn context_groups(sig: &crate::model::Signal) -> (String, String) {
    let rsrp = match sig.rsrp_dbm {
        Some(v) => format!(
            "RSRP {v:.0} dBm · {}",
            if v >= crate::advisor::RSRP_FAIR_DBM {
                "enough"
            } else {
                "poor"
            }
        ),
        None => "RSRP - · n/a".to_string(),
    };
    let rsrq = match sig.rsrq_db {
        Some(v) => format!("RSRQ {v:.0} dB · cell load"),
        None => "RSRQ - · n/a".to_string(),
    };
    (rsrp, rsrq)
}

/// The history panel's title: the two windows the strip covers, then its
/// scale and the poll when the width has room for them.
fn align_history_title(app: &App, inner_w: usize) -> String {
    let mut text = format!("SINR HISTORY · last {ALIGN_STRIP_SECS} s · previous ┊ current window");
    let slots = align_strip(app, strip_width(inner_w));
    let scale = match strip_scale(app, &slots) {
        Some((lo, hi)) if hi - lo < ALIGN_FLAT_EPS => Some(format!("flat at {lo:.1} dB")),
        Some((lo, hi)) => Some(format!("{lo:.1} → {hi:.1} dB")),
        None => None,
    };
    for note in scale
        .into_iter()
        .chain(strip_poll_note(app, strip_width(inner_w)))
    {
        if text.chars().count() + 3 + note.chars().count() <= inner_w.saturating_sub(2) {
            text.push_str(&format!(" · {note}"));
        }
    }
    text
}

/// How steady the SINR was over the shortest statistics window: its spread
/// between P10 and P90, its range, and how many reads it rests on. The spread
/// is set against the hold band, the one threshold the tab already uses.
fn align_stability_rows(
    window: Option<&crate::network::radio::WindowStats>,
    inner_w: usize,
    rows: usize,
) -> Vec<String> {
    let Some(w) = window else {
        return vec![" no radio read in this window yet".to_string()];
    };
    let m = w.metric(crate::network::radio::RadioMetric::Sinr);
    let mut out = Vec::new();
    match (m.p10, m.p90) {
        (Some(lo), Some(hi)) => {
            let band = 2.0 * crate::align::SINR_DEADBAND_DB;
            let word = if hi - lo <= band {
                "inside the hold band"
            } else {
                "wider than the hold band"
            };
            out.push(fit_form(
                inner_w,
                &[
                    format!(" spread      {:.1} dB · {word}", hi - lo),
                    format!(" spread      {:.1} dB", hi - lo),
                ],
            ));
            out.push(format!(" P10 / P90   {lo:.1} / {hi:.1} dB"));
        }
        _ => out.push(" spread      no SINR read in this window".to_string()),
    }
    if let (Some(lo), Some(hi)) = (m.min, m.max) {
        out.push(format!(" min..max    {lo:.1}..{hi:.1} dB"));
    }
    out.push(format!(
        " reads       {} of {}",
        m.count,
        w.expected.max(w.reads)
    ));
    out.truncate(rows);
    out
}

/// How long before the newest read a stamp sat, in the words a column has room
/// for. No wall clock is consulted: the tab's clock is the newest radio read.
fn age_text(newest_ms: u64, at_ms: u64) -> String {
    let secs = newest_ms.saturating_sub(at_ms) / 1000;
    if secs < 60 {
        format!("{secs} s")
    } else {
        format!("{} m {:02} s", secs / 60, secs % 60)
    }
}

/// The cell the align readings belong to: band, downlink carrier and PCI, all
/// from one source so a carrier is never paired with another cell's PCI.
///
/// The newest align read names each field it carries, because the readings
/// on screen are its readings; the snapshot fills only a field that read
/// lacks (a sweep row without its band and carrier columns) or stands alone
/// when the ring is empty. When the serving cell moved and no read with a SINR
/// has come from the new one (`App::align_cell_gap`), the snapshot names the
/// whole cell, since the newest read belongs to the cell that was left.
fn serving_cell(
    sig: &crate::model::Signal,
    app: &App,
) -> (Option<String>, Option<u32>, Option<u32>) {
    let (dl, _) = sig
        .earfcn
        .as_deref()
        .map(crate::signal_history::parse_earfcn)
        .unwrap_or((None, None));
    let snapshot = (sig.band.clone(), dl, sig.pci);
    match app.align_samples.back() {
        Some(read) if !app.align_cell_gap => (
            read.band.map(|b| format!("B{b}")).or(snapshot.0),
            read.earfcn_dl.or(snapshot.1),
            read.pci.or(snapshot.2),
        ),
        _ => snapshot,
    }
}

/// The cell the readings belong to, named once in the panel title. The
/// composite carrier the firmware reports is handed to the one parser that
/// already owns it, so this line cannot disagree with the signal log.
fn cell_line(serving: &(Option<String>, Option<u32>, Option<u32>)) -> String {
    let (band, dl, pci) = serving;
    format!(
        "{} · earfcn {} · pci {}",
        band.clone().unwrap_or_else(|| "-".into()),
        dl.map_or("-".to_string(), |v| v.to_string()),
        pci.map_or("-".to_string(), |v| v.to_string()),
    )
}

/// The glyph the floor row draws where no read reached the window. Air above a
/// bar is blank, so a blank floor cell would read as a value below the row's
/// own scale: a read that never arrived is said in a mark of its own.
const ALIGN_GAP_GLYPH: char = '·';

/// How long a read may be carried forward before the strip calls it missing.
/// It is derived from the poll interval the session is running at, never
/// written by hand: three polls with nothing in them is an outage, and the
/// floor of two seconds is the same floor the stall notice uses, so a fast
/// refresh cannot turn one late answer into a gap.
fn align_held_max_ms(app: &App) -> u64 {
    app.refresh_ms.max(2_000).saturating_mul(3)
}

/// The last half minute at the strip's own resolution: a column holds two slots
/// side by side, so the window is split into twice the columns the panel has. A
/// read holds its column until the next one arrives or until it is older than
/// the session's maximum hold, and the columns before the oldest read stay NaN:
/// a gap is not a reading at the floor.
fn align_strip(app: &App, cols: usize) -> std::collections::VecDeque<f64> {
    use crate::ui::chart::slot_of;
    let slots = cols * 2;
    let mut out = std::collections::VecDeque::from(vec![f64::NAN; slots]);
    if slots == 0 || app.align_samples.is_empty() {
        return out;
    }
    let window_ms = ALIGN_STRIP_SECS * 1000;
    let newest = app
        .align_samples
        .back()
        .map(|s| s.at_ms)
        .unwrap_or_default();
    let mut landed = vec![f64::NAN; slots];
    for s in &app.align_samples {
        if s.at_ms > newest {
            continue;
        }
        let age_ms = newest - s.at_ms;
        if age_ms >= window_ms {
            continue;
        }
        let slot = slot_of(window_ms - age_ms - 1, window_ms, slots);
        if landed[slot].is_nan() || s.sinr_db > landed[slot] {
            landed[slot] = s.sinr_db;
        }
    }
    // A read is carried forward so the window reads as a line and not as a
    // row of dots, but only while it is still the modem's last word: past
    // that the strip says nothing rather than repeating a stale value.
    let slot_ms = (window_ms / slots as u64).max(1);
    let max_slots = (align_held_max_ms(app) / slot_ms) as usize;
    let mut held = f64::NAN;
    let mut age = 0usize;
    for (slot, value) in landed.iter().enumerate() {
        if value.is_nan() {
            age += 1;
        } else {
            held = *value;
            age = 0;
        }
        out[slot] = if age > max_slots { f64::NAN } else { held };
    }
    out
}

/// The hold band as an axis the move is plotted on: the band is what the tab
/// calls steady, so a reader aiming an antenna wants to see how far the last
/// comparison sits from its edge, not only which word won. The quantity is the
/// current average minus the window before it, the same number the delta row
/// prints, mapped linearly across the span with zero on the middle cell. A move
/// past the band is pinned to the end cell, so the row never grows with the
/// number. A window with nothing to compare draws the axis with no marker at
/// all, because there is no position to claim.
fn hold_band_rows(view: &AlignView, inner_w: usize) -> Vec<String> {
    let band = crate::align::SINR_DEADBAND_DB;
    let low = format!("-{band:.1} ");
    let high = format!(" +{band:.1} dB");
    let span = hold_band_span(inner_w, low.chars().count() + high.chars().count());
    let mut cells = vec!['─'; span];
    let last = span - 1;
    // Both ends of the span are drawn, so the axis the move is read against
    // has a visible start and end instead of fading into a rule.
    cells[0] = '├';
    cells[last] = '┤';
    cells[last / 2] = '┼';
    let delta = match (view.direction, view.average, view.previous) {
        (Direction::NotComparable, _, _) => None,
        (_, Some(a), Some(p)) => Some(a - p),
        _ => None,
    };
    let verdict = delta.map(|d| {
        let at = ((last as f64) * (d + band) / (2.0 * band)).round();
        cells[at.clamp(0.0, last as f64) as usize] = '◆';
        if d > band {
            "above the band"
        } else if d < -band {
            "below the band"
        } else {
            "inside the band"
        }
    });
    let axis: String = cells.into_iter().collect();
    let mut out = vec![align_place(inner_w, &format!("{low}{axis}{high}"), "")];
    // The number under the axis is the same move the marker plots, in words a
    // reader can quote. A window with nothing to compare claims no position,
    // so it draws the axis alone rather than an empty row under it.
    if let (Some(d), Some(word)) = (delta, verdict) {
        out.push(align_place(inner_w, &format!("{d:+.1} {word}"), ""));
    }
    out
}

/// How many cells the hold band axis spans at `inner_w`: whatever the zone has
/// left after the indent `align_place` gives it and the `labels` around it. An
/// odd room ends the `dB` label on the zone's last cell; an even room gives
/// that cell up, because the marker rounds half up while the centre tick
/// divides down and only an odd span keeps them on one cell (`GAUGE_SPAN`). It
/// never falls under `GAUGE_SPAN`.
fn hold_band_span(inner_w: usize, labels: usize) -> usize {
    let indent = align_place(inner_w, "", "").chars().count();
    let room = inner_w.saturating_sub(indent + labels);
    let odd = if room.is_multiple_of(2) {
        room.saturating_sub(1)
    } else {
        room
    };
    odd.max(GAUGE_SPAN)
}

/// The strip rows: the last half minute as ink, with both of its ends named in
/// the bottom row. The left end is the start of the window, the right end is
/// the newest read, and the shape between them is the half minute. The rows
/// above the bottom one are the same window at a finer vertical resolution, so
/// they carry ink and no labels.
fn strip_lines(app: &App, inner_w: usize, rows: usize, axis: bool) -> Vec<String> {
    if rows == 0 {
        return Vec::new();
    }
    let strip_w = strip_width(inner_w);
    let slots = align_strip(app, strip_w);
    let span = strip_scale(app, &slots);
    let labelled_w = strip_ink_w(inner_w, ALIGN_STRIP_LABEL_W);
    let headed_w = strip_ink_w(inner_w, ALIGN_STRIP_HEAD_W);
    // A window with no range to draw is said in words (see ALIGN_FLAT_EPS).
    // The row still carries the window's right end, so the strip is anchored
    // in time whether or not it has a shape.
    let tail = ALIGN_STRIP_TAIL;
    let flat_budget = if axis && rows >= 2 {
        inner_w
    } else {
        inner_w.saturating_sub(tail.chars().count())
    };
    if let Some(word) = strip_flat_row(&slots, span, flat_budget) {
        if axis && rows >= 2 {
            return vec![
                word,
                format!(
                    "{:>width$} └{}{tail}",
                    "",
                    strip_marks(labelled_w),
                    width = ALIGN_STRIP_LABEL_W - 2
                ),
            ];
        }
        return vec![format!("{word}{tail}")];
    }
    // The shape a block without an axis row takes: the two ends in time on
    // the ink row itself, which is all a short panel has room for.
    if rows == 1 || !axis {
        let mut out = Vec::with_capacity(rows);
        for row in 0..rows {
            let band = rows - 1 - row;
            let ink = stretch_ink(&align_bars(&slots, strip_w, rows, band, span), headed_w);
            if band == 0 {
                out.push(format!("{ALIGN_STRIP_SECS} s {ink}{tail}"));
            } else {
                out.push(format!("{}{ink}", " ".repeat(ALIGN_STRIP_HEAD_W)));
            }
        }
        return out;
    }
    let label = |text: String, glyph: char| {
        format!("{text:>width$} {glyph}", width = ALIGN_STRIP_LABEL_W - 2)
    };
    let mut out = Vec::with_capacity(rows + axis as usize);
    for row in 0..rows {
        // The bottom row is the window's floor, so the bands are counted up
        // from the last row of the block.
        let band = rows - 1 - row;
        let ink = stretch_ink(&align_bars(&slots, strip_w, rows, band, span), labelled_w);
        // The two numbers the scale is read against sit at the ends of the
        // block, so a reader can say what a bar is worth without counting
        // glyphs. The rows between them carry the axis and no number.
        let text = match (span, band) {
            (Some((_, hi)), b) if b + 1 == rows => format!("{hi:.1} dB"),
            (Some((lo, _)), 0) => format!("{lo:.1} dB"),
            _ => String::new(),
        };
        let glyph = if band == 0 || band + 1 == rows {
            '┤'
        } else {
            '│'
        };
        out.push(format!("{}{ink}", label(text, glyph)));
    }
    if axis {
        out.push(format!(
            "{}{}{tail}",
            label(String::new(), '└'),
            strip_marks(labelled_w)
        ));
    }
    out
}

/// The data columns the strip samples its window into at this inner width.
fn strip_width(inner_w: usize) -> usize {
    inner_w
        .saturating_sub(ALIGN_STRIP_LABEL_W)
        .min(ALIGN_STRIP_COLS)
}

/// The cells the ink is drawn across once the head before it and the tail
/// after it are paid. It is never fewer than the data columns, so a narrow
/// panel draws what `strip_width` draws and a wide one spreads the same
/// columns over the box instead of leaving its right half blank.
fn strip_ink_w(inner_w: usize, head: usize) -> usize {
    inner_w
        .saturating_sub(head + ALIGN_STRIP_TAIL.chars().count())
        .max(strip_width(inner_w))
}

/// The ink spread across `to` cells: cell `c` shows data column `c * n / to`,
/// so every column is drawn, the columns stay in time order, and the last
/// cell is always the newest column. `to` is never let below `n`, so a
/// narrower request still draws every column once.
fn stretch_ink(ink: &str, to: usize) -> String {
    let cols: Vec<char> = ink.chars().collect();
    if cols.is_empty() {
        return String::new();
    }
    (0..to.max(cols.len()))
        .map(|c| cols[c * cols.len() / to.max(cols.len())])
        .collect()
}

/// The display cell a data column ends on once `stretch_ink` has spread
/// `cols` columns over `to` cells: the inverse of its mapping, so a value
/// placed here sits on the last cell of its own bar.
fn stretched_end(col: usize, cols: usize, to: usize) -> usize {
    let to = to.max(cols);
    ((col + 1) * to).div_ceil(cols.max(1)).saturating_sub(1)
}

/// The two reads the strip's ink is drawn against. The window's own ends are
/// the default because aiming is a comparison with the last half minute; the
/// fixed range answers the other question, where those reads sit in the band
/// `SINR_RANGE` names.
fn strip_scale(app: &App, slots: &std::collections::VecDeque<f64>) -> Option<(f64, f64)> {
    if app.align_scale_absolute {
        return Some((f64::from(SINR_RANGE.0), f64::from(SINR_RANGE.1)));
    }
    strip_span(slots)
}

/// The lowest and highest read the window holds. None where the window has no
/// read at all.
fn strip_span(slots: &std::collections::VecDeque<f64>) -> Option<(f64, f64)> {
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    for v in slots.iter().filter(|v| !v.is_nan()) {
        lo = lo.min(*v);
        hi = hi.max(*v);
    }
    lo.is_finite().then_some((lo, hi))
}

/// The word a window with no range is drawn as (see ALIGN_FLAT_EPS for why a
/// bar is wrong here): the number is the fact, and the slots the modem never
/// answered are named in the same row so they are not lost with the ink.
fn strip_flat_row(
    slots: &std::collections::VecDeque<f64>,
    span: Option<(f64, f64)>,
    budget: usize,
) -> Option<String> {
    let (lo, hi) = span?;
    if hi - lo >= ALIGN_FLAT_EPS {
        return None;
    }
    // The value is the whole fact, so it is never dropped; the clauses after
    // it are added while the row fits, the outage before the tolerance,
    // because a reader needs to know what was not measured first.
    let mut out = format!("  flat at {lo:.1} dB");
    let missing = slots.iter().filter(|v| v.is_nan()).count();
    let secs = if slots.is_empty() {
        0
    } else {
        missing * ALIGN_STRIP_SECS as usize / slots.len()
    };
    let mut clauses = Vec::new();
    if secs > 0 {
        clauses.push(format!(" · {secs} s with no read"));
    }
    clauses.push(format!(" · no move over {ALIGN_FLAT_EPS:.1} dB"));
    for clause in clauses {
        if out.chars().count() + clause.chars().count() <= budget {
            out.push_str(&clause);
        }
    }
    Some(out)
}

/// What the title says when the modem answers slower than a column is wide: a
/// column is a second at the cap, so a slower poll means neighbouring columns
/// repeat one read. The reader is told rather than left to read repetition as
/// a steady signal.
fn strip_poll_note(app: &App, strip_w: usize) -> Option<String> {
    if strip_w == 0 {
        return None;
    }
    let per_col_ms = (ALIGN_STRIP_SECS * 1000) / strip_w as u64;
    if app.refresh_ms <= per_col_ms {
        return None;
    }
    Some(format!(
        "poll {:.1} s · {:.0} s per column",
        app.refresh_ms as f64 / 1000.0,
        per_col_ms as f64 / 1000.0
    ))
}

/// The time axis under the ink: the start of the window, its middle, and the
/// newest read at the right end, so a column can be read as a moment. The
/// start mark keeps one rule cell after the corner that precedes it, so the
/// window's length never reads as glued to the axis.
fn strip_marks(strip_w: usize) -> String {
    let start = format!("─{ALIGN_STRIP_SECS} s");
    let mid = format!("{} s", ALIGN_STRIP_SECS / 2);
    let start_n = start.chars().count();
    let mid_n = mid.chars().count();
    let mid_at = (strip_w / 2).saturating_sub(mid_n / 2);
    if mid_at <= start_n || mid_at + mid_n >= strip_w {
        return "─".repeat(strip_w);
    }
    let mut out = start;
    out.push_str(&"─".repeat(mid_at - start_n));
    out.push_str(&mid);
    out.push_str(&"─".repeat(strip_w - out.chars().count()));
    out
}

/// The data columns the strip samples its window into at most, one per second.
/// The fastest poll the session runs at is 600 ms, so finer columns would
/// spend themselves on the same value held forward: at 150 columns a column
/// would stand for 219 ms, well under that floor. A wider box spreads these
/// columns over its cells (`stretch_ink`) rather than sampling finer.
const ALIGN_STRIP_COLS: usize = ALIGN_STRIP_SECS as usize;

/// The range below which a window is called flat rather than drawn. The strip
/// has eight levels, so a fifth of a decibel cannot fill one of them: a bar
/// drawn from a span this small would claim a level the reads never reached.
/// Whether the modem's own reporting step is finer than that is unverified.
const ALIGN_FLAT_EPS: f64 = 0.2;

/// The cells the labels take around the ink: the window length before it and
/// the mark that names the newest read after it.
const ALIGN_STRIP_LABEL_W: usize = 11;
const ALIGN_STRIP_HEAD_W: usize = 5;
/// What closes the strip's floor row and its axis: the mark that names the
/// newest read.
const ALIGN_STRIP_TAIL: &str = " ┤ now";

/// The least the ledger is worth drawing with: a header and one line under
/// it, a cell or the reason there is none.
const ALIGN_LEDGER_MIN_ROWS: usize = 2;

/// The inner width at which CELLS SEEN also prints when each cell was first
/// seen and how many reads the store holds for it.
const ALIGN_LEDGER_WIDE_W: usize = 84;

/// The age of a unix stamp in words. The ledger's stamps are unix seconds from
/// the store on disk, not the align ring's monotonic milliseconds, so it has its
/// own formatter and the two clocks are never mixed in one row. A stamp in the
/// future is a clock that moved, not an age, and reads as `now`.
fn unix_age_text(now: u64, then: u64) -> String {
    if then > now {
        return "now".to_string();
    }
    let secs = now - then;
    if secs < 90 {
        format!("{secs} s ago")
    } else if secs < 5400 {
        format!("{} m ago", secs / 60)
    } else if secs < 172_800 {
        format!("{} h ago", secs / 3600)
    } else {
        format!("{} d ago", secs / 86_400)
    }
}

/// The cells this machine has seen, as a table inside the tab: band, PCI,
/// carrier, the best SINR ever recorded on that cell and how long ago it was
/// last read, with the cell being served now marked.
///
/// The rows come from the field the app loaded at start, so drawing a frame
/// opens no file. The height governs how many are printed and the rest are
/// announced in one line, in the wording the command line table already uses for
/// a full catalog, rather than a second phrasing for the same idea.
fn ledger_table_rows(
    app: &App,
    sig: &crate::model::Signal,
    sample_pci: Option<u32>,
    now: u64,
    rows: usize,
    width: usize,
) -> Vec<String> {
    if rows < ALIGN_LEDGER_MIN_ROWS {
        return Vec::new();
    }
    let wide = width >= ALIGN_LEDGER_WIDE_W;
    let header = if wide {
        "  band   pci    earfcn   best sinr   last seen      first seen     reads".to_string()
    } else {
        "  band   pci    earfcn   best sinr   last seen".to_string()
    };
    if app.cells_seen.is_empty() {
        // The reason the table is empty is never half a line: a column too
        // narrow for the whole sentence, a boxed right column of a split near
        // its threshold, gets the short form that keeps the reason.
        let full = "  no cell on file yet · the catalog fills as reads arrive";
        let short = "  no cell on file yet · fills as reads arrive";
        let empty = if full.chars().count() <= width {
            full
        } else {
            short
        };
        return vec![header, empty.to_string()];
    }
    let (dl, _) = sig
        .earfcn
        .as_deref()
        .map(crate::signal_history::parse_earfcn)
        .unwrap_or((None, None));
    let serving = crate::cells::key_of_parts(sample_pci.or(sig.pci), dl, sig.band.as_deref());
    let mut out = vec![header];
    // One row of the table is the header and one is the line that says what was
    // left out, so the cells printed are what remains between them.
    let room = rows - 1;
    let printed = if app.cells_seen.len() > room {
        room.saturating_sub(1)
    } else {
        app.cells_seen.len()
    };
    for record in app.cells_seen.iter().take(printed) {
        let key = match record.earfcn_dl {
            Some(earfcn_dl) => crate::cells::CellKey::Carrier {
                earfcn_dl,
                pci: record.pci,
            },
            None => crate::cells::CellKey::Unkeyed {
                band: record.band.clone(),
                pci: record.pci,
            },
        };
        let mark = if serving.as_ref() == Some(&key) {
            "\u{25b8}"
        } else {
            " "
        };
        let mut row = format!(
            " {mark}{:<6} {:<6} {:<8} {:>9}   {}",
            record.band,
            record.pci,
            record.earfcn_dl.map_or("-".to_string(), |v| v.to_string()),
            record
                .best_sinr
                .map_or("-".to_string(), |v| format!("{v} dB")),
            unix_age_text(now, record.last_seen),
        );
        if wide {
            row = format!(
                "{row:<54} {:<14} {:>5}",
                unix_age_text(now, record.first_seen),
                record.rows
            );
        }
        out.push(row);
    }
    let left = app.cells_seen.len() - printed;
    if left > 0 {
        out.push(format!("  {left} more on file · no room at this height"));
    }
    out
}

/// The newest reads as numbers, each printed under the moment it was read so
/// the row and the strip above it are one time axis: the newest ends on the
/// last ink cell, marked, and no value passes `now`. The strip carries the
/// shape and this row carries the values, which is what a reader writes down
/// when he wants to compare two antenna positions by hand.
///
/// `grid` is the strip's head and ink width. Values are placed newest first
/// with one blank cell between neighbours, and a read whose value would touch
/// the one placed after it is skipped rather than moved off its moment. A flat
/// window drawn without an axis has no time grid, so its reads are packed
/// oldest first instead; there the width governs the count, eight values of six
/// cells at most, and the oldest value is dropped rather than a number cut in
/// half. Under twenty cells the row is not drawn at all.
fn reads_row(app: &App, inner_w: usize, grid: Option<(usize, usize)>) -> Vec<String> {
    const CELL: usize = 6;
    const MOST: usize = 8;
    const LEAST: usize = 3;
    let budget = inner_w.saturating_sub(ALIGN_LEFT_COL);
    if budget < LEAST * CELL + 2 || app.align_samples.is_empty() {
        return Vec::new();
    }
    if let Some((head, ink_w)) = grid {
        return vec![reads_on_grid(app, inner_w, head, ink_w, MOST)];
    }
    let want = (budget / CELL).clamp(LEAST, MOST);
    let have: Vec<f64> = app
        .align_samples
        .iter()
        .rev()
        .take(want)
        .map(|s| s.sinr_db)
        .collect();
    if have.is_empty() {
        return Vec::new();
    }
    let mut cells: Vec<String> = have
        .iter()
        .rev()
        .map(|v| format!("{:>5.1}", v))
        .collect::<Vec<_>>();
    if let Some(last) = cells.last_mut() {
        last.push('*');
    }
    let tail = if have.len() == 1 {
        " · one read so far"
    } else {
        ""
    };
    vec![format!(
        "{}{}{tail}",
        " ".repeat(ALIGN_LEFT_COL),
        cells.join(" ")
    )]
}

/// The reads row on the strip's time grid (see `reads_row`). A read's cell is
/// found the way its ink is: its age picks a slot of the window, the slot a
/// data column, and `stretched_end` the cell that column ends on, so a value
/// and its bar cannot disagree by a rounding step.
fn reads_on_grid(app: &App, inner_w: usize, head: usize, ink_w: usize, most: usize) -> String {
    use crate::ui::chart::slot_of;
    const NOTE: &str = "one read so far · ";
    // A value is indented as far as the rows above it, so it never sits
    // against the panel's border.
    const INDENT: usize = 2;
    let window_ms = ALIGN_STRIP_SECS * 1000;
    let cols = strip_width(inner_w);
    let mut row = vec![' '; head + ink_w.max(cols)];
    let Some(newest) = app.align_samples.back().map(|s| s.at_ms) else {
        return String::new();
    };
    // Where the value placed after this one starts; the first value placed is
    // the newest, so nothing stands to its right.
    let mut left_edge = row.len() + 1;
    let mut placed = 0;
    for (i, s) in app.align_samples.iter().rev().enumerate() {
        if placed == most {
            break;
        }
        if s.at_ms > newest || newest - s.at_ms >= window_ms {
            continue;
        }
        let age_ms = newest - s.at_ms;
        let slot = slot_of(window_ms - age_ms - 1, window_ms, cols * 2);
        let end = head + stretched_end(slot / 2, cols, ink_w);
        let text = if i == 0 {
            format!("{:.1}*", s.sinr_db)
        } else {
            format!("{:.1}", s.sinr_db)
        };
        let n = text.chars().count();
        if end + 2 > left_edge {
            continue;
        }
        if end + 1 < n + INDENT {
            break;
        }
        let start = end + 1 - n;
        for (k, ch) in text.chars().enumerate() {
            row[start + k] = ch;
        }
        left_edge = start;
        placed += 1;
    }
    let note_n = NOTE.chars().count();
    if app.align_samples.len() == 1 && placed == 1 && left_edge >= note_n + INDENT {
        for (k, ch) in NOTE.chars().enumerate() {
            row[left_edge - note_n + k] = ch;
        }
    }
    row.into_iter().collect::<String>().trim_end().to_string()
}

/// Where the reference sketch puts its two columns: the state word starts in the
/// ninth column of the inner width and the facts column in the thirty-fourth, so
/// the arrow is read first and the number sits under its own rule.
const ALIGN_LEFT_COL: usize = 8;
const ALIGN_RIGHT_COL: usize = 33;

/// The inner width the two columns share without touching. Below it each fact
/// moves onto its state's line instead of beside it, so nothing is clipped.
const ALIGN_TWO_COL_MIN: usize = 76;

/// One body row in the two columns the sketch draws, or both parts on one line
/// where the panel is too narrow to hold them apart.
fn align_place(inner_w: usize, left: &str, right: &str) -> String {
    if inner_w >= ALIGN_TWO_COL_MIN {
        let mut line = " ".repeat(ALIGN_LEFT_COL);
        line.push_str(left);
        if !right.is_empty() {
            // A left part longer than the right column keeps two spaces
            // before the right one, so the two never run together.
            let pad = ALIGN_RIGHT_COL.saturating_sub(line.chars().count()).max(2);
            line.push_str(&" ".repeat(pad));
            line.push_str(right);
        }
        line
    } else if right.is_empty() {
        format!("  {left}")
    } else if left.is_empty() {
        format!("  {right}")
    } else {
        format!("  {left} · {right}")
    }
}

/// How long a direction has held, in the words a column has room for.
fn held_text(held_ms: u64) -> String {
    let secs = held_ms / 1000;
    if secs < 60 {
        format!("holding {secs} s")
    } else {
        format!("holding {} m {:02} s", secs / 60, secs % 60)
    }
}

/// The last half minute as blocks: the strip's own slots, two to a column,
/// paired by the higher of the two so a peak is not lost between columns. The
/// scale is the range inside the window, not the whole SINR domain, because the
/// strip asks about shape: a move from 2 to 12 dB is drawn as a climb rather
/// than as two levels near the floor. A window whose readings span less than a
/// fifth of a decibel is drawn flat, so the rounding of one reading cannot
/// become a mountain. A strip of several rows is one bar chart that tall: the
/// slots do not change and the resolution becomes eight levels per row, with
/// `band` counted from the bottom row. The Align strip does not follow the
/// global graph_style setting, and docs/limits.md says so.
fn align_bars(
    slots: &std::collections::VecDeque<f64>,
    width: usize,
    rows: usize,
    band: usize,
    scale: Option<(f64, f64)>,
) -> String {
    const GLYPHS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    if width == 0 || rows == 0 {
        return String::new();
    }
    let levels = rows * GLYPHS.len();
    // The scale is the caller's: the same two numbers the block prints at its
    // ends, so a bar's height and the label beside it cannot disagree.
    let (lo, hi) = scale.unwrap_or((f64::INFINITY, f64::NEG_INFINITY));
    let flat = !lo.is_finite() || hi - lo < ALIGN_FLAT_EPS;
    let span = (hi - lo).max(f64::EPSILON);
    let floor = band * GLYPHS.len();
    let mut out = String::with_capacity(width);
    for col in 0..width {
        let a = slots.get(col * 2).copied().unwrap_or(f64::NAN);
        let b = slots.get(col * 2 + 1).copied().unwrap_or(f64::NAN);
        let v = match (a.is_nan(), b.is_nan()) {
            (true, true) => f64::NAN,
            (true, false) => b,
            (false, true) => a,
            (false, false) => a.max(b),
        };
        if v.is_nan() {
            // The floor row carries the whole window, so it is the row that
            // says a read is missing; the rows above it are air.
            out.push(if band == 0 { ALIGN_GAP_GLYPH } else { ' ' });
            continue;
        }
        let level = if flat {
            levels / 2 - 1
        } else {
            (((v - lo) / span) * (levels - 1) as f64)
                .round()
                .clamp(0.0, (levels - 1) as f64) as usize
        };
        if level < floor {
            // The bar stops below this row, so the row is air.
            out.push(' ');
        } else {
            out.push(GLYPHS[(level - floor).min(GLYPHS.len() - 1)]);
        }
    }
    out
}

// ---------------------------------------------------------------- dashboard

/// The dashboard lives in its own module: seven regions, one time window, and
/// one clock shared by the two plots. This entry point only decides nothing.
pub fn dashboard(f: &mut Frame, area: Rect, app: &App) {
    crate::ui::dash::dashboard(f, area, app);
}

/// The time window a plot draws: one fixed span, whatever the poll period and
/// however full the store is.
///
/// A plot is sized by this window and the panel, never by the samples on hand:
/// the same span of seconds must cover the same columns whether the record is
/// empty, half full or full, and a tick names an instant inside the window.
/// The store is sized to cover the window at the fastest poll, so the window
/// can stay fixed while the poll interval moves.
fn plot_window(_app: &App) -> u64 {
    crate::app::WINDOW_SECS
}

/// The throughput plot: rx above the zero row, tx below it, one scale, one
/// time window, and an axis that names the window actually drawn.
#[cfg(test)]
fn throughput_panel(f: &mut Frame, area: Rect, app: &App) {
    let theme = &app.theme;
    let rx: Vec<u64> = app.history_dl.iter().map(|v| v.max(0.0) as u64).collect();
    let tx: Vec<u64> = app.history_ul.iter().map(|v| v.max(0.0) as u64).collect();
    let samples = rx.len().max(tx.len());
    let secs = ((samples as u64).saturating_mul(app.refresh_ms.max(1)) / 1000).max(1);

    // No sample means no window: a "last 1s" title would be a claim about data
    // that does not exist yet.
    let title = match samples {
        0 => format!("THROUGHPUT · {}", app.graph.name()),
        // One sample is a reading, not a window: naming a span here was a claim
        // about data that does not exist yet.
        1 => format!("THROUGHPUT · {} · 1 sample, collecting", app.graph.name()),
        _ => format!("THROUGHPUT · {} · last {secs}s", app.graph.name()),
    };
    let block = panel(title, theme);
    let inner = block.inner(area);
    f.render_widget(block, area);
    if samples == 0 {
        f.render_widget(
            Paragraph::new(Line::from(Span::styled(
                "waiting for the first sample",
                Style::default().fg(theme.dim),
            ))),
            inner,
        );
        return;
    }

    if inner.height < 4 || inner.width < 16 {
        // No room for a plot: one honest line beats a broken one.
        f.render_widget(
            Paragraph::new(Line::from(Span::styled(
                format!(
                    "down {} · up {}",
                    bps(last(&app.history_dl)),
                    bps(last(&app.history_ul))
                ),
                Style::default().fg(theme.dim),
            ))),
            inner,
        );
        return;
    }

    mirrored_body(f, inner, app);
}

/// The mirrored download/upload body, starting at `inner.y`. The caller owns the
/// block, the empty state and the "no room" line, because the Dashboard and the
/// Signal tab phrase those differently.
fn mirrored_body(f: &mut Frame, inner: Rect, app: &App) {
    let theme = &app.theme;
    let opts = app.chart_opts();
    let rx: Vec<u64> = app.history_dl.iter().map(|v| v.max(0.0) as u64).collect();
    let tx: Vec<u64> = app.history_ul.iter().map(|v| v.max(0.0) as u64).collect();
    let samples = rx.len().max(tx.len());
    let window = plot_window(app);
    let record_secs = ((samples as u64).saturating_mul(app.refresh_ms.max(1)) / 1000).max(1);
    let secs_per_sample = (app.refresh_ms.max(1) / 1000).max(1);
    // One sample is not a trend: it keeps the single column it really is. A
    // reading resampled across the window draws a flat line with a gap after
    // it, which reads as traffic that stopped.
    let collecting = samples == 1;
    let rx_peak = rx.iter().copied().max().unwrap_or(0);
    let tx_peak = tx.iter().copied().max().unwrap_or(0);
    let peak = rx_peak.max(tx_peak).max(1);
    // Split the scales only when the quieter direction would otherwise be a
    // single row, and only when it has something to show.
    let split = rx_peak > 0 && tx_peak > 0 && (rx_peak / tx_peak >= 20 || tx_peak / rx_peak >= 20);

    // The widest label the scale can print: `robust_max` may sit half again
    // above the peak for a steady series, so the gutter is sized for that.
    let top_hint = bps((peak * 3 / 2) as f64);
    // Two cells of the gutter pay for the direction glyph in front of a ceiling.
    let gutter = (top_hint.chars().count() as u16 + 3).clamp(6, 16);
    if inner.width <= gutter + 8 {
        return;
    }
    // The plot is the time window, not the record: it spans the panel, and each
    // sample sits at its age inside the window. The record sets neither the
    // width nor where a tick lands.
    let capacity = (inner.width - gutter) as usize;
    let plot = if collecting {
        Rect {
            x: inner.x + inner.width - 1,
            y: inner.y + 1,
            width: 1,
            height: inner.height - 2,
        }
    } else {
        Rect {
            x: inner.x + gutter,
            y: inner.y + 1,
            width: capacity as u16,
            height: inner.height - 2,
        }
    };

    // The Signal tab gives this panel half a frame: peak and average there
    // would be cut mid-word, so the two live readings keep the row alone.
    let mean = {
        let n = rx.len() + tx.len();
        if n == 0 {
            0
        } else {
            (rx.iter().sum::<u64>() + tx.iter().sum::<u64>()) / n as u64
        }
    };
    let meta = if inner.width >= 56 {
        format!("   peak {} · avg {}", bps(peak as f64), bps(mean as f64))
    } else {
        String::new()
    };
    f.render_widget(
        Paragraph::new(Line::from(vec![
            // Download is ↓ and upload is ↑ wherever a panel names a direction;
            // ▲ and ▼ are the sweep's trend glyphs and cannot mean traffic too.
            Span::styled("↓ ", Style::default().fg(theme.ok)),
            Span::styled(bps(last(&app.history_dl)), Style::default().fg(theme.ok)),
            Span::styled("  ↑ ", Style::default().fg(theme.accent)),
            Span::styled(
                bps(last(&app.history_ul)),
                Style::default().fg(theme.accent),
            ),
            Span::styled(meta, Style::default().fg(theme.dim)),
        ])),
        Rect { height: 1, ..inner },
    );

    // A single reading keeps no baseline: a floor line under one column would
    // read as a series that went quiet.
    let opts = if collecting {
        crate::ui::chart::ChartOpts {
            baseline: false,
            ..opts
        }
    } else {
        opts
    };
    let (rx_plot, tx_plot) = if collecting {
        (rx.clone(), tx.clone())
    } else {
        (
            crate::ui::chart::resample_to_window(&rx, secs_per_sample, window, capacity),
            crate::ui::chart::resample_to_window(&tx, secs_per_sample, window, capacity),
        )
    };
    // A percentile ceiling, not the peak: one burst stays visible as a clipped
    // tower instead of flattening the body of the series onto the floor. The
    // meta line still reports the true peak and average. Only the slots the
    // record reaches are sampled: the empty left of a short history is not a
    // reading, and counting its zeros would flatten the scale.
    let covered = rx_plot.len().saturating_sub(samples.min(rx_plot.len()));
    let rx_clip = crate::ui::chart::robust_max(&rx_plot[covered..], 0.95);
    let tx_clip = crate::ui::chart::robust_max(&tx_plot[covered..], 0.95);
    let (rx_max, tx_max) = if split {
        (rx_clip, tx_clip)
    } else {
        let shared = rx_clip.max(tx_clip);
        (shared, shared)
    };
    let rx_h = crate::ui::chart::render_mirrored_scaled(
        f.buffer_mut(),
        plot,
        &rx_plot,
        &tx_plot,
        rx_max,
        tx_max,
        theme.ok,
        theme.accent,
        opts,
    );

    let mut label = |y: u16, text: String| {
        f.render_widget(
            Paragraph::new(Line::from(Span::styled(
                text,
                Style::default().fg(theme.dim),
            ))),
            Rect {
                x: inner.x,
                y,
                width: gutter,
                height: 1,
            },
        );
    };
    label(plot.y, format!("↓ {}", bps(rx_max as f64)));
    // The zero row needs a row of its own: with `plot.height == 2` the rx half is
    // one row, and a second label there would overwrite the scale with "0".
    if rx_h > 1 {
        label(plot.y + rx_h - 1, "0".to_string());
    }
    // The lower half is upload whether or not the scales split, and a mirrored
    // plot is only readable once both ceilings name their direction.
    if plot.height > rx_h {
        label(
            plot.y + plot.height - 1,
            format!("↑ {}", bps(tx_max as f64)),
        );
    }

    // The axis belongs to the drawn region: a narrow plot cannot hold three
    // ticks, and a status word is not a time span. One sample still says what is
    // happening (the plot is a single column, so the strip spans the panel).
    let axis = if collecting {
        "collecting…".to_string()
    } else {
        let full = crate::ui::chart::time_axis_window(plot.width, window, record_secs);
        if full.chars().count() <= plot.width as usize {
            full
        } else {
            narrow_axis(plot.width, window)
        }
    };
    if !axis.is_empty() {
        let strip = if collecting {
            Rect {
                x: inner.x + gutter,
                width: inner.width - gutter,
                ..plot
            }
        } else {
            plot
        };
        f.render_widget(
            Paragraph::new(Line::from(Span::styled(
                axis,
                Style::default().fg(theme.dim),
            ))),
            Rect {
                x: strip.x,
                y: inner.y + inner.height - 1,
                width: strip.width,
                height: 1,
            },
        );
    }
}

/// The axis for a plot too narrow for three ticks: the window start on the
/// left, `now` on the right, midpoint dropped.
fn narrow_axis(width: u16, secs: u64) -> String {
    let w = width as usize;
    if w < 3 {
        return String::new();
    }
    let left = format!("-{secs}s");
    if w >= left.chars().count() + 4 {
        let pad = w - left.chars().count() - 3;
        format!("{left}{}now", " ".repeat(pad))
    } else {
        "now".to_string()
    }
}

fn last(v: &std::collections::VecDeque<f64>) -> f64 {
    v.back().copied().unwrap_or(0.0)
}

fn signal_lines(app: &App) -> Vec<Line<'static>> {
    let t = &app.theme;
    let Some(s) = &app.snap else {
        return vec![Line::from(Span::styled(
            "waiting for the first sample…",
            Style::default().fg(t.dim),
        ))];
    };
    let sig = &s.signal;
    let mut v = vec![
        kv(
            "RSRP",
            opt_f(sig.rsrp_dbm, "dBm"),
            Style::default().fg(sig.rsrp_dbm.map(|x| t.rsrp_color(x)).unwrap_or(t.dim)),
            t.dim,
        ),
        kv(
            "RSRQ",
            opt_f(sig.rsrq_db, "dB"),
            Style::default().fg(sig.rsrq_db.map(|x| t.rsrq_color(x)).unwrap_or(t.dim)),
            t.dim,
        ),
        kv(
            "SINR",
            opt_f(sig.sinr_db, "dB"),
            Style::default().fg(sig.sinr_db.map(|x| t.sinr_color(x)).unwrap_or(t.dim)),
            t.dim,
        ),
        kv(
            "RSSI",
            opt_f(sig.rssi_dbm, "dBm"),
            Style::default().fg(t.fg),
            t.dim,
        ),
        kv(
            "band",
            format!(
                "{}  {}  {}",
                sig.band.clone().unwrap_or_else(|| "-".into()),
                match (sig.dl_mhz, sig.ul_mhz) {
                    (Some(d), Some(u)) => format!("{d}/{u} MHz"),
                    _ => "-".into(),
                },
                match (&sig.dl_bw, &sig.ul_bw) {
                    (Some(d), Some(u)) => format!("({d}/{u})"),
                    _ => String::new(),
                }
            ),
            Style::default().fg(t.accent),
            t.dim,
        ),
    ];
    v.push(kv(
        "cell",
        format!(
            "PCI {} · EARFCN {} · {}",
            sig.pci.map(|p| p.to_string()).unwrap_or_else(|| "-".into()),
            sig.earfcn.clone().unwrap_or_else(|| "-".into()),
            sig.tm.clone().unwrap_or_default()
        ),
        Style::default().fg(t.fg),
        t.dim,
    ));
    let secondary = sig
        .dl_mcs_secondary
        .map(|m| format!("/{m}"))
        .unwrap_or_default();
    v.push(kv(
        "mcs",
        format!(
            "DL {}{} · UL {} · CQI {} · quality {}",
            sig.dl_mcs
                .map(|m| m.to_string())
                .unwrap_or_else(|| "-".into()),
            secondary,
            sig.ul_mcs
                .map(|m| m.to_string())
                .unwrap_or_else(|| "-".into()),
            cqi_label(sig.cqi),
            app.signal_quality()
        ),
        Style::default().fg(t.fg),
        t.dim,
    ));
    v
}

/// How old a result is, from two unix seconds. Pure, so a test passes `now`.
pub fn age_label(at_unix: u64, now_unix: u64) -> String {
    let secs = now_unix.saturating_sub(at_unix);
    match secs {
        0..=59 => format!("{secs}s ago"),
        60..=3599 => format!("{}m ago", secs / 60),
        _ => format!("{}h ago", secs / 3600),
    }
}

fn speed_lines(app: &App) -> Vec<Line<'static>> {
    let t = &app.theme;
    let Some(s) = &app.snap else {
        return vec![Line::from("waiting…")];
    };
    let tr = &s.traffic;
    let mut v = vec![
        Line::from(vec![
            Span::styled("↓ ", Style::default().fg(t.ok)),
            Span::styled(
                bps(tr.dl_rate_bytes as f64),
                Style::default().fg(t.ok).add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(vec![
            Span::styled("↑ ", Style::default().fg(t.accent)),
            Span::styled(
                bps(tr.ul_rate_bytes as f64),
                Style::default().fg(t.accent).add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(""),
        kv(
            "session",
            format!(
                "{} ↓ / {} ↑ ({})",
                bytes(tr.session_dl_bytes),
                bytes(tr.session_ul_bytes),
                dur(tr.session_secs)
            ),
            Style::default().fg(t.value),
            t.dim,
        ),
        kv(
            "total",
            format!(
                "{} ↓ / {} ↑ ({})",
                bytes(tr.total_dl_bytes),
                bytes(tr.total_ul_bytes),
                dur(tr.total_secs)
            ),
            Style::default().fg(t.value),
            t.dim,
        ),
    ];
    // One line only: the LINK panel is seven rows, and a second line either
    // clips or pushes the whole column taller.
    if let Some(r) = &app.speed {
        v.push(kv(
            "test",
            format!(
                "↓ {} · ↑ {} · {:.1} s · {}",
                bitrate(r.download_bps),
                bitrate(r.upload_bps),
                r.down_secs,
                age_label(r.at_unix, crate::app::unix_now())
            ),
            Style::default().fg(t.fg),
            t.dim,
        ));
    }
    v
}

fn nr_lines(app: &App) -> Vec<Line<'static>> {
    let t = &app.theme;
    let nr = app.snap.as_ref().and_then(|s| s.signal.nr.as_ref());
    match nr.filter(|n| n.has_figure()) {
        Some(nr) => vec![
            kv(
                "RSRP",
                opt_f(nr.rsrp_dbm, "dBm"),
                Style::default().fg(t.fg),
                t.dim,
            ),
            kv(
                "SINR",
                opt_f(nr.sinr_db, "dB"),
                Style::default().fg(t.fg),
                t.dim,
            ),
            kv(
                "band",
                nr.band.clone().unwrap_or_else(|| "-".into()),
                Style::default().fg(t.accent),
                t.dim,
            ),
        ],
        None => {
            let endc = app
                .snap
                .as_ref()
                .map(|s| s.connection.endc)
                .unwrap_or(false);
            // A partial NR block (an MCS, a bandwidth) is no NR figure, and
            // the ENDC line is then still the only NR fact worth a row.
            let why = if nr.is_some() {
                "no NR figure in this read"
            } else {
                "not exposed by this firmware"
            };
            vec![
                Line::from(Span::styled(why, Style::default().fg(t.dim))),
                Line::from(Span::styled(
                    format!(
                        "ENDC {} · NR bars {}",
                        if endc { "on" } else { "off" },
                        app.snap.as_ref().map(|s| s.connection.nr_bars).unwrap_or(0)
                    ),
                    Style::default().fg(t.dim),
                )),
            ]
        }
    }
}

fn connection_lines(app: &App) -> Vec<Line<'static>> {
    let t = &app.theme;
    let Some(s) = &app.snap else {
        return vec![Line::from("waiting…")];
    };
    let c = &s.connection;
    vec![
        kv(
            "network",
            format!("{} ({})", s.plmn.name, s.plmn.numeric),
            Style::default().fg(t.fg),
            t.dim,
        ),
        kv(
            "status",
            format!(
                "{} · {} · ENDC {}",
                c.status,
                c.net_type,
                if c.endc { "on" } else { "off" }
            ),
            Style::default().fg(t.ok),
            t.dim,
        ),
        kv(
            "wan",
            s.device.wan_ip.clone().unwrap_or_else(|| "-".into()),
            Style::default().fg(t.fg),
            t.dim,
        ),
        kv(
            "lan",
            format!("{} · {} clients", router_shown(app, s), s.clients.len()),
            Style::default().fg(t.fg),
            t.dim,
        ),
    ]
}

// ------------------------------------------------------------------- bands

/// `B1+B3+B20`
fn plus_list(bands: &[u8]) -> String {
    bands
        .iter()
        .map(|b| format!("B{b}"))
        .collect::<Vec<_>>()
        .join("+")
}

/// A class the device runs today that this tick drops entirely, named with its
/// bands. A class the device already had empty is not news, so it stays quiet.
fn empty_class_warning(app: &App) -> Option<String> {
    let on_device = app.bands_on_device();
    for (cls, members) in app.bands_by_class() {
        if cls == crate::router::bands::BandClass::Other {
            continue;
        }
        let device_uses_it = members.iter().any(|b| on_device.contains(&(*b as u8)));
        let tick_drops_it = members
            .iter()
            .all(|b| !app.bands_selected.contains(&(*b as u8)));
        if device_uses_it && tick_drops_it {
            let names = members
                .iter()
                .map(|b| format!("B{b}"))
                .collect::<Vec<_>>()
                .join(" ");
            return Some(format!(
                "no {} band ticked: none of {} is in the merge",
                cls.label(),
                names
            ));
        }
    }
    None
}

/// The firmware's mode code as the panel spells it, in one place so `now` and
/// `last` cannot drift apart.
fn mode_label(code: &str) -> &str {
    match code {
        "00" => "Auto",
        "03" => "4G only",
        "08" => "5G NR",
        other => other,
    }
}

// ------------------------------------------------------------------- bands

/// Frequency and duplex per LTE band. The snapshot's signal block carries no
/// frequency column, so the panel reads the band number into this table; a band
/// it does not list renders "-" rather than a guess.
pub(crate) fn band_radio(band: u8) -> Option<(&'static str, &'static str)> {
    Some(match band {
        1 => ("2100", "FDD"),
        2 => ("1900", "FDD"),
        3 => ("1800", "FDD"),
        4 => ("1700", "FDD"),
        5 => ("850", "FDD"),
        7 => ("2600", "FDD"),
        8 => ("900", "FDD"),
        12 => ("700", "FDD"),
        13 => ("700", "FDD"),
        17 => ("700", "FDD"),
        20 => ("800", "FDD"),
        26 => ("850", "FDD"),
        28 => ("700", "FDD"),
        32 => ("1500", "SDL"),
        34 => ("2000", "TDD"),
        38 => ("2600", "TDD"),
        39 => ("1900", "TDD"),
        40 => ("2300", "TDD"),
        41 => ("2500", "TDD"),
        42 => ("3500", "TDD"),
        43 => ("3700", "TDD"),
        46 => ("5200", "TDD"),
        48 => ("3500", "TDD"),
        66 => ("1700", "FDD"),
        71 => ("600", "FDD"),
        _ => return None,
    })
}

/// Fixed domains: the bar means the same thing on every frame, so a moving
/// sample does not move the scale with it. One declaration, read by the gauges
/// and by the antenna judgement, so a bar and a verdict never disagree.
pub const RSRP_RANGE: (f32, f32) = (-140.0, -44.0);
pub const RSRQ_RANGE: (f32, f32) = (-20.0, -3.0);
pub const SINR_RANGE: (f32, f32) = (-10.0, 30.0);

/// The last few RSRP samples as a single row, drawn from the same ring the
/// Signal graphs read. Eight levels, RSRP domain, oldest on the left.
fn history_strip(app: &App, cells: usize) -> String {
    const GLYPHS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    if cells == 0 {
        return String::new();
    }
    let (lo, hi) = RSRP_RANGE;
    app.net
        .radio
        .samples()
        .rev()
        .filter_map(|s| s.rsrp_dbm)
        .take(cells)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .map(|v| {
            let f = ((v - lo) / (hi - lo)).clamp(0.0, 0.999);
            GLYPHS[(f * 8.0) as usize]
        })
        .collect()
}

fn dash(text: Option<String>) -> String {
    match text {
        Some(v) if !v.trim().is_empty() => v,
        _ => "-".into(),
    }
}

/// The band mask as the router holds it: 64 cells, one per band number, filled
/// when ticked, shaded when advertised and not ticked.
fn mask_lines(app: &App, width: usize) -> Vec<Line<'static>> {
    let t = &app.theme;
    let mut out: Vec<Line<'static>> = Vec::new();
    let supported: Vec<u8> = app.bands_supported.iter().map(|b| *b as u8).collect();
    let hex = app.band_mask_hex();
    let advertised_hex = app
        .snap
        .as_ref()
        .and_then(|s| s.all_bands_mask.clone())
        .unwrap_or_else(|| "unknown".into());
    out.push(Line::from(Span::styled(
        truncate(
            &format!("{advertised_hex} advertised · {hex} ticked"),
            width,
        ),
        Style::default().fg(t.dim),
    )));

    // 32 cells need 35 columns; below that the mask wraps to 16 so all 64
    // bits stay on screen.
    let per_row = if width >= 66 { 32 } else { 16 };
    let mut bit: u8 = 0;
    while bit < 64 {
        let mut cells = String::new();
        let mut ruler = " ".repeat(per_row);
        for i in 0..per_row {
            let idx = bit + i as u8;
            if idx >= 64 {
                break;
            }
            cells.push(if supported.contains(&(idx + 1)) {
                if app.bands_selected.contains(&(idx + 1)) {
                    '█'
                } else {
                    '▒'
                }
            } else if app.bands_selected.contains(&(idx + 1)) {
                '█'
            } else {
                '·'
            });
        }
        for mark in (0..per_row).step_by(8) {
            let idx = bit as usize + mark;
            if idx >= 64 {
                break;
            }
            let text = idx.to_string();
            if mark + text.len() <= per_row {
                ruler.replace_range(mark..mark + text.len(), &text);
            }
        }
        out.push(Line::from(vec![
            Span::styled(format!("{:<3}", bit), Style::default().fg(t.dim)),
            Span::styled(cells, Style::default().fg(t.fg)),
        ]));
        out.push(Line::from(Span::styled(
            format!("{:<3}{ruler}", " "),
            Style::default().fg(t.dim),
        )));
        bit += per_row as u8;
    }
    out.push(Line::from(Span::styled(
        "█ ticked  ▒ advertised not ticked  · not advertised  ! preset only",
        Style::default().fg(t.dim),
    )));
    out
}

/// Saved tick sets. Tall panels give each preset two rows (name, then
/// its count and whether the device advertises all of it); short panels keep one
/// row per preset.
fn presets_lines(app: &App, width: usize, vertical: bool) -> Vec<Line<'static>> {
    let t = &app.theme;
    let mut out: Vec<Line<'static>> = Vec::new();
    if app.band_presets.is_empty() {
        out.push(Line::from(Span::styled(
            "no presets saved · s saves the tick set",
            Style::default().fg(t.dim),
        )));
        return out;
    }
    for (i, preset) in app.band_presets.iter().enumerate() {
        let missing = app.preset_missing(i);
        let selected = app.preset_cursor == Some(i);
        let style = if selected {
            Style::default()
                .fg(active_text_colour(t))
                .bg(t.accent)
                .add_modifier(Modifier::BOLD)
        } else if missing.is_empty() {
            Style::default().fg(t.accent)
        } else {
            Style::default().fg(t.warn)
        };
        if vertical {
            let marked = if missing.is_empty() {
                format!("{}:{}", i + 1, preset.name)
            } else {
                format!("{}:{}!", i + 1, preset.name)
            };
            out.push(Line::from(Span::styled(truncate(&marked, width), style)));
            let note = if missing.is_empty() {
                format!("{} bands · device", preset.bands.len())
            } else {
                format!(
                    "{} bands · preset only · lacks {}",
                    preset.bands.len(),
                    plus_list(&missing)
                )
            };
            out.push(Line::from(Span::styled(
                format!("  {}", truncate(&note, width.saturating_sub(2))),
                Style::default().fg(t.dim),
            )));
        } else {
            let text = format!(
                "{}:{}{}",
                i + 1,
                preset.name,
                if missing.is_empty() { "" } else { "!" }
            );
            out.push(Line::from(Span::styled(truncate(&text, width), style)));
        }
    }
    out.push(Line::from(Span::styled(
        truncate("s saves the tick set · x deletes", width),
        Style::default().fg(t.dim),
    )));
    out
}

/// Settled writes of this session, newest first. Memory only: the
/// footer says so, because a panel that looked like a file would be a lie.
/// `rows` is the lines the caller can actually draw, footer included: the
/// newest write may spend the rows its verdict needs, and only what is left
/// after the older rows and that footer. A wrap wider than the budget would be
/// cut again by the panel, which drops the footer first and leaves the log
/// unable to say what it is.
fn log_lines(app: &App, width: usize, rows: usize) -> Vec<Line<'static>> {
    let t = &app.theme;
    let mut out: Vec<Line<'static>> = Vec::new();
    if app.band_log.is_empty() {
        out.push(Line::from(Span::styled(
            "no writes this session",
            Style::default().fg(t.dim),
        )));
    } else {
        // One row for the footer, one for every older write, and at most three
        // for the newest.
        let spare = rows
            .saturating_sub(1)
            .saturating_sub(app.band_log.len().saturating_sub(1));
        let newest_rows = spare.clamp(1, 3);
        for (i, entry) in app.band_log.iter().enumerate() {
            let style = if entry.ok {
                Style::default().fg(t.ok)
            } else {
                Style::default().fg(t.danger)
            };
            let text = format!("{} · {}", entry.what, entry.verdict);
            let budget = width.saturating_sub(6);
            let allowed = if i == 0 { newest_rows } else { 1 };
            for (row, part) in wrap_to_cells(&text, budget, allowed)
                .into_iter()
                .enumerate()
            {
                out.push(Line::from(vec![
                    Span::styled(
                        if row == 0 {
                            format!("{:>5} ", dur(entry.at.elapsed().as_secs()))
                        } else {
                            " ".repeat(6)
                        },
                        Style::default().fg(t.dim),
                    ),
                    Span::styled(part, style),
                ]));
            }
        }
    }
    out.push(Line::from(Span::styled(
        "session only · not persisted",
        Style::default().fg(t.dim),
    )));
    out
}

/// The width of the row names in the band matrix.
pub(crate) const BANDS_LABEL_W: usize = 10;
/// The narrowest band column: a band number and one cell of air.
const BANDS_CELL_MIN: usize = 4;
/// The widest band column, so a short band list stays one glance wide.
const BANDS_CELL_MAX: usize = 9;
/// The width of the band names in the band history.
const BANDS_HISTORY_LABEL_W: usize = 5;
/// The rows a band history needs to say anything: its borders, one band and
/// the two rows of its time axis.
const BANDS_HISTORY_MIN_H: u16 = 5;
/// Reads a band needs before its median is shown in the history table.
const BANDS_MEDIAN_MIN_READS: usize = 10;
/// The thickest a band strip grows when the history has rows to spare.
const BANDS_STRIP_MAX_H: usize = 3;

/// The rows the band history fills at most: its borders, every seen band at
/// the thickest strip, the time axis, the per band table, and the band and
/// carrier changes with their heading, then the legend.
fn bands_history_need(app: &App) -> u16 {
    if app.net.radio.samples().next().is_none() {
        // The borders and the one line that says no read has arrived.
        return 3;
    }
    use crate::radio::RadioEventKind;
    let n = bands_seen(app).len();
    let changes = app
        .radio_events()
        .iter()
        .filter(|e| {
            matches!(
                e.kind,
                RadioEventKind::BandChanged | RadioEventKind::CarrierChanged
            )
        })
        .count();
    let strips = if n == 0 { 1 } else { n * BANDS_STRIP_MAX_H };
    let table = if n == 0 { 0 } else { 1 + n };
    let need = 2 + strips + 2 + table + 1 + changes.max(1) + 1;
    u16::try_from(need)
        .unwrap_or(u16::MAX)
        .max(BANDS_HISTORY_MIN_H)
}

/// The Bands tab, top to bottom: the carrier the radio serves and what it
/// reports about NR and carrier aggregation, what each source says per band,
/// the bands this session saw serve, the CONTROL line, the configuration read
/// back beside the draft, and the write safety. Everything above the line is
/// read; only the zones under it lead to a write. The history only takes the
/// rows the other zones leave once each has what it wants.
const BANDS_ZONES: [RadioZone; 6] = [
    RadioZone {
        min: 5,
        want: 6,
        drop: 2,
        grow: false,
    },
    RadioZone {
        min: 5,
        want: 10,
        drop: 1,
        grow: false,
    },
    RadioZone {
        min: 0,
        want: 0,
        drop: 0,
        grow: true,
    },
    RadioZone {
        min: 1,
        want: 1,
        drop: 0,
        grow: false,
    },
    RadioZone {
        min: 4,
        want: 6,
        drop: 0,
        grow: false,
    },
    RadioZone {
        min: 4,
        want: 7,
        drop: 0,
        grow: false,
    },
];

pub fn bands_tab(f: &mut Frame, area: Rect, app: &App) {
    let t = &app.theme;
    if app.snap.is_none() {
        collecting(f, area, "BANDS", t);
        return;
    }
    if area.height < 14 || area.width < 40 {
        f.render_widget(
            Paragraph::new(size_notice("bands", area.width as usize)),
            area,
        );
        return;
    }
    // The configuration asks for its three rows and the warnings it carries,
    // so a row it would leave blank goes to a zone that can fill it.
    let mut zones = BANDS_ZONES;
    zones[4].want = (5 + proposal_warnings(app).len() as u16).min(zones[4].want);
    let mut heights = radio_zones(&zones, area.height);
    // A history under its floor would draw an axis with no band on it, so
    // those rows go to the write safety, up to the rows it fills; the rest
    // stay under the last panel.
    if heights[2] < BANDS_HISTORY_MIN_H {
        heights[5] = (heights[5] + heights[2]).min(zones[5].want.max(heights[5]));
        heights[2] = 0;
    }
    // A history taller than its content would draw blank rows inside its
    // border, so the rows past its need stay under the last panel instead.
    heights[2] = heights[2].min(bands_history_need(app));
    let zones = zone_areas(area, &heights);
    if let Some(r) = zones[0] {
        bands_monitor(f, r, app);
    }
    if let Some(r) = zones[1] {
        bands_matrix(f, r, app);
    }
    if let Some(r) = zones[2] {
        bands_history(f, r, app);
    }
    if let Some(r) = zones[3] {
        bands_control_line(f, r, app);
    }
    if let Some(r) = zones[4] {
        bands_config(f, r, app);
    }
    if let Some(r) = zones[5] {
        bands_safety(f, r, app);
    }
}

/// The rows a panel can hold: each row carries a rank, the lowest ranks are
/// kept, and the kept rows are drawn in the order they were given.
fn ranked_rows(rows: Vec<(u8, Line<'static>)>, room: usize) -> Vec<Line<'static>> {
    let mut order: Vec<usize> = (0..rows.len()).collect();
    order.sort_by_key(|i| (rows[*i].0, *i));
    let mut keep = vec![false; rows.len()];
    for i in order.into_iter().take(room) {
        keep[i] = true;
    }
    rows.into_iter()
        .zip(keep)
        .filter(|(_, k)| *k)
        .map(|((_, line), _)| line)
        .collect()
}

fn draw_rows(f: &mut Frame, area: Rect, block: Block<'static>, rows: Vec<(u8, Line<'static>)>) {
    let room = area.height.saturating_sub(2) as usize;
    let lines: Vec<Line<'static>> = ranked_rows(rows, room)
        .into_iter()
        .map(|mut line| {
            line.spans.insert(0, Span::raw(" "));
            line
        })
        .collect();
    f.render_widget(Paragraph::new(lines).block(block), area);
}

/// The LTE band number the radio serves, from the signal block.
fn serving_band(app: &App) -> Option<u32> {
    app.snap
        .as_ref()
        .and_then(|s| s.signal.band.as_deref())
        .and_then(|b| b.strip_prefix('B'))
        .and_then(|n| n.parse().ok())
}

/// The LTE bands a radio read of this session or recording carried.
fn bands_seen(app: &App) -> Vec<u32> {
    let mut seen: Vec<u32> = app
        .net
        .radio
        .samples()
        .filter_map(|s| s.band.as_deref())
        .filter_map(|b| b.strip_prefix('B').and_then(|n| n.parse().ok()))
        .collect();
    seen.sort_by_key(|b| (crate::router::bands::class_of(*b as u8), *b));
    seen.dedup();
    seen
}

/// The carrier the radio serves and what the router says about NR and a
/// second carrier. A field the firmware did not send prints "-" and is never
/// inferred, and an allowed band is never shown as a carrier.
fn bands_monitor(f: &mut Frame, area: Rect, app: &App) {
    let t = &app.theme;
    let Some(s) = app.snap.as_ref() else {
        return;
    };
    let dim = Style::default().fg(t.dim);
    let fg = Style::default().fg(t.fg);
    let cells = zone_row(area, &[3, 2]);
    let (left, right) = (cells[0], cells[1]);
    let lw = left.width.saturating_sub(3) as usize;
    let rw = right.width.saturating_sub(3) as usize;

    let lte = s.signal.band.clone().unwrap_or_else(|| "-".into());
    let radio = lte
        .strip_prefix('B')
        .and_then(|n| n.parse::<u8>().ok())
        .and_then(band_radio);
    let device_mode = s
        .net_mode
        .network_mode
        .clone()
        .unwrap_or_else(|| "-".into());
    let mut head = vec![
        Span::styled(
            format!(" {lte} LTE "),
            Style::default()
                .fg(active_text_colour(t))
                .bg(t.accent)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled("serving", dim),
        Span::styled(format!(" · {}", mode_label(&device_mode)), dim),
    ];
    let nr_band = s.signal.nr.as_ref().and_then(|n| n.band.clone());
    if let Some(nr) = &nr_band {
        head.push(Span::styled(format!(" · {nr} NR"), fg));
    }
    let mhz = match s.signal.dl_mhz {
        Some(m) => format!("{m} MHz"),
        None => match radio {
            Some((mhz, _)) => format!("{mhz} MHz"),
            None => "-".into(),
        },
    };
    let bw = dash(s.signal.dl_bw.clone());
    let duplex = radio.map(|r| r.1.to_string()).unwrap_or_else(|| "-".into());
    let tm = dash(s.signal.tm.clone());
    let link = format!("link {mhz} · {bw} · {duplex} · {tm}");
    let mut ids: Vec<String> = Vec::new();
    if let Some(pci) = s.signal.pci {
        ids.push(format!("PCI {pci}"));
    }
    if let Some(mcs) = s.signal.dl_mcs {
        ids.push(format!("MCS {mcs}"));
    }
    if let Some(tac) = s.signal.tac {
        ids.push(format!("TAC {tac}"));
    }
    if ids.is_empty() {
        ids.push("-".into());
    }
    let ids = ids.join(" · ");
    let earfcn = format!("EARFCN {}", dash(s.signal.earfcn.clone()));
    let with_earfcn = format!("{ids} · {earfcn}");
    let mut carrier = vec![
        (0, Line::from(head)),
        (1, Line::from(Span::styled(truncate(&link, lw), fg))),
    ];
    // A panel short of a fourth row joins the ids and the EARFCN on one line;
    // once a fourth row fits, the EARFCN takes it instead of leaving it blank
    // beside the NR panel.
    if with_earfcn.chars().count() <= lw && left.height < 6 {
        carrier.push((2, Line::from(Span::styled(with_earfcn, fg))));
    } else {
        carrier.push((2, Line::from(Span::styled(truncate(&ids, lw), fg))));
        carrier.push((3, Line::from(Span::styled(truncate(&earfcn, lw), dim))));
    }
    let title = fit_form(
        lw,
        &[
            "SERVING CELL · active LTE carrier".into(),
            "SERVING CELL".into(),
        ],
    );
    draw_rows(f, left, panel(title, t), carrier);

    let nr_row = match s
        .signal
        .nr
        .as_ref()
        .and_then(|n| n.band.clone().map(|b| (b, n)))
    {
        Some((band, nr)) => {
            let mut row = format!("{band} serving");
            if let Some(rank) = nr.rank {
                row.push_str(&format!(" · rank {rank}"));
            }
            if let Some(bw) = nr.dl_bw.clone() {
                row.push_str(&format!(" · {bw}"));
            }
            Span::styled(truncate(&row, rw), fg)
        }
        None => Span::styled(truncate("no NR band reported", rw), dim),
    };
    let ca_row = match s.signal.dl_mcs_secondary {
        Some(mcs) => Span::styled(
            truncate(&format!("CA · secondary DL carrier · MCS {mcs}"), rw),
            fg,
        ),
        None => Span::styled(truncate("CA · no second carrier reported", rw), dim),
    };
    let endc = format!(
        "ENDC {} · NR bars {}",
        if s.connection.endc { "on" } else { "off" },
        s.connection.nr_bars
    );
    let report = vec![
        (0, Line::from(nr_row)),
        (1, Line::from(ca_row)),
        (2, Line::from(Span::styled(truncate(&endc, rw), dim))),
        (
            3,
            Line::from(Span::styled(
                truncate("an allowed band is not a carrier", rw),
                dim,
            )),
        ),
    ];
    let title = fit_form(
        rw,
        &[
            "NR · CARRIER AGGREGATION · as reported".into(),
            "NR · CA · as reported".into(),
            "NR · CA".into(),
        ],
    );
    draw_rows(f, right, panel(title, t), report);
}

/// One column per band and one row per source: the class, the band (bracketed
/// when ticked, `!` when the device never advertised it), what the device
/// supports, what its mask allows, what the draft changes, what this session
/// saw, and what serves now. A band list wider than the panel scrolls with
/// the cursor and the title says how many are shown.
fn bands_matrix(f: &mut Frame, area: Rect, app: &App) {
    let t = &app.theme;
    let dim = Style::default().fg(t.dim);
    let inner_w = area.width.saturating_sub(3) as usize;
    let order = app.bands_in_draw_order();
    let supported_n = app.bands_supported.len();
    if order.is_empty() {
        let title = fit_form(inner_w, &["BAND MATRIX".into()]);
        draw_rows(
            f,
            area,
            panel(title, t),
            vec![(
                0,
                Line::from(Span::styled(
                    truncate("the router has not listed its bands yet", inner_w),
                    dim,
                )),
            )],
        );
        return;
    }
    let device_known = app
        .snap
        .as_ref()
        .is_some_and(|s| s.net_mode.lte_band.is_some());
    let on_device = app.bands_on_device();
    let serving = serving_band(app);
    let seen = bands_seen(app);
    let ticked = |b: u32| app.bands_selected.contains(&(b as u8));
    let advertised = |b: u32| app.bands_supported.contains(&b);
    let token = |b: u32| {
        let mut s = if ticked(b) {
            format!("[B{b}]")
        } else {
            format!("B{b}")
        };
        if !advertised(b) {
            s.push('!');
        }
        s
    };
    let longest = order
        .iter()
        .map(|b| token(*b).chars().count())
        .max()
        .unwrap_or(2);
    let span = inner_w.saturating_sub(BANDS_LABEL_W + 1);
    let floor = (longest + 1).max(BANDS_CELL_MIN);
    let cell = (span / order.len()).clamp(floor, BANDS_CELL_MAX.max(floor));
    // A matrix wider than the panel scrolls with the cursor, and its class
    // row names every class the scroll hides on either side.
    let cursor = app.band_cursor.min(order.len() - 1);
    let classes = |bands: &[u32]| {
        let mut names: Vec<&'static str> = Vec::new();
        for b in bands {
            let name = crate::router::bands::class_of(*b as u8).label();
            if !names.contains(&name) {
                names.push(name);
            }
        }
        names.join(" ")
    };
    let window = |visible: usize| {
        let first = cursor
            .saturating_sub(visible / 2)
            .min(order.len() - visible);
        let right = classes(&order[first + visible..]);
        let hint = if right.is_empty() {
            None
        } else {
            Some(format!(" ▸ {right}"))
        };
        (first, hint)
    };
    let mut visible = (span / cell).clamp(1, order.len());
    let (mut first, mut right_hint) = window(visible);
    while visible > 1 {
        let hint_w = right_hint.as_ref().map_or(0, |h| h.chars().count());
        if visible * cell + hint_w <= span {
            break;
        }
        visible -= 1;
        (first, right_hint) = window(visible);
    }
    let shown = &order[first..first + visible];
    let left_hint =
        (first > 0).then(|| truncate(&format!("◂ {}", classes(&order[..first])), BANDS_LABEL_W));

    let label = |name: &str| Span::styled(format!("{name:<w$} ", w = BANDS_LABEL_W), dim);
    let mark_row = |name: &str, mark: &dyn Fn(u32) -> (String, Style)| {
        let mut spans = vec![label(name)];
        for b in shown {
            let (text, style) = mark(*b);
            // The padding is unstyled, so an underline or the cursor's fill
            // marks the band itself and not the gap to the next column.
            let pad = cell.saturating_sub(text.chars().count());
            spans.push(Span::styled(text, style));
            spans.push(Span::raw(" ".repeat(pad)));
        }
        Line::from(spans)
    };

    let mut class_row: Vec<char> = vec![' '; visible * cell];
    let mut col = 0;
    while col < visible {
        let cls = crate::router::bands::class_of(shown[col] as u8);
        let mut end = col;
        while end < visible && crate::router::bands::class_of(shown[end] as u8) == cls {
            end += 1;
        }
        let room = (end - col) * cell - 1;
        for (k, ch) in cls.label().chars().take(room).enumerate() {
            class_row[col * cell + k] = ch;
        }
        col = end;
    }
    let mut class_line = Line::from(vec![
        label(left_hint.as_deref().unwrap_or("class")),
        Span::styled(class_row.into_iter().collect::<String>(), dim),
    ]);
    if let Some(hint) = right_hint {
        class_line
            .spans
            .push(Span::styled(hint, Style::default().fg(t.warn)));
    }

    let cursor_band = order[cursor];
    let band_line = mark_row("band", &|b| {
        let mut style = if !advertised(b) {
            Style::default().fg(t.warn)
        } else if ticked(b) {
            Style::default().fg(t.ok).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(t.fg)
        };
        if Some(b) == serving {
            style = style.add_modifier(Modifier::UNDERLINED);
        }
        if b == cursor_band {
            style = Style::default()
                .fg(active_text_colour(t))
                .bg(t.accent)
                .add_modifier(Modifier::BOLD);
        }
        (token(b), style)
    });
    let supported_line = mark_row("supported", &|b| {
        if advertised(b) {
            ("✓".into(), Style::default().fg(t.ok))
        } else {
            ("!".into(), Style::default().fg(t.warn))
        }
    });
    let allowed_line = mark_row("allowed", &|b| {
        if !device_known {
            ("?".into(), dim)
        } else if on_device.contains(&(b as u8)) {
            ("■".into(), Style::default().fg(t.fg))
        } else {
            ("·".into(), dim)
        }
    });
    let draft_line = mark_row("draft", &|b| {
        let on = on_device.contains(&(b as u8));
        match (ticked(b), on || !device_known) {
            (true, true) => ("■".into(), Style::default().fg(t.fg)),
            (true, false) => ("+".into(), Style::default().fg(t.warn)),
            (false, true) if device_known => ("−".into(), Style::default().fg(t.warn)),
            _ => ("·".into(), dim),
        }
    });
    let seen_line = mark_row("seen", &|b| {
        if seen.contains(&b) {
            ("●".into(), Style::default().fg(t.accent))
        } else {
            ("·".into(), dim)
        }
    });
    let serving_line = mark_row("serving", &|b| {
        if Some(b) == serving {
            (
                "PCC".into(),
                Style::default().fg(t.ok).add_modifier(Modifier::BOLD),
            )
        } else {
            ("·".into(), dim)
        }
    });
    let legend = fit_form(
        inner_w,
        &[
            "[B] ticked  ✓ supported  ! not advertised  ■ allowed  + add  − remove  ● seen this session  PCC serving".into(),
            "[B] ticked  ! not advertised  ■ allowed  + add  − remove  ● seen this session".into(),
            "[B] ticked  ■ allowed  + add  − remove  ● seen".into(),
        ],
    );
    let rows = vec![
        (1, class_line),
        (0, band_line),
        (4, supported_line),
        (2, allowed_line),
        (3, draft_line),
        (6, seen_line),
        (5, serving_line),
        (7, Line::from(Span::styled(legend, dim))),
    ];
    let more = if visible < order.len() {
        format!(" · {visible} of {} shown", order.len())
    } else {
        String::new()
    };
    let title = fit_form(
        inner_w,
        &[
            format!("BAND MATRIX · {supported_n} supported · cursor B{cursor_band}{more}"),
            format!("BAND MATRIX · cursor B{cursor_band}{more}"),
            "BAND MATRIX".into(),
        ],
    );
    draw_rows(f, area, panel(title, t), rows);
}

/// Which LTE band served each stretch of this session or recording, one row
/// per band a read carried, on one time axis from the oldest read kept to
/// now. A column with no read holds the previous read while the gap is within
/// the polling interval and shows silence after that. It names what served,
/// never spectrum, load or speed.
fn bands_history(f: &mut Frame, area: Rect, app: &App) {
    let t = &app.theme;
    let dim = Style::default().fg(t.dim);
    let ascii = app.graph.is_ascii();
    let inner_w = area.width.saturating_sub(3) as usize;
    let title = fit_form(
        inner_w,
        &[
            "OBSERVED BAND HISTORY · this session · what served, not spectrum or speed".into(),
            "BAND HISTORY · this session".into(),
            "BAND HISTORY".into(),
        ],
    );
    let block = panel(title, t);
    let inner = block.inner(area);
    f.render_widget(block, area);
    let inner = Rect {
        x: inner.x.saturating_add(1).min(inner.right()),
        width: inner.width.saturating_sub(1),
        ..inner
    };
    let samples: Vec<&crate::network::radio::RadioSample> = app.net.radio.samples().collect();
    let cols = (inner.width as usize).saturating_sub(BANDS_HISTORY_LABEL_W + 1);
    let (Some(oldest), Some(clock)) = (samples.first(), app.radio_clock()) else {
        f.render_widget(
            Paragraph::new(Span::styled("no radio read in this session yet", dim)),
            inner,
        );
        return;
    };
    if cols < 8 || inner.height == 0 {
        return;
    }
    let start = oldest.at_ms;
    let span_ms = clock.saturating_sub(start).max(1);
    let col_of = |at: u64| {
        ((u128::from(at.saturating_sub(start)) * cols as u128) / u128::from(span_ms + 1)) as usize
    };
    let col_start = |c: usize| start + (u128::from(span_ms) * c as u128 / cols as u128) as u64;
    let cadence = app.radio_cadence_ms();
    let band_of = |s: &crate::network::radio::RadioSample| {
        s.band
            .as_deref()
            .and_then(|b| b.strip_prefix('B'))
            .and_then(|n| n.parse::<u32>().ok())
    };
    // Some(Some(band)) served, Some(None) a read without a band, None silence.
    let mut columns: Vec<Option<Option<u32>>> = vec![None; cols];
    let mut read = vec![false; cols];
    for s in &samples {
        let c = col_of(s.at_ms).min(cols - 1);
        columns[c] = Some(band_of(s));
        read[c] = true;
    }
    let mut last: Option<(u64, Option<u32>)> = None;
    let mut next = samples.iter().peekable();
    for c in 0..cols {
        while let Some(s) = next.peek() {
            if col_of(s.at_ms).min(cols - 1) <= c {
                last = Some((s.at_ms, band_of(s)));
                next.next();
            } else {
                break;
            }
        }
        if !read[c] {
            if let Some((at, band)) = last {
                if !crate::network::radio::is_missed_read(col_start(c).saturating_sub(at), cadence)
                {
                    columns[c] = Some(band);
                }
            }
        }
    }
    let seen = bands_seen(app);
    let height = inner.height as usize;
    let axis = if height >= 3 { 2 } else { 0 };
    let legend = usize::from(height > seen.len() + axis && height >= 4);
    let band_rows = height.saturating_sub(axis + legend).min(seen.len()).max(1);
    let (served, other, silent) = if ascii {
        ('#', '.', ' ')
    } else {
        ('█', '·', '░')
    };
    let mut lines: Vec<Line<'static>> = Vec::new();
    if seen.is_empty() {
        // Reads that never named a band draw no band row; saying so keeps an
        // empty panel from reading as an empty history.
        lines.push(Line::from(Span::styled(
            truncate(
                &format!(
                    "no read named a band · {} read{}",
                    samples.len(),
                    if samples.len() == 1 { "" } else { "s" }
                ),
                inner.width as usize,
            ),
            Style::default().fg(t.warn),
        )));
    }
    for band in seen.iter().take(band_rows) {
        let mut spans = vec![Span::styled(
            format!("{:<w$} ", format!("B{band}"), w = BANDS_HISTORY_LABEL_W),
            dim,
        )];
        for c in &columns {
            let (glyph, style) = match c {
                Some(Some(b)) if b == band => (served, Style::default().fg(t.accent)),
                Some(Some(_)) => (other, dim),
                Some(None) => ('?', Style::default().fg(t.warn)),
                None => (silent, dim),
            };
            push_run(&mut spans, glyph, style);
        }
        lines.push(Line::from(spans));
    }
    if axis == 2 {
        let ticks = [0, cols / 4, cols / 2, cols * 3 / 4, cols - 1];
        let (tick, rule) = if ascii { ('+', '-') } else { ('┴', '─') };
        let mut row: Vec<char> = vec![rule; cols];
        for x in ticks {
            row[x] = tick;
        }
        let mut labels: Vec<char> = vec![' '; cols];
        let mut free = 0;
        for (k, x) in ticks.iter().enumerate() {
            let text = if k + 1 == ticks.len() {
                "now".to_string()
            } else {
                format!("-{}", dur(clock.saturating_sub(col_start(*x)) / 1000))
            };
            let n = text.chars().count();
            let at = if k + 1 == ticks.len() {
                cols.saturating_sub(n)
            } else {
                *x
            };
            if at < free || at + n > cols {
                continue;
            }
            for (i, ch) in text.chars().enumerate() {
                labels[at + i] = ch;
            }
            free = at + n + 1;
        }
        let pad = " ".repeat(BANDS_HISTORY_LABEL_W + 1);
        lines.push(Line::from(Span::styled(
            format!("{pad}{}", row.into_iter().collect::<String>()),
            dim,
        )));
        lines.push(Line::from(Span::styled(
            format!("{pad}{}", labels.into_iter().collect::<String>()),
            dim,
        )));
    }
    // Per band figures once the axis is drawn: reads, not time on air and
    // not throughput, and a median only over enough reads to mean something.
    let table = 1 + seen.len();
    if !seen.is_empty() && axis == 2 && height >= lines.len() + table + legend {
        lines.push(Line::from(Span::styled(
            truncate(
                "band  reads   share   SINR median   RSRP median",
                inner.width as usize,
            ),
            dim,
        )));
        for band in &seen {
            let on: Vec<&crate::network::radio::RadioSample> = samples
                .iter()
                .copied()
                .filter(|s| band_of(s) == Some(*band))
                .collect();
            let median = |m: crate::network::radio::RadioMetric| {
                let mut v: Vec<f64> = on
                    .iter()
                    .filter_map(|s| m.of(s))
                    .map(f64::from)
                    .filter(|v| v.is_finite())
                    .collect();
                if v.len() < BANDS_MEDIAN_MIN_READS {
                    return None;
                }
                v.sort_by(|a, b| a.total_cmp(b));
                crate::network::stats::nearest_rank_sorted(&v, 50)
            };
            let share = (on.len() * 100).checked_div(samples.len()).unwrap_or(0);
            let figures = match (
                median(crate::network::radio::RadioMetric::Sinr),
                median(crate::network::radio::RadioMetric::Rsrp),
            ) {
                (None, None) => format!("fewer than {BANDS_MEDIAN_MIN_READS} reads"),
                (sinr, rsrp) => format!(
                    "{:<13} {}",
                    sinr.map_or("-".into(), |v| format!("{v:.1} dB")),
                    rsrp.map_or("-".into(), |v| format!("{v:.0} dBm")),
                ),
            };
            lines.push(Line::from(Span::styled(
                truncate(
                    &format!(
                        "{:<5} {:<7} {:<7} {figures}",
                        format!("B{band}"),
                        on.len(),
                        format!("{share}%"),
                    ),
                    inner.width as usize,
                ),
                Style::default().fg(t.fg),
            )));
        }
    }
    // The rows the table leaves list what moved the link, newest first: the
    // band and carrier changes of the same events Signal lists.
    let room = height.saturating_sub(lines.len() + legend);
    if axis == 2 && room >= 2 {
        use crate::radio::RadioEventKind;
        let changes: Vec<crate::radio::RadioEvent> = app
            .radio_events()
            .into_iter()
            .rev()
            .filter(|e| {
                matches!(
                    e.kind,
                    RadioEventKind::BandChanged | RadioEventKind::CarrierChanged
                )
            })
            .take(room - 1)
            .collect();
        lines.push(Line::from(Span::styled(
            truncate(
                "band and carrier changes · newest first",
                inner.width as usize,
            ),
            dim,
        )));
        if changes.is_empty() {
            lines.push(Line::from(Span::styled(
                truncate(
                    "no band or carrier change in these reads",
                    inner.width as usize,
                ),
                dim,
            )));
        }
        for e in &changes {
            let age = format!("-{}", dur(clock.saturating_sub(e.at_ms) / 1000));
            lines.push(Line::from(Span::styled(
                truncate(&format!("{age:<7} {}", e.describe()), inner.width as usize),
                Style::default().fg(t.fg),
            )));
        }
    }
    if legend == 1 {
        // Rows left once everything is listed thicken the strips, the label
        // on the first row of each only.
        let drawn = seen.len().min(band_rows);
        let spare = height - lines.len() - 1;
        // A remainder that does not divide evenly goes one row each to the
        // first strips, so no row stays idle while a strip could take it.
        let extra = (spare.checked_div(drawn).unwrap_or(0)).min(BANDS_STRIP_MAX_H - 1);
        let rest = if extra < BANDS_STRIP_MAX_H - 1 {
            spare - drawn * extra
        } else {
            0
        };
        if extra > 0 || rest > 0 {
            let blank = Span::styled(" ".repeat(BANDS_HISTORY_LABEL_W + 1), dim);
            let mut thick = Vec::with_capacity(lines.len() + drawn * extra + rest);
            for (i, line) in lines.into_iter().enumerate() {
                if i < drawn {
                    let mut copy = line.clone();
                    copy.spans[0] = blank.clone();
                    thick.push(line);
                    thick.extend(std::iter::repeat_n(copy, extra + usize::from(i < rest)));
                } else {
                    thick.push(line);
                }
            }
            lines = thick;
        }
        let filler = height - lines.len() - 1;
        lines.extend((0..filler).map(|_| Line::default()));
        let text = if ascii {
            "# served  . a read on another band  (blank) no read"
        } else {
            "█ served  · a read on another band  ░ no read"
        };
        lines.push(Line::from(Span::styled(
            truncate(text, inner.width as usize),
            dim,
        )));
    }
    f.render_widget(Paragraph::new(lines), inner);
}

/// The line between what is read and what writes: everything under it can
/// change the router, and only after the review the apply key opens.
fn bands_control_line(f: &mut Frame, area: Rect, app: &App) {
    let t = &app.theme;
    let w = area.width as usize;
    let (edge, rule) = if app.graph.is_ascii() {
        ("==", "=")
    } else {
        ("━━", "━")
    };
    let text = fit_form(
        w.saturating_sub(4),
        &[
            "CONTROL · everything below writes to the router only after review".into(),
            "CONTROL · writes only after review".into(),
            "CONTROL".into(),
        ],
    );
    let head = format!("{edge} {text} ");
    let fill = w.saturating_sub(head.chars().count());
    let style = Style::default().fg(t.warn);
    f.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(head, style.add_modifier(Modifier::BOLD)),
            Span::styled(rule.repeat(fill), style),
        ])),
        area,
    );
}

/// The warnings the proposed configuration carries under its delta, each
/// with its rank: a tick set that drops the serving band, then a band class
/// left empty.
fn proposal_warnings(app: &App) -> Vec<(u8, String)> {
    let mut out = Vec::new();
    let device_known = app
        .snap
        .as_ref()
        .is_some_and(|s| s.net_mode.lte_band.is_some());
    if device_known && !app.bands_selected.is_empty() {
        if let Some(band) = serving_band(app) {
            if !app.bands_selected.contains(&(band as u8)) {
                out.push((2, format!("B{band} carries the link, not in the tick set")));
            }
        }
    }
    if let Some(warning) = empty_class_warning(app) {
        out.push((3, warning));
    }
    out
}

/// The configuration the router reports beside the draft a write would send.
fn bands_config(f: &mut Frame, area: Rect, app: &App) {
    let t = &app.theme;
    let dim = Style::default().fg(t.dim);
    let fg = Style::default().fg(t.fg);
    let warn = Style::default().fg(t.warn);
    let cells = zone_row(area, &[1, 1]);
    let (left, right) = (cells[0], cells[1]);
    let lw = left.width.saturating_sub(3) as usize;
    let rw = right.width.saturating_sub(3) as usize;
    let Some(s) = app.snap.as_ref() else {
        return;
    };
    let device_known = s.net_mode.lte_band.is_some();
    let device = app.bands_on_device();
    let device_mode = s
        .net_mode
        .network_mode
        .clone()
        .unwrap_or_else(|| "-".into());
    let mut current = Vec::new();
    if device_known {
        let hex = crate::router::bands::to_hex(crate::router::bands::mask_from_bands(&device));
        current.push((
            0,
            Line::from(Span::styled(
                truncate(&format!("device now {} bands · 0x{hex}", device.len()), lw),
                fg,
            )),
        ));
        let list = device
            .iter()
            .map(|b| format!("B{b}"))
            .collect::<Vec<_>>()
            .join(" ");
        current.push((1, Line::from(Span::styled(truncate(&list, lw), fg))));
    } else {
        current.push((
            0,
            Line::from(Span::styled(
                truncate("device now: mask not read yet", lw),
                dim,
            )),
        ));
    }
    current.push((
        2,
        Line::from(Span::styled(
            truncate(&format!("mode {}", mode_label(&device_mode)), lw),
            dim,
        )),
    ));
    let title = fit_form(
        lw,
        &[
            "CURRENT CONFIGURATION · read back from the router".into(),
            "CURRENT CONFIGURATION".into(),
            "CURRENT".into(),
        ],
    );
    draw_rows(f, left, panel(title, t), current);

    let order = app.bands_in_draw_order();
    let (added, dropped) = app.bands_diff();
    let mut proposed = vec![(
        0,
        Line::from(vec![
            Span::styled("ticked ", dim),
            Span::styled(
                format!("{} of {}", app.bands_selected.len(), order.len()),
                fg.add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                truncate(
                    &format!("  → 0x{}", app.band_mask_hex()),
                    rw.saturating_sub(12),
                ),
                dim,
            ),
        ]),
    )];
    let (delta, style) = if added.is_empty() && dropped.is_empty() {
        ("= device · nothing to apply".to_string(), dim)
    } else {
        let mut parts = Vec::new();
        if !added.is_empty() {
            parts.push(format!("+{}", plus_list(&added)));
        }
        for b in &dropped {
            parts.push(format!("-B{b}"));
        }
        let n = added.len() + dropped.len();
        let count = if n == 1 {
            "1 change to apply".to_string()
        } else {
            format!("{n} changes to apply")
        };
        (format!("{} · {count}", parts.join(" ")), warn)
    };
    proposed.push((
        1,
        Line::from(vec![
            Span::styled("Δ ", dim),
            Span::styled(truncate(&delta, rw.saturating_sub(2)), style),
        ]),
    ));
    for (rank, warning) in proposal_warnings(app) {
        proposed.push((rank, Line::from(Span::styled(truncate(&warning, rw), warn))));
    }
    let missing: Vec<String> = app
        .bands_selected
        .iter()
        .filter(|b| !app.bands_supported.contains(&u32::from(**b)))
        .map(|b| format!("B{b}"))
        .collect();
    let mode_same = app.band_mode == device_mode;
    let mode = format!(
        "mode {}{}",
        mode_label(&app.band_mode),
        if mode_same {
            " unchanged"
        } else {
            " · changes"
        }
    );
    let (check, check_style) = if missing.is_empty() {
        ("✓ all advertised".to_string(), dim)
    } else {
        (format!("! {} not advertised", missing.join(" ")), warn)
    };
    let check_w = rw.saturating_sub(mode.chars().count() + 2);
    proposed.push((
        4,
        Line::from(vec![
            Span::styled(format!("{mode}  "), if mode_same { dim } else { warn }),
            Span::styled(truncate(&check, check_w), check_style),
        ]),
    ));
    let sending = app.write.is_busy();
    let title = fit_form(
        rw,
        &[
            format!(
                "PROPOSED CONFIGURATION · draft · {}",
                if sending {
                    "being written"
                } else {
                    "nothing sent"
                }
            ),
            "PROPOSED CONFIGURATION".into(),
            "PROPOSED".into(),
        ],
    );
    draw_rows(f, right, panel(title, t), proposed);
}

/// Where a band write stands, what it costs, the keys that start one, the
/// way back, and how the last one ended. The thick border marks the panel
/// whose keys change the router.
fn bands_safety(f: &mut Frame, area: Rect, app: &App) {
    use crate::write::{WriteIntent, WriteState};
    let t = &app.theme;
    let dim = Style::default().fg(t.dim);
    let w = area.width.saturating_sub(3) as usize;
    let bands_write = match app.write.intent() {
        None => true,
        Some(intent) => matches!(intent, WriteIntent::ApplyBands { .. }),
    };
    let step = match &app.write {
        WriteState::Idle => 0,
        WriteState::Confirming(_) => 1,
        WriteState::Pending { .. } => 2,
        WriteState::Verifying { .. } => 3,
        WriteState::Success { .. } => 4,
        WriteState::Failed { .. } => 5,
    };
    let chain = if bands_write {
        let names = [
            "DRAFT",
            "REVIEW",
            "PENDING",
            "VERIFYING",
            "VERIFIED",
            "FAILED",
        ];
        let mut spans = Vec::new();
        for (i, name) in names.iter().enumerate() {
            if i > 0 {
                spans.push(Span::styled(if i == 5 { " | " } else { " ▸ " }, dim));
            }
            if i == step {
                let colour = match step {
                    4 => t.ok,
                    5 => t.danger,
                    0 => t.fg,
                    _ => t.warn,
                };
                spans.push(Span::styled(
                    format!("[{name}]"),
                    Style::default().fg(colour).add_modifier(Modifier::BOLD),
                ));
            } else {
                spans.push(Span::styled(name.to_string(), dim));
            }
        }
        Line::from(spans)
    } else {
        Line::from(Span::styled(
            truncate(&format!("another write is open: {}", app.write.label()), w),
            Style::default().fg(t.warn),
        ))
    };
    let mut cost = String::from("! write costs 10-30 s offline");
    if app.write.is_busy() {
        cost.push_str(&format!(" · {}", app.write.label()));
    } else {
        cost.push_str(" while the router applies it");
    }
    let cost_style = match &app.write {
        WriteState::Failed { .. } => Style::default().fg(t.danger),
        WriteState::Success { .. } => Style::default().fg(t.ok),
        _ => Style::default().fg(t.warn),
    };
    // The keys row is the last one a short panel keeps, so it carries the
    // undo target and the way to the write log at every size.
    let undo = match app.undo_mask.as_ref().filter(|m| !m.is_empty()) {
        Some(mask) => format!(
            "[u] undo to 0x{}",
            crate::router::bands::to_hex(crate::router::bands::mask_from_bands(mask))
        ),
        None => "[u] undo".to_string(),
    };
    let keys = fit_form(
        w,
        &[
            format!("[a] apply · {undo} · [A] re-apply · each opens a review that asks y · [d] write log"),
            format!("[a] apply · {undo} · [A] re-apply · [d] write log"),
            format!("[a] apply · {undo} · [A] re-apply · [d] log"),
            format!("[a] apply · {undo} · [A] re-apply"),
        ],
    );
    let mut rows = vec![
        (0, chain),
        (1, Line::from(Span::styled(truncate(&cost, w), cost_style))),
        (
            2,
            Line::from(Span::styled(keys, Style::default().fg(t.accent))),
        ),
    ];
    match app.undo_mask.as_ref().filter(|m| !m.is_empty()) {
        Some(mask) => rows.push((
            3,
            Line::from(Span::styled(
                truncate(
                    &format!(
                        "back to 0x{} ({} bands) · u",
                        crate::router::bands::to_hex(crate::router::bands::mask_from_bands(mask)),
                        mask.len()
                    ),
                    w,
                ),
                Style::default().fg(t.fg),
            )),
        )),
        None => rows.push((
            5,
            Line::from(Span::styled(
                truncate(
                    "recovery: no undo point yet · a verified write leaves one",
                    w,
                ),
                dim,
            )),
        )),
    }
    match &app.last_apply {
        Some(last) => {
            let applied =
                crate::router::bands::to_hex(crate::router::bands::mask_from_bands(&last.bands));
            rows.push((
                4,
                Line::from(Span::styled(
                    truncate(
                        &format!(
                            "last {} ago · {} · 0x{applied} · {} bands · {}",
                            dur(last.at.elapsed().as_secs()),
                            mode_label(&last.mode),
                            last.bands.len(),
                            last.verdict
                        ),
                        w,
                    ),
                    dim,
                )),
            ));
        }
        None => {
            let n = app.band_log.len();
            let text = if n == 0 {
                "log: no band write this session · d shows the write log".to_string()
            } else {
                format!(
                    "log: {n} entr{} this session · d shows the write log",
                    if n == 1 { "y" } else { "ies" }
                )
            };
            rows.push((6, Line::from(Span::styled(truncate(&text, w), dim))));
        }
    }
    let title = fit_form(
        w,
        &[
            "WRITE SAFETY · control · changes the router".into(),
            "WRITE SAFETY".into(),
        ],
    );
    draw_rows(f, area, decision_panel(title, t), rows);
}

// ------------------------------------------------------------ radio details

/// What the radio details overlay shows for the tab in view: the panels the
/// Design A face leaves out or drops at a small size, then the statistics of
/// every window, the events of this session or recording, the quality counts
/// and where each field comes from. Text to read, never a control.
pub(crate) struct RadioDetails {
    pub(crate) title: String,
    pub(crate) sections: Vec<(String, Vec<Line<'static>>)>,
}

pub(crate) fn radio_details(app: &App, width: usize) -> RadioDetails {
    use crate::app::Tab;
    use crate::network::radio::RadioMetric;
    let t = &app.theme;
    let dim = Style::default().fg(t.dim);
    let tab = match app.tab {
        Tab::Align => "ALIGN",
        Tab::Signal => "SIGNAL",
        _ => "BANDS",
    };
    let mut sections: Vec<(String, Vec<Line<'static>>)> = Vec::new();
    if let Some(s) = &app.snap {
        let sig = &s.signal;
        match app.tab {
            Tab::Align => {
                let serving = serving_cell(sig, app);
                let rows = ledger_table_rows(
                    app,
                    sig,
                    serving.2,
                    app.net
                        .replay
                        .map_or_else(crate::app::unix_now, |ms| ms / 1000),
                    app.cells_seen.len() + 2,
                    width,
                );
                sections.push((
                    "CELLS SEEN · newest first · not ranked".to_string(),
                    rows.into_iter().map(Line::from).collect(),
                ));
            }
            Tab::Bands => {
                sections.push((
                    "PRESETS · saved on this machine".to_string(),
                    presets_lines(app, width, true),
                ));
                sections.push((
                    "MASK · one cell per band number".to_string(),
                    mask_lines(app, width),
                ));
                sections.push((
                    "WRITE LOG · this session".to_string(),
                    log_lines(app, width, crate::app::BAND_LOG_CAP),
                ));
                sections.push((
                    "RSRP · newest reads, oldest left".to_string(),
                    vec![Line::from(history_strip(app, width.saturating_sub(1)))],
                ));
            }
            _ => {}
        }
    }

    let stats = app.net.radio.stats(app.radio_cadence_ms());
    let fig = |v: Option<f64>| v.map_or_else(|| "-".to_string(), |v| format!("{v:.1}"));
    let mut lines: Vec<Line<'static>> = Vec::new();
    for w in &stats.windows {
        lines.push(Line::from(Span::styled(
            format!(
                " {} · reads {} of {} · gaps {} · refused {}{}",
                crate::antenna::window_label(w.secs),
                w.reads,
                w.expected.max(w.reads),
                w.gaps,
                w.out_of_range,
                if w.full {
                    ""
                } else {
                    " · history shorter than the window"
                }
            ),
            dim,
        )));
        for m in RadioMetric::ALL {
            let ms = w.metric(m);
            if ms.count == 0 {
                continue;
            }
            let (name, unit) = m.label();
            let long = format!(
                "   {name:<8} now {}  min {}  P10 {}  P50 {}  P90 {}  max {} {unit} · {} reads",
                fig(ms.current),
                fig(ms.min),
                fig(ms.p10),
                fig(ms.p50),
                fig(ms.p90),
                fig(ms.max),
                ms.count
            );
            let short = format!(
                "   {name:<7} {} · {}..{} · P10/50/90 {}/{}/{} · {}",
                fig(ms.current),
                fig(ms.min),
                fig(ms.max),
                fig(ms.p10),
                fig(ms.p50),
                fig(ms.p90),
                ms.count
            );
            lines.push(Line::from(fit_form(width, &[long, short])));
        }
    }
    if lines.is_empty() {
        lines.push(Line::from(Span::styled(" no radio read yet", dim)));
    }
    sections.push((
        "RADIO STATISTICS · each window ends at the newest read".to_string(),
        lines,
    ));

    let events = app.radio_events();
    let newest = app.radio_clock().unwrap_or(0);
    let lines: Vec<Line<'static>> = if events.is_empty() {
        vec![Line::from(Span::styled(
            " no radio event in this session",
            dim,
        ))]
    } else {
        events
            .iter()
            .rev()
            .map(|e| {
                Line::from(format!(
                    " {:>9} ago  {} {}",
                    age_text(newest, e.at_ms),
                    e.glyph(),
                    e.describe()
                ))
            })
            .collect()
    };
    sections.push((
        "RADIO EVENTS · this session or recording · newest first".to_string(),
        lines,
    ));

    let counts = crate::radio::quality_distribution(app.net.radio.samples());
    let lines = ["SINR", "RSRP", "RSRQ", "RSSI"]
        .iter()
        .zip(counts)
        .map(|(name, c)| {
            let mut text = format!(
                "   {name:<5} good {} · fair {} · poor {} · of {} reads",
                c.good,
                c.fair,
                c.poor,
                c.read()
            );
            if c.missing > 0 {
                text.push_str(&format!(" · {} without one", c.missing));
            }
            Line::from(text)
        })
        .collect();
    sections.push((
        format!("{} · reads, not time", crate::radio::SAMPLES_BY_QUALITY),
        lines,
    ));

    let mut sources = vec![
        " RSRP RSRQ SINR RSSI · PCI · cell id · band · EARFCN · TM · CQI · MCS",
        "     /api/device/signal, every radio read",
        " NR figures · /api/device/signal, only when the firmware fills them",
        " network type · ENDC · /api/monitoring/status",
        "     ENDC says NR is offered, not that NR carries data",
    ];
    if app.tab == Tab::Bands {
        sources.push(" allowed bands · network mode · /api/net/net-mode");
        sources.push(" supported bands · /api/net/net-mode-list");
    }
    sources.push(" statistics · events · counts · this session or the loaded recording");
    sections.push((
        "FIELD SOURCES".to_string(),
        sources
            .into_iter()
            .map(|l| Line::from(Span::styled(l, dim)))
            .collect(),
    ));

    RadioDetails {
        title: format!("RADIO DETAILS · {tab} · read only"),
        sections,
    }
}

/// The overlay covers the tab bar and the body and leaves the header and the
/// status bar, so the router stays named while it is open.
pub(crate) fn draw_radio_details(f: &mut Frame, area: Rect, app: &App) {
    let t = &app.theme;
    let dim = Style::default().fg(t.dim);
    let r = Rect {
        x: area.x,
        y: area.y + 1,
        width: area.width,
        height: area.height.saturating_sub(2),
    };
    if r.height == 0 || r.width == 0 {
        return;
    }
    f.render_widget(Clear, r);
    // The key reader keeps the overlay open at any size, so a screen too small
    // for the panel still says what holds the keys and how to let them go.
    if r.height < RADIO_DETAILS_MIN.1 || r.width < RADIO_DETAILS_MIN.0 {
        let note = fit_form(
            r.width as usize,
            &[
                "radio details need a larger screen · d or Esc closes".to_string(),
                "too small · d or Esc closes".to_string(),
                "d/Esc closes".to_string(),
            ],
        );
        f.render_widget(
            Paragraph::new(Line::from(Span::styled(note, dim))).wrap(Wrap { trim: false }),
            r,
        );
        app.radio_details_max.set(0);
        return;
    }
    let details = radio_details(app, r.width.saturating_sub(2) as usize);
    let block = panel(details.title.clone(), t);
    let inner = block.inner(r);
    f.render_widget(block, r);
    let mut body = inner;
    if app.tab == crate::app::Tab::Signal && app.snap.is_some() && inner.height >= 16 {
        let [top, rest] =
            Layout::vertical([Constraint::Length(7), Constraint::Min(0)]).areas(inner);
        speed_panel(f, top, app, true);
        body = rest;
    }
    let mut lines: Vec<Line<'static>> = Vec::new();
    for (i, (head, rows)) in details.sections.into_iter().enumerate() {
        if i > 0 {
            lines.push(Line::default());
        }
        lines.push(Line::from(Span::styled(
            head,
            Style::default().fg(t.accent).add_modifier(Modifier::BOLD),
        )));
        lines.extend(rows);
    }
    let [text, foot] = Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).areas(body);
    // A row wider than the panel wraps instead of losing its end, and the
    // scroll limit counts the wrapped rows the reader actually sees.
    let para = Paragraph::new(lines).wrap(Wrap { trim: false });
    let total = para.line_count(text.width);
    let max = u16::try_from(total.saturating_sub(text.height as usize)).unwrap_or(u16::MAX);
    app.radio_details_max.set(max);
    let off = app.radio_details_off.min(max);
    f.render_widget(para.scroll((off, 0)), text);
    let footer = fit_form(
        foot.width as usize,
        &[
            " d or Esc closes · j k scroll · nothing here writes".to_string(),
            " d/Esc closes · j k · read only".to_string(),
            " d/Esc closes".to_string(),
        ],
    );
    f.render_widget(Paragraph::new(Line::from(Span::styled(footer, dim))), foot);
}

/// The smallest area, in columns and rows, the overlay draws its panel in.
const RADIO_DETAILS_MIN: (u16, u16) = (30, 6);

// ----------------------------------------------------------------- traffic

pub fn traffic_tab(f: &mut Frame, area: Rect, app: &App) {
    let t = &app.theme;
    // The table gets a panel of its own; below 24 rows the stats panel keeps
    // every fact and names the missing table instead of clipping a row.
    let tall = area.height >= 24;
    // The short stats box is exactly full: its last line is the reset row.
    // The rate and the coverage need two more rows, so a screen with the room
    // for them gets the taller box and a shorter one keeps its reset.
    let room = area.height >= 26;
    let (top, usage_area) = if tall {
        let [a, b] = Layout::vertical([
            Constraint::Length(if room { 13 } else { 11 }),
            Constraint::Min(7),
        ])
        .areas(area);
        (a, Some(b))
    } else {
        (area, None)
    };
    let Some(s) = &app.snap else {
        collecting(f, top, "TRAFFIC", t);
        return;
    };
    let tr = &s.traffic;
    let used = crate::usage::used(tr, s.quota.as_ref(), &app.usage);
    let used_gb = used as f64 / 1024.0 / 1024.0 / 1024.0;
    let frac = if app.budget_gb > 0.0 {
        used_gb / app.budget_gb
    } else {
        0.0
    };
    let colour = if frac > 0.8 {
        t.danger
    } else if frac > 0.5 {
        t.warn
    } else {
        t.ok
    };
    // Which number the bar is measuring, in the panel, not in a README.
    let source = if s.quota.is_some() {
        "router month counter"
    } else {
        "local ledger since the baseline"
    };
    let mut lines = vec![
        Line::from(vec![
            Span::styled("down ", Style::default().fg(t.dim)),
            Span::styled(
                bps(tr.dl_rate_bytes as f64),
                Style::default().fg(t.ok).add_modifier(Modifier::BOLD),
            ),
            Span::raw("      "),
            Span::styled("up ", Style::default().fg(t.dim)),
            Span::styled(
                bps(tr.ul_rate_bytes as f64),
                Style::default().fg(t.accent).add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(""),
        kv(
            "session",
            format!(
                "{} ↓ / {} ↑ · {}",
                bytes(tr.session_dl_bytes),
                bytes(tr.session_ul_bytes),
                dur(tr.session_secs)
            ),
            Style::default().fg(t.value),
            t.dim,
        ),
        kv(
            "total",
            format!(
                "{} ↓ / {} ↑ · {}",
                bytes(tr.total_dl_bytes),
                bytes(tr.total_ul_bytes),
                dur(tr.total_secs)
            ),
            Style::default().fg(t.value),
            t.dim,
        ),
        Line::from(""),
        kv(
            "budget",
            format!("{used_gb:.1} GB of {:.0} GB · {source}", app.budget_gb),
            Style::default().fg(colour),
            t.dim,
        ),
        bar(frac, (top.width.saturating_sub(24)) as usize, colour, t.dim),
    ];
    if room {
        // Two facts and no verdict: the pace the ledger measured, and how much
        // of the window that pace was divided by.
        let budget_bytes = (app.budget_gb * 1024.0 * 1024.0 * 1024.0) as u64;
        let p = crate::usage::projection(&app.usage, s.generated_at, used, budget_bytes);
        let rate = match p.per_day {
            Some(r) => match p.days_left {
                Some(d) => format!("rate {} /day · {d} days left", crate::usage::gib(r)),
                None => format!("rate {} /day", crate::usage::gib(r)),
            },
            None => "rate - · too little of the window was watched".to_string(),
        };
        lines.push(Line::from(Span::styled(rate, Style::default().fg(t.value))));
        lines.push(Line::from(Span::styled(
            format!(
                "coverage {} · {}",
                crate::usage::coverage_word(p.coverage),
                crate::usage::watched_of(p.watched_secs, p.window_secs)
            ),
            Style::default().fg(t.dim),
        )));
    }
    // The resolver in one row, with the tab that writes it: the servers, the
    // presets and the write log belong to tab 8, so this tab names the state
    // and spends its rows on the usage table.
    let dns_row = match &s.dns {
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
    };
    lines.push(kv("dns", dns_row, Style::default().fg(t.fg), t.dim));
    lines.push(Line::from(Span::styled(
        // At zero the baseline is set by the first sample; printing a date
        // there would say 1970.
        if app.usage.reset_at == 0 {
            "baseline starts with the first sample · b resets the baseline".to_string()
        } else {
            format!(
                "reset {} · b resets the baseline · auto at cycle start",
                crate::usage::date_label(app.usage.reset_at)
            )
        },
        Style::default().fg(t.dim),
    )));
    if !tall {
        lines.push(Line::from(Span::styled(
            "usage table needs 24 rows",
            Style::default().fg(t.dim),
        )));
        // The rows the table cannot have go to the graph, so a short screen
        // ends on a reading and not on an empty frame.
        let rows = (top.height as usize).saturating_sub(lines.len() + 2).max(2);
        lines.extend(crate::ui::chart::spark_auto(
            &app.history_dl,
            top.width.saturating_sub(4) as usize,
            rows,
            t.ok,
            app.chart_opts(),
        ));
    }
    f.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: false })
            .block(panel("TRAFFIC".into(), t)),
        top,
    );
    if let Some(area) = usage_area {
        usage_panel(f, area, app, s);
    }

    /// Today, this week and this month, from the ledger. The month row prefers the
    /// router's own counter; the ledger only fills the gap when the firmware
    /// refuses it, and the title says which one is on screen.
    fn usage_panel(f: &mut Frame, area: Rect, app: &App, s: &crate::model::Snapshot) {
        let t = &app.theme;
        let inner = area.height.saturating_sub(2);
        if inner < 5 {
            return;
        }
        let today = crate::usage::local_day(s.generated_at);
        let tot = crate::usage::totals(&app.usage, today);
        let q = s.quota.as_ref();
        let title = if q.is_some() {
            "USAGE · month row = router counter"
        } else {
            "USAGE · local ledger"
        };
        let row = |label: &str, dl: u64, ul: u64, style: Style| {
            let total = dl.saturating_add(ul);
            Line::from(Span::styled(
                format!(
                    "{label:<8}{:>11}{:>11}{:>11}",
                    bytes(dl),
                    bytes(ul),
                    bytes(total)
                ),
                style,
            ))
        };
        let (mdl, mul) = match q {
            Some(q) => (q.month_dl_bytes, q.month_ul_bytes),
            None => tot.month,
        };
        let mut lines = vec![
            Line::from(Span::styled(
                format!("{:<8}{:>11}{:>11}{:>11}", "period", "down", "up", "total"),
                Style::default().fg(t.dim),
            )),
            row("today", tot.today.0, tot.today.1, Style::default().fg(t.fg)),
            row("week", tot.week.0, tot.week.1, Style::default().fg(t.fg)),
            row(
                if q.is_some() { "month*" } else { "month" },
                mdl,
                mul,
                Style::default().fg(if q.is_some() { t.accent } else { t.fg }),
            ),
        ];
        if inner >= 6 {
            let covered = tot
                .first_day
                .filter(|f| *f <= today.num)
                .map(|f| today.num - f + 1)
                .unwrap_or(0);
            lines.push(Line::from(Span::styled(
                format!(
                    "ledger covers {covered} day(s) · week starts Sunday{}",
                    if q.is_some() {
                        " · month* = router cycle"
                    } else {
                        ""
                    }
                ),
                Style::default().fg(t.dim),
            )));
        }
        // Whatever rows are left go to the recent days, newest first: the rows
        // above answer "how much", this list answers "when".
        let free = (inner as usize).saturating_sub(lines.len());
        if free > 0 {
            for b in app.usage.days.iter().rev().take(free) {
                let (_, m, d) = crate::usage::civil_from_days(b.day);
                lines.push(row(
                    &format!("{m:02}-{d:02}"),
                    b.dl,
                    b.ul,
                    Style::default().fg(t.dim),
                ));
            }
        }
        f.render_widget(
            Paragraph::new(lines).block(panel(title.to_string(), t)),
            area,
        );
    }
}

// ----------------------------------------------------------------- network

/// Row budget for the bottom strip. One function so the title, the test and the
/// drawing cannot disagree.
pub(crate) fn split(height: u16) -> (u16, u16, u16) {
    // 15 = link 8 + the smallest usable ping block 7.
    let hist = height.saturating_sub(15).clamp(0, 14);
    let mut link = 8;
    let ping = height.saturating_sub(hist + link).clamp(7, 11);
    // Surplus past the test panel's comfortable size goes to CELL | LINK, which
    // simply gains blank lines inside its border.
    link += height.saturating_sub(hist + link + ping);
    (link, ping, hist)
}

/// Rows of saved runs the panel can draw in `height` rows: the border takes two,
/// and nothing else is reserved, so no space is spent on a footer that would
/// steal a data row when the panel grows.
pub(crate) fn visible_rows(height: u16) -> usize {
    (height.saturating_sub(2) as usize).min(crate::history::SHOWN)
}

/// TEST · this host with nothing measured: its three hint lines and the borders.
const NETWORK_PING_IDLE_H: u16 = 5;
/// SPEED history with no saved run: its one hint line and the borders.
const NETWORK_HIST_IDLE_H: u16 = 3;

/// Whether this tab has measured anything yet. Every field that makes the
/// TEST · this host or the history panel draw more than its hints counts.
fn network_idle(app: &App) -> bool {
    app.ping.is_none()
        && app.speed.is_none()
        && !app.speed_running
        && app.speed_error.is_none()
        && app.speed_context.is_none()
        && app.history.is_empty()
}

pub fn network_tab(f: &mut Frame, area: Rect, app: &App) {
    let t = &app.theme;
    if area.height < 18 {
        // Cramped terminal: the test panel alone, no saved runs.
        let panel_rows = if area.height >= 12 { 7 } else { 5 };
        let [top, ping_area] =
            Layout::vertical([Constraint::Min(4), Constraint::Length(panel_rows)]).areas(area);
        // Drawn before the `snap` guard: a finished test is the user's, not the
        // router's, and must survive a poll that failed.
        ping_speed_panel(f, ping_area, app);
        draw_cell_link(f, top, app, t);
        return;
    }
    let inner = area.width.saturating_sub(2) as usize;
    let (boxes_fit, lines_fit) = match &app.snap {
        Some(s) => (
            inner >= PATH_BOXES_W,
            width_of(&path_lines(s, router_shown(app, s), t, inner)[0].to_string()) <= inner,
        ),
        // No snapshot, no hops to draw: neither width verdict holds.
        None => (false, false),
    };
    let (link_h, ping_h, hist_h, path_h, form) =
        path_budget(area.height, network_idle(app), boxes_fit, lines_fit);
    let [top, hist_area, ping_area, path_area, _] = Layout::vertical([
        Constraint::Length(link_h),
        Constraint::Length(hist_h),
        Constraint::Length(ping_h),
        Constraint::Length(path_h),
        Constraint::Min(0),
    ])
    .areas(area);
    ping_speed_panel(f, ping_area, app);
    speed_history_panel(f, hist_area, app);
    draw_cell_link(f, top, app, t);
    if let (Some(form), Some(s)) = (form, &app.snap) {
        path_panel(f, path_area, s, router_shown(app, s), form, t);
    }
}

/// Wi-Fi hosts when `wlan/host-list` was read, wired hosts when `lan/HostInfo`
/// was. `None` is a list the firmware refused or never sent, so a caller
/// leaves it out instead of counting it as zero.
fn host_counts(s: &Snapshot) -> (Option<usize>, Option<usize>) {
    let wifi = (!s.unsupported.iter().any(|id| id == "clients")).then_some(s.clients.len());
    (wifi, s.wired_hosts.as_ref().map(Vec::len))
}

/// Known MACs identify hosts across both documents; unidentified rows remain distinct.
pub(crate) fn host_total(s: &Snapshot) -> usize {
    let mut known = std::collections::HashSet::new();
    let mut unidentified = 0;
    for mac in s
        .clients
        .iter()
        .map(|c| c.mac.as_deref())
        .chain(s.wired_hosts.iter().flatten().map(|h| h.mac.as_deref()))
    {
        if let Some(mac) = mac.map(str::trim).filter(|mac| !mac.is_empty()) {
            known.insert(mac.to_ascii_lowercase());
        } else {
            unidentified += 1;
        }
    }
    known.len() + unidentified
}

/// The router address as a frame prints it: `(hidden)` under a redacted
/// preview, the address itself otherwise.
pub(super) fn router_shown<'a>(app: &App, s: &'a Snapshot) -> &'a str {
    if app.hide_router {
        "(hidden)"
    } else {
        &s.router
    }
}

/// The LINK `lan` value: the router address (`router`, as
/// [`router_shown`] gives it) and who is behind it. `room` is the value
/// column; the first form that fits is drawn, and the address alone when none
/// does, so a count is never cut mid-word.
fn lan_summary(s: &Snapshot, router: &str, room: usize) -> String {
    let r = router;
    let forms = match host_counts(s) {
        (Some(_), Some(w)) => vec![
            format!("{r} · {} hosts · {w} wired", host_total(s)),
            format!("{r} · {} · {w} wired", host_total(s)),
        ],
        (Some(n), None) => vec![format!("{r} · {n} wi-fi")],
        (None, Some(w)) => vec![format!("{r} · {w} wired")],
        (None, None) => vec![],
    };
    forms
        .into_iter()
        .find(|f| width_of(f) <= room)
        .unwrap_or_else(|| r.to_string())
}

/// How the PATH panel draws, picked by the rows `path_budget` grants and by
/// the measured width, never by a hand count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PathForm {
    /// Five boxes joined by arrows: 6 rows, `PATH_BOXES_W` columns.
    Boxes,
    /// The chain on one row and the link facts under it: 4 rows.
    Lines,
    /// The chain alone, cut with an ellipsis: 3 rows.
    Line,
}

impl PathForm {
    /// Rows the form needs, borders included.
    fn rows(self) -> u16 {
        match self {
            PathForm::Boxes => 6,
            PathForm::Lines => 4,
            PathForm::Line => 3,
        }
    }
}

const PATH_ARROW: &str = " ─▶ ";
/// Columns inside one box of the Boxes form.
const PATH_BOX_INNER: usize = 14;
/// Five boxes of `PATH_BOX_INNER` plus their borders, joined by four arrows.
const PATH_BOXES_W: usize = 5 * (PATH_BOX_INNER + 2) + 4 * 4;

/// Row budget of the Network tab with the PATH panel: `(link, ping, hist,
/// path, form)`. PATH takes rows from three sources and no other: the
/// unpainted remainder of an idle tab, the LINK surplus above 8 rows, then the
/// history panel down to 3 rows (one saved run). CELL | LINK's 8 rows and the
/// test panel are never touched, and a busy tab never takes Boxes from history.
pub(crate) fn path_budget(
    body: u16,
    idle: bool,
    boxes_fit: bool,
    lines_fit: bool,
) -> (u16, u16, u16, u16, Option<PathForm>) {
    let (link, ping, hist) = split(body);
    let pick = |boxes: bool, lines: bool, room: u16| {
        if boxes && room >= PathForm::Boxes.rows() {
            Some(PathForm::Boxes)
        } else if lines && room >= PathForm::Lines.rows() {
            Some(PathForm::Lines)
        } else if room >= PathForm::Line.rows() {
            Some(PathForm::Line)
        } else {
            None
        }
    };
    if idle {
        // An idle tab holds hints, and a hint does not grow with the terminal:
        // the rows past the content stay unpainted instead of widening CELL | LINK.
        let (link, ping, hist) = (link.min(8), NETWORK_PING_IDLE_H, NETWORK_HIST_IDLE_H);
        let remainder = body.saturating_sub(link + ping + hist);
        return match pick(boxes_fit, lines_fit, remainder) {
            Some(form) => (link, ping, hist, form.rows(), Some(form)),
            None => (link, ping, hist, 0, None),
        };
    }
    let surplus = link.saturating_sub(8);
    let spare = hist.saturating_sub(3);
    // Boxes only from the surplus: history keeps its rows for that form.
    let form = if boxes_fit && surplus >= PathForm::Boxes.rows() {
        Some(PathForm::Boxes)
    } else {
        pick(false, lines_fit, surplus + spare)
    };
    match form {
        Some(form) => {
            let rows = form.rows();
            let from_link = rows.min(surplus);
            (
                link - from_link,
                ping,
                hist - (rows - from_link),
                rows,
                Some(form),
            )
        }
        None => (link, ping, hist, 0, None),
    }
}

/// The five hops as (top label, second label); the cell hop is index
/// `PATH_CELL`. An unknown part is dropped, never printed as a dash.
pub(super) fn path_hops(s: &Snapshot, router: &str, t: &Theme) -> [(String, String); 5] {
    let lan = match host_counts(s) {
        (Some(_), Some(w)) => (format!("{} hosts", host_total(s)), format!("{w} wired")),
        (Some(n), None) => (format!("{n} wi-fi"), String::new()),
        (None, Some(w)) => (format!("{w} wired"), String::new()),
        (None, None) => ("hosts".to_string(), String::new()),
    };
    let sig = &s.signal;
    let cell = [
        sig.pci.map(|p| format!("PCI {p}")),
        sig.band
            .as_deref()
            .filter(|b| !b.is_empty())
            .map(band_label),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ");
    let cell = if cell.is_empty() { "cell".into() } else { cell };
    let rsrp = sig
        .rsrp_dbm
        .map(|v| format!("RSRP {v:.0} {}", t.rsrp_quality(v)))
        .unwrap_or_default();
    let operator = if s.plmn.name.is_empty() {
        "operator".to_string()
    } else {
        s.plmn.name.clone()
    };
    [
        lan,
        ("CPE".to_string(), router.to_string()),
        (cell, rsrp),
        (operator, s.plmn.numeric.clone()),
        (
            "internet".to_string(),
            s.device.wan_ip.clone().unwrap_or_default(),
        ),
    ]
}

/// Index of the cell hop in `path_hops`.
const PATH_CELL: usize = 2;

/// A band as the firmware sends it (`3` or `B3`), printed the one way.
fn band_label(b: &str) -> String {
    if b.starts_with(|c: char| c.is_ascii_digit()) {
        format!("B{b}")
    } else {
        b.to_string()
    }
}

/// The cell hop takes the signal verdict colour every other panel paints;
/// without a reading it stays in the plain foreground.
fn path_cell_style(s: &Snapshot, t: &Theme) -> Style {
    let sig = &s.signal;
    match crate::theme::worst_step(sig.rsrp_dbm, sig.rsrq_db, sig.sinr_db) {
        Some(step) => Style::default().fg(t.step_color(step)),
        None => Style::default().fg(t.fg),
    }
}

/// The two rows of the Lines form; the first is also the width probe that
/// decides whether Lines fits.
fn path_lines(s: &Snapshot, router: &str, t: &Theme, room: usize) -> [Line<'static>; 2] {
    let hops = path_hops(s, router, t);
    let plain = Style::default().fg(t.fg);
    let arrow = Style::default().fg(t.dim);
    let mut chain: Vec<Span> = Vec::new();
    for (i, (top, second)) in hops.iter().enumerate() {
        if i > 0 {
            chain.push(Span::styled(PATH_ARROW, arrow));
        }
        let (text, style) = match i {
            // The wired count belongs to the facts row below.
            0 => (top.clone(), plain),
            PATH_CELL => (top.replace(" · ", " "), path_cell_style(s, t)),
            _ if second.is_empty() => (top.clone(), plain),
            _ => (format!("{top} {second}"), plain),
        };
        chain.push(Span::styled(text, style));
    }
    let mut facts: Vec<String> = [&hops[0].1, &hops[PATH_CELL].1, &s.connection.net_type]
        .into_iter()
        .filter(|v| !v.is_empty())
        .cloned()
        .collect();
    facts.push(format!(
        "ENDC {}",
        if s.connection.endc { "on" } else { "off" }
    ));
    [
        Line::from(chain),
        Line::from(Span::styled(
            if room == 0 {
                String::new()
            } else {
                truncate(&facts.join(" · "), room)
            },
            Style::default().fg(t.dim),
        )),
    ]
}

/// The one-row chain: the shortest label of every hop, cut to `room`.
fn path_line(s: &Snapshot, router: &str, t: &Theme, room: usize) -> Line<'static> {
    let hops = path_hops(s, router, t);
    let lan = match host_counts(s) {
        (Some(_), Some(w)) => format!("{} · {w} wired", host_total(s)),
        _ => hops[0].0.clone(),
    };
    let mut cell = hops[PATH_CELL].0.replace(" · ", " ");
    if let Some(v) = s.signal.rsrp_dbm {
        cell = format!("{cell} {v:.0}");
    }
    let last = s.device.wan_ip.clone().unwrap_or_else(|| "internet".into());
    let parts = [lan, "CPE".to_string(), cell, hops[3].0.clone(), last];
    let plain = Style::default().fg(t.fg);
    let arrow = Style::default().fg(t.dim);
    let mut spans: Vec<Span> = Vec::new();
    let mut used = 0usize;
    for (i, part) in parts.into_iter().enumerate() {
        let style = if i == PATH_CELL {
            path_cell_style(s, t)
        } else {
            plain
        };
        let mut pieces = vec![(part, style)];
        if i > 0 {
            pieces.insert(0, (PATH_ARROW.to_string(), arrow));
        }
        for (text, style) in pieces {
            let w = width_of(&text);
            if used + w > room {
                let left = room.saturating_sub(used);
                if left > 0 {
                    spans.push(Span::styled(truncate(&text, left), style));
                }
                return Line::from(spans);
            }
            used += w;
            spans.push(Span::styled(text, style));
        }
    }
    Line::from(spans)
}

/// Clients, CPE, cell, operator, internet: the router-side chain, drawn from
/// the snapshot the other panels already read. No hop is measured here.
fn path_panel(f: &mut Frame, area: Rect, s: &Snapshot, router: &str, form: PathForm, t: &Theme) {
    let room = area.width.saturating_sub(2) as usize;
    let lines: Vec<Line> = match form {
        PathForm::Line => vec![path_line(s, router, t, room)],
        PathForm::Lines => path_lines(s, router, t, room).into(),
        PathForm::Boxes => {
            let plain = Style::default().fg(t.fg);
            let edge = Style::default().fg(t.dim);
            let bar = "─".repeat(PATH_BOX_INNER);
            let mut rows: [Vec<Span>; 4] = Default::default();
            for (i, (top, second)) in path_hops(s, router, t).iter().enumerate() {
                let label = if i == PATH_CELL {
                    path_cell_style(s, t)
                } else {
                    plain
                };
                // The arrow sits on the first label row; the other rows carry
                // the same width in blanks so the boxes line up.
                let (gap, join) = if i > 0 {
                    ("    ", PATH_ARROW)
                } else {
                    ("", "")
                };
                rows[0].push(Span::styled(format!("{gap}┌{bar}┐"), edge));
                rows[1].push(Span::styled(format!("{join}│"), edge));
                rows[1].push(Span::styled(box_label(top), label));
                rows[1].push(Span::styled("│", edge));
                rows[2].push(Span::styled(format!("{gap}│"), edge));
                rows[2].push(Span::styled(box_label(second), label));
                rows[2].push(Span::styled("│", edge));
                rows[3].push(Span::styled(format!("{gap}└{bar}┘"), edge));
            }
            rows.into_iter().map(Line::from).collect()
        }
    };
    f.render_widget(Paragraph::new(lines).block(panel("PATH".into(), t)), area);
}

/// One box label: centred in `PATH_BOX_INNER`, cut with an ellipsis.
fn box_label(text: &str) -> String {
    let text = truncate(text, PATH_BOX_INNER);
    let w = width_of(&text);
    let left = (PATH_BOX_INNER - w) / 2;
    format!(
        "{}{text}{}",
        " ".repeat(left),
        " ".repeat(PATH_BOX_INNER - w - left)
    )
}

/// CELL and LINK, one block of radio facts and one of the link facts.
pub(super) fn draw_cell_link(f: &mut Frame, top: Rect, app: &App, t: &crate::theme::Theme) {
    let Some(s) = &app.snap else {
        collecting(f, top, "NETWORK", t);
        return;
    };
    let sig = &s.signal;
    let [left, right] =
        Layout::horizontal([Constraint::Percentage(50), Constraint::Percentage(50)]).areas(top);
    let cell = vec![
        kv(
            "cell id",
            opt_s(&sig.cell_id),
            Style::default().fg(t.fg),
            t.dim,
        ),
        kv(
            "enodeb",
            opt_s(&sig.enodeb),
            Style::default().fg(t.fg),
            t.dim,
        ),
        kv(
            "tac",
            sig.tac.map(|v| v.to_string()).unwrap_or_else(|| "-".into()),
            Style::default().fg(t.fg),
            t.dim,
        ),
        kv(
            "pci",
            sig.pci.map(|v| v.to_string()).unwrap_or_else(|| "-".into()),
            Style::default().fg(t.fg),
            t.dim,
        ),
        kv(
            "earfcn",
            opt_s(&sig.earfcn),
            Style::default().fg(t.fg),
            t.dim,
        ),
        kv(
            // Channel bandwidth in MHz (`dlbandwidth`/`ulbandwidth`), not the
            // band numbers the Bands tab selects.
            "bandwidth",
            format!("{} · {}", opt_s(&sig.dl_bw), opt_s(&sig.ul_bw)),
            Style::default().fg(t.fg),
            t.dim,
        ),
    ];
    f.render_widget(Paragraph::new(cell).block(panel("CELL".into(), t)), left);

    let link = vec![
        kv(
            "operator",
            format!("{} · {}", s.plmn.name, s.plmn.numeric),
            Style::default().fg(t.accent),
            t.dim,
        ),
        kv(
            "type",
            format!("{} ({})", s.connection.net_type, s.connection.net_type_ex),
            Style::default().fg(t.fg),
            t.dim,
        ),
        kv(
            "endc",
            nr_link(s, right.width.saturating_sub(2 + 10) as usize),
            Style::default().fg(t.fg),
            t.dim,
        ),
        kv(
            "wan",
            opt_s(&s.device.wan_ip),
            Style::default().fg(t.fg),
            t.dim,
        ),
        kv(
            "lan",
            // The value column: the panel's inner width minus the kv label.
            lan_summary(
                s,
                router_shown(app, s),
                right.width.saturating_sub(2 + 10) as usize,
            ),
            Style::default().fg(t.fg),
            t.dim,
        ),
        kv(
            "bars",
            format!(
                "LTE {} / NR {}",
                s.connection.signal_bars, s.connection.nr_bars
            ),
            Style::default().fg(t.fg),
            t.dim,
        ),
    ];
    f.render_widget(Paragraph::new(link).block(panel("LINK".into(), t)), right);
}

/// The `endc` row: the flag as the firmware reports it (`EndcStatus`), then
/// the NR leg. Whether the flag alone means an active NR link is unverified
/// (see `RadioSample::endc`), so the leg reads unknown unless the router sent
/// an NR metric. `room` is the value column; the NR words shorten before they
/// clip.
pub(super) fn nr_link(s: &Snapshot, room: usize) -> String {
    let c = &s.connection;
    let flag = format!(
        "{} (reported){}",
        if c.endc { "on" } else { "off" },
        if c.endc_restricted {
            " · restricted"
        } else {
            ""
        }
    );
    let metrics = s
        .signal
        .nr
        .as_ref()
        .is_some_and(|n| n.rsrp_dbm.is_some() || n.rsrq_db.is_some() || n.sinr_db.is_some());
    let long = room.saturating_sub(flag.chars().count() + 3) >= 21;
    let nr = match (metrics, long) {
        (true, true) => "NR metrics reported",
        (true, false) => "NR metrics",
        (false, true) => "NR connection unknown",
        (false, false) => "NR unknown",
    };
    format!("{flag} · {nr}")
}

/// The ping block and the speed test share one panel: both measure the path
/// through this machine, and a reader needs them side by side. The numbers go
/// down first; the explaining lines fill whatever rows remain, in a fixed
/// priority, so a short panel hides prose but never a measurement.
fn ping_speed_panel(f: &mut Frame, area: Rect, app: &App) {
    let t = &app.theme;
    let room = area.height.saturating_sub(2) as usize;
    // Rank 0 is a number or a live status and is never dropped. Ranks 1 to 3
    // are dropped from the bottom of that order when the panel is short: how
    // to run it, what it ran over, then the result note.
    let mut rows: Vec<(u8, Line)> = Vec::new();
    match &app.ping {
        Some(p) => {
            rows.push((
                0,
                Line::from(vec![
                    Span::styled(format!("{:<16}", p.host), Style::default().fg(t.fg)),
                    Span::styled(
                        p.detail.clone(),
                        Style::default().fg(if p.ok { t.ok } else { t.danger }),
                    ),
                ]),
            ));
            if let Some(avg) = p.avg_ms {
                rows.push((
                    0,
                    Line::from(Span::styled(
                        format!("rtt avg {avg:.1} ms · packets {}/{}", p.received, p.sent),
                        Style::default().fg(t.dim),
                    )),
                ));
            }
        }
        None => rows.push((
            0,
            Line::from(Span::styled("no test yet", Style::default().fg(t.dim))),
        )),
    }
    match (&app.speed_running, &app.speed_progress) {
        (true, Some(p)) => {
            let phase = match p.phase {
                crate::speedtest::Phase::Download => "downloading",
                crate::speedtest::Phase::Upload => "uploading",
            };
            rows.push((
                0,
                Line::from(Span::styled(
                    format!("{phase} · {} · {}", bytes(p.bytes), bitrate(p.rate_bps)),
                    Style::default().fg(t.accent),
                )),
            ));
            // While the link is saturated the router polls may time out; say it
            // during the run instead of letting a stale header look broken.
            rows.push((
                0,
                Line::from(Span::styled(
                    "router polls may fail while the link is busy",
                    Style::default().fg(t.dim),
                )),
            ));
        }
        _ => {
            if let Some(r) = &app.speed {
                let mut spans = vec![
                    Span::styled("test ", Style::default().fg(t.dim)),
                    Span::styled(
                        format!(
                            "↓ {} · ↑ {}",
                            bitrate(r.download_bps),
                            bitrate(r.upload_bps)
                        ),
                        Style::default().fg(t.ok).add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(
                        format!(
                            " · {:.1} s · {} down · ttfb {:.0} ms · {}",
                            r.down_secs,
                            bytes(r.down_bytes),
                            r.ttfb_ms,
                            age_label(r.at_unix, crate::app::unix_now())
                        ),
                        Style::default().fg(t.dim),
                    ),
                ];
                if r.short_window {
                    spans.push(Span::styled(
                        " · ramp-limited estimate",
                        Style::default().fg(t.warn),
                    ));
                }
                if r.partial {
                    spans.push(Span::styled(" · partial", Style::default().fg(t.warn)));
                }
                rows.push((0, Line::from(spans)));
                if let Some(note) = &r.note {
                    rows.push((
                        3,
                        Line::from(Span::styled(note.clone(), Style::default().fg(t.warn))),
                    ));
                }
                if let Some(c) = &app.speed_context {
                    // A test can cross a band change on a 5G CPE; both ends are
                    // shown when they differ, never just the last one.
                    let band = match (&c.band_at_start, &c.band) {
                        (Some(a), b) if a != b => format!("{a} → {b}"),
                        _ => c.band.clone(),
                    };
                    rows.push((
                        2,
                        Line::from(Span::styled(
                            format!(
                                "through this host · {} · {} · peak device ↓ {} ↑ {}",
                                c.net_type,
                                band,
                                // Byte counters, so `bps`, not `bitrate`.
                                bps(c.router_peak_dl as f64),
                                bps(c.router_peak_ul as f64)
                            ),
                            Style::default().fg(t.dim),
                        )),
                    ));
                }
            } else {
                rows.push((
                    0,
                    Line::from(Span::styled(
                        "no speed test yet · T on this tab measures the path through this host",
                        Style::default().fg(t.dim),
                    )),
                ));
            }
        }
    }
    if let Some(e) = &app.speed_error {
        rows.push((
            0,
            Line::from(Span::styled(
                format!("speed test: {e}"),
                Style::default().fg(t.danger),
            )),
        ));
    }
    rows.push((
        1,
        Line::from(Span::styled(
            "p ping · T speed test (both from THIS machine, not from the router)",
            Style::default().fg(t.dim),
        )),
    ));

    // Admit optional rows by rank until the panel is full, then draw the
    // survivors in reading order.
    let mut admit: Vec<u8> = Vec::new();
    let mut used = rows.iter().filter(|(rank, _)| *rank == 0).count();
    for rank in 1..=3u8 {
        let count = rows.iter().filter(|(r, _)| *r == rank).count();
        if count > 0 && used + count <= room {
            used += count;
            admit.push(rank);
        }
    }
    let shown: Vec<Line> = rows
        .into_iter()
        .filter(|(rank, _)| *rank == 0 || admit.contains(rank))
        .map(|(_, line)| line)
        .collect();
    f.render_widget(
        Paragraph::new(shown).block(panel("TEST · this host".into(), t)),
        area,
    );
}

/// The last `history::SHOWN` runs, newest first. The title carries the count of
/// rows actually drawn and the legend, so the rows are all data.
fn speed_history_panel(f: &mut Frame, area: Rect, app: &App) {
    let t = &app.theme;
    let rows = visible_rows(area.height);
    let shown = app.history.len().min(rows);
    let title = if app.history_total == 0 {
        "SPEED · no saved runs".to_string()
    } else if app.history_warn.is_some() {
        format!(
            "SPEED · {shown} of {} · history problem, see log",
            app.history_total
        )
    } else {
        // The median is over the rows on screen, so the number beside it is
        // one a reader can check against the lines below.
        let median = crate::history::median_down(&app.history[..shown]);
        format!(
            "SPEED · {shown} of {} · med {:.1} Mbps · ms idle/loaded, * partial, ~band",
            app.history_total,
            median / 1e6
        )
    };
    let block = panel(title, t);
    let inner = block.inner(area);
    f.render_widget(block, area);
    if inner.width == 0 || inner.height == 0 {
        return;
    }
    let now = crate::app::unix_now();
    let mut lines: Vec<Line> = Vec::new();
    for e in app.history.iter().take(rows) {
        let age = dur(now.saturating_sub(e.ended_unix));
        let idle = e
            .ping_idle_ms
            .map(|v| format!("{v:.0}"))
            .unwrap_or_else(|| "-".into());
        let loaded = e
            .ping_loaded_ms
            .map(|v| format!("{v:.0}"))
            .unwrap_or_else(|| "-".into());
        let mut spans = vec![
            Span::styled(format!("{age:<4} "), Style::default().fg(t.dim)),
            Span::styled(
                format!("{:>6.1}↓", e.download_bps / 1e6),
                Style::default().fg(t.ok),
            ),
            Span::styled(
                format!("{:>6.1}↑", e.upload_bps / 1e6),
                Style::default().fg(t.accent),
            ),
            Span::styled(format!("{idle:>4} {loaded:>4}"), Style::default().fg(t.fg)),
        ];
        if e.status == crate::history::Status::Partial {
            spans.push(Span::styled(" *", Style::default().fg(t.warn)));
        }
        if e.band_changed {
            spans.push(Span::styled(" ~band", Style::default().fg(t.warn)));
        }
        lines.push(Line::from(spans));
    }
    if lines.is_empty() {
        lines.push(Line::from(Span::styled(
            "no saved runs · T measures one",
            Style::default().fg(t.dim),
        )));
    }
    f.render_widget(Paragraph::new(lines), inner);
}

// ----------------------------------------------------------------- clients

pub fn clients_tab(f: &mut Frame, area: Rect, app: &App) {
    let t = &app.theme;
    let Some(snap) = &app.snap else {
        collecting(f, area, "CLIENTS", t);
        return;
    };
    let wired = wired_panel(snap, t);
    let wired_need = wired.as_ref().map_or(0, |(_, l)| l.len() as u16 + 2);
    // Drawn under the Wi-Fi panel, starting at `top` rows into the tab.
    let draw_wired = |f: &mut Frame, top: u16, rows: u16| {
        if let Some((title, lines)) = wired {
            let rows = rows.min(area.height.saturating_sub(top));
            let rect = Rect {
                y: area.y + top,
                height: rows,
                ..area
            };
            f.render_widget(Paragraph::new(lines).block(panel(title, t)), rect);
        }
    };
    // A firmware without `wlan/host-list` is not a network with no devices. Say
    // which one it is instead of drawing an empty table under a "0" title. The
    // cable list is a separate read, so it still draws.
    if snap.unsupported.iter().any(|id| id == "clients") {
        let wifi_h = 3.min(area.height);
        f.render_widget(
            Paragraph::new(Line::from(Span::styled(
                "not exposed by this firmware",
                Style::default().fg(t.warn),
            )))
            .block(panel("WI-FI · not exposed".into(), t)),
            Rect {
                height: wifi_h,
                ..area
            },
        );
        draw_wired(f, wifi_h, wired_need);
        return;
    }
    let clients = app.sorted_clients();
    // Once for the frame: asking per row made the pane cost a sort per client.
    let selected_row = app.selected_client();
    let mut lines = vec![Line::from(Span::styled(
        format!(
            "{} {} {} {} {}",
            pad("name", 26),
            pad("ip", 15),
            pad("mac", 18),
            pad("band", 6),
            "connected"
        ),
        Style::default().fg(t.dim),
    ))];
    for (i, c) in clients.iter().enumerate() {
        let selected = Some(i) == selected_row;
        let style = if selected {
            Style::default()
                .bg(t.selected)
                .fg(t.fg)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(t.fg)
        };
        lines.push(Line::from(Span::styled(
            format!(
                "{} {} {} {} {} {}",
                if selected { "▶" } else { " " },
                pad(c.name.as_deref().unwrap_or("(unnamed)"), 26),
                pad(c.ip.as_deref().unwrap_or("-"), 15),
                pad(c.mac.as_deref().unwrap_or("-"), 18),
                pad(c.freq.as_deref().unwrap_or("-"), 6),
                dur(c.associated_secs)
            ),
            style,
        )));
    }
    if clients.is_empty() {
        lines.push(Line::from(Span::styled(
            "no associated hosts reported",
            Style::default().fg(t.dim),
        )));
    }
    // The inspector is this pane, not a second read: the client tier carries
    // these fields, and a per-client path does not exist on this firmware, so a
    // panel that polled faster would only cost the router and buy nothing. It is
    // drawn only when the pane has the rows to show all of it: a clipped pane
    // would hide the "not reported" line, which is the reason it exists.
    let mut inspector: Vec<Line> = Vec::new();
    if let Some(c) = selected_row.and_then(|i| clients.get(i)) {
        // Built in its own buffer so a short pane can drop it whole.
        let lines = &mut inspector;
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            format!(
                "selected {} {}",
                pad(c.name.as_deref().unwrap_or("(unnamed)"), 24),
                pad(c.ip.as_deref().unwrap_or("-"), 15)
            ),
            Style::default().fg(t.dim),
        )));
        for (label, value) in crate::client_detail::rows(c) {
            lines.push(Line::from(format!("  {} {}", pad(label, 10), value)));
        }
        let age = match app.age_for(crate::worker::Tier::Clients) {
            Some(age) => format!("read {} ago", crate::client_detail::age_word(age)),
            None => "not read yet".to_string(),
        };
        lines.push(Line::from(Span::styled(
            format!("  {} {}", pad("age", 10), age),
            Style::default().fg(t.dim),
        )));
        lines.push(Line::from(Span::styled(
            format!(
                "  not reported by this firmware: {}",
                crate::client_detail::NOT_REPORTED.join(", ")
            ),
            Style::default().fg(t.warn),
        )));
    }
    // The WIRED panel takes what the Wi-Fi rows leave, and at most half the tab
    // when both do not fit: the Wi-Fi table, its selection and the sort key
    // keep the larger share.
    let wifi_base = lines.len() as u16 + 4;
    let wired_h = if wifi_base + wired_need <= area.height {
        wired_need
    } else {
        wired_need.min((area.height / 2).max(area.height.saturating_sub(wifi_base)))
    };
    let wifi_room = area.height - wired_h;
    // The sort key is always visible; the inspector yields to it on a short pane.
    let room = wifi_room.saturating_sub(2) as usize;
    if lines.len() + inspector.len() + 2 <= room {
        lines.extend(inspector);
    }
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        format!("sort {}", app.client_sort.name()),
        Style::default().fg(t.dim),
    )));
    // The panel ends on its content; a short pane cuts the table, never the box.
    let used = (lines.len() as u16).saturating_add(2).min(wifi_room);
    f.render_widget(
        Paragraph::new(lines).block(panel(format!("WI-FI · {}", clients.len()), t)),
        Rect {
            height: used,
            ..area
        },
    );
    draw_wired(f, used, wired_h);
}

/// The WIRED panel's title and rows. `None` when there is nothing to say: the
/// cable list was never read and the firmware did not refuse it either (an
/// older recording, a fixture without the key).
fn wired_panel(snap: &Snapshot, t: &Theme) -> Option<(String, Vec<Line<'static>>)> {
    let Some(hosts) = &snap.wired_hosts else {
        if snap.unsupported.iter().any(|id| id == "wired") {
            return Some((
                "WIRED · not exposed".into(),
                vec![Line::from(Span::styled(
                    "not exposed by this firmware",
                    Style::default().fg(t.warn),
                ))],
            ));
        }
        return None;
    };
    // The Wi-Fi header's columns up to the MAC, so the two read as one list
    // split by medium. No row is selectable, so no row carries a marker, and
    // the rest fits an 80-column terminal.
    let mut lines = vec![Line::from(Span::styled(
        format!(
            "{} {} {} {} {}",
            pad("name", 26),
            pad("ip", 15),
            pad("mac", 18),
            pad("link", 9),
            "source"
        ),
        Style::default().fg(t.dim),
    ))];
    for h in hosts {
        let link = h
            .speed_mbps
            .map(|m| format!("{m} Mb/s"))
            .unwrap_or_default();
        // One rule for the firmware's AddressSource: STATIC reads as a word,
        // DHCP stays an acronym, and anything else is not guessed at.
        let address = match h.address_source.as_deref() {
            Some("STATIC") => "static",
            Some("DHCP") => "DHCP",
            _ => "",
        };
        lines.push(Line::from(Span::styled(
            format!(
                "{} {} {} {} {}",
                pad(h.name.as_deref().unwrap_or("(unnamed)"), 26),
                pad(h.ip.as_deref().unwrap_or("-"), 15),
                pad(h.mac.as_deref().unwrap_or("-"), 18),
                pad(&link, 9),
                address
            ),
            Style::default().fg(t.fg),
        )));
    }
    if hosts.is_empty() {
        lines.push(Line::from(Span::styled(
            "no wired hosts reported",
            Style::default().fg(t.dim),
        )));
    }
    Some((format!("WIRED · {}", hosts.len()), lines))
}

// --------------------------------------------------------------------- sms

/// Word wrap for a message body. Explicit newlines from the device are kept,
/// and a word wider than the pane is the only thing ever split: a body is read,
/// not cut to fit.
pub(crate) fn wrap_words(text: &str, width: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if width == 0 {
        return out;
    }
    for raw in text.split('\n') {
        let mut line = String::new();
        for word in raw.split_whitespace() {
            push_word(&mut out, &mut line, width, word);
        }
        out.push(line);
    }
    out
}

fn push_word(out: &mut Vec<String>, line: &mut String, width: usize, word: &str) {
    if line.is_empty() {
        if word.chars().count() <= width {
            line.push_str(word);
            return;
        }
        let mut rest = word;
        while rest.chars().count() > width {
            let cut = rest
                .char_indices()
                .nth(width)
                .map(|(i, _)| i)
                .unwrap_or(rest.len());
            out.push(rest[..cut].to_string());
            rest = &rest[cut..];
        }
        line.push_str(rest);
        return;
    }
    if line.chars().count() + 1 + word.chars().count() <= width {
        line.push(' ');
        line.push_str(word);
    } else {
        out.push(std::mem::take(line));
        push_word(out, line, width, word);
    }
}

/// The inbox list, the detail pane under it, and the counters above both when
/// the body is tall enough. Selection, the open message and the page all live in
/// `app.sms`; this function draws state, it never fetches or writes.
pub fn sms_tab(f: &mut Frame, area: Rect, app: &App) {
    let t = &app.theme;
    let Some(s) = &app.snap else {
        collecting(f, area, "SMS", t);
        return;
    };
    if area.height < 3 || area.width < 6 {
        return;
    }

    // Counters are a nicety: the reader gets the height when the frame is short.
    let (counters_area, rest) = if area.height >= 20 {
        let [c, r] = Layout::vertical([Constraint::Length(6), Constraint::Min(4)]).areas(area);
        (Some(c), r)
    } else {
        (None, area)
    };
    if let Some(ca) = counters_area {
        let mut lines = Vec::new();
        match &s.sms {
            Some(c) => {
                lines.push(kv(
                    "inbox",
                    format!("{} ({} unread)", c.inbox, c.unread),
                    Style::default().fg(t.value),
                    t.dim,
                ));
                lines.push(kv(
                    "outbox",
                    c.outbox.to_string(),
                    Style::default().fg(t.value),
                    t.dim,
                ));
                lines.push(kv(
                    "draft",
                    c.draft.to_string(),
                    Style::default().fg(t.value),
                    t.dim,
                ));
                lines.push(kv(
                    "capacity",
                    c.max.to_string(),
                    Style::default().fg(t.value),
                    t.dim,
                ));
            }
            None => lines.push(Line::from(Span::styled(
                "counters unavailable",
                Style::default().fg(t.dim),
            ))),
        }
        f.render_widget(Paragraph::new(lines).block(panel("COUNTERS".into(), t)), ca);
    }

    let (list_area, detail_area) = if rest.height >= 12 {
        let list_h = ((rest.height as u32 * 4) / 10).clamp(4, 20) as u16;
        let [l, d] = Layout::vertical([Constraint::Length(list_h), Constraint::Min(4)]).areas(rest);
        (l, Some(d))
    } else {
        (rest, None)
    };

    sms_list(f, list_area, app, t);
    if let Some(da) = detail_area {
        sms_detail(f, da, app, t);
    }
}

fn sms_list(f: &mut Frame, area: Rect, app: &App, t: &crate::theme::Theme) {
    let mut title = String::from("INBOX");
    let range = app.sms_range();
    if !range.is_empty() {
        title.push_str(&format!(" · {range}"));
    }
    if !app.sms.selected.is_empty() {
        title.push_str(&format!(" · {} selected", app.sms.selected.len()));
    }
    let inner_w = area.width.saturating_sub(2) as usize;
    let inner_h = area.height.saturating_sub(2) as usize;
    let mut lines: Vec<Line> = Vec::new();

    if let Some(err) = app.extras.as_ref().and_then(|x| x.sms_error.as_ref()) {
        lines.push(Line::from(Span::styled(
            format!("blocked: {err}"),
            Style::default().fg(t.warn).add_modifier(Modifier::BOLD),
        )));
        lines.push(Line::from(Span::styled(
            "the request carries the Ascending field this firmware needs, so the answer above",
            Style::default().fg(t.fg),
        )));
        lines.push(Line::from(Span::styled(
            "is the device's own: nothing was written and nothing was marked read.",
            Style::default().fg(t.fg),
        )));
    } else if app.extras.is_none() {
        lines.push(Line::from(Span::styled(
            if app.extras_requested {
                "reading inbox…"
            } else {
                "press R to read the inbox"
            },
            Style::default().fg(t.dim),
        )));
    } else if app.sms_rows().is_empty() {
        lines.push(Line::from(Span::styled(
            "inbox is empty",
            Style::default().fg(t.dim),
        )));
    } else {
        // Optional columns go before the text does: an index is always shown,
        // the date and then the sender are dropped as the pane narrows.
        // A column keeps one blank cell after it, so a value that fills its
        // width exactly can never run into the next one.
        let show_date = inner_w >= 68;
        let show_from = inner_w >= 44;
        let fixed = 2 + 6 + if show_from { 18 } else { 0 } + if show_date { 20 } else { 0 };
        let text_w = inner_w.saturating_sub(fixed).max(4);
        let mut head = vec![Span::styled("    idx  ", Style::default().fg(t.dim))];
        if show_from {
            head.push(Span::styled(pad("from", 18), Style::default().fg(t.dim)));
        }
        if show_date {
            head.push(Span::styled(pad("date", 20), Style::default().fg(t.dim)));
        }
        head.push(Span::styled("text", Style::default().fg(t.dim)));
        lines.push(Line::from(head));

        let rows = app.sms_rows();
        let offset = if app.sms.cursor >= inner_h.saturating_sub(1) {
            app.sms.cursor + 2 - inner_h
        } else {
            0
        };
        let room = inner_h.saturating_sub(1);
        for (i, m) in rows.iter().enumerate().skip(offset).take(room) {
            let index = m.index.as_deref().unwrap_or("-");
            let marked = app.sms.selected.contains(index);
            let at_cursor = i == app.sms.cursor;
            let mut spans = vec![
                Span::styled(
                    if marked { "* " } else { "  " },
                    Style::default().fg(if marked { t.accent } else { t.dim }),
                ),
                Span::styled(
                    if m.unread { "● " } else { "  " },
                    Style::default().fg(if m.unread { t.accent } else { t.dim }),
                ),
                Span::styled(
                    pad(index, 6),
                    Style::default().fg(if at_cursor { t.accent } else { t.fg }),
                ),
            ];
            if show_from {
                spans.push(Span::styled(
                    pad(m.phone.as_deref().unwrap_or("-"), 18),
                    Style::default().fg(t.fg),
                ));
            }
            if show_date {
                spans.push(Span::styled(
                    pad(m.date.as_deref().unwrap_or("-"), 20),
                    Style::default().fg(t.dim),
                ));
            }
            let flat = m
                .content
                .as_deref()
                .unwrap_or("")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            spans.push(Span::styled(
                truncate(&flat, text_w),
                Style::default().fg(t.fg),
            ));
            let mut line = Line::from(spans);
            if at_cursor {
                line = line.style(Style::default().bg(t.selected));
            }
            lines.push(line);
        }
    }
    f.render_widget(Paragraph::new(lines).block(panel(title, t)), area);
}

fn sms_detail(f: &mut Frame, area: Rect, app: &App, t: &crate::theme::Theme) {
    let open = app.sms.open.as_ref().and_then(|want| {
        app.sms_rows()
            .iter()
            .find(|m| m.index.as_deref() == Some(want.as_str()))
    });
    let inner_w = area.width.saturating_sub(2) as usize;
    let inner_h = area.height.saturating_sub(2) as usize;
    let mut lines: Vec<Line> = Vec::new();
    let title;
    match open {
        None => {
            title = "MESSAGE".to_string();
            lines.push(Line::from(Span::styled(
                "no message open · Enter opens the row under the cursor",
                Style::default().fg(t.dim),
            )));
            lines.push(Line::from(Span::styled(
                "sending is not enabled in this build",
                Style::default().fg(t.dim),
            )));
        }
        Some(m) => {
            let body = m.content.as_deref().unwrap_or("");
            let wrapped = wrap_words(body, inner_w.max(1));
            title = format!("MESSAGE · index {}", m.index.as_deref().unwrap_or("-"));
            let head = vec![
                Span::styled(
                    format!("index {} · ", m.index.as_deref().unwrap_or("-")),
                    Style::default().fg(t.dim),
                ),
                Span::styled(
                    m.phone.as_deref().unwrap_or("-").to_string(),
                    Style::default().fg(t.accent),
                ),
                Span::styled(
                    format!(" · {}", m.date.as_deref().unwrap_or("-")),
                    Style::default().fg(t.dim),
                ),
                Span::styled(
                    format!(
                        " · {} chars · {} lines · {}",
                        body.chars().count(),
                        wrapped.len(),
                        if m.unread { "unread" } else { "read" }
                    ),
                    Style::default().fg(t.dim),
                ),
            ];
            lines.push(Line::from(head));
            lines.push(Line::from(""));
            // Scroll stays inside the pane: the header never scrolls away, so
            // the reader always knows which message is on screen.
            let room = inner_h.saturating_sub(3);
            let scroll = (app.sms.scroll as usize).min(wrapped.len().saturating_sub(1));
            for line in wrapped.iter().skip(scroll).take(room) {
                lines.push(Line::from(Span::styled(
                    line.clone(),
                    Style::default().fg(t.fg),
                )));
            }
            if wrapped.len() > scroll + room {
                lines.push(Line::from(Span::styled(
                    format!("… {} more lines", wrapped.len() - scroll - room),
                    Style::default().fg(t.dim),
                )));
            }
        }
    }
    f.render_widget(Paragraph::new(lines).block(panel(title, t)), area);
}

// --------------------------------------------------------------------- dns

pub fn dns_tab(f: &mut Frame, area: Rect, app: &App) {
    let t = &app.theme;
    let current = app.snap.as_ref().and_then(|s| s.dns.as_ref());
    let mut lines = Vec::new();
    match current {
        Some(d) => {
            let manual = d.is_manual();
            let mode = if manual {
                "manual".to_string()
            } else {
                match &d.lan_ip {
                    Some(lan) => format!("router as resolver ({lan})"),
                    None => "router as resolver".to_string(),
                }
            };
            lines.push(Line::from(vec![
                Span::styled(pad("current", 10), Style::default().fg(t.dim)),
                Span::styled(
                    pad(&mode, 32),
                    Style::default().fg(if manual { t.accent } else { t.ok }),
                ),
                Span::styled(
                    format!(
                        "{} / {}",
                        d.primary.clone().unwrap_or_else(|| "-".into()),
                        d.secondary.clone().unwrap_or_else(|| "-".into())
                    ),
                    Style::default().fg(t.fg),
                ),
            ]));
            if d.editable == Some(false) {
                lines.push(Line::from(vec![
                    Span::styled(pad("editable", 10), Style::default().fg(t.dim)),
                    Span::styled(
                        "no: this firmware has no LAN DHCP DNS setting",
                        Style::default().fg(t.warn),
                    ),
                ]));
            }
        }
        None => lines.push(Line::from(Span::styled(
            "dhcp/settings unavailable on this firmware",
            Style::default().fg(t.danger),
        ))),
    }
    lines.push(Line::from(""));

    for (i, (name, preset)) in crate::app::DNS_PRESETS.iter().enumerate() {
        let selected = i == app.dns_preset;
        let style = if selected {
            Style::default()
                .fg(active_text_colour(t))
                .bg(t.accent)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(t.fg)
        };
        let detail = match preset {
            crate::app::DnsPreset::Automatic => {
                "keep the servers the DHCP server hands out".to_string()
            }
            crate::app::DnsPreset::Servers(primary, secondary) => {
                format!("{primary} / {secondary}")
            }
            crate::app::DnsPreset::Custom => {
                "opens the prompt: type any two IPv4 servers".to_string()
            }
        };
        lines.push(Line::from(Span::styled(
            format!("{} {}", if selected { "▶" } else { " " }, pad(name, 44)),
            style,
        )));
        lines.push(Line::from(Span::styled(
            format!("    {}", pad(&detail, 52)),
            Style::default().fg(t.dim),
        )));
    }

    lines.push(Line::from(""));
    let write_style = match &app.write {
        crate::write::WriteState::Failed { .. } => Style::default().fg(t.danger),
        crate::write::WriteState::Success { .. } => Style::default().fg(t.ok),
        crate::write::WriteState::Idle => Style::default().fg(t.dim),
        _ => Style::default().fg(t.warn),
    };
    // The box, not the terminal, decides this row: the refusal reason is longer
    // than the panel at 80 columns and ratatui cut it dead at the border, mid
    // word, with no sign that anything was missing. Cut it ourselves, one column
    // short of the frame, so the ellipsis lands inside the box.
    let inner_w = area.width.saturating_sub(2) as usize;
    let room = inner_w.saturating_sub(10);
    let verdict = if room == 0 {
        String::new()
    } else {
        truncate(&app.write.label(), room)
    };
    lines.push(Line::from(vec![
        Span::styled(pad("write", 10), Style::default().fg(t.dim)),
        Span::styled(verdict, write_style),
    ]));
    lines.push(Line::from(Span::styled(
        "every write is verified by reading dhcp/settings back",
        Style::default().fg(t.dim),
    )));

    // The menu ends on its last line; the rows below stay unpainted.
    let used = (lines.len() as u16).saturating_add(2).min(area.height);
    let area = Rect {
        height: used,
        ..area
    };
    f.render_widget(Paragraph::new(lines).block(panel("DNS".into(), t)), area);
}

// ------------------------------------------------------------------ device

/// Rows the DEVICE box keeps when the pane is too short to size it to content.
const DEVICE_INFO_MIN_H: u16 = 12;
/// Rows reserved for EVENTS under DEVICE: the box shrinks to its entries, but
/// DEVICE never grows into this reservation.
const DEVICE_LOG_ROWS: u16 = 9;

pub fn device_tab(f: &mut Frame, area: Rect, app: &App) {
    let t = &app.theme;
    let Some(s) = &app.snap else {
        f.render_widget(
            Paragraph::new("waiting…").block(panel("DEVICE".into(), t)),
            area,
        );
        return;
    };
    let d = &s.device;

    let mut lines = vec![
        kv(
            "model",
            opt_s(&d.name),
            Style::default().fg(t.accent),
            t.dim,
        ),
        kv(
            "software",
            opt_s(&d.software),
            Style::default().fg(t.fg),
            t.dim,
        ),
        kv("webui", opt_s(&d.webui), Style::default().fg(t.fg), t.dim),
        kv(
            "hardware",
            opt_s(&d.hardware),
            Style::default().fg(t.fg),
            t.dim,
        ),
        kv("serial", opt_s(&d.serial), Style::default().fg(t.fg), t.dim),
        kv("imei", opt_s(&d.imei), Style::default().fg(t.fg), t.dim),
        kv("wan ip", opt_s(&d.wan_ip), Style::default().fg(t.fg), t.dim),
        kv(
            "uptime",
            d.uptime_secs.map(dur).unwrap_or_else(|| "-".into()),
            Style::default().fg(t.value),
            t.dim,
        ),
    ];
    match app.extras.as_ref() {
        Some(x) => {
            if let Some(pin) = &x.pin {
                lines.push(kv(
                    "sim",
                    format!(
                        "state {} · pin opt {} · retries {} / puk {}",
                        pin.sim_state_label(),
                        pin.pin_state.clone().unwrap_or_else(|| "-".into()),
                        pin.pin_retries.clone().unwrap_or_else(|| "-".into()),
                        pin.puk_retries.clone().unwrap_or_else(|| "-".into())
                    ),
                    Style::default().fg(if pin.locked() { t.danger } else { t.fg }),
                    t.dim,
                ));
            }
            if let Some(md) = x.mobile_data {
                lines.push(kv(
                    "mobile",
                    if md {
                        "data on".into()
                    } else {
                        "data off".into()
                    },
                    Style::default().fg(if md { t.ok } else { t.warn }),
                    t.dim,
                ));
            }
            for (slot, r) in x.wifi_radios.iter().enumerate() {
                let key = if slot == 0 { "f" } else { "F" };
                let (word, colour) = match r.enabled {
                    Some(true) => ("on", t.ok),
                    Some(false) => ("off", t.warn),
                    None => ("not reported", t.dim),
                };
                let hint = if slot < 2 && app.allow_write {
                    format!("  ({key} switches)")
                } else {
                    String::new()
                };
                lines.push(kv(
                    "wifi",
                    format!("{} {word}{hint}", r.label()),
                    Style::default().fg(colour),
                    t.dim,
                ));
            }
            if x.cell_lock == Some(false) {
                lines.push(kv(
                    "cell lock",
                    "off on this firmware".into(),
                    Style::default().fg(t.dim),
                    t.dim,
                ));
            }
        }
        None => lines.push(Line::from(Span::styled(
            if app.extras_requested {
                "reading SIM state…"
            } else {
                "press R for SIM / data state"
            },
            Style::default().fg(t.dim),
        ))),
    }
    lines.push(Line::from(""));
    // A pane with room for both floors sizes each box to its content and leaves
    // the rest unpainted; a smaller one keeps the fixed split.
    let tall = area.height >= DEVICE_INFO_MIN_H + DEVICE_LOG_ROWS;
    let [info_area, mut log_area] = if tall {
        let info_h = (lines.len() as u16 + 2).min(area.height - DEVICE_LOG_ROWS);
        Layout::vertical([Constraint::Length(info_h), Constraint::Min(0)]).areas(area)
    } else {
        Layout::vertical([
            Constraint::Min(DEVICE_INFO_MIN_H),
            Constraint::Length(DEVICE_LOG_ROWS),
        ])
        .areas(area)
    };
    f.render_widget(
        Paragraph::new(lines).block(panel("DEVICE".into(), t)),
        info_area,
    );

    let mut log_lines = Vec::new();
    if app.event_log.is_empty() {
        log_lines.push(Line::from(Span::styled(
            "no events this session",
            Style::default().fg(t.dim),
        )));
    }
    // The stamp takes eight cells plus the panel's own two, and the rows are
    // counted as they are drawn: the newest entry may spend up to three on its
    // tail, every older one keeps a single row, so a long message never pushes
    // the rest of the session out of the panel.
    let mut left = log_area.height.saturating_sub(2) as usize;
    let mut newest = true;
    for e in app.event_log.iter() {
        if left == 0 {
            break;
        }
        let colour = match e.level {
            crate::app::LogLevel::Info => t.fg,
            crate::app::LogLevel::Warn => t.warn,
            crate::app::LogLevel::Error => t.danger,
        };
        let rows = if newest { left.min(3) } else { 1 };
        newest = false;
        for (row, part) in wrap_to_cells(&e.msg, log_area.width.saturating_sub(10) as usize, rows)
            .into_iter()
            .enumerate()
        {
            log_lines.push(Line::from(vec![
                Span::styled(
                    if row == 0 {
                        format!("{:<8}", format!("+{}s", e.at))
                    } else {
                        " ".repeat(8)
                    },
                    Style::default().fg(t.dim),
                ),
                Span::styled(part, Style::default().fg(colour)),
            ]));
            left -= 1;
        }
    }
    if tall {
        log_area.height = (log_lines.len() as u16 + 2).min(log_area.height);
    }
    f.render_widget(
        Paragraph::new(log_lines).block(panel(format!("EVENTS · {}", app.event_log.len()), t)),
        log_area,
    );
}

// ------------------------------------------------------------------ signal

/// The window the Signal tab reads its history, cards and integrity over.
const SIGNAL_WINDOW_SECS: u64 = crate::network::radio::RADIO_STATS_WINDOWS[2];

/// Columns the metric labels of the history take: a name or unit, the scale
/// value and the axis tick.
const SIGNAL_LABEL_W: usize = 11;

/// Columns the current and median figures take on the right of the history.
const SIGNAL_FIGURES_W: usize = 18;

/// The Signal tab's zones top to bottom: the cards, the guard's line, the
/// shared history and the context row. The history never goes; the context
/// row goes before the cards, and the guard's line before both.
const SIGNAL_ZONES: [RadioZone; 4] = [
    RadioZone {
        min: 4,
        want: 4,
        drop: 1,
        grow: false,
    },
    RadioZone {
        min: 1,
        want: 1,
        drop: 3,
        grow: false,
    },
    RadioZone {
        min: 5,
        want: 10,
        drop: 0,
        grow: true,
    },
    RadioZone {
        min: 5,
        want: 9,
        drop: 2,
        grow: false,
    },
];

/// One figure of the Signal tab: what the sample carries, how it is named,
/// how it is classed and the narrowest scale its band is drawn on.
#[derive(Clone, Copy)]
struct SignalFigure {
    name: &'static str,
    unit: &'static str,
    metric: crate::network::radio::RadioMetric,
    read: fn(&crate::network::radio::RadioSample) -> Option<f32>,
    class: fn(f32) -> crate::radio::QualityClass,
    /// The smallest span the band's scale shows, so a flat run is drawn flat
    /// instead of its rounding being stretched over the whole band.
    min_span: f64,
    decimals: usize,
}

const SIGNAL_FIGURES: [SignalFigure; 4] = [
    SignalFigure {
        name: "SINR",
        unit: "dB",
        metric: crate::network::radio::RadioMetric::Sinr,
        read: |s| s.sinr_db,
        class: crate::radio::classify_sinr,
        min_span: 6.0,
        decimals: 1,
    },
    SignalFigure {
        name: "RSRP",
        unit: "dBm",
        metric: crate::network::radio::RadioMetric::Rsrp,
        read: |s| s.rsrp_dbm,
        class: crate::radio::classify_rsrp,
        min_span: 8.0,
        decimals: 0,
    },
    SignalFigure {
        name: "RSRQ",
        unit: "dB",
        metric: crate::network::radio::RadioMetric::Rsrq,
        read: |s| s.rsrq_db,
        class: crate::radio::classify_rsrq,
        min_span: 4.0,
        decimals: 0,
    },
    SignalFigure {
        name: "RSSI",
        unit: "dBm",
        metric: crate::network::radio::RadioMetric::Rssi,
        read: |s| s.rssi_dbm,
        class: crate::radio::classify_rssi,
        min_span: 6.0,
        decimals: 0,
    },
];

fn signal_figure_text(v: Option<f64>, decimals: usize) -> String {
    v.map_or_else(|| "-".to_string(), |v| format!("{v:.decimals$}"))
}

/// The Signal tab in its full view: the four readings now, one history on a
/// shared time axis, and what the router reports beside the data's integrity
/// and the radio events. The gauge layout stays one `v` away.
pub fn signal_body(f: &mut Frame, area: Rect, app: &App) {
    let t = &app.theme;
    let Some(s) = &app.snap else {
        collecting(f, area, "SIGNAL", t);
        return;
    };
    if area.height < 12 || area.width < 40 {
        f.render_widget(
            Paragraph::new(size_notice("signal", area.width as usize)),
            area,
        );
        return;
    }
    let guard = guard_line(app);
    let mut zones = SIGNAL_ZONES;
    if guard.is_none() {
        zones[1].min = 0;
        zones[1].want = 0;
    }
    let heights = radio_zones(&zones, area.height);
    let areas = zone_areas(area, &heights);
    let stats = app.net.radio.stats(app.radio_cadence_ms());
    let window = stats.windows.iter().find(|w| w.secs == SIGNAL_WINDOW_SECS);
    if let Some(r) = areas[0] {
        signal_cards(f, r, app, window);
    }
    if let (Some(r), Some((text, style))) = (areas[1], guard) {
        f.render_widget(
            Paragraph::new(Line::from(Span::styled(
                truncate(&text, r.width as usize),
                style,
            ))),
            r,
        );
    }
    if let Some(r) = areas[2] {
        signal_history(f, r, app, window);
    }
    if let Some(r) = areas[3] {
        signal_lower(f, r, app, s, window);
    }
}

/// One card per reading: the newest value with its class in a word, and the
/// median over the window under it.
fn signal_cards(
    f: &mut Frame,
    area: Rect,
    app: &App,
    window: Option<&crate::network::radio::WindowStats>,
) {
    let t = &app.theme;
    let cells = zone_row(area, &[1, 1, 1, 1]);
    let newest = app.net.radio.samples().next_back();
    for (fig, r) in SIGNAL_FIGURES.iter().zip(cells) {
        let inner = r.width.saturating_sub(2) as usize;
        let now = newest.and_then(fig.read).filter(|v| v.is_finite());
        let first = match now {
            Some(v) => {
                let class = (fig.class)(v);
                Line::from(vec![
                    Span::styled(
                        format!(
                            " {} {}",
                            signal_figure_text(Some(f64::from(v)), fig.decimals),
                            fig.unit
                        ),
                        Style::default()
                            .fg(t.step_color(class.step()))
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::raw(format!("  {}", class.word())),
                ])
            }
            None => Line::from(Span::styled(
                " -  not in the last read",
                Style::default().fg(t.dim),
            )),
        };
        let median = window.map(|w| w.metric(fig.metric)).and_then(|m| m.p50);
        let span = match window {
            Some(w) if w.full => crate::antenna::window_label(w.secs),
            Some(_) => "so far".to_string(),
            None => "no history".to_string(),
        };
        let med = signal_figure_text(median, fig.decimals);
        let second = fit_form(
            inner,
            &[format!(" median {med} · {span}"), format!(" med {med}")],
        );
        f.render_widget(
            Paragraph::new(vec![
                first,
                Line::from(Span::styled(second, Style::default().fg(t.dim))),
            ])
            .block(panel(format!("{} · now", fig.name), t)),
            r,
        );
    }
}

/// The span a band is drawn on: the reads in the window, widened to the
/// figure's narrowest span and rounded out to whole units.
fn signal_scale(values: impl Iterator<Item = f64>, min_span: f64) -> Option<(f64, f64)> {
    let (lo, hi) = values.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
        (lo.min(v), hi.max(v))
    });
    if !lo.is_finite() || !hi.is_finite() {
        return None;
    }
    let widen = (min_span - (hi - lo)).max(0.0) / 2.0;
    Some(((lo - widen).floor(), (hi + widen).ceil()))
}

/// The reads of a window spread over `cols` columns, oldest left, each
/// column holding the reads whose time falls in it.
struct SignalColumns<'a> {
    start: u64,
    end: u64,
    cols: usize,
    /// `end - start`: the window, or less while the clock is younger than it.
    span: u64,
    reads: Vec<Vec<&'a crate::network::radio::RadioSample>>,
    /// Per column: 0 before the history begins, 1 covered by reads, 2 partly
    /// inside a missed-read silence, 3 wholly inside one.
    cover: Vec<u8>,
}

impl<'a> SignalColumns<'a> {
    fn new(app: &'a App, end: u64, cols: usize) -> SignalColumns<'a> {
        use crate::network::radio::is_missed_read;
        let start = end.saturating_sub(SIGNAL_WINDOW_SECS * 1000);
        let span = (end - start).max(1);
        let cadence = app.radio_cadence_ms();
        let col_of = |at: u64| {
            ((at.saturating_sub(start) as u128 * cols as u128 / span as u128) as usize)
                .min(cols.saturating_sub(1))
        };
        let mut reads: Vec<Vec<&crate::network::radio::RadioSample>> = vec![Vec::new(); cols];
        let mut silences: Vec<(u64, u64)> = Vec::new();
        let mut prev: Option<u64> = None;
        let mut oldest: Option<u64> = None;
        for s in app.net.radio.samples() {
            if let Some(p) = prev {
                if is_missed_read(s.at_ms.saturating_sub(p), cadence) && s.at_ms > start {
                    silences.push((p, s.at_ms));
                }
            }
            prev = Some(s.at_ms);
            if s.at_ms < start || s.at_ms > end {
                continue;
            }
            oldest.get_or_insert(s.at_ms);
            reads[col_of(s.at_ms)].push(s);
        }
        // A link that stopped answering is a silence up to the right edge.
        if let Some(p) = prev {
            if is_missed_read(end.saturating_sub(p), cadence) {
                silences.push((p, end));
            }
        }
        let first = match (oldest, app.net.radio.samples().next()) {
            (_, Some(s)) if s.at_ms <= start => start,
            (Some(o), _) => o,
            _ => end,
        };
        let cover = (0..cols)
            .map(|c| {
                let cs = start + (c as u128 * span as u128 / cols as u128) as u64;
                let ce = start + ((c as u128 + 1) * span as u128 / cols as u128) as u64;
                if ce <= first && reads[c].is_empty() {
                    return 0;
                }
                let mut state = 1;
                for (a, b) in &silences {
                    if *a <= cs && *b >= ce && reads[c].is_empty() {
                        return 3;
                    }
                    if *a < ce && *b > cs {
                        state = 2;
                    }
                }
                state
            })
            .collect();
        SignalColumns {
            start,
            end,
            cols,
            span,
            reads,
            cover,
        }
    }

    /// The column a time falls in, or `None` outside the window.
    fn col(&self, at: u64) -> Option<usize> {
        if at < self.start || at > self.end || self.cols == 0 {
            return None;
        }
        Some(((at - self.start) as u128 * self.cols as u128 / self.span as u128) as usize)
            .map(|c| c.min(self.cols - 1))
    }

    /// One figure per column: the lowest read in it, so a dip shorter than a
    /// column survives. A column without a read inside covered history holds
    /// the read before it, which is still the newest the router gave; inside
    /// a silence it stays empty.
    fn values(&self, fig: &SignalFigure) -> Vec<Option<f64>> {
        let mut held: Option<f64> = None;
        (0..self.cols)
            .map(|c| {
                let low = self.reads[c]
                    .iter()
                    .filter_map(|s| (fig.read)(s))
                    .filter(|v| v.is_finite())
                    .map(f64::from)
                    .fold(None, |m: Option<f64>, v| Some(m.map_or(v, |m| m.min(v))));
                match (low, self.cover[c]) {
                    (Some(v), _) => {
                        held = self.reads[c]
                            .last()
                            .and_then(|s| (fig.read)(s))
                            .filter(|v| v.is_finite())
                            .map(f64::from)
                            .or(Some(v));
                        Some(v)
                    }
                    (None, 1) => held,
                    _ => {
                        held = None;
                        None
                    }
                }
            })
            .collect()
    }
}

/// Inner rows a history needs before it draws its time axis.
const SIGNAL_AXIS_MIN_H: usize = 9;

/// The history: one band per reading on one time axis, the events above it,
/// the read coverage under it and the axis last.
fn signal_history(
    f: &mut Frame,
    area: Rect,
    app: &App,
    window: Option<&crate::network::radio::WindowStats>,
) {
    let t = &app.theme;
    let dim = Style::default().fg(t.dim);
    let inner_w = area.width.saturating_sub(2) as usize;
    let inner_h = area.height.saturating_sub(2) as usize;
    let figures_w = if inner_w >= SIGNAL_LABEL_W + 70 + SIGNAL_FIGURES_W {
        SIGNAL_FIGURES_W
    } else {
        0
    };
    let cols = inner_w.saturating_sub(SIGNAL_LABEL_W + figures_w);
    let window_text = crate::antenna::window_label(SIGNAL_WINDOW_SECS);
    let mut forms = vec![
        format!("SYNCHRONIZED RF HISTORY · last {window_text} · lowest read per column"),
        format!("SYNCHRONIZED RF HISTORY · last {window_text}"),
        "RF HISTORY".to_string(),
    ];
    // The title names the time axis only on a panel tall enough to draw it.
    if inner_h >= SIGNAL_AXIS_MIN_H {
        forms.insert(
            0,
            format!(
                "SYNCHRONIZED RF HISTORY · last {window_text} · one time axis · lowest read per column"
            ),
        );
    }
    let title = fit_form(inner_w, &forms);
    let block = panel(title, t);
    let inner = block.inner(area);
    f.render_widget(block, area);
    let Some(end) = app.radio_clock() else {
        f.render_widget(
            Paragraph::new(Span::styled(" no radio read yet", dim)),
            inner,
        );
        return;
    };
    if cols < 10 || inner_h < 3 {
        return;
    }
    let grid = SignalColumns::new(app, end, cols);
    let ascii = app.graph.is_ascii();
    // The coverage row says where reads are missing, so it outlasts the
    // axis; the event markers go first.
    let cover_row = usize::from(inner_h >= 8);
    let axis_rows = if inner_h >= 14 {
        2
    } else if inner_h >= SIGNAL_AXIS_MIN_H {
        1
    } else {
        0
    };
    // The marker row carries the event marks and the figure heads; with
    // neither in the window it would be a blank row taken from the bands.
    let events: Vec<(usize, char)> = app
        .radio_events()
        .iter()
        .filter_map(|e| {
            let glyph = if ascii {
                e.ascii_glyph()
            } else {
                e.glyph().chars().next().unwrap_or(' ')
            };
            grid.col(e.at_ms).map(|c| (c, glyph))
        })
        .collect();
    let marker_row = usize::from(inner_h >= 12 && (figures_w > 0 || !events.is_empty()));
    let rest = inner_h - axis_rows - cover_row - marker_row;
    let shown = if rest >= 8 { 4 } else { 3.min(rest.max(1)) };
    // The rows a band count does not divide go to the first bands, so the
    // panel has no idle rows above its coverage row.
    let bands: Vec<usize> = (0..shown)
        .map(|i| rest / shown + usize::from(i < rest % shown))
        .collect();
    let pad = " ".repeat(SIGNAL_LABEL_W);
    let mut lines: Vec<Line<'static>> = Vec::new();

    if marker_row == 1 {
        let mut row = vec![' '; cols];
        for (c, glyph) in &events {
            row[*c] = *glyph;
        }
        let mut spans = vec![
            Span::raw(pad.clone()),
            Span::styled(
                row.into_iter().collect::<String>(),
                Style::default().fg(t.warn),
            ),
        ];
        if figures_w > 0 {
            spans.push(Span::styled(format!("{:>8}{:>8}  ", "now", "median"), dim));
        }
        lines.push(Line::from(spans));
    }

    for (i, (fig, band)) in SIGNAL_FIGURES.iter().zip(&bands).enumerate() {
        let gap = usize::from(*band >= 4 && i + 1 < shown);
        let draw = band - gap;
        let values = grid.values(fig);
        let scale = signal_scale(values.iter().flatten().copied(), fig.min_span);
        let levels = draw * 8;
        for r in 0..draw {
            let from_bottom = draw - 1 - r;
            let (lo, hi) = scale.unwrap_or((0.0, 0.0));
            let label = if r == 0 {
                let v = scale.map_or_else(|| "-".to_string(), |_| format!("{hi:.0}"));
                format!(" {:<4}{v:>4} ┤", fig.name)
            } else if r + 1 == draw {
                let v = scale.map_or_else(|| "-".to_string(), |_| format!("{lo:.0}"));
                format!(" {:<4}{v:>4} ┤", fig.unit)
            } else {
                format!("{}│", " ".repeat(SIGNAL_LABEL_W - 1))
            };
            let label = if draw == 1 {
                format!(" {:<4}{:>4} ┤", fig.name, fig.unit)
            } else {
                label
            };
            let mut spans = vec![Span::styled(label, dim)];
            for v in &values {
                let (glyph, style) = match v {
                    Some(v) => {
                        let span = (hi - lo).max(f64::EPSILON);
                        let level = (((v - lo) / span) * levels as f64)
                            .round()
                            .clamp(1.0, levels as f64) as usize;
                        let fill = level.saturating_sub(from_bottom * 8).min(8);
                        let glyph = match fill {
                            0 => ' ',
                            n if ascii => ASCII_EIGHTHS[n - 1],
                            n => EIGHTHS[n - 1],
                        };
                        let class = (fig.class)(*v as f32);
                        (glyph, Style::default().fg(t.step_color(class.step())))
                    }
                    None => (' ', dim),
                };
                push_run(&mut spans, glyph, style);
            }
            if figures_w > 0 && r == 0 {
                let m = window.map(|w| w.metric(fig.metric));
                spans.push(Span::styled(
                    format!(
                        "{:>8}{:>8}  ",
                        signal_figure_text(m.and_then(|m| m.current), fig.decimals),
                        signal_figure_text(m.and_then(|m| m.p50), fig.decimals)
                    ),
                    Style::default().fg(t.value),
                ));
            }
            lines.push(Line::from(spans));
        }
        if gap == 1 {
            lines.push(Line::default());
        }
    }

    if cover_row == 1 {
        let mut spans = vec![Span::styled(
            format!(" {:<w$}", "covered", w = SIGNAL_LABEL_W - 1),
            dim,
        )];
        for c in &grid.cover {
            let (glyph, style) = match c {
                0 => (' ', dim),
                1 => (if ascii { '=' } else { '▀' }, Style::default().fg(t.ok)),
                2 => (if ascii { '-' } else { '▄' }, Style::default().fg(t.warn)),
                _ => (if ascii { 'x' } else { '×' }, Style::default().fg(t.danger)),
            };
            push_run(&mut spans, glyph, style);
        }
        if figures_w > 0 {
            if let Some(w) = window {
                spans.push(Span::styled(
                    truncate(
                        &format!("  {} of {} reads", w.reads, w.expected.max(w.reads)),
                        figures_w,
                    ),
                    dim,
                ));
            }
        }
        lines.push(Line::from(spans));
    }
    if axis_rows > 0 {
        let minutes = SIGNAL_WINDOW_SECS / 60;
        // A clock younger than the window has no tick before its first minute.
        let ticks: Vec<(usize, String)> = (0..=minutes)
            .filter_map(|k| {
                let at = end.checked_sub((minutes - k) * 60_000)?;
                let col = grid.col(at)?;
                let text = if k == minutes {
                    "now".to_string()
                } else {
                    format!("-{} m", minutes - k)
                };
                Some((col, text))
            })
            .collect();
        let (tick, rule_glyph) = if ascii { ('+', '-') } else { ('┴', '─') };
        let mut rule: Vec<char> = vec![rule_glyph; cols];
        for (c, _) in &ticks {
            rule[*c] = tick;
        }
        lines.push(Line::from(vec![
            Span::raw(pad.clone()),
            Span::styled(rule.into_iter().collect::<String>(), dim),
        ]));
        if axis_rows == 2 {
            let mut row = vec![' '; cols];
            let mut free_from = 0usize;
            for (c, text) in &ticks {
                let n = text.chars().count();
                let at = (c + 1).saturating_sub(n).max(free_from);
                if at + n > cols {
                    continue;
                }
                for (k, ch) in text.chars().enumerate() {
                    row[at + k] = ch;
                }
                free_from = at + n + 1;
            }
            lines.push(Line::from(vec![
                Span::raw(pad.clone()),
                Span::styled(row.into_iter().collect::<String>(), dim),
            ]));
        }
    }
    f.render_widget(Paragraph::new(lines), inner);
}

/// The bottom row: what the router reports about the carrier, the data's
/// integrity over the window and the radio events, as wide as the row allows.
fn signal_lower(
    f: &mut Frame,
    area: Rect,
    app: &App,
    s: &Snapshot,
    window: Option<&crate::network::radio::WindowStats>,
) {
    let t = &app.theme;
    let dim = Style::default().fg(t.dim);
    let weights: &[u16] = if area.width >= 120 {
        &[34, 34, 44]
    } else if area.width >= 80 {
        &[1, 1]
    } else {
        &[1]
    };
    let cells = zone_row(area, weights);
    let ctx = cells[0];
    let lock = (app.extras.as_ref().and_then(|x| x.cell_lock) == Some(false))
        .then_some(" cell lock: not offered by this firmware");
    let ctx_w = ctx.width.saturating_sub(2) as usize;
    let ctx_h = ctx.height.saturating_sub(2) as usize;
    let mut rows = align_context_rows(&s.signal, s.connection.endc, lock, ctx_w, ctx_h);
    // The modulation the scheduler chose is Signal's own row: it reads the
    // link, not the aim, so Align leaves it out.
    let mcs = |v: Option<u8>| v.map_or_else(|| "-".to_string(), |v| v.to_string());
    if rows.len() < ctx_h && (s.signal.dl_mcs.is_some() || s.signal.ul_mcs.is_some()) {
        rows.push(truncate(
            &format!(
                " MCS  DL {} / UL {}",
                mcs(s.signal.dl_mcs),
                mcs(s.signal.ul_mcs)
            ),
            ctx_w,
        ));
    }
    let title = if ctx.width >= 46 {
        "RF CONTEXT · what the router reports"
    } else {
        "RF CONTEXT"
    };
    f.render_widget(
        Paragraph::new(rows.into_iter().map(Line::from).collect::<Vec<_>>())
            .block(panel(title.into(), t)),
        ctx,
    );
    if cells.len() == 3 {
        let r = cells[1];
        let inner = r.width.saturating_sub(2) as usize;
        let mut lines: Vec<Line<'static>> = Vec::new();
        let cadence = app.radio_cadence_ms() as f64 / 1000.0;
        match window {
            Some(w) => {
                // A poll faster than the cadence lands more reads than the
                // window expects; the count then is its own denominator.
                let expected = w.expected.max(w.reads);
                let pct = (w.reads * 100)
                    .checked_div(expected)
                    .map_or_else(String::new, |p| format!("  {p} %"));
                lines.push(Line::from(format!(
                    " reads    {} of {expected}{pct}",
                    w.reads
                )));
                lines.push(Line::from(if w.gaps == 0 {
                    " gaps     none".to_string()
                } else {
                    format!(
                        " gaps     {} · longest {} s",
                        w.gaps,
                        w.longest_gap_ms / 1000
                    )
                }));
                lines.push(Line::from(format!(" cadence  every {cadence:.1} s")));
                lines.push(Line::from(format!(
                    " refused  {} out of range",
                    w.out_of_range
                )));
                if !w.full {
                    lines.push(Line::from(Span::styled(
                        " history  shorter than the window",
                        Style::default().fg(t.warn),
                    )));
                }
                lines.push(Line::from(Span::styled(
                    " clock    each read time-stamped",
                    dim,
                )));
            }
            None => lines.push(Line::from(Span::styled(" no radio read yet", dim))),
        }
        let lines = lines
            .into_iter()
            .map(|l| {
                let text: String = l.spans.iter().map(|s| s.content.as_ref()).collect();
                let style = l.spans.first().map(|s| s.style).unwrap_or_default();
                Line::from(Span::styled(truncate(&text, inner), style))
            })
            .collect::<Vec<_>>();
        f.render_widget(
            Paragraph::new(lines).block(panel(
                format!(
                    "DATA INTEGRITY · {}",
                    crate::antenna::window_label(SIGNAL_WINDOW_SECS)
                ),
                t,
            )),
            r,
        );
    }
    if let Some(r) = cells.get(1..).and_then(|rest| rest.last()).copied() {
        let inner = r.width.saturating_sub(2) as usize;
        let events = app.radio_events();
        let newest = app.radio_clock().unwrap_or(0);
        let lines: Vec<Line<'static>> = if events.is_empty() {
            vec![Line::from(Span::styled(
                " no radio event in this session",
                dim,
            ))]
        } else {
            events
                .iter()
                .rev()
                .take(r.height.saturating_sub(2) as usize)
                .map(|e| {
                    Line::from(truncate(
                        &format!(
                            " {:>9} ago  {} {}",
                            age_text(newest, e.at_ms),
                            e.glyph(),
                            e.describe()
                        ),
                        inner,
                    ))
                })
                .collect()
        };
        f.render_widget(
            Paragraph::new(lines).block(panel("RADIO EVENTS · newest first".into(), t)),
            r,
        );
    }
}

/// Append one glyph to a row, extending the last span when the style is the
/// same, so a row costs one allocation per colour run and not one per cell.
fn push_run(spans: &mut Vec<Span<'static>>, glyph: char, style: Style) {
    if let Some(last) = spans.last_mut() {
        if last.style == style {
            last.content.to_mut().push(glyph);
            return;
        }
    }
    spans.push(Span::styled(glyph.to_string(), style));
}

/// Heights of a block, from one eighth to a full cell.
const EIGHTHS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
/// The same levels in single-width glyphs, for the `ascii` graph style.
const ASCII_EIGHTHS: [char; 8] = ['.', '.', ':', ':', '=', '=', '#', '#'];

// -------------------------------------------------------------------- gauges

pub fn gauges(f: &mut Frame, area: Rect, app: &App) {
    let Some(s) = &app.snap else {
        f.render_widget(Paragraph::new("waiting for the first sample…"), area);
        return;
    };
    if area.height < 12 || area.width < 40 {
        f.render_widget(
            Paragraph::new(size_notice("gauges", area.width as usize)),
            area,
        );
        return;
    }
    let wide = area.width >= 90;
    let top_h = if wide { 9 } else { 7 };
    let guard = guard_line(app);
    // The NSA rows when the screen can spare them, else the single leg.
    let phy_h = [
        phy_height(s.signal.nr.as_ref(), area.width.saturating_sub(2)),
        PHY_H,
    ]
    .into_iter()
    .find(|&h| phy_fits(area.height, top_h, guard.is_some(), h));
    let show_phy = phy_h.is_some();
    let mut rows = vec![Constraint::Length(top_h)];
    if let Some(h) = phy_h {
        rows.push(Constraint::Length(h));
        rows.push(Constraint::Length(1));
    } else {
        rows.push(Constraint::Length(2));
    }
    if guard.is_some() {
        rows.push(Constraint::Length(1));
    }
    rows.push(Constraint::Min(5));
    let chunks = Layout::vertical(rows).split(area);
    let top = chunks[0];
    let strip_at = if show_phy { 2 } else { 1 };
    let strip = chunks[strip_at];
    let graphs_at = strip_at + 1 + usize::from(guard.is_some());
    let split = if wide { 64 } else { 58 };
    let [sig_area, spd_area] = Layout::horizontal([
        Constraint::Percentage(split),
        Constraint::Percentage(100 - split),
    ])
    .areas(top);

    signal_panel(f, sig_area, app, s, wide);
    speed_panel(f, spd_area, app, wide);
    if show_phy {
        link_phy(f, chunks[1], app, s);
    }
    network_strip(f, strip, app, s);
    if let Some((text, style)) = guard {
        let line = truncate(&text, area.width as usize);
        f.render_widget(
            Paragraph::new(Line::from(Span::styled(line, style))),
            chunks[graphs_at - 1],
        );
    }
    graphs_panel(f, chunks[graphs_at], app, wide);
}

/// The guard's one line, and only when it has something to say: an alert, or a
/// cold start that is still collecting the baseline. Nothing renders on a
/// preview, because a preview reads no signal log.
fn guard_line(app: &App) -> Option<(String, Style)> {
    let t = &app.theme;
    let c = &app.guard.cell;
    if c.alert {
        return Some((
            format!(
                "aim drift: best SINR {:.1} dB, {:.1} dB under the {:.1} dB baseline of {} day(s) · earfcn {} pci {}",
                c.today_best_db.unwrap_or(0.0),
                c.drift_db.unwrap_or(0.0),
                c.baseline_db.unwrap_or(0.0),
                c.days,
                c.earfcn_dl.unwrap_or(0),
                c.pci.unwrap_or(0)
            ),
            Style::default().fg(t.warn),
        ));
    }
    if app.guard.collecting && c.days < crate::advisor::GUARD_BASELINE_DAYS {
        return Some((
            format!(
                "aim guard: collecting baseline, day {} of {}",
                c.days + 1,
                crate::advisor::GUARD_BASELINE_DAYS
            ),
            Style::default().fg(t.dim),
        ));
    }
    None
}

/// Rows of the LINK · PHY panel with one leg: its borders, the heading and the
/// taller column's rows.
const PHY_H: u16 = 6;

/// Rows of the LINK · PHY panel with both NSA legs: its borders, the headings
/// and one row per metric.
const PHY_H_NSA: u16 = 8;

// The LINK · PHY domains cite 3GPP tables from the author's and the plan
// review's reading; no spec text is on this host, so the table numbers are
// unverified here.

/// Top MCS index the bar spans. LTE: TS 36.213 Table 7.1.7.1-1 (DL) and Table
/// 8.6.1-1 (UL, where 29..31 are redundancy versions, not a higher modulation).
/// NR: TS 38.214 Tables 5.1.3.1-1 and 5.1.3.1-3 top at 28, Table 5.1.3.1-2 at 27.
const MCS_TOP: f32 = 28.0;

/// Top CQI index: TS 36.213 Table 7.2.3-1 and TS 38.214 Table 5.2.2.1-2.
const CQI_TOP: f32 = 15.0;

/// UE transmit power domain in dBm. The top is power class 3 (TS 36.101 6.2.2
/// and TS 38.101-1 6.2.1); the floor is the minimum output power of TS 36.101
/// 6.3.2 and TS 38.101-1 6.3.1.
const UE_TX: (f32, f32) = (-40.0, 23.0);

/// Widest PHY bar: past this a wider terminal only stretches the same reading.
const PHY_BAR_MAX: usize = 24;

/// Narrowest PHY bar: below this a bar no longer shows where the value sits.
const PHY_BAR_MIN: usize = 4;

/// The PHY panel only takes rows the graphs can spare, and the strip loses its
/// spacer row while it shows. `phy_panel_yields_to_the_graphs` holds the
/// boundary.
fn phy_fits(body_h: u16, top_h: u16, guard: bool, phy_h: u16) -> bool {
    body_h >= top_h + phy_h + 1 + u16::from(guard) + 11
}

/// A bar over a spec domain, as its filled and empty parts. None outside the
/// domain: a clamped full bar would claim a reading the table does not have.
/// The lower half block and the bottom eighth leave the top of every cell
/// empty, so stacked rows read as separate bars instead of one block.
fn phy_bar(value: f32, lo: f32, hi: f32, cells: usize) -> Option<(String, String)> {
    if !(lo..=hi).contains(&value) || hi <= lo {
        return None;
    }
    let filled = (((value - lo) / (hi - lo)) * cells as f32).round() as usize;
    let filled = filled.min(cells);
    Some(("▄".repeat(filled), "▁".repeat(cells - filled)))
}

/// What a PHY bar measures, which sets its colour: an index (MCS, CQI) or a
/// transmit power. The label names the metric, so the colour only groups.
#[derive(Clone, Copy)]
enum PhyKind {
    Index,
    Power,
}

/// One PHY metric: label, printed value and, when it has a spec domain, the
/// bar over `(value, lo, hi)`.
struct PhyRow {
    label: &'static str,
    value: String,
    bar: Option<(f32, f32, f32)>,
    phy_kind: PhyKind,
}

/// Bar cells for a PHY column `col_w` wide: what is left after the label and
/// value columns `phy_column` pads, a space before the bar and one free cell
/// after it. No bar grows past `PHY_BAR_MAX`, and 0 means no bars once one
/// would be narrower than `PHY_BAR_MIN`.
fn phy_bar_width(col_w: usize) -> usize {
    let cells = col_w.saturating_sub(19).min(PHY_BAR_MAX);
    if cells < PHY_BAR_MIN {
        0
    } else {
        cells
    }
}

/// One column of the PHY grid: the heading, then one row per metric with the
/// label, the value and the bar in fixed columns, so every bar of the panel
/// starts and ends at the same cells.
fn phy_column(
    heading: String,
    rows: &[PhyRow],
    width: usize,
    bar_w: usize,
    t: &Theme,
) -> Vec<Line<'static>> {
    let mut lines = vec![Line::from(Span::styled(
        truncate(&heading, width),
        Style::default().fg(t.accent).add_modifier(Modifier::BOLD),
    ))];
    for row in rows {
        let mut spans = vec![
            Span::styled(pad(row.label, 7), Style::default().fg(t.dim)),
            Span::styled(pad(&row.value, 10), Style::default().fg(t.fg)),
        ];
        let bar = row
            .bar
            .filter(|_| bar_w > 0)
            .and_then(|(v, lo, hi)| phy_bar(v, lo, hi, bar_w));
        if let Some((on, off)) = bar {
            let colour = match row.phy_kind {
                PhyKind::Index => t.accent,
                PhyKind::Power => t.value,
            };
            spans.push(Span::raw(" "));
            spans.push(Span::styled(on, Style::default().fg(colour)));
            spans.push(Span::styled(off, Style::default().fg(t.dim)));
        }
        lines.push(Line::from(spans));
    }
    lines
}

fn dbm_row(label: &'static str, v: Option<f32>) -> PhyRow {
    PhyRow {
        label,
        value: v
            .map(|v| format!("{v:.0} dBm"))
            .unwrap_or_else(|| "-".into()),
        bar: v.map(|v| (v, UE_TX.0, UE_TX.1)),
        phy_kind: PhyKind::Power,
    }
}

fn index_row(label: &'static str, value: String, v: Option<u8>, top: f32) -> PhyRow {
    PhyRow {
        label,
        value,
        bar: v.map(|v| (f32::from(v), 0.0, top)),
        phy_kind: PhyKind::Index,
    }
}

fn index_text(v: Option<u8>) -> String {
    v.map(|v| v.to_string()).unwrap_or_else(|| "-".into())
}

/// The LTE leg's metrics, in the order the NSA column prints them: MCS DL,
/// MCS UL, CQI, PUSCH, PUCCH.
fn lte_phy_rows(sig: &crate::model::Signal) -> Vec<PhyRow> {
    let dl = match (sig.dl_mcs, sig.dl_mcs_secondary) {
        (Some(p), Some(s)) => format!("{p}/{s}"),
        (p, _) => index_text(p),
    };
    vec![
        index_row("MCS DL", dl, sig.dl_mcs, MCS_TOP),
        index_row("MCS UL", index_text(sig.ul_mcs), sig.ul_mcs, MCS_TOP),
        index_row("CQI", cqi_label(sig.cqi), sig.cqi, CQI_TOP),
        dbm_row("PUSCH", sig.pusch_dbm),
        dbm_row("PUCCH", sig.pucch_dbm),
    ]
}

/// The NR leg's metrics: MCS DL, MCS UL, CQI, TX and BLER, which has no spec
/// domain and so no bar.
fn nr_phy_rows(nr: &crate::model::Nr) -> Vec<PhyRow> {
    vec![
        index_row("MCS DL", index_text(nr.dl_mcs), nr.dl_mcs, MCS_TOP),
        index_row("MCS UL", index_text(nr.ul_mcs), nr.ul_mcs, MCS_TOP),
        index_row("CQI", cqi_label(nr.cqi), nr.cqi, CQI_TOP),
        dbm_row("TX", nr.txpower_dbm),
        PhyRow {
            label: "BLER",
            value: nr
                .bler_pct
                .map(|b| format!("{b:.1}%"))
                .unwrap_or_else(|| "-".into()),
            bar: None,
            phy_kind: PhyKind::Index,
        },
    ]
}

/// Rows the LINK · PHY panel wants for this snapshot at panel inner width
/// `inner_w`: the NSA height when the NR leg has a PHY value to show and both
/// legs fit side by side, the single-leg height otherwise. Bandwidth or rank
/// alone stays on the SIGNAL panel's list and draws no column of dashes.
fn phy_height(nr: Option<&crate::model::Nr>, inner_w: u16) -> u16 {
    let has_phy = nr.is_some_and(|n| {
        n.dl_mcs.is_some()
            || n.ul_mcs.is_some()
            || n.cqi.is_some()
            || n.txpower_dbm.is_some()
            || n.bler_pct.is_some()
    });
    if has_phy && inner_w >= 77 {
        PHY_H_NSA
    } else {
        PHY_H
    }
}

/// LINK · PHY: bandwidth, MCS, CQI and transmit power per leg. The bars show
/// where a value sits in its spec domain; they carry no verdict. One leg
/// splits into a DL and an UL column; NSA gives each leg a column and each
/// metric a row, and falls back to the LTE leg when the area is short.
fn link_phy(f: &mut Frame, area: Rect, app: &App, s: &Snapshot) {
    let t = &app.theme;
    let block = panel("LINK · PHY".to_string(), t);
    let inner = block.inner(area);
    f.render_widget(block, area);
    let sig = &s.signal;
    let bw = |v: Option<&str>| v.map(bw_text).unwrap_or_else(|| "-".into());
    let band = sig.band.as_deref().unwrap_or("-");
    let (left, right) = legs_halves(inner);
    let bar_w = phy_bar_width(left.width as usize);
    let nsa = sig.nr.as_ref().filter(|nr| {
        phy_height(Some(nr), inner.width) == PHY_H_NSA && inner.height >= PHY_H_NSA - 2
    });
    let (lhs, rhs) = if let Some(nr) = nsa {
        let lte = phy_column(
            format!(
                "LTE · {band} · DL {} · UL {}",
                bw(sig.dl_bw.as_deref()),
                bw(sig.ul_bw.as_deref())
            ),
            &lte_phy_rows(sig),
            left.width as usize,
            bar_w,
            t,
        );
        let mut heading = format!(
            "NR · {} · DL {} · UL {}",
            nr.band.as_deref().unwrap_or("-"),
            bw(nr.dl_bw.as_deref()),
            bw(nr.ul_bw.as_deref())
        );
        if let Some(r) = nr.rank {
            heading.push_str(&format!(" · rank {r}"));
        }
        let nr_col = phy_column(heading, &nr_phy_rows(nr), right.width as usize, bar_w, t);
        (lte, nr_col)
    } else {
        let mut rows = lte_phy_rows(sig).into_iter();
        let (mcs_dl, mcs_ul, cqi) = (rows.next(), rows.next(), rows.next());
        let dl_rows: Vec<PhyRow> = [mcs_dl, cqi].into_iter().flatten().collect();
        let ul_rows: Vec<PhyRow> = [mcs_ul].into_iter().flatten().chain(rows).collect();
        (
            phy_column(
                format!("LTE · {band} · DL {}", bw(sig.dl_bw.as_deref())),
                &dl_rows,
                left.width as usize,
                bar_w,
                t,
            ),
            phy_column(
                format!("UL {}", bw(sig.ul_bw.as_deref())),
                &ul_rows,
                right.width as usize,
                bar_w,
                t,
            ),
        )
    };
    f.render_widget(Paragraph::new(lhs), left);
    f.render_widget(Paragraph::new(rhs), right);
}

/// One signal metric: value, physical domain and its two 3GPP thresholds.
struct Metric {
    label: &'static str,
    value: Option<f32>,
    min: f32,
    max: f32,
    poor_until: f32,
    fair_until: f32,
    unit: &'static str,
}

fn signal_panel(f: &mut Frame, area: Rect, app: &App, s: &crate::model::Snapshot, wide: bool) {
    let t = &app.theme;
    let kind = crate::app::resolve_signal_panel(Some(s));
    let title = match kind {
        crate::app::SignalPanel::LteGauges => "SIGNAL · 4G",
        crate::app::SignalPanel::NrGauges => "SIGNAL · 5G NR",
        crate::app::SignalPanel::NrBars => "SIGNAL · 5G NR (bars)",
    };
    let block = panel(title.to_string(), t);
    let inner = block.inner(area);
    f.render_widget(block, area);

    if kind != crate::app::SignalPanel::LteGauges && legs_fit(inner.width, inner.height, wide) {
        two_legs(f, inner, app, s, kind);
        return;
    }

    if kind == crate::app::SignalPanel::NrBars {
        let bars = s.connection.nr_bars.min(5) as usize;
        let mut lines = vec![Line::from(vec![
            Span::styled("NR bars ", Style::default().fg(t.dim)),
            Span::styled(
                "█".repeat(bars) + &"░".repeat(5 - bars),
                Style::default().fg(if bars >= 3 { t.ok } else { t.warn }),
            ),
            Span::styled(
                format!(
                    "  {bars}/5 · ENDC {}",
                    if s.connection.endc { "on" } else { "off" }
                ),
                Style::default().fg(t.fg),
            ),
        ])];
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            "NR leg unverified: the firmware sends the nr fields empty here",
            Style::default().fg(t.warn),
        )));
        // Fields this firmware did send are shown, not dropped: an empty RSRP
        // does not make N-ARFCN or the bandwidth a lie. The lead-in rides on
        // the first line to keep the panel short in a compact layout.
        if let Some(nr) = s.signal.nr.as_ref() {
            for l in nr_aux_lines_head(nr, inner.width.saturating_sub(3) as usize, "still reports")
            {
                lines.push(Line::from(Span::styled(l, Style::default().fg(t.dim))));
            }
        }
        // The upgrade hint is the least important line: compact layouts drop it.
        if wide {
            lines.push(Line::from(Span::styled(
                "full gauges appear once nrrsrp, nrrsrq or nrsinr carry a value",
                Style::default().fg(t.dim),
            )));
        }
        f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
        return;
    }

    let nr = s.signal.nr.clone().unwrap_or_default();
    let fiveg = kind == crate::app::SignalPanel::NrGauges;
    let rows = if fiveg {
        nr_metrics(&nr)
    } else {
        lte_metrics(s)
    };
    let mut lines = gauge_rows(&rows, inner.width as usize, t);

    lines.push(Line::from(""));
    lines.push(facts_line(s, fiveg.then_some(&nr), t));
    // Secondary NR facts on their own line: they do not fit the primary one
    // and, on this firmware, they are often all that arrives.
    if fiveg {
        for l in nr_aux_lines(&nr, inner.width as usize) {
            lines.push(Line::from(Span::styled(l, Style::default().fg(t.dim))));
        }
    }

    if wide && inner.height as usize > lines.len() + 1 {
        lines.push(Line::from(""));
        lines.push(Line::from(vec![
            Span::styled(" quality ", Style::default().fg(t.dim)),
            Span::styled(
                "▮".repeat(s.connection.nr_bars.min(5) as usize)
                    + &"▯".repeat(5 - s.connection.nr_bars.min(5) as usize),
                Style::default().fg(if s.connection.nr_bars >= 3 {
                    t.ok
                } else {
                    t.warn
                }),
            ),
            Span::styled(
                format!(
                    "  {} bars · ENDC {} · the ruler zones are the 3GPP thresholds",
                    s.connection.nr_bars,
                    if s.connection.endc { "on" } else { "off" }
                ),
                Style::default().fg(t.dim),
            ),
        ]));
    }
    f.render_widget(Paragraph::new(lines), inner);
}

/// The NR leg's gauges.
fn nr_metrics(nr: &crate::model::Nr) -> Vec<Metric> {
    vec![
        Metric {
            label: "RSRP",
            value: nr.rsrp_dbm,
            min: RSRP_RANGE.0,
            max: RSRP_RANGE.1,
            poor_until: -100.0,
            fair_until: -80.0,
            unit: "dBm",
        },
        Metric {
            label: "RSRQ",
            value: nr.rsrq_db,
            min: RSRQ_RANGE.0,
            max: RSRQ_RANGE.1,
            poor_until: -15.0,
            fair_until: -10.0,
            unit: "dB",
        },
        Metric {
            label: "SINR",
            value: nr.sinr_db,
            min: SINR_RANGE.0,
            max: SINR_RANGE.1,
            poor_until: 10.0,
            fair_until: 20.0,
            unit: "dB",
        },
    ]
}

/// The LTE leg's gauges.
fn lte_metrics(s: &crate::model::Snapshot) -> Vec<Metric> {
    vec![
        Metric {
            label: "RSRP",
            value: s.signal.rsrp_dbm,
            min: RSRP_RANGE.0,
            max: RSRP_RANGE.1,
            poor_until: -100.0,
            fair_until: -80.0,
            unit: "dBm",
        },
        Metric {
            label: "RSRQ",
            value: s.signal.rsrq_db,
            min: RSRQ_RANGE.0,
            max: RSRQ_RANGE.1,
            poor_until: -15.0,
            fair_until: -10.0,
            unit: "dB",
        },
        Metric {
            label: "SINR",
            value: s.signal.sinr_db,
            min: SINR_RANGE.0,
            max: SINR_RANGE.1,
            poor_until: 10.0,
            fair_until: 20.0,
            unit: "dB",
        },
        Metric {
            label: "RSSI",
            value: s.signal.rssi_dbm,
            min: -113.0,
            max: -51.0,
            poor_until: -95.0,
            fair_until: -75.0,
            unit: "dBm",
        },
    ]
}

/// One gauge per metric in `width` cells: label, value, quality word, ruler.
/// The no-reading text shortens when the full one would overrun the leg.
fn gauge_rows(rows: &[Metric], width: usize, t: &Theme) -> Vec<Line<'static>> {
    let label_w = 6usize;
    let val_w = 11usize;
    let qual_w = 6usize;
    let ruler_w = width.saturating_sub(label_w + val_w + qual_w + 3).max(8);
    let no_reading = if width_of("no reading from this firmware") <= width.saturating_sub(23) {
        "no reading from this firmware"
    } else {
        "no reading"
    };
    let mut lines: Vec<Line> = Vec::new();
    for m in rows.iter() {
        let colour = match m.label {
            "RSRP" => m.value.map(|v| t.rsrp_color(v)).unwrap_or(t.dim),
            "RSRQ" => m.value.map(|v| t.rsrq_color(v)).unwrap_or(t.dim),
            "SINR" => m.value.map(|v| t.sinr_color(v)).unwrap_or(t.dim),
            "RSSI" => m.value.map(|v| t.rssi_color(v)).unwrap_or(t.dim),
            _ => m.value.map(|v| t.rsrp_color(v)).unwrap_or(t.dim),
        };
        let qual = quality_label(m.label, m.value);
        let mut spans = vec![
            Span::styled(pad(m.label, label_w), Style::default().fg(t.dim)),
            Span::styled(
                pad(
                    &m.value
                        .map(|v| format!("{v:.0} {}", m.unit))
                        .unwrap_or_else(|| "-".to_string()),
                    val_w,
                ),
                Style::default().fg(colour).add_modifier(Modifier::BOLD),
            ),
            Span::styled(pad(qual, qual_w), Style::default().fg(colour)),
        ];
        if let Some(v) = m.value {
            let spec = crate::ui::widgets::RulerSpec {
                min: m.min as f64,
                max: m.max as f64,
                poor_until: m.poor_until as f64,
                fair_until: m.fair_until as f64,
                width: ruler_w,
            };
            spans.extend(crate::ui::widgets::ruler(v as f64, &spec, t.ok, t.warn, t.danger).spans);
        } else {
            spans.push(Span::styled(
                no_reading.to_string(),
                Style::default().fg(t.dim),
            ));
        }
        lines.push(Line::from(spans));
    }
    lines
}

/// The facts line under the gauges: the NR leg's when `nr` is given.
fn facts_line(
    s: &crate::model::Snapshot,
    fiveg: Option<&crate::model::Nr>,
    t: &Theme,
) -> Line<'static> {
    let mut facts = vec![Span::styled(
        format!(" {}", s.plmn.name),
        Style::default().fg(t.accent).add_modifier(Modifier::BOLD),
    )];
    let detail = if let Some(nr) = fiveg {
        format!(
            " · {} · N-band {} · {} MHz · DL MCS {} · PCI {}",
            s.connection.net_type,
            nr.band.clone().unwrap_or_else(|| "-".into()),
            nr.dl_mhz
                .map(|v| v.to_string())
                .unwrap_or_else(|| "-".into()),
            nr.dl_mcs
                .map(|v| v.to_string())
                .unwrap_or_else(|| "-".into()),
            s.signal
                .pci
                .map(|p| p.to_string())
                .unwrap_or_else(|| "-".into()),
        )
    } else {
        format!(
            " · {} · {} · {} MHz · {} · PCI {} · CQI {}",
            s.connection.net_type,
            s.signal.band.clone().unwrap_or_else(|| "-".into()),
            s.signal
                .dl_mhz
                .map(|v| v.to_string())
                .unwrap_or_else(|| "-".into()),
            s.signal.tm.clone().unwrap_or_else(|| "-".into()),
            s.signal
                .pci
                .map(|p| p.to_string())
                .unwrap_or_else(|| "-".into()),
            cqi_label(s.signal.cqi),
        )
    };
    facts.push(Span::styled(detail, Style::default().fg(t.dim)));
    Line::from(facts)
}

/// Both NSA legs fit side by side: the wide layout, room for two full gauge
/// legs and a gap, and rows for the gauges, the bars note and the facts line.
/// `nsa_gauges_show_both_legs_side_by_side` holds the width boundary.
fn legs_fit(inner_w: u16, inner_h: u16, wide: bool) -> bool {
    wide && inner_w >= 69 && inner_h >= 7
}

/// Even halves of `inner` at its full height, with one blank column between
/// them; the left half takes the odd column out.
fn legs_halves(inner: Rect) -> (Rect, Rect) {
    let left_w = inner.width.saturating_sub(1) / 2;
    let left = Rect {
        width: left_w,
        ..inner
    };
    let right = Rect {
        x: inner.x + left_w + 1,
        width: inner.width.saturating_sub(left_w + 1),
        ..inner
    };
    (left, right)
}

/// The LTE anchor and the NR leg. With NR gauges, or NR fields to list beside
/// the bars, the legs take even halves. With the bars alone the right half
/// would carry one line, so the LTE gauges take the whole width and the bars
/// sit on the LTE heading row. Then one line for the bars note and one for the
/// LTE facts.
fn two_legs(
    f: &mut Frame,
    inner: Rect,
    app: &App,
    s: &crate::model::Snapshot,
    kind: crate::app::SignalPanel,
) {
    let t = &app.theme;
    let (half_l, half_r) = legs_halves(inner);
    let heading = |leg: &str, band: Option<&str>, mhz: Option<u32>| {
        Line::from(vec![
            Span::styled(
                leg.to_string(),
                Style::default().fg(t.accent).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!(
                    " · {} · {} MHz",
                    band.unwrap_or("-"),
                    mhz.map(|v| v.to_string()).unwrap_or_else(|| "-".into())
                ),
                Style::default().fg(t.dim),
            ),
        ])
    };

    let nr = s.signal.nr.clone().unwrap_or_default();
    let mut rhs = Vec::new();
    let mut note = Line::from("");
    let mut bars_line: Option<Line> = None;
    if kind == crate::app::SignalPanel::NrGauges {
        rhs.push(heading("NR", nr.band.as_deref(), nr.dl_mhz));
        rhs.extend(gauge_rows(&nr_metrics(&nr), half_r.width as usize, t));
    } else {
        let bars = s.connection.nr_bars.min(5) as usize;
        bars_line = Some(Line::from(vec![
            Span::styled("NR bars ", Style::default().fg(t.dim)),
            Span::styled(
                "█".repeat(bars) + &"░".repeat(5 - bars),
                Style::default().fg(if bars >= 3 { t.ok } else { t.warn }),
            ),
            Span::styled(
                format!(
                    "  {bars}/5 · ENDC {}",
                    if s.connection.endc { "on" } else { "off" }
                ),
                Style::default().fg(t.fg),
            ),
        ]));
        if let Some(nr) = s.signal.nr.as_ref() {
            let right_w = half_r.width as usize;
            let mut aux = nr_aux_lines_head(nr, right_w, "still reports");
            if aux.len() > 4 {
                aux.truncate(4);
                let last = &mut aux[3];
                *last = if width_of(last) < right_w {
                    format!("{last}…")
                } else {
                    truncate(last, right_w)
                };
            }
            for l in aux {
                rhs.push(Line::from(Span::styled(l, Style::default().fg(t.dim))));
            }
        }
        note = Line::from(Span::styled(
            "NR leg unverified: the firmware sends the nr fields empty here",
            Style::default().fg(t.warn),
        ));
    }

    let mut lte_head = heading("LTE", s.signal.band.as_deref(), s.signal.dl_mhz);
    // Bars on the heading end where the gauge rows end, short of the width by
    // the margin taken here.
    let gap = bars_line.as_ref().map(|b| {
        (inner.width as usize)
            .saturating_sub(3)
            .saturating_sub(lte_head.width() + b.width())
    });
    let (left, right) = match (bars_line, gap) {
        (Some(bars), Some(gap)) if rhs.is_empty() && gap >= 2 => {
            lte_head.spans.push(Span::raw(" ".repeat(gap)));
            lte_head.spans.extend(bars.spans);
            (inner, None)
        }
        (bars, _) => {
            if let Some(bars) = bars {
                rhs.insert(0, bars);
            }
            (half_l, Some(half_r))
        }
    };
    let mut lte = vec![lte_head];
    lte.extend(gauge_rows(&lte_metrics(s), left.width as usize, t));
    f.render_widget(Paragraph::new(lte), Rect { height: 5, ..left });
    if let Some(right) = right {
        f.render_widget(Paragraph::new(rhs), Rect { height: 5, ..right });
    }

    let foot = Rect {
        y: inner.y + 5,
        height: 2,
        ..inner
    };
    f.render_widget(Paragraph::new(vec![note, facts_line(s, None, t)]), foot);
}

/// CQI as the panels print it. Six or below carries the word `weak`: the LTE
/// table spends those indices on QPSK and low-order 16QAM, which is what a link
/// that cannot hold a wide modulation reports. Seven and above print the number
/// alone, so the word means something when it appears.
pub(crate) fn cqi_label(cqi: Option<u8>) -> String {
    match cqi {
        Some(v) if v <= 6 => format!("{v} weak"),
        Some(v) => v.to_string(),
        None => "-".into(),
    }
}

/// Bandwidth as the Signal tab prints it: the firmware's `20MHz` gains the
/// space every other unit on the tab carries. Any other spelling is printed
/// as sent.
pub(crate) fn bw_text(raw: &str) -> String {
    match raw.strip_suffix("MHz") {
        Some(n) if n.ends_with(|c: char| c.is_ascii_digit()) => format!("{n} MHz"),
        _ => raw.to_string(),
    }
}

/// The NR fields that are not main gauge metrics, as separate parts.
fn nr_aux_parts(nr: &crate::model::Nr) -> Vec<String> {
    let mut parts: Vec<String> = Vec::new();
    if let Some(a) = nr.earfcn.as_deref() {
        parts.push(format!("ARFCN {a}"));
    }
    if let Some(bw) = nr.dl_bw.as_deref() {
        parts.push(format!("DL {}", bw_text(bw)));
    }
    if let Some(bw) = nr.ul_bw.as_deref() {
        parts.push(format!("UL {}", bw_text(bw)));
    }
    if let Some(r) = nr.rank {
        parts.push(format!("rank {r}"));
    }
    if let Some(b) = nr.bler_pct {
        parts.push(format!("BLER {b:.1}%"));
    }
    if let Some(c) = nr.cqi {
        parts.push(format!("CQI {}", cqi_label(Some(c))));
    }
    if let Some(tx) = nr.txpower_dbm {
        parts.push(format!("TX {tx:.0} dBm"));
    }
    parts
}

/// Packs the parts into lines that fit `width` columns, so nothing is clipped
/// by a non-wrapping paragraph. Empty when the firmware sent none of them.
pub(crate) fn nr_aux_lines(nr: &crate::model::Nr, width: usize) -> Vec<String> {
    nr_aux_lines_head(nr, width, "")
}

/// Same, with a lead-in word kept on the first line when it fits.
pub(crate) fn nr_aux_lines_head(nr: &crate::model::Nr, width: usize, head: &str) -> Vec<String> {
    let width = width.max(12);
    let parts = nr_aux_parts(nr);
    // A lead-in word with nothing after it is noise: return empty so callers
    // draw no line at all.
    if parts.is_empty() {
        return Vec::new();
    }
    let mut out: Vec<String> = Vec::new();
    let mut cur = head.to_string();
    let mut fresh_head = !head.is_empty();
    for part in parts {
        let candidate = if cur.is_empty() {
            part.clone()
        } else if fresh_head {
            fresh_head = false;
            format!("{cur} {part}")
        } else {
            format!("{cur} · {part}")
        };
        if !cur.is_empty() && candidate.chars().count() > width {
            out.push(std::mem::take(&mut cur));
            cur = part;
            fresh_head = false;
        } else {
            cur = candidate;
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

pub(crate) fn quality_label(metric: &str, value: Option<f32>) -> &'static str {
    let Some(v) = value else { return "n/a" };
    match metric {
        "RSRP" => {
            if v >= -80.0 {
                "good"
            } else if v >= crate::advisor::RSRP_FAIR_DBM {
                "fair"
            } else {
                "poor"
            }
        }
        "RSRQ" => {
            if v >= -10.0 {
                "good"
            } else if v >= -15.0 {
                "fair"
            } else {
                "poor"
            }
        }
        "SINR" => {
            if v >= 20.0 {
                "good"
            } else if v >= crate::advisor::SINR_FAIR_DB {
                "fair"
            } else {
                "poor"
            }
        }
        "RSSI" => {
            if v >= -75.0 {
                "good"
            } else if v >= -95.0 {
                "fair"
            } else {
                "poor"
            }
        }
        _ => "",
    }
}

fn speed_panel(f: &mut Frame, area: Rect, app: &App, wide: bool) {
    let t = &app.theme;
    let Some(s) = &app.snap else { return };
    let mut title = match app.history_dl.len().max(app.history_ul.len()) {
        0 => "SPEED · waiting".to_string(),
        1 => "SPEED · 1 sample, collecting".to_string(),
        n => format!(
            "SPEED · last {}s",
            ((n as u64).saturating_mul(app.refresh_ms.max(1)) / 1000).max(1)
        ),
    };
    // A narrow panel clips the long title mid-word; the readings below already
    // say what the panel is.
    if area.width < 34 {
        title = "SPEED".to_string();
    }
    let block = panel(title, t);
    let inner = block.inner(area);
    f.render_widget(block, area);

    let samples = app.history_dl.len().max(app.history_ul.len());
    if samples == 0 {
        f.render_widget(
            Paragraph::new(Line::from(Span::styled(
                "waiting for the first sample",
                Style::default().fg(t.dim),
            ))),
            inner,
        );
        return;
    }

    // A mirrored plot needs four rows. Anything shorter keeps the two readings
    // and says why there is no trend. One sample is a reading, not a trend: a
    // single braille column on the right edge reads as a broken plot, so the
    // compact lines carry it until there are two.
    if !wide || samples < 2 || inner.height < 5 || inner.width < 24 {
        f.render_widget(
            Paragraph::new(vec![
                Line::from(vec![
                    Span::styled("↓ ", Style::default().fg(t.ok)),
                    Span::styled(
                        bps(s.traffic.dl_rate_bytes as f64),
                        Style::default().fg(t.ok).add_modifier(Modifier::BOLD),
                    ),
                    Span::raw("   "),
                    Span::styled("↑ ", Style::default().fg(t.accent)),
                    Span::styled(
                        bps(s.traffic.ul_rate_bytes as f64),
                        Style::default().fg(t.accent).add_modifier(Modifier::BOLD),
                    ),
                ]),
                Line::from(Span::styled(
                    format!(
                        "session {} ↓ · {} ↑",
                        bytes(s.traffic.session_dl_bytes),
                        bytes(s.traffic.session_ul_bytes)
                    ),
                    Style::default().fg(t.dim),
                )),
            ]),
            inner,
        );
        return;
    }

    mirrored_body(f, inner, app);
}

fn network_strip(f: &mut Frame, area: Rect, app: &App, s: &crate::model::Snapshot) {
    let t = &app.theme;
    let line = Line::from(vec![
        Span::styled(
            format!(" {} ", s.plmn.name),
            Style::default().fg(t.accent).add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!(
                "{} · {} · ENDC {} · {} · {} MHz · PCI {} · {} · {} clients",
                s.plmn.numeric,
                s.connection.net_type,
                if s.connection.endc { "on" } else { "off" },
                s.signal.band.clone().unwrap_or_else(|| "-".into()),
                s.signal
                    .dl_mhz
                    .map(|v| v.to_string())
                    .unwrap_or_else(|| "-".into()),
                s.signal
                    .pci
                    .map(|p| p.to_string())
                    .unwrap_or_else(|| "-".into()),
                s.signal.tm.clone().unwrap_or_else(|| "-".into()),
                s.clients.len()
            ),
            Style::default().fg(t.fg),
        ),
    ]);
    f.render_widget(Paragraph::new(line), area);
}

fn graphs_panel(f: &mut Frame, area: Rect, app: &App, wide: bool) {
    let t = &app.theme;
    let window = plot_window(app);
    let now = app.radio_clock();
    let cadence = app.radio_cadence_ms();
    // The seconds of radio history the window actually holds, so the title
    // never claims more than the traces draw: from the oldest reading still
    // inside the window, and 0 when the window holds none.
    let held = now
        .and_then(|now| {
            app.net
                .radio
                .samples()
                .find(|s| s.at_ms <= now && now - s.at_ms < window * 1000)
                .map(|oldest| ((now - oldest.at_ms).saturating_add(cadence) / 1000).min(window))
        })
        .unwrap_or(0);
    let block = panel(format!("SIGNAL GRAPHS · last {held}s"), t);
    let inner = block.inner(area);
    f.render_widget(block, area);
    // The panel owns its rectangle: blank it before drawing, so a glyph left by
    // an earlier frame, a resize or another tab cannot survive as a stray
    // character beside a label. Nothing else paints a background here, so a
    // reset is invisible.
    f.render_widget(Clear, inner);

    // Fixed physical domains: the same reading always sits at the same height,
    // and one sample is still visible (auto-scaling hid both facts).
    // The traces read the timed radio ring, so a missed read is a gap of its
    // own length and not a neighbour of the read after it.
    let timed = |pick: fn(&crate::network::radio::RadioSample) -> Option<f32>| -> Vec<(u64, f64)> {
        app.net
            .radio
            .samples()
            .filter_map(|s| pick(s).map(|v| (s.at_ms, f64::from(v))))
            .collect()
    };
    let series = [
        (
            "RSRP",
            timed(|s| s.rsrp_dbm),
            t.rsrp_color(-90.0),
            f64::from(RSRP_RANGE.0),
            f64::from(RSRP_RANGE.1),
        ),
        (
            "RSRQ",
            timed(|s| s.rsrq_db),
            t.rsrq_color(-9.0),
            f64::from(RSRQ_RANGE.0),
            f64::from(RSRQ_RANGE.1),
        ),
        (
            "SINR",
            timed(|s| s.sinr_db),
            t.sinr_color(12.0),
            f64::from(SINR_RANGE.0),
            f64::from(SINR_RANGE.1),
        ),
    ];

    // Every series gets the rows that are actually left. When there is not even
    // one row per series, print the labels without traces instead of clamping
    // to 1 and letting the last series fall off the panel.
    let avail = (inner.height as usize).saturating_sub(3);
    let rows = (avail / 3).min(4);
    // The traces own their rows: the label, value and domain sit on the line
    // above, so there is no gutter to reserve and the trace runs to the edge.
    let width = (inner.width as usize).max(8);
    // A braille cell holds two columns of samples, so the series is resampled
    // at the cell's own resolution and the renderer's two-per-cell pass leaves
    // no gap. The ascii fallback takes one sample per cell. Mapping the record
    // straight in drew 120 samples as 60 cells in the right quarter.
    let slots = if app.graph.is_ascii() {
        width
    } else {
        width * 2
    };

    let mut lines: Vec<Line> = Vec::new();
    for (label, hist, colour, min, max) in series {
        lines.push(Line::from(vec![
            Span::styled(pad(label, 6), Style::default().fg(t.dim)),
            Span::styled(
                pad(
                    &hist
                        .last()
                        .map(|(_, v)| format!("{v:.0}"))
                        .unwrap_or_else(|| "-".to_string()),
                    6,
                ),
                Style::default().fg(colour).add_modifier(Modifier::BOLD),
            ),
            Span::styled(format!("{min:.0}…{max:.0}"), Style::default().fg(t.dim)),
        ]));
        if rows > 0 {
            let (mapped, read) = match now {
                Some(now) => crate::ui::chart::resample_timed_to_window(
                    &hist, min, now, cadence, window, slots,
                ),
                None => (
                    std::iter::repeat_n(min, slots).collect(),
                    vec![false; slots],
                ),
            };
            let mut trace = crate::ui::chart::spark_lines_scaled(
                &mapped,
                width,
                rows,
                colour,
                min,
                max,
                app.chart_opts(),
            );
            crate::ui::chart::blank_unread(&mut trace, &read, slots / width);
            lines.extend(trace);
        }
    }
    if wide && inner.height as usize > lines.len() {
        lines.push(Line::from(Span::styled(
            "fixed zones: RSRP -140…-44 dBm · RSRQ -20…-3 dB · SINR -10…30 dB",
            Style::default().fg(t.dim),
        )));
    }
    f.render_widget(Paragraph::new(lines), inner);
}

// -------------------------------------------------------------- lite/dense

pub fn lite(f: &mut Frame, area: Rect, app: &App) {
    let t = &app.theme;
    let Some(s) = &app.snap else {
        f.render_widget(Paragraph::new("waiting for the first sample…"), area);
        return;
    };
    let sig = &s.signal;
    let lines = vec![
        Line::from(vec![
            Span::styled("RSRP ", Style::default().fg(t.dim)),
            Span::styled(
                opt_f(sig.rsrp_dbm, "dBm"),
                Style::default().fg(sig.rsrp_dbm.map(|v| t.rsrp_color(v)).unwrap_or(t.dim)),
            ),
            Span::styled(
                format!("  {}  ", app.signal_quality()),
                Style::default().fg(t.dim),
            ),
            Span::styled(
                sig.band.clone().unwrap_or_default(),
                Style::default().fg(t.accent),
            ),
        ]),
        Line::from(vec![
            Span::styled("↓ ", Style::default().fg(t.ok)),
            Span::styled(
                bps(s.traffic.dl_rate_bytes as f64),
                Style::default().fg(t.ok),
            ),
            Span::raw("   "),
            Span::styled("↑ ", Style::default().fg(t.accent)),
            Span::styled(
                bps(s.traffic.ul_rate_bytes as f64),
                Style::default().fg(t.accent),
            ),
        ]),
        Line::from(vec![
            Span::styled("session ", Style::default().fg(t.dim)),
            Span::styled(
                format!("{} ↓", bytes(s.traffic.session_dl_bytes)),
                Style::default().fg(t.fg),
            ),
        ]),
        Line::from(vec![
            Span::styled("clients ", Style::default().fg(t.dim)),
            Span::styled(s.clients.len().to_string(), Style::default().fg(t.fg)),
            Span::styled("   network ", Style::default().fg(t.dim)),
            Span::styled(
                format!("{} {}", s.plmn.name, s.connection.net_type),
                Style::default().fg(t.fg),
            ),
        ]),
        Line::from(vec![
            Span::styled("SINR ", Style::default().fg(t.dim)),
            Span::styled(
                opt_f(sig.sinr_db, "dB"),
                Style::default().fg(sig.sinr_db.map(|v| t.sinr_color(v)).unwrap_or(t.dim)),
            ),
            Span::styled("   ENDC ", Style::default().fg(t.dim)),
            Span::styled(
                if s.connection.endc { "on" } else { "off" },
                Style::default().fg(t.fg),
            ),
        ]),
        Line::from(Span::styled(
            "V full · L toggle · ? help · q quit",
            Style::default().fg(t.dim),
        )),
    ];
    f.render_widget(Paragraph::new(lines), area);
}

pub fn dense(f: &mut Frame, area: Rect, app: &App) {
    let t = &app.theme;
    let rows =
        Layout::vertical([Constraint::Percentage(50), Constraint::Percentage(50)]).split(area);
    let top =
        Layout::horizontal([Constraint::Percentage(50), Constraint::Percentage(50)]).split(rows[0]);
    let bottom =
        Layout::horizontal([Constraint::Percentage(50), Constraint::Percentage(50)]).split(rows[1]);

    f.render_widget(
        Paragraph::new(signal_lines(app)).block(panel("SIGNAL".into(), t)),
        top[0],
    );
    f.render_widget(
        Paragraph::new(speed_lines(app)).block(panel("SPEED".into(), t)),
        top[1],
    );
    f.render_widget(
        Paragraph::new(nr_lines(app)).block(panel("5G".into(), t)),
        bottom[0],
    );
    f.render_widget(
        Paragraph::new(connection_lines(app)).block(panel("CONNECTION".into(), t)),
        bottom[1],
    );
}

#[cfg(test)]
mod tests {
    use super::{
        align_body, bw_text, cqi_label, graphs_panel, hold_band_rows, hold_band_span, path_budget,
        phy_bar, phy_fits, split, throughput_panel, visible_rows, wrap_to_cells, AlignRow,
        PathForm, GAUGE_SPAN, MCS_TOP, PHY_H, PHY_H_NSA,
    };
    use super::{bands_history_need, BANDS_STRIP_MAX_H};
    use super::{signal_history, SIGNAL_FIGURES_W, SIGNAL_LABEL_W, SIGNAL_WINDOW_SECS};
    use crate::align::{AlignView, Direction};
    use crate::app::{App, Tab};
    use crate::cells::CellRecord;
    use crate::theme::{GraphStyle, Theme};
    use unicode_width::UnicodeWidthStr;

    fn fixture_app() -> App {
        let snap: crate::model::Snapshot =
            serde_json::from_str(include_str!("../../fixtures/sample-snapshot.json"))
                .expect("fixture snapshot");
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            crate::app::View::Full,
            100,
            2000,
        );
        app.on_snapshot(snap, 432);
        app.tab = Tab::Network;
        app.net.classic = true;
        app
    }

    #[test]
    fn the_align_header_never_pairs_a_new_carrier_with_an_old_pci() {
        let mut app = fixture_app();
        app.tab = Tab::Align;
        let mut snap: crate::model::Snapshot =
            serde_json::from_str(include_str!("../../fixtures/sample-snapshot.json"))
                .expect("fixture snapshot");
        snap.signal.sinr_db = Some(1.0);
        snap.signal.band = Some("B1".into());
        snap.signal.earfcn = Some("DL:100 UL:18100".into());
        snap.signal.pci = Some(42);
        app.on_snapshot(snap.clone(), 0);

        // The next read moves cell and carries no SINR at all.
        snap.signal.sinr_db = None;
        snap.signal.band = Some("B3".into());
        snap.signal.earfcn = Some("DL:1650 UL:19650".into());
        snap.signal.pci = Some(11);
        app.on_snapshot(snap, 0);

        let screen = crate::ui::render_to_string(&app, 120, 40);
        let ident = screen
            .lines()
            .find(|l| l.contains("earfcn"))
            .unwrap_or_else(|| panic!("no ALIGN title: {screen}"))
            .to_string();
        assert!(
            ident.contains("1650"),
            "the carrier the snapshot reports: {ident}"
        );
        assert!(
            !ident.contains("pci 42"),
            "the PCI of the cell the reads came from must not ride the new carrier: {ident}"
        );
        assert!(
            ident.contains("pci 11"),
            "one snapshot, one cell identity: {ident}"
        );
    }

    // ------------------------------------------------------------- traffic

    /// The lines the panel prints between the budget row and the reset row.
    fn burn_lines(screen: &str) -> Vec<&str> {
        let rows: Vec<&str> = screen.lines().collect();
        let budget = rows
            .iter()
            .position(|l| l.contains("budget"))
            .unwrap_or_else(|| panic!("no budget row: {screen}"));
        let reset = rows
            .iter()
            .position(|l| l.contains("reset ") || l.contains("baseline starts"))
            .unwrap_or_else(|| panic!("no reset row: {screen}"));
        assert!(reset > budget, "the reset row closes the box: {screen}");
        rows[budget + 1..reset]
            .iter()
            .filter(|l| l.contains("rate ") || l.contains("coverage "))
            .copied()
            .collect()
    }

    #[test]
    fn the_panel_shows_burn_and_coverage() {
        let mut app = fixture_app();
        app.tab = Tab::Traffic;

        // A cycle that has not started has no window, and the panel says that
        // instead of printing "0m watched of 0m" as if it were measured.
        let cold = crate::ui::render_to_string(&app, 120, 34);
        let cold_burn = burn_lines(&cold);
        assert_eq!(cold_burn.len(), 2, "{cold_burn:?}");
        assert!(cold_burn[0].contains("rate - "), "{:?}", cold_burn[0]);
        assert!(cold_burn[1].contains("no window yet"), "{:?}", cold_burn[1]);

        let now = app.snap.as_ref().expect("snapshot").generated_at;
        // Two days of a baseline watched the whole time, 2 GB used: a rate
        // exists and it was measured over the whole window.
        app.usage.base_bytes = 0;
        app.usage.reset_at = now.saturating_sub(2 * 86_400);
        app.usage.last_at = now;
        app.usage.last_total = 2_000_000_000;

        let screen = crate::ui::render_to_string(&app, 120, 34);
        let burn = burn_lines(&screen);
        assert_eq!(burn.len(), 2, "two lines and no more: {burn:?}");
        let rate = burn[0];
        let coverage = burn[1];
        assert!(rate.contains("/day"), "the pace carries its unit: {rate}");
        assert!(rate.contains("days left"), "{rate}");
        assert!(coverage.contains("coverage measured"), "{coverage}");
        assert!(coverage.contains("2.0d watched of 2.0d"), "{coverage}");
        // A number is not a verdict: neither line names a judgement.
        for word in ["good", "bad", "fine", "low", "high", "healthy"] {
            assert!(
                !rate.contains(word) && !coverage.contains(word),
                "{word}: {burn:?}"
            );
        }

        // A window that was entirely a gap has no pace to print, and the line
        // says why instead of inventing one.
        app.usage.gaps = vec![crate::usage::Gap {
            from: app.usage.reset_at,
            to: now,
        }];
        let screen = crate::ui::render_to_string(&app, 120, 34);
        let burn = burn_lines(&screen);
        assert_eq!(burn.len(), 2, "{burn:?}");
        assert!(burn[0].contains("rate - "), "{:?}", burn[0]);
        assert!(
            !burn[0].contains("/day"),
            "no pace from no window: {:?}",
            burn[0]
        );
        assert!(burn[1].contains("coverage insufficient"), "{:?}", burn[1]);
    }

    #[test]
    fn a_short_panel_keeps_its_reset_row() {
        let mut app = fixture_app();
        app.tab = Tab::Traffic;
        // 24 rows is the tallest screen that still gets the short stats box,
        // and the reset row is its last line rather than the line it clips.
        let screen = crate::ui::render_to_string(&app, 120, 24);
        assert!(
            screen.contains("reset ") || screen.contains("baseline starts"),
            "the reset row survived the short screen: {screen}"
        );
        assert!(burn_lines(&screen).is_empty(), "no room, no burn lines");
    }

    // ------------------------------------------------------------ signal / CQI

    #[test]
    fn cqi_below_seven_is_marked_weak() {
        assert_eq!(cqi_label(Some(0)), "0 weak");
        assert_eq!(cqi_label(Some(6)), "6 weak");
    }

    #[test]
    fn cqi_at_seven_or_above_is_plain() {
        assert_eq!(cqi_label(Some(7)), "7");
        assert_eq!(cqi_label(Some(15)), "15");
        assert_eq!(cqi_label(None), "-");
    }

    #[test]
    fn phy_bar_refuses_values_outside_its_domain() {
        assert_eq!(
            phy_bar(30.0, 0.0, MCS_TOP, 10),
            None,
            "UL 29..31 are not indices"
        );
        let (on, off) = phy_bar(14.0, 0.0, MCS_TOP, 10).expect("in domain");
        assert_eq!((on.chars().count(), off.chars().count()), (5, 5));
        assert_eq!((on.as_str(), off.as_str()), ("▄▄▄▄▄", "▁▁▁▁▁"));
        let (on, off) = phy_bar(0.0, 0.0, MCS_TOP, 10).expect("the floor is in domain");
        assert_eq!((on.chars().count(), off.chars().count()), (0, 10));
        assert_eq!(phy_bar(-41.0, -40.0, 23.0, 10), None);
    }

    #[test]
    fn phy_panel_yields_to_the_graphs() {
        assert!(phy_fits(27, 9, false, PHY_H));
        assert!(!phy_fits(26, 9, false, PHY_H));
        assert!(phy_fits(28, 9, true, PHY_H));
        assert!(!phy_fits(27, 9, true, PHY_H));
        assert!(phy_fits(25, 7, false, PHY_H));
        assert!(phy_fits(29, 9, false, PHY_H_NSA));
        assert!(!phy_fits(28, 9, false, PHY_H_NSA));
    }

    #[test]
    fn bandwidth_text_spaces_the_unit() {
        assert_eq!(bw_text("20MHz"), "20 MHz");
        assert_eq!(bw_text("100MHz"), "100 MHz");
        for as_sent in ["20 MHz", "-", "", "MHz"] {
            assert_eq!(bw_text(as_sent), as_sent);
        }
    }

    #[test]
    fn the_signal_context_shows_tm_and_cqi() {
        let mut app = fixture_app();
        app.tab = Tab::Signal;
        if let Some(snap) = app.snap.as_mut() {
            snap.signal.cqi = Some(7);
        }
        let screen = crate::ui::render_to_string(&app, 120, 34);
        assert!(screen.contains("RF CONTEXT"), "{screen}");
        let line = screen
            .lines()
            .find(|l| l.contains("TM[4]"))
            .unwrap_or_else(|| panic!("no line names the TM: {screen}"));
        assert!(line.contains("CQI 7"), "the CQI shares the TM line: {line}");
        assert!(
            !line.contains("weak"),
            "seven is not the weak side of the cut: {line}"
        );

        if let Some(snap) = app.snap.as_mut() {
            snap.signal.cqi = Some(6);
        }
        let screen = crate::ui::render_to_string(&app, 120, 34);
        let line = screen
            .lines()
            .find(|l| l.contains("TM[4]"))
            .unwrap_or_else(|| panic!("no line names the TM: {screen}"));
        assert!(line.contains("CQI 6 weak"), "six is marked: {line}");
    }

    // ---------------------------------------------------------------- clients

    #[test]
    fn the_clients_pane_shows_the_fields_it_has_and_names_the_ones_it_lacks() {
        let mut app = fixture_app();
        app.tab = Tab::Clients;
        let screen = crate::ui::render_to_string(&app, 120, 40);
        assert!(screen.contains("selected"), "the inspector pane is missing");
        assert!(screen.contains("living-room-tv"));
        assert!(screen.contains("02:00:00:00:00:01"));
        assert!(screen.contains("not reported by this firmware"));
        assert!(screen.contains("per-client traffic"));
    }

    #[test]
    fn a_client_field_the_firmware_did_not_send_is_not_a_zero() {
        let mut app = fixture_app();
        app.tab = Tab::Clients;
        if let Some(snap) = app.snap.as_mut() {
            for c in &mut snap.clients {
                c.mac = None;
                c.ssid = None;
            }
        }
        let screen = crate::ui::render_to_string(&app, 120, 40);
        assert!(
            screen.matches("not reported").count() >= 2,
            "an absent mac or ssid must read as not reported"
        );
    }

    // ------------------------------------------------------------------ guard

    #[test]
    fn a_preview_render_has_no_guard_line() {
        let mut app = fixture_app();
        app.tab = Tab::Signal;
        let screen = crate::ui::render_to_string(&app, 120, 40);
        assert!(!screen.contains("aim drift"), "no alert, no line");
        assert!(!screen.contains("collecting baseline"), "no log, no line");
    }

    #[test]
    fn an_alert_is_one_line_naming_the_cell_and_the_drop() {
        let mut app = fixture_app();
        app.tab = Tab::Signal;
        app.guard.cell = crate::advisor::CellGuard {
            earfcn_dl: Some(1650),
            pci: Some(481),
            today_best_db: Some(4.5),
            baseline_db: Some(9.2),
            drift_db: Some(4.7),
            days: 3,
            alert: true,
            confidence: crate::advisor::Confidence::Medium,
        };
        let screen = crate::ui::render_to_string(&app, 120, 40);
        let hits = screen.matches("aim drift").count();
        assert_eq!(hits, 1, "the guard speaks once, never per sample");
        assert!(screen.contains("4.7 dB under the 9.2 dB baseline"));
        assert!(screen.contains("earfcn 1650 pci 481"));
    }

    #[test]
    fn a_cold_start_says_which_day_it_is_on() {
        let mut app = fixture_app();
        app.tab = Tab::Signal;
        app.guard.collecting = true;
        app.guard.cell.days = 0;
        let screen = crate::ui::render_to_string(&app, 120, 40);
        assert!(
            screen.contains("collecting baseline, day 1 of 2"),
            "{screen}"
        );
    }

    fn app_with_history(n: usize) -> App {
        let mut a = fixture_app();
        for i in 0..n {
            let mut e = crate::history::Entry::blank();
            e.ended_unix = crate::app::unix_now() - i as u64 * 60;
            e.started_unix = e.ended_unix - 20;
            e.download_bps = 120_000_000.0 + i as f64;
            e.upload_bps = 20_000_000.0;
            e.ping_idle_ms = Some(18.0);
            e.ping_loaded_ms = Some(64.0);
            a.history.push(e);
        }
        a.history_total = n;
        a
    }

    fn app_with_speed_result() -> App {
        let mut a = fixture_app();
        a.speed_run += 1;
        let r = crate::speedtest::SpeedResult {
            download_bps: 150_000_000.0,
            at_unix: crate::app::unix_now(),
            ..crate::speedtest::SpeedResult::default()
        };
        let run = crate::worker::SpeedRun {
            result: r,
            elapsed: std::time::Duration::from_secs(12),
            pings: crate::history::Pings::default(),
        };
        a.on_speed_done(a.speed_run, Ok(run));
        a
    }

    fn draw_network(app: &App, w: u16, h: u16) -> String {
        crate::ui::render_to_string(app, w, h)
    }

    #[test]
    fn the_bottom_strip_never_starves_a_panel_and_never_shrinks_growth() {
        let mut last_hist_rows = 0;
        for h in 18..=48u16 {
            let (link, ping, hist) = split(h);
            assert_eq!(
                link + ping + hist,
                h,
                "the three panels fill the body at {h}"
            );
            assert!(link >= 8, "CELL | LINK needs six content lines at {h}");
            assert!(ping >= 7, "the test panel keeps its minimum at {h}");
            assert!(hist <= 14, "history never takes more than its cap at {h}");
            let rows = visible_rows(hist);
            assert!(rows >= last_hist_rows, "growth must not hide a row: {h}");
            last_hist_rows = rows;
        }
    }

    #[test]
    fn the_table_in_the_plan_matches_the_code() {
        use visible_rows as v;
        assert_eq!((split(18), v(split(18).2)), ((8, 7, 3), 1));
        assert_eq!((split(20), v(split(20).2)), ((8, 7, 5), 3));
        assert_eq!((split(21), v(split(21).2)), ((8, 7, 6), 4));
        assert_eq!((split(24), v(split(24).2)), ((8, 7, 9), 7));
        assert_eq!((split(27), v(split(27).2)), ((8, 7, 12), 10));
        assert_eq!((split(29), v(split(29).2)), ((8, 7, 14), 10));
        assert_eq!((split(33), v(split(33).2)), ((8, 11, 14), 10));
        assert_eq!((split(40), v(split(40).2)), ((15, 11, 14), 10));
    }

    #[test]
    fn the_speed_title_counts_the_rows_that_are_drawn() {
        let mut a = app_with_history(10);
        // 80x24: header 2 + body 21 + footer 1. PATH takes the one-line form
        // from history, which keeps one saved row.
        let screen = draw_network(&a, 80, 24);
        assert!(
            screen.contains("1 of 10"),
            "the title must not claim ten drawn rows:\n{screen}"
        );
        let screen = draw_network(&a, 100, 30);
        assert!(screen.contains("6 of 10"), "{screen}");
        a.history.truncate(3);
        let screen = draw_network(&a, 100, 30);
        assert!(screen.contains("3 of 10"));
    }

    /// The rows on screen carry their own median, not the median of ten: the
    /// number is checkable against the lines below it, or it is noise.
    #[test]
    fn the_median_covers_only_the_rows_on_screen() {
        let a = app_with_history(10);
        let full = draw_network(&a, 100, 30);
        let narrow = draw_network(&a, 80, 24);
        assert!(narrow.contains("1 of 10"), "{narrow}");
        let med = |screen: &str| -> f64 {
            let at = screen.find("med ").expect("a median") + 4;
            screen[at..]
                .split(' ')
                .next()
                .expect("a number")
                .parse()
                .expect("a float")
        };
        let first = a.history[0].download_bps;
        assert!(
            (med(&narrow) - first / 1e6).abs() < 0.2,
            "narrow median {} must be the one drawn row, not {}",
            med(&narrow),
            med(&full)
        );
    }

    #[test]
    fn the_path_facts_row_never_leaves_the_panel() {
        let mut app = fixture_app();
        let snap = app.snap.as_mut().expect("fixture");
        snap.clients.clear();
        snap.unsupported.push("clients".into());
        snap.wired_hosts = None;
        snap.plmn.name.clear();
        snap.plmn.numeric.clear();
        snap.signal.pci = None;
        snap.signal.band = None;
        snap.device.wan_ip = None;
        snap.connection.net_type = "LTE_CA_DL_3CC_UL_1CC_PLUS_NR5G_SA".into();
        snap.connection.endc = true;
        let full = "RSRP -95 fair · LTE_CA_DL_3CC_UL_1CC_PLUS_NR5G_SA · ENDC on";
        let snap = app.snap.as_ref().unwrap();
        let wide = super::path_lines(snap, &snap.router, &app.theme, 200);
        assert_eq!(wide[1].to_string(), full);
        for room in [0, 1, 8, 20, 40, 58, 59, 200] {
            let lines = super::path_lines(snap, &snap.router, &app.theme, room);
            assert_eq!(lines[0], wide[0]);
            let facts = lines[1].to_string();
            assert!(super::width_of(&facts) <= room, "room {room}: {facts}");
            if room > 0 && super::width_of(full) > room {
                assert!(facts.ends_with('…'));
            }
        }
        for width in [60, 61, 70, 80] {
            let room = width as usize - 2;
            let chain = {
                let s = app.snap.as_ref().unwrap();
                super::path_lines(s, &s.router, &app.theme, room)[0].to_string()
            };
            assert!(super::width_of(&chain) <= room);
            assert_eq!(path_budget(27, true, false, true).4, Some(PathForm::Lines));
            let screen = draw_network(&app, width, 30);
            let rows: Vec<_> = screen.lines().collect();
            let y = rows
                .iter()
                .position(|row| row.contains("PATH"))
                .expect("PATH panel");
            assert!(rows[y + 1].contains(&chain), "{screen}");
            let row = rows[y + 2];
            assert!(row.starts_with('│') && row.ends_with('│'), "{row}");
            let inside: String = row.chars().skip(1).take(room).collect();
            assert_eq!(
                inside.trim_end(),
                super::truncate(full, room),
                "{width}x30: {screen}"
            );
        }
    }

    #[test]
    fn unique_mac_host_totals() {
        for (wifi, wired, expected) in [
            (
                vec![Some("02:ab:00:00:00:01")],
                vec![Some("02:ab:00:00:00:02")],
                2,
            ),
            (
                vec![Some("02:ab:00:00:00:01")],
                vec![Some(" 02:AB:00:00:00:01 ")],
                1,
            ),
            (
                vec![Some("02:ab:00:00:00:01"), Some("02:AB:00:00:00:01")],
                vec![],
                1,
            ),
            (
                vec![],
                vec![Some("02:ab:00:00:00:01"), Some(" 02:AB:00:00:00:01")],
                1,
            ),
            (
                vec![None, Some(""), Some(" ")],
                vec![None, Some(""), Some("  ")],
                6,
            ),
            (vec![], vec![], 0),
        ] {
            let snap = crate::model::Snapshot {
                clients: wifi
                    .into_iter()
                    .map(|mac| crate::model::Client {
                        mac: mac.map(str::to_string),
                        ..Default::default()
                    })
                    .collect(),
                wired_hosts: Some(
                    wired
                        .into_iter()
                        .map(|mac| crate::model::WiredHost {
                            mac: mac.map(str::to_string),
                            ..Default::default()
                        })
                        .collect(),
                ),
                ..Default::default()
            };
            assert_eq!(super::host_total(&snap), expected);
        }
    }

    /// Contract pin: wired rows do not alter the Wi-Fi-only output surfaces.
    #[test]
    fn network_hosts_do_not_change_wifi_outputs() {
        let mut app = fixture_app();
        app.tab = Tab::Dashboard;
        let baseline = app.snap.as_ref().unwrap().clone();
        let dashboard = draw_network(&app, 120, 36);
        let status = crate::headless::status_json(&baseline);
        let waybar =
            serde_json::to_value(crate::headless::status_waybar(Some(&baseline), None)).unwrap();
        assert_eq!(status["clients"], 3);
        assert_eq!(status["clients_known"], true);
        assert!(waybar["tooltip"].as_str().unwrap().contains("3 clients"));
        for wired in [None, Some(vec![]), baseline.wired_hosts.clone()] {
            app.snap.as_mut().unwrap().wired_hosts = wired;
            let snap = app.snap.as_ref().unwrap();
            assert_eq!(crate::headless::status_json(snap), status);
            assert_eq!(
                serde_json::to_value(crate::headless::status_waybar(Some(snap), None)).unwrap(),
                waybar
            );
            assert_eq!(draw_network(&app, 120, 36), dashboard);
        }
    }

    #[test]
    fn a_host_in_both_lists_is_one_device_in_the_link_row() {
        for (busy, width, height) in [(false, 100, 30), (true, 100, 30), (true, 80, 24)] {
            let mut app = if busy {
                app_with_history(10)
            } else {
                fixture_app()
            };
            let snap = app.snap.as_mut().unwrap();
            snap.clients[0].mac = Some("02:ab:cd:ef:00:10".into());
            snap.wired_hosts.as_mut().unwrap()[0].mac = Some(" 02:AB:CD:EF:00:10 ".into());
            let wide = draw_network(&app, 120, 36);
            let lan = wide.lines().find(|row| row.contains("lan ")).unwrap();
            assert!(lan.contains("4 hosts · 2 wired"), "{wide}");
            let screen = draw_network(&app, width, height);
            let path = screen.split("PATH").nth(1).expect("PATH panel");
            let expected = if width == 80 {
                "4 · 2 wired ─▶ CPE"
            } else {
                "4 hosts"
            };
            assert!(path.contains(expected), "{screen}");
            assert!(
                !path.contains("5 clients") && !path.contains("5 hosts"),
                "{screen}"
            );
            app.tab = Tab::Clients;
            let clients = draw_network(&app, 120, 36);
            assert!(clients.contains("WI-FI · 3"), "{clients}");
            assert!(clients.contains("WIRED · 2"), "{clients}");
        }
    }

    #[test]
    fn the_link_row_counts_wired_hosts() {
        let mut a = fixture_app();
        a.tab = Tab::Network;
        a.net.classic = true;
        let lan = |screen: &str| -> String {
            screen
                .lines()
                .find(|l| l.contains("lan "))
                .unwrap_or_else(|| panic!("no lan row:\n{screen}"))
                .to_string()
        };
        let wide = draw_network(&a, 120, 36);
        assert!(lan(&wide).contains("5 hosts · 2 wired"), "{wide}");
        let narrow = draw_network(&a, 80, 24);
        assert!(lan(&narrow).contains("5 · 2 wired"), "{narrow}");
        // Narrower still, the address stands alone rather than a cut count.
        let row = lan(&draw_network(&a, 60, 20));
        assert!(row.contains("lan       192.168.8.1 "), "{row}");
        assert!(!row.contains("· "), "{row}");
        // An unread cable list leaves a Wi-Fi count, never a total.
        a.snap.as_mut().expect("fixture").wired_hosts = None;
        let row = lan(&draw_network(&a, 120, 36));
        assert!(row.contains("3 wi-fi"), "{row}");
        assert!(!row.contains("clients"), "{row}");
    }

    #[test]
    fn the_path_panel_takes_rows_from_history_only() {
        // Busy: 80x24 has body 21 and no room for the Lines row; 100x30 has 27.
        assert_eq!(path_budget(18, false, false, false), (8, 7, 3, 0, None));
        assert_eq!(
            path_budget(21, false, false, false),
            (8, 7, 3, 3, Some(PathForm::Line))
        );
        assert_eq!(
            path_budget(27, false, true, true),
            (8, 7, 8, 4, Some(PathForm::Lines))
        );
        // Idle: CELL | LINK, SPEED 3 and TEST 5 leave the remainder.
        assert_eq!(path_budget(18, true, false, false), (8, 5, 3, 0, None));
        assert_eq!(
            path_budget(21, true, false, true),
            (8, 5, 3, 4, Some(PathForm::Lines))
        );
        assert_eq!(
            path_budget(21, true, false, false),
            (8, 5, 3, 3, Some(PathForm::Line))
        );
        assert_eq!(
            path_budget(27, true, true, true),
            (8, 5, 3, 6, Some(PathForm::Boxes))
        );
        for (boxes_fit, lines_fit) in [(false, false), (false, true), (true, true)] {
            for idle in [false, true] {
                let mut last_runs = 0;
                for body in 18..=48u16 {
                    let at = format!("body {body} idle {idle} boxes {boxes_fit} lines {lines_fit}");
                    let (link, ping, hist, path, form) =
                        path_budget(body, idle, boxes_fit, lines_fit);
                    assert!(link >= 8, "{at}");
                    if !idle {
                        assert_eq!(ping, split(body).1, "{at}");
                    }
                    assert_eq!(path > 0, form.is_some(), "{at}");
                    assert_eq!(path, form.map_or(0, PathForm::rows), "{at}");
                    if path > 0 {
                        assert!(hist >= 3, "{at}");
                    }
                    assert!(link + ping + hist + path <= body, "{at}");
                    if !idle && form == Some(PathForm::Boxes) {
                        assert_eq!(hist, split(body).2, "Boxes came from history: {at}");
                    }
                    if !idle && body >= 21 {
                        let runs = visible_rows(hist);
                        assert!(runs >= last_runs, "a taller tab hid a run: {at}");
                        last_runs = runs;
                    }
                }
            }
        }
    }

    #[test]
    fn the_path_panel_picks_its_form_by_room() {
        let mut idle = fixture_app();
        idle.tab = Tab::Network;
        idle.net.classic = true;
        let mut busy = app_with_history(10);
        busy.tab = Tab::Network;
        busy.net.classic = true;

        let boxes = draw_network(&idle, 100, 30);
        for label in [
            "5 hosts",
            "2 wired",
            "CPE",
            "PCI 481 · B1",
            "RSRP -95 fair",
            "Test Net",
            "00101",
            "internet",
            "203.0.113.43",
        ] {
            assert!(boxes.contains(label), "{label}:\n{boxes}");
        }
        assert!(boxes.contains("┌──────────────┐    ┌"), "{boxes}");

        let lines = draw_network(&busy, 100, 30);
        assert!(
            lines.contains(
                "5 hosts ─▶ CPE 192.168.8.1 ─▶ PCI 481 B1 ─▶ Test Net 00101 ─▶ internet 203.0.113.43"
            ),
            "{lines}"
        );
        assert!(
            lines.contains("2 wired · RSRP -95 fair · LTE · ENDC off"),
            "{lines}"
        );

        let line = draw_network(&busy, 80, 24);
        assert!(
            line.contains("5 · 2 wired ─▶ CPE ─▶ PCI 481 B1 -95 ─▶ Test Net ─▶ 203.0.113.43"),
            "{line}"
        );

        let small = draw_network(&busy, 60, 20);
        assert!(!small.contains("PATH"), "{small}");
    }

    #[test]
    fn the_path_cell_takes_the_signal_verdict_colour() {
        let mut a = app_with_history(10);
        a.tab = Tab::Network;
        a.net.classic = true;
        let frame = draw_network(&a, 100, 30);
        let y = frame
            .lines()
            .position(|l| l.contains("─▶ PCI 481 B1"))
            .unwrap_or_else(|| panic!("no PATH row:\n{frame}"));
        let x = frame
            .lines()
            .nth(y)
            .and_then(|l| {
                let byte = l.find("PCI 481 B1")?;
                Some(l[..byte].chars().count())
            })
            .expect("the cell hop");
        let backend = ratatui::backend::TestBackend::new(100, 30);
        let mut terminal = ratatui::Terminal::new(backend).expect("test terminal");
        terminal
            .draw(|f| crate::ui::draw(f, &a))
            .expect("draw network");
        let buf = terminal.backend().buffer().clone();
        let sig = &a.snap.as_ref().expect("fixture").signal;
        let step = crate::theme::worst_step(sig.rsrp_dbm, sig.rsrq_db, sig.sinr_db)
            .expect("the fixture carries a signal verdict");
        let want = a.theme.step_color(step);
        assert_ne!(
            want, a.theme.fg,
            "the test cannot tell the verdict from plain text"
        );
        assert_eq!(buf[(x as u16, y as u16)].fg, want);
        assert_eq!(
            buf[(x as u16 + 9, y as u16)].fg,
            want,
            "the band is part of the hop"
        );
    }

    /// A measurement and the key that starts the next one outrank prose. At
    /// 100x14 the panel has three content rows, so only those two survive.
    #[test]
    fn the_ping_panel_keeps_numbers_and_drops_the_note() {
        let mut a = app_with_speed_result();
        a.speed_context = Some(crate::app::SpeedContext {
            net_type: "LTE".into(),
            band: "LTE B3".into(),
            ..Default::default()
        });
        if let Some(r) = a.speed.as_mut() {
            r.note = Some("note that is much longer than the rows allow".into());
        }
        let screen = draw_network(&a, 100, 30);
        assert!(screen.contains("Mbps"), "the rate is a number, never prose");
        assert!(screen.contains("from THIS machine"));
        assert!(screen.contains("through this host"));

        let screen = draw_network(&a, 100, 14);
        assert!(
            screen.contains("Mbps"),
            "a short panel still shows the rate"
        );
        assert!(screen.contains("from THIS machine"));
        assert!(
            !screen.contains("much longer than the rows"),
            "the note is what a three row panel drops"
        );
    }

    #[test]
    fn a_short_terminal_draws_cell_link_and_the_test_panel() {
        let a = app_with_history(10);
        let screen = draw_network(&a, 80, 18);
        assert!(screen.contains("TEST · this host"));
        assert!(
            !screen.contains("SPEED · "),
            "no history panel when the body is under 18 rows"
        );
    }

    #[test]
    fn the_network_panels_run_history_then_test_then_path() {
        let idle = fixture_app();
        let busy = app_with_history(10);
        for (state, app) in [("idle", &idle), ("busy", &busy)] {
            let screen = draw_network(app, 100, 30);
            let row = |title: &str| {
                screen
                    .lines()
                    .position(|l| l.contains(title))
                    .unwrap_or_else(|| panic!("{state}: no {title}\n{screen}"))
            };
            let (hist, test, path) = (row("SPEED · "), row("TEST · this host"), row("PATH"));
            assert!(hist < test && test < path, "{state}:\n{screen}");
        }
    }

    // ----------------------------------------------------------- plot window

    /// Render one panel alone into a text grid, so a test can measure the
    /// columns its ink occupies rather than guess from a whole frame.
    fn panel_rows<F>(w: u16, h: u16, draw: F) -> Vec<String>
    where
        F: FnOnce(&mut ratatui::Frame, ratatui::layout::Rect),
    {
        let backend = ratatui::backend::TestBackend::new(w, h);
        let mut terminal = ratatui::Terminal::new(backend).expect("test terminal");
        let area = ratatui::layout::Rect::new(0, 0, w, h);
        terminal.draw(|f| draw(f, area)).expect("draw panel");
        let buf = terminal.backend().buffer().clone();
        (0..h)
            .map(|y| (0..w).map(|x| buf[(x, y)].symbol().to_string()).collect())
            .collect()
    }

    /// The leftmost and rightmost column that carries plot ink between two
    /// rows. Only braille and block glyphs count: the gutter prints scale
    /// numbers on the plot's own rows, and a digit is not a sample.
    fn ink_span(rows: &[String], from: usize, to: usize) -> Option<(usize, usize)> {
        let mut lo: Option<usize> = None;
        let mut hi: Option<usize> = None;
        for line in rows.iter().take(to).skip(from) {
            for (x, ch) in line.chars().enumerate() {
                let plot_glyph = ('\u{2580}'..='\u{259f}').contains(&ch)
                    || ('\u{2801}'..='\u{28ff}').contains(&ch);
                if plot_glyph {
                    lo = Some(lo.map_or(x, |v| v.min(x)));
                    hi = Some(hi.map_or(x, |v| v.max(x)));
                }
            }
        }
        lo.map(|l| (l, hi.expect("ink needs a right edge")))
    }

    /// 120 samples at the 2000ms default: one full 240s window.
    fn full_window_app() -> App {
        let mut a = fixture_app();
        a.history_dl.clear();
        a.history_ul.clear();
        for i in 0..120 {
            a.history_dl.push_back(1_000_000.0 + i as f64);
            a.history_ul.push_back(100_000.0);
        }
        a
    }

    /// The rows the rx series can ink: below the readings line and above the
    /// zero row, which the renderer inks across the whole window by design.
    fn rx_rows(h: u16) -> (usize, usize) {
        let plot_h = h as usize - 4;
        let rx_h = plot_h - plot_h / 2;
        (2, 2 + rx_h - 1)
    }

    #[test]
    fn the_throughput_plot_spans_the_window_at_every_size() {
        let app = full_window_app();
        for (w, h) in [(80u16, 24u16), (120, 34), (220, 50)] {
            let rows = panel_rows(w, h, |f, a| throughput_panel(f, a, &app));
            let (from, to) = rx_rows(h);
            let (lo, hi) = ink_span(&rows, from, to).expect("plot ink");
            assert!(
                lo <= 14,
                "the window opens at the plot's left edge at {w}x{h}: {lo}"
            );
            assert!(
                hi >= w as usize - 3,
                "the newest sample lands on the plot's right edge at {w}x{h}: {hi}"
            );
        }
    }

    #[test]
    fn the_throughput_axis_ticks_sit_on_the_window_edges() {
        let app = full_window_app();
        for (w, h) in [(120u16, 34u16), (220, 50)] {
            let rows = panel_rows(w, h, |f, a| throughput_panel(f, a, &app));
            let axis = &rows[h as usize - 2];
            let left = axis.find("-240s").expect("window start tick");
            let mid = axis.find("-120s").expect("window midpoint tick");
            let now = axis.rfind("now").expect("now tick");
            assert!(
                left <= 16,
                "the start tick sits on the plot's left edge: {axis}"
            );
            let centre = left + (w as usize - 2 - left) / 2;
            assert!(
                (mid as i32 - centre as i32).abs() <= 2,
                "the midpoint tick sits mid-plot at {w}x{h}: {axis}"
            );
            assert!(
                now + 3 >= w as usize - 2,
                "the now tick sits on the right edge at {w}x{h}: {axis}"
            );
        }
    }

    #[test]
    fn the_speed_ceilings_name_their_direction() {
        let app = full_window_app();
        for (w, h) in [(120u16, 34u16), (220, 50)] {
            let rows = panel_rows(w, h, |f, a| throughput_panel(f, a, &app));
            let frame = rows.join("\n");
            // The live line and the rx ceiling both carry ↓; the live line and
            // the tx floor both carry ↑, whether or not the scales split.
            let down = rows.iter().filter(|r| r.contains("↓ ")).count();
            let up = rows.iter().filter(|r| r.contains("↑ ")).count();
            assert!(down >= 2, "live line and rx ceiling at {w}x{h}:\n{frame}");
            assert!(up >= 2, "live line and tx floor at {w}x{h}:\n{frame}");
            assert!(
                !frame.contains('▲') && !frame.contains('▼'),
                "the trend glyphs stay with the sweep at {w}x{h}:\n{frame}"
            );
        }
    }

    #[test]
    fn a_short_throughput_history_keeps_the_window() {
        let mut app = fixture_app();
        app.history_dl.clear();
        app.history_ul.clear();
        for _ in 0..30 {
            app.history_dl.push_back(1_000_000.0);
            app.history_ul.push_back(100_000.0);
        }
        let (w, h) = (220u16, 50u16);
        let rows = panel_rows(w, h, |f, a| throughput_panel(f, a, &app));
        let axis = &rows[h as usize - 2];
        assert!(
            !axis.contains("-240s"),
            "no tick may name time the record never covered: {axis}"
        );
        let start = axis.find("-60s").expect("the record start on the ruler");
        assert!(axis.contains("now"), "the ruler still ends at now: {axis}");
        let (from, to) = rx_rows(h);
        let (lo, hi) = ink_span(&rows, from, to).expect("plot ink");
        assert!(hi >= w as usize - 3, "the newest sample sits at now: {hi}");
        // 60s of a 240s window: the ink starts three quarters in, and the tick
        // naming that instant sits on the same column as the first sample.
        assert!(
            lo >= w as usize * 7 / 10,
            "a quarter-full record must not stretch across the window: ink starts at {lo}"
        );
        // Nor may it be squeezed to the right edge: 60s of 240s begins at three
        // quarters of the window, not at the last few columns.
        assert!(
            lo <= w as usize * 4 / 5,
            "the record keeps its true age: ink starts at {lo}"
        );
        assert!(
            (lo as i32 - start as i32).abs() <= 3,
            "the record's first column and its tick must agree: ink {lo}, tick {start}"
        );
    }

    /// The rows of the history panel that carry a band: between the title
    /// row and the coverage row.
    fn history_band_rows(rows: &[String]) -> usize {
        rows.iter()
            .position(|l| l.contains("│ covered"))
            .expect("coverage row")
    }

    #[test]
    fn the_signal_graphs_span_the_window() {
        for (w, h) in [(120u16, 34u16), (220, 50)] {
            let mut app = fixture_app();
            let step = app.radio_cadence_ms();
            // A whole window of reads: the oldest sits at the left edge of the
            // plot, one border and the label column in.
            let reads: Vec<f64> = (0..(SIGNAL_WINDOW_SECS * 1000 / step + 1))
                .map(|i| if i % 2 == 0 { -44.0 } else { -140.0 })
                .collect();
            app.radio_rsrp_series(step, &reads);
            let rows = panel_rows(w, h, |f, a| signal_history(f, a, &app, None));
            let (lo, _) = ink_span(&rows, 1, history_band_rows(&rows)).expect("trace ink");
            assert_eq!(
                lo,
                1 + SIGNAL_LABEL_W,
                "the trace fills the window from its left edge at {w}x{h}"
            );
        }
    }

    #[test]
    fn a_short_signal_history_stays_on_the_right() {
        let (w, h) = (220u16, 50u16);
        let mut app = fixture_app();
        let step = app.radio_cadence_ms();
        let reads: Vec<f64> = (0..30)
            .map(|i| if i % 2 == 0 { -140.0 } else { -44.0 })
            .collect();
        app.radio_rsrp_series(step, &reads);
        let rows = panel_rows(w, h, |f, a| signal_history(f, a, &app, None));
        let (lo, hi) = ink_span(&rows, 1, history_band_rows(&rows)).expect("trace ink");
        let cols = w as usize - 2 - SIGNAL_LABEL_W - SIGNAL_FIGURES_W;
        let left = 1 + SIGNAL_LABEL_W;
        let age = 29 * step;
        let window = SIGNAL_WINDOW_SECS * 1000;
        let expect = left + (cols as u64 * (window - age) / window) as usize;
        assert!(
            lo.abs_diff(expect) <= 1,
            "{age} ms of a {window} ms window starts at its true age: {lo}, not {expect}"
        );
        assert_eq!(hi, left + cols - 1, "the newest read sits at now");
    }

    /// A history whose reads stop for a minute inside the window, then
    /// resume: the window ends at the newest read.
    fn silent_minute_app() -> App {
        let mut app = fixture_app();
        let step = app.radio_cadence_ms();
        app.net.radio = crate::network::radio::RadioRing::new(4320);
        app.net.preview = true;
        let base = 1_000_000_000u64;
        let mut at = base;
        for i in 0..(SIGNAL_WINDOW_SECS * 1000 / step) {
            // Reads from 120 s to 180 s into the window never arrived.
            let t = i * step;
            if (120_000..180_000).contains(&t) {
                continue;
            }
            at = base + t;
            app.net.radio.push(crate::network::radio::RadioSample {
                at_ms: at,
                rsrp_dbm: Some(-90.0),
                sinr_db: Some(10.0),
                ..Default::default()
            });
        }
        assert!(at > base);
        app
    }

    #[test]
    fn the_signal_history_marks_a_missed_read_silence() {
        let app = silent_minute_app();
        let rows = panel_rows(120, 30, |f, a| signal_history(f, a, &app, None));
        let cover_at = history_band_rows(&rows);
        let cover: Vec<char> = rows[cover_at]
            .chars()
            .skip(1 + SIGNAL_LABEL_W)
            .take(120 - 2 - SIGNAL_LABEL_W - SIGNAL_FIGURES_W)
            .collect();
        let silent: Vec<usize> = (0..cover.len()).filter(|c| cover[*c] == '×').collect();
        // The silence runs from the last read before the minute to the first
        // after it, and its two edge columns are only partly silent.
        let step = app.radio_cadence_ms() as f64;
        let col_ms = SIGNAL_WINDOW_SECS as f64 * 1000.0 / cover.len() as f64;
        let expect = (60_000.0 + step) / col_ms - 1.0;
        assert!(
            (silent.len() as f64 - expect).abs() <= 1.5,
            "{expect:.1} silent columns, drew {}: {}",
            silent.len(),
            rows[cover_at]
        );
        assert!(
            cover.contains(&'▄'),
            "the edges are partly silent: {}",
            rows[cover_at]
        );
        assert!(
            cover.contains(&'▀'),
            "the rest is covered: {}",
            rows[cover_at]
        );
        // No band holds a value across the silence: every band row is blank
        // in the wholly silent columns.
        for row in &rows[1..cover_at] {
            let plot: Vec<char> = row.chars().skip(1 + SIGNAL_LABEL_W).collect();
            for c in &silent {
                assert!(
                    plot.get(*c).is_none_or(|g| *g == ' ' || *g == '×'),
                    "a value held through the silence at column {c}: {row}"
                );
            }
        }
    }

    /// A radio clock younger than the window: the axis names only the
    /// minutes the clock has lived, and every one of them in order.
    #[test]
    fn a_clock_younger_than_the_window_draws_its_axis() {
        let mut app = fixture_app();
        let step = app.radio_cadence_ms();
        app.net.radio = crate::network::radio::RadioRing::new(4320);
        app.net.preview = true;
        for i in 0..(150_000 / step) {
            app.net.radio.push(crate::network::radio::RadioSample {
                at_ms: i * step,
                rsrp_dbm: Some(-90.0),
                ..Default::default()
            });
        }
        let rows = panel_rows(120, 30, |f, a| signal_history(f, a, &app, None));
        let axis = rows
            .iter()
            .rev()
            .find(|r| r.contains("now"))
            .unwrap_or_else(|| panic!("no axis labels:\n{}", rows.join("\n")));
        assert!(axis.contains("-2 m") && axis.contains("-1 m"), "{axis}");
        assert!(!axis.contains("-3 m"), "no minute before the clock: {axis}");
        let at = |l: &str| axis.find(l).expect(l);
        assert!(at("-2 m") < at("-1 m") && at("-1 m") < at("now"), "{axis}");
    }

    #[test]
    fn the_ascii_signal_history_draws_single_width_glyphs() {
        let mut app = silent_minute_app();
        app.graph = GraphStyle::Ascii;
        assert!(
            !app.radio_events().is_empty(),
            "the silence is an event, so the marker row is drawn"
        );
        let rows = panel_rows(120, 30, |f, a| signal_history(f, a, &app, None));
        let bands = history_band_rows(&rows);
        let plot: String = rows[1..=bands]
            .iter()
            .map(|l| l.chars().skip(1 + SIGNAL_LABEL_W).collect::<String>())
            .collect();
        assert!(plot.contains('#'), "the bands are inked: {plot}");
        assert!(
            plot.chars().all(|c| c.is_ascii() || c == '│'),
            "only single-width glyphs: {plot}"
        );
    }

    #[test]
    fn the_signal_tab_keeps_design_a_at_every_size() {
        let mut app = fixture_app();
        app.tab = Tab::Signal;
        app.demo_history(480);
        for (w, h) in [(80u16, 24u16), (100, 30), (120, 40), (160, 45), (200, 55)] {
            let screen = crate::ui::render_to_string(&app, w, h);
            let row = |needle: &str| screen.lines().position(|l| l.contains(needle));
            let cards = row("SINR · now").expect("the readings lead");
            let history = row("RF HISTORY").expect("the history follows");
            let coverage = row("│ covered").expect("the coverage row");
            let context = row("RF CONTEXT").expect("the context closes");
            assert!(
                cards < history && history < coverage && coverage < context,
                "readings, history, coverage, context at {w}x{h}\n{screen}"
            );
            assert_eq!(
                row("RADIO EVENTS"),
                Some(context),
                "events beside the context"
            );
            for card in ["RSRP · now", "RSRQ · now", "RSSI · now"] {
                assert_eq!(row(card), Some(cards), "{card} at {w}x{h}");
            }
            // The integrity panel and the fourth band are the first to go.
            let wide = w >= 100;
            assert_eq!(
                row("DATA INTEGRITY").is_some(),
                w >= 120,
                "integrity at {w}x{h}"
            );
            assert_eq!(
                screen
                    .lines()
                    .any(|l| l.contains("RSSI") && l.contains('┤')),
                wide,
                "RSSI band at {w}x{h}\n{screen}"
            );
        }
    }

    /// Two runs of reads with 30 s of silence between them draw 30 s of
    /// nothing: the trace keeps the time the reads were taken, not their order.
    #[test]
    fn the_signal_tab_reads_timestamped_history() {
        let (w, h) = (220u16, 50u16);
        let mut app = fixture_app();
        let step = app.radio_cadence_ms();
        let run = 20usize;
        // The first run, then 30 s with no read, then the second run.
        let gap_ms = 30_000u64;
        let mut reads: Vec<(u64, f64)> = Vec::new();
        for i in 0..run as u64 {
            reads.push((i * step, -44.0));
        }
        let resume = (run as u64 - 1) * step + gap_ms;
        for i in 0..run as u64 {
            reads.push((resume + i * step, -44.0));
        }
        let end = reads.last().unwrap().0;
        app.net.radio = crate::network::radio::RadioRing::new(4320);
        app.net.preview = true;
        for (at, v) in &reads {
            app.net.radio.push(crate::network::radio::RadioSample {
                at_ms: 1_000_000_000 - end + at,
                rsrp_dbm: Some(*v as f32),
                ..Default::default()
            });
        }
        let rows = panel_rows(w, h, |f, a| graphs_panel(f, a, &app, true));
        // The top trace row of RSRP is inked only where a -44 dBm read lands.
        let top = &rows[2];
        let inner: Vec<char> = top.chars().skip(1).take(w as usize - 2).collect();
        let inked: Vec<bool> = inner.iter().map(|c| *c != ' ').collect();
        let first = inked.iter().position(|b| *b).expect("ink");
        let blank_run = inked[first..]
            .split(|b| *b)
            .map(<[bool]>::len)
            .max()
            .unwrap_or(0);
        // A column is the window over the inner width; the silence is 30 s minus
        // the one cadence the read after it stands for.
        let col_ms = crate::app::WINDOW_SECS as f64 * 1000.0 / inner.len() as f64;
        let expect = (gap_ms - step) as f64 / col_ms;
        assert!(
            (blank_run as f64 - expect).abs() <= 1.5,
            "a 30 s silence is {expect:.1} blank columns, drew {blank_run}: {top}"
        );
        // The silence is not a reading at the floor of the domain: the
        // trace's baseline row is as blank there as its top row.
        let traces = ((h as usize - 2 - 3) / 3).min(4);
        let base = &rows[1 + traces];
        let base_cells: Vec<char> = base.chars().skip(1).take(w as usize - 2).collect();
        let hole = first + inked[first..].iter().position(|b| !*b).expect("a hole");
        assert!(
            base_cells[hole..hole + blank_run.saturating_sub(1)]
                .iter()
                .all(|c| *c == ' '),
            "the baseline under the silence draws nothing: {base}"
        );
        assert!(
            base_cells[..first.saturating_sub(1)]
                .iter()
                .all(|c| *c == ' '),
            "nor does the baseline before the first read: {base}"
        );
        // And the same reads without the silence draw no hole at all.
        app.radio_rsrp_series(step, &[-44.0; 40]);
        let rows = panel_rows(w, h, |f, a| graphs_panel(f, a, &app, true));
        let top = &rows[2];
        let inner: Vec<char> = top.chars().skip(1).take(w as usize - 2).collect();
        let first = inner.iter().position(|c| *c != ' ').expect("ink");
        assert!(
            inner[first..].iter().all(|c| *c != ' '),
            "an unbroken run draws unbroken: {top}"
        );
    }

    // ------------------------------------------------------------- align tab

    /// Every radio tab at every approved size fills the frame exactly, opens
    /// no box it does not close on the same row and below it, and keeps its
    /// lead and its last word: a zone that does not fit is dropped whole,
    /// never cut through its border.
    #[test]
    fn the_radio_tabs_fit_the_five_approved_sizes() {
        let tabs = [
            (
                Tab::Align,
                "SINR",
                "IMPROVING|DEGRADING|HOLD HERE|NOT COMPARABLE",
            ),
            (Tab::Signal, "SINR · now", "RF CONTEXT"),
            (Tab::Bands, "BAND MATRIX", "[a] apply"),
        ];
        for (tab, lead, last) in tabs {
            let mut app = fixture_app();
            app.tab = tab;
            app.demo_history(480);
            for (w, h) in [(80u16, 24u16), (100, 30), (120, 40), (160, 45), (200, 55)] {
                let screen = crate::ui::render_to_string(&app, w, h);
                let rows: Vec<Vec<char>> = screen.lines().map(|l| l.chars().collect()).collect();
                let at = format!("{tab:?} at {w}x{h}\n{screen}");
                assert_eq!(rows.len(), h as usize, "{at}");
                for row in &rows {
                    assert_eq!(row.len(), w as usize, "{at}");
                }
                for (y, row) in rows.iter().enumerate() {
                    for (x, &c) in row.iter().enumerate() {
                        let (right, bottom) = match c {
                            '┌' => ('┐', '└'),
                            '┏' => ('┓', '┗'),
                            _ => continue,
                        };
                        assert!(
                            row[x + 1..].contains(&right),
                            "a box opened at {x},{y} never closes on its row: {at}"
                        );
                        assert!(
                            rows[y + 1..].iter().any(|r| r[x] == bottom),
                            "a box opened at {x},{y} has no bottom: {at}"
                        );
                    }
                }
                assert!(screen.contains(lead), "the lead is kept: {at}");
                assert!(
                    last.split('|').any(|word| screen.contains(word)),
                    "the last word is kept: {at}"
                );
            }
        }
    }

    /// A recording a v0.12 build wrote replays through the radio tabs the way
    /// `replay` feeds them: each frame sets the replay clock, then hands over
    /// its snapshot, at the pace the recording was sampled at. The file is
    /// `fixtures/legacy-recording-v0.12.jsonl`:
    /// reads every 5 s, twenty seconds with no read, the serving band moving
    /// from B1 to B3, and one network appendix in a format this build cannot
    /// read, which costs that appendix and not the frame.
    #[test]
    fn a_legacy_recording_draws_every_radio_tab() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("fixtures/legacy-recording-v0.12.jsonl");
        let frames = crate::record::load(&path).expect("the legacy recording");
        assert_eq!(frames.len(), 56, "every frame loads");
        assert!(frames.iter().all(|f| f.network.is_none()));
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            crate::app::View::Full,
            100,
            2000,
        );
        app.refresh_ms = crate::record::cadence_ms(&frames).expect("a pace");
        for frame in &frames {
            app.net.replay_frame(frame.at, frame.network.as_ref());
            app.on_snapshot(frame.snapshot.clone(), 0);
        }
        assert_eq!(
            app.net.radio.len(),
            frames.len(),
            "one radio read per frame"
        );
        let screen = |app: &mut App, tab: Tab| {
            app.tab = tab;
            crate::ui::render_to_string(app, 120, 40)
        };
        let align = screen(&mut app, Tab::Align);
        for want in [
            "every 5.0 s",
            "gaps        none in the last 30 s",
            "peak cleared at the cell change · from pci 481",
        ] {
            assert!(align.contains(want), "Align lacks {want:?}:\n{align}");
        }
        let signal = screen(&mut app, Tab::Signal);
        for want in [
            "56 of 60 reads",
            "gaps     1 · longest 25 s",
            "cadence  every 5.0 s",
            "band B1 → B3",
            "gap 25 s without a read",
        ] {
            assert!(signal.contains(want), "Signal lacks {want:?}:\n{signal}");
        }
        assert_eq!(
            signal.matches("without a read").count(),
            1,
            "the reads at the recording's own pace are not gaps:\n{signal}"
        );
        let bands = screen(&mut app, Tab::Bands);
        for band in ["│ B1 ", "│ B3 "] {
            assert!(
                bands
                    .lines()
                    .any(|l| l.starts_with(band) && l.contains('█')),
                "Bands shows no served time for {band:?}:\n{bands}"
            );
        }
        assert!(bands.contains("PCC"), "{bands}");
    }

    /// The tab over a synthetic session: `demo_history` fills the ring the tab
    /// reads, and its newest read is the right edge of the strip.
    fn align_screen(w: u16, h: u16, samples: usize) -> Vec<String> {
        let mut app = fixture_app();
        app.tab = Tab::Align;
        app.demo_history(samples);
        panel_rows(w, h, |f, a| align_body(f, a, &app))
    }

    /// The tab over the designed sweep, cut at a row prefix: one phase of the
    /// search per frame. A fresh App each time, so no earlier phase can reach
    /// it through the view cache.
    fn sweep_screen(w: u16, h: u16, rows: usize) -> String {
        let mut all = crate::align::sweep_from_csv(SWEEP).expect("the fixture parses");
        all.truncate(rows);
        let mut app = fixture_app();
        app.tab = Tab::Align;
        app.set_align_samples(all);
        panel_rows(w, h, |f, a| align_body(f, a, &app)).join("\n")
    }

    const SWEEP: &str = include_str!("../../fixtures/align-sweep.csv");
    /// A window with a twelve second outage in the middle of it: the reads
    /// stop at 20 s and come back at 32 s, so the strip has to say that the
    /// modem answered nothing in between.
    const GAP: &str = include_str!("../../fixtures/align-gap.csv");

    /// The tab drawn into a panel whose inner area is `inner_w` by `inner_h`,
    /// one entry per row with the panel's own side borders taken off, so a
    /// test reads the text a zone prints rather than the frame around it.
    fn align_rows_of(app: &App, inner_w: usize, inner_h: usize) -> Vec<(AlignRow, String)> {
        let w = inner_w as u16 + 2;
        let h = inner_h as u16 + 2;
        panel_rows(w, h, |f, a| align_body(f, a, app))
            .into_iter()
            .map(|row| {
                let t = row.trim();
                let t = t.strip_prefix(['│', '┃']).unwrap_or(t);
                let t = t.strip_suffix(['│', '┃']).unwrap_or(t);
                (AlignRow::Fact, t.trim_end().to_string())
            })
            .collect()
    }

    /// The rows the tab draws for one sweep phase, as `align_rows_of` reads
    /// them.
    fn sweep_face(inner_w: usize, inner_h: usize, rows: usize) -> Vec<(AlignRow, String)> {
        let mut all = crate::align::sweep_from_csv(SWEEP).expect("the fixture parses");
        all.truncate(rows);
        let mut app = fixture_app();
        app.tab = Tab::Align;
        app.set_align_samples(all);
        align_rows_of(&app, inner_w, inner_h)
    }

    /// The reads row alone for one sweep phase at an inner width, with no
    /// time grid: the width rule of `reads_row` without a frame around it.
    fn sweep_reads(inner_w: usize, rows: usize) -> Vec<String> {
        let mut all = crate::align::sweep_from_csv(SWEEP).expect("the fixture parses");
        all.truncate(rows);
        let mut app = fixture_app();
        app.tab = Tab::Align;
        app.set_align_samples(all);
        super::reads_row(&app, inner_w, None)
    }

    /// The same frame as sweep_screen, one entry per terminal row, for tests
    /// that read a row rather than search the whole frame.
    fn sweep_lines(w: u16, h: u16, rows: usize) -> Vec<String> {
        sweep_screen(w, h, rows).lines().map(String::from).collect()
    }

    /// Every row of a frame that opens a box: the corners a zone starts on.
    fn zone_tops(rows: &[String]) -> Vec<&String> {
        rows.iter().filter(|r| r.starts_with(['┌', '┏'])).collect()
    }

    /// Whether a row is part of a box: its first cell is a border.
    fn boxed(row: &str) -> bool {
        row.starts_with(['│', '┃', '┌', '┏', '└', '┗'])
    }

    #[test]
    fn every_align_zone_has_a_title() {
        let rows = align_screen(200, 52, 480);
        let tops = zone_tops(&rows);
        for title in [
            "ALIGN VERDICT",
            "MEASUREMENT EVIDENCE",
            "SINR · now",
            "RSRP · now",
            "RSRQ · now",
            "SINR HISTORY",
            "SIGNAL STABILITY",
            "SERVING CELL",
            "CELLS SEEN",
        ] {
            assert!(
                tops.iter().any(|r| r.contains(title)),
                "no zone titled {title}: {}",
                rows.join("\n")
            );
        }
    }

    #[test]
    fn the_align_face_keeps_the_verdict_rows_and_adds_the_delta() {
        let rows = align_screen(120, 37, 480);
        let text = rows.join("\n");
        for word in [
            "IMPROVING",
            "previous → current",
            "hold ±3.6 dB",
            "peak this session",
        ] {
            assert!(text.contains(word), "{word}: {text}");
        }
        // The SINR card carries the move between the two windows; the RSRP and
        // RSRQ cards carry a median, because no window of theirs is compared.
        let cards = rows
            .iter()
            .position(|r| r.contains("SINR · now"))
            .expect("the cards");
        let card_rows = rows[cards..cards + 3].join("\n");
        assert!(card_rows.contains("Δ +"), "{card_rows}");
        assert!(card_rows.contains("median"), "{card_rows}");
    }

    #[test]
    fn the_align_face_degrades_in_a_fixed_order() {
        // CELLS SEEN goes first, then the stability row, then the cards; the
        // verdict and the strip are never dropped.
        let mut seen = Vec::new();
        for avail in super::ALIGN_MIN_H..=60 {
            let h = super::radio_zones(&super::ALIGN_ZONES, avail);
            let kept: Vec<bool> = h.iter().map(|z| *z > 0).collect();
            assert!(kept[0] && kept[2], "{avail}: {h:?}");
            assert!(
                !kept[4] || kept[3],
                "{avail}: cells kept without stability {h:?}"
            );
            assert!(
                !kept[3] || kept[1],
                "{avail}: stability kept without cards {h:?}"
            );
            assert_eq!(h.iter().sum::<u16>(), avail, "{avail}: {h:?}");
            for (z, rows) in h.iter().enumerate() {
                assert!(
                    *rows == 0 || *rows >= super::ALIGN_ZONES[z].min || z == 0 || z == 2,
                    "{avail}: zone {z} clipped below its minimum {h:?}"
                );
            }
            seen.push(kept);
        }
        // A taller body never drops a zone a shorter one kept.
        for pair in seen.windows(2) {
            for z in 0..5 {
                assert!(!pair[0][z] || pair[1][z], "{seen:?}");
            }
        }
        let short = align_screen(80, 21, 480).join("\n");
        assert!(!short.contains("CELLS SEEN"), "{short}");
        assert!(short.contains("SIGNAL STABILITY"), "{short}");
        let mid = align_screen(100, 27, 480).join("\n");
        assert!(mid.contains("CELLS SEEN"), "{mid}");
    }

    #[test]
    fn the_align_body_splits_into_two_columns() {
        for (w, h) in [(120, 37), (160, 42), (200, 52)] {
            let rows = align_screen(w, h, 480);
            let row_of = |title: &str| {
                rows.iter()
                    .find(|r| r.contains(title))
                    .unwrap_or_else(|| panic!("{title} at {w}x{h}: {}", rows.join("\n")))
            };
            assert!(
                row_of("ALIGN VERDICT").contains("MEASUREMENT EVIDENCE"),
                "{w}x{h}"
            );
            assert!(
                row_of("SIGNAL STABILITY").contains("SERVING CELL"),
                "{w}x{h}"
            );
            let cards = row_of("SINR · now");
            assert!(
                cards.contains("RSRP · now") && cards.contains("RSRQ · now"),
                "{cards}"
            );
        }
    }

    #[test]
    fn the_align_tab_matches_the_reference_rows() {
        // The body heights of the reference frames at 100x30 and 120x40.
        assert_eq!(
            super::radio_zones(&super::ALIGN_ZONES, 27),
            vec![7, 3, 8, 4, 5]
        );
        assert_eq!(
            super::radio_zones(&super::ALIGN_ZONES, 37),
            vec![7, 4, 11, 7, 8]
        );
        let rows = align_screen(120, 37, 480);
        assert!(rows[0].starts_with('┏'), "{}", rows[0]);
        assert!(rows[0].contains("ALIGN VERDICT"), "{}", rows[0]);
        let tops: Vec<usize> = rows
            .iter()
            .enumerate()
            .filter(|(_, r)| r.starts_with(['┌', '┏']))
            .map(|(i, _)| i)
            .collect();
        assert_eq!(tops, vec![0, 7, 11, 22, 29], "{}", rows.join("\n"));
    }

    #[test]
    fn the_zone_gap_tier_starts_where_it_costs_no_zone() {
        // Design A spends no row on a gap: the zones tile the body, and the
        // last one closes on its bottom row at every height.
        for h in [super::ALIGN_MIN_H, 21, 27, 37, 42, 52] {
            let rows = align_screen(120, h, 480);
            assert_eq!(rows.len(), usize::from(h));
            let last = rows.last().expect("a bottom row");
            assert!(last.starts_with(['└', '┗']), "{h}: {}", rows.join("\n"));
            assert!(rows.iter().all(|r| boxed(r)), "{h}: {}", rows.join("\n"));
        }
    }

    #[test]
    fn a_tall_align_face_separates_its_zones() {
        let rows = align_screen(200, 52, 480);
        assert_eq!(zone_tops(&rows).len(), 5, "{}", rows.join("\n"));
        // Each zone closes before the next opens, so no zone shares a border.
        for (i, r) in rows.iter().enumerate().skip(1) {
            if r.starts_with(['┌', '┏']) {
                assert!(rows[i - 1].starts_with(['└', '┗']), "{}", rows[i - 1]);
            }
        }
    }

    #[test]
    fn surplus_height_grows_the_strip() {
        let want: u16 = super::ALIGN_ZONES.iter().map(|z| z.want).sum();
        for avail in want..=80 {
            let h = super::radio_zones(&super::ALIGN_ZONES, avail);
            for (z, rows) in h.iter().enumerate() {
                if z == 2 {
                    assert_eq!(*rows, avail - (want - super::ALIGN_ZONES[2].want), "{h:?}");
                } else {
                    assert_eq!(*rows, super::ALIGN_ZONES[z].want, "{avail}: {h:?}");
                }
            }
        }
    }

    #[test]
    fn the_cell_ledger_lists_first_seen_reads_and_best() {
        let now = 1_700_100_000;
        let app = ledger_app(vec![fixture_cell("B1", 100, Some(100), 14, now - 30)]);
        let sig = app.snap.as_ref().expect("the fixture").signal.clone();
        let wide =
            super::ledger_table_rows(&app, &sig, Some(100), now, 10, super::ALIGN_LEDGER_WIDE_W);
        for column in ["best sinr", "last seen", "first seen", "reads"] {
            assert!(wide[0].contains(column), "{column}: {}", wide[0]);
        }
        assert!(wide[1].contains("14"), "best sinr: {}", wide[1]);
        assert!(wide[1].trim_end().ends_with("12"), "reads: {}", wide[1]);
        let narrow = super::ledger_table_rows(
            &app,
            &sig,
            Some(100),
            now,
            10,
            super::ALIGN_LEDGER_WIDE_W - 1,
        );
        assert!(!narrow[0].contains("first seen"), "{}", narrow[0]);
        assert!(narrow[0].contains("best sinr"), "{}", narrow[0]);
    }

    #[test]
    fn the_two_columns_end_on_the_frame_bottom() {
        // A row of side by side boxes closes every box on the same row.
        let rows = align_screen(120, 37, 480);
        let shared: Vec<&String> = rows
            .iter()
            .filter(|r| r.contains("┘ └") || r.contains("┛ └"))
            .collect();
        assert_eq!(
            shared.len(),
            3,
            "verdict, cards and stability rows: {}",
            rows.join("\n")
        );
        assert!(rows.last().expect("bottom").starts_with('└'));
    }

    #[test]
    fn a_tall_panel_boxes_each_zone() {
        let rows = align_screen(120, 52, 480);
        assert!(rows.iter().all(|r| boxed(r)), "{}", rows.join("\n"));
        assert!(rows.iter().all(|r| r.chars().count() == 120));
        for r in &rows {
            let last = r.chars().last().expect("a cell");
            assert!(['│', '┃', '┐', '┓', '┘', '┛'].contains(&last), "{r}");
        }
    }

    #[test]
    fn a_narrow_tall_panel_keeps_each_zone_boxed() {
        let rows = align_screen(super::ALIGN_MIN_W, 40, 480);
        assert!(rows.iter().all(|r| boxed(r)), "{}", rows.join("\n"));
        let text = rows.join("\n");
        assert!(text.contains("MEASUREMENT EVIDENCE"), "{text}");
        assert!(text.contains("SINR HISTORY"), "{text}");
    }

    #[test]
    fn the_split_body_draws_its_divider() {
        // The verdict is the one thick box; a space column divides it from
        // the evidence beside it.
        let rows = align_screen(120, 37, 480);
        let text = rows.join("\n");
        assert_eq!(text.matches('┏').count(), 1, "{text}");
        assert!(rows[0].contains("┓ ┌"), "{}", rows[0]);
        assert!(rows[6].contains("┛ └"), "{}", rows[6]);
    }

    #[test]
    fn the_cell_name_sits_on_the_first_box() {
        // The evidence beside the verdict names the cell its windows came
        // from, so the verdict is never read apart from its cell.
        let rows = align_screen(120, 37, 480);
        let first = rows[..7].join("\n");
        assert!(
            first.contains("same cell") && first.contains("481"),
            "{first}"
        );
    }

    #[test]
    fn the_empty_ledger_keeps_its_reason_in_a_boxed_column() {
        let rows = align_screen(120, 37, 480);
        let row = rows
            .iter()
            .find(|r| r.contains("no cell on file yet"))
            .unwrap_or_else(|| panic!("{}", rows.join("\n")));
        assert!(row.starts_with('│') && row.ends_with('│'), "{row}");
    }

    #[test]
    fn the_decision_panels_draw_a_thick_border() {
        let app = fixture_app();
        let rows = panel_rows(30, 4, |f, a| {
            f.render_widget(super::decision_panel("VERDICT".into(), &app.theme), a)
        });
        assert!(
            rows[0].starts_with('┏') && rows[0].ends_with('┓'),
            "{}",
            rows[0]
        );
        assert!(
            rows[1].starts_with('┃') && rows[1].ends_with('┃'),
            "{}",
            rows[1]
        );
        assert!(
            rows[3].starts_with('┗') && rows[3].ends_with('┛'),
            "{}",
            rows[3]
        );
        // The thick box is the verdict's alone on the Align tab.
        let align = align_screen(120, 37, 480);
        let thick = align
            .iter()
            .find(|r| r.starts_with('┏'))
            .expect("a thick box");
        assert!(thick.contains("ALIGN VERDICT"), "{thick}");
    }

    /// The overlay carries what each radio tab leaves out, and the shared
    /// sections in one order: statistics, events, quality counts, sources.
    #[test]
    fn the_radio_details_carry_what_each_tab_leaves_out() {
        let mut app = fixture_app();
        app.demo_history(480);
        let own = [
            (Tab::Align, vec!["CELLS SEEN"]),
            (Tab::Signal, vec![]),
            (
                Tab::Bands,
                vec!["PRESETS", "MASK", "WRITE LOG", "RSRP · newest reads"],
            ),
        ];
        for (tab, heads) in own {
            app.tab = tab;
            let d = super::radio_details(&app, 116);
            let names: Vec<&str> = d.sections.iter().map(|(h, _)| h.as_str()).collect();
            for (i, head) in heads.iter().enumerate() {
                assert!(names[i].starts_with(head), "{tab:?}: {names:?}");
            }
            let shared: Vec<&str> = names[heads.len()..]
                .iter()
                .map(|h| h.split(" · ").next().unwrap_or(h))
                .collect();
            assert_eq!(
                shared,
                [
                    "RADIO STATISTICS",
                    "RADIO EVENTS",
                    crate::radio::SAMPLES_BY_QUALITY,
                    "FIELD SOURCES"
                ],
                "{tab:?}"
            );
            assert!(d.title.contains("read only"), "{}", d.title);
        }
        app.tab = Tab::Signal;
        app.radio_details = true;
        let text = crate::ui::render_to_string(&app, 120, 40);
        assert!(
            text.contains("RADIO DETAILS · SIGNAL · read only"),
            "{text}"
        );
        assert!(
            text.contains("SPEED"),
            "Signal carries the SPEED panel:\n{text}"
        );
        assert!(text.contains("d or Esc closes"), "{text}");
        // The overlay leaves the header and the status bar in view.
        let rows: Vec<&str> = text.lines().collect();
        assert!(!rows[0].contains("RADIO DETAILS"));
        assert!(rows[1].contains("RADIO DETAILS"));
        app.tab = Tab::Align;
        let small = crate::ui::render_to_string(&app, 80, 24);
        assert!(
            small.contains("CELLS SEEN"),
            "the cells 80x24 drops are here:\n{small}"
        );
    }

    /// The overlay holds the keys at any size the app draws, so it is never
    /// invisible: a screen too small for the panel names the way out, and a
    /// narrow one wraps its rows instead of cutting their ends.
    #[test]
    fn the_radio_details_wrap_and_never_vanish() {
        let mut app = fixture_app();
        app.demo_history(480);
        app.radio_details = true;
        for tab in [Tab::Align, Tab::Signal, Tab::Bands] {
            app.tab = tab;
            for (w, h) in [(24u16, 24u16), (28, 24), (80, 7)] {
                let text = crate::ui::render_to_string(&app, w, h);
                assert!(
                    text.contains("closes"),
                    "{tab:?} at {w}x{h} says how to close:\n{text}"
                );
            }
        }
        app.tab = Tab::Bands;
        app.radio_details_off = u16::MAX;
        let text = crate::ui::render_to_string(&app, 40, 40);
        assert!(
            text.contains("/api/net/net-mode-list"),
            "the last source is whole at 40 columns:\n{text}"
        );
        assert!(
            text.contains("nothing here writes") || text.contains("read only"),
            "the footer keeps its point:\n{text}"
        );
        let text = crate::ui::render_to_string(&app, 30, 40);
        assert!(text.contains("d/Esc closes"), "{text}");
    }

    #[test]
    fn the_align_tab_keeps_design_a_at_every_size() {
        let mut app = fixture_app();
        app.tab = Tab::Align;
        app.demo_history(480);
        for (w, h) in [(80, 24), (100, 30), (120, 40), (160, 45), (200, 55)] {
            let text = crate::ui::render_to_string(&app, w, h);
            let rows: Vec<&str> = text.lines().collect();
            for title in [
                "ALIGN VERDICT",
                "MEASUREMENT EVIDENCE",
                "SINR HISTORY",
                "SIGNAL STABILITY",
            ] {
                assert!(text.contains(title), "{title} at {w}x{h}:\n{text}");
            }
            assert_eq!(text.contains("CELLS SEEN"), w > 80, "{w}x{h}:\n{text}");
            assert!(
                rows.iter().all(|r| r.chars().count() <= usize::from(w)),
                "{w}x{h}"
            );
            // Design A at every width: the strip spans the body, no panel
            // stands beside it.
            let strip = rows
                .iter()
                .find(|r| r.contains("SINR HISTORY"))
                .expect("the strip title");
            assert!(strip.starts_with('┌') && strip.ends_with('┐'), "{strip}");
            assert_eq!(strip.matches('┌').count(), 1, "{strip}");
        }
    }

    #[test]
    fn the_sweep_phases_render_their_own_arrows() {
        let steady = sweep_screen(100, 30, 15);
        assert!(steady.contains("HOLD HERE"), "{steady}");
        assert!(!steady.contains("IMPROVING"), "{steady}");
        assert!(!steady.contains("DEGRADING"), "{steady}");
        assert!(!steady.contains("peak cleared"), "{steady}");

        let rising = sweep_screen(100, 30, 22);
        assert!(rising.contains("IMPROVING"), "{rising}");
        assert!(rising.contains('▲'), "{rising}");
        assert!(!rising.contains("DEGRADING"), "{rising}");

        let falling = sweep_screen(100, 30, 46);
        assert!(falling.contains("DEGRADING"), "{falling}");
        assert!(falling.contains('▼'), "{falling}");
        assert!(!falling.contains("IMPROVING"), "{falling}");
    }

    #[test]
    fn the_sweep_phases_name_the_peak_and_its_cell() {
        // The cell is named once, in the title; the peak row carries the value
        // and its age and no longer repeats the cell.
        let plateau = sweep_screen(100, 30, 35);
        assert!(plateau.contains("peak this session 12.0 dB"), "{plateau}");
        assert!(plateau.contains("pci 100"), "{plateau}");
        assert!(!plateau.contains("peak cleared"), "{plateau}");
        let peak_row = plateau
            .lines()
            .find(|l| l.contains("peak this session"))
            .expect("the peak row");
        assert!(
            !peak_row.contains("pci"),
            "the peak row keeps no cell of its own: {peak_row}"
        );

        // Two rows into the new cell's comparison window: before that the
        // window it is compared against holds a single read.
        let changed = sweep_screen(100, 30, 56);
        assert!(changed.contains("peak this session 2.0 dB"), "{changed}");
        assert!(changed.contains("pci 200"), "{changed}");
        assert!(
            changed.contains("peak cleared at the cell change"),
            "{changed}"
        );
        assert!(!changed.contains("peak this session 12.0 dB"), "{changed}");
        // The note is indented under the state word, so it reads as a remark
        // on the verdict rather than as a verdict row of its own.
        let note = changed
            .lines()
            .find(|l| l.contains("peak cleared at the cell change"))
            .expect("the cleared note");
        let indent = note
            .trim_start_matches(['│', '┃'])
            .chars()
            .take_while(|c| *c == ' ')
            .count();
        assert!(indent >= 4, "the note sits under the state word: {note}");
    }

    #[test]
    fn the_align_tab_names_all_four_states() {
        let states = [
            (3usize, "NOT COMPARABLE YET"),
            (22, "IMPROVING"),
            (35, "HOLD HERE"),
            (46, "DEGRADING"),
        ];
        let every = ["NOT COMPARABLE YET", "IMPROVING", "HOLD HERE", "DEGRADING"];
        for (rows, word) in states {
            let screen = sweep_screen(100, 30, rows);
            assert!(
                screen.contains(word),
                "row {rows} must say {word}: {screen}"
            );
            for other in every {
                if other != word {
                    assert!(
                        !screen.contains(other),
                        "row {rows} must not say {other} as well: {screen}"
                    );
                }
            }
        }

        // The partial window names what is missing and how much has arrived.
        let partial = sweep_screen(100, 30, 3);
        assert!(partial.contains("no 15 s before it yet"), "{partial}");
        assert!(partial.contains("s so far"), "{partial}");
    }

    #[test]
    fn the_context_rows_survive_a_narrow_panel() {
        // The readings sit in their own cards at every width, so a narrow
        // panel never trades one of them for another.
        for (w, h) in [(120, 34), (80, 24), (60, 16)] {
            let screen = sweep_screen(w, h, 35);
            for value in ["8.0 dB", "-95 dBm", "-6 dB"] {
                assert!(screen.contains(value), "{w}x{h} lost {value}: {screen}");
            }
            let row = screen
                .lines()
                .find(|l| l.contains("-95 dBm"))
                .expect("the card row");
            let (rsrp, rest) = row.split_once("-95 dBm").expect("the RSRP card");
            assert!(
                rsrp.contains('│') && rest.contains("│ │"),
                "{w}x{h}: RSRP sits in a card of its own: {row}"
            );
            assert!(screen.contains("HOLD HERE"), "{w}x{h}: {screen}");
            assert!(screen.contains("┤ now"), "{w}x{h}: {screen}");
        }
        // Wide enough, the serving cell panel names the readings with their
        // meaning on one row and keeps CQI on the cell row.
        let wide = sweep_screen(120, 34, 35);
        let shared = wide
            .lines()
            .find(|l| l.contains("RSRP -95 dBm"))
            .expect("the context row");
        assert!(shared.contains("RSRQ -6 dB"), "{shared}");
        assert!(wide.contains("CQI 11"), "{wide}");
    }

    fn braille_ink(line: &str) -> bool {
        line.chars().any(|c| ('\u{2800}'..='\u{28ff}').contains(&c))
    }

    /// The block the Align strip draws with, low level first.
    const BAR_GLYPHS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

    /// The ink of the strip block, bottom row last and every label removed, so
    /// column N is the same moment in every row of the block. The block starts
    /// under the strip's title and ends at its time axis.
    fn strip_block(rows: &[String]) -> Vec<String> {
        let title = rows
            .iter()
            .position(|r| r.contains("SINR HISTORY"))
            .expect("the strip title");
        let prefix = super::ALIGN_STRIP_LABEL_W;
        let mut block: Vec<String> = Vec::new();
        for row in rows[title + 1..].iter() {
            // The panel border, then the zone box's own border when the face
            // is boxed: neither is part of the strip.
            let inner: String = row
                .chars()
                .skip(1)
                .collect::<String>()
                .trim_start_matches('\u{2502}')
                .trim_end_matches('\u{2502}')
                .to_string();
            let glyph = inner.chars().nth(prefix - 1);
            let head: String = inner.chars().take(super::ALIGN_STRIP_HEAD_W).collect();
            let ink = if let Some(rest) = inner.strip_prefix("30 s ") {
                // The shape without an axis names its ends in time on the
                // floor row itself.
                rest.split(" \u{2524} now")
                    .next()
                    .unwrap_or(rest)
                    .to_string()
            } else if inner.starts_with(' ') && matches!(glyph, Some('\u{2524}') | Some('\u{2502}'))
            {
                // A row of the scaled shape: a dB label, then its end glyph.
                inner.chars().skip(prefix).collect()
            } else if head.chars().all(|c| c == ' ')
                && inner.chars().any(|c| BAR_GLYPHS.contains(&c))
                && !inner.chars().any(char::is_alphanumeric)
            {
                // A row above the floor in the shape without an axis.
                inner.chars().skip(super::ALIGN_STRIP_HEAD_W).collect()
            } else {
                break;
            };
            block.push(ink);
        }
        block
    }

    /// How tall each column of a strip block stands, in levels, counted from
    /// the bottom row: eight levels per row of the block.
    fn column_heights(block: &[String]) -> Vec<usize> {
        let width = block
            .iter()
            .map(|r| r.chars().count())
            .min()
            .unwrap_or_default();
        let mut out = Vec::new();
        for col in 0..width {
            let mut total = 0usize;
            for (up, row) in block.iter().rev().enumerate() {
                let c = row.chars().nth(col).unwrap_or(' ');
                if let Some(level) = BAR_GLYPHS.iter().position(|g| *g == c) {
                    total = up * 8 + level + 1;
                }
            }
            if total > 0 {
                out.push(total);
            }
        }
        out
    }

    /// The row that names the newest read: the time axis under a tall block,
    /// or the single ink row of a short one.
    fn bars_in(rows: &[String]) -> &String {
        rows.iter()
            .find(|r| r.contains("┤ now"))
            .expect("the strip row")
    }

    #[test]
    fn the_align_tab_leads_with_its_average_and_names_its_facts() {
        let rows = sweep_lines(120, 34, 35);
        let screen = rows.join("\n");
        assert!(screen.contains("previous → current"), "{screen}");
        assert!(screen.contains("reads"), "{screen}");
        assert!(screen.contains("hold ±3.6 dB"), "{screen}");
        assert!(screen.contains("peak this session"), "{screen}");
        assert!(screen.contains("RSRP"), "{screen}");
        assert!(screen.contains("RSRQ"), "{screen}");
        assert!(screen.contains("earfcn"), "{screen}");
        // The state row is the first row of the verdict panel: the word and
        // the average with its unit, and the two windows directly under it.
        let at = rows
            .iter()
            .position(|r| r.contains("HOLD HERE"))
            .expect("the state row");
        assert!(rows[at - 1].contains("ALIGN VERDICT"), "{}", rows[at - 1]);
        assert!(rows[at].contains("12.0 dB · SINR average"), "{}", rows[at]);
        assert!(
            rows[at + 1].contains("SINR 12.0 → 12.0 dB"),
            "the windows under the state: {}",
            rows[at + 1]
        );
    }

    /// Where the marker sits on the axis, counted from the axis's first cell,
    /// and the word beside it. None when the row draws no marker.
    fn gauge_at(
        average: Option<f64>,
        previous: Option<f64>,
        direction: Direction,
    ) -> (Option<usize>, String) {
        let view = AlignView {
            average,
            previous,
            direction,
            peak: None,
            cleared_at: None,
            newest_ms: 60_000,
            window_reads: 6,
            covered_ms: 15_000,
            held_ms: 4_000,
            prev_pci: None,
        };
        let rows = hold_band_rows(&view, 118);
        let chars: Vec<char> = rows[0].chars().collect();
        let start = chars
            .iter()
            .position(|c| ['├', '─', '┼', '◆'].contains(c))
            .expect("the axis");
        let at = chars.iter().position(|c| *c == '◆').map(|i| i - start);
        // The move and its word sit on the row under the axis, so a window with
        // nothing to compare has no second row at all.
        let word = rows
            .get(1)
            .and_then(|row| {
                row.trim()
                    .split_once(' ')
                    .map(|(_, tail)| tail.trim().to_string())
            })
            .unwrap_or_default();
        (at, word)
    }

    /// The cells the two labels around the hold band axis take.
    fn gauge_labels() -> usize {
        let band = crate::align::SINR_DEADBAND_DB;
        format!("-{band:.1} ").chars().count() + format!(" +{band:.1} dB").chars().count()
    }

    /// The span `gauge_at` measures on.
    fn gauge_span() -> usize {
        hold_band_span(118, gauge_labels())
    }

    #[test]
    fn the_gauge_places_the_delta_inside_the_band() {
        // A move of nothing sits on the middle cell of an odd span, so zero is
        // a position and not a rounding.
        let (at, word) = gauge_at(Some(9.0), Some(9.0), Direction::Steady);
        let last = gauge_span() - 1;
        assert_eq!(at, Some(last / 2), "{word}");
        assert_eq!(word, "inside the band");

        // Half the band to the good side lands halfway to the right end.
        let band = crate::align::SINR_DEADBAND_DB;
        let (at, word) = gauge_at(Some(9.0 + band / 2.0), Some(9.0), Direction::Steady);
        assert_eq!(at, Some(last * 3 / 4), "{word}");
        assert_eq!(word, "inside the band");

        let (at, word) = gauge_at(Some(9.0 - band / 2.0), Some(9.0), Direction::Steady);
        assert_eq!(at, Some(last / 4), "{word}");
        assert_eq!(word, "inside the band");

        // A window with nothing to compare claims no position at all.
        let (at, word) = gauge_at(Some(9.0), None, Direction::NotComparable);
        assert_eq!(at, None, "{word}");
        assert_eq!(word, "");
    }

    #[test]
    fn the_gauge_pins_a_delta_past_the_band_at_its_end() {
        let (at, word) = gauge_at(Some(20.0), Some(2.0), Direction::Rising);
        assert_eq!(at, Some(gauge_span() - 1), "{word}");
        assert_eq!(word, "above the band");

        let (at, word) = gauge_at(Some(2.0), Some(20.0), Direction::Falling);
        assert_eq!(at, Some(0), "{word}");
        assert_eq!(word, "below the band");

        // The row is a row: a move of eighty decibels cannot widen it.
        let view = AlignView {
            average: Some(80.0),
            previous: Some(0.0),
            direction: Direction::Rising,
            peak: None,
            cleared_at: None,
            newest_ms: 60_000,
            window_reads: 6,
            covered_ms: 15_000,
            held_ms: 4_000,
            prev_pci: None,
        };
        let rows = hold_band_rows(&view, 60);
        assert_eq!(rows.len(), 2, "{rows:?}");
        for row in &rows {
            assert!(row.chars().count() <= 60, "{row}");
        }
        assert_eq!(rows[0].matches('◆').count(), 1, "{rows:?}");
    }

    #[test]
    fn the_hold_band_fills_its_zone() {
        let steady = AlignView {
            average: Some(9.0),
            previous: Some(9.0),
            direction: Direction::Steady,
            peak: None,
            cleared_at: None,
            newest_ms: 60_000,
            window_reads: 6,
            covered_ms: 15_000,
            held_ms: 4_000,
            prev_pci: None,
        };
        let labels = gauge_labels();
        // An odd room fills the zone to its last cell; an even room gives one
        // cell up to keep the span odd.
        for (inner_w, row_w) in [
            (60, 60),
            (68, 68),
            (78, 78),
            (116, 116),
            (117, 116),
            (118, 118),
        ] {
            let span = hold_band_span(inner_w, labels);
            assert_eq!(span % 2, 1, "span {span} at {inner_w}");
            let rows = hold_band_rows(&steady, inner_w);
            assert_eq!(rows[0].chars().count(), row_w, "{inner_w}: {}", rows[0]);
            assert!(rows[0].ends_with(" dB"), "{inner_w}: {}", rows[0]);
            let chars: Vec<char> = rows[0].chars().collect();
            let start = chars
                .iter()
                .position(|c| *c == '├')
                .expect("the axis start");
            let end = chars.iter().position(|c| *c == '┤').expect("the axis end");
            assert_eq!(end - start + 1, span, "{inner_w}: {}", rows[0]);
            // A move of nothing sits on the middle cell, the one the tick marks.
            let marker = chars.iter().position(|c| *c == '◆').expect("the marker");
            assert_eq!(marker - start, (span - 1) / 2, "{inner_w}: {}", rows[0]);
        }
        assert_eq!(hold_band_span(117, labels), 95);
        // A zone narrower than any frame draws keeps the fewest cells.
        assert_eq!(hold_band_span(30, labels), GAUGE_SPAN);
    }

    #[test]
    fn the_reads_row_prints_the_newest_values_newest_last() {
        let face = sweep_face(118, 44, 46);
        let row = face
            .iter()
            .map(|(_, t)| t.clone())
            .find(|t| t.contains('*'))
            .expect("the reads row");
        let values: Vec<f64> = row
            .replace('*', "")
            .split_whitespace()
            .map(|c| c.parse::<f64>().expect("a number per cell"))
            .collect();
        assert_eq!(values.len(), 8, "eight values at this width: {row}");
        // Every cell carries one decimal, and the row is as wide as the rule
        // says rather than as wide as the numbers happen to be.
        for cell in row.trim_start().replace('*', "").split(' ') {
            if !cell.is_empty() {
                assert!(cell.contains('.'), "one decimal per value: {row}");
            }
        }
        assert!(
            row.trim_end().ends_with('*'),
            "the newest read is the marked one, on the right: {row}"
        );

        // The last eight of the sweep, in the order the strip reads.
        let all = crate::align::sweep_from_csv(SWEEP).expect("the fixture parses");
        let tail: Vec<f64> = all[..46]
            .iter()
            .rev()
            .take(8)
            .rev()
            .map(|s| (s.sinr_db * 10.0).round() / 10.0)
            .collect();
        assert_eq!(values, tail, "{row}");

        // A narrow panel drops the oldest values rather than cutting one in
        // half, and a panel too narrow for three drops the row.
        let narrow = sweep_reads(38, 46)
            .into_iter()
            .find(|t| t.contains('*'))
            .expect("the reads row at 38");
        assert_eq!(
            narrow.replace('*', "").split_whitespace().count(),
            5,
            "{narrow}"
        );
        assert!(narrow.chars().count() <= 38, "{narrow}");
        assert!(
            !sweep_reads(24, 46).iter().any(|t| t.contains('*')),
            "no room for three values, so no row"
        );
    }

    #[test]
    fn the_reads_row_says_so_when_there_is_one_read() {
        let face = sweep_face(118, 44, 1);
        let row = face
            .iter()
            .map(|(_, t)| t.clone())
            .find(|t| t.contains('*'))
            .expect("the reads row");
        assert_eq!(
            row.replace('*', "")
                .replace("one read so far ·", "")
                .split_whitespace()
                .count(),
            1,
            "one read is printed as one value, not padded: {row}"
        );
        // The note stands to the left of the value, because the value sits
        // under the newest moment, against the right end of the strip.
        assert!(row.trim_end().ends_with("one read so far · 2.0*"), "{row}");
    }

    /// A synthetic cell, as the store would have kept it: no reading from this
    /// machine's own catalog ever reaches a test.
    fn fixture_cell(band: &str, pci: u16, earfcn: Option<u32>, sinr: i32, last: u64) -> CellRecord {
        CellRecord {
            band: band.to_string(),
            pci,
            earfcn_dl: earfcn,
            earfcn_ul: None,
            tac: None,
            first_seen: 1_700_000_000,
            last_seen: last,
            rows: 12,
            best_sinr: Some(sinr),
            best_sinr_at: Some(last),
            earfcn_unknown: earfcn.is_none(),
        }
    }

    fn ledger_app(cells: Vec<CellRecord>) -> App {
        let mut all = crate::align::sweep_from_csv(SWEEP).expect("the fixture parses");
        all.truncate(46);
        let mut app = fixture_app();
        app.tab = Tab::Align;
        app.set_align_samples(all);
        app.cells_seen = cells;
        app
    }

    #[test]
    fn the_ledger_names_the_cells_it_has_seen() {
        let now = 1_700_100_000;
        let app = ledger_app(vec![
            fixture_cell("B1", 100, Some(100), 14, now - 30),
            fixture_cell("B3", 221, Some(1300), -2, now - 7200),
            fixture_cell("B7", 55, None, 9, now - 400_000),
        ]);
        let sig = app
            .snap
            .as_ref()
            .expect("the fixture snapshot")
            .signal
            .clone();
        let rows = super::ledger_table_rows(&app, &sig, Some(100), now, 10, 80);
        assert_eq!(rows.len(), 4, "a header and three cells: {rows:?}");
        assert!(rows[0].contains("band"), "{}", rows[0]);
        assert!(rows[0].contains("pci"), "{}", rows[0]);
        assert!(rows[0].contains("best sinr"), "{}", rows[0]);
        assert!(rows[0].contains("last seen"), "{}", rows[0]);

        // The serving cell is the one the samples name, matched on the carrier
        // and the PCI together rather than the PCI alone.
        assert!(rows[1].contains('\u{25b8}'), "{}", rows[1]);
        assert!(rows[1].contains("B1"), "{}", rows[1]);
        assert!(rows[1].contains("14 dB"), "{}", rows[1]);
        assert!(rows[1].contains("30 s ago"), "{}", rows[1]);
        assert!(!rows[2].contains('\u{25b8}'), "{}", rows[2]);
        assert!(rows[2].contains("2 h ago"), "{}", rows[2]);
        assert!(rows[3].contains("4 d ago"), "{}", rows[3]);
        // A cell whose firmware gave no carrier still prints, with a dash.
        assert!(rows[3].contains(" - "), "{}", rows[3]);

        // A PCI alone does not name a cell: the same 221 read on the snapshot's
        // own carrier is not the B3 row, so nothing is marked.
        let elsewhere = super::ledger_table_rows(&app, &sig, Some(221), now, 10, 80);
        assert!(
            !elsewhere.iter().any(|r| r.contains('\u{25b8}')),
            "{elsewhere:?}"
        );

        // The unix stamps go through the ledger's own formatter: the align
        // ring's monotonic ages never reach this table.
        assert_eq!(super::unix_age_text(now, now + 5), "now");
        assert_eq!(super::unix_age_text(now, now - 89), "89 s ago");
        assert_eq!(super::unix_age_text(now, now - 90), "1 m ago");
        assert_eq!(super::unix_age_text(now, now - 5400), "1 h ago");
        assert_eq!(super::unix_age_text(now, now - 172_800), "2 d ago");
    }

    #[test]
    fn an_empty_ledger_says_it_is_empty() {
        let app = ledger_app(Vec::new());
        let sig = app
            .snap
            .as_ref()
            .expect("the fixture snapshot")
            .signal
            .clone();
        let rows = super::ledger_table_rows(&app, &sig, Some(100), 1_700_100_000, 10, 80);
        assert_eq!(rows.len(), 2, "{rows:?}");
        assert!(rows[1].contains("no cell on file yet"), "{}", rows[1]);
        for row in &rows {
            assert!(
                !row.contains('0'),
                "no zeroes for a store nobody wrote yet: {row}"
            );
        }

        // Too few rows for a table is no table, not a cut one.
        for rows in 0..super::ALIGN_LEDGER_MIN_ROWS {
            assert!(
                super::ledger_table_rows(&app, &sig, Some(100), 1_700_100_000, rows, 80).is_empty(),
                "{rows} rows is not a table"
            );
        }
    }

    #[test]
    fn the_ledger_never_reads_a_file_while_rendering() {
        // A fresh app has read nothing, and drawing the tab does not change
        // that: the table renders the field the start-up read filled, so a
        // frame opens no catalog and a test never touches the owner's own.
        let app = ledger_app(Vec::new());
        assert!(app.cells_seen.is_empty());
        let before = sweep_face(118, 44, 46);
        assert!(
            before
                .iter()
                .any(|(_, t)| t.contains("no cell on file yet")),
            "{before:?}"
        );
        let app = ledger_app(vec![fixture_cell("B20", 7, Some(6300), 3, 1_700_099_000)]);
        let face = align_rows_of(&app, 118, 44);
        assert!(
            face.iter().any(|(_, t)| t.contains("B20")),
            "the assigned record is what the frame draws: {face:?}"
        );
        assert!(app.cells_seen.len() == 1, "rendering added no record");
    }

    #[test]
    fn the_ledger_caps_its_rows_and_says_how_many_are_left() {
        let now = 1_700_100_000;
        let cells: Vec<CellRecord> = (0..crate::cells::CELL_CAP)
            .map(|i| fixture_cell("B1", i as u16, Some(100 + i as u32), 10, now - i as u64))
            .collect();
        let app = ledger_app(cells);
        let sig = app
            .snap
            .as_ref()
            .expect("the fixture snapshot")
            .signal
            .clone();
        let rows = super::ledger_table_rows(&app, &sig, Some(0), now, 6, 80);
        assert_eq!(rows.len(), 6, "the budget is the cap: {rows:?}");
        let last = rows.last().expect("the remainder line");
        assert!(last.contains("60 more on file"), "{last}");
        assert!(last.contains("no room at this height"), "{last}");

        // Given the height for all of them, nothing is left to announce.
        let rows = super::ledger_table_rows(&app, &sig, Some(0), now, 80, 80);
        assert_eq!(rows.len(), crate::cells::CELL_CAP + 1, "{}", rows.len());
        assert!(
            !rows.iter().any(|r| r.contains("more on file")),
            "nothing was left out"
        );

        // The tab itself never draws past its panel: its last zone closes on
        // the panel's last row.
        let face = sweep_lines(118, 39, 46);
        let last = face.last().expect("the bottom row");
        assert!(last.starts_with(['└', '┗']), "{last}");
    }

    #[test]
    fn the_average_carries_its_unit() {
        let rows = sweep_lines(120, 34, 22);
        let state = rows
            .iter()
            .find(|r| r.contains("IMPROVING"))
            .expect("the state row");
        assert!(
            state.contains("7.5 dB"),
            "the average is printed with its unit: {state}"
        );
    }

    #[test]
    fn the_poor_average_is_named_poor() {
        let poor = sweep_screen(120, 34, 3);
        assert!(poor.contains("SINR average · poor"), "{poor}");
        let fair = sweep_screen(120, 34, 35);
        assert!(fair.contains("SINR average · fair"), "{fair}");
    }

    #[test]
    fn the_footer_names_the_three_groups() {
        let screen = sweep_screen(120, 34, 35);
        assert!(screen.contains("RSRP -95 dBm · enough"), "{screen}");
        assert!(screen.contains("RSRQ -6 dB · cell load"), "{screen}");
        assert!(screen.contains("TM[4] · CQI 11"), "{screen}");

        // The verdict comes from the advisor's own threshold, not a new table.
        let mut app = fixture_app();
        app.tab = Tab::Align;
        app.demo_history(120);
        if let Some(snap) = app.snap.as_mut() {
            snap.signal.rsrp_dbm = Some(-110.0);
        }
        let weak = panel_rows(120, 34, |f, a| align_body(f, a, &app)).join("\n");
        assert!(weak.contains("RSRP -110 dBm · poor"), "{weak}");
        assert!(!weak.contains("· enough"), "{weak}");
    }

    #[test]
    fn the_strip_is_labelled_at_both_ends() {
        let rows = sweep_lines(120, 34, 46);
        // The time axis names the start of the window, its middle and the
        // newest read, and nothing follows that last mark but the border.
        let axis = bars_in(&rows);
        assert!(
            axis.contains("30 s"),
            "the window starts at the left: {axis}"
        );
        assert!(axis.contains("15 s"), "the middle is marked: {axis}");
        let at = axis.find("┤ now").expect("the label on the right edge");
        let tail = axis[at + "┤ now".len()..].trim_end_matches('│');
        assert!(tail.trim().is_empty(), "the newest read is marked: {axis}");
        // The scale is named too: the two reads the ink is drawn against sit
        // at the top and the bottom of the block.
        let scale: Vec<&String> = rows.iter().filter(|r| r.contains(" dB ┤")).collect();
        assert_eq!(scale.len(), 2, "{scale:?}");
        let number = |row: &str| -> f64 {
            row.split(" dB ┤")
                .next()
                .and_then(|head| head.trim().split(' ').next_back().map(str::to_string))
                .and_then(|n| n.parse().ok())
                .expect("the dB number")
        };
        assert!(
            number(scale[0]) > number(scale[1]),
            "the high read labels the top row: {scale:?}"
        );
    }

    #[test]
    fn the_strip_draws_eight_levels_of_blocks() {
        let rows = sweep_lines(120, 34, 46);
        let block = strip_block(&rows);
        // The history zone is the one that grows, so a 34 row panel gives the
        // strip more than one row and never more than its zone holds.
        assert!(
            block.len() > 1 && block.len() < 34 - super::ALIGN_ZONES[2].min as usize,
            "{block:?}"
        );
        for row in &block {
            assert!(!braille_ink(row), "no braille in the align strip: {row}");
        }

        // The block is one bar chart as tall as the rows it was granted, so a
        // column's height is read across the block: eight levels per row.
        let heights = column_heights(&block);
        let mut seen: Vec<usize> = Vec::new();
        for h in &heights {
            if !seen.contains(h) {
                seen.push(*h);
            }
        }
        assert!(
            seen.len() >= 4,
            "the sweep draws at least four heights, saw {seen:?}"
        );
        assert!(
            seen.iter().any(|h| *h > 8),
            "the extra rows are used, so a column stands above one row: {seen:?}"
        );
        assert!(
            *heights.iter().max().expect("ink") <= block.len() * 8,
            "no column stands taller than the block: {heights:?}"
        );

        // Height is the shape: the first third of the falling sweep stands
        // above its last third.
        let head = heights.iter().take(heights.len() / 3).max();
        let tail = heights.iter().rev().take(heights.len() / 3).max();
        assert!(head > tail, "falling from {head:?} to {tail:?}");
    }

    #[test]
    fn the_strip_grows_with_the_panel_and_stays_blocks() {
        // The history zone takes every row the other zones leave, so a taller
        // panel buys the strip vertical resolution for the same half minute.
        let heights: Vec<usize> = [24u16, 30, 40, 46, 55]
            .iter()
            .map(|h| strip_block(&sweep_lines(120, *h, 46)).len())
            .collect();
        assert!(
            heights.windows(2).all(|w| w[0] <= w[1]),
            "the strip never shrinks as the panel grows: {heights:?}"
        );
        let tall = sweep_lines(120, 46, 46);
        let block = strip_block(&tall);
        assert!(block.len() > heights[0], "{heights:?}");
        for row in &block {
            assert!(!braille_ink(row), "no braille in the align strip: {row}");
        }
        // The window does not change with the height: both blocks spread the
        // same data columns over the cells their own head leaves (see
        // `the_strip_fills_its_box`), and only the levels multiply.
        // The shortest history zone keeps its minimum: the borders, the axis
        // and the reads row take four of its rows and the ink the rest.
        let short = sweep_lines(120, 24, 46);
        let one = strip_block(&short);
        assert_eq!(
            one.len(),
            usize::from(super::ALIGN_ZONES[2].min) - 4,
            "{one:?}"
        );
        for b in [&one, &block] {
            assert!(
                column_heights(b).len() >= super::ALIGN_STRIP_COLS,
                "every data column drawn at both heights: {b:?}"
            );
        }
        assert!(
            *column_heights(&block).iter().max().expect("ink")
                > *column_heights(&one).iter().max().expect("ink"),
            "the taller block reads in finer levels"
        );
    }

    #[test]
    fn the_strip_names_both_ends_on_the_shortest_panel() {
        // The shortest panel the tab draws keeps the history: its block has
        // ink, both ends of the window are named, and a row is eight levels.
        let rows = sweep_lines(120, super::ALIGN_MIN_H, 46);
        let block = strip_block(&rows);
        assert!(!block.is_empty(), "{rows:?}");
        let labelled = bars_in(&rows);
        assert!(labelled.contains("30 s"), "{labelled}");
        assert!(labelled.contains("┤ now"), "{labelled}");
        let heights = column_heights(&block);
        assert!(
            *heights.iter().max().expect("ink") <= 8 * block.len(),
            "each row is eight levels: {heights:?}"
        );
    }

    #[test]
    fn the_align_tab_prints_no_instant_wording() {
        let screen = align_screen(120, 34, 120).join("\n").to_lowercase();
        for word in ["real-time", "realtime", "instant", "live", "right now"] {
            assert!(!screen.contains(word), "`{word}` in the tab: {screen}");
        }
    }

    #[test]
    fn the_align_strip_ends_at_the_newest_read() {
        let rows = align_screen(80, 24, 120);
        let at = rows
            .iter()
            .position(|r| r.contains("┤ now"))
            .expect("the strip row");
        let strip = &rows[at];
        // The ink is capped, so it does not reach the border: the strip's
        // right end is the mark that names the newest read, and nothing but
        // blank panel follows it.
        let (_, tail) = strip.split_once("┤ now").expect("the right end");
        assert!(
            tail.trim_end_matches('│').trim().is_empty(),
            "the newest read is the strip's right end: {strip}"
        );
    }

    #[test]
    fn the_strip_names_a_flat_window() {
        // The plateau: every read inside the window is 12.0 dB, so there is no
        // shape to draw and a bar at half the block's height would claim a
        // level the reads never reached. The window is named instead.
        let rows = sweep_lines(150, 44, 35);
        let word = rows
            .iter()
            .find(|r| r.contains("flat at 12.0 dB") && !r.contains("SINR HISTORY"))
            .expect("the flat row");
        assert!(
            !word.chars().any(|c| BAR_GLYPHS.contains(&c)),
            "a flat window draws no bar: {word}"
        );
        assert!(
            strip_block(&rows).is_empty(),
            "there is no block to read on a flat window: {}",
            rows.join("\n")
        );
        let title = rows
            .iter()
            .find(|r| r.contains("SINR HISTORY"))
            .expect("the strip title");
        assert!(
            title.contains("flat at 12.0 dB") && !title.contains('→'),
            "the title says flat rather than a range between equals: {title}"
        );

        // A window that moves keeps its block and says nothing about flatness.
        let ramp = sweep_lines(150, 44, 26);
        assert!(
            !ramp.iter().any(|r| r.contains("flat at")),
            "a moving window is drawn, not named: {}",
            ramp.join("\n")
        );
        assert!(!strip_block(&ramp).is_empty(), "the ramp keeps its block");

        // At the narrowest panel the flat row still fits inside its border,
        // and the window's right end is named on the axis row under it.
        let narrow = sweep_lines(60, 16, 35);
        let at = narrow
            .iter()
            .position(|r| r.contains("flat at 12.0 dB") && !r.contains("SINR HISTORY"))
            .expect("the flat row at 60 columns");
        let word = &narrow[at];
        assert_eq!(word.chars().count(), 60, "{word}");
        assert!(word.ends_with('│'), "the flat row is not clipped: {word}");
        assert!(
            narrow[at + 1].contains("┤ now"),
            "the axis under the flat row keeps the window's right end: {}",
            narrow[at + 1]
        );
    }

    #[test]
    fn the_strip_title_names_a_slow_poll() {
        // A column is a second at the cap, so a two second refresh means every
        // other column is a repeat. The title says so instead of leaving the
        // repetition to be read as a steady signal.
        let mut all = crate::align::sweep_from_csv(SWEEP).expect("the fixture parses");
        all.truncate(26);
        let frame = |refresh_ms: u64, w: u16, h: u16| -> Vec<String> {
            let mut app = fixture_app();
            app.tab = Tab::Align;
            app.refresh_ms = refresh_ms;
            app.set_align_samples(all.clone());
            panel_rows(w, h, |f, a| align_body(f, a, &app))
                .iter()
                .map(String::from)
                .collect()
        };
        let title_of = |rows: &[String]| -> String {
            rows.iter()
                .find(|r| r.contains("SINR HISTORY"))
                .expect("the strip title")
                .clone()
        };
        let slow = title_of(&frame(2_000, 150, 44));
        assert!(
            slow.contains("poll 2.0 s · 1 s per column"),
            "a slow poll is named: {slow}"
        );
        let fast = title_of(&frame(600, 150, 44));
        assert!(
            !fast.contains("poll"),
            "a poll faster than a column says nothing: {fast}"
        );
        let tight = title_of(&frame(2_000, 60, 16));
        assert!(!tight.contains("poll"), "a narrow title drops it: {tight}");
        assert!(tight.chars().count() <= 60, "no title is clipped: {tight}");
    }

    #[test]
    fn the_strip_says_when_a_read_is_missing() {
        // An outage is not a reading: a column with no read behind it carries
        // the gap mark, and the strip stops repeating the last value once it
        // is older than the session's maximum hold.
        let mut all = crate::align::sweep_from_csv(GAP).expect("the fixture parses");
        all.truncate(64);
        let mut app = fixture_app();
        app.tab = Tab::Align;
        app.set_align_samples(all);
        assert_eq!(super::align_held_max_ms(&app), 6_000, "three polls of 2 s");
        let rows = panel_rows(150, 44, |f, a| align_body(f, a, &app))
            .iter()
            .map(String::from)
            .collect::<Vec<String>>();
        let block = strip_block(&rows);
        let floor = block.last().expect("the floor row").clone();
        let gaps = floor
            .chars()
            .filter(|c| *c == super::ALIGN_GAP_GLYPH)
            .count();
        assert!(gaps >= 3, "the outage is marked on the floor row: {floor}");
        // The mark sits inside the window, not at its end: reads came back.
        let last_gap = floor
            .rfind(super::ALIGN_GAP_GLYPH)
            .expect("the gap on the floor row");
        let tail = &floor[last_gap + super::ALIGN_GAP_GLYPH.len_utf8()..];
        assert!(
            tail.chars().any(|c| BAR_GLYPHS.contains(&c)),
            "the reads come back after the outage: {floor}"
        );
        // A window the modem kept answering carries no mark inside its ink:
        // a four second step is held forward, not called an outage. The
        // column before the oldest read may still be marked, because the
        // window starts before that read arrived.
        let full = sweep_lines(150, 44, 46);
        let kept = strip_block(&full);
        let floor = kept.last().expect("the floor row").clone();
        let first_ink = floor
            .chars()
            .position(|c| BAR_GLYPHS.contains(&c))
            .expect("the ink on the floor row");
        assert!(
            !floor
                .chars()
                .skip(first_ink)
                .any(|c| c == super::ALIGN_GAP_GLYPH),
            "a four second step is held, not a gap: {floor}"
        );
    }

    #[test]
    fn the_strip_prints_its_scale() {
        // A block of more than one row is read against two numbers: the title
        // names the window's range and the block repeats it at its two ends,
        // so a column's height is a dB value and not only a shape.
        let rows = sweep_lines(120, 46, 46);
        let title = rows
            .iter()
            .find(|r| r.contains("SINR HISTORY"))
            .expect("the strip title")
            .clone();
        let range = title
            .split(" · ")
            .find(|part| part.contains(" → "))
            .map(|text| text.trim_end_matches(['│', '─', ' ']).trim().to_string())
            .expect("the range in the title");
        let (lo, hi) = range
            .split_once(" → ")
            .map(|(lo, hi)| (lo.to_string(), hi.to_string()))
            .expect("two ends");
        assert!(hi.ends_with(" dB"), "the unit is named once: {range}");
        let labels: Vec<String> = rows
            .iter()
            .filter(|r| r.contains(" dB ┤"))
            .map(|r| {
                r.split(" dB ┤")
                    .next()
                    .map(|head| head.trim_start_matches('│').trim().to_string())
                    .unwrap_or_default()
            })
            .collect();
        assert_eq!(labels.len(), 2, "{labels:?}");
        assert_eq!(labels[0], hi.trim_end_matches(" dB"), "{labels:?}");
        assert_eq!(labels[1], lo, "{labels:?}");
        // The rows between the two ends carry the scale's line, not a number
        // of their own, and the axis under the block marks the window in time.
        let line = format!("{}│", " ".repeat(super::ALIGN_STRIP_LABEL_W - 2));
        let between = rows
            .iter()
            .filter(|r| r.contains(&line) && r.chars().any(|c| BAR_GLYPHS.contains(&c)))
            .count();
        assert!(between >= 1, "a four row block has rows between its ends");
        let axis = bars_in(&rows);
        for mark in ["└─30 s", "15 s", "┤ now"] {
            assert!(axis.contains(mark), "the axis marks {mark}: {axis}");
        }

        // The shortest panel the tab draws keeps a block of several rows, so
        // its scale is still named at both ends.
        let short = sweep_lines(60, super::ALIGN_MIN_H, 46);
        assert_eq!(
            short.iter().filter(|r| r.contains(" dB ┤")).count(),
            2,
            "{short:?}"
        );
        let one = bars_in(&short);
        assert!(one.contains("30 s") && one.contains("┤ now"), "{one}");
    }

    /// Where the strip's ink runs on the frame: the row that carries ` ┤ now`
    /// and the first and last screen column of the ink. The labelled block
    /// starts its ink one cell after the axis corner; the one-row form starts
    /// it after `30 s ` on the tail's own row. Both end one cell before `┤`.
    fn strip_ink_span(rows: &[String]) -> (usize, usize, usize) {
        let at = rows
            .iter()
            .position(|r| r.contains("┤ now"))
            .expect("the row that closes the strip");
        let row: Vec<char> = rows[at].chars().collect();
        let find = |s: &str| {
            let n = s.chars().count();
            row.windows(n)
                .position(|c| c.iter().collect::<String>() == s)
        };
        let now_col = find("┤ now").expect("the tail");
        let first = match row.iter().position(|c| *c == '└') {
            Some(corner) => corner + 1,
            None => find("30 s ").expect("the window's start") + 5,
        };
        (at, first, now_col - 2)
    }

    #[test]
    fn the_reads_sit_under_their_moments() {
        let all = crate::align::sweep_from_csv(SWEEP).expect("the fixture parses");
        let sweep: Vec<f64> = all[..46]
            .iter()
            .map(|s| (s.sinr_db * 10.0).round() / 10.0)
            .collect();
        let mut widths = Vec::new();
        for (w, h) in [(60, 34), (100, 34), (130, 34), (150, 44), (202, 49)] {
            let rows = sweep_lines(w, h, 46);
            let (_, first, last) = strip_ink_span(&rows);
            widths.push(last + 1 - first);
            let row = rows
                .iter()
                .find(|r| r.contains('*'))
                .unwrap_or_else(|| panic!("{w}x{h}: the reads row: {rows:#?}"));
            // The newest read ends on the newest ink column, never under the
            // tail that names now.
            let star = row.chars().position(|c| c == '*').expect("the marked read");
            assert_eq!(star, last, "{w}x{h}: {row}");
            // No two values touch, so every word is one number, and the words
            // are reads of the sweep in the order they were taken.
            let values: Vec<f64> = row
                .trim_matches(|c| c == '│' || c == ' ')
                .replace('*', "")
                .split_whitespace()
                .map(|c| {
                    c.parse::<f64>()
                        .unwrap_or_else(|_| panic!("{w}x{h}: {row}"))
                })
                .collect();
            assert!(values.len() >= 2, "{w}x{h}: {row}");
            let mut from = 0;
            for v in &values {
                let at = sweep[from..]
                    .iter()
                    .position(|s| s == v)
                    .unwrap_or_else(|| panic!("{w}x{h}: {v} out of order: {row}"));
                from += at + 1;
            }
        }
        assert!(
            widths.iter().any(|w| w % super::ALIGN_STRIP_COLS != 0),
            "one face spreads the columns unevenly: {widths:?}"
        );

        // A flat window still prints its reads inside the box.
        let flat = sweep_lines(150, 44, 35);
        let row = flat
            .iter()
            .find(|r| r.contains('*'))
            .expect("the flat window's reads row");
        assert!(row.trim_end().ends_with('│'), "{row}");
        assert_eq!(row.chars().count(), 150, "{row}");
    }

    #[test]
    fn the_strip_fills_its_box() {
        // The window keeps one data column per second, and the box decides
        // how many cells those columns are spread over: the ink runs from the
        // head to one cell before ` ┤ now`, and the tail ends on the box's
        // last inner cell.
        for (w, h) in [(202, 49), (150, 44), (120, 34), (80, 24), (60, 16)] {
            let rows = align_screen(w, h, 120);
            let (at, first, last) = strip_ink_span(&rows);
            let now_row: Vec<char> = rows[at].chars().collect();
            let now_col = last + 2;
            assert_eq!(
                now_row.get(now_col + 5),
                Some(&'│'),
                "{w}x{h}: the tail ends on the box's edge: {}",
                rows[at]
            );
            // The labelled block inks the row above its axis; the one-row form
            // inks the row that carries the tail.
            let floor: Vec<char> = if now_row.contains(&'└') {
                rows[at - 1].chars().collect()
            } else {
                now_row.clone()
            };
            for col in first..=last {
                assert!(
                    BAR_GLYPHS.contains(&floor[col]),
                    "{w}x{h}: a filled window inks cell {col}: {}",
                    floor.iter().collect::<String>()
                );
            }
            assert_eq!(floor[now_col - 1], ' ', "{w}x{h}: one cell before the tail");
            assert!(last + 1 - first >= super::ALIGN_STRIP_COLS, "{w}x{h}");
        }
    }

    #[test]
    fn the_axis_corner_keeps_a_cell() {
        let rows = align_screen(202, 49, 120);
        let axis: Vec<char> = rows
            .iter()
            .find(|r| r.contains('└') && r.contains("┤ now"))
            .expect("the time axis")
            .chars()
            .collect();
        let corner = axis.iter().position(|c| *c == '└').expect("the corner");
        assert_eq!(axis[corner + 1], '─', "{}", axis.iter().collect::<String>());
        assert_eq!(axis[corner + 2], '3', "{}", axis.iter().collect::<String>());
        for w in 0..=120 {
            assert_eq!(super::strip_marks(w).chars().count(), w, "width {w}");
        }
    }

    #[test]
    fn a_tiny_terminal_gets_the_size_notice() {
        let screen = align_screen(48, 10, 120).join("\n");
        assert!(screen.contains("terminal too small for align"), "{screen}");
    }

    /// The notice is the one line left when a tab cannot draw itself, so it is
    /// printed whole or not at all. Both tabs are measured on the documented
    /// floor and one step above it, each against the budget it really has: the
    /// align notice sits inside a panel border, the gauges notice does not.
    #[test]
    fn the_small_terminal_notice_fits_its_floor() {
        let (fw, fh) = crate::ui::min_size();
        let mut app = fixture_app();
        app.tab = Tab::Align;
        app.demo_history(120);
        for (w, h) in [(fw, fh), (30u16, 8u16)] {
            let align = panel_rows(w, h, |f, a| align_body(f, a, &app)).join("\n");
            let gauges = panel_rows(w, h, |f, a| super::gauges(f, a, &app)).join("\n");
            for (tab, budget, screen) in [
                ("align", w as usize - 2, &align),
                ("gauges", w as usize, &gauges),
            ] {
                let want = super::size_notice(tab, budget);
                assert!(
                    screen.contains(&want),
                    "{tab} at {w}x{h} must print {want:?} whole:\n{screen}"
                );
            }
        }
    }

    #[test]
    fn without_a_first_read_the_tab_waits() {
        let app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            crate::app::View::Full,
            100,
            2000,
        );
        let rows = panel_rows(80, 24, |f, a| align_body(f, a, &app));
        let screen = rows.join("\n");
        assert!(
            screen.contains("waiting for the first radio read"),
            "{screen}"
        );
    }
    /// The guards that render every tab at twenty four columns drive a panel
    /// budget to zero, so the helper has to terminate there instead of hanging
    /// the suite, and a row count of zero asks for nothing at all.
    #[test]
    fn the_wrap_helper_survives_a_zero_width() {
        assert!(wrap_to_cells("anything", 4, 0).is_empty());
        let rows = wrap_to_cells("abcd", 0, 3);
        assert_eq!(rows.len(), 3, "a zero width still advances: {rows:?}");
        assert_eq!(rows[0], "a", "{rows:?}");
        let one = wrap_to_cells("abcd", 1, 10);
        assert_eq!(one, vec!["a", "b", "c", "d"], "{one:?}");
    }

    /// A wide glyph takes two cells, so a wrap that counted characters would
    /// draw past the panel it was given.
    #[test]
    fn the_wrap_helper_counts_cells_not_chars() {
        let rows = wrap_to_cells("日本語テキスト", 4, 4);
        assert_eq!(
            rows.len(),
            4,
            "two cells a glyph, two glyphs a row: {rows:?}"
        );
        for row in &rows {
            assert!(
                UnicodeWidthStr::width(row.as_str()) <= 4,
                "a row wider than its budget: {row}"
            );
        }
        // The last allowed row names what is left instead of dropping it.
        let capped = wrap_to_cells("abcdefghij", 3, 2);
        assert_eq!(capped.len(), 2, "{capped:?}");
        assert!(capped[1].ends_with('…'), "{capped:?}");
    }

    /// The top row, height and left column of the box whose top border
    /// carries `title`, measured on the grid rather than taken from the layout.
    fn box_named(rows: &[String], title: &str) -> (usize, usize, usize) {
        let probe = format!("┌ {title}");
        let (top, col) = rows
            .iter()
            .enumerate()
            .find_map(|(y, r)| r.find(&probe).map(|byte| (y, r[..byte].chars().count())))
            .unwrap_or_else(|| panic!("no box titled {title}:\n{}", rows.join("\n")));
        let bottom = (top + 1..rows.len())
            .find(|&y| rows[y].chars().nth(col) == Some('└'))
            .unwrap_or_else(|| panic!("the {title} box has no bottom:\n{}", rows.join("\n")));
        (top, bottom - top + 1, col)
    }

    /// The wide Bands tab keeps every other zone at the rows it wants and
    /// gives the rows over them to the band history up to what it can fill:
    /// the per band table, the band and carrier changes, then thicker strips.
    #[test]
    fn the_wide_bands_tab_gives_its_surplus_to_the_history() {
        let mut app = fixture_app();
        app.tab = Tab::Bands;
        app.demo_history(480);
        let history = "OBSERVED BAND HISTORY";
        let control = |rows: &[String]| {
            rows.iter()
                .position(|r| r.contains("CONTROL"))
                .unwrap_or_else(|| panic!("no CONTROL line:\n{}", rows.join("\n")))
        };
        let short = panel_rows(160, 35, |f, a| super::bands_tab(f, a, &app));
        let tall = panel_rows(160, 46, |f, a| super::bands_tab(f, a, &app));
        let taller = panel_rows(160, 60, |f, a| super::bands_tab(f, a, &app));
        let (s_top, s_h, _) = box_named(&short, history);
        let (t_top, t_h, _) = box_named(&tall, history);
        let (_, full_h, col) = box_named(&taller, history);
        let need = usize::from(bands_history_need(&app));
        assert_eq!(s_top, t_top, "the zones above the history keep their rows");
        assert!(t_h > s_h, "added rows go to the history: {s_h} then {t_h}");
        assert!(
            t_h <= need,
            "the history stops at its need: {t_h} over {need}"
        );
        assert_eq!(full_h, need, "{}", taller.join("\n"));
        let strip = taller
            .iter()
            .filter(|r| r.chars().skip(col).filter(|c| *c == '█').count() > 10)
            .count();
        assert_eq!(strip, BANDS_STRIP_MAX_H, "{}", taller.join("\n"));
        for rows in [&short, &tall, &taller] {
            let (top, h, _) = box_named(rows, history);
            assert_eq!(
                top + h,
                control(rows),
                "the history ends on the CONTROL line"
            );
        }
        let table = |rows: &[String]| rows.iter().any(|r| r.contains("SINR median"));
        assert!(!table(&short), "{}", short.join("\n"));
        assert!(table(&tall), "{}", tall.join("\n"));
        assert!(
            tall.iter().any(|r| r.contains("B1") && r.contains("100%")),
            "{}",
            tall.join("\n")
        );
        let changes = |rows: &[String]| {
            rows.iter()
                .any(|r| r.contains("band and carrier changes · newest first"))
        };
        assert!(changes(&tall), "{}", tall.join("\n"));
        assert!(
            tall.iter()
                .any(|r| r.contains("no band or carrier change in these reads")),
            "a session without a change says so: {}",
            tall.join("\n")
        );

        // A read on another band is listed with both sides of the edge.
        let last = app.net.radio.samples().last().cloned().expect("demo reads");
        let mut moved = last.clone();
        moved.at_ms = last.at_ms + app.radio_cadence_ms();
        moved.band = Some("B3".into());
        moved.earfcn_dl = Some(1300);
        app.net.radio.push(moved);
        let tall = panel_rows(160, 46, |f, a| super::bands_tab(f, a, &app));
        assert!(
            tall.iter().any(|r| r.contains("band B1 → B3")),
            "{}",
            tall.join("\n")
        );
    }

    /// No Bands panel draws a row with nothing between its borders, at any
    /// size, with or without NR in the read, and with one band or two (strip
    /// rows that do not divide evenly between the bands): rows the content
    /// cannot use stay under the last panel.
    #[test]
    fn the_tall_bands_tab_leaves_no_idle_rows() {
        let fixtures = [
            include_str!("../../fixtures/sample-snapshot.json"),
            include_str!("../../fixtures/sample-snapshot-5g.json"),
        ];
        let mut sessions = Vec::new();
        for json in fixtures {
            let mut app = fixture_app();
            let snap: crate::model::Snapshot = serde_json::from_str(json).expect("fixture");
            app.on_snapshot(snap, 432);
            app.tab = Tab::Bands;
            app.demo_history(480);
            sessions.push(app);
        }
        let mut two = fixture_app();
        two.tab = Tab::Bands;
        two.demo_history(480);
        let last = two.net.radio.samples().last().cloned().expect("demo reads");
        let mut moved = last.clone();
        moved.at_ms = last.at_ms + two.radio_cadence_ms();
        moved.band = Some("B3".into());
        moved.earfcn_dl = Some(1300);
        two.net.radio.push(moved);
        assert_eq!(
            super::bands_seen(&two).len(),
            2,
            "the second session has two bands"
        );
        sessions.push(two);
        // The tab areas of the full screens (two header rows and a status
        // row), then every height of a wide screen.
        let sizes = [(80u16, 21u16), (100, 27), (120, 37), (160, 42), (200, 52)]
            .into_iter()
            .chain((21u16..=60).map(|h| (160, h)));
        for (w, h) in sizes {
            for app in &sessions {
                let rows = panel_rows(w, h, |f, a| super::bands_tab(f, a, app));
                let grid: Vec<Vec<char>> = rows.iter().map(|r| r.chars().collect()).collect();
                for (y, row) in grid.iter().enumerate() {
                    for (x, c) in row.iter().enumerate() {
                        if !matches!(c, '┌' | '┏') {
                            continue;
                        }
                        let right = (x + 1..row.len())
                            .find(|&r| matches!(row[r], '┐' | '┓'))
                            .expect("a box has a right corner");
                        for line in &grid[y + 1..] {
                            if matches!(line[x], '└' | '┗') {
                                break;
                            }
                            assert!(
                                line[x + 1..right].iter().any(|c| *c != ' '),
                                "an idle row in the box at {x},{y} at {w}x{h}:\n{}",
                                rows.join("\n")
                            );
                        }
                    }
                }
            }
        }
    }

    /// The monitor stays above the control at every size: what the radio
    /// serves is read before anything that writes, and the write safety is
    /// the last zone. The band history never claims a day it does not keep.
    #[test]
    fn the_bands_tab_keeps_monitor_above_control() {
        let mut app = fixture_app();
        app.tab = Tab::Bands;
        app.demo_history(480);
        for (w, h) in [(80u16, 24u16), (100, 30), (120, 40), (160, 45), (200, 55)] {
            let screen = crate::ui::render_to_string(&app, w, h);
            let row = |needle: &str| {
                screen
                    .lines()
                    .position(|l| l.contains(needle))
                    .unwrap_or_else(|| panic!("{needle:?} missing at {w}x{h}\n{screen}"))
            };
            let order = [
                row("SERVING CELL"),
                row("BAND MATRIX"),
                row("CONTROL"),
                row("CURRENT CONFIGURATION"),
                row("WRITE SAFETY"),
            ];
            assert!(
                order.windows(2).all(|p| p[0] < p[1]),
                "monitor, matrix, control, configuration, safety at {w}x{h}: {order:?}\n{screen}"
            );
            assert!(!screen.contains("24 h"), "no day is claimed at {w}x{h}");
        }
    }

    /// Each source row of the matrix says one thing about a band: what the
    /// device advertises, what its mask allows, what the draft would change,
    /// what a read carried and what serves now. None stands in for another.
    #[test]
    fn the_bands_tab_names_what_each_band_source_says() {
        let mut app = fixture_app();
        app.tab = Tab::Bands;
        app.bands_supported = vec![1, 3, 5];
        app.bands_selected = vec![1, 66];
        let mut read = crate::network::radio::RadioSample::from_snapshot(
            app.snap.as_ref().expect("fixture snapshot"),
            1,
        );
        read.band = Some("B3".into());
        app.net.radio.push(read);
        let screen = crate::ui::render_to_string(&app, 120, 40);
        let row = |label: &str| -> Vec<char> {
            screen
                .lines()
                .find(|l| l.starts_with(&format!("│ {label} ")))
                .unwrap_or_else(|| panic!("no {label} row\n{screen}"))
                .chars()
                .collect()
        };
        let band = row("band");
        let col = |token: &str| -> usize {
            let text: String = band.iter().collect();
            let byte = text
                .find(&format!(" {token}"))
                .unwrap_or_else(|| panic!("{token} missing: {text}"))
                + 1;
            text[..byte].chars().count()
        };
        let at = |label: &str, token: &str| row(label)[col(token)];
        assert_eq!(at("supported", "[B66]!"), '!', "B66 is not advertised");
        assert_eq!(at("supported", "[B1]"), '✓');
        assert_eq!(at("allowed", "[B1]"), '■', "the mask allows B1");
        assert_eq!(at("allowed", "[B66]!"), '·', "the mask lacks B66");
        assert_eq!(at("draft", "[B66]!"), '+', "the draft adds B66");
        assert_eq!(at("draft", "B3"), '−', "the draft drops B3");
        assert_eq!(at("draft", "[B1]"), '■', "the draft keeps B1");
        assert_eq!(at("seen", "B3"), '●', "a read carried B3");
        assert_eq!(at("seen", "[B66]!"), '·', "no read carried B66");
        let serving: String = row("serving")[col("[B1]")..col("[B1]") + 3]
            .iter()
            .collect();
        assert_eq!(serving, "PCC", "B1 serves\n{screen}");
        assert_eq!(at("serving", "B3"), '·', "seen is not serving");
        assert!(
            screen.contains("an allowed band is not a carrier"),
            "{screen}"
        );
    }

    /// The cursor's fill and the serving band's underline cover the band's
    /// own token, never the padding before the next column.
    #[test]
    fn the_band_matrix_styles_the_band_and_not_its_padding() {
        use ratatui::{backend::TestBackend, style::Modifier, Terminal};
        let mut app = fixture_app();
        app.tab = Tab::Bands;
        let mut terminal = Terminal::new(TestBackend::new(120, 40)).unwrap();
        terminal.draw(|f| crate::ui::draw(f, &app)).unwrap();
        let buf = terminal.backend().buffer();
        let row = (0..40u16)
            .find(|&y| {
                let text: String = (0..120u16).map(|x| buf[(x, y)].symbol()).collect();
                text.starts_with("│ band ")
            })
            .expect("a band row");
        let text: Vec<String> = (0..120u16)
            .map(|x| buf[(x, row)].symbol().to_string())
            .collect();
        let line: String = text.concat();
        let span_of = |token: &str| -> (u16, u16) {
            let byte = line
                .find(token)
                .unwrap_or_else(|| panic!("{token}: {line}"));
            let start = line[..byte].chars().count() as u16;
            (start, start + token.chars().count() as u16)
        };
        let (s0, s1) = span_of("[B1]");
        assert!(
            (s0..s1).all(|x| buf[(x, row)].modifier.contains(Modifier::UNDERLINED)),
            "the serving band is underlined: {line}"
        );
        assert!(
            !buf[(s1, row)].modifier.contains(Modifier::UNDERLINED),
            "the underline stops at the token: {line}"
        );
        let (c0, c1) = span_of("[B5]");
        let fill = buf[(c0, row)].bg;
        assert_ne!(fill, ratatui::style::Color::Reset, "the cursor is filled");
        assert!((c0..c1).all(|x| buf[(x, row)].bg == fill), "{line}");
        assert_ne!(
            buf[(c1, row)].bg,
            fill,
            "the fill stops at the token: {line}"
        );
    }
}
