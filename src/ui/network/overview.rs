//! Overview, design B (Compact Operations): six figures with their source,
//! the last quarter hour one row per source, the selected target's RTT
//! when the terminal is tall, then the state and the important events.
use super::*;
use crate::network::radio::CorrelationEvent;

/// The quarter hour the trend rows cover.
const TREND_MS: u64 = 15 * 60_000;

/// One figure of the strip: label, value, where it came from.
struct Figure {
    label: &'static str,
    value: String,
    source: String,
}

fn figures(a: &App) -> [Figure; 6] {
    let n = &a.net;
    let s = n.stats();
    let host = |has: bool| {
        if !has {
            "-".to_string()
        } else if n.replay.is_some() {
            "replay".into()
        } else if n.lifecycle().is_live() {
            "host · live".into()
        } else {
            "host".into()
        }
    };
    let tcp = n.key().is_some_and(|k| k.kind == ProbeKind::Tcp);
    let [(down, down_src), (up, up_src)] = live_figures(a);
    let sinr = a.snap.as_ref().and_then(|s| s.signal.sinr_db);
    let (router, router_src) = router_freshness(a);
    [
        Figure {
            label: "RTT P50",
            value: s
                .p50_ms
                .map_or("-".into(), |v| format!("{} ms", trimmed(v))),
            source: host(s.p50_ms.is_some()),
        },
        Figure {
            label: "LOSS",
            value: if tcp {
                "n/a TCP".into()
            } else {
                s.loss_pct.map_or("-".into(), |l| format!("{l:.1} %"))
            },
            source: host(s.loss_pct.is_some()),
        },
        Figure {
            label: "DOWN",
            value: down,
            source: down_src,
        },
        Figure {
            label: "UP",
            value: up,
            source: up_src,
        },
        Figure {
            label: "SINR",
            value: sinr.map_or("-".into(), |v| format!("{v:.1} dB")),
            source: if sinr.is_some() {
                "router".into()
            } else {
                "-".into()
            },
        },
        Figure {
            label: "ROUTER",
            value: router,
            source: router_src,
        },
    ]
}

/// DOWN and UP with their source. A live reading belongs to the phase that
/// measured it: during the upload, DOWN shows the finished download's
/// average of this run (`run`), never the upload rate. Outside a run the
/// newest saved test fills both (`saved`); an upload it did not measure
/// stays `-`.
pub(super) fn live_figures(a: &App) -> [(String, String); 2] {
    use crate::app::SpeedFigure as F;
    use crate::speedtest::Phase;
    let mb = |v: Option<f64>| match v {
        Some(v) => format!("{} Mbps", mbps_label(Some(v))),
        None => "-".to_string(),
    };
    let one = |dir: Phase| match a.speed_figure(dir) {
        F::Live { now: Some(v), .. } => (mb(Some(v)), "live".to_string()),
        F::Live { now: None, .. } => ("-".into(), "measuring".into()),
        F::Run { avg } => (mb(avg), "run".into()),
        F::Result { mbps, partial, .. } => (
            mb(Some(mbps)),
            if partial { "partial" } else { "result" }.into(),
        ),
        F::Stopped { avg, how } => (mb(avg), how.to_lowercase()),
        F::Saved { mbps } => (mb(Some(mbps)), "saved".into()),
        F::None if a.speed_running && a.speed_meter.phase.is_none() && dir == Phase::Download => {
            ("-".into(), "starting".into())
        }
        F::None => ("-".into(), "-".into()),
    };
    [one(Phase::Download), one(Phase::Upload)]
}

fn router_freshness(a: &App) -> (String, String) {
    if a.net.replay.is_some() {
        return ("recorded".into(), "replay".into());
    }
    match (a.snap.as_ref(), a.age()) {
        (Some(_), Some(age)) => {
            let ms = age.as_millis() as u64;
            let word = if ms > a.refresh_ms.max(2000).saturating_mul(3) {
                "stale"
            } else {
                "fresh"
            };
            (format!("{word} {}", duration_label(ms)), "router".into())
        }
        (Some(_), None) => ("read".into(), "router".into()),
        _ => ("not read".into(), "-".into()),
    }
}

