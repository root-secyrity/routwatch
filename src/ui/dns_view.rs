//! The DNS tab: whether a delay comes from DNS or from the network, and the
//! router's own DNS setting.
//!
//! The figures are one [`DnsReport`], judged here with the Latency samples of
//! this session. Everything stands in memory: a frame reads no file and sends
//! nothing. A panel without a measurement says so, and a query that failed is
//! named and never drawn as a zero.

use crate::app::{App, DnsPreset, DNS_PRESETS};
use crate::network::dns::{
    judge_dns, network_reading, DnsConfidence, DnsGroup, DnsOutcome, DnsReading, DnsReport,
    DnsStats, DnsVerdict, ResolverList,
};
use crate::theme::Theme;
use crate::ui::adapt::{self, PanelSpec};
use crate::ui::chart::ascii_glyph_if;
use crate::ui::plot;
use crate::ui::tabs::{truncate, wrap_words};
use crate::ui::usage_view::{boxed, column};
use crate::ui::widgets::{dur, opt_f, pad, width_of};
use crate::write::WriteState;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};
use ratatui::Frame;

/// Columns at which the panels sit side by side.
const WIDE_W: u16 = 120;
/// Below this many rows the tab is one panel.
const ONE_PANEL_H: u16 = 12;
/// The narrowest router panel that holds a preset and its two servers.
const ROUTER_W: u16 = 50;
/// Columns of PATH at which its nodes are drawn as boxes.
const NODES_W: u16 = 90;
/// The widths of the three columns every row of the wide layout shares.
fn wide_columns(width: u16) -> [u16; 3] {
    let router = ROUTER_W.max(width / 3);
    let middle = (width - router) / 2;
    [width - router - middle, middle, router]
}

/// The label column of every panel.
const LABEL_W: usize = 11;

/// What one frame shows: the report as this frame may print it.
struct Shown {
    report: Option<(DnsReport, u64)>,
    list: Option<ResolverList>,
    name: String,
    /// Why there is nothing to show, or what goes on.
    state: String,
    measuring: bool,
}

fn shown(app: &App) -> Shown {
    let report = app.dns.report.as_ref().map(|(r, at)| {
        let mut r = r.clone();
        r.verdict = judge_dns(&r, network_reading(app.net.all_samples(), *at));
        (if app.hide_router { r.redacted() } else { r }, *at)
    });
    let seconds = app.dns.seconds();
    let state = match seconds {
        Some(s) => format!("measuring · {s} s · x stops"),
        None if app.net.preview => "not measured in a preview".into(),
        None if app.net.replay.is_some() => "not measured in a replay".into(),
        None if app.dns.stopped => "stopped · press m".into(),
        None => "not measured · press m".into(),
    };
    Shown {
        // Only a report can mask its servers, so a masked frame has no other list.
        list: if app.hide_router {
            report.as_ref().map(|(r, _)| r.resolvers.clone())
        } else {
            app.dns.list.clone()
        },
        name: if app.hide_router {
            "(name)".into()
        } else {
            app.dns.name.clone()
        },
        report,
        state,
        measuring: seconds.is_some(),
    }
}

impl Shown {
    fn report(&self) -> Option<&DnsReport> {
        self.report.as_ref().map(|(r, _)| r)
    }
}

fn ms(v: f64) -> String {
    format!("{v:.1} ms")
}

/// One row cut to `width` cells, with a mark where text is missing.
fn fit(spans: Vec<Span<'static>>, width: usize) -> Line<'static> {
    let mut left = width;
    let mut out = Vec::new();
    for s in spans {
        let w = width_of(&s.content);
        if w <= left {
            left -= w;
            out.push(s);
            continue;
        }
        if left > 0 {
            out.push(Span::styled(truncate(&s.content, left), s.style));
        }
        break;
    }
    Line::from(out)
}

fn text(s: impl Into<String>, c: Color) -> Span<'static> {
    Span::styled(s.into(), Style::default().fg(c))
}

/// A label and its value.
fn row(label: &str, rest: Vec<Span<'static>>, t: &Theme) -> Vec<Span<'static>> {
    let mut out = vec![text(pad(label, LABEL_W), t.dim)];
    out.extend(rest);
    out
}

/// [`row`] over as many rows as `width` needs: a part that does not fit starts
/// the next one, without the dot that joined it.
fn folded(
    label: &str,
    value: Vec<Span<'static>>,
    width: usize,
    t: &Theme,
) -> Vec<Vec<Span<'static>>> {
    let room = width.saturating_sub(LABEL_W);
    let (mut out, mut line, mut used) = (Vec::new(), Vec::new(), 0);
    for part in value {
        let w = width_of(&part.content);
        if used + w <= room {
            used += w;
            line.push(part);
            continue;
        }
        let words = part.content.trim_start_matches([' ', '·']).to_string();
        for piece in wrap_words(&words, room) {
            if !line.is_empty() {
                out.push(std::mem::take(&mut line));
            }
            used = width_of(&piece);
            line.push(Span::styled(piece, part.style));
        }
    }
    out.push(line);
    out.into_iter()
        .enumerate()
        .map(|(i, line)| row(if i == 0 { label } else { "" }, line, t))
        .collect()
}

/// One text over as many rows as `width` needs.
fn flow(part: Span<'static>, width: usize) -> Vec<Vec<Span<'static>>> {
    wrap_words(&part.content, width)
        .into_iter()
        .map(|piece| vec![Span::styled(piece, part.style)])
        .collect()
}

/// A panel with a dim note at the right end of its title.
fn panel(title: &str, note: &str, t: &Theme) -> Block<'static> {
    let block = boxed(title.to_string(), t);
    if note.is_empty() {
        return block;
    }
    block.title_top(Line::from(text(format!(" {note} "), t.dim)).right_aligned())
}

/// The rows that fit; the bottom border counts the others.
fn draw(f: &mut Frame, area: Rect, mut block: Block<'static>, rows: Vec<Vec<Span<'static>>>) {
    let inner = block.inner(area);
    let hidden = rows.len().saturating_sub(inner.height as usize);
    if hidden > 0 {
        block = block.title_bottom(Line::from(format!(" {hidden} more ")).right_aligned());
    }
    f.render_widget(block, area);
    let lines: Vec<Line> = rows
        .into_iter()
        .take(inner.height as usize)
        .map(|r| fit(r, inner.width as usize))
        .collect();
    f.render_widget(Paragraph::new(lines), inner);
}

// ---------------------------------------------------------------- the texts

/// How the queries of a group ended, answers first.
fn counts(g: &DnsGroup) -> String {
    let mut out = format!("{} of {} replied", g.answers, g.queries.len());
    for (o, n) in g.outcomes.iter().filter(|(o, _)| !o.is_answer()) {
        out += &format!(" · {n} {}", o.label());
    }
    out
}

fn headline(s: &Shown, t: &Theme) -> Span<'static> {
    let bold = |c: Color| Style::default().fg(c).add_modifier(Modifier::BOLD);
    if s.measuring {
        return Span::styled(s.state.clone(), bold(t.accent));
    }
    let Some(r) = s.report() else {
        return Span::styled(s.state.clone(), bold(t.dim));
    };
    let v = r.verdict.verdict;
    let (mark, c) = match v {
        DnsVerdict::BothFine => ("●", t.ok),
        DnsVerdict::FiguresOnly => ("●", t.fg),
        DnsVerdict::NoAnswer | DnsVerdict::ErrorsOnly => ("▲", t.danger),
        _ => ("▲", t.warn),
    };
    Span::styled(format!("{mark} {}", v.label()), bold(c))
}

fn resolver_value(s: &Shown, t: &Theme) -> Vec<Span<'static>> {
    let used = match s.report() {
        Some(r) => r.resolvers.in_use(),
        None => s.list.as_ref().and_then(|l| l.in_use()),
    };
    match used {
        Some(d) => vec![
            text(d.address.clone(), t.fg),
            text(format!(" · {} · in use", d.label()), t.dim),
        ],
        None => vec![text("not known", t.dim)],
    }
}

