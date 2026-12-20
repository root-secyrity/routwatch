//! Correlation, design B (Events First): the event list organises the page,
//! and the lanes beside it show the moments around the selected event on one
//! time axis. Side by side from 100 columns, stacked below.
use super::*;
use crate::network::radio::{associate_radio, CorrKind, CorrelationEvent, Evidence, RadioAssoc};
use crate::network::view::EventFilter;
use ratatui::style::{Modifier, Style};

/// The context lanes, in the order the design stacks them: title, unit.
/// `m` rotates which lane comes first; the frame shows as many as fit.
pub const LANES: [(&str, &str); 6] = [
    ("RTT", "ms"),
    ("SINR", "dB"),
    ("Throughput", "Mbps"),
    ("Jitter", "ms"),
    ("RSRP", "dBm"),
    ("RSRQ", "dB"),
];

/// The one-character mark of an event kind, in the list and on the lanes.
pub(super) fn event_letter(kind: CorrKind) -> &'static str {
    match kind {
        CorrKind::CellChange => "C",
        CorrKind::BandChange => "B",
        CorrKind::NetTypeChange => "N",
        CorrKind::EndcChange => "E",
        CorrKind::PhaseChange => "P",
        CorrKind::LatencySpike => "S",
        CorrKind::MeasurementGap => "G",
        CorrKind::StaleRadio => "R",
        CorrKind::NoReplyBurst => "!",
        CorrKind::ProbeFailure => "x",
        CorrKind::ProbeCancelled => "Z",
    }
}

fn evidence_word(e: Evidence) -> &'static str {
    match e {
        Evidence::Observed => "observed",
        Evidence::Inferred => "inferred",
    }
}

fn what(e: &CorrelationEvent) -> String {
    if e.detail.is_empty() {
        e.kind.label().to_lowercase()
    } else {
        e.detail.clone()
    }
}

/// Lanes for a terminal `h` rows tall, as the approved frames step them;
/// the rows the box really has can lower it further.
fn lane_count(h: u16) -> usize {
    match h {
        0..=29 => 1,
        30..=39 => 3,
        40..=44 => 4,
        45..=49 => 5,
        _ => 6,
    }
}

/// One lane's measured segments in the window, and its value at `at`.
fn lane_data(n: &NetworkView, lane: usize, stale: u64) -> Vec<Vec<(u64, f64)>> {
    match lane {
        0 => metric_series(n, 0, stale),
        1 => metric_series(n, 2, stale),
        2 => {
            // The speed test's interval rate at its producer timestamps: a
            // lane of real throughput samples, broken between runs, never
            // filled with zeros where no test ran.
            let (lo, hi) = n.bounds();
            let mut segs: Vec<Vec<(u64, f64)>> = Vec::new();
            let mut last: Option<u64> = None;
            for &(t, mbps, ..) in n.rates.iter().filter(|(t, ..)| (lo..=hi).contains(t)) {
                if last.is_none_or(|p| t.saturating_sub(p) > stale) {
                    segs.push(Vec::new());
                }
                segs.last_mut().unwrap().push((t, mbps));
                last = Some(t);
            }
            segs
        }
        3 => metric_series(n, 5, stale),
        4 => metric_series(n, 1, stale),
        _ => metric_series(n, 3, stale),
    }
}

fn at_cursor(data: &[Vec<(u64, f64)>], at: u64, stale: u64) -> Option<f64> {
    data.iter()
        .flatten()
        .filter(|(t, _)| *t <= at && at - *t <= stale)
        .max_by_key(|(t, _)| *t)
        .map(|&(_, v)| v)
}

fn short_clock(ms: u64) -> String {
    crate::signal_history::local_clock_ms(ms)
        .chars()
        .take(8)
        .collect()
}

