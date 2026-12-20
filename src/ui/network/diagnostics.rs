//! Diagnostics, design B (Connectivity Inspector): the targets with their
//! state and age, the measurement slots and the local and router checks on
//! the left; the selected target's inspector, its attempts, the activity and
//! the reply distribution on the right, the radio context when there is room.
//! Statistics are the engine's (`NetworkView::stats`), as on every page.
use super::*;
use crate::network::{stats::WindowKey, NetworkSample};

fn proto(k: &WindowKey) -> String {
    match (k.kind, k.target.port) {
        (ProbeKind::Tcp, Some(p)) => format!("TCP {p}"),
        (ProbeKind::Tcp, None) => "TCP".into(),
        (ProbeKind::Icmp, _) => "ICMP".into(),
    }
}

/// The state word of a stream: running while a job holds it, else what its
/// newest attempt says.
fn stream_state(n: &NetworkView, k: &WindowKey, rows: &[NetworkSample]) -> String {
    if n.active().any(|(_, key, _, cancel)| key == k && !cancel) {
        return "running".into();
    }
    match rows.last() {
        None => "not measured".into(),
        Some(s) => {
            let run: Vec<&NetworkSample> = rows.iter().filter(|r| r.run == s.run).collect();
            let replies = run
                .iter()
                .filter(|r| r.outcome == ProbeOutcome::Success)
                .count();
            if replies == run.len() {
                "completed successfully".into()
            } else if replies == 0 {
                format!("no reply · {}", s.outcome.label())
            } else {
                format!("completed · {replies}/{} replies", run.len())
            }
        }
    }
}

pub(super) fn diagnostics(f: &mut Frame, r: Rect, a: &App) {
    let left_w = match r.width {
        0..=99 => 34,
        100..=139 => 38,
        _ => 44,
    }
    .min(r.width / 2);
    let left = Rect::new(r.x, r.y, left_w, r.height);
    let right = Rect::new(r.x + left_w + 1, r.y, r.width - left_w - 1, r.height);
    let radio_h = if r.width >= 160 && r.height >= 40 {
        13
    } else {
        0
    };
    target_list(
        f,
        Rect::new(left.x, left.y, left.width, left.height - radio_h),
        a,
    );
    if radio_h > 0 {
        radio_context(
            f,
            Rect::new(left.x, left.bottom() - radio_h, left.width, radio_h),
            a,
        );
    }
    let insp_h = 8.min(right.height / 2);
    inspector(f, Rect::new(right.x, right.y, right.width, insp_h), a);
    let rest = Rect::new(
        right.x,
        right.y + insp_h,
        right.width,
        right.height - insp_h,
    );
    if rest.height < 3 {
        return;
    }
    if r.width >= 140 {
        let half = rest.width / 2;
        attempts_table(f, Rect::new(rest.x, rest.y, half, rest.height), a);
        let side = Rect::new(
            rest.x + half + 1,
            rest.y,
            rest.width - half - 1,
            rest.height,
        );
        let dist_h = if rest.height >= 22 {
            rest.height * 9 / 20
        } else {
            0
        };
        activity_log(
            f,
            Rect::new(side.x, side.y, side.width, side.height - dist_h),
            a,
        );
        if dist_h > 0 {
            let rtts: Vec<f64> = a.net.visible().iter().filter_map(|s| s.rtt_ms).collect();
            super::correlation::rtt_distribution(
                f,
                Rect::new(side.x, side.bottom() - dist_h, side.width, dist_h),
                a,
                &rtts,
            );
        }
    } else if a.net.attempts_view {
        attempts_table(f, rest, a);
    } else {
        activity_log(f, rest, a);
    }
}

