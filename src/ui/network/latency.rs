//! Latency, design C (Adaptive Analysis Workspace): the selected target in a
//! heavy primary chart, every other measured target in its own chart on the
//! same time axis with its own scale, and from 160 columns an inspector and
//! the reply distribution. Before any run, the setup workspace.
use super::*;
use crate::network::{stats::LatencyStats, stats::WindowKey, NetworkSample};

fn proto(k: &WindowKey) -> String {
    let port = k.target.port.map(|p| format!(":{p}")).unwrap_or_default();
    format!(
        "{} {}{port}",
        if k.kind == ProbeKind::Tcp {
            "TCP"
        } else {
            "ICMP"
        },
        k.target.host
    )
}

/// `PROTO host · n=replies/attempts · P50 · max` from the engine's figures.
fn chart_title(k: &WindowKey, s: &LatencyStats) -> String {
    format!(
        "{} · n={}/{} · P50 {} · max {} ms",
        proto(k),
        s.replies,
        s.attempts,
        s.p50_ms.map_or("-".into(), trimmed),
        s.max_ms.map_or("-".into(), trimmed)
    )
}

fn in_window<'s>(n: &NetworkView, rows: &'s [NetworkSample]) -> &'s [NetworkSample] {
    let (lo, hi) = n.bounds();
    let a = rows.partition_point(|s| s.at_unix_ms < lo);
    let b = rows.partition_point(|s| s.at_unix_ms <= hi);
    &rows[a..b]
}

fn own(rows: &[NetworkSample]) -> Vec<NetworkSample> {
    rows.iter()
        .filter(|s| !matches!(s.phase, crate::network::MeasurePhase::SpeedTest(_)))
        .cloned()
        .collect()
}

pub(super) fn latency(f: &mut Frame, r: Rect, a: &App) {
    let n = &a.net;
    let t = &a.theme;
    let streams = n.streams();
    let measured = streams.iter().any(|(_, rows, _)| !rows.is_empty());
    target_line(f, Rect::new(r.x, r.y, r.width, 1), a, measured);
    let body = Rect::new(r.x, r.y + 1, r.width, r.height.saturating_sub(1));
    if !measured {
        return latency_setup(f, body, a);
    }
    let side = r.width >= 160;
    let (main, right) = if side {
        let rw = 36u16;
        (
            Rect::new(body.x, body.y, body.width - rw - 1, body.height),
            Some(Rect::new(body.right() - rw, body.y, rw, body.height)),
        )
    } else {
        (body, None)
    };
    // The primary chart keeps the rows a reading needs; the other targets
    // share what is left, each at least four rows, the rest counted.
    let others: Vec<_> = streams
        .iter()
        .filter(|(_, rows, sel)| !*sel && !in_window(n, rows).is_empty())
        .collect();
    let primary_min = (main.height * 3 / 5).max(10).min(main.height);
    let spare = main.height - primary_min;
    let per = if main.height >= 30 { 7 } else { 5 };
    let fit = usize::from(spare / per).min(others.len());
    let primary_h = main.height - per * fit as u16;
    let sel_key = n.key().cloned();
    let s = n.stats();
    let title = sel_key
        .as_ref()
        .map_or("No target selected".into(), |k| chart_title(k, &s));
    let block = super::super::tabs::decision_panel(title, t);
    let parea = Rect::new(main.x, main.y, main.width, primary_h);
    let inner = block.inner(parea);
    f.render_widget(block, parea);
    let segs = series(n);
    let input = RttInput {
        pixel: true,
        ..RttInput::selected(n, &segs)
    };
    let legend_h = u16::from(inner.height >= 8);
    rtt_chart(
        f,
        Rect::new(inner.x, inner.y, inner.width, inner.height - legend_h),
        a,
        &input,
    );
    if legend_h == 1 {
        let over = n
            .visible()
            .iter()
            .filter_map(|s| s.rtt_ms)
            .filter(|v| *v > input.top)
            .fold(None, |m: Option<f64>, v| Some(m.map_or(v, |m| m.max(v))));
        let pinned = n.lifecycle() == crate::network::view::MeasureLifecycle::Historical;
        let mut legend = String::from(" ! no reply  r refused  x local error");
        if let (true, Some(sel)) = (pinned, n.selected()) {
            // Pinned, the row names the sample under the cursor instead.
            legend = format!(
                " Selected {}:{}  {}  {} ms  {}  · End newest",
                run_label(sel),
                sel.seq,
                crate::signal_history::local_clock_ms(sel.at_unix_ms),
                value(sel.rtt_ms),
                sel.outcome.label()
            );
        } else if let Some(v) = over {
            legend.push_str(&format!("  ^ {} ms above scale (f full range)", trimmed(v)));
        } else if n.full_range {
            legend.push_str("  full range (f robust)");
        }
        row(f, inner, inner.height - 1, legend, t.dim);
    }
    let mut y = parea.bottom();
    for (k, rows, _) in others.iter().take(fit) {
        let mine = own(in_window(n, rows));
        let st = LatencyStats::of(k.kind, &mine);
        let segs: Vec<Vec<(u64, f64)>> = ChartSeries::of(&k.target, k.kind, &mine)
            .segments
            .into_iter()
            .map(|s| s.into_iter().map(|p| (p.at_ms, p.rtt_ms)).collect())
            .collect();
        let rtts: Vec<f64> = mine.iter().filter_map(|s| s.rtt_ms).collect();
        // Each target on its own adaptive range, the page's time axis.
        let (lo, top, step) = plot::rtt_range(&rtts, n.full_range);
        let area = Rect::new(main.x, y, main.width, per);
        let inner = panel(f, area, a, &chart_title(k, &st));
        rtt_chart(
            f,
            inner,
            a,
            &RttInput {
                segs: &segs,
                samples: Some(&mine),
                lo,
                top,
                step,
                cursor: None,
                pixel: false,
            },
        );
        y += per;
    }
    let hidden = others.len() - fit;
    if hidden > 0 {
        // The count sits on the bottom border of the last box, as the design
        // writes it, so it costs no row.
        let shown = fit + 1;
        let label = format!(
            "─ {shown} of {} targets shown · n next target ",
            others.len() + 1
        );
        f.buffer_mut().set_stringn(
            main.x + 1,
            y.saturating_sub(1).max(main.y),
            &label,
            usize::from(main.width.saturating_sub(2)),
            ratatui::style::Style::default().fg(t.border),
        );
    }
    if let Some(rp) = right {
        let dist_h = if rp.height >= 36 { 16 } else { 0 };
        inspector_panel(
            f,
            Rect::new(rp.x, rp.y, rp.width, rp.height - dist_h),
            a,
            &streams,
        );
        if dist_h > 0 {
            let rtts: Vec<f64> = n.visible().iter().filter_map(|s| s.rtt_ms).collect();
            correlation::rtt_distribution(
                f,
                Rect::new(rp.x, rp.bottom() - dist_h, rp.width, dist_h),
                a,
                &rtts,
            );
        }
    }
}