pub(super) fn overview(f: &mut Frame, r: Rect, a: &App) {
    let n = &a.net;
    let stale = a.refresh_ms.max(2000).saturating_mul(3);
    overview_strip(f, Rect::new(r.x, r.y, r.width, 3), a);
    let mut y = r.y + 4;
    let trend_h = 5u16;
    trend_rows(
        f,
        Rect::new(r.x, y, r.width, trend_h.min(r.bottom().saturating_sub(y))),
        a,
    );
    y += trend_h;
    let left = r.bottom().saturating_sub(y);
    // The selected target's RTT takes the rows a tall terminal has to spare,
    // as the design does from 40 rows up.
    if left >= 22 {
        let chart_h = left - 12;
        let title = match n.key() {
            Some(k) => format!("RTT {} · last run · ms", k.target.host),
            None => "RTT · no target".into(),
        };
        let inner = panel(f, Rect::new(r.x, y, r.width, chart_h), a, &title);
        let segs = series(n);
        rtt_chart(f, inner, a, &RttInput::selected(n, &segs));
        y += chart_h;
    }
    let rest = Rect::new(r.x, y, r.width, r.bottom().saturating_sub(y));
    if rest.height < 3 {
        return;
    }
    let events = n.marks(stale).to_vec();
    let state = state_lines(
        a,
        usize::from(if r.width >= 100 { r.width / 2 } else { r.width }).saturating_sub(4),
    );
    // Each box ends on its content: a tall pane leaves the surplus unpainted
    // instead of drawing a frame around blank rows.
    let fit = |lines: usize, room: u16| (lines as u16 + 2).min(room);
    let ev_lines = events.len().max(1);
    if r.width >= 100 {
        let lw = rest.width / 2;
        state_card(
            f,
            Rect::new(rest.x, rest.y, lw, fit(state.len(), rest.height)),
            a,
            &state,
        );
        event_card(
            f,
            Rect::new(
                rest.x + lw + 1,
                rest.y,
                rest.width - lw - 1,
                fit(ev_lines, rest.height),
            ),
            a,
            &events,
        );
    } else {
        let sh = fit(state.len(), 5u16.min(rest.height));
        state_card(f, Rect::new(rest.x, rest.y, rest.width, sh), a, &state);
        if rest.height > sh + 2 {
            event_card(
                f,
                Rect::new(
                    rest.x,
                    rest.y + sh,
                    rest.width,
                    fit(ev_lines, rest.height - sh),
                ),
                a,
                &events,
            );
        }
    }
}

fn overview_strip(f: &mut Frame, r: Rect, a: &App) {
    let t = &a.theme;
    let figs = figures(a);
    let col = (r.width / 6).max(1);
    for (i, fig) in figs.iter().enumerate() {
        let x = r.x + col * i as u16;
        let cell = Rect::new(x, r.y, col.saturating_sub(1), r.height);
        row(f, cell, 0, format!(" {}", fig.label), t.dim);
        row(
            f,
            cell,
            1,
            format!(" {}", fig.value),
            if fig.value == "-" { t.dim } else { t.value },
        );
        row(f, cell, 2, format!(" {}", fig.source), t.dim);
    }
}

/// One character per column for `values` over `cols` columns: an eighth
/// block per level, a blank where the column has no sample. Never a zero
/// bar for a column nobody measured.
fn spark(cols: &[Option<f64>], ascii: bool) -> String {
    const UNI: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    const ASC: [char; 8] = ['_', '.', ':', '-', '=', '+', '*', '#'];
    let vals: Vec<f64> = cols.iter().flatten().copied().collect();
    if vals.is_empty() {
        return String::new();
    }
    let lo = vals.iter().copied().fold(f64::INFINITY, f64::min);
    let hi = vals.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    cols.iter()
        .map(|v| match v {
            None => ' ',
            Some(v) => {
                let k = if hi > lo {
                    (((v - lo) / (hi - lo)) * 7.0).round() as usize
                } else {
                    3
                };
                if ascii {
                    ASC[k.min(7)]
                } else {
                    UNI[k.min(7)]
                }
            }
        })
        .collect()
}

