//! Speed & Quality, design C (Adaptive Performance Workspace): the run in a
//! heavy MEASUREMENT panel (phase bar, a DOWNLOAD and an UPLOAD line chart on
//! their own scales and their own phase time, the phase latency beside them),
//! then the saved tests as paired download and upload bars and the selected
//! one compared with the saved test before it.
use super::*;
use crate::network::speed::{PhaseCoverage as C, PhaseSpan, RatePoint, SpeedPhase as P};
use crate::speedtest::Phase;

fn phase_name(p: P) -> &'static str {
    match p {
        P::Preparation => "prepare",
        P::IdleBaseline => "idle",
        P::Download => "download",
        P::Upload => "upload",
        P::Recovery => "recovery",
        P::Completed => "results",
    }
}

/// The phase spans of the run the panel is showing, oldest first. A live run
/// shows only its own: the previous run's marks belong to a chart whose rates
/// `start_speed_test` already cleared.
fn last_run_spans(a: &App) -> Vec<PhaseSpan> {
    let n = &a.net;
    let Some(run) = n.phase_spans().map(|s| s.run).max() else {
        return Vec::new();
    };
    if a.speed_running && run.0 != crate::network::SPEED_RUN_BASE + a.speed_run {
        return Vec::new();
    }
    let mut v: Vec<PhaseSpan> = n
        .phase_spans()
        .filter(|s| s.run == run && !matches!(s.phase, P::Preparation | P::Completed))
        .cloned()
        .collect();
    v.sort_by_key(|s| s.start_ms);
    v
}

/// The state word of the MEASUREMENT title.
fn state_word(a: &App) -> String {
    let m = &a.speed_meter;
    if a.speed_running {
        if a.speed_recovery {
            return "RECOVERY · live".into();
        }
        return match m.phase {
            None => "IDLE LATENCY · live".into(),
            Some(Phase::Download) => "DOWNLOAD · live".into(),
            Some(Phase::Upload) => "UPLOAD · live".into(),
        };
    }
    match m.ended {
        Some(w) => w.to_lowercase(),
        None if a.history.is_empty() => "ready · no saved test".into(),
        None => format!("ready · {} saved", a.history.len()),
    }
}

/// `idle 6s > download 8s > upload 6s > recovery 4s > results` from the
/// run's own spans; during a run the planned order with the current phase in
/// capitals.
pub(super) fn phase_bar(a: &App) -> String {
    let spans = last_run_spans(a);
    if a.speed_running || spans.is_empty() {
        let now = match (a.speed_running, a.speed_recovery, a.speed_meter.phase) {
            (false, _, _) => None,
            (true, true, _) => Some("recovery"),
            (true, _, None) => Some("idle"),
            (true, _, Some(Phase::Download)) => Some("download"),
            (true, _, Some(Phase::Upload)) => Some("upload"),
        };
        let parts: Vec<String> = ["idle", "download", "upload", "recovery", "results"]
            .iter()
            .map(|p| {
                if Some(*p) == now {
                    p.to_uppercase()
                } else {
                    p.to_string()
                }
            })
            .collect();
        return format!("  {}", parts.join(" > "));
    }
    let mut parts: Vec<String> = spans
        .iter()
        .map(|s| {
            format!(
                "{} {}s",
                phase_name(s.phase),
                (s.end_ms.saturating_sub(s.start_ms) + 500) / 1000
            )
        })
        .collect();
    parts.push("results".into());
    format!("  {}", parts.join(" > "))
}

pub(super) fn speed(f: &mut Frame, r: Rect, a: &App) {
    let h = r.height;
    let meas_h = (h * 2 / 3).max(10).min(h.saturating_sub(5));
    let (text, failed) = ping_strip(a);
    let c = if failed { a.theme.danger } else { a.theme.fg };
    // A long host gives way before a figure: it is shortened with the mark
    // and what follows it stays whole; a failure's detail is cut only when
    // the host at its shortest leaves it no room.
    let fitted = |room: usize, keep_rest: bool| -> String {
        if text.chars().count() <= room {
            return text.clone();
        }
        match text.split_once(" · ") {
            Some((host, rest)) => {
                let rest = format!(" · {rest}");
                let host_room = if keep_rest {
                    room.saturating_sub(rest.chars().count())
                } else {
                    room.saturating_sub(2)
                };
                let line = format!("{}{rest}", fit(a, host, host_room.max(8)));
                if keep_rest {
                    fit(a, &line, room)
                } else {
                    line
                }
            }
            None => fit(a, &text, room),
        }
    };
    let boxed = fitted(usize::from(r.width.saturating_sub(3)), !failed);
    let cut = strip_cut(r, meas_h, &boxed);
    let meas = Rect::new(r.x, r.y, r.width, meas_h - cut);
    measurement_panel(f, meas, a);
    if cut > 0 {
        let inner = panel(
            f,
            Rect::new(r.x, r.y + meas.height, r.width, cut),
            a,
            "PING · this host",
        );
        let room = usize::from(inner.width).saturating_sub(1);
        for (i, l) in crate::ui::tabs::wrap_to_cells(&boxed, room, 2)
            .into_iter()
            .enumerate()
        {
            row(f, inner, i as u16, format!(" {l}"), c);
        }
    } else if a.net.speed_inspect.is_none() && meas.height >= 6 && meas.width >= 32 {
        // The legend's row names line styles, never a figure.
        let line = Rect::new(meas.x + 1, meas.bottom() - 2, meas.width - 2, 1);
        f.render_widget(ratatui::widgets::Clear, line);
        let text = fitted(usize::from(line.width).saturating_sub(6), true);
        row(f, line, 0, format!(" ping {text}"), c);
    }
    let rest = Rect::new(r.x, r.y + meas_h, r.width, h - meas_h);
    if rest.height < 3 {
        return;
    }
    if r.width >= 120 {
        let half = rest.width / 2;
        saved_tests(f, Rect::new(rest.x, rest.y, half, rest.height), a);
        compare_runs(
            f,
            Rect::new(
                rest.x + half + 1,
                rest.y,
                rest.width - half - 1,
                rest.height,
            ),
            a,
        );
    } else {
        saved_tests(f, rest, a);
    }
}

/// The rows the PING box takes from the measurement panel: from a 100x24
/// page, and only while the panel lays out the same without them and its
/// charts keep six rows; else none, and the strip is a line.
pub(super) fn strip_cut(r: Rect, meas_h: u16, text: &str) -> u16 {
    let (w, h) = (r.width.saturating_sub(2), meas_h.saturating_sub(2));
    let lines = crate::ui::tabs::wrap_to_cells(text, usize::from(w).saturating_sub(1), 2);
    let cut = lines.len() as u16 + 2;
    let (side, lat) = meas_layout(w, h);
    let keeps = h >= cut + lat + 8 && meas_layout(w, h - cut) == (side, lat);
    if r.width >= 100 && r.height >= 24 && keeps {
        cut
    } else {
        0
    }
}

/// The measurement panel's layout for an inner size: the side column's
/// width and the phase latency rows under the charts.
fn meas_layout(w: u16, h: u16) -> (u16, u16) {
    let side = w >= 110;
    let side_w = match (side, w) {
        (false, _) => 0,
        (true, 0..=149) => 36,
        _ => 42,
    };
    let lat = match (side, h) {
        (true, _) | (_, 0..=8) => 0,
        (_, 9..=10) => 1,
        _ => 2,
    };
    (side_w, lat)
}

/// What the last `p` from this machine gave, and whether it failed: from
/// `App.ping` and the run in flight, nothing kept besides.
pub(crate) fn ping_strip(a: &App) -> (String, bool) {
    let host = a.ping_hosts.first().map_or("", String::as_str);
    match &a.ping {
        _ if a.ping_runs.current().is_some() => (format!("{host} · running"), false),
        None => ("not measured · p pings a host".into(), false),
        Some(p) if !p.ok => (format!("{} · {}", p.host, p.detail), true),
        Some(p) => (
            format!(
                "{} · {}/{} · {}% loss · avg {}",
                p.host,
                p.received,
                p.sent,
                p.loss_pct,
                p.avg_ms.map_or("-".into(), |v| format!("{v:.1} ms"))
            ),
            false,
        ),
    }
}

