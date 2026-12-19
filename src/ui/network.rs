//! Network pages share selection, timing and raw statistics across renderers.
use super::chart::UnifiedChart;
use crate::{
    app::App,
    network::{
        radio::ChartSeries,
        view::{NetworkView, PAGES},
        ProbeKind, ProbeOutcome,
    },
};
use ratatui::{
    layout::Rect,
    style::Color,
    text::{Line, Span},
    widgets::Paragraph,
    Frame,
};

fn row(f: &mut Frame, r: Rect, n: u16, text: impl Into<String>, c: Color) {
    if n < r.height {
        f.render_widget(
            Paragraph::new(Span::styled(text.into(), c)),
            Rect::new(r.x, r.y + n, r.width, 1),
        )
    }
}
fn middle(r: Rect, top: u16, bottom: u16) -> Rect {
    Rect::new(
        r.x,
        r.y.saturating_add(top),
        r.width,
        r.height.saturating_sub(top + bottom),
    )
}
pub fn draw(f: &mut Frame, area: Rect, app: &App) {
    let n = &app.net;
    let t = &app.theme;
    if n.classic {
        return super::tabs::network_tab(f, area, app);
    }
    let mut labels = Vec::new();
    for (i, name) in PAGES.iter().enumerate() {
        let active = i == n.page;
        let label = if active {
            name.to_uppercase()
        } else {
            name.to_string()
        };
        labels.push(Span::styled(
            format!(" {label} "),
            if active { t.accent } else { t.fg },
        ));
        if i + 1 < PAGES.len() {
            labels.push(Span::styled("|", t.border))
        }
    }
    f.render_widget(Paragraph::new(Line::from(labels)), area);
    let r = middle(area, 1, 0);
    if r.height < 10 || r.width < 44 {
        row(f, r, 0, format!("{} · c Classic", PAGES[n.page]), t.accent);
        return;
    }
    match n.page {
        0 => overview(f, r, app),
        1 => latency(f, r, app),
        2 => quality(f, r, app),
        3 => topology(f, r, app),
        4 => correlation(f, r, app),
        5 => diagnostics(f, r, app),
        _ => super::tabs::network_tab(f, r, app),
    }
}
fn value(x: Option<f64>) -> String {
    x.map_or_else(|| "-".into(), |v| format!("{v:.2}"))
}
/// The newest stored run, as a record: throughput, then latency per phase when
/// the run kept phases, else the run's own ping means. A legacy loaded mean
/// covers download and upload together and is never split between them; a
/// phase without a usable figure prints `-` and is named with its coverage.
fn last_test(e: &crate::history::Entry, now_s: u64) -> [String; 5] {
    use crate::network::speed::{PhaseCoverage as C, SpeedPhase as P};
    let (latency, basis) = match e.latency.as_ref().filter(|l| !l.phases.is_empty()) {
        Some(l) => {
            let parts = [
                (P::IdleBaseline, "Idle"),
                (P::Download, "DL"),
                (P::Upload, "UL"),
            ];
            let mut figures = Vec::new();
            let mut gaps: Vec<(&str, Vec<&str>)> = Vec::new();
            for (phase, name) in parts {
                let p = l.phase(phase);
                let p50 = p
                    .filter(|p| p.coverage.usable())
                    .and_then(|p| p.stats.p50_ms);
                figures.push(format!("{name} {}", value(p50)));
                let word = match p.map(|p| p.coverage) {
                    Some(C::Complete) => continue,
                    Some(C::Partial) => "partial",
                    Some(C::Insufficient) => "too few replies",
                    Some(C::Cancelled) => "cancelled",
                    Some(C::NotMeasured) | None => "not measured",
                };
                match gaps.iter_mut().find(|g| g.0 == word) {
                    Some(g) => g.1.push(name),
                    None => gaps.push((word, vec![name])),
                }
            }
            let mut basis = String::from(" P50 per phase");
            for (word, names) in gaps {
                basis.push_str(&format!(" · {word}: {}", names.join(",")));
            }
            (format!(" {} ms", figures.join("  ")), basis)
        }
        None if e.ping_idle_ms.is_some() || e.ping_loaded_ms.is_some() => (
            format!(
                " Idle {}  Legacy loaded {} ms",
                value(e.ping_idle_ms),
                value(e.ping_loaded_ms)
            ),
            " Run means · loaded mixes DL+UL".into(),
        ),
        None => (" Latency not recorded".into(), String::new()),
    };
    [
        format!(" Down {:.1}   Up {} Mbps", e.download_bps / 1e6, upload(e)),
        latency,
        basis,
        format!(
            " {} · {} · record, not live",
            e.status.label(),
            super::tabs::age_label(e.ended_unix, now_s)
        ),
        format!(" {}", crate::signal_history::local_stamp(e.ended_unix)),
    ]
}
/// A measured value with at most three decimals and no trailing zeros: a probe
/// RTT otherwise prints its full binary expansion.
fn trimmed(v: f64) -> String {
    let s = format!("{v:.3}");
    let s = s.trim_end_matches('0');
    s.strip_suffix('.').unwrap_or(s).to_string()
}
fn header(f: &mut Frame, r: Rect, app: &App) {
    let n = &app.net;
    let t = &app.theme;
    let target = n
        .key()
        .map(|k| {
            format!(
                "{} {}{}",
                if k.kind == ProbeKind::Tcp {
                    "TCP"
                } else {
                    "ICMP"
                },
                k.target.host,
                k.target.port.map(|v| format!(":{v}")).unwrap_or_default()
            )
        })
        .unwrap_or_else(|| "No target".into());
    row(
        f,
        r,
        0,
        format!(
            " {}  {}s  {}  {}  {}",
            if n.pinned() { "PINNED" } else { "LIVE" },
            n.seconds(),
            if n.replay.is_some() { "Replay" } else { "Host" },
            n.status_of_selection(),
            target
        ),
        t.accent,
    )
}
pub(super) fn axis(n: &NetworkView, at: u64, width: u16) -> u16 {
    let (a, b) = n.bounds();
    let span = b.saturating_sub(a).max(1);
    UnifiedChart::project(at.saturating_sub(a), span, width.into()) as u16
}
pub(super) fn series(n: &NetworkView) -> Vec<Vec<(u64, f64)>> {
    let Some(k) = n.key() else { return vec![] };
    ChartSeries::of(&k.target, k.kind, n.visible())
        .segments
        .into_iter()
        .map(|s| s.into_iter().map(|p| (p.at_ms, p.rtt_ms)).collect())
        .collect()
}
/// A distance in time at a glance: milliseconds under a second, one decimal
/// of seconds under a minute, then the minute and hour label the speed card uses.
fn duration_label(ms: u64) -> String {
    match ms {
        0..=999 => format!("{ms} ms"),
        1000..=59_999 => format!("{:.1} s", ms as f64 / 1000.0),
        _ => super::tabs::age_label(0, ms / 1000)
            .trim_end_matches(" ago")
            .to_string(),
    }
}
fn age(n: &NetworkView, at: u64) -> String {
    let now = n.now();
    if at > now {
        format!("+{}", duration_label(at - now))
    } else {
        format!("{} ago", duration_label(now - at))
    }
}
fn selected(n: &NetworkView) -> String {
    n.selected()
        .map(|s| {
            format!(
                " #{}:{}  {}  {}  {}  {}",
                s.run.0,
                s.seq,
                crate::signal_history::local_clock_ms(s.at_unix_ms),
                s.rtt_ms
                    .map_or_else(|| "-".into(), |v| format!("{} ms", trimmed(v))),
                s.outcome.label(),
                age(n, s.at_unix_ms)
            )
        })
        .unwrap_or_else(|| {
            if n.replay.is_some() {
                " Not recorded".into()
            } else {
                " Not measured".into()
            }
        })
}
fn latency(f: &mut Frame, r: Rect, app: &App) {
    header(f, r, app);
    let n = &app.net;
    let t = &app.theme;
    let s = n.stats();
    let h = r.height;
    row(
        f,
        r,
        1,
        format!(
            " ms   Current {}    Min {}    Max {}    Avg {}",
            value(s.current_ms),
            value(s.min_ms),
            value(s.max_ms),
            value(s.mean_ms)
        ),
        t.value,
    );
    row(
        f,
        r,
        2,
        format!(
            " P50 {}   P95 {}   P99 {}   Jitter {}   Loss {}",
            value(s.p50_ms),
            value(s.p95_ms),
            value(s.p99_ms),
            value(s.jitter_ms),
            s.loss_pct
                .map_or_else(|| "-".into(), |v| format!("{v:.1}%"))
        ),
        t.fg,
    );
    let compact = h < 12;
    let mut plot = if compact {
        middle(r, 3, 5)
    } else {
        middle(r, 4, 6)
    };
    plot.x += 10;
    plot.width -= 12;
    let max = s.max_ms.unwrap_or(1.).max(1.);
    let pixel = n.pixels.get().is_some() && !n.visible().is_empty();
    let mode = if pixel {
        "Kitty RGBA"
    } else if app.graph.is_ascii() {
        "ASCII"
    } else {
        "Unicode Solid"
    };
    if !compact {
        row(
            f,
            r,
            3,
            format!(" RTT (ms)   {mode}   ! timeout / no reply   x other gap"),
            t.dim,
        );
    }
    let gutter = Rect { width: 10, ..r };
    row(f, gutter, plot.y - r.y, format!("{max:>8.2}"), t.value);
    row(f, gutter, plot.bottom() - r.y - 1, "       0", t.value);
    if pixel {
        n.plot.set(Some(plot))
    } else if !n.visible().is_empty() {
        solid(
            f,
            plot,
            n,
            &series(n),
            [0., max],
            t.value,
            app.graph.is_ascii(),
        );
    } else {
        row(
            f,
            plot,
            plot.height / 2,
            if n.replay.is_some() {
                "No recorded attempts for this target"
            } else {
                "u select host   o switch protocol   Enter start"
            },
            t.dim,
        )
    }
    let (lo, hi) = n.bounds();
    row(
        f,
        r,
        plot.bottom() - r.y + 1,
        format!(
            " Local    {:<w$}{}",
            crate::signal_history::local_clock_ms(lo),
            crate::signal_history::local_clock_ms(hi),
            w = usize::from(plot.width.saturating_sub(13))
        ),
        t.dim,
    );
    for sample in n.visible() {
        if sample.outcome != ProbeOutcome::Success {
            let x = plot.x + axis(n, sample.at_unix_ms, plot.width);
            let mark = if matches!(
                sample.outcome,
                ProbeOutcome::NoReply | ProbeOutcome::Timeout
            ) {
                "!"
            } else {
                "x"
            };
            f.buffer_mut()[(x, plot.bottom())]
                .set_symbol(mark)
                .set_fg(t.danger);
        }
    }
    if compact {
        row(f, r, h - 3, selected(n), t.accent);
        row(
            f,
            r,
            h - 2,
            " RTT ms   ! no reply   x gap   w window",
            t.dim,
        );
        row(f, r, h - 1, " Left/Right page   ? Help", t.accent);
        return;
    }
    row(f, r, h - 4, selected(n), t.accent);
    row(
        f,
        r,
        h - 3,
        format!(
            " Attempts {}   Replies {}   No reply {}   Errors {}   Refused {}",
            s.attempts, s.replies, s.no_reply, s.errors, s.refused
        ),
        t.fg,
    );
    row(
        f,
        r,
        h - 2,
        " Up/Down sample   End live   w window   n target   o protocol   c Classic",
        t.dim,
    );
    row(
        f,
        r,
        h - 1,
        if n.replay.is_some() {
            " Space pause / resume    . step    Left/Right page    q quit"
        } else {
            " u new target    Enter start    x cancel    Left/Right page"
        },
        t.accent,
    )
}