/// The median of the samples in each of `w` columns over `t0..t1`.
fn bucket(
    points: impl Iterator<Item = (u64, f64)>,
    t0: u64,
    t1: u64,
    w: usize,
) -> Vec<Option<f64>> {
    let mut cols: Vec<Vec<f64>> = vec![Vec::new(); w];
    for (t, v) in points.filter(|(t, _)| (t0..=t1).contains(t)) {
        let x = UnifiedChart::project(t - t0, (t1 - t0).max(1), w).min(w.saturating_sub(1));
        cols[x].push(v);
    }
    cols.into_iter()
        .map(|mut c| {
            if c.is_empty() {
                None
            } else {
                c.sort_by(f64::total_cmp);
                Some(c[c.len() / 2])
            }
        })
        .collect()
}

fn trend_rows(f: &mut Frame, area: Rect, a: &App) {
    let t = &a.theme;
    let n = &a.net;
    let inner = panel(
        f,
        area,
        a,
        "LAST 15 MIN · one row per source · newest right",
    );
    if inner.height == 0 || inner.width < 16 {
        return;
    }
    let label_w = 12u16;
    let w = usize::from(inner.width.saturating_sub(label_w + 2));
    let t1 = n.now();
    let t0 = t1.saturating_sub(TREND_MS);
    let ascii = glyphs_of(a) == Glyphs::Ascii;
    let rtt = bucket(
        n.rows()
            .iter()
            .filter_map(|s| Some((s.at_unix_ms, s.rtt_ms?))),
        t0,
        t1,
        w,
    );
    let sinr = bucket(
        n.radio
            .samples()
            .filter_map(|s| Some((s.at_ms, f64::from(s.sinr_db?)))),
        t0,
        t1,
        w,
    );
    let lines: [(&str, String); 3] = [
        ("RTT ms", spark(&rtt, ascii)),
        ("SINR dB", spark(&sinr, ascii)),
        ("speed test", {
            let mut row_s: Vec<char> = vec![if ascii { '.' } else { '·' }; w];
            for e in &a.history {
                let at = e.started_unix.saturating_mul(1000);
                if (t0..=t1).contains(&at) && w > 0 {
                    let x = UnifiedChart::project(at - t0, (t1 - t0).max(1), w).min(w - 1);
                    row_s[x] = if ascii { '#' } else { '▮' };
                }
            }
            if a.speed_running && w > 0 {
                row_s[w - 1] = if ascii { '>' } else { '▶' };
            }
            row_s.into_iter().collect()
        }),
    ];
    // An empty row says whether anything was ever measured and, when it
    // was, how old the newest reading is: "Not measured" alone read as
    // never measured next to a valid older run.
    let newest = [
        n.rows()
            .iter()
            .filter(|s| s.rtt_ms.is_some())
            .map(|s| s.at_unix_ms)
            .max(),
        n.radio
            .samples()
            .filter(|s| s.sinr_db.is_some())
            .map(|s| s.at_ms)
            .max(),
        a.history
            .iter()
            .map(|e| e.started_unix.saturating_mul(1000))
            .max(),
    ];
    for (i, (label, line)) in lines.iter().enumerate() {
        if i as u16 >= inner.height {
            break;
        }
        let quiet = line.chars().all(|c| matches!(c, ' ' | '.' | '·'));
        let body = match (quiet, newest[i]) {
            (false, _) => line.clone(),
            (true, Some(at)) if at < t0 => format!(
                "no samples in the last 15 min · newest {} ago",
                duration_label(t1 - at)
            ),
            (true, _) if n.replay.is_some() => "Not recorded".into(),
            (true, _) => "never measured in this session".into(),
        };
        row(
            f,
            inner,
            i as u16,
            format!(" {label:<10} {body}"),
            if i == 2 { t.dim } else { t.value },
        );
    }
}

type Line = (String, ratatui::style::Color);