/// The phase latency figures of a saved run, `(label, text)` per phase.
fn phase_latency(e: &crate::history::Entry) -> Vec<(&'static str, String)> {
    let Some(l) = &e.latency else {
        // An older run kept one loaded mean over download and upload
        // together; it is never split between them.
        return match (e.ping_idle_ms, e.ping_loaded_ms) {
            (None, None) => Vec::new(),
            (idle, loaded) => vec![
                ("idle", idle.map_or("-".into(), |v| format!("{v:.1} ms"))),
                (
                    "legacy loaded",
                    loaded.map_or("-".into(), |v| {
                        format!("{v:.1} ms, download and upload together")
                    }),
                ),
            ],
        };
    };
    [P::IdleBaseline, P::Download, P::Upload, P::Recovery]
        .into_iter()
        .map(|p| {
            let text = match l.phase(p) {
                Some(x) if x.coverage.usable() => format!(
                    "{} ms n={}{}",
                    x.stats.p50_ms.map_or("-".into(), |v| format!("{v:.1}")),
                    x.stats.replies,
                    if x.coverage == C::Partial {
                        " partial"
                    } else {
                        ""
                    }
                ),
                Some(x) => match x.coverage {
                    C::Cancelled => "cancelled".into(),
                    C::Insufficient => "too few replies".into(),
                    _ => "not measured".into(),
                },
                None => "not measured".into(),
            };
            (phase_name(p), text)
        })
        .collect()
}

/// The MEASUREMENT panel: state, phase bar, a DOWNLOAD and an UPLOAD chart
/// each on its own scale and its own phase's time, and the phase latency.
pub(super) fn measurement_panel(f: &mut Frame, area: Rect, a: &App) {
    let t = &a.theme;
    let n = &a.net;
    let block = super::super::tabs::decision_panel(format!("MEASUREMENT · {}", state_word(a)), t);
    let inner = block.inner(area);
    f.render_widget(block, area);
    if inner.height < 4 || inner.width < 30 {
        return;
    }
    row(f, inner, 0, phase_bar(a), t.dim);
    let t0 = a.speed_wall_start;
    let rates: Vec<RatePoint> = n
        .rate_points()
        .into_iter()
        .filter(|p| p.at >= t0 && t0 > 0)
        .collect();
    let spans = last_run_spans(a);
    let (side_w, narrow_lat) = meas_layout(inner.width, inner.height);
    let side = side_w > 0;
    let bottom = 1 + narrow_lat;
    let body = Rect::new(
        inner.x,
        inner.y + 1,
        inner.width - side_w,
        inner.height.saturating_sub(1 + bottom),
    );
    let saved = crate::history::latest_saved(&a.history);
    if a.speed_meter.ended == Some("Failed") && rates.is_empty() {
        let why = a.speed_error.clone().unwrap_or_else(|| "no answer".into());
        row(
            f,
            body,
            1,
            format!(" the test failed: {why} (no rate saved)"),
            t.danger,
        );
        row(f, body, 2, " Press T to run a new test.", t.dim);
    } else if rates.is_empty() && !a.speed_running {
        let lines = [
            " No test in this session.".to_string(),
            if n.replay.is_some() || n.preview {
                " A replay or a preview never runs a speed test.".into()
            } else {
                " T starts one: it moves real data and asks first.".into()
            },
            match saved {
                Some(e) => format!(
                    " Newest saved test: down {} Mbps · up {} · {}",
                    mbps_label(Some(e.download_bps / 1e6)),
                    match upload(e).as_str() {
                        "-" => "not measured".to_string(),
                        u => format!("{u} Mbps"),
                    },
                    super::super::tabs::age_label(e.ended_unix, n.now() / 1000)
                ),
                None => " No saved test yet.".into(),
            },
        ];
        for (i, l) in lines.into_iter().enumerate() {
            row(f, body, i as u16 + 1, l, if i == 0 { t.fg } else { t.dim });
        }
    } else {
        direction_charts(f, body, a, &rates, &spans);
    }
    let ascii = glyphs_of(a) == Glyphs::Ascii;
    let legend = match a.net.speed_inspect.and_then(|i| rates.get(i)) {
        Some(p) => format!(
            " inspect {} +{:.1} s · interval {} · average {} Mbps · </> step",
            if p.phase == Phase::Download {
                "download"
            } else {
                "upload"
            },
            p.at.saturating_sub(phase_start(&rates, &spans, p.phase, a)) as f64 / 1000.0,
            mbps_label(Some(p.mbps)),
            mbps_label(Some(p.avg))
        ),
        None if ascii => " - interval rate   . running average (bytes over time)".into(),
        None => " ─ interval rate   ┄ running average (bytes over time)".into(),
    };
    row(f, inner, inner.height - 1, legend, t.dim);
    if narrow_lat > 0 {
        let parts: Vec<String> = saved
            .filter(|_| !a.speed_running)
            .map(phase_latency)
            .unwrap_or_default()
            .into_iter()
            .map(|(p, s)| format!("{p} {s}"))
            .collect();
        let mut lines: Vec<String> = Vec::new();
        if parts.is_empty() {
            lines.push(" latency per phase: measured with the run".into());
        }
        for part in parts {
            match lines.last_mut() {
                Some(l)
                    if l.chars().count() + part.chars().count() + 3 < usize::from(inner.width) =>
                {
                    l.push_str("   ");
                    l.push_str(&part);
                }
                _ => lines.push(format!(" {part}")),
            }
        }
        for (i, l) in lines.into_iter().take(usize::from(narrow_lat)).enumerate() {
            row(f, inner, inner.height - 1 - narrow_lat + i as u16, l, t.fg);
        }
    }
    if side {
        let sr = Rect::new(
            inner.right() - side_w + 1,
            inner.y + 1,
            side_w - 1,
            inner.height.saturating_sub(2),
        );
        phase_latency_bars(f, sr, a);
    }
}

/// When a direction's phase began on the run's own clock: its span when
/// the run recorded one, else its first plotted tick.
fn phase_start(rates: &[RatePoint], spans: &[PhaseSpan], dir: Phase, a: &App) -> u64 {
    let want = if dir == Phase::Download {
        P::Download
    } else {
        P::Upload
    };
    spans
        .iter()
        .find(|s| s.phase == want)
        .map(|s| a.speed_wall_start + s.start_ms)
        .or_else(|| rates.iter().find(|p| p.phase == dir).map(|p| p.at))
        .unwrap_or(a.speed_wall_start)
}

/// The two direction charts: side by side with equal bodies when the body
/// is wide, stacked when it is tall, else one figure line each. Neither
/// direction is ever left out.
fn direction_charts(f: &mut Frame, body: Rect, a: &App, rates: &[RatePoint], spans: &[PhaseSpan]) {
    if body.width >= 76 && body.height >= 4 {
        let half = (body.width - 2) / 2;
        direction_chart(
            f,
            Rect::new(body.x, body.y, half, body.height),
            a,
            rates,
            spans,
            Phase::Download,
        );
        direction_chart(
            f,
            Rect::new(
                body.x + half + 2,
                body.y,
                body.width - half - 2,
                body.height,
            ),
            a,
            rates,
            spans,
            Phase::Upload,
        );
    } else if body.height >= 8 {
        let half = body.height / 2;
        direction_chart(
            f,
            Rect::new(body.x, body.y, body.width, half),
            a,
            rates,
            spans,
            Phase::Download,
        );
        direction_chart(
            f,
            Rect::new(body.x, body.y + half, body.width, body.height - half),
            a,
            rates,
            spans,
            Phase::Upload,
        );
    } else {
        for (i, d) in [Phase::Download, Phase::Upload].into_iter().enumerate() {
            let (name, figures, c) = direction_parts(a, rates, d);
            let room = usize::from(body.width).saturating_sub(name.chars().count() + 4);
            let line = format!(" {name} · {}", figures.text(room));
            row(f, body, i as u16, fit(a, &line, body.width.into()), c);
        }
    }
}

/// `DOWNLOAD ↓ · now 45.2 · avg 25.0 · peak 61 Mbps`, or the result once
/// the phase is over, or why there is nothing to draw.
#[cfg(test)]
fn direction_title(a: &App, rates: &[RatePoint], dir: Phase) -> (String, Color) {
    let (name, figures, c) = direction_parts(a, rates, dir);
    (format!(" {name} · {}", figures.text(usize::MAX)), c)
}

/// The figures of one direction: fields in the order they give way, the
/// first never, and the unit they share.
pub(super) struct Figures {
    fields: Vec<String>,
    unit: &'static str,
}

impl Figures {
    fn why(s: &str) -> Self {
        Figures {
            fields: vec![s.to_string()],
            unit: "",
        }
    }