/// Where the time of a new name goes, in one sentence.
fn split_text(r: &DnsReport) -> String {
    match (r.verdict.beyond_ms, r.repeated.stats, r.new_names.stats) {
        (Some(beyond), Some(s), _) => {
            format!(
                "{} to it · {} beyond, an estimate",
                ms(s.median_ms),
                ms(beyond)
            )
        }
        (None, Some(_), Some(_)) => {
            "new names came back as fast as the repeated one · n sets another".into()
        }
        _ => "not enough replies to split the time".into(),
    }
}

/// How to get the network reading a verdict needs.
fn reading_hint(r: &DnsReading) -> Option<&'static str> {
    match r {
        // The default target of Latency is the gateway, so a run on it alone
        // never judges the way out.
        DnsReading::None | DnsReading::LocalOnly => {
            Some("take one outside the LAN: tab 4, → Latency, u host, Enter twice")
        }
        DnsReading::FewOutside => Some("Enter on Latency (tab 4) takes more"),
        DnsReading::Outside { .. } => None,
    }
}

fn verdict_rows(
    s: &Shown,
    app: &App,
    width: usize,
    (resolver, path): (bool, bool),
) -> Vec<Vec<Span<'static>>> {
    let t = &app.theme;
    let mut out = flow(headline(s, t), width);
    if s.measuring && s.report.is_some() {
        out.extend(flow(
            text("the figures are those of the run before", t.dim),
            width,
        ));
    }
    if let Some(r) = s.report() {
        let v = &r.verdict;
        if let Some(c) = v.confidence {
            let colour = match c {
                DnsConfidence::High => t.ok,
                DnsConfidence::Low => t.warn,
            };
            let why = v.reason.as_ref().map(|w| format!(" · {w}"));
            out.extend(folded(
                "confidence",
                vec![
                    text(c.label(), colour),
                    text(why.unwrap_or_default(), t.dim),
                ],
                width,
                t,
            ));
        }
        if v.verdict == DnsVerdict::NameMissing {
            out.extend(folded(
                "next",
                vec![text("n sets another test name", t.accent)],
                width,
                t,
            ));
        }
        let new = match r.new_names.stats {
            Some(st) => vec![
                text(ms(st.median_ms), t.fg),
                text(" median", t.dim),
                text(format!(" · {}", counts(&r.new_names)), t.dim),
            ],
            None => vec![text(counts(&r.new_names), t.warn)],
        };
        out.extend(folded("DNS new", new, width, t));
        let mut network = match &v.network {
            DnsReading::Outside {
                address,
                median_ms,
                replies,
                newest_unix_ms,
            } => {
                let age = app.net.now().saturating_sub(*newest_unix_ms) / 1000;
                vec![
                    text(ms(*median_ms), t.fg),
                    text(" median", t.dim),
                    text(format!(" · {address}"), t.dim),
                    text(format!(" · {replies} replies"), t.dim),
                    text(format!(" · {} ago", dur(age)), t.dim),
                ]
            }
            other => vec![text(other.label(), t.warn)],
        };
        let mut below = Vec::new();
        if let Some(hint) = reading_hint(&v.network) {
            // Beside the label where it fits, else on rows of the full width.
            let joined = format!(" · {hint}");
            if LABEL_W + width_of(v.network.label()) + width_of(&joined) <= width {
                network.push(text(joined, t.dim));
            } else {
                below = flow(text(hint, t.dim), width);
            }
        }
        out.extend(folded("network", network, width, t));
        out.extend(below);
    }
    if resolver {
        out.extend(folded("resolver", resolver_value(s, t), width, t));
    }
    if path {
        let value = s.report().map_or("not measured".into(), split_text);
        out.extend(folded("path", vec![text(value, t.fg)], width, t));
    }
    if let Some(sig) = app.snap.as_ref().map(|s| &s.signal) {
        out.extend(folded(
            "signal",
            vec![
                text(format!("RSRP {}", opt_f(sig.rsrp_dbm, "dBm")), t.fg),
                text(format!(" · SINR {}", opt_f(sig.sinr_db, "dB")), t.fg),
                text(" · context, not a cause", t.dim),
            ],
            width,
            t,
        ));
    }
    out
}

fn resolver_rows(s: &Shown, app: &App, width: usize) -> Vec<Vec<Span<'static>>> {
    let t = &app.theme;
    let mut out = Vec::new();
    match &s.list {
        None => out.push(vec![text(
            if app.net.preview {
                "not read in a preview"
            } else if app.net.replay.is_some() {
                "not read in a replay"
            } else {
                "reading /etc/resolv.conf"
            },
            t.dim,
        )]),
        Some(list) => {
            let w = list.servers.iter().map(|d| width_of(&d.address)).max();
            let w = w.unwrap_or(0).min(26);
            for d in &list.servers {
                let (mark, note, c) = if d.measured {
                    ("●", "in use", t.ok)
                } else if d.stub {
                    ("·", "forwards to the one in use", t.dim)
                } else {
                    ("▲", "may bypass the first", t.warn)
                };
                let mut line = vec![
                    text(format!("{mark} "), c),
                    text(pad(&truncate(&d.address, w), w + 2), t.fg),
                    text(pad(d.label(), 12), t.dim),
                ];
                if 2 + w + 2 + 12 + width_of(note) <= width {
                    line.push(text(note, c));
                    out.push(line);
                } else {
                    out.push(line);
                    out.push(vec![text(format!("  {note}"), c)]);
                }
            }
            for p in &list.problems {
                out.extend(flow(text(p.clone(), t.warn), width));
            }
        }
    }
    let software = s.report().map_or("not asked", |r| r.software.label());
    out.push(row("software", vec![text(software.to_string(), t.fg)], t));
    out.extend(folded(
        "test name",
        vec![text(s.name.clone(), t.fg), text(" · n sets it", t.dim)],
        width,
        t,
    ));
    out
}

fn preset_row(i: usize, app: &App) -> Vec<Span<'static>> {
    let t = &app.theme;
    let (name, preset) = &DNS_PRESETS[i];
    let detail = match preset {
        DnsPreset::Automatic => "the servers DHCP hands out".to_string(),
        DnsPreset::Servers(a, b) => format!("{a} / {b}"),
        DnsPreset::Custom => "type any two IPv4 servers".to_string(),
    };
    let on = i == app.dns_preset;
    let style = if on {
        Style::default()
            .fg(crate::ui::active_text_colour(t))
            .bg(t.accent)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(t.fg)
    };
    let mark = if on { "▶" } else { " " };
    // The detail beside it says the rest of the Custom label.
    let name = name.split(" (type").next().unwrap_or(name);
    vec![
        Span::styled(format!("{mark} {}", pad(name, 17)), style),
        text(detail, t.dim),
    ]
}

/// The presets that fit `room` rows, the selected one always among them.
fn presets(app: &App, room: usize) -> Vec<Vec<Span<'static>>> {
    let n = DNS_PRESETS.len();
    let room = room.min(n);
    let first = (app.dns_preset + 1).saturating_sub(room).min(n - room);
    (first..first + room).map(|i| preset_row(i, app)).collect()
}

fn write_colour(app: &App) -> Color {
    match &app.write {
        WriteState::Failed { .. } => app.theme.danger,
        WriteState::Success { .. } => app.theme.ok,
        WriteState::Idle => app.theme.dim,
        _ => app.theme.warn,
    }
}

const NO_SETTING: &str = "no: this firmware has no LAN DHCP DNS setting";