fn solid(
    f: &mut Frame,
    r: Rect,
    n: &NetworkView,
    segments: &[Vec<(u64, f64)>],
    [lo, hi]: [f64; 2],
    c: Color,
    ascii: bool,
) {
    if r.is_empty() {
        return;
    }
    let w = r.width as usize;
    let h = r.height as usize;
    if !segments.is_empty() {
        UnifiedChart::new(w, h).background(f.buffer_mut(), r, ascii);
    }
    let mut mask = vec![0u8; w * h];
    for seg in segments {
        let mut last = None;
        for &(time, v) in seg {
            let x = axis(n, time, r.width) as usize;
            let y = UnifiedChart::ordinate(v, [lo, hi], h);
            // A point left of the previous one starts a fresh run instead of
            // drawing backwards: only the wall-clock rate series can regress.
            let (mut a, mut z) = last.filter(|&(a, _)| a <= x).unwrap_or((x, y));
            let start = a;
            let prev = z;
            mask[z * w + a] |= 16;
            loop {
                if a < x {
                    mask[z * w + a] |= 2;
                    a += 1;
                    mask[z * w + a] |= 1;
                }
                let k = if a == x {
                    y
                } else {
                    (prev as f64
                        + (y as f64 - prev as f64) * (a - start) as f64 / (x - start) as f64)
                        .round() as usize
                };
                while z != k {
                    if z < k {
                        mask[z * w + a] |= 8;
                        z += 1;
                        mask[z * w + a] |= 4
                    } else {
                        mask[z * w + a] |= 4;
                        z -= 1;
                        mask[z * w + a] |= 8
                    }
                }
                if a >= x {
                    break;
                }
            }
            last = Some((x, y));
        }
    }
    let glyph = [
        "━", "━", "━", "━", "┃", "╯", "╰", "┻", "┃", "╮", "╭", "┳", "┃", "┫", "┣", "╋",
    ];
    let cursor = n
        .selected()
        .map(|s| axis(n, s.at_unix_ms, r.width) as usize);
    for y in 0..h {
        for x in 0..w {
            let m = mask[y * w + x];
            let cross = cursor == Some(x);
            let cell = &mut f.buffer_mut()[(r.x + x as u16, r.y + y as u16)];
            if m != 0 {
                let shape = (m & 15) as usize;
                let symbol = if !ascii {
                    glyph[shape]
                } else {
                    match shape {
                        0..=3 => "-",
                        4 | 8 | 12 => "|",
                        _ => "+",
                    }
                };
                cell.set_symbol(symbol).set_fg(c);
                if cross {
                    cell.set_style(ratatui::style::Modifier::BOLD);
                }
            } else if cross {
                cell.set_symbol(if ascii { "|" } else { "│" }).set_fg(c);
            }
        }
    }
}