    /// The fields that fit in `w` columns: a whole field goes, last first,
    /// never part of one, so no number is left without its name or unit.
    fn text(&self, w: usize) -> String {
        let join = |n: usize| {
            let mut s = self.fields[..n].join(" · ");
            if !self.unit.is_empty() {
                s.push(' ');
                s.push_str(self.unit);
            }
            s
        };
        let mut n = self.fields.len();
        while n > 1 && join(n).chars().count() > w {
            n -= 1;
        }
        join(n)
    }
}

/// The name of a direction, its figures or why it has none, and its ink.
fn direction_parts(a: &App, rates: &[RatePoint], dir: Phase) -> (&'static str, Figures, Color) {
    let t = &a.theme;
    let ascii = glyphs_of(a) == Glyphs::Ascii;
    let name = match (dir, ascii) {
        (Phase::Download, false) => "DOWNLOAD ↓",
        (Phase::Download, true) => "DOWNLOAD v",
        (Phase::Upload, false) => "UPLOAD ↑",
        (Phase::Upload, true) => "UPLOAD ^",
    };
    let ink = if dir == Phase::Download {
        t.value
    } else {
        t.ok
    };
    let pts: Vec<&RatePoint> = rates.iter().filter(|p| p.phase == dir).collect();
    let peak = pts
        .iter()
        .map(|p| p.mbps)
        .reduce(f64::max)
        .map(|p| format!("peak {}", mbps_label(Some(p))));
    use crate::app::SpeedFigure as F;
    let mut fields: Vec<String> = match a.speed_figure(dir) {
        F::Live { now, avg } if !pts.is_empty() => vec![
            format!("now {}", mbps_label(now)),
            format!("avg {}", mbps_label(avg)),
        ],
        F::Live { .. } => return (name, Figures::why("waiting for the first interval"), t.dim),
        F::Run { avg } => vec![format!("run avg {}", mbps_label(avg))],
        F::Result {
            mbps,
            sampled,
            partial,
        } => {
            let mut v = vec![format!(
                "{} {}",
                if partial { "partial result" } else { "result" },
                mbps_label(Some(mbps))
            )];
            if let Some(s) = sampled {
                v.push(format!("sampled avg {}", mbps_label(Some(s))));
            }
            v
        }
        F::Stopped { avg, how } => vec![format!(
            "{}: sampled avg {}",
            how.to_lowercase(),
            mbps_label(avg)
        )],
        F::Saved { .. } | F::None => {
            let why = if dir == Phase::Upload && a.speed_cfg.download_only {
                "not run: download only"
            } else if a.speed_running {
                "not reached yet"
            } else {
                match a.speed_meter.ended {
                    Some("Cancelled") => "not reached: cancelled",
                    Some("Failed") => "not reached: the test failed",
                    _ => "not measured in this run",
                }
            };
            return (name, Figures::why(why), t.dim);
        }
    };
    fields.extend(peak);
    (
        name,
        Figures {
            fields,
            unit: "Mbps",
        },
        ink,
    )
}

/// One direction: the interval rate as a line and the engine's running
/// average as a dotted line, on this direction's own scale from zero and
/// on its own phase's elapsed time. Segments the meter broke stay apart.
fn direction_chart(
    f: &mut Frame,
    area: Rect,
    a: &App,
    rates: &[RatePoint],
    spans: &[PhaseSpan],
    dir: Phase,
) {
    let t = &a.theme;
    let (name, figures, ink) = direction_parts(a, rates, dir);
    let w = usize::from(area.width);
    let one = format!(" {name} · {}", figures.text(usize::MAX));
    // A title wider than the chart puts its figures on a second line; a
    // line still too wide drops whole fields, never a part of one.
    let two = one.chars().count() > w && area.height >= 6;
    if two {
        row(f, area, 0, fit(a, &format!(" {name}"), w), ink);
        let line = format!(" {}", figures.text(w.saturating_sub(1)));
        row(f, area, 1, fit(a, &line, w), ink);
    } else {
        let room = w.saturating_sub(name.chars().count() + 4);
        let line = format!(" {name} · {}", figures.text(room));
        row(f, area, 0, fit(a, &line, w), ink);
    }
    let head = 1 + u16::from(two);
    if area.height < head + 3 || area.width < 24 {
        return;
    }
    let pts: Vec<RatePoint> = rates.iter().filter(|p| p.phase == dir).copied().collect();
    if pts.is_empty() {
        return;
    }
    let gutter = 7u16;
    let pr = Rect::new(
        area.x + gutter,
        area.y + head,
        area.width - gutter,
        area.height - head - 1,
    );
    let want = if dir == Phase::Download {
        P::Download
    } else {
        P::Upload
    };
    let span = spans.iter().find(|s| s.phase == want);
    let start = phase_start(rates, spans, dir, a);
    let live = a.speed_running && a.speed_meter.phase == Some(dir) && !a.speed_recovery;
    let planned = start + a.speed_cfg.duration_secs.max(1) * 1000;
    let end = match span {
        Some(s) => a.speed_wall_start + s.end_ms,
        None if live => planned.max(pts.last().map_or(start, |p| p.at)),
        None => pts.last().map_or(start, |p| p.at),
    }
    .max(start + 1);
    let peak = pts.iter().map(|p| p.mbps).fold(0.0, f64::max);
    let top = plot::ceiling(peak).max(1.0);
    let ink = if dir == Phase::Download {
        t.value
    } else {
        t.ok
    };
    let split = |val: fn(&RatePoint) -> f64| {
        let mut segs: Vec<Vec<(u64, f64)>> = Vec::new();
        let mut prev = None;
        for p in &pts {
            if prev != Some(p.segment) {
                segs.push(Vec::new());
            }
            segs.last_mut().unwrap().push((p.at, val(p)));
            prev = Some(p.segment);
        }
        segs
    };
    let spec = Plot {
        w: pr.width.into(),
        h: pr.height.into(),
        lo: 0.0,
        hi: top,
        t0: start,
        t1: end,
        cursor: a
            .net
            .speed_inspect
            .and_then(|i| rates.get(i))
            .filter(|p| p.phase == dir)
            .map(|p| p.at),
        ticks: plot::ticks(top, pr.height.into()),
        times: plot::time_guides(start, end, pr.width.into(), 14),
        glyphs: glyphs_of(a),
    };
    let rate_cv = plot::line(&spec, &split(|p| p.mbps));
    let avg_spec = Plot {
        ticks: Vec::new(),
        times: Vec::new(),
        cursor: None,
        ..spec.clone()
    };
    let avg_cv = plot::line(&avg_spec, &split(|p| p.avg));
    rate_cv.paint(f.buffer_mut(), pr, |role| palette(t, role, ink));
    // The average never covers a rate cell; dotted strokes tell it apart
    // without colour.
    for y in 0..avg_cv.h {
        for x in 0..avg_cv.w {
            let Some(c) = avg_cv.get(x, y) else { continue };
            if c.role != plot::Role::Line
                || rate_cv
                    .get(x, y)
                    .is_some_and(|r| r.role != plot::Role::Grid)
            {
                continue;
            }
            let ch = match c.ch {
                '─' | '╴' | '╶' => '┄',
                '│' | '╵' | '╷' => '┆',
                '-' => '.',
                '|' => ':',
                ch => ch,
            };
            if let Some(cell) = f.buffer_mut().cell_mut((pr.x + x as u16, pr.y + y as u16)) {
                cell.set_char(ch).set_fg(t.accent);
            }
        }
    }
    let lab = Rect::new(area.x, pr.y, gutter, pr.height);
    row(f, lab, 0, format!("{:>6}", mbps_label(Some(top))), t.value);
    for &(y, v) in &rate_cv.rows {
        if y > 0 && y + 1 < spec.h {
            row(
                f,
                lab,
                y as u16,
                format!("{:>6}", mbps_label(Some(v))),
                t.dim,
            );
        }
    }
    row(f, lab, pr.height.saturating_sub(1), "     0", t.value);
    let axis = plot::clock_axis(&spec, |ts| {
        format!("{}s", (ts.saturating_sub(start) + 500) / 1000)
    });
    let tail = if live { " planned" } else { "" };
    row(
        f,
        area,
        area.height - 1,
        format!("Mbps   {axis}{tail}"),
        t.dim,
    );
}