pub(super) fn correlation(f: &mut Frame, r: Rect, a: &App) {
    let n = &a.net;
    let stale = a.refresh_ms.max(2000).saturating_mul(3);
    let listed = n.marks_in_window(stale);
    let chosen = n
        .event
        .and_then(|k| n.marks(stale).get(k).cloned())
        .filter(|e| n.filter.admits(e));
    let side = r.width >= 100;
    let (left, right) = if side {
        let ev_w = (r.width * 2 / 5).min(78);
        (
            Rect::new(r.x, r.y, ev_w, r.height),
            Rect::new(r.x + ev_w + 1, r.y, r.width - ev_w - 1, r.height),
        )
    } else {
        let top = (r.height / 2).max(8).min(r.height.saturating_sub(6));
        (
            Rect::new(r.x, r.y, r.width, top),
            Rect::new(r.x, r.y + top, r.width, r.height - top),
        )
    };
    // The distribution shares the left column only where the frames give it
    // one: the widest, tallest sizes.
    let (events_area, dist_area) = if side && r.width >= 200 && r.height >= 46 {
        let dist_h = (r.height / 4).max(10);
        (
            Rect::new(left.x, left.y, left.width, left.height - dist_h),
            Some(Rect::new(
                left.x,
                left.bottom() - dist_h,
                left.width,
                dist_h,
            )),
        )
    } else {
        (left, None)
    };
    events_box(f, events_area, a, &listed, chosen.as_ref(), stale);
    if let Some(d) = dist_area {
        let rtts: Vec<f64> = n.visible().iter().filter_map(|s| s.rtt_ms).collect();
        rtt_distribution(f, d, a, &rtts);
    }
    lanes_around(f, right, a, chosen.as_ref(), listed.len(), stale, side);
}