/// The router panel for `width` cells: what it advertises, then the presets
/// that fit in `height` rows, then the write row, which wraps up to `wrap`
/// rows and is cut with a mark after them.
fn router_rows(app: &App, width: usize, height: usize, wrap: usize) -> Vec<Vec<Span<'static>>> {
    let t = &app.theme;
    let mut head = Vec::new();
    match app.snap.as_ref().and_then(|s| s.dns.as_ref()) {
        Some(d) => {
            let or_dash = |v: &Option<String>| v.clone().unwrap_or_else(|| "-".into());
            let manual = d.is_manual();
            head.push(row(
                "current",
                vec![
                    text(
                        if manual {
                            "manual"
                        } else {
                            "router as resolver"
                        },
                        if manual { t.accent } else { t.ok },
                    ),
                    text(
                        format!(" {} / {}", or_dash(&d.primary), or_dash(&d.secondary)),
                        t.fg,
                    ),
                ],
                t,
            ));
        }
        None if app.snap.is_none() => {
            head.push(vec![text("waiting for the first sample", t.dim)]);
        }
        None => head.push(vec![text(
            "dhcp/settings unavailable on this firmware",
            t.danger,
        )]),
    }
    let room = width.saturating_sub(LABEL_W);
    let hidden = app.dns_setting_hidden();
    if hidden {
        for (i, part) in wrap_words(NO_SETTING, room).into_iter().enumerate() {
            let label = if i == 0 { "editable" } else { "" };
            head.push(row(label, vec![text(part, t.warn)], t));
        }
    }
    let label = app.write.label();
    let mut parts = wrap_words(&label, room);
    if parts.len() > wrap {
        // The last row the panel gives carries the rest, cut with a mark.
        let rest = parts.split_off(wrap.saturating_sub(1)).join(" ");
        parts.push(truncate(&rest, room));
    }
    let mut foot: Vec<_> = parts
        .into_iter()
        .enumerate()
        .map(|(i, part)| {
            let label = if i == 0 { "write" } else { "" };
            row(label, vec![text(part, write_colour(app))], t)
        })
        .collect();
    let whole = "every write is verified by reading dhcp/settings back";
    let verified = if width_of(whole) <= width {
        whole
    } else {
        "verified by reading dhcp/settings back"
    };
    foot.push(vec![text(verified, t.dim)]);
    let room = height.saturating_sub(head.len() + foot.len());
    if !hidden {
        head.extend(presets(app, room.max(1)));
    }
    head.extend(foot);
    head
}

/// The router's own answer to new names, beside that of the resolver.
fn router_line(s: &Shown, t: &Theme) -> Vec<Span<'static>> {
    let Some(r) = s.report() else {
        return row("router", vec![text("not asked", t.dim)], t);
    };
    let value = match (&r.router, &r.router_address) {
        (Some(g), Some(address)) => {
            let figure = g
                .stats
                .map_or_else(|| counts(g), |st| format!("{} median", ms(st.median_ms)));
            let versus = match r.verdict.router {
                Some(v) => v.label(),
                None => "no comparison",
            };
            vec![
                text(format!("{address} "), t.fg),
                text(figure, t.fg),
                text(format!(" · {versus}"), t.accent),
                text(" · not valid if the gateway redirects port 53", t.dim),
            ]
        }
        _ => vec![text(
            format!("not asked: {}", r.router_skipped.unwrap_or("-")),
            t.dim,
        )],
    };
    row("router", value, t)
}

// -------------------------------------------------------------- the drawing

/// The split as a bar of `width` cells: the repeated name, then the rest.
fn share_bar(near: f64, beyond: f64, width: usize, app: &App) -> Vec<Span<'static>> {
    let total = near + beyond;
    if total <= 0.0 || width < 2 {
        return Vec::new();
    }
    // Both parts were measured, so neither rounds away.
    let first = ((near / total * width as f64).round() as usize).clamp(1, width - 1);
    let ascii = app.graph.is_ascii();
    let (a, b) = if ascii { ("=", "#") } else { ("█", "█") };
    vec![
        text(a.repeat(first), app.theme.ok),
        text(b.repeat(width - first), app.theme.accent),
    ]
}

fn path_panel(f: &mut Frame, area: Rect, app: &App, s: &Shown) {
    let t = &app.theme;
    let block = panel("PATH", "where the time goes", t);
    let inner = block.inner(area);
    let width = inner.width as usize;
    let split = s.report().and_then(|r| {
        let beyond = r.verdict.beyond_ms?;
        Some((r.repeated.stats?.median_ms, beyond, r.resolvers.in_use()?))
    });
    let boxes = split.is_some() && inner.width >= NODES_W && inner.height >= 5;
    let mut rows = Vec::new();
    match (&split, s.report()) {
        (Some((near, beyond, used)), _) => {
            let used = truncate(&used.address, 28);
            if boxes {
                rows.extend(node_rows(*near, *beyond, &used, width, app));
            } else {
                rows.push(vec![
                    text("this host", t.fg),
                    text(format!(" ─ {} → ", ms(*near)), t.ok),
                    text(used, t.fg),
                    text(format!(" ─ {} → ", ms(*beyond)), t.accent),
                    text("names are looked up", t.fg),
                    text(" · an estimate", t.dim),
                ]);
            }
            let label = "share of one new lookup  ";
            let total = format!(" {}", ms(near + beyond));
            let bar = width.saturating_sub(width_of(label) + width_of(&total));
            let mut share = vec![text(label, t.dim)];
            share.extend(share_bar(*near, *beyond, bar, app));
            share.push(text(total, t.fg));
            rows.push(share);
        }
        (None, Some(r)) => rows.push(vec![text(split_text(r), t.warn)]),
        (None, None) => rows.push(vec![text(s.state.clone(), t.dim)]),
    }
    if s.report.is_some() {
        rows.push(router_line(s, t));
    }
    draw(f, area, block, rows);
}

/// Three boxes and the two times between them, on three rows.
fn node_rows(
    near: f64,
    beyond: f64,
    used: &str,
    width: usize,
    app: &App,
) -> Vec<Vec<Span<'static>>> {
    let t = &app.theme;
    let nodes = [
        ("this host".to_string(), t.ok),
        (used.to_string(), t.ok),
        ("names are looked up".to_string(), t.accent),
    ];
    let boxed_w: usize = nodes.iter().map(|(n, _)| width_of(n) + 4).sum();
    let free = width.saturating_sub(boxed_w);
    // The second leg is the longer one in time as a rule, so it gets the room.
    let legs = [free * 2 / 5, free - free * 2 / 5];
    let labels = [
        (ms(near), "repeated name", t.ok),
        (
            ms(beyond),
            if legs[1] > 32 {
                "new less repeated: an estimate"
            } else {
                "an estimate"
            },
            t.accent,
        ),
    ];
    let centred = |s: &str, w: usize| {
        let s = truncate(s, w);
        let left = (w - width_of(&s)) / 2;
        pad(&format!("{}{s}", " ".repeat(left)), w)
    };
    let mut rows = vec![Vec::new(), Vec::new(), Vec::new()];
    for (i, (name, c)) in nodes.iter().enumerate() {
        let w = width_of(name) + 2;
        rows[0].push(text(format!("┌{}┐", "─".repeat(w)), *c));
        rows[1].push(text("│ ", *c));
        rows[1].push(text(name.clone(), t.fg));
        rows[1].push(text(" │", *c));
        rows[2].push(text(format!("└{}┘", "─".repeat(w)), *c));
        if let Some((time, what, c)) = labels.get(i) {
            let w = legs[i];
            rows[0].push(text(centred(time, w), *c));
            let line = format!(" {}→ ", "─".repeat(w.saturating_sub(3)));
            rows[1].push(text(line, *c));
            rows[2].push(text(centred(what, w), t.dim));
        }
    }
    rows
}