/// TARGETS with state and age, then the slots and the local and router
/// checks as far as the box has room.
pub(super) fn target_list(f: &mut Frame, area: Rect, a: &App) {
    let n = &a.net;
    let t = &a.theme;
    let streams = n.streams();
    let title = if area.width >= 40 {
        format!("TARGETS · {} · u add · o protocol", streams.len())
    } else {
        "TARGETS".into()
    };
    let inner = panel(f, area, a, &title);
    let w = usize::from(inner.width);
    let mut lines: Vec<(String, Color)> = Vec::new();
    if streams.is_empty() {
        lines.push((" No target yet: u adds one.".into(), t.dim));
        lines.push((String::new(), t.fg));
    }
    let now = n.now();
    for (k, rows, sel) in &streams {
        lines.push((
            format!(
                "{}{}  {}",
                if *sel { ">" } else { " " },
                k.target.host,
                proto(k)
            ),
            if *sel { t.accent } else { t.fg },
        ));
        let age = rows.last().map_or("never".into(), |s| {
            format!("{} ago", duration_label(now.saturating_sub(s.at_unix_ms)))
        });
        lines.push((format!("  {}  {age}", stream_state(n, k, rows)), t.dim));
        lines.push((String::new(), t.fg));
    }
    if inner.height >= 30 {
        lines.push((" MEASUREMENT SLOTS".into(), t.accent));
        let busy: Vec<_> = n.active().collect();
        for i in 0..crate::network::probe::PROBE_SLOTS {
            lines.push((
                match busy.get(i) {
                    Some((id, k, secs, cancel)) => format!(
                        " slot {} {} #{id} {} {secs}s",
                        i + 1,
                        if *cancel { "cancelling" } else { "busy" },
                        k.target.host
                    ),
                    None => format!(" slot {} free", i + 1),
                },
                t.fg,
            ));
        }
        lines.push((String::new(), t.fg));
    }
    lines.push((" LOCAL AND ROUTER".into(), t.accent));
    match &n.host {
        Some(h) => {
            for i in h.interfaces.iter().filter(|i| i.name != "lo").take(3) {
                let up = i.state.as_deref() == Some("up");
                lines.push((
                    format!(
                        " Interface {}  {}",
                        i.name,
                        if up { "available" } else { "unavailable" }
                    ),
                    if up { t.fg } else { t.warn },
                ));
                lines.push((
                    format!(
                        "   operstate {} · MTU {}",
                        i.state.as_deref().unwrap_or("unknown"),
                        i.mtu.map_or("-".into(), |m| m.to_string())
                    ),
                    t.dim,
                ));
            }
        }
        None => lines.push((" Interfaces  not read yet (r on Topology)".into(), t.dim)),
    }
    lines.push((format!(" Host {}", route(n)), t.fg));
    lines.push((format!("   {}", reach(n)), t.dim));
    let api = if n.replay.is_some() {
        "recorded".to_string()
    } else if n.preview {
        "preview".into()
    } else if a.snap.is_none() {
        "not read".into()
    } else if a.stale() {
        "stale".into()
    } else {
        "completed successfully".into()
    };
    lines.push((format!(" Router API  {api}"), t.fg));
    lines.push((
        format!(
            "   {} · poll {} ms",
            a.age().map_or("never read".into(), |d| format!(
                "last read {}",
                duration_label(d.as_millis() as u64)
            )),
            a.refresh_ms
        ),
        t.dim,
    ));
    for (i, (l, c)) in lines
        .into_iter()
        .take(usize::from(inner.height))
        .enumerate()
    {
        row(f, inner, i as u16, fit(a, &l, w), c);
    }
}

/// The selected target's figures from the engine: attempts by outcome,
/// percentiles, the loss its protocol defines, the timeout policy.
fn inspector(f: &mut Frame, area: Rect, a: &App) {
    let n = &a.net;
    let t = &a.theme;
    let Some(k) = n.key() else {
        let inner = panel(f, area, a, "NO TARGET");
        row(
            f,
            inner,
            0,
            " u adds a host to measure; Enter runs it.",
            t.dim,
        );
        return;
    };
    let rows = n.visible();
    let state = n
        .streams()
        .into_iter()
        .find(|(key, _, _)| *key == k)
        .map_or("not measured".into(), |(key, rows, _)| {
            stream_state(n, key, rows)
        });
    let block =
        super::super::tabs::decision_panel(format!("{} {} · {state}", proto(k), k.target.host), t);
    let inner = block.inner(area);
    f.render_widget(block, area);
    let s = n.stats();
    let ms = |v: Option<f64>| v.map_or("-".into(), trimmed);
    let mut lines = vec![
        format!(
            " attempts {}   replies {}   no reply {}   refused {}   local errors {}",
            s.attempts, s.replies, s.no_reply, s.refused, s.errors
        ),
        format!(
            " P50 {} ms   P95 {}   max {} ms   n {}",
            value(s.p50_ms),
            value(s.p95_ms),
            ms(s.max_ms),
            s.replies
        ),
        match (k.kind, s.loss_pct) {
            (ProbeKind::Tcp, _) => format!(
                " loss n/a for TCP: a refusal ({}) is an answer, a timeout ({}) is not",
                s.refused, s.no_reply
            ),
            (_, Some(l)) => format!(" loss {l:.1} % of sent echoes"),
            (_, None) => " loss -: nothing sent yet".into(),
        },
        " timeout ICMP: ping -W 2, 3 s bound · TCP: 2 s handshake".into(),
    ];
    let errs: Vec<String> = rows
        .iter()
        .filter(|r| {
            !matches!(
                r.outcome,
                ProbeOutcome::Success
                    | ProbeOutcome::Timeout
                    | ProbeOutcome::NoReply
                    | ProbeOutcome::ConnectionRefused
            )
        })
        .map(|r| r.outcome.label().to_string())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    lines.push(if errs.is_empty() {
        " errors none".into()
    } else {
        format!(" errors {}", errs.join(", "))
    });
    // Samples a run measured but this program could not keep: a local
    // limit, never a network loss, so it stays off the loss line.
    let drops = n.local_drops();
    if drops > 0 {
        lines.push(format!(
            " not delivered {drops} (local queue, not the network)"
        ));
    }
    for (i, l) in lines.into_iter().enumerate() {
        let l = fit(a, &l, inner.width.into());
        row(f, inner, i as u16, l, if i < 2 { t.value } else { t.fg });
    }
}