fn panel(f: &mut Frame, r: Rect, a: &App, title: &str) -> Rect {
    let b = super::tabs::panel(title.to_owned(), &a.theme);
    let inside = b.inner(r);
    f.render_widget(b, r);
    inside
}
fn absent(n: &NetworkView) -> &'static str {
    if n.replay.is_some() {
        "Not recorded"
    } else {
        "Not measured"
    }
}
fn radio_state(a: &App) -> String {
    let n = &a.net;
    let Some(last) = n.radio.samples().next_back() else {
        return "Radio unknown".into();
    };
    let age = n.now().saturating_sub(last.at_ms);
    let state = if n.replay.is_some() {
        "Recorded"
    } else if n.preview {
        "Preview"
    } else if age > a.refresh_ms.max(2000).saturating_mul(3) {
        "Stale"
    } else {
        "Live"
    };
    format!("Radio {state} {}", duration_label(age))
}
fn route(n: &NetworkView) -> String {
    match n.gateway {
        Some(ip) => format!("{}  Gateway {ip}", n.interface),
        None => format!("Interface / gateway: {}", absent(n)),
    }
}
fn reach(n: &NetworkView) -> String {
    let last = |v6: bool| {
        n.latest()
            .filter(|s| {
                s.addr
                    .as_deref()
                    .unwrap_or(&s.target.host)
                    .parse::<std::net::IpAddr>()
                    // A loopback probe never leaves this host, so it says
                    // nothing about the host's reachability on that family.
                    .is_ok_and(|ip| ip.is_ipv6() == v6 && !ip.is_loopback())
            })
            .max_by_key(|s| s.at_unix_ms)
            .map_or("-", |s| s.outcome.label())
    };
    format!("IPv4 {}  IPv6 {}", last(false), last(true))
}
fn overview(f: &mut Frame, r: Rect, a: &App) {
    let t = &a.theme;
    let n = &a.net;
    let top = Rect {
        height: r.height.min(8),
        ..r
    };
    super::tabs::draw_cell_link(f, top, a, t);
    let body = middle(r, 8, 0);
    if let Some(s) = &a.snap {
        let g = &s.signal;
        let db = |v: Option<f32>| v.map_or("-".to_string(), |v| v.to_string());
        row(
            f,
            body,
            0,
            format!(
                " {}  Band {}  RSRP {} dBm  RSRQ {}  SINR {} dB",
                radio_state(a),
                g.band.as_deref().unwrap_or("-"),
                db(g.rsrp_dbm),
                db(g.rsrq_db),
                db(g.sinr_db)
            ),
            t.value,
        );
    }
    let mut cards = middle(body, 1, 2);
    let idle = n.visible().is_empty();
    cards.height = cards
        .height
        .min(if idle && a.history.is_empty() && n.key().is_none() {
            5
        } else {
            7
        });
    let [l, h] =
        ratatui::layout::Layout::horizontal([ratatui::layout::Constraint::Percentage(50); 2])
            .areas(cards);
    let l = panel(f, l, a, "SPEED · LAST RECORDED TEST");
    let h = panel(f, h, a, "HOST CONNECTIVITY");
    if let Some(e) = crate::history::latest_saved(&a.history) {
        let lines = last_test(e, n.now() / 1000);
        for (i, text) in lines.into_iter().enumerate() {
            let style = match i {
                0 => t.value,
                1 => t.fg,
                _ => t.dim,
            };
            row(f, l, i as u16, text, style);
        }
    } else {
        row(f, l, 0, absent(n), t.dim);
        row(f, l, 1, progress(a), t.fg)
    }
    let s = n.stats();
    row(f, h, 0, route(n), t.fg);
    row(f, h, 1, reach(n), t.fg);
    if idle {
        row(f, h, 2, format!("RTT · {}", absent(n)), t.dim);
        if n.replay.is_none() {
            row(f, h, 3, "Latency · u target   o protocol", t.accent);
        }
    } else {
        row(
            f,
            h,
            2,
            format!(
                "RTT {}  jitter {} ms",
                value(s.current_ms),
                value(s.jitter_ms)
            ),
            t.value,
        );
        row(
            f,
            h,
            3,
            format!("Loss {} %   {}s window", value(s.loss_pct), n.seconds()),
            t.dim,
        );
    }
    if let Some(k) = n.key() {
        row(f, h, 4, format!("{:?} {}", k.kind, k.target.host), t.dim)
    }
    let mut line = cards.height + 1;
    if let Some(s) = &a.snap {
        if body.height >= line + 7 && body.width >= 112 {
            nodes_wide(
                f,
                Rect::new(body.x, body.y + line, body.width, 6),
                a,
                s,
                super::tabs::path_hops(s, super::tabs::router_shown(a, s), t),
            );
            line += 6;
        } else {
            row(
                f,
                body,
                line,
                format!(
                    " Logical: LAN - CPE - CELL - OPERATOR - WAN   Link {}",
                    s.connection.status
                ),
                t.fg,
            );
            line += 1;
        }
    }
    // Spare rows carry the selected stream's RTT trend, drawn from the same
    // segments as Latency so a gap stays a gap here too.
    let spare = body.height.saturating_sub(line + 2);
    let data = series(n);
    if spare >= 4 && body.width > 12 && !data.is_empty() {
        let (lo, hi) = data
            .iter()
            .flatten()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), &(_, v)| {
                (l.min(v), h.max(v))
            });
        let (lo, hi) = if lo == hi {
            (lo - 1.0, hi + 1.0)
        } else {
            (lo, hi)
        };
        row(
            f,
            body,
            line,
            format!(" RTT trend ms   {lo:.2} .. {hi:.2}   Latency page for samples"),
            t.dim,
        );
        let plot = Rect::new(body.x + 1, body.y + line + 1, body.width - 2, spare - 1);
        solid(f, plot, n, &data, [lo, hi], t.value, a.graph.is_ascii());
        line += plot.height + 1;
    } else if spare >= 5 && body.width >= 64 && !a.history_dl.is_empty() {
        row(
            f,
            body,
            line,
            " Router traffic · independent of host probes",
            t.dim,
        );
        super::dash::dash_throughput(
            f,
            Rect::new(body.x, body.y + line + 1, body.width, spare - 1),
            a,
        );
        line += spare;
    } else if spare >= 4 {
        let info = panel(
            f,
            Rect::new(body.x, body.y + line, body.width, 4),
            a,
            "HOST MEASUREMENTS",
        );
        row(
            f,
            info,
            0,
            format!(
                "{} attempts   {} replies   {} no reply   {} errors",
                s.attempts, s.replies, s.no_reply, s.errors
            ),
            t.value,
        );
        row(
            f,
            info,
            1,
            if n.replay.is_some() {
                "Replay · recorded samples only"
            } else {
                "Latency · u target   o protocol   Enter start"
            },
            t.dim,
        );
        line += 4;
    }
    row(
        f,
        body,
        line,
        " Left/Right pages    c Classic    ? Help",
        t.accent,
    )
}
fn nodes_wide(
    f: &mut Frame,
    map: Rect,
    a: &App,
    s: &crate::model::Snapshot,
    mut nodes: [(String, String); 5],
) {
    let t = &a.theme;
    let w = (map.width.saturating_sub(12)) / 5;
    let labels = ["LAN", "CPE", "CELL", "OPERATOR", "WAN"];
    nodes[1].0 = s
        .device
        .name
        .clone()
        .unwrap_or_else(|| "Device unknown".into());
    nodes[4].0 = s.connection.status.clone();
    let y = map.y + map.height.saturating_sub(4) / 2;
    for (i, (l, b)) in nodes.iter().enumerate() {
        let x = map.x + (w + 3) * i as u16;
        let boxr = panel(f, Rect::new(x, y, w, 4.min(map.height)), a, labels[i]);
        row(f, boxr, 0, l, t.value);
        row(f, boxr, 1, b, t.fg);

        if i < 4 {
            row(
                f,
                Rect::new(x + w, y, 3, map.height),
                2,
                if a.graph.is_ascii() {
                    "---"
                } else {
                    "───"
                },
                t.accent,
            )
        }
    }
}
fn topology(f: &mut Frame, r: Rect, a: &App) {
    let n = &a.net;
    let t = &a.theme;
    let Some(s) = &a.snap else {
        row(f, r, 0, "Collecting", t.dim);
        return;
    };
    let mut nodes = super::tabs::path_hops(s, super::tabs::router_shown(a, s), t);
    nodes[1].0 = s
        .device
        .name
        .clone()
        .unwrap_or_else(|| "Device unknown".into());
    nodes[4].0 = s.connection.status.clone();
    let labels = ["LAN", "CPE", "CELL", "OPERATOR", "WAN"];
    row(f, r, 0, " Logical Topology · router observations", t.accent);
    let map = middle(r, 1, 6);
    let w = (map.width.saturating_sub(12)) / 5;
    if w >= 20
        && nodes
            .iter()
            .all(|(l, b)| l.chars().count().max(b.chars().count()) + 2 <= w as usize)
    {
        nodes_wide(f, map, a, s, nodes);
    } else {
        for (i, (l, b)) in nodes.iter().enumerate() {
            let pos = i as u16 * map.height.saturating_sub(1) / 4;
            row(
                f,
                map,
                pos,
                format!("  {:10}  {l}    {b}", labels[i]),
                t.value,
            );
            if i != 4 && map.height >= 9 {
                row(
                    f,
                    map,
                    pos + 1,
                    if a.graph.is_ascii() { "  |" } else { "  │" },
                    t.accent,
                )
            }
        }
    }
    let host = panel(
        f,
        middle(r, r.height.saturating_sub(6), 0),
        a,
        "THIS HOST · Unverified route",
    );
    row(f, host, 0, route(n), t.value);
    row(
        f,
        host,
        1,
        format!(
            "Source IP unknown   MTU {}",
            n.mtu.map_or("unknown".into(), |v| v.to_string())
        ),
        t.fg,
    );
    row(
        f,
        host,
        2,
        "No verified path from this host to the CPE",
        t.dim,
    );
    row(
        f,
        host,
        3,
        format!(
            "Network {} · ENDC {}  ·  {}",
            s.connection.net_type,
            super::tabs::nr_link(s, usize::MAX),
            radio_state(a)
        ),
        t.dim,
    )
}
fn progress(a: &App) -> String {
    if a.speed_running {
        let phase = match &a.speed_progress {
            Some(p) if p.bytes > 0 => format!(
                "{:?}  {} bytes  {:.2} Mbps",
                p.phase,
                p.bytes,
                p.rate_bps / 1e6
            ),
            _ => "Preparing / waiting for data".into(),
        };
        format!("Speed #{}  {phase}  Esc cancel", a.speed_run)
    } else if let Some(e) = &a.speed_error {
        format!("Speed: {e}")
    } else if a.net.replay.is_some() {
        "Replay · tests disabled".into()
    } else {
        "T Speedtest (confirm)".into()
    }
}
fn diagnostics(f: &mut Frame, r: Rect, a: &App) {
    let n = &a.net;
    let t = &a.theme;
    let h = r.height;
    header(f, r, a);
    row(
        f,
        r,
        1,
        " ICMP / TCP   u add   n target   o protocol   Enter run each   x cancel all",
        t.fg,
    );
    row(
        f,
        r,
        2,
        format!(" Multi-target    {}", progress(a)),
        t.value,
    );
    let conn = panel(f, middle(r, 3, h.saturating_sub(8)), a, "CONNECTIVITY");
    let api = if n.replay.is_some() {
        "Recorded"
    } else if n.preview {
        "Preview"
    } else if a.snap.is_none() {
        "Unknown"
    } else if a.stale() {
        "Stale"
    } else {
        "Snapshot"
    };
    row(
        f,
        conn,
        0,
        format!("Router API {api}   {}", radio_state(a)),
        t.fg,
    );
    row(
        f,
        conn,
        1,
        format!("Host {}   {}", route(n), reach(n)),
        t.fg,
    );
    let tcp = n
        .latest()
        .filter(|s| s.kind == ProbeKind::Tcp)
        .max_by_key(|s| s.at_unix_ms)
        .map_or(absent(n), |s| s.outcome.label());
    row(
        f,
        conn,
        2,
        format!("TCP {tcp}    System resolver timing: {}", absent(n)),
        t.fg,
    );
    row(
        f,
        r,
        8,
        " ACTIVE OPERATIONS   Run    Protocol   Duration   State    Host",
        t.accent,
    );
    let mut i = 9;
    for (id, k, secs, cancel) in n.active() {
        row(
            f,
            r,
            i,
            format!(
                " Host #{id}   {:?}  {secs}s   {}   {}",
                k.kind,
                if cancel { "Cancelling" } else { "Running" },
                k.target.host
            ),
            t.value,
        );
        i += 1;
    }
    if i == 9 {
        row(
            f,
            r,
            i,
            if a.speed_running {
                progress(a)
            } else {
                " No active probes".into()
            },
            t.dim,
        );
        i += 1;
    }
    if let Some(p) = &a.ping {
        row(
            f,
            r,
            i,
            format!(
                " p {}  {}/{}  avg {} ms  {}",
                p.host,
                p.received,
                p.sent,
                value(p.avg_ms),
                p.detail
            ),
            t.fg,
        );
        i += 1;
    }
    let log = panel(
        f,
        middle(r, i, 1),
        a,
        "EVENT LOG · local time / source / outcome",
    );
    if n.events.is_empty() {
        row(f, log, 0, absent(n), t.dim)
    }
    for (j, e) in n.events.iter().rev().take(log.height as usize).enumerate() {
        row(f, log, j as u16, e, if j == 0 { t.value } else { t.fg })
    }
    row(
        f,
        r,
        h - 1,
        format!(
            " Active slots {}/{}   Queue: no waiting jobs   Last job: {}",
            n.used(),
            crate::network::probe::PROBE_SLOTS,
            n.status
        ),
        t.accent,
    )
}
fn upload(e: &crate::history::Entry) -> String {
    if e.cfg_download_only || (e.upload_bps == 0. && e.bytes_up == 0) {
        "-".into()
    } else {
        format!("{:.1}", e.upload_bps / 1e6)
    }
}