fn target_line(f: &mut Frame, r: Rect, a: &App, measured: bool) {
    let n = &a.net;
    let t = &a.theme;
    let Some(k) = n.key() else {
        row(
            f,
            r,
            0,
            " TARGET none · u adds one · nothing runs until Enter",
            t.dim,
        );
        return;
    };
    let addr = n
        .rows()
        .iter()
        .rev()
        .find_map(|s| s.addr.clone())
        .filter(|ad| *ad != k.target.host)
        .map(|ad| format!("  {ad}"))
        .unwrap_or_default();
    let last = match n.rows().last() {
        Some(s) => format!(
            "LAST RUN  {} ago  run {} {}/{}",
            duration_label(n.now().saturating_sub(s.at_unix_ms)),
            run_label(s),
            n.stats().replies,
            n.stats().attempts
        ),
        None if n.replay.is_some() => "not recorded in this replay".into(),
        None if measured => "no run for this target yet".into(),
        None => "no measurement in this session".into(),
    };
    // The lifecycle, then what a replay's frames carried, then the status of
    // this target (a run's end, or how many samples it holds).
    let source = match (n.replay.is_some(), n.lifecycle()) {
        (false, _) => String::new(),
        (true, crate::network::view::MeasureLifecycle::Historical) => {
            format!(" Replay {}", n.replay_data())
        }
        (true, _) => format!(" {}", n.replay_data()),
    };
    let full = format!(
        " TARGET {}{addr}  MODE {}   {}{source}{}  {}  {last}",
        proto(k),
        n.mode.label(),
        n.lifecycle().label(),
        if a.recorder.is_some() { " REC" } else { "" },
        n.status_of_selection(),
    );
    // A narrow page keeps the target and its reply count first; the rest
    // follows and is cut with an ellipsis, never silently.
    let line = if full.chars().count() <= usize::from(r.width) {
        full
    } else {
        let s = n.stats();
        fit(
            a,
            &format!(
                " TARGET {} n={}/{}  {}{}  {}  MODE {}",
                proto(k),
                s.replies,
                s.attempts,
                n.lifecycle().label(),
                if a.recorder.is_some() { " REC" } else { "" },
                n.status_of_selection(),
                n.mode.label(),
            ),
            r.width.into(),
        )
    };
    row(f, r, 0, line, t.accent);
}