/// PHASE LATENCY: the P50 of each phase of the newest saved run as a
/// horizontal bar from zero on one shared scale, with its replies and the
/// difference from the idle baseline. Nothing here judges the numbers.
fn phase_latency_bars(f: &mut Frame, area: Rect, a: &App) {
    let t = &a.theme;
    let inner = panel(f, area, a, "PHASE LATENCY · P50 ms");
    if inner.height < 2 || inner.width < 20 {
        return;
    }
    let saved = crate::history::latest_saved(&a.history).filter(|_| !a.speed_running);
    let Some(e) = saved else {
        let why: &[&str] = if a.speed_running {
            &[" measured with this run,", " shown when it ends"]
        } else {
            &[" no saved test yet"]
        };
        for (i, l) in why.iter().enumerate() {
            row(f, inner, i as u16, *l, t.dim);
        }
        return;
    };
    let Some(l) = &e.latency else {
        // An older run kept one loaded mean; it is never split.
        for (i, (p, s)) in phase_latency(e).into_iter().enumerate() {
            row(f, inner, (i * 2) as u16, format!(" {p}"), t.fg);
            row(f, inner, (i * 2 + 1) as u16, format!("   {s}"), t.dim);
        }
        if phase_latency(e).is_empty() {
            row(f, inner, 0, " this saved test kept no latency", t.dim);
        }
        return;
    };
    let phases = [
        (P::IdleBaseline, "IDLE"),
        (P::Download, "DOWNLOAD"),
        (P::Upload, "UPLOAD"),
        (P::Recovery, "RECOVERY"),
    ];
    let usable = |p: P| l.phase(p).filter(|x| x.coverage.usable());
    let idle = usable(P::IdleBaseline).and_then(|x| x.stats.p50_ms);
    let top = plot::ceiling(
        phases
            .iter()
            .filter_map(|(p, _)| usable(*p).and_then(|x| x.stats.p50_ms))
            .fold(0.0, f64::max),
    )
    .max(1.0);
    let ascii = glyphs_of(a) == Glyphs::Ascii;
    let bar_w = usize::from(inner.width).saturating_sub(10);
    let gap = u16::from(inner.height >= 9);
    for (i, (p, name)) in phases.iter().enumerate() {
        let y = i as u16 * (2 + gap);
        if y + 1 >= inner.height {
            break;
        }
        let x = l.phase(*p);
        let (bar, text, ink) = match x {
            Some(x) if x.coverage.usable() => {
                let v = x.stats.p50_ms;
                let delta = match (v, idle, *p) {
                    (_, _, P::IdleBaseline) => "baseline".to_string(),
                    (Some(v), Some(b), _) => format!("{:+.0} vs idle", v - b),
                    _ => "no idle baseline".into(),
                };
                let eighths = v.map_or(0, |v| {
                    ((v / top).clamp(0.0, 1.0) * (bar_w * 8) as f64).round() as usize
                });
                let bar = if ascii {
                    "#".repeat(eighths.div_ceil(8))
                } else {
                    const PART: [char; 8] = ['▏', '▎', '▍', '▌', '▋', '▊', '▉', '█'];
                    let mut s = "█".repeat(eighths / 8);
                    if eighths % 8 > 0 {
                        s.push(PART[eighths % 8 - 1]);
                    }
                    s
                };
                (
                    bar,
                    format!(
                        "{} ms n={}{} · {delta}",
                        v.map_or("-".into(), |v| format!("{v:.0}")),
                        x.stats.replies,
                        if x.coverage == C::Partial {
                            " partial"
                        } else {
                            ""
                        }
                    ),
                    if *p == P::IdleBaseline {
                        t.dim
                    } else {
                        t.value
                    },
                )
            }
            Some(x) => (
                String::new(),
                match x.coverage {
                    C::Cancelled => "cancelled".into(),
                    C::Insufficient => format!("too few replies (n={})", x.stats.replies),
                    _ => "not measured".into(),
                },
                t.dim,
            ),
            None => (String::new(), "not measured".into(), t.dim),
        };
        row(f, inner, y, format!(" {name:<9}{bar}"), ink);
        row(f, inner, y + 1, format!("          {text}"), t.fg);
    }
    let foot = inner.height - 1;
    if foot >= 4 * (2 + gap) {
        row(
            f,
            inner,
            foot,
            format!(" scale 0..{} ms · same run", trimmed(top)),
            t.dim,
        );
    }
}

/// The saved tests, newest right: for each run a download bar and an
/// upload bar side by side (Solution C spacing), the selected run in bold
/// with its figures, run numbers under the pairs, and how many are shown.
/// A missing upload is a `-` on the floor, never a zero bar.
pub(super) fn saved_tests(f: &mut Frame, area: Rect, a: &App) {
    let t = &a.theme;
    let len = a.history.len();
    let gutter = 6u16;
    let slots = (usize::from(area.width.saturating_sub(2 + gutter)) / 6).max(1);
    let shown_n = slots.min(len);
    let ascii = glyphs_of(a) == Glyphs::Ascii;
    let (dn, up) = if ascii {
        ("v down", "^ up")
    } else {
        ("↓ down", "↑ up")
    };
    let title = if len == 0 {
        "SAVED TESTS".to_string()
    } else {
        format!("SAVED TESTS · {dn} {up} Mbps · {shown_n} of {len} · newest right")
    };
    let inner = panel(f, area, a, &title);
    if inner.height == 0 || inner.width < 12 {
        return;
    }
    if len == 0 {
        row(
            f,
            inner,
            0,
            " No saved tests yet. T runs one; each run is saved.",
            t.dim,
        );
        return;
    }
    // `history` is newest first (End selects index 0); runs are numbered
    // from the oldest, and the pairs run oldest left to newest right.
    let num = |i: usize| len - i;
    let sel = a.net.history_index.min(len - 1);
    let up_of = |e: &crate::history::Entry| (upload(e) != "-").then_some(e.upload_bps / 1e6);
    if inner.height < 5 {
        row(
            f,
            inner,
            0,
            " Mbps down/up · newest first · too short for bars",
            t.dim,
        );
        let mut text = String::new();
        let mut shown = 0;
        for (i, e) in a.history.iter().enumerate() {
            let item = format!(
                "{}#{} {}/{}  ",
                if i == sel { ">" } else { "" },
                num(i),
                mbps_label(Some(e.download_bps / 1e6)),
                mbps_label(up_of(e))
            );
            if text.chars().count() + item.chars().count() + 10 > usize::from(inner.width) {
                break;
            }
            text.push_str(&item);
            shown += 1;
        }
        if shown < len {
            text.push_str(&format!("+{} older", len - shown));
        }
        row(f, inner, 1, format!(" {text}"), t.fg);
        return;
    }
    let pr = Rect::new(
        inner.x + gutter,
        inner.y + 1,
        inner.width.saturating_sub(gutter),
        inner.height - 2,
    );
    let ordered: Vec<usize> = (0..len).rev().collect();
    let pos = len - 1 - sel;
    let start = pos.min(len.saturating_sub(slots));
    let shown: Vec<usize> = ordered.iter().skip(start).take(slots).copied().collect();
    let k = shown.len() as u64;
    let peak = shown
        .iter()
        .flat_map(|&i| [Some(a.history[i].download_bps / 1e6), up_of(&a.history[i])])
        .flatten()
        .fold(0.0, f64::max);
    let top = plot::ceiling(peak).max(1.0);
    // Three bar slots per run: download, upload, a gap.
    let mut down: Vec<(u64, f64)> = Vec::new();
    let mut upv: Vec<(u64, f64)> = Vec::new();
    for (j, &i) in shown.iter().enumerate() {
        down.push((3 * j as u64, a.history[i].download_bps / 1e6));
        if let Some(u) = up_of(&a.history[i]) {
            upv.push((3 * j as u64 + 1, u));
        }
    }
    let w = (6 * shown.len())
        .saturating_sub(1)
        .min(usize::from(pr.width));
    let sel_j = shown.iter().position(|&i| i == sel);
    let spec = |cursor: Option<u64>| Plot {
        w,
        h: pr.height.into(),
        lo: 0.0,
        hi: top,
        t0: 0,
        t1: (3 * k).max(1),
        cursor,
        ticks: plot::ticks(top, pr.height.into()),
        times: Vec::new(),
        glyphs: glyphs_of(a),
    };
    let dc = plot::bars(&spec(sel_j.map(|j| 3 * j as u64)), &[down]);
    dc.paint(f.buffer_mut(), pr, |role| palette(t, role, t.value));
    let uc = plot::bars(&spec(sel_j.map(|j| 3 * j as u64 + 1)), &[upv]);
    for y in 0..uc.h {
        for x in 0..uc.w {
            if let Some(c) = uc.get(x, y) {
                if matches!(
                    c.role,
                    plot::Role::Top | plot::Role::Body | plot::Role::Zero | plot::Role::Over
                ) {
                    if let Some(cell) = f.buffer_mut().cell_mut((pr.x + x as u16, pr.y + y as u16))
                    {
                        cell.set_char(c.ch).set_fg(palette(t, c.role, t.ok));
                        if c.bold {
                            cell.modifier |= ratatui::style::Modifier::BOLD;
                        }
                    }
                }
            }
        }
    }
    for (j, &i) in shown.iter().enumerate() {
        if up_of(&a.history[i]).is_none() {
            let x = pr.x + (6 * j + 2) as u16;
            if x < pr.right() {
                f.buffer_mut().set_string(
                    x,
                    pr.bottom() - 1,
                    "-",
                    ratatui::style::Style::default().fg(t.dim),
                );
            }
        }
    }
    let lab = Rect::new(inner.x, pr.y, gutter, pr.height);
    row(f, lab, 0, format!("{:>5}", mbps_label(Some(top))), t.value);
    row(f, lab, pr.height.saturating_sub(1), "    0", t.value);
    let mut names = String::from("      ");
    for (j, &i) in shown.iter().enumerate() {
        let x = usize::from(gutter) + 6 * j;
        while names.chars().count() < x {
            names.push(' ');
        }
        names.push_str(&format!("{}#{}", if i == sel { ">" } else { "" }, num(i)));
    }
    row(f, inner, inner.height - 1, names, t.dim);
    let e = &a.history[sel];
    row(
        f,
        inner,
        0,
        format!(
            " #{} down {} · up {} Mbps · {}",
            num(sel),
            mbps_label(Some(e.download_bps / 1e6)),
            up_of(e).map_or("not measured".into(), |u| mbps_label(Some(u))),
            e.status.label()
        ),
        t.accent,
    );
}