/// The STATE card: the selected target, the saved test, the router and its
/// radio, each line naming where it came from.
fn state_lines(a: &App, room: usize) -> Vec<Line> {
    let t = &a.theme;
    let n = &a.net;
    let s = n.stats();
    let mut lines: Vec<Line> = Vec::new();
    match n.key() {
        Some(k) => {
            let last = n.rows().last().map_or("never".to_string(), |x| {
                format!(
                    "{} ago",
                    duration_label(n.now().saturating_sub(x.at_unix_ms))
                )
            });
            lines.push((
                format!(
                    " Target {} {}  {} · last run {last}",
                    k.target.host,
                    if k.kind == ProbeKind::Tcp {
                        "TCP"
                    } else {
                        "ICMP"
                    },
                    n.lifecycle().label()
                ),
                t.fg,
            ));
            if s.replies > 0 {
                lines.push((
                    format!(
                        " RTT P50 {}  P95 {}  max {} ms  n={}",
                        value(s.p50_ms),
                        value(s.p95_ms),
                        value(s.max_ms),
                        s.replies
                    ),
                    t.value,
                ));
            } else {
                lines.push((format!(" RTT · {}", absent(n)), t.dim));
            }
            lines.push((
                if k.kind == ProbeKind::Tcp {
                    format!(
                        " TCP refused {}  no reply {}  jitter {} ms",
                        s.refused,
                        s.no_reply,
                        value(s.jitter_ms)
                    )
                } else {
                    format!(
                        " Loss {}  jitter {} ms",
                        s.loss_pct.map_or("-".into(), |l| format!("{l:.1} %")),
                        value(s.jitter_ms)
                    )
                },
                t.fg,
            ));
        }
        None => {
            lines.push((" No target yet · Latency page, u adds one".into(), t.dim));
            if n.replay.is_none() {
                lines.push((
                    " Enter on Latency starts a run; nothing runs by itself".into(),
                    t.dim,
                ));
            }
        }
    }
    match crate::history::latest_saved(&a.history) {
        Some(e) => {
            let saved = last_test(e, n.now() / 1000);
            lines.push((format!(" Saved test{}", saved[3]), t.fg));
            lines.push((saved[0].clone(), t.value));
            lines.push((saved[1].clone(), t.dim));
            if !saved[2].is_empty() {
                lines.push((saved[2].clone(), t.dim));
            }
        }
        None => lines.push((
            " Saved test · none yet · T on Speed & Quality".into(),
            t.dim,
        )),
    }
    if let Some(snap) = &a.snap {
        lines.push((
            format!(
                " Router {} · {}",
                snap.device.name.as_deref().unwrap_or(&snap.router),
                router_freshness(a).0
            ),
            t.fg,
        ));
        lines.push((
            format!(
                " WAN {} · reported {}",
                snap.device.wan_ip.as_deref().unwrap_or("-"),
                snap.connection.status
            ),
            t.fg,
        ));
        let wifi = snap.clients.iter().filter(|c| c.freq.is_some()).count();
        lines.push((
            format!(
                " Clients {} listed · wifi {wifi} · wired {}",
                snap.clients.len(),
                snap.clients.len() - wifi
            ),
            t.fg,
        ));
        lines.push((
            format!(
                " Radio {} · ENDC {}",
                snap.connection.net_type,
                super::super::tabs::nr_link(snap, room.saturating_sub(18))
            ),
            t.dim,
        ));
    } else {
        lines.push((" Router not read yet".into(), t.dim));
    }
    lines
}

fn state_card(f: &mut Frame, area: Rect, a: &App, lines: &[Line]) {
    let inner = panel(f, area, a, "STATE · live · saved · router reported");
    for (i, (l, c)) in lines.iter().enumerate() {
        if i as u16 >= inner.height {
            break;
        }
        row(f, inner, i as u16, l.clone(), *c);
    }
}

fn event_card(f: &mut Frame, area: Rect, a: &App, events: &[CorrelationEvent]) {
    let t = &a.theme;
    let inner = panel(f, area, a, "EVENTS · important only");
    if events.is_empty() {
        row(
            f,
            inner,
            0,
            if a.net.replay.is_some() {
                " No events recorded"
            } else {
                " No events yet · they appear as measurements and radio reads arrive"
            },
            t.dim,
        );
        return;
    }
    let w = usize::from(inner.width);
    for (i, e) in events.iter().rev().take(inner.height.into()).enumerate() {
        let detail = if e.detail.is_empty() {
            String::new()
        } else {
            format!("  {}", e.detail)
        };
        let line = format!(
            " {} {} {}{}{}",
            crate::signal_history::local_clock_ms(e.at_ms)
                .chars()
                .take(8)
                .collect::<String>(),
            correlation::event_letter(e.kind),
            e.kind.label().to_lowercase(),
            if e.evidence == crate::network::radio::Evidence::Inferred {
                " (inferred)"
            } else {
                ""
            },
            detail
        );
        let line = if line.chars().count() > w {
            let mut s: String = line.chars().take(w.saturating_sub(1)).collect();
            s.push('…');
            s
        } else {
            line
        };
        row(f, inner, i as u16, line, t.fg);
    }
}