fn latency_setup(f: &mut Frame, r: Rect, a: &App) {
    let n = &a.net;
    let t = &a.theme;
    let side = r.width >= 100;
    let (left, right) = if side {
        let lw = r.width * 3 / 5;
        (
            Rect::new(r.x, r.y, lw, r.height),
            Some(Rect::new(r.x + lw + 1, r.y, r.width - lw - 1, r.height)),
        )
    } else {
        (r, None)
    };
    let setup_h = 10u16.min(left.height);
    let block = super::super::tabs::decision_panel("MEASUREMENT SETUP".into(), t);
    let sa = Rect::new(left.x, left.y, left.width, setup_h);
    let inner = block.inner(sa);
    f.render_widget(block, sa);
    let gw = n.gateway.map_or("-".to_string(), |g| {
        format!("{g}  default gateway ({})", n.interface)
    });
    let lines = [
        if n.replay.is_some() {
            " Not recorded in this replay.".to_string()
        } else {
            " No measurement in this session.".into()
        },
        format!(" Gateway  {gw}"),
        format!(
            " Protocol {} · o switches",
            n.key().map_or("ICMP", |k| if k.kind == ProbeKind::Tcp {
                "TCP"
            } else {
                "ICMP"
            })
        ),
        " Run      one attempt a second until the run ends".into(),
        format!(" Mode     {} · m changes it", n.mode.label()),
        String::new(),
        if n.replay.is_some() {
            " Replay · measurements are disabled".into()
        } else {
            " Enter start   u add host   n next target   o protocol".into()
        },
    ];
    for (i, l) in lines.iter().enumerate().take(inner.height.into()) {
        row(
            f,
            inner,
            i as u16,
            l.clone(),
            if i + 1 == lines.len() { t.accent } else { t.fg },
        );
    }
    if left.height > setup_h + 3 {
        let list = Rect::new(left.x, left.y + setup_h, left.width, left.height - setup_h);
        let streams = n.streams();
        let inner = panel(
            f,
            list,
            a,
            &format!("TARGETS · {} known · none measured yet", streams.len()),
        );
        row(f, inner, 0, "  target                proto  state", t.dim);
        for (i, (k, _, sel)) in streams
            .iter()
            .enumerate()
            .take(inner.height.saturating_sub(1).into())
        {
            row(
                f,
                inner,
                i as u16 + 1,
                format!(
                    " {}{:<22} {:<6} not tested",
                    if *sel { ">" } else { " " },
                    format!(
                        "{}{}",
                        k.target.host,
                        k.target.port.map(|p| format!(":{p}")).unwrap_or_default()
                    ),
                    if k.kind == ProbeKind::Tcp {
                        "TCP"
                    } else {
                        "ICMP"
                    }
                ),
                t.fg,
            );
        }
        if streams.is_empty() {
            row(f, inner, 1, "  none yet · u adds a host", t.dim);
        }
    }
    if let Some(rp) = right {
        let inner = panel(
            f,
            Rect::new(rp.x, rp.y, rp.width, 10.min(rp.height)),
            a,
            "WHAT A RUN MEASURES",
        );
        let lines = [
            " ICMP: one echo per second through the",
            " system ping; loss counts only sent echoes.",
            " TCP: a handshake to the port; refused and",
            " timeout are counted, there is no loss %.",
            " A local failure (tool, permission, name)",
            " is never counted as network loss.",
            " P95 shows from 20 replies, P99 from 100.",
        ];
        for (i, l) in lines.iter().enumerate().take(inner.height.into()) {
            row(f, inner, i as u16, *l, t.dim);
        }
    }
}