fn events_box(
    f: &mut Frame,
    area: Rect,
    a: &App,
    listed: &[(usize, CorrelationEvent)],
    chosen: Option<&CorrelationEvent>,
    stale: u64,
) {
    let n = &a.net;
    let t = &a.theme;
    let title = if area.width >= 56 {
        format!(
            "EVENTS · {} in window · f filter · </> select",
            listed.len()
        )
    } else {
        "EVENTS".to_string()
    };
    let block = super::super::tabs::decision_panel(title, t);
    let inner = block.inner(area);
    f.render_widget(block, area);
    if inner.height < 4 {
        return;
    }
    let w = usize::from(inner.width);
    // Bottom up: the filter (3 rows), the detail when there is room, the list.
    let filter_h = 3u16;
    let detail_h = if inner.height >= 30 { 10u16 } else { 0 };
    let list_h = inner.height.saturating_sub(filter_h + detail_h).max(2);
    row(f, inner, 0, "  time       evidence what happened", t.dim);
    let rows = usize::from(list_h.saturating_sub(2));
    if listed.is_empty() {
        let words = match (n.marks(stale).is_empty(), n.filter) {
            (true, _) => format!(
                " No events {}",
                if n.replay.is_some() {
                    "recorded"
                } else {
                    "yet"
                }
            ),
            (false, EventFilter::All) => " No events in window · w widens it".to_string(),
            (false, _) => " No events of this filter in window · f changes it".to_string(),
        };
        row(f, inner, 1, words, t.dim);
        // What the window holds instead, and the nearest event outside it,
        // labelled as outside: the list never borrows it.
        let (lo, hi) = n.bounds();
        let rows_in = n.visible();
        let replies = rows_in.iter().filter(|s| s.rtt_ms.is_some()).count();
        let radio = n
            .radio
            .samples()
            .filter(|s| (lo..=hi).contains(&s.at_ms))
            .count();
        let mut info = vec![format!(
            " this window: {replies} replies of {} attempts · {radio} radio readings",
            rows_in.len()
        )];
        let marks = n.marks(stale);
        let near = marks
            .iter()
            .filter(|e| !(lo..=hi).contains(&e.at_ms))
            .min_by_key(|e| e.at_ms.abs_diff(lo).min(e.at_ms.abs_diff(hi)));
        if let Some(e) = near {
            info.push(format!(
                " nearest outside the window: {} {} {}",
                short_clock(e.at_ms),
                event_letter(e.kind),
                what(e)
            ));
        }
        for (k, l) in info.iter().enumerate() {
            if 2 + (k as u16) < list_h {
                row(f, inner, 2 + k as u16, ellipsis(l, w), t.dim);
            }
        }
    } else {
        // Newest first, as the frames list them, scrolled to the selection.
        let ordered: Vec<&(usize, CorrelationEvent)> = listed.iter().rev().collect();
        let sel = n
            .event
            .and_then(|k| ordered.iter().position(|(i, _)| *i == k));
        let start = sel.map_or(0, |p| {
            p.saturating_sub(rows / 2)
                .min(listed.len().saturating_sub(rows))
        });
        for (y, (k, e)) in ordered.iter().skip(start).take(rows).enumerate() {
            let mark = if Some(*k) == n.event { ">" } else { " " };
            let line = format!(
                " {mark}{} {} {} {}",
                short_clock(e.at_ms),
                event_letter(e.kind),
                evidence_word(e.evidence),
                what(e)
            );
            let mut style = Style::default().fg(t.fg);
            if Some(*k) == n.event {
                style = style.fg(t.accent).add_modifier(Modifier::BOLD);
            }
            f.buffer_mut().set_stringn(
                inner.x,
                inner.y + 1 + y as u16,
                ellipsis(&line, w),
                w,
                style,
            );
        }
        if listed.len() > rows && rows > 0 {
            row(
                f,
                inner,
                list_h - 1,
                format!(
                    " {}-{} of {} · </> select",
                    start + 1,
                    (start + rows).min(listed.len()),
                    listed.len()
                ),
                t.dim,
            );
        }
    }
    let mut y = list_h;
    if detail_h > 0 {
        section(f, inner, y, "SELECTED EVENT DETAIL", t);
        let lines: Vec<String> = match chosen {
            Some(e) => {
                let (assoc, radio) = associate_radio(&n.radio, e.at_ms, stale);
                let radio_line = match (assoc, radio) {
                    (RadioAssoc::Live { .. } | RadioAssoc::Stale { .. }, Some(s)) => format!(
                        "  radio then {} / {} · SINR {}{}",
                        s.band.as_deref().unwrap_or("-"),
                        s.cell_id.as_deref().unwrap_or("-"),
                        s.sinr_db.map_or("-".into(), |v| format!("{v:.1} dB")),
                        if matches!(assoc, RadioAssoc::Stale { .. }) {
                            " (stale)"
                        } else {
                            ""
                        }
                    ),
                    _ => "  radio then not read".to_string(),
                };
                vec![
                    format!(
                        "  time       {}",
                        crate::signal_history::local_clock_ms(e.at_ms)
                    ),
                    format!(
                        "  event      {} ({})",
                        e.kind.label().to_lowercase(),
                        evidence_word(e.evidence)
                    ),
                    format!("  detail     {}", what(e)),
                    format!(
                        "  source     {}",
                        n.key().map_or("-".into(), |k| format!(
                            "{} {}",
                            k.target.host,
                            if k.kind == ProbeKind::Tcp {
                                "TCP"
                            } else {
                                "ICMP"
                            }
                        ))
                    ),
                    format!(
                        "  evidence   {}",
                        match e.evidence {
                            Evidence::Observed => "observed (read directly)",
                            Evidence::Inferred =>
                                "inferred (a rule over the samples, not an observation)",
                        }
                    ),
                    radio_line,
                ]
                .into_iter()
                .chain({
                    let (before, after) = around(n, e.at_ms);
                    [
                        format!("  60 s before: {before}"),
                        format!("  60 s after:  {after}"),
                    ]
                })
                .collect()
            }
            None => vec!["  No event selected · </> selects one".into()],
        };
        for (i, l) in lines.iter().enumerate().take(usize::from(detail_h - 1)) {
            row(f, inner, y + 1 + i as u16, ellipsis(l, w), t.fg);
        }
        y += detail_h;
    }
    let y = y.min(inner.height.saturating_sub(filter_h));
    section(f, inner, y, "FILTER", t);
    let tick = |c: EventFilter| if n.filter.shows(c) { "[x]" } else { "[ ]" };
    row(
        f,
        inner,
        y + 1,
        ellipsis(
            &format!(
                " {} radio  {} measurement  {} speed test  {} inferred only",
                tick(EventFilter::Radio),
                tick(EventFilter::Measurement),
                tick(EventFilter::SpeedTest),
                if n.filter == EventFilter::InferredOnly {
                    "[x]"
                } else {
                    "[ ]"
                }
            ),
            w,
        ),
        t.fg,
    );
    row(
        f,
        inner,
        y + 2,
        ellipsis(" Aligned in time only: a shared moment is not a cause.", w),
        t.dim,
    );
}