/// The selected saved test against the saved test before it.
pub(super) fn compare_runs(f: &mut Frame, area: Rect, a: &App) {
    let t = &a.theme;
    // Newest first: the saved test before the selected one is the next index.
    let len = a.history.len();
    let sel = a.net.history_index.min(len.saturating_sub(1));
    let (cur, prev) = (a.history.get(sel), a.history.get(sel + 1));
    let title = match (cur, prev) {
        (Some(_), Some(_)) => format!("COMPARED WITH #{} · previous saved test", len - sel - 1),
        _ => "COMPARED WITH · previous saved test".into(),
    };
    let inner = panel(f, area, a, &title);
    let (Some(cur), Some(prev)) = (cur, prev) else {
        row(
            f,
            inner,
            0,
            " Nothing to compare: two saved tests are needed.",
            t.dim,
        );
        return;
    };
    let lat = |e: &crate::history::Entry, p: P| {
        e.latency
            .as_ref()
            .and_then(|l| l.phase(p))
            .filter(|x| x.coverage.usable())
            .and_then(|x| x.stats.p50_ms)
    };
    let ms = |v: Option<f64>| v.map_or("-".to_string(), |v| format!("{v:.1}"));
    let up = |e: &crate::history::Entry| match upload(e).as_str() {
        "-" => "n/a".to_string(),
        s => s.to_string(),
    };
    let now_s = a.net.now() / 1000;
    let rows: Vec<(&str, String, String, &str)> = vec![
        (
            "download",
            mbps_label(Some(cur.download_bps / 1e6)),
            mbps_label(Some(prev.download_bps / 1e6)),
            if prev.status == crate::history::Status::Partial {
                "partial run"
            } else {
                ""
            },
        ),
        (
            "upload",
            up(cur),
            up(prev),
            if upload(prev) == "-" {
                "not measured in the older test"
            } else {
                ""
            },
        ),
        (
            "idle ms",
            ms(lat(cur, P::IdleBaseline)),
            ms(lat(prev, P::IdleBaseline)),
            if prev.latency.is_none() {
                "no phase pings in the older test"
            } else {
                ""
            },
        ),
        (
            "load ms",
            ms(lat(cur, P::Download)),
            ms(lat(prev, P::Download)),
            "download phase",
        ),
        (
            "upload ms",
            ms(lat(cur, P::Upload)),
            ms(lat(prev, P::Upload)),
            "upload phase",
        ),
        (
            "recovery",
            ms(lat(cur, P::Recovery)),
            ms(lat(prev, P::Recovery)),
            "after upload",
        ),
        (
            "status",
            cur.status.label().into(),
            prev.status.label().into(),
            "as saved",
        ),
        (
            "age",
            super::super::tabs::age_label(cur.ended_unix, now_s),
            super::super::tabs::age_label(prev.ended_unix, now_s),
            "",
        ),
    ];
    row(
        f,
        inner,
        0,
        format!(
            "{:<12}{:>9} {:>9}  note",
            "",
            format!("#{}", len - sel),
            format!("#{}", len - sel - 1)
        ),
        t.dim,
    );
    for (i, (k, c, p, note)) in rows.into_iter().enumerate() {
        row(
            f,
            inner,
            i as u16 + 1,
            format!("{k:<12}{c:>9} {p:>9}  {note}"),
            t.fg,
        );
    }
}