fn inspector_panel(
    f: &mut Frame,
    area: Rect,
    a: &App,
    streams: &[(&WindowKey, &[NetworkSample], bool)],
) {
    let n = &a.net;
    let t = &a.theme;
    let inner = panel(f, area, a, "INSPECTOR · last run");
    let s = n.stats();
    let tcp = n.key().is_some_and(|k| k.kind == ProbeKind::Tcp);
    let mut lines: Vec<String> = vec![
        format!(
            " Current {} ms   Min {}",
            value(s.current_ms),
            value(s.min_ms)
        ),
        format!(" Avg {}   Max {}", value(s.mean_ms), value(s.max_ms)),
        format!(" P50 {}   n {}", value(s.p50_ms), s.replies),
        format!(
            " P95 {}",
            s.p95_shown().map_or_else(
                || format!("n<{}", crate::network::stats::P95_MIN_REPLIES),
                |v| value(Some(v))
            )
        ),
        format!(
            " P99 {}",
            s.p99_shown().map_or_else(
                || format!("n<{}", crate::network::stats::P99_MIN_REPLIES),
                |v| value(Some(v))
            )
        ),
        format!(" Jitter {} ms", value(s.jitter_ms)),
        if tcp {
            format!(" Refused {}   Timeout {}", s.refused, s.no_reply)
        } else {
            format!(
                " Loss {} ({}/{})",
                s.loss_pct.map_or("-".into(), |l| format!("{l:.1} %")),
                s.no_reply + s.unreachable,
                s.attempts
                    .saturating_sub(s.errors + s.cancelled + s.not_measured)
            )
        },
        format!(" Attempts {}   Replies {}", s.attempts, s.replies),
        format!(" No reply {}   Local errors {}", s.no_reply, s.errors),
        String::new(),
    ];
    // The selected sample wraps at its field gaps instead of being cut, so
    // its RTT and outcome stay readable in a narrow inspector.
    let width = usize::from(inner.width);
    for l in selected(n).lines() {
        let full = format!(" Selected{l}");
        if full.chars().count() <= width {
            lines.push(full);
            continue;
        }
        let mut cur = " Selected".to_string();
        for part in l.split("  ").filter(|p| !p.trim().is_empty()) {
            let part = part.trim();
            if cur.chars().count() + 2 + part.chars().count() > width && cur.trim() != "Selected" {
                lines.push(cur);
                cur = "  ".to_string();
            }
            cur.push_str("  ");
            cur.push_str(part);
        }
        lines.push(fit(a, &cur, width));
    }
    for (k, rows, sel) in streams
        .iter()
        .filter(|(_, rows, sel)| !*sel && !rows.is_empty())
    {
        let _ = sel;
        let st = LatencyStats::of(k.kind, &own(in_window(n, rows)));
        lines.push(String::new());
        lines.push(format!(" {}", proto(k)));
        if st.replies == 0 && !rows.is_empty() {
            // Older replies than the window: say so instead of a bare n=0.
            let newest = rows.iter().rev().find(|r| r.rtt_ms.is_some());
            lines.push(match newest {
                Some(r) => format!(
                    " none in this window · newest {} ago",
                    duration_label(n.now().saturating_sub(r.at_unix_ms))
                ),
                None => " no reply recorded".to_string(),
            });
        } else {
            lines.push(format!(
                " P50 {}  max {} ms  n={}",
                value(st.p50_ms),
                value(st.max_ms),
                st.replies
            ));
        }
    }
    // RUNS THIS SESSION: one line per run of every stream, newest first.
    let mut runs: Vec<(u64, &WindowKey, Vec<NetworkSample>)> = Vec::new();
    for (k, rows, _) in streams {
        for s in rows.iter() {
            if matches!(s.phase, crate::network::MeasurePhase::SpeedTest(_)) {
                continue;
            }
            match runs.iter_mut().find(|r| r.0 == s.run.0 && r.1 == *k) {
                Some(r) => r.2.push(s.clone()),
                None => runs.push((s.run.0, k, vec![s.clone()])),
            }
        }
    }
    runs.sort_by_key(|r| std::cmp::Reverse(r.0));
    let used = lines.len() as u16;
    for (i, l) in lines.iter().enumerate() {
        if i as u16 + 1 >= inner.height {
            break;
        }
        row(
            f,
            inner,
            i as u16,
            l.clone(),
            if i < 9 { t.value } else { t.fg },
        );
    }
    let room = inner.height.saturating_sub(used + 1);
    if room >= 4 && !runs.is_empty() {
        let y = used;
        row(
            f,
            inner,
            y,
            format!(
                "─ RUNS THIS SESSION {}",
                "─".repeat(usize::from(inner.width).saturating_sub(20))
            ),
            t.border,
        );
        row(f, inner, y + 1, " run target          n      P50", t.dim);
        let fitn = usize::from(room - 3);
        for (i, (run, k, rows)) in runs.iter().take(fitn).enumerate() {
            let st = LatencyStats::of(k.kind, rows);
            let mark = if n.selected().is_some_and(|s| s.run.0 == *run) {
                ">"
            } else {
                " "
            };
            row(
                f,
                inner,
                y + 2 + i as u16,
                format!(
                    "{mark}#{:<3} {:<14} {:>3}/{:<3} {:>6}",
                    run,
                    k.target.host.chars().take(14).collect::<String>(),
                    st.replies,
                    st.attempts,
                    value(st.p50_ms)
                ),
                t.fg,
            );
        }
        row(
            f,
            inner,
            y + 2 + fitn.min(runs.len()) as u16,
            format!(
                " {} of {} runs this session · ms",
                fitn.min(runs.len()),
                runs.len()
            ),
            t.dim,
        );
    }
}