fn quality(f: &mut Frame, r: Rect, a: &App) {
    use crate::network::speed::{PhaseCoverage as C, SpeedPhase as P};
    use ratatui::widgets::{Bar, BarChart, BarGroup};
    let t = &a.theme;
    let n = &a.net;
    let h = r.height;
    let live = a.speed_running && !n.rates.is_empty();
    let bars = (h / 3).min(h.saturating_sub(if live { 16 } else { 12 }));
    let idx = n.history_index.min(a.history.len().saturating_sub(1));
    let width = ((r.width / 2).saturating_sub(2) / 6).max(1) as usize;
    let start = idx
        .saturating_sub(width / 2)
        .min(a.history.len().saturating_sub(width));
    let areas: [Rect; 2] =
        ratatui::layout::Layout::horizontal([ratatui::layout::Constraint::Percentage(50); 2])
            .areas(Rect { height: bars, ..r });
    for (up, area) in areas.into_iter().enumerate() {
        let inner = panel(
            f,
            area,
            a,
            if up == 0 {
                "DOWNLOAD · Mbps"
            } else {
                "UPLOAD · Mbps"
            },
        );
        let series: Vec<_> = a
            .history
            .iter()
            .enumerate()
            .skip(start)
            .take(width)
            .rev()
            .map(|(i, e)| {
                let v = if up == 0 {
                    Some(e.download_bps)
                } else if upload(e) == "-" {
                    None
                } else {
                    Some(e.upload_bps)
                };
                Bar::default()
                    .value(v.map_or(0, |v| (v / 1000.).round() as u64))
                    .text_value(String::new())
                    .label(Line::from(
                        v.map_or("-".into(), |v| format!("{:.0}", v / 1e6)),
                    ))
                    .style(ratatui::style::Style::default().fg(if idx == i {
                        t.accent
                    } else {
                        t.value
                    }))
            })
            .collect();
        if series.is_empty() {
            row(f, inner, 0, absent(n), t.dim)
        } else {
            let mut chart = BarChart::default()
                .bar_width(5)
                .bar_gap(1)
                .data(BarGroup::default().bars(&series));
            if a.graph.is_ascii() {
                chart = chart.bar_set(ratatui::symbols::bar::Set {
                    full: "#",
                    seven_eighths: "#",
                    three_quarters: "#",
                    five_eighths: "#",
                    half: "#",
                    three_eighths: "#",
                    one_quarter: "#",
                    one_eighth: "#",
                    empty: " ",
                })
            }
            f.render_widget(chart, inner)
        }
    }
    let mut top = bars;
    if live {
        let lr = middle(r, top, h.saturating_sub(top + 4));
        row(f, lr, 0, " Throughput · Mbps", t.accent);
        let shown = |ts: u64| ts >= n.now().saturating_sub(60000);
        let max = n
            .rates
            .iter()
            .filter(|p| shown(p.0))
            .map(|p| p.1)
            .fold(1., f64::max);
        let mut path = Vec::new();
        let mut prev = None;
        for &(ts, v, p) in &n.rates {
            if !shown(ts) {
                continue;
            }
            if prev != Some(p)
                || path
                    .last()
                    .and_then(|v: &Vec<(u64, f64)>| v.last())
                    .is_some_and(|(last, _)| {
                        ts.saturating_sub(*last) > crate::network::radio::RUN_GAP_MS
                    })
            {
                path.push(vec![])
            }
            path.last_mut().unwrap().push((ts, v));
            prev = Some(p);
        }
        let mut tmp = NetworkView::default();
        tmp.replay = Some(n.now());
        solid(
            f,
            middle(lr, 1, 0),
            &tmp,
            &path,
            [0., max],
            t.value,
            a.graph.is_ascii(),
        );
        top += 4;
    }
    let table = panel(
        f,
        middle(r, top, 8),
        a,
        &format!(
            "SPEEDTEST HISTORY · {}/{} · Up/Down select · End latest",
            if a.history.is_empty() { 0 } else { idx + 1 },
            a.history.len()
        ),
    );
    row(
        f,
        table,
        0,
        " Local date          Down    Up Mbps    Idle  Loaded ms   Status",
        t.dim,
    );
    let size = table.height.saturating_sub(1) as usize;
    for (j, (i, e)) in a
        .history
        .iter()
        .enumerate()
        .skip(
            idx.saturating_sub(size / 2)
                .min(a.history.len().saturating_sub(size)),
        )
        .take(size)
        .enumerate()
    {
        row(
            f,
            table,
            j as u16 + 1,
            format!(
                "{}{} {:>7.1} {:>7} {:>8} {:>8}   {}",
                if i == idx { ">" } else { " " },
                crate::signal_history::local_stamp(e.ended_unix),
                e.download_bps / 1e6,
                upload(e),
                value(e.ping_idle_ms),
                value(e.ping_loaded_ms),
                e.status.label()
            ),
            if i == idx { t.accent } else { t.fg },
        );
    }
    let q = panel(
        f,
        middle(r, h.saturating_sub(8), 1),
        a,
        "CONNECTION QUALITY · ICMP ms",
    );
    if let Some(e) = a.history.get(idx) {
        if let Some(l) = &e.latency {
            for (i, (phase, title)) in [
                (P::IdleBaseline, "Idle"),
                (P::Download, "Download loaded"),
                (P::Upload, "Upload loaded"),
                (P::Recovery, "Recovery"),
            ]
            .into_iter()
            .enumerate()
            {
                let text = match l.phases.iter().find(|s| s.phase == phase) {
                    Some(p) => match p.coverage {
                        C::NotMeasured => "Not measured".into(),
                        C::Insufficient => "Insufficient samples".into(),
                        C::Cancelled => "Cancelled".into(),
                        state => format!(
                            "P50 {}   {:?}    {} replies",
                            value(p.stats.p50_ms),
                            state,
                            p.stats.replies
                        ),
                    },
                    None => "Not measured".into(),
                };
                row(f, q, i as u16, format!("{title}: {text}"), t.fg);
            }
            row(
                f,
                q,
                4,
                format!(
                    "Delta P50    Down {}    Up {}",
                    value(l.download_delta_ms),
                    value(l.upload_delta_ms)
                ),
                t.value,
            );
        } else {
            row(
                f,
                q,
                0,
                format!(
                    "Idle {}   Legacy Loaded {}",
                    value(e.ping_idle_ms),
                    value(e.ping_loaded_ms)
                ),
                t.fg,
            );
            row(f, q, 1, "Download / upload loaded: Not recorded", t.dim);
            row(f, q, 2, "Recovery: Not recorded", t.dim);
        }
    } else {
        row(f, q, 0, absent(n), t.dim);
        row(f, q, 1, format!("Recovery: {}", absent(n)), t.dim)
    }
    row(f, r, h - 1, progress(a), t.accent)
}