/// Every attempt of the selected target, newest first.
pub(super) fn attempts_table(f: &mut Frame, area: Rect, a: &App) {
    let n = &a.net;
    let t = &a.theme;
    let rows = n.rows();
    let inner = panel(f, area, a, "ATTEMPTS · newest first");
    if inner.height == 0 {
        return;
    }
    row(f, inner, 0, " attempt time           ms outcome", t.dim);
    if rows.is_empty() {
        row(f, inner, 1, format!(" {}", absent(n)), t.dim);
        return;
    }
    let room = usize::from(inner.height.saturating_sub(2));
    for (j, s) in rows.iter().rev().take(room).enumerate() {
        row(
            f,
            inner,
            j as u16 + 1,
            format!(
                " {:<7} {} {:>6} {}",
                format!("{}:{}", run_label(s), s.seq),
                crate::signal_history::local_clock_ms(s.at_unix_ms)
                    .chars()
                    .take(8)
                    .collect::<String>(),
                s.rtt_ms.map_or("-".into(), trimmed),
                s.outcome.label()
            ),
            if s.outcome == ProbeOutcome::Success {
                t.fg
            } else {
                t.warn
            },
        );
    }
    row(
        f,
        inner,
        inner.height - 1,
        format!(
            " {} of {} attempts{}",
            rows.len().min(room),
            rows.len(),
            if n.attempts_view {
                " · a closes"
            } else {
                " · a opens"
            }
        ),
        t.dim,
    );
}

/// The important events only: runs started and ended, state changes.
pub(super) fn activity_log(f: &mut Frame, area: Rect, a: &App) {
    let n = &a.net;
    let t = &a.theme;
    let inner = panel(f, area, a, "ACTIVITY · important events only");
    if n.events.is_empty() {
        row(f, inner, 0, format!(" {}", absent(n)), t.dim);
        return;
    }
    for (j, e) in n
        .events
        .iter()
        .rev()
        .take(usize::from(inner.height))
        .enumerate()
    {
        row(
            f,
            inner,
            j as u16,
            format!(" {e}"),
            if j == 0 { t.value } else { t.fg },
        );
    }
}

/// SINR over the window the page shows, with the serving radio state.
pub(super) fn radio_context(f: &mut Frame, area: Rect, a: &App) {
    let n = &a.net;
    let t = &a.theme;
    let inner = panel(f, area, a, "RADIO CONTEXT");
    if inner.height < 3 {
        return;
    }
    row(f, inner, 0, format!(" {}", radio_state(a)), t.fg);
    let stale = a.refresh_ms.max(2000).saturating_mul(3);
    let segs = metric_series(n, 2, stale);
    let vals: Vec<f64> = segs.iter().flatten().map(|p| p.1).collect();
    let plot_r = Rect::new(
        inner.x + 6,
        inner.y + 1,
        inner.width.saturating_sub(6),
        inner.height - 2,
    );
    if vals.is_empty() || plot_r.height < 2 {
        row(f, inner, 2, " SINR: no radio reading in this window", t.dim);
        return;
    }
    let (lo, hi) = vals
        .iter()
        .fold((f64::MAX, f64::MIN), |(l, h), v| (l.min(*v), h.max(*v)));
    let (lo, hi) = ((lo - 1.0).floor(), (hi + 1.0).ceil());
    let (t0, t1) = n.bounds();
    let spec = Plot {
        w: plot_r.width.into(),
        h: plot_r.height.into(),
        lo,
        hi,
        t0,
        t1: t1.max(t0 + 1),
        cursor: None,
        ticks: Vec::new(),
        times: plot::time_guides(t0, t1, plot_r.width.into(), 16),
        glyphs: glyphs_of(a),
    };
    plot::line(&spec, &segs).paint(f.buffer_mut(), plot_r, |role| palette(t, role, t.value));
    let lab = Rect::new(inner.x, plot_r.y, 6, plot_r.height);
    row(f, lab, 0, format!("{hi:>5}"), t.dim);
    row(f, lab, plot_r.height - 1, format!("{lo:>5}"), t.dim);
    row(
        f,
        inner,
        inner.height - 1,
        " SINR dB · router reported",
        t.dim,
    );
}