/// One bar per query on a scale of its own from zero. A failed query has its
/// name in the place of its bar.
fn chart_panel(
    f: &mut Frame,
    area: Rect,
    app: &App,
    s: &Shown,
    title: &str,
    group: Option<&DnsGroup>,
    colour: Color,
) {
    let t = &app.theme;
    let block = panel(title, "own scale", t);
    let Some(g) = group else {
        draw(f, area, block, vec![vec![text(s.state.clone(), t.dim)]]);
        return;
    };
    let inner = block.inner(area);
    let (w, h) = (inner.width as usize, inner.height as usize);
    // The statistics hold the median as well, so it leaves before a failure.
    let foot = g
        .stats
        .map(|st| format!("median {} · {}", ms(st.median_ms), counts(g)))
        .filter(|foot| width_of(foot) <= w)
        .unwrap_or_else(|| counts(g));
    let foot = vec![text(foot, t.fg)];
    const GUTTER: usize = 6;
    let n = g.queries.len().max(1);
    let slot = w.saturating_sub(GUTTER) / n;
    // The numbers of the bars and the foot stand below the plot, and the
    // figure of the tallest bar above it.
    let high = h.saturating_sub(3);
    let peak = g.queries.iter().filter_map(|q| q.ms).fold(0.0, f64::max);
    if slot < 2 || high < 2 {
        draw(f, area, block, vec![foot]);
        return;
    }
    let bar = (slot - 1).min(8);
    let top = plot::ceiling(peak);
    let ascii = app.graph.is_ascii();
    // Cells of the plot and of the figure row above it, as text and colour.
    let mut cells = vec![vec![(' ', t.dim); slot * n]; high + 1];
    for (i, q) in g.queries.iter().enumerate() {
        let x = i * slot;
        match q.ms {
            Some(v) => {
                let glyphs = column(v, top, high);
                for (y, ch) in glyphs.iter().enumerate() {
                    for cell in &mut cells[y + 1][x..x + bar] {
                        *cell = (ascii_glyph_if(*ch, ascii), colour);
                    }
                }
                let figure = if v < 10.0 {
                    format!("{v:.1}")
                } else {
                    format!("{v:.0}")
                };
                if figure.len() < slot {
                    let y = glyphs.iter().position(|c| *c != ' ').unwrap_or(high);
                    for (k, ch) in figure.chars().enumerate() {
                        cells[y][x + k] = (ch, t.fg);
                    }
                }
            }
            None => {
                let name = match q.outcome {
                    DnsOutcome::Timeout => "time out",
                    other => other.label(),
                };
                let mut lines: Vec<&str> = name.split(' ').collect();
                // The foot names what a narrow slot can only mark.
                if lines.len() > high || lines.iter().any(|l| l.len() > bar) {
                    lines = vec!["x"];
                }
                let first = high + 1 - lines.len();
                for (y, line) in lines.iter().enumerate() {
                    for (k, ch) in line.chars().enumerate() {
                        cells[first + y][x + k] = (ch, t.danger);
                    }
                }
            }
        }
    }
    let tick = |v: f64| {
        let v = if v < 10.0 && v.fract() != 0.0 {
            format!("{v:.1}")
        } else {
            format!("{v:.0}")
        };
        format!("{v:>5} ")
    };
    // The row a bar of the value of the tick ends in.
    let ticks: Vec<(usize, f64)> = plot::ticks(top, high)
        .into_iter()
        .map(|v| (high + 1 - (v / top * high as f64).round() as usize, v))
        .collect();
    let mut rows: Vec<Vec<Span>> = Vec::new();
    for (y, line) in cells.into_iter().enumerate() {
        let label = match y {
            1 if peak > 0.0 => tick(top),
            y if y == high => tick(0.0),
            y => match ticks.iter().find(|(at, _)| *at == y) {
                Some((_, v)) => tick(*v),
                None => " ".repeat(GUTTER),
            },
        };
        let mut out = vec![text(label, t.dim)];
        for run in line.chunk_by(|a, b| a.1 == b.1) {
            out.push(text(run.iter().map(|c| c.0).collect::<String>(), run[0].1));
        }
        rows.push(out);
    }
    let numbers: String = (1..=n).map(|i| pad(&i.to_string(), slot)).collect();
    rows.push(vec![text(
        format!("{}{numbers}", " ".repeat(GUTTER)),
        t.dim,
    )]);
    rows.push(foot);
    draw(f, area, block, rows);
}

type Figure = (&'static str, fn(&DnsStats) -> f64);
const FIGURES: [Figure; 5] = [
    ("median", |s| s.median_ms),
    ("minimum", |s| s.min_ms),
    ("P25", |s| s.p25_ms),
    ("P75", |s| s.p75_ms),
    ("maximum", |s| s.max_ms),
];

/// The three groups share the width beside the label column.
fn stat_rows(s: &Shown, width: usize, t: &Theme) -> Vec<Vec<Span<'static>>> {
    let Some(r) = s.report() else {
        return vec![vec![text(s.state.clone(), t.dim)]];
    };
    let groups = [Some(&r.repeated), Some(&r.new_names), r.router.as_ref()];
    // `REPEATED` is the longest cell.
    let w = (width.saturating_sub(LABEL_W) / 3).max(8);
    let line = |label: &str, c: Color, cell: &dyn Fn(&DnsGroup) -> String| {
        let cells = groups.map(|g| format!("{:>w$}", g.map_or("-".into(), cell)));
        vec![text(pad(label, LABEL_W), t.dim), text(cells.concat(), c)]
    };
    let head = ["REPEATED", "NEW", "ROUTER"].map(|h| format!("{h:>w$}"));
    let mut out = vec![vec![
        text(" ".repeat(LABEL_W), t.dim),
        text(head.concat(), t.dim),
    ]];
    out.push(line("queries", t.fg, &|g| g.queries.len().to_string()));
    out.push(line("replies", t.fg, &|g| g.answers.to_string()));
    for (label, read) in FIGURES {
        out.push(line(label, t.fg, &|g| {
            g.stats
                .as_ref()
                .map_or("-".into(), |st| format!("{:.1}", read(st)))
        }));
    }
    let mut failed: Vec<DnsOutcome> = groups
        .iter()
        .flatten()
        .flat_map(|g| g.outcomes.keys().copied())
        .filter(|o| !o.is_answer())
        .collect();
    failed.sort_unstable();
    failed.dedup();
    for o in failed {
        out.push(line(o.label(), t.danger, &|g| {
            g.outcomes.get(&o).copied().unwrap_or(0).to_string()
        }));
    }
    out.push(vec![text("a denied name is a reply too", t.dim)]);
    out
}

fn attempts_panel(f: &mut Frame, area: Rect, app: &App, s: &Shown) {
    let t = &app.theme;
    let Some(r) = s.report() else {
        let state = vec![vec![text(s.state.clone(), t.dim)]];
        draw(f, area, panel("ATTEMPTS", "", t), state);
        return;
    };
    let used = r.resolvers.in_use().map_or("-", |d| d.address.as_str());
    let router = r.router_address.as_deref().unwrap_or("-");
    let mut all = vec![("warm-up", used, &r.warm_up)];
    all.extend(r.repeated.queries.iter().map(|q| ("repeated", used, q)));
    all.extend(r.new_names.queries.iter().map(|q| ("new", used, q)));
    let theirs = r.router.iter().flat_map(|g| &g.queries);
    all.extend(theirs.map(|q| ("router", router, q)));
    let height = area.height.saturating_sub(3) as usize;
    let note = format!("newest first · {} of {}", height.min(all.len()), all.len());
    let inner = area.width.saturating_sub(4) as usize;
    let server_w = width_of(used).max(width_of(router)).min(24) + 2;
    // Time, kind, result and latency keep their columns; the name is as wide as
    // the longest one, cut where the room ends, or leaves when there is none.
    let room = inner.saturating_sub(10 + server_w + 10 + 13 + 10);
    let longest = all.iter().map(|(_, _, q)| width_of(&q.name)).max();
    let name_w = if room < 12 {
        0
    } else {
        (longest.unwrap_or(0) + 2).max(6).min(room)
    };
    let line = |c: [&str; 6], colours: [Color; 6]| {
        let widths = [10, server_w, 10, name_w, 13];
        let mut out: Vec<Span> = widths
            .iter()
            .enumerate()
            .filter(|(_, w)| **w > 0)
            .map(|(i, w)| text(pad(&truncate(c[i], w - 1), *w), colours[i]))
            .collect();
        out.push(text(format!("{:>10}", c[5]), colours[5]));
        out
    };
    let head = ["TIME", "SERVER", "KIND", "NAME", "RESULT", "LATENCY"];
    let mut rows = vec![line(head, [t.dim; 6])];
    for (kind, server, q) in all.iter().rev() {
        let at = q.at_unix_ms.map_or("-".into(), |at| {
            let clock = crate::signal_history::local_clock_ms(at);
            clock.split('.').next().unwrap_or("-").to_string()
        });
        let time = q.ms.map_or("-".into(), ms);
        let result = if q.outcome.is_answer() {
            t.ok
        } else {
            t.danger
        };
        rows.push(line(
            [&at, server, kind, &q.name, q.outcome.label(), &time],
            [t.dim, t.fg, t.accent, t.fg, result, t.fg],
        ));
    }
    // The title counts them already.
    rows.truncate(height + 1);
    draw(f, area, panel("ATTEMPTS", &note, t), rows);
}