pub const METRICS: [&str; 7] = [
    "RTT ms",
    "RSRP dBm",
    "SINR dB",
    "RSRQ dB",
    "RSSI dBm",
    "Jitter ms |delta|",
    "ICMP no reply (1=yes)",
];
fn radio_value(s: &crate::network::radio::RadioSample, m: usize) -> Option<f64> {
    match m {
        1 => s.rsrp_dbm,
        2 => s.sinr_db,
        3 => s.rsrq_db,
        4 => s.rssi_dbm,
        _ => None,
    }
    .filter(|v| v.is_finite())
    .and_then(|v| v.to_string().parse().ok())
}
fn derived(rows: &[crate::network::NetworkSample], i: usize, m: usize) -> (Option<f64>, bool) {
    let s = &rows[i];
    let p = i.checked_sub(1).map(|i| &rows[i]).filter(|p| {
        p.run == s.run
            && s.at_unix_ms.saturating_sub(p.at_unix_ms) <= crate::network::radio::RUN_GAP_MS
    });
    let x = if m == 5 {
        p.and_then(|p| Some((p.rtt_ms? - s.rtt_ms?).abs()))
    } else if s.kind == ProbeKind::Icmp {
        match s.outcome {
            ProbeOutcome::Success => Some(0.),
            ProbeOutcome::NoReply | ProbeOutcome::Timeout => Some(1.),
            _ => None,
        }
    } else {
        None
    };
    (x, p.is_none() || m == 6)
}
fn metric_series(n: &NetworkView, m: usize, stale: u64) -> Vec<Vec<(u64, f64)>> {
    if m == 0 {
        return series(n);
    }
    let mut segments: Vec<Vec<(u64, f64)>> = vec![];
    let mut open = false;
    let mut point = |time, x: Option<f64>, cut| {
        if let Some(v) = x {
            if !open || cut {
                segments.push(Vec::new())
            }
            segments.last_mut().unwrap().push((time, v));
            open = true;
        } else {
            open = false;
        }
    };
    if (1..=4).contains(&m) {
        let (lo, hi) = n.bounds();
        let mut last = None;
        for s in n.radio.samples().filter(|s| (lo..=hi).contains(&s.at_ms)) {
            point(
                s.at_ms,
                radio_value(s, m),
                last.is_some_and(|t| s.at_ms.saturating_sub(t) > stale),
            );
            last = Some(s.at_ms);
        }
    } else {
        let rows = n.visible();
        for (i, s) in rows.iter().enumerate() {
            let (x, cut) = derived(rows, i, m);
            point(s.at_unix_ms, x, cut);
        }
    }
    segments
}
fn correlation(f: &mut Frame, r: Rect, a: &App) {
    use crate::network::radio::{associate_radio, CorrKind, RadioAssoc};
    let n = &a.net;
    let t = &a.theme;
    let h = r.height;
    let stale = a.refresh_ms.max(2000).saturating_mul(3);
    let (lo, hi) = n.bounds();
    let at = n.selected().map_or(hi, |s| s.at_unix_ms);
    let (assoc, context) = associate_radio(&n.radio, at, stale);
    let age = match assoc {
        RadioAssoc::Live { age_ms } => format!("Radio {} prior", duration_label(age_ms)),
        RadioAssoc::Stale { age_ms } => format!("Stale radio {}", duration_label(age_ms)),
        _ => "Radio missing".into(),
    };
    header(f, r, a);
    let lanes = if h >= 43 {
        5
    } else if h >= 34 {
        4
    } else if h >= 16 {
        3
    } else if h >= 13 {
        2
    } else {
        1
    };
    let body = h.saturating_sub(7);
    let colors = [t.value, t.accent, t.ok, t.warn, t.fg, t.title, t.danger];
    let width = r.width - 10;
    for i in 0..lanes {
        let m = (n.metric + i as usize) % METRICS.len();
        let y = 1 + body * i / lanes;
        let height = body * (i + 1) / lanes - body * i / lanes;
        let plot = Rect::new(r.x + 10, r.y + y + 1, width, height.saturating_sub(1));
        let data = metric_series(n, m, stale);
        let at_cursor = || {
            let s = n.selected()?;
            let rows = n.visible();
            let i = rows
                .binary_search_by_key(&(s.at_unix_ms, s.run, s.seq), |p| {
                    (p.at_unix_ms, p.run, p.seq)
                })
                .ok()?;
            derived(rows, i, m).0
        };
        let selected = if (1..=4).contains(&m) {
            context.and_then(|s| radio_value(s, m))
        } else if m == 0 {
            n.selected().and_then(|s| s.rtt_ms)
        } else {
            at_cursor()
        };
        let current = if (1..=4).contains(&m) {
            n.radio
                .samples()
                .next_back()
                .and_then(|s| radio_value(s, m))
        } else if m == 0 {
            n.rows().last().and_then(|s| s.rtt_ms)
        } else {
            n.rows()
                .len()
                .checked_sub(1)
                .and_then(|i| derived(n.rows(), i, m).0)
        };
        let label = if (1..=4).contains(&m) && !matches!(assoc, RadioAssoc::Live { age_ms: 0 }) {
            "Context"
        } else {
            "Selected"
        };
        let exact = |v: Option<f64>| v.map_or("-".into(), trimmed);
        row(
            f,
            r,
            y,
            format!(
                " {:22}  Current {:12}  {label} {}",
                METRICS[m],
                exact(current),
                exact(selected)
            ),
            colors[m],
        );
        if plot.is_empty() {
            continue;
        }
        let (mut min, mut max) = data
            .iter()
            .flatten()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), &(_, v)| {
                (l.min(v), h.max(v))
            });
        if data.is_empty() {
            row(f, r, y + 1, absent(n), t.dim);
            min = 0.;
            max = 1.;
        } else {
            if m == 6 {
                min = 0.;
                max = 1.;
            } else if min == max {
                min -= 1.;
                max += 1.;
            }
            row(
                f,
                Rect { width: 10, ..r },
                y + 1,
                format!("{max:>8.2}"),
                t.dim,
            );
            if height > 2 {
                row(
                    f,
                    Rect { width: 10, ..r },
                    y + height - 1,
                    format!("{min:>8.2}"),
                    t.dim,
                );
            }
        }
        solid(f, plot, n, &data, [min, max], colors[m], a.graph.is_ascii());
    }
    let y = h.saturating_sub(6);
    row(
        f,
        r,
        y,
        format!(
            " Local    {:<w$}{}",
            crate::signal_history::local_clock_ms(lo),
            crate::signal_history::local_clock_ms(hi),
            w = width.saturating_sub(13) as usize
        ),
        t.dim,
    );
    row(f, r, y + 1, " Events", t.accent);
    let x = |ts| r.x + 10 + axis(n, ts, width);
    let mut mark = |ts, s: &str, c| {
        f.buffer_mut()[(x(ts), r.y + y + 1)].set_symbol(s).set_fg(c);
    };
    let events = n.marks(stale);
    let mut nearest = None;
    let mut distance = u64::MAX;
    for e in events.iter().filter(|e| (lo..=hi).contains(&e.at_ms)) {
        let letter = match e.kind {
            CorrKind::CellChange => "C",
            CorrKind::BandChange => "B",
            CorrKind::NetTypeChange => "N",
            CorrKind::PhaseChange => "P",
            CorrKind::LatencySpike => "S",
            CorrKind::MeasurementGap => "G",
            CorrKind::StaleRadio => "R",
            CorrKind::NoReplyBurst => "!",
            _ => "x",
        };
        mark(e.at_ms, letter, t.accent);
        let d = e.at_ms.abs_diff(at);
        if d <= distance {
            nearest = Some(e);
            distance = d;
        }
    }
    for s in n
        .visible()
        .iter()
        .filter(|s| s.outcome != ProbeOutcome::Success)
    {
        mark(
            s.at_unix_ms,
            if matches!(s.outcome, ProbeOutcome::NoReply | ProbeOutcome::Timeout) {
                "!"
            } else {
                "x"
            },
            t.danger,
        )
    }
    let note = nearest.map_or_else(
        || " No events in window".into(),
        |e| {
            format!(
                " {:?}  {}  {:?}  {}",
                e.evidence,
                crate::signal_history::local_clock_ms(e.at_ms),
                e.kind,
                e.detail
            )
        },
    );
    row(f, r, y + 2, note, t.fg);
    row(f, r, y + 3, selected(n), t.value);
    row(
        f,
        r,
        y + 4,
        format!(" {age}    ! no reply   x error   G gap   P phase"),
        t.dim,
    );
    row(
        f,
        r,
        y + 5,
        " m metrics   Up/Down pin   End live   w window   n target   o protocol",
        t.accent,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn timeout_has_its_own_row_at_the_window_edge() {
        use crate::network::{MeasurePhase, MeasureSource, NetworkSample, ProbeRunId};
        let mut app = App::new(
            crate::theme::by_name("dark"),
            crate::theme::GraphStyle::Braille,
            crate::app::View::Full,
            100,
            2000,
        );
        app.net.target("test.local").unwrap();
        let target = app.net.key().unwrap().target.clone();
        for (seq, time, outcome, rtt) in [
            (1, 1000, ProbeOutcome::Timeout, None),
            (
                2,
                1000 + app.net.seconds() * 1000,
                ProbeOutcome::Success,
                Some(3.),
            ),
        ] {
            app.net.ingest(NetworkSample::new(
                ProbeRunId(1),
                seq,
                target.clone(),
                None,
                ProbeKind::Icmp,
                MeasureSource::Replay,
                MeasurePhase::Standalone,
                time,
                0,
                outcome,
                rtt,
            ));
        }
        for h in [10, 11, 12, 24] {
            let mut t = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, h)).unwrap();
            let frame = t.draw(|f| latency(f, f.area(), &app)).unwrap();
            let y = if h < 12 { h - 4 } else { h - 5 };
            assert_eq!(frame.buffer[(10, y - 1)].symbol(), "!");
            let axis: String = (0..80).map(|x| frame.buffer[(x, y)].symbol()).collect();
            assert!(
                axis.starts_with(&format!(
                    " Local    {}",
                    crate::signal_history::local_clock_ms(1000)
                )),
                "{axis}"
            );
            assert!(axis.contains(&crate::signal_history::local_clock_ms(app.net.bounds().1)));
        }
    }
    #[test]
    fn net_chart_draws_a_regressing_series_without_wrapping() {
        let n = NetworkView::default();
        let (lo, hi) = n.bounds();
        let seg = vec![vec![(hi, 4.0), (lo + 1000, 2.0), (hi - 1000, 3.0)]];
        let mut t = ratatui::Terminal::new(ratatui::backend::TestBackend::new(40, 8)).unwrap();
        t.draw(|f| {
            solid(
                f,
                Rect::new(0, 0, 40, 8),
                &n,
                &seg,
                [0., 5.],
                Color::Cyan,
                false,
            )
        })
        .unwrap();
    }
}