/// The Speed & Quality states the approved Design C frames show, built from
/// synthetic saved tests and a synthetic run fed through the same entry
/// points a real run uses (`start_speed_test`, `on_speed_progress_at`).
/// States: ready, idle, download, upload, recovery, completed, cancelled,
/// failed, historical, partial.
#[cfg(test)]
pub(crate) fn speed_fixture(a: &mut App, state: &str) {
    use crate::network::{speed::PhaseLatency, stats::LatencyStats, ProbeRunId, ProbeState};
    let lat =
        |run: u64, idle: f64, down: f64, up: f64, rec: f64| crate::network::speed::LoadedLatency {
            run: ProbeRunId(run),
            host: "192.0.2.1".into(),
            timeline: Default::default(),
            phases: [
                (P::IdleBaseline, idle, 4),
                (P::Download, down, 8),
                (P::Upload, up, 6),
                (P::Recovery, rec, 4),
            ]
            .into_iter()
            .map(|(phase, p50, n)| PhaseLatency {
                phase,
                coverage: C::Complete,
                stats: LatencyStats {
                    p50_ms: Some(p50),
                    replies: n,
                    attempts: n,
                    ..Default::default()
                },
            })
            .collect(),
            download_delta_ms: Some(down - idle),
            upload_delta_ms: Some(up - idle),
        };
    let now_s = a.net.now() / 1000;
    let saved = |k: u64, down: f64, up: Option<f64>, partial: bool, with_lat: bool| {
        let mut e = crate::history::Entry::blank();
        e.download_bps = down * 1e6;
        if let Some(u) = up {
            e.upload_bps = u * 1e6;
            e.bytes_up = 1_000_000;
        }
        e.ended_unix = now_s.saturating_sub(3600 * k);
        e.started_unix = e.ended_unix.saturating_sub(24);
        if partial {
            e.status = crate::history::Status::Partial;
        }
        if with_lat {
            e.latency = Some(lat(k, 24.0, 63.0, 48.0, 26.0));
        }
        e
    };
    // Newest first, as the history is held.
    a.history = vec![
        saved(1, 0.4, None, true, false),
        saved(2, 132.0, Some(21.0), false, true),
        saved(3, 129.0, Some(20.4), false, true),
        saved(4, 141.0, Some(22.9), false, true),
        saved(5, 120.0, Some(19.5), false, false),
        saved(6, 135.0, None, false, false),
    ];
    if state == "ready" {
        return;
    }
    let (id, _, _) = a.start_speed_test();
    let run = crate::network::SPEED_RUN_BASE + id;
    let span = |phase: P, s: u64, e: u64, cancelled: bool| PhaseSpan {
        phase,
        run: ProbeRunId(run),
        start_ms: s,
        end_ms: e,
        outcome: if cancelled {
            ProbeState::Cancelled
        } else {
            ProbeState::Completed
        },
        coverage: if cancelled { C::Cancelled } else { C::Complete },
        cancelled,
        samples: 4,
    };
    if state == "idle" {
        return;
    }
    if state == "failed" {
        a.speed_running = false;
        a.speed_meter.ended = Some("Failed");
        a.speed_error = Some("HTTP 503 from the speed server".into());
        return;
    }
    // Download from 6 s to 14 s: 120 Mbit/s, a drop to 20, back to 120.
    let mut bytes = 0u64;
    let mut ms = 6000u64;
    let down_end = if state == "download" {
        11_000
    } else if state == "cancelled" {
        9_500
    } else {
        14_000
    };
    while ms <= down_end {
        let mbps = if (9_000..11_000).contains(&ms) {
            20.0
        } else {
            120.0
        };
        bytes += (mbps * 1e6 / 8.0 * 0.25) as u64;
        a.on_speed_progress_at(
            id,
            crate::speedtest::SpeedProgress {
                phase: Phase::Download,
                bytes,
                rate_bps: 0.0,
            },
            ms,
        );
        ms += 250;
    }
    if state == "download" {
        return;
    }
    // The transfer's own result: its bytes over the window from the start of
    // its first interval to its last tick, as `speedtest` measures it.
    let down_bytes = bytes;
    let down_mbps = down_bytes as f64 * 8.0 / ((down_end - 6000 + 250) as f64 / 1000.0) / 1e6;
    let base = a.speed_wall_start;
    if state == "cancelled" {
        a.net.phase(base, &span(P::IdleBaseline, 0, 6000, false));
        a.net.phase(base, &span(P::Download, 6000, 9500, true));
        a.speed_running = false;
        a.speed_meter.ended = Some("Cancelled");
        return;
    }
    let (mut bytes, up_end) = (0u64, if state == "upload" { 17_000 } else { 20_000 });
    let mut ms = 14_100u64;
    while ms <= up_end {
        bytes += (22.0e6 / 8.0 * 0.25) as u64;
        a.on_speed_progress_at(
            id,
            crate::speedtest::SpeedProgress {
                phase: Phase::Upload,
                bytes,
                rate_bps: 0.0,
            },
            ms,
        );
        ms += 250;
    }
    if state == "upload" {
        return;
    }
    // The transfers are over; the run is still live, measuring the recovery
    // pings (the worker marks it, `speed_watchdog` reads the mark).
    a.on_speed_recovery(id);
    if state == "recovery" {
        return;
    }
    for s in [
        span(P::IdleBaseline, 0, 6000, false),
        span(P::Download, 6000, 14_000, false),
        span(P::Upload, 14_000, 20_000, false),
        span(P::Recovery, 20_000, 24_000, false),
    ] {
        a.net.phase(base, &s);
    }
    a.speed_running = false;
    let partial = state == "partial";
    a.speed_meter.ended = Some(if partial { "Partial" } else { "Completed" });
    let up_mbps = bytes as f64 * 8.0 / ((up_end - 14_100 + 250) as f64 / 1000.0) / 1e6;
    a.speed = Some(crate::speedtest::SpeedResult {
        download_bps: down_mbps * 1e6,
        upload_bps: up_mbps * 1e6,
        down_bytes,
        up_bytes: bytes,
        partial,
        ..Default::default()
    });
    a.speed_result_run = Some(a.speed_run);
    let mut e = saved(0, down_mbps, Some(up_mbps), partial, true);
    e.ended_unix = now_s;
    e.latency = Some(lat(run, 25.1, 64.2, 49.4, 27.1));
    a.history.insert(0, e);
    if state == "historical" {
        a.net.history_index = 2;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) const STATES: [&str; 10] = [
        "ready",
        "idle",
        "download",
        "upload",
        "recovery",
        "completed",
        "cancelled",
        "failed",
        "historical",
        "partial",
    ];

    fn app() -> App {
        let mut a = App::new(
            crate::theme::by_name("dark"),
            crate::theme::GraphStyle::Braille,
            crate::app::View::Full,
            100,
            2000,
        );
        a.select_tab(crate::app::Tab::Network);
        a.net.classic = false;
        a.net.page = 2;
        a
    }

    #[test]
    fn the_plotted_average_is_the_engine_average() {
        let mut a = app();
        let (id, _, _) = a.start_speed_test();
        // 100 ms at 120 Mbit/s, then 900 ms at 20 Mbit/s.
        for (bytes, ms) in [(1u64, 0u64), (1_500_000, 100), (3_750_000, 1000)] {
            a.on_speed_progress_at(
                id,
                crate::speedtest::SpeedProgress {
                    phase: Phase::Download,
                    bytes,
                    rate_bps: 0.0,
                },
                ms,
            );
        }
        let rates: Vec<RatePoint> = a.net.rate_points();
        assert_eq!(rates.len(), 2, "{rates:?}");
        assert!((rates[0].mbps - 120.0).abs() < 0.01, "the interval rates");
        assert!((rates[1].mbps - 20.0).abs() < 0.01, "the interval rates");
        let engine = a.speed_meter.average.unwrap();
        // The plot draws the carried average, not a mean of the interval rates.
        let plotted = rates.last().unwrap().avg;
        let unweighted = rates.iter().map(|r| r.mbps).sum::<f64>() / rates.len() as f64;
        assert!((engine - 30.0).abs() < 0.01, "engine average {engine}");
        assert!((unweighted - 70.0).abs() < 0.01, "the mean that was drawn");
        assert!(
            (engine - plotted).abs() < 0.01,
            "the plotted average {plotted} is not the engine average {engine}"
        );
    }

    #[test]
    fn recovery_is_its_own_live_phase() {
        let mut a = app();
        speed_fixture(&mut a, "recovery");
        assert!(a.speed_running && a.speed_recovery);
        assert_eq!(
            state_word(&a),
            "RECOVERY · live",
            "the title during the recovery window"
        );
        assert!(
            phase_bar(&a).contains("RECOVERY"),
            "the phase bar during the recovery window: {}",
            phase_bar(&a)
        );
        // The transfers are over: no interval figure reads as live, and the
        // measured download and upload stay as results.
        let rates = a.net.rate_points();
        for dir in [Phase::Download, Phase::Upload] {
            let (title, _) = direction_title(&a, &rates, dir);
            assert!(!title.contains("now "), "not live in recovery: {title}");
            assert!(title.contains("run avg "), "the run figure stays: {title}");
        }
    }

    /// One App, every page: in recovery neither direction is
    /// live, both transfers keep their run figures, and the worker's mark
    /// reaches the App without an event.
    #[test]
    fn recovery_reads_the_same_on_every_page() {
        let mut a = app();
        speed_fixture(&mut a, "upload");
        a.speed_recovery = false;
        // A mark of another run on the same flag is not this run's.
        crate::worker::set_recovering(a.speed_run + 1, &a.speed_cancel, true);
        a.speed_watchdog();
        assert!(!a.speed_recovery, "another run's mark");
        crate::worker::set_recovering(a.speed_run + 1, &a.speed_cancel, false);
        // A second app with the same run id: its mark is not this app's.
        let mut b = app();
        speed_fixture(&mut b, "upload");
        assert_eq!(a.speed_run, b.speed_run);
        crate::worker::set_recovering(b.speed_run, &b.speed_cancel, true);
        assert!(!crate::worker::recovering(a.speed_run, &a.speed_cancel));
        crate::worker::set_recovering(b.speed_run, &b.speed_cancel, false);
        crate::worker::set_recovering(a.speed_run, &a.speed_cancel, true);
        a.speed_watchdog();
        crate::worker::set_recovering(a.speed_run, &a.speed_cancel, false);
        assert!(a.speed_recovery, "the worker's mark reached the App");
        let figs = crate::ui::network::overview::live_figures(&a);
        for (v, word) in &figs {
            assert_eq!(word, "run", "overview in recovery: {figs:?}");
            assert!(v.ends_with("Mbps"), "{figs:?}");
        }
        let rates = a.net.rate_points();
        for dir in [Phase::Download, Phase::Upload] {
            let (title, _) = direction_title(&a, &rates, dir);
            assert!(title.contains("run avg "), "{title}");
            assert!(!title.contains("now "), "{title}");
        }
        assert_eq!(state_word(&a), "RECOVERY · live");
    }

    /// A run that failed after measuring part of its download
    /// shows what was sampled, named as failed, never as a result.
    #[test]
    fn a_failed_run_is_never_a_result() {
        let mut a = app();
        speed_fixture(&mut a, "download");
        let id = a.speed_run;
        a.on_speed_done(id, Err("HTTP 503 from the speed server".into()));
        let rates = a.net.rate_points();
        let (down, _) = direction_title(&a, &rates, Phase::Download);
        assert!(down.contains("failed: sampled avg "), "{down}");
        assert!(!down.contains("result"), "{down}");
        let (up, _) = direction_title(&a, &rates, Phase::Upload);
        assert!(up.contains("not reached: the test failed"), "{up}");
        let figs = crate::ui::network::overview::live_figures(&a);
        assert_eq!(figs[0].1, "failed", "{figs:?}");
        assert_eq!(figs[1].0, "-", "{figs:?}");
    }

    /// The figure called `result` is the run's own transfer
    /// result, the one the saved test holds; the sampled average is named
    /// apart.
    #[test]
    fn the_result_is_the_saved_result() {
        let mut a = app();
        speed_fixture(&mut a, "completed");
        let e = crate::history::latest_saved(&a.history).unwrap().clone();
        let rates = a.net.rate_points();
        let (down, _) = direction_title(&a, &rates, Phase::Download);
        let (up, _) = direction_title(&a, &rates, Phase::Upload);
        // The fields share one unit at the end of the title.
        let want_d = format!("result {} ", mbps_label(Some(e.download_bps / 1e6)));
        let want_u = format!("result {} ", mbps_label(Some(e.upload_bps / 1e6)));
        assert!(
            down.ends_with(" Mbps") && up.ends_with(" Mbps"),
            "{down} / {up}"
        );
        assert!(down.contains(&want_d), "{down} / {want_d}");
        assert!(up.contains(&want_u), "{up} / {want_u}");
        assert!(down.contains("sampled avg "), "{down}");
        let figs = crate::ui::network::overview::live_figures(&a);
        assert_eq!(
            figs[0].0,
            format!("{} Mbps", mbps_label(Some(e.download_bps / 1e6)))
        );
        assert_eq!(figs[0].1, "result");
        // A figure from an earlier run never stands in for this one.
        a.speed_result_run = Some(a.speed_run.wrapping_sub(1));
        let (down, _) = direction_title(&a, &rates, Phase::Download);
        assert!(!down.contains("result"), "{down}");
    }

    /// Overview's empty trend rows say why they are empty: an older run is
    /// named with its age, a source that never measured says so.
    #[test]
    fn overview_says_no_samples_in_the_window() {
        let mut a = app();
        let mut e = crate::history::Entry::blank();
        e.download_bps = 50e6;
        e.upload_bps = 5e6;
        e.bytes_up = 1;
        e.started_unix = a.net.now() / 1000 - 7200;
        e.ended_unix = e.started_unix + 30;
        a.history.insert(0, e);
        a.net.page = 0;
        let frame = crate::ui::render_to_string(&a, 160, 45);
        assert!(
            frame.contains("no samples in the last 15 min · newest 2h"),
            "{frame}"
        );
        assert!(frame.contains("never measured in this session"), "{frame}");
    }

    /// Speed & Quality C with the approved split charts, read from the
    /// rendered frames: two charts on their own scales, side by side and of
    /// one height when wide, both present when narrow, the phase latency
    /// against the idle baseline, and a missing upload never drawn as zero.
    #[test]
    fn speed_c_split_charts_hold() {
        let mut a = app();
        speed_fixture(&mut a, "upload");
        let f = crate::ui::render_to_string(&a, 160, 45);
        let rows: Vec<&str> = f.lines().collect();
        let both = rows
            .iter()
            .position(|l| l.contains("DOWNLOAD ↓") && l.contains("UPLOAD ↑"));
        assert!(both.is_some(), "side by side at 160x45\n{f}");
        // Each chart has its own top label: the 22 Mbps upload is not drawn
        // on the 120 Mbps download scale.
        let y = both.unwrap() + 1;
        let tops: Vec<&str> = rows[y]
            .split(|c: char| !c.is_ascii_digit() && c != '.')
            .filter(|s| !s.is_empty())
            .collect();
        assert!(
            tops.len() >= 2 && tops[0] != tops[1],
            "two scales: {}",
            rows[y]
        );
        // Equal bodies: both axis rows (`Mbps   0s ...`) sit on one line.
        let axis = rows
            .iter()
            .filter(|l| l.matches("Mbps   0s").count() == 2)
            .count();
        assert_eq!(axis, 1, "one shared axis row for equal bodies\n{f}");
        let f80 = crate::ui::render_to_string(&a, 80, 24);
        assert!(f80.contains("DOWNLOAD") && f80.contains("UPLOAD"), "{f80}");
        // The phase latency of the newest saved run against idle.
        let mut a = app();
        speed_fixture(&mut a, "ready");
        let mut e = crate::history::Entry::blank();
        e.download_bps = 50e6;
        e.started_unix = a.net.now() / 1000 - 60;
        e.ended_unix = e.started_unix + 30;
        use crate::network::{speed::PhaseLatency, stats::LatencyStats, ProbeRunId};
        e.latency = Some(crate::network::speed::LoadedLatency {
            run: ProbeRunId(9),
            host: "192.0.2.1".into(),
            timeline: Default::default(),
            phases: [
                (P::IdleBaseline, 118.0),
                (P::Download, 362.0),
                (P::Upload, 332.0),
                (P::Recovery, 117.0),
            ]
            .into_iter()
            .map(|(phase, p50)| PhaseLatency {
                phase,
                coverage: C::Complete,
                stats: LatencyStats {
                    p50_ms: Some(p50),
                    replies: 6,
                    attempts: 6,
                    ..Default::default()
                },
            })
            .collect(),
            download_delta_ms: Some(244.0),
            upload_delta_ms: Some(214.0),
        });
        a.history.insert(0, e);
        let f = crate::ui::render_to_string(&a, 160, 45);
        for want in ["+244 vs idle", "+214 vs idle", "-1 vs idle", "118 ms n=6"] {
            assert!(f.contains(want), "{want}\n{f}");
        }
        assert!(
            f.contains("not measured"),
            "a missing upload is not a zero\n{f}"
        );
    }

    /// A speed title too wide for its chart drops whole fields:
    /// every `peak`, `avg` or `result` figure keeps its number, and the
    /// shared unit is never cut, on every state, mode and size.
    #[test]
    fn speed_titles_drop_whole_fields() {
        use crate::theme::GraphStyle;
        use crate::ui::plot::Glyphs;
        let modes = [
            (Glyphs::Portable, GraphStyle::Braille),
            (Glyphs::Enhanced, GraphStyle::Braille),
            (Glyphs::Ascii, GraphStyle::Ascii),
        ];
        let mut checked = 0;
        for state in [
            "download",
            "upload",
            "recovery",
            "completed",
            "cancelled",
            "failed",
            "partial",
            "historical",
        ] {
            for (glyphs, graph) in modes {
                let mut a = app();
                speed_fixture(&mut a, state);
                a.net.glyphs = glyphs;
                a.graph = graph;
                for (w, h) in [(80, 24), (120, 34), (200, 55)] {
                    let f = crate::ui::render_to_string(&a, w, h);
                    for l in f.lines().filter(|l| {
                        l.contains("peak ") || l.contains("avg ") || l.contains("result ")
                    }) {
                        checked += 1;
                        for (k, _) in l.match_indices("peak ") {
                            let rest = &l[k + 5..];
                            let num: String = rest
                                .chars()
                                .take_while(|c| c.is_ascii_digit() || *c == '.' || *c == '<')
                                .collect();
                            let after = &rest[num.len()..];
                            assert!(
                                !num.is_empty()
                                    && (after.starts_with(" Mbps") || after.starts_with(" · ")),
                                "{state} {w}x{h}: orphaned peak in {l:?}"
                            );
                        }
                        for cut in ["Mb…", "Mbp…", "Mb...", " M…", "peak…", "avg…"] {
                            assert!(!l.contains(cut), "{state} {w}x{h}: cut unit in {l:?}");
                        }
                    }
                }
            }
        }
        assert!(checked > 0);
    }

    #[test]
    fn previous_spans_do_not_leak_into_a_new_run() {
        let mut a = app();
        speed_fixture(&mut a, "completed");
        let first = last_run_spans(&a);
        assert_eq!(first.len(), 4, "the finished run has its spans");
        a.net.speed_inspect = Some(3);
        let (_id, _, _) = a.start_speed_test();
        assert!(a.net.rates.is_empty(), "start_speed_test clears the rates");
        assert_eq!(
            last_run_spans(&a),
            Vec::new(),
            "the new run draws no span of the previous run"
        );
        assert_eq!(
            a.net.speed_inspect, None,
            "the inspector does not survive a new run"
        );
    }

    #[test]
    fn speed_c_boxes_per_size() {
        for (w, h) in [
            (80, 24),
            (100, 30),
            (120, 34),
            (140, 40),
            (160, 45),
            (200, 50),
            (200, 55),
        ] {
            let mut a = app();
            speed_fixture(&mut a, "completed");
            let text = crate::ui::render_to_string(&a, w, h);
            assert!(text.contains("MEASUREMENT · completed"), "{w}x{h}\n{text}");
            assert!(text.contains("SAVED TESTS"), "{w}x{h}\n{text}");
            assert!(
                text.contains("idle 6s > download 8s > upload 6s > recovery 4s > results"),
                "{w}x{h}\n{text}"
            );
            assert_eq!(
                text.contains("COMPARED WITH #6"),
                w >= 120,
                "{w}x{h}\n{text}"
            );
            assert!(
                !text.contains("SPEEDTEST HISTORY"),
                "the legacy table is gone"
            );
            assert!(!text.contains('\u{2014}'));
        }
    }

    #[test]
    fn speed_scenarios_render() {
        for state in STATES {
            for (w, h) in [(80, 24), (120, 34), (160, 45)] {
                let mut a = app();
                speed_fixture(&mut a, state);
                let text = crate::ui::render_to_string(&a, w, h);
                let title = match state {
                    "ready" => "MEASUREMENT · ready · 6 saved",
                    "idle" => "MEASUREMENT · IDLE LATENCY · live",
                    "download" => "MEASUREMENT · DOWNLOAD · live",
                    "upload" => "MEASUREMENT · UPLOAD · live",
                    "recovery" => "MEASUREMENT · RECOVERY · live",
                    "completed" | "historical" => "MEASUREMENT · completed",
                    "cancelled" => "MEASUREMENT · cancelled",
                    "failed" => "MEASUREMENT · failed",
                    "partial" => "MEASUREMENT · partial",
                    _ => unreachable!(),
                };
                assert!(text.contains(title), "{state} {w}x{h}\n{text}");
                // A finite positive saved rate never reads as zero.
                assert!(!text.contains(" 0.0 Mbps"), "{state} {w}x{h}\n{text}");
                if state == "failed" {
                    assert!(text.contains("HTTP 503"), "{text}");
                }
                if state == "download" && w >= 120 {
                    // The 120 to 20 drop is the interval figure, not hidden by
                    // the running average.
                    assert!(text.contains("now 120"), "{text}");
                }
            }
        }
        // The 120 -> 20 -> 120 run: the interval series holds the drop, the
        // running average stays above it.
        let mut a = app();
        speed_fixture(&mut a, "completed");
        let down: Vec<f64> = a
            .net
            .rates
            .iter()
            .filter(|r| r.2 == Phase::Download)
            .map(|r| r.1)
            .collect();
        assert!(down.iter().any(|v| (v - 20.0).abs() < 0.5), "{down:?}");
        assert!(down.iter().filter(|v| (**v - 120.0).abs() < 0.5).count() > 10);
        let mean = down.iter().sum::<f64>() / down.len() as f64;
        assert!(mean > 60.0, "the average hides the drop: {mean}");
        // Saved upload unavailable and the 0.4 Mbps partial run.
        let text = crate::ui::render_to_string(&a, 160, 45);
        assert!(text.contains("0.4"), "{text}");
        assert!(text.contains("upload") && text.contains("n/a"), "{text}");
    }

    /// The PING strip says what the last `p` gave, whole, at every size this
    /// test tries, in every theme and both graph styles: a box from 100x28,
    /// a line below, and on the collapsed page only a result.
    #[test]
    fn n6_the_ping_strip_reads_the_last_ping() {
        use crate::worker::PingOutcome;
        let out = |host: &str, ok: bool, detail: &str| PingOutcome {
            host: host.into(),
            sent: 4,
            received: if ok { 3 } else { 0 },
            loss_pct: if ok { 25 } else { 100 },
            avg_ms: ok.then_some(12.34),
            ok,
            detail: detail.into(),
        };
        let failure = "cannot run ping: No such file or directory (os error 2)";
        let states: [(&str, &str, &str); 4] = [
            ("none", "not measured · p pings a host", ""),
            ("running", "192.0.2.7 · running", ""),
            (
                "ok",
                "192.0.2.7 · 3/4 · 25% loss · avg 12.3 ms",
                "ping 192.0.2.7 3/4 · 25%",
            ),
            (
                "failed",
                "192.0.2.9 · cannot run ping",
                "ping 192.0.2.9 failed",
            ),
        ];
        for (state, text, short) in states {
            for theme in crate::theme::names() {
                for graph in [
                    crate::theme::GraphStyle::Braille,
                    crate::theme::GraphStyle::Ascii,
                ] {
                    let mut a = app();
                    a.theme = crate::theme::by_name(theme);
                    a.graph = graph;
                    speed_fixture(&mut a, "historical");
                    match state {
                        "running" => {
                            a.ping_hosts = vec!["192.0.2.7".into()];
                            a.ping_runs.begin();
                        }
                        "ok" => a.ping = Some(out("192.0.2.7", true, "3/4 replies")),
                        "failed" => a.ping = Some(out("192.0.2.9", false, failure)),
                        _ => {}
                    }
                    for (w, h) in [(60, 12), (80, 24), (100, 28), (120, 40), (212, 68)] {
                        let frame = crate::ui::render_to_string(&a, w, h);
                        let at = format!("{state} {theme} {graph:?} {w}x{h}");
                        if w == 60 {
                            if !short.is_empty() {
                                assert!(frame.contains(short), "{at}\n{frame}");
                            }
                            continue;
                        }
                        assert!(frame.contains(text), "{at}\n{frame}");
                        if state == "failed" {
                            assert!(frame.contains(failure), "{at}\n{frame}");
                        }
                        assert_eq!(
                            frame.contains("PING · this host"),
                            w >= 100,
                            "{at}\n{frame}"
                        );
                    }
                }
            }
        }
        // The box never takes the place of a figure the panel shows.
        for fixture in ["historical", "completed", "download"] {
            let mut a = app();
            speed_fixture(&mut a, fixture);
            let figures = |r: Rect| {
                let backend = ratatui::backend::TestBackend::new(r.width, r.height);
                let mut t = ratatui::Terminal::new(backend).unwrap();
                t.draw(|f| measurement_panel(f, r, &a)).unwrap();
                let buf = t.backend().buffer().clone();
                let text: String = buf.content().iter().map(|c| c.symbol()).collect();
                let mut runs: Vec<String> = text
                    .split(|c: char| !c.is_ascii_digit())
                    .filter(|d| !d.is_empty())
                    .map(String::from)
                    .collect();
                runs.sort();
                runs
            };
            for (w, h) in [(100, 24), (120, 36), (212, 64)] {
                let meas_h = (h * 2 / 3).max(10).min(h - 5);
                let cut = strip_cut(Rect::new(0, 0, w, h), meas_h, &ping_strip(&a).0);
                assert!(cut > 0, "{fixture} {w}x{h}");
                let full = figures(Rect::new(0, 0, w, meas_h));
                let less = figures(Rect::new(0, 0, w, meas_h - cut));
                assert_eq!(less, full, "{fixture} {w}x{h}");
            }
        }
    }

    /// O2: a host too long for the PING line or box is shortened with the
    /// mark, and the figures after it stay whole.
    #[test]
    fn o2_a_long_host_keeps_the_figures() {
        use crate::worker::PingOutcome;
        let host =
            "a-very-long-host-name-a-very-long-host-name-segment-012.example.net".to_string();
        assert_eq!(host.chars().count(), 67);
        let failure = "cannot run ping: No such file or directory (os error 2)";
        for ok in [true, false] {
            for graph in [
                crate::theme::GraphStyle::Braille,
                crate::theme::GraphStyle::Ascii,
            ] {
                let mut a = app();
                a.graph = graph;
                speed_fixture(&mut a, "historical");
                a.ping = Some(PingOutcome {
                    host: host.clone(),
                    sent: 4,
                    received: if ok { 3 } else { 0 },
                    loss_pct: if ok { 25 } else { 100 },
                    avg_ms: ok.then_some(12.34),
                    ok,
                    detail: if ok {
                        "3/4 replies".into()
                    } else {
                        failure.into()
                    },
                });
                let mark = if glyphs_of(&a) == Glyphs::Ascii {
                    "..."
                } else {
                    "…"
                };
                for (w, h) in [(80, 24), (99, 28), (100, 28)] {
                    let frame = crate::ui::render_to_string(&a, w, h);
                    let at = format!("ok {ok} {graph:?} {w}x{h}");
                    // The PING box's rows or the line in the legend row.
                    let lines: Vec<&str> = frame
                        .lines()
                        .filter(|l| l.contains("a-very-long") || l.contains(" ping "))
                        .collect();
                    assert!(!lines.is_empty(), "{at}\n{frame}");
                    let all = lines.join("\n");
                    if ok {
                        assert!(all.contains("3/4 · 25% loss · avg 12.3 ms"), "{at}\n{all}");
                        assert!(!all.contains(&host), "{at}: the host is whole\n{all}");
                        assert!(all.contains(&format!("{mark} · 3/4")), "{at}\n{all}");
                    } else {
                        assert!(
                            all.contains(failure) || all.contains(mark),
                            "{at}: the detail ends without a mark\n{all}"
                        );
                    }
                }
            }
        }
    }
}