const HELP: [(&str, &str); 6] = [
    (
        "repeated",
        "one name again and again: this network and the resolver's cache",
    ),
    (
        "new names",
        "random names it cannot know: its upstream and the mobile link as well",
    ),
    ("router", "the same lookup, asked of the router itself"),
    ("traffic", "nothing is sent until you press m"),
    ("history", "the last run only, kept in memory"),
    ("speed", "a speed test and a DNS run never overlap"),
];

/// The help rows, the limits last and written from the limits the verdict
/// judges by.
fn help_rows(width: usize, t: &Theme) -> Vec<Vec<Span<'static>>> {
    use crate::network::dns::{ratio_word, slow_limit, SLOW_RATIO};
    let limits = format!(
        "{} and {} the network: provisional",
        slow_limit(),
        ratio_word(SLOW_RATIO)
    );
    HELP.iter()
        .map(|(k, v)| (*k, v.to_string()))
        .chain([("limits", limits)])
        .flat_map(|(k, v)| folded(k, vec![text(v, t.fg)], width, t))
        .collect()
}

// --------------------------------------------------------------- the layout

/// The rows each panel asks for, borders included.
#[derive(Debug, Clone, Copy)]
pub(crate) struct DnsNeeds {
    pub verdict: u16,
    pub resolvers: u16,
    pub router: u16,
    pub attempts: u16,
    pub help: u16,
    pub stats: u16,
    /// PATH with its boxes, or without a split.
    pub path: u16,
    /// Without a run the charts and the attempts are one line each.
    pub measured: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct DnsAreas {
    /// Set alone: the one panel of a very low screen.
    pub one: Option<Rect>,
    pub verdict: Option<Rect>,
    pub resolvers: Option<Rect>,
    pub router: Option<Rect>,
    pub path: Option<Rect>,
    /// REPEATED NAME, NEW NAMES and STATISTICS leave together.
    pub charts: Option<[Rect; 3]>,
    pub attempts: Option<Rect>,
    pub help: Option<Rect>,
}

/// The panels of `area`. HOW TO READ THIS leaves first, then ATTEMPTS, then
/// the charts, then RESOLVERS and PATH; the verdict and the router stay.
pub(crate) fn dns_layout(area: Rect, n: DnsNeeds) -> DnsAreas {
    let mut out = place(area, n);
    // The fit offers the rows of a dropped panel to a smaller one that left
    // before it, which would turn the order around.
    if out.charts.is_none() {
        out.attempts = None;
    }
    if out.attempts.is_none() {
        out.help = None;
    }
    out
}

fn place(area: Rect, n: DnsNeeds) -> DnsAreas {
    if area.height < ONE_PANEL_H {
        return DnsAreas {
            one: Some(area),
            ..Default::default()
        };
    }
    let chart = |min| PanelSpec {
        min,
        pref: min + 5,
        max: Some(min + 12),
        grow: 2,
        prio: 3,
        optional: true,
    };
    // Panels side by side end on one row, whatever each of them holds.
    let split = |r: Rect| {
        let [a, b, c] = wide_columns(r.width);
        let at = |x, width| Rect {
            x: r.x + x,
            width,
            ..r
        };
        [at(0, a), at(a, b), at(a + b, c)]
    };
    let attempts = PanelSpec::content(6.min(n.attempts), n.attempts, 4).optional();
    if area.width >= WIDE_W {
        let top = n.verdict.max(n.resolvers).max(n.router);
        let low = PanelSpec {
            max: Some(n.attempts.max(n.help)),
            ..attempts
        };
        let low = PanelSpec {
            pref: n.help.max(low.min),
            grow: 3,
            ..low
        };
        let rows = adapt::rows(
            area,
            &[
                PanelSpec::content(top, top, 0),
                PanelSpec::content(5, n.path, 2),
                if n.measured {
                    chart(n.stats.max(9))
                } else {
                    PanelSpec::content(3, 3, 3).optional()
                },
                low,
            ],
            0,
        );
        let mut out = DnsAreas {
            path: rows[1],
            charts: rows[2].map(split),
            ..Default::default()
        };
        if let Some([verdict, resolvers, router]) = rows[0].map(split) {
            out.verdict = Some(verdict);
            out.resolvers = Some(resolvers);
            out.router = Some(router);
        }
        if let Some(r) = rows[3] {
            // The legend needs all its rows; without them the attempts take
            // the whole width and no more rows than they fill.
            let [a, b, c] = split(r);
            if r.height >= n.help {
                out.attempts = Some(a.union(b));
                out.help = Some(c);
            } else {
                out.attempts = Some(Rect {
                    height: r.height.min(n.attempts),
                    ..r
                });
            }
        }
        return out;
    }
    let rows = adapt::rows(
        area,
        &[
            PanelSpec::content(n.verdict, n.verdict, 0),
            PanelSpec::content(4, n.resolvers, 2),
            PanelSpec::content(n.router, n.router, 0),
            PanelSpec::content(4, n.path, 1),
            if n.measured {
                chart(8 + n.stats)
            } else {
                PanelSpec::content(6, 6, 3).optional()
            },
            attempts,
            PanelSpec::content(n.help, n.help, 5).optional(),
        ],
        0,
    );
    DnsAreas {
        one: None,
        verdict: rows[0],
        resolvers: rows[1],
        router: rows[2],
        path: rows[3],
        charts: rows[4].map(|r| {
            let h = r.height - n.stats;
            let w = r.width / 2;
            [
                Rect {
                    width: w,
                    height: h,
                    ..r
                },
                Rect {
                    x: r.x + w,
                    width: r.width - w,
                    height: h,
                    ..r
                },
                Rect {
                    y: r.y + h,
                    height: n.stats,
                    ..r
                },
            ]
        }),
        attempts: rows[5],
        help: rows[6],
    }
}

/// The verdict and the presets in one panel, for a screen with no room for two.
fn one_panel(f: &mut Frame, area: Rect, app: &App, s: &Shown) {
    let t = &app.theme;
    let h = area.height.saturating_sub(2) as usize;
    let mut rows = vec![vec![headline(s, t)]];
    if h >= 5 {
        rows.push(row("resolver", resolver_value(s, t), t));
    }
    if h >= 6 {
        let value = s.report().map_or("not measured".into(), split_text);
        rows.push(row("path", vec![text(value, t.fg)], t));
    }
    let write = usize::from(h >= 3);
    let room = h.saturating_sub(rows.len() + write).max(1);
    if app.dns_setting_hidden() {
        rows.push(row("editable", vec![text(NO_SETTING, t.warn)], t));
    } else {
        rows.extend(presets(app, room));
    }
    if write > 0 {
        let label = text(app.write.label(), write_colour(app));
        rows.push(row("write", vec![label], t));
    }
    draw(f, area, panel("DNS", "", t), rows);
}

pub fn dns(f: &mut Frame, area: Rect, app: &App) {
    let t = &app.theme;
    let s = shown(app);
    // A row that wraps is measured at the width it gets.
    let wide = area.width >= WIDE_W;
    let [_, left_w, router_w] = if wide {
        wide_columns(area.width)
    } else {
        [area.width; 3]
    }
    .map(|w| w.saturating_sub(4) as usize);
    let wrap = if wide { 5 } else { 1 };
    let rows = |v: usize| v as u16 + 2;
    let mut needs = DnsNeeds {
        verdict: rows(verdict_rows(&s, app, left_w, (false, false)).len()),
        resolvers: rows(resolver_rows(&s, app, left_w).len()),
        router: rows(router_rows(app, router_w, usize::MAX, wrap).len()),
        attempts: s.report().map_or(3, |r| {
            let router = r.router.as_ref().map_or(0, |g| g.queries.len());
            4 + (r.repeated.queries.len() + r.new_names.queries.len() + router) as u16
        }),
        help: rows(help_rows(router_w, t).len()),
        stats: rows(stat_rows(&s, router_w, t).len()),
        path: match s.report() {
            Some(r) if r.verdict.beyond_ms.is_some() && area.width >= NODES_W + 4 => 7,
            Some(_) => 4,
            None => 3,
        },
        measured: s.report.is_some(),
    };
    // A panel that left puts its line in the verdict, and the row that takes
    // can push out the other one.
    let own = needs.verdict;
    let mut a = dns_layout(area, needs);
    for _ in 0..2 {
        needs.verdict = own + u16::from(a.resolvers.is_none()) + u16::from(a.path.is_none());
        a = dns_layout(area, needs);
    }
    if let Some(r) = a.one {
        one_panel(f, r, app, &s);
        return;
    }
    if let Some(r) = a.verdict {
        let moved = (a.resolvers.is_none(), a.path.is_none());
        let age = |at: u64| dur(app.net.now().saturating_sub(at) / 1000);
        let note = s
            .report
            .as_ref()
            .map(|(_, at)| format!("measured {} ago", age(*at)));
        let block = panel("VERDICT", &note.unwrap_or_default(), t);
        draw(f, r, block, verdict_rows(&s, app, left_w, moved));
    }
    if let Some(r) = a.resolvers {
        draw(
            f,
            r,
            panel("RESOLVERS", "this host", t),
            resolver_rows(&s, app, left_w),
        );
    }
    if let Some(r) = a.router {
        let lan = app
            .snap
            .as_ref()
            .and_then(|s| s.dns.as_ref()?.lan_ip.clone());
        // A redacted frame names the router hidden everywhere else.
        let lan = lan.filter(|_| !app.hide_router).unwrap_or_default();
        let height = r.height.saturating_sub(2) as usize;
        draw(
            f,
            r,
            panel("ROUTER DNS", &lan, t),
            router_rows(app, router_w, height, wrap),
        );
    }
    if let Some(r) = a.path {
        path_panel(f, r, app, &s);
    }
    if let Some([repeated, new, stats]) = a.charts {
        let r = s.report();
        let (g, n) = (r.map(|r| &r.repeated), r.map(|r| &r.new_names));
        chart_panel(f, repeated, app, &s, "REPEATED NAME · ms", g, t.ok);
        chart_panel(f, new, app, &s, "NEW NAMES · ms", n, t.accent);
        draw(
            f,
            stats,
            panel("STATISTICS · ms", "this run", t),
            stat_rows(&s, router_w, t),
        );
    }
    if let Some(r) = a.attempts {
        attempts_panel(f, r, app, &s);
    }
    if let Some(r) = a.help {
        draw(
            f,
            r,
            panel("HOW TO READ THIS", "", t),
            help_rows(router_w, t),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{Tab, View};
    use crate::network::dns::{resolvers_from, sample_report};
    use crate::theme::GraphStyle;
    use crate::ui::render_to_string;

    const NEW: [f64; 10] = [88.0, 92.0, 101.0, 90.0, 107.0, 42.0, 95.0, 89.0, 93.0, 99.0];
    const REPEATED: [f64; 10] = [5.1, 5.7, 6.6, 4.5, 7.0, 5.7, 5.6, 5.9, 5.2, 6.1];
    const ROUTER: [f64; 10] = [
        96.0, 91.0, 104.0, 88.0, 107.0, 46.0, 97.0, 99.0, 43.0, 115.0,
    ];

    /// The three texts that name a limit are written from it and read as
    /// they did when they were typed: the reading label, the reason of a
    /// fine judgement above the slow limit, and this page's limits row.
    #[test]
    fn the_limit_texts_read_as_before() {
        use crate::network::dns::{judge_dns, ratio_word, DnsReading};
        assert_eq!(
            DnsReading::FewOutside.label(),
            "fewer than 5 outside replies"
        );
        let outside = DnsReading::Outside {
            address: "9.9.9.9".into(),
            median_ms: 100.0,
            replies: 6,
            newest_unix_ms: 0,
        };
        let r = sample_report(&[5.0; 10], &[200.0; 10], None);
        assert_eq!(
            judge_dns(&r, outside).reason.as_deref(),
            Some("DNS is above 150 ms but not above twice the network")
        );
        let theme = Theme::get("terminal");
        let rows: Vec<String> = help_rows(200, &theme)
            .iter()
            .map(|r| r.iter().map(|s| s.content.as_ref()).collect())
            .collect();
        assert!(
            rows.iter()
                .any(|r| r.contains("150 ms and twice the network: provisional")),
            "{rows:#?}"
        );
        assert_eq!(ratio_word(2.0), "twice");
        assert_ne!(ratio_word(3.0), ratio_word(2.0));
    }

    const OUTSIDE: &str = "1.1.1.2";

    fn app(ascii: bool, editable: Option<bool>) -> App {
        let snap: crate::model::Snapshot =
            serde_json::from_str(include_str!("../../fixtures/sample-snapshot.json")).unwrap();
        let style = if ascii {
            GraphStyle::Ascii
        } else {
            GraphStyle::Braille
        };
        let mut app = App::new(Theme::get("terminal"), style, View::Full, 100, 2000);
        app.on_snapshot(snap, 400);
        app.tab = Tab::Dns;
        let dns = app.snap.as_mut().and_then(|s| s.dns.as_mut());
        dns.expect("the fixture carries dns").editable = editable;
        app
    }

    /// The servers of a host behind systemd-resolved, on documentation
    /// addresses.
    fn servers() -> ResolverList {
        let root = std::env::temp_dir().join(format!(
            "routwatch-view-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        for (file, body) in [
            ("etc/resolv.conf", "nameserver 127.0.0.53\n"),
            (
                "run/systemd/resolve/resolv.conf",
                "nameserver 192.0.2.53\nnameserver 2001:db8::53\n",
            ),
        ] {
            let path = root.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, body).unwrap();
        }
        let mut list = resolvers_from(&root, None);
        // The scratch root has no route table.
        list.problems.clear();
        let _ = std::fs::remove_dir_all(&root);
        list
    }

    fn measured(app: &mut App, repeated: &[f64], new: &[f64], router: Option<&[f64]>) {
        let mut r = sample_report(repeated, new, router);
        r.resolvers = servers();
        app.dns.list = Some(r.resolvers.clone());
        app.dns.report = Some((r, app.net.now()));
    }

    /// Six replies of an outside target around the end of the run.
    fn outside(app: &mut App, ms: f64) {
        use crate::network::{self as n, MeasurePhase, MeasureSource, ProbeKind, ProbeOutcome};
        let at = app.net.now();
        for seq in 1..=6 {
            app.net.ingest(n::NetworkSample {
                run: n::ProbeRunId(1),
                seq,
                target: n::ProbeTarget {
                    kind: n::TargetKind::User,
                    host: OUTSIDE.into(),
                    port: None,
                },
                addr: Some(OUTSIDE.into()),
                family: n::AddrFamily::V4,
                kind: ProbeKind::Icmp,
                source: MeasureSource::Tui,
                phase: MeasurePhase::Standalone,
                at_unix_ms: at + u64::from(seq),
                mono_ms: u64::from(seq),
                rtt_ms: Some(ms),
                outcome: ProbeOutcome::Success,
                detail: String::new(),
            });
        }
    }

    const STATES: [&str; 5] = ["none", "done", "judged", "silent", "timeouts"];

    fn in_state(state: &str, ascii: bool, editable: Option<bool>) -> App {
        let mut a = app(ascii, editable);
        match state {
            "none" => a.dns.list = Some(servers()),
            "silent" => measured(&mut a, &[], &[], None),
            "timeouts" => measured(&mut a, &REPEATED, &NEW[..6], Some(&ROUTER)),
            _ => measured(&mut a, &REPEATED, &NEW, Some(&ROUTER)),
        }
        if state == "judged" {
            outside(&mut a, 42.0);
        }
        a
    }

    const SIZES: [(u16, u16); 7] = [
        (24, 6),
        (40, 10),
        (80, 24),
        (100, 28),
        (120, 34),
        (200, 50),
        (212, 68),
    ];

    #[test]
    fn every_state_keeps_the_verdict_and_the_presets_at_every_size() {
        for (w, h) in SIZES {
            for ascii in [false, true] {
                for state in STATES {
                    let mut a = in_state(state, ascii, None);
                    let at = format!("{w}x{h} {state} ascii={ascii}");
                    let said = match state {
                        "none" => "not measured",
                        "silent" => "resolver did not",
                        "judged" => "DNS and network",
                        _ => "DNS measured",
                    };
                    for (i, (name, _)) in DNS_PRESETS.iter().enumerate() {
                        a.dns_preset = i;
                        let frame = render_to_string(&a, w, h);
                        let name = name.split(" (").next().unwrap();
                        let picked = frame.lines().find(|l| l.contains('▶')).unwrap_or("");
                        assert!(picked.contains(name), "{at} {name}\n{frame}");
                        assert!(frame.contains(said), "{at}\n{frame}");
                        assert!(frame.lines().all(|l| width_of(l) == w as usize), "{at}");
                    }
                }
            }
        }
        // The floor of an ordinary terminal holds everything decision needs.
        let frame = render_to_string(&in_state("judged", false, None), 80, 24);
        for want in [
            "192.0.2.53 · public · in use",
            "5.7 ms to it",
            "SINR",
            "write",
            "HIGH",
        ] {
            assert!(frame.contains(want), "{want}\n{frame}");
        }
        for (name, _) in DNS_PRESETS {
            assert!(
                frame.contains(name.split(" (").next().unwrap()),
                "{name}\n{frame}"
            );
        }
    }

    /// The narrowest verdict and resolver panels wrap what they say: a cut
    /// verdict could read as another one.
    #[test]
    fn no_verdict_is_cut_beside_other_panels() {
        let mut a = in_state("judged", false, None);
        a.dns.list.as_mut().unwrap().problems = vec!["/etc/resolv.conf was not readable".into()];
        for v in [
            DnsVerdict::NoAnswer,
            DnsVerdict::ErrorsOnly,
            DnsVerdict::NotEnough,
            DnsVerdict::NameMissing,
            DnsVerdict::FiguresOnly,
            DnsVerdict::BothFine,
            DnsVerdict::DnsSlow,
            DnsVerdict::NetworkSlow,
            DnsVerdict::BothSlow,
        ] {
            let mut s = shown(&a);
            s.report.as_mut().unwrap().0.verdict.verdict = v;
            for width in [29, 60] {
                let rows = verdict_rows(&s, &a, width, (true, true));
                let rows = rows.into_iter().chain(resolver_rows(&s, &a, width));
                for r in rows {
                    let line: String = r.iter().map(|p| p.content.as_ref()).collect();
                    assert!(width_of(&line) <= width, "{v:?} {width}: {line}");
                }
            }
        }
    }

    /// The left edge, the right edge, the first and the last row of the panel
    /// with this title.
    fn panel_at(frame: &str, title: &str) -> [usize; 4] {
        let rows: Vec<Vec<char>> = frame.lines().map(|l| l.chars().collect()).collect();
        let head: Vec<char> = format!("┌ {title} ").chars().collect();
        let find = |r: &Vec<char>| r.windows(head.len()).position(|w| w == head);
        let top = rows.iter().position(|r| find(r).is_some());
        let top = top.unwrap_or_else(|| panic!("no {title}\n{frame}"));
        let left = find(&rows[top]).unwrap();
        let right = left + rows[top][left..].iter().position(|c| *c == '┐').unwrap();
        let bottom = top + rows[top..].iter().position(|r| r[left] == '└').unwrap();
        [left, right, top, bottom]
    }

    #[test]
    fn the_wide_rows_share_their_edges() {
        for (w, h) in [(120, 60), (129, 60), (200, 50), (212, 68)] {
            for state in STATES {
                for editable in [None, Some(false)] {
                    let frame = render_to_string(&in_state(state, false, editable), w, h);
                    let at = |title| panel_at(&frame, title);
                    let [verdict, resolvers, router] =
                        ["VERDICT", "RESOLVERS", "ROUTER DNS"].map(at);
                    let said = format!("{w}x{h} {state}\n{frame}");
                    for row in [
                        [verdict, resolvers, router],
                        ["REPEATED NAME · ms", "NEW NAMES · ms", "STATISTICS · ms"].map(at),
                    ] {
                        for (a, b) in row.iter().zip([verdict, resolvers, router]) {
                            assert_eq!(a[..2], b[..2], "{said}");
                            assert_eq!(a[2..], row[0][2..], "{said}");
                        }
                    }
                    let [attempts, help] = ["ATTEMPTS", "HOW TO READ THIS"].map(at);
                    assert_eq!(attempts[..2], [verdict[0], resolvers[1]], "{said}");
                    assert_eq!(help[..2], router[..2], "{said}");
                    assert_eq!(attempts[2..], help[2..], "{said}");
                }
            }
        }
    }

    #[test]
    fn a_missing_reading_names_the_keys_that_take_one() {
        let hint = "take one outside the LAN: tab 4, → Latency, u host, Enter twice";
        for (reading, want) in [
            (DnsReading::None, Some(hint)),
            (DnsReading::LocalOnly, Some(hint)),
            (
                DnsReading::FewOutside,
                Some("Enter on Latency (tab 4) takes more"),
            ),
        ] {
            assert_eq!(reading_hint(&reading), want);
        }
        let frame = render_to_string(&in_state("done", false, None), 212, 68);
        assert!(frame.contains(hint));
        let frame = render_to_string(&in_state("judged", false, None), 200, 50);
        assert!(!frame.contains("take one"), "{frame}");
        // The hint costs a common terminal no panel.
        let frame = render_to_string(&in_state("done", false, None), 100, 28);
        assert!(frame.contains(&format!("no network reading · {hint}")));
        assert!(frame.contains("┌ RESOLVERS "), "{frame}");
    }

    /// RESULT stands beside the longest name, and the figures use the panel.
    #[test]
    fn the_tables_keep_their_columns_near_and_spread() {
        let frame = render_to_string(&in_state("done", false, None), 212, 68);
        let row = |a: &str, b: &str| {
            let line = frame.lines().find(|l| l.contains(a) && l.contains(b));
            line.unwrap_or_else(|| panic!("{a} {b}\n{frame}"))
                .to_string()
        };
        assert!(row("nxdomain", "fedcba").contains("fedcba9876543210.example.com  nxdomain"));
        let [_, right, ..] = panel_at(&frame, "STATISTICS · ms");
        let head: Vec<char> = row("REPEATED", "ROUTER").chars().collect();
        assert_eq!(
            head[right - 8..right - 2].iter().collect::<String>(),
            "ROUTER"
        );
    }

    #[test]
    fn a_folded_preset_list_leaves_the_status_line() {
        for (editable, shown) in [(Some(false), false), (Some(true), true), (None, true)] {
            let frame = render_to_string(&in_state("done", false, editable), 212, 68);
            let status = frame.lines().last().unwrap();
            for key in ["j/k choose", "Enter apply"] {
                assert_eq!(status.contains(key), shown, "{editable:?} {status}");
            }
            assert!(status.contains("n test name"));
            // A hidden setting takes the edit keys off the line with the list.
            assert_eq!(status.contains("d type"), shown, "{editable:?} {status}");
        }
    }

    /// The resolver panel can lose the row that warns of a second server.
    #[test]
    fn a_panel_counts_the_rows_it_hides() {
        let mut a = in_state("judged", false, Some(false));
        let frame = render_to_string(&a, 80, 24);
        assert!(!frame.contains("may bypass the first"), "{frame}");
        assert!(frame.contains(" 3 more ┘"), "{frame}");
        let frame = render_to_string(&a, 212, 68);
        assert!(!frame.contains(" more ┘"), "{frame}");
        a.dns.report = None;
        assert!(!render_to_string(&a, 120, 34).contains(" more ┘"));
    }

    #[test]
    fn a_hidden_setting_folds_the_presets() {
        for (w, h) in SIZES {
            let frame = render_to_string(&in_state("done", false, Some(false)), w, h);
            assert!(
                !frame.contains("Cloudflare") && !frame.contains('▶'),
                "{frame}"
            );
            assert!(frame.contains("no: this"), "{w}x{h}\n{frame}");
        }
    }

    #[test]
    fn nothing_measured_is_said_and_never_drawn() {
        let frame = render_to_string(&in_state("none", false, None), 200, 50);
        assert_eq!(
            frame.matches("not measured · press m").count(),
            6,
            "{frame}"
        );
        assert!(!frame.contains('█'), "{frame}");
        let mut a = in_state("none", false, None);
        a.dns.stopped = true;
        assert!(render_to_string(&a, 200, 50).contains("stopped · press m"));
        // Before the first sample nothing is known about the firmware.
        for (snap, said) in [
            (Some(Default::default()), "unavailable on this firmware"),
            (None, "waiting for the first sample"),
        ] {
            a.snap = snap;
            let frame = render_to_string(&a, 200, 50);
            assert!(frame.contains(said), "{said}\n{frame}");
        }
        // A preview and a replay read no file of this host.
        for replay in [None, Some(1)] {
            let mut a = app(false, None);
            (a.net.preview, a.net.replay) = (replay.is_none(), replay);
            let frame = render_to_string(&a, 200, 50);
            assert!(a.dns.list.is_none());
            let place = if replay.is_none() {
                "preview"
            } else {
                "replay"
            };
            for said in ["not read", "not measured"] {
                assert!(frame.contains(&format!("{said} in a {place}")), "{frame}");
            }
            assert!(!frame.contains("· press m"), "{frame}");
        }
    }

    #[test]
    fn a_running_measurement_counts_its_seconds() {
        let root = std::env::temp_dir().join(format!("routwatch-run-{}", std::process::id()));
        std::fs::create_dir_all(root.join("etc")).unwrap();
        std::fs::write(root.join("etc/resolv.conf"), "nameserver 127.0.0.1\n").unwrap();
        let mute = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        for state in ["none", "done"] {
            let mut a = in_state(state, false, None);
            a.dns.root = root.clone();
            a.dns.port = mute.local_addr().unwrap().port();
            a.dns.gate = crate::network::probe::ProbeSupervisor::new(1);
            a.dns.start().unwrap();
            let frame = render_to_string(&a, 200, 50);
            a.dns.stop();
            assert!(frame.contains("measuring · 0 s · x stops"), "{frame}");
            assert_eq!(frame.contains("those of the run before"), state == "done");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_failed_query_is_named_and_never_a_zero() {
        let frame = render_to_string(&in_state("timeouts", false, None), 200, 50);
        assert!(frame.contains("6 of 10 replied · 4 timeout"), "{frame}");
        assert!(frame.contains("time  time  time  time") || frame.contains("time time time time"));
        let row = |label: &str| {
            let line = frame.lines().find(|l| l.contains(label)).unwrap();
            line.split_whitespace()
                .filter_map(|w| w.parse().ok())
                .collect::<Vec<f64>>()
        };
        assert_eq!(row("│ timeout ")[..3], [0.0, 4.0, 0.0]);
        assert!(!frame.contains(" 0.0"), "{frame}");
        // Where the foot is narrow, the failures stay and the median leaves.
        let frame = render_to_string(&in_state("timeouts", false, None), 120, 34);
        assert!(frame.contains("│ 6 of 10 replied · 4 timeout "), "{frame}");
        // At a width that cannot hold the word, a mark stands for it.
        let frame = render_to_string(&in_state("silent", false, None), 120, 40);
        assert!(frame.contains("x x x x x x x x x x"), "{frame}");
        assert!(frame.contains("0 of 10 replied · 10 timeout"), "{frame}");
    }

    #[test]
    fn a_redacted_frame_names_no_server_and_no_name() {
        for state in STATES {
            for (w, h) in SIZES {
                let mut a = in_state(state, false, None);
                let words = ["192.0.2.", "2001:db8", "example", OUTSIDE];
                let full = render_to_string(&a, 212, 68);
                let n = if state == "judged" { 4 } else { 3 };
                assert!(
                    words[..n].iter().all(|w| full.contains(w)),
                    "{state}\n{full}"
                );
                a.hide_router = true;
                let frame = render_to_string(&a, w, h);
                for word in words {
                    assert!(!frame.contains(word), "{state} {w}x{h} {word}\n{frame}");
                }
            }
        }
    }

    #[test]
    fn the_ascii_style_has_its_own_bars() {
        for (ascii, blocks) in [(true, false), (false, true)] {
            let frame = render_to_string(&in_state("done", ascii, None), 200, 50);
            assert_eq!(
                frame.contains(|c| ('▁'..='█').contains(&c)),
                blocks,
                "{frame}"
            );
            assert_eq!(frame.contains("%%%%"), ascii);
            assert_eq!(
                frame.contains("==="),
                ascii,
                "the two parts of the share differ"
            );
        }
    }

    #[test]
    fn the_panels_leave_in_their_order() {
        let needs = DnsNeeds {
            verdict: 6,
            resolvers: 7,
            router: 11,
            attempts: 34,
            help: 11,
            stats: 11,
            path: 7,
            measured: true,
        };
        for width in [80, 119, 120, 212] {
            let mut gone = [false; 4];
            for height in (ONE_PANEL_H..=100).rev() {
                let a = dns_layout(Rect::new(0, 2, width, height), needs);
                if height >= 19 {
                    // Beside the router the verdict is as high as it.
                    let verdict = if width >= WIDE_W { 11 } else { 6 };
                    let own = a.verdict.is_some_and(|r| r.height == verdict);
                    assert!(own, "{width}x{height}");
                    assert!(a.router.is_some_and(|r| r.height == 11), "{width}x{height}");
                }
                let now = [
                    a.help.is_none(),
                    a.attempts.is_none(),
                    a.charts.is_none(),
                    a.path.is_none(),
                ];
                assert!(now.is_sorted_by(|a, b| a >= b), "{width}x{height}: {now:?}");
                for (was, is) in gone.iter_mut().zip(now) {
                    assert!(!*was || is, "{width}x{height}: a panel came back");
                    *was = is;
                }
            }
            assert!(gone[..3].iter().all(|g| *g), "{width}: {gone:?}");
        }
    }
}