/// A divider inside a panel: `─ TITLE ───`, the full inner width.
fn section(f: &mut Frame, inner: Rect, y: u16, title: &str, t: &crate::theme::Theme) {
    if y >= inner.height {
        return;
    }
    let w = usize::from(inner.width);
    let head = format!("─ {title} ");
    let fill = w.saturating_sub(head.chars().count());
    row(f, inner, y, format!("{head}{}", "─".repeat(fill)), t.border);
}

fn ellipsis(s: &str, w: usize) -> String {
    if s.chars().count() <= w {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(w.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

#[allow(clippy::too_many_arguments)]
fn lanes_around(
    f: &mut Frame,
    area: Rect,
    a: &App,
    chosen: Option<&CorrelationEvent>,
    in_window: usize,
    stale: u64,
    side: bool,
) {
    let n = &a.net;
    let t = &a.theme;
    let (lo, hi) = n.bounds();
    let title = format!(
        "AROUND THE SELECTED EVENT · related lanes · ±{}",
        duration_label(hi.saturating_sub(lo) / 2)
    );
    let inner = panel(f, area, a, &title);
    if inner.height < 4 || inner.width < 20 {
        return;
    }
    let w = usize::from(inner.width);
    let mut y = 0u16;
    if side {
        let lines = match chosen {
            Some(e) => vec![
                format!(
                    "event {} ({})  {}",
                    e.kind.label().to_lowercase(),
                    evidence_word(e.evidence),
                    crate::signal_history::local_clock_ms(e.at_ms)
                ),
                format!("detail {}", what(e)),
                format!(
                    "source {}   evidence {}",
                    n.key().map_or("-".into(), |k| format!(
                        "{} {}",
                        k.target.host,
                        if k.kind == ProbeKind::Tcp {
                            "TCP"
                        } else {
                            "ICMP"
                        }
                    )),
                    evidence_word(e.evidence)
                ),
            ],
            None => vec![
                if in_window == 0 {
                    "No event in this window · the lanes show the cursor".to_string()
                } else {
                    format!("No event selected · {in_window} in window · </> selects one")
                },
                n.selected().map_or_else(String::new, |s| {
                    format!(
                        "cursor {}  {}  {}",
                        crate::signal_history::local_clock_ms(s.at_unix_ms),
                        s.rtt_ms
                            .map_or("-".into(), |v| format!("{} ms", trimmed(v))),
                        s.outcome.label()
                    )
                }),
                String::new(),
            ],
        };
        for (i, l) in lines.iter().enumerate() {
            row(
                f,
                inner,
                i as u16,
                ellipsis(l, w),
                if i == 0 { t.fg } else { t.dim },
            );
        }
        y = 4;
    }
    let cursor = chosen
        .map(|e| e.at_ms)
        .or_else(|| n.selected().map(|s| s.at_unix_ms));
    // Below the lanes: the shared clock row and the lane count.
    let body = inner.height.saturating_sub(y + 2);
    let want = lane_count(area.height.saturating_add(4)).min(LANES.len());
    // The lanes picked with `m`, in their order; a lane with no data in the
    // window gives its rows to the measured ones and is named on one line.
    let picked: Vec<usize> = (0..want).map(|i| (n.metric + i) % LANES.len()).collect();
    let (with, without): (Vec<usize>, Vec<usize>) = picked
        .iter()
        .partition(|&&l| !lane_data(n, l, stale).is_empty());
    let (lanes, empty) = if with.is_empty() || without.is_empty() {
        (picked.clone(), String::new())
    } else {
        let names: Vec<&str> = without.iter().map(|&l| LANES[l].0).collect();
        (with, format!(" · no data: {}", names.join(", ")))
    };
    let shown = lanes.len().min(usize::from(body / 4).max(1));
    let gutter = 6u16;
    // One free column before the panel border: a cursor on the newest
    // sample must not read as a second border.
    let pw = inner.width.saturating_sub(gutter + 1);
    let times = plot::time_guides(lo, hi, pw.into(), 20);
    let mut last_unit = "";
    for (i, &lane) in lanes.iter().take(shown).enumerate() {
        let (name, unit) = LANES[lane];
        last_unit = unit;
        let top = y + body * i as u16 / shown as u16;
        let h = body * (i as u16 + 1) / shown as u16 - body * i as u16 / shown as u16;
        let data = lane_data(n, lane, stale);
        let now = cursor.and_then(|c| at_cursor(&data, c, stale));
        let right = format!(
            "at cursor {}",
            now.map_or("-".to_string(), |v| format!("{} {unit}", trimmed(v)))
        );
        let left = format!("{name} · {unit}");
        let pad = w.saturating_sub(left.chars().count() + right.chars().count());
        row(
            f,
            inner,
            top,
            format!("{left}{}{right}", " ".repeat(pad)),
            t.fg,
        );
        let ph = h.saturating_sub(1);
        if ph == 0 {
            continue;
        }
        let plot_r = Rect::new(inner.x + gutter, inner.y + top + 1, pw, ph);
        if data.is_empty() {
            row(f, plot_r, ph / 2, absent(n), t.dim);
            continue;
        }
        let vals: Vec<f64> = data.iter().flatten().map(|p| p.1).collect();
        let (vlo, vhi) = match lane {
            0 => {
                let (lo, hi, _) = plot::rtt_range(&vals, n.full_range);
                (lo, hi)
            }
            2 | 3 => (
                0.0,
                plot::ceiling(vals.iter().copied().fold(0.0, f64::max)).max(1.0),
            ),
            _ => {
                let mn = vals.iter().copied().fold(f64::INFINITY, f64::min);
                let mx = vals.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                let (l, h, _) = plot::signed(mn, mx);
                (l, h)
            }
        };
        let mid = (vlo + vhi) / 2.0;
        let spec = Plot {
            w: pw.into(),
            h: ph.into(),
            lo: vlo,
            hi: vhi,
            t0: lo,
            t1: hi,
            cursor,
            ticks: if ph >= 3 { vec![mid] } else { vec![] },
            times: times.clone(),
            glyphs: glyphs_of(a),
        };
        let ink = [t.value, t.accent, t.ok, t.warn, t.title, t.fg][lane];
        let cv = if lane == 2 {
            plot::bars(&spec, &data)
        } else {
            plot::line(&spec, &data)
        };
        cv.paint(f.buffer_mut(), plot_r, |role| palette(t, role, ink));
        // The fewest decimals that keep the three labels apart: a narrow
        // RSRP band never prints one value at two heights.
        let digits = label_digits(&[vhi, mid, vlo]);
        let label = |v: f64| {
            if digits == 0 {
                format!("{:>5}", trimmed_0(v))
            } else {
                format!("{v:>5.digits$}")
            }
        };
        let gut = Rect::new(inner.x, inner.y + top + 1, gutter, ph);
        row(f, gut, 0, label(vhi), t.dim);
        if ph >= 3 {
            row(f, gut, spec.row(mid) as u16, label(mid), t.dim);
        }
        if ph >= 2 {
            row(f, gut, ph - 1, label(vlo), t.dim);
        }
    }
    let axis_y = y + body;
    let spec = Plot {
        w: pw.into(),
        t0: lo,
        t1: hi,
        times,
        ..Default::default()
    };
    row(
        f,
        inner,
        axis_y,
        format!("{last_unit:<6}{}", plot::clock_axis(&spec, short_clock)),
        t.dim,
    );
    let radio = match associate_radio(&n.radio, cursor.unwrap_or(hi), stale).0 {
        RadioAssoc::Live { age_ms } => format!("radio {} prior", duration_label(age_ms)),
        RadioAssoc::Stale { age_ms } => format!("radio stale {}", duration_label(age_ms)),
        _ => "radio not read".into(),
    };
    row(
        f,
        inner,
        axis_y + 1,
        ellipsis(
            &format!(
                " {} of {} lanes · m picks lanes · {} · {radio}{empty}",
                picked.len().max(shown),
                LANES.len(),
                n.lifecycle().label()
            ),
            w,
        ),
        t.dim,
    );
}

/// The fewest decimals (0 to 2) that print every guide value differently.
fn label_digits(values: &[f64]) -> usize {
    (0..=2)
        .find(|&d| {
            let s: Vec<String> = values.iter().map(|v| format!("{v:.d$}")).collect();
            s.iter()
                .enumerate()
                .all(|(i, a)| s[i + 1..].iter().all(|b| b != a))
        })
        .unwrap_or(2)
}

fn trimmed_0(v: f64) -> String {
    if v.abs() >= 10.0 || v == 0.0 {
        format!("{v:.0}")
    } else {
        format!("{v:.1}")
    }
}

/// The bin width of an RTT distribution: the smallest clean width that
/// spreads `spread` milliseconds (robust top minus fastest reply) over the
/// bins, so a 129 to 187 ms spread gets 10 ms bins, not 50 ms ones.
pub(super) fn rtt_bin_step(spread: f64, bins: usize) -> f64 {
    [
        0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0, 200.0, 500.0,
    ]
    .into_iter()
    .find(|s| s * (bins.max(2) - 1) as f64 >= spread)
    .unwrap_or(1000.0)
}

/// RTT DISTRIBUTION: replies per bin over the visible window, the bin width
/// a clean step that fits the box, and one overflow bin for the tail above
/// the robust peak so one outlier cannot flatten the rest.
pub(super) fn rtt_distribution(f: &mut Frame, area: Rect, a: &App, rtts: &[f64]) {
    let t = &a.theme;
    let inner_w = area.width.saturating_sub(2);
    let col = 6u16;
    let bins = usize::from(inner_w.saturating_sub(2) / col).clamp(2, 24);
    let top = plot::robust_peak(rtts).max(1.0);
    let lo = rtts.iter().copied().fold(f64::INFINITY, f64::min).min(top);
    let step = rtt_bin_step(if lo.is_finite() { top - lo } else { top }, bins);
    let base = if lo.is_finite() {
        (lo / step).floor() * step
    } else {
        0.0
    };
    let title = format!("RTT DISTRIBUTION · replies per {} ms bin", trimmed_0(step));
    let inner = panel(f, area, a, &title);
    if inner.height < 3 || inner.width < 12 {
        return;
    }
    if rtts.is_empty() {
        row(f, inner, 0, absent(&a.net), t.dim);
        return;
    }
    let mut counts = vec![0usize; bins];
    for &v in rtts {
        let k = (((v - base) / step).floor().max(0.0) as usize).min(bins - 1);
        counts[k] += 1;
    }
    let peak = counts.iter().copied().max().unwrap_or(1).max(1);
    let bar_h = inner.height.saturating_sub(2);
    let ascii = glyphs_of(a) == Glyphs::Ascii;
    for (k, &c) in counts.iter().enumerate() {
        let x = inner.x + 2 + k as u16 * col;
        if x + 4 > inner.right() {
            break;
        }
        let h = ((c as f64 / peak as f64) * f64::from(bar_h)).round() as u16;
        let h = if c > 0 { h.max(1) } else { 0 };
        for dy in 0..h {
            f.buffer_mut().set_string(
                x,
                inner.y + bar_h - dy,
                if ascii { "###" } else { "███" },
                Style::default().fg(t.value),
            );
        }
        if c > 0 && bar_h > h {
            f.buffer_mut().set_string(
                x,
                inner.y + bar_h - h,
                format!("{c:>3}"),
                Style::default().fg(t.dim),
            );
        }
        let label = if k == bins - 1 {
            format!("{}+", trimmed_0(base + step * k as f64))
        } else {
            trimmed_0(base + step * k as f64)
        };
        f.buffer_mut().set_stringn(
            x,
            inner.y + inner.height - 1,
            &label,
            usize::from(col),
            Style::default().fg(t.dim),
        );
    }
    f.buffer_mut().set_string(
        inner.x,
        inner.y + inner.height - 1,
        "n",
        Style::default().fg(t.dim),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signed_ticks_never_repeat_a_label() {
        // A narrow RSRP band: -94.25 .. -93.75 rounds to one integer.
        assert_eq!(label_digits(&[-93.75, -94.0, -94.25]), 1);
        assert_eq!(label_digits(&[-94.0, -94.05, -94.1]), 2);
        assert_eq!(label_digits(&[-90.0, -95.0, -100.0]), 0);
        assert_eq!(label_digits(&[10.5, 10.0, 9.5]), 1);
    }

    #[test]
    fn rtt_bins_follow_the_spread() {
        // 129 to 187 ms over eight bins: 10 ms, not 50.
        assert_eq!(rtt_bin_step(187.0 - 129.0, 8), 10.0);
        assert_eq!(rtt_bin_step(0.3, 8), 0.1);
        assert_eq!(rtt_bin_step(5000.0, 8), 1000.0);
    }
}
