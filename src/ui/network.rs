//! Network pages share selection, timing and raw statistics across renderers.
mod correlation;
mod diagnostics;
mod latency;
mod overview;
mod speed;
use super::chart::UnifiedChart;
use super::plot::{self, Glyphs, Plot, Role};
use crate::{
    app::App,
    network::{
        radio::ChartSeries,
        view::{NetworkPage, NetworkView, PAGES},
        ProbeKind, ProbeOutcome,
    },
};
pub use correlation::LANES;
use ratatui::{
    layout::Rect,
    style::Color,
    text::{Line, Span},
    widgets::Paragraph,
    Frame,
};
#[cfg(test)]
pub(crate) use speed::speed_fixture;

pub(super) fn row(f: &mut Frame, r: Rect, n: u16, text: impl Into<String>, c: Color) {
    if n < r.height {
        f.render_widget(
            Paragraph::new(Span::styled(text.into(), c)),
            Rect::new(r.x, r.y + n, r.width, 1),
        )
    }
}
/// `s` cut to `w` columns with an ellipsis (`...` on an ASCII terminal), so
/// a cut line says it was cut.
pub(super) fn fit(a: &App, s: &str, w: usize) -> String {
    if s.chars().count() <= w {
        return s.to_string();
    }
    let mark = if glyphs_of(a) == Glyphs::Ascii {
        "..."
    } else {
        "…"
    };
    let keep = w.saturating_sub(mark.chars().count());
    let mut out: String = s.chars().take(keep).collect();
    out.push_str(mark);
    out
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
        row(
            f,
            r,
            0,
            match (n.page_kind(), &app.ping) {
                (Some(NetworkPage::Overview), _) => "Overview · c Classic".to_string(),
                // Only a result, and only whole.
                (Some(NetworkPage::Speed), Some(p)) => {
                    let line = if p.ok {
                        format!(
                            "Speed & Quality · ping {} {}/{} · {}%",
                            p.host, p.received, p.sent, p.loss_pct
                        )
                    } else {
                        format!("Speed & Quality · ping {} failed", p.host)
                    };
                    if line.chars().count() < usize::from(r.width) {
                        line
                    } else {
                        "Speed & Quality".to_string()
                    }
                }
                (p, _) => p.map_or("Network", |p| p.title()).to_string(),
            },
            t.accent,
        );
        return;
    }
    match n.page_kind() {
        Some(NetworkPage::Overview) => overview::overview(f, r, app),
        Some(NetworkPage::Latency) => latency::latency(f, r, app),
        Some(NetworkPage::Speed) => speed::speed(f, r, app),
        Some(NetworkPage::Topology) => topology(f, r, app),
        Some(NetworkPage::Correlation) => correlation::correlation(f, r, app),
        Some(NetworkPage::Diagnostics) => diagnostics::diagnostics(f, r, app),
        None => super::tabs::network_tab(f, r, app),
    }
}
/// Every throughput figure of the Network pages, in Mbps. A finite positive
/// rate never prints as a bare zero: below the shown precision it reads
/// `<0.01`, two decimals hold it below 0.1 and one below 100. `-` is a figure
/// nobody measured, `?` one that cannot be a rate.
pub(crate) fn mbps_label(v: Option<f64>) -> String {
    match v {
        None => "-".into(),
        Some(v) if !v.is_finite() || v < 0.0 => "?".into(),
        Some(0.0) => "0".into(),
        Some(v) if v < 0.01 => "<0.01".into(),
        Some(v) if v < 0.095 => format!("{v:.2}"),
        Some(v) if v < 99.95 => format!("{v:.1}"),
        Some(v) => format!("{v:.0}"),
    }
}
/// Two decimals; a positive value too small for them prints `<0.01`, never a
/// zero it did not measure.
pub(super) fn value(x: Option<f64>) -> String {
    match x {
        None => "-".into(),
        Some(v) if v > 0.0 && v < 0.005 => "<0.01".into(),
        Some(v) => format!("{v:.2}"),
    }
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
        format!(
            " Down {}   Up {} Mbps",
            mbps_label(Some(e.download_bps / 1e6)),
            upload(e)
        ),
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
/// The selected stream in the minute before and the minute after `at`,
/// leaving out the sample at `at` itself: median reply, loss and replies.
/// Fewer than 3 replies on a side is called insufficient.
pub(super) fn around(n: &NetworkView, at: u64) -> (String, String) {
    const AROUND_MS: u64 = 60_000;
    let side = |lo: u64, hi: u64| {
        let s = n.stats_in(lo, hi, Some(at));
        if s.replies < 3 {
            return format!("insufficient ({} replies)", s.replies);
        }
        // Loss is an ICMP figure: a TCP stream has refusals and timeouts,
        // which the engine never folds into a percentage.
        match s.loss_pct {
            Some(loss) => format!(
                "P50 {} ms  loss {loss:.0}%  {} replies",
                value(s.p50_ms),
                s.replies
            ),
            None => format!("P50 {} ms  {} replies", value(s.p50_ms), s.replies),
        }
    };
    (
        side(at.saturating_sub(AROUND_MS), at.saturating_sub(1)),
        side(at + 1, at + AROUND_MS),
    )
}
/// What one RTT chart draws: the stream's segments, its samples for the
/// marks row (`None` draws no marks row), the scale top and the cursor.
pub(super) struct RttInput<'a> {
    pub segs: &'a [Vec<(u64, f64)>],
    pub samples: Option<&'a [crate::network::NetworkSample]>,
    /// The adaptive range: floor, top and guide step ([`plot::rtt_range`]).
    pub lo: f64,
    pub top: f64,
    pub step: f64,
    pub cursor: Option<u64>,
    /// The page's main chart: on a Kitty terminal the line is an image
    /// drawn on the same range, and the text keeps the guides and cursor.
    pub pixel: bool,
}

impl<'a> RttInput<'a> {
    /// The selected stream on the page scale (robust or full range).
    pub fn selected(n: &'a NetworkView, segs: &'a [Vec<(u64, f64)>]) -> Self {
        let (lo, top, step) = latency_range(n);
        RttInput {
            segs,
            samples: Some(n.visible()),
            lo,
            top,
            step,
            cursor: n.selected().map(|s| s.at_unix_ms),
            pixel: false,
        }
    }
}

/// One stream's RTT in `inner`: a six-column gutter with the guide values,
/// the line on its scale with the G2 grid, a marks row for replies that never
/// came (`!`), refusals (`r`) and local errors (`x`), and the clock row. A
/// missing reply is a mark under the line, never a zero.
pub(super) fn rtt_chart(f: &mut Frame, inner: Rect, a: &App, input: &RttInput) {
    let n = &a.net;
    let t = &a.theme;
    if inner.height < 3 || inner.width < 20 {
        return;
    }
    let gutter = 6u16;
    let pw = inner.width - gutter;
    let marks = input.samples.is_some() && inner.height >= 5;
    let ph = inner.height - 1 - u16::from(marks);
    let (lo, hi) = n.bounds();
    let top = input.top.max(input.lo + f64::MIN_POSITIVE);
    let times = plot::time_guides(lo, hi, pw.into(), 20);
    let spec = Plot {
        w: pw.into(),
        h: ph.into(),
        lo: input.lo,
        hi: top,
        t0: lo,
        t1: hi,
        cursor: input.cursor,
        ticks: plot::range_ticks(input.lo, top, input.step, ph.into()),
        times: times.clone(),
        glyphs: glyphs_of(a),
    };
    let area = Rect::new(inner.x + gutter, inner.y, pw, ph);
    if input.segs.is_empty() {
        row(f, area, ph / 2, absent(n), t.dim);
    } else {
        // The Kitty layer reads `n.plot` and draws the line from
        // `latency_range`, the range this spec was built from.
        let cv = if input.pixel && n.pixels.get().is_some() {
            n.plot.set(Some(area));
            plot::under_image(&spec, true)
        } else {
            plot::line(&spec, input.segs)
        };
        cv.paint(f.buffer_mut(), area, |role| palette(t, role, t.value));
        let gut = Rect::new(inner.x, inner.y, gutter, ph);
        let label = |v: f64| format!("{:>5}", trimmed(v));
        row(f, gut, 0, label(top), t.dim);
        for &v in &spec.ticks {
            let y = spec.row(v) as u16;
            if y > 0 && y + 1 < ph {
                row(f, gut, y, label(v), t.dim);
            }
        }
        if ph >= 2 {
            row(f, gut, ph - 1, label(input.lo), t.dim);
        }
    }
    if let (true, Some(samples)) = (marks, input.samples) {
        let y = inner.y + ph;
        let mut put = |at: u64, s: &str, c| {
            if !(lo..=hi).contains(&at) {
                return;
            }
            let x = area.x + spec.column(at) as u16;
            if x < area.right() {
                f.buffer_mut()[(x, y)].set_symbol(s).set_fg(c);
            }
        };
        for s in samples {
            match s.outcome {
                ProbeOutcome::Success => {}
                ProbeOutcome::NoReply | ProbeOutcome::Timeout => put(s.at_unix_ms, "!", t.danger),
                ProbeOutcome::ConnectionRefused => put(s.at_unix_ms, "r", t.warn),
                _ => put(s.at_unix_ms, "x", t.warn),
            }
        }
    }
    let axis = Plot {
        w: pw.into(),
        t0: lo,
        t1: hi,
        times,
        ..Default::default()
    };
    row(
        f,
        inner,
        inner.height - 1,
        format!(
            "ms    {}",
            plot::clock_axis(&axis, |ms| crate::signal_history::local_clock_ms(ms)
                .chars()
                .take(8)
                .collect())
        ),
        t.dim,
    );
}
pub(super) fn axis(n: &NetworkView, at: u64, width: u16) -> u16 {
    let (a, b) = n.bounds();
    let span = b.saturating_sub(a).max(1);
    UnifiedChart::project(at.saturating_sub(a), span, width.into()) as u16
}
/// The selected stream's adaptive RTT range, `(lo, hi, step)`, robust or
/// full (`f`) as the page asks.
pub(super) fn latency_range(n: &NetworkView) -> (f64, f64, f64) {
    let (lo, hi, step, peak) = n.range_memo(|| {
        let rtts: Vec<f64> = n.visible().iter().filter_map(|s| s.rtt_ms).collect();
        let (lo, hi, step) = plot::rtt_range(&rtts, n.full_range);
        (lo, hi, step, rtts.iter().copied().fold(0.0, f64::max))
    });
    // The top holds through a short dip so the line does not jump scale on
    // every quiet second; the floor follows the data.
    (lo, n.scale_state(hi, peak), step)
}
/// The glyph set of the Network plots: ASCII when the graph style is ASCII,
/// else the configured Unicode set.
pub(super) fn glyphs_of(app: &App) -> Glyphs {
    if app.graph.is_ascii() {
        Glyphs::Ascii
    } else {
        app.net.glyphs
    }
}
/// Colours of a plot cell; `ink` is the series colour.
pub(super) fn palette(t: &crate::theme::Theme, role: Role, ink: Color) -> Color {
    match role {
        Role::Line | Role::Top => ink,
        Role::Grid => Color::DarkGray,
        Role::Cursor => t.accent,
        Role::Peak | Role::Zero | Role::Body => t.dim,
        Role::Over => t.warn,
    }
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
/// `#N` for a probe run, `speed #N` for a speed-test run.
pub(super) fn run_label(s: &crate::network::NetworkSample) -> String {
    match s.run.0.checked_sub(crate::network::SPEED_RUN_BASE) {
        Some(n) => format!("speed #{n}"),
        None => format!("#{}", s.run.0),
    }
}
fn selected(n: &NetworkView) -> String {
    n.selected()
        .map(|s| {
            format!(
                " {}:{}  {}  {}  {}  {}",
                run_label(s),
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
fn topology(f: &mut Frame, r: Rect, a: &App) {
    super::topology::draw(f, r, a)
}
fn route(n: &NetworkView) -> String {
    match n.gateway {
        Some(ip) => format!("{}  gateway {ip}", n.interface),
        None => format!("interface / gateway: {}", absent(n)),
    }
}
/// The newest probe outcome per address family. A loopback probe never
/// leaves this host, so it says nothing about reachability on that family.
fn reach(n: &NetworkView) -> String {
    let last = |v6: bool| {
        n.latest()
            .filter(|s| {
                s.addr
                    .as_deref()
                    .unwrap_or(&s.target.host)
                    .parse::<std::net::IpAddr>()
                    .is_ok_and(|ip| ip.is_ipv6() == v6 && !ip.is_loopback())
            })
            .max_by_key(|s| s.at_unix_ms)
            .map_or("-", |s| s.outcome.label())
    };
    format!("IPv4 {}  IPv6 {}", last(false), last(true))
}
/// The saved upload rate, `-` when the run never measured one: a download
/// only run, no upload bytes, or a partial run that stopped before the
/// upload produced a rate.
pub(crate) fn upload(e: &crate::history::Entry) -> String {
    let partial = e.status == crate::history::Status::Partial;
    if e.cfg_download_only || (e.upload_bps == 0. && (e.bytes_up == 0 || partial)) {
        "-".into()
    } else {
        mbps_label(Some(e.upload_bps / 1e6))
    }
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
#[cfg(test)]
mod tests {
    use super::*;
    fn spike_app() -> App {
        let mut app = App::new(
            crate::theme::by_name("dark"),
            crate::theme::GraphStyle::Braille,
            crate::app::View::Full,
            100,
            2000,
        );
        app.net.target("192.0.2.10").unwrap();
        let target = app.net.key().unwrap().target.clone();
        for i in 1..=60u32 {
            let rtt = if i == 30 {
                125.5
            } else {
                22.0 + f64::from(i % 15)
            };
            app.net.ingest(crate::network::NetworkSample::new(
                crate::network::ProbeRunId(1),
                i,
                target.clone(),
                None,
                ProbeKind::Icmp,
                crate::network::MeasureSource::Replay,
                crate::network::MeasurePhase::Standalone,
                1_000_000 + 1000 * u64::from(i),
                0,
                ProbeOutcome::Success,
                Some(rtt),
            ));
        }
        app.net.replay = Some(1_060_000);
        app
    }

    fn latency_text(app: &App) -> String {
        let mut t = ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 30)).unwrap();
        let frame = t.draw(|f| latency::latency(f, f.area(), app)).unwrap();
        (0..30)
            .map(|y| {
                (0..100)
                    .map(|x| frame.buffer[(x, y)].symbol().to_string())
                    .collect::<String>()
                    + "\n"
            })
            .collect()
    }

    #[test]
    fn latency_marks_a_spike_above_the_robust_range() {
        let mut app = spike_app();
        let top = latency_range(&app.net).1;
        assert!(top < 125.5, "robust top {top}");
        let text = latency_text(&app);
        assert!(text.contains('^'), "{text}");
        assert!(
            text.contains("125.5 ms above scale (f full range)"),
            "{text}"
        );
        assert!(text.contains(&format!("{:>5}", trimmed(top))), "{text}");
        // The spike stays readable: pinned on it, the legend row names it.
        while app.net.selected().map(|s| s.seq) != Some(30) {
            app.net.step(-1);
        }
        assert!(latency_text(&app).contains("125.50"));
        app.net.live();
        app.net.full_range = true;
        app.net.revision += 1;
        let top = latency_range(&app.net).1;
        assert!(top >= 125.5, "full top {top}");
        let text = latency_text(&app);
        assert!(!text.contains('^'), "{text}");
        assert!(text.contains("full range (f robust)"), "{text}");
    }
    fn header_row(app: &App) -> String {
        let mut t = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24)).unwrap();
        let frame = t.draw(|f| latency::latency(f, f.area(), app)).unwrap();
        (0..80)
            .map(|x| frame.buffer[(x, 0)].symbol().to_string())
            .collect()
    }

    #[test]
    fn header_is_not_live_in_replay_or_after_a_run() {
        use std::time::{Duration, Instant};
        let new_app = || {
            App::new(
                crate::theme::by_name("dark"),
                crate::theme::GraphStyle::Braille,
                crate::app::View::Full,
                100,
                2000,
            )
        };
        let mut app = new_app();
        app.net.target("test.local").unwrap();
        app.net.replay_frame(10_000, None);
        let head = header_row(&app);
        assert!(head.contains(" REPLAY "), "{head}");
        assert!(!head.contains("LIVE"), "{head}");

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let mut app = new_app();
        app.net.target("127.0.0.1").unwrap();
        app.net.cycle(true);
        app.net.set_port(listener.local_addr().unwrap().port());
        app.net.start();
        assert!(header_row(&app).contains(" LIVE "));
        app.net.cancel();
        let t = Instant::now();
        while app.net.jobs() > 0 && t.elapsed() < Duration::from_secs(6) {
            app.net.drain();
            std::thread::sleep(Duration::from_millis(5));
        }
        let head = header_row(&app);
        assert!(head.contains(" CANCELLED "), "{head}");
        assert!(!head.contains("LIVE"), "{head}");
    }

    #[test]
    fn small_values_are_not_rounded_to_zero() {
        assert_eq!(value(Some(0.004)), "<0.01");
        assert_eq!(value(Some(0.0)), "0.00");
        assert_eq!(value(Some(0.005)), "0.01");
        assert_eq!(value(None), "-");
    }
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
        // The marks row sits right above the clock row, and the clock row
        // starts with the window's first instant.
        for h in [12, 16, 24] {
            let mut t = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, h)).unwrap();
            let frame = t.draw(|f| latency::latency(f, f.area(), &app)).unwrap();
            let line =
                |y: u16| -> String { (0..80).map(|x| frame.buffer[(x, y)].symbol()).collect() };
            let first: String = crate::signal_history::local_clock_ms(app.net.bounds().0)
                .chars()
                .take(8)
                .collect();
            let y = (0..h)
                .find(|&y| line(y).contains(&format!("ms    {first}")))
                .unwrap_or_else(|| panic!("no clock row at {h}"));
            assert!(line(y - 1).contains('!'), "{h}: {}", line(y - 1));
        }
    }
    #[test]
    fn net_chart_draws_a_regressing_series_without_wrapping() {
        let n = NetworkView::default();
        let (lo, hi) = n.bounds();
        let seg = vec![vec![(hi, 4.0), (lo + 1000, 2.0), (hi - 1000, 3.0)]];
        let spec = Plot {
            w: 40,
            h: 8,
            lo: 0.,
            hi: 5.,
            t0: lo,
            t1: hi,
            ..Default::default()
        };
        let cv = plot::line(&spec, &seg);
        assert_eq!(cv.w, 40);
    }

    /// An event at `AT`, ten replies of 1..10 ms before it, a 200 ms spike at the instant, then one timeout,
    /// one local error and nine replies after.
    use crate::network::{stats::LatencyStats, NetworkSample};
    const AT: u64 = 1_800_000_000_000;
    fn rw012(kind: ProbeKind) -> (App, Vec<NetworkSample>, Vec<NetworkSample>) {
        let mut app = App::new(
            crate::theme::by_name("dark"),
            crate::theme::GraphStyle::Braille,
            crate::app::View::Full,
            100,
            2000,
        );
        let snap: crate::model::Snapshot =
            serde_json::from_str(include_str!("../../fixtures/sample-snapshot.json")).unwrap();
        app.on_snapshot(snap, 432);
        app.tab = crate::app::Tab::Network;
        app.net.classic = false;
        app.net.preview = true;
        let target = match kind {
            ProbeKind::Icmp => {
                app.net.target("192.0.2.10").unwrap();
                app.net.key().unwrap().target.clone()
            }
            ProbeKind::Tcp => crate::network::ProbeTarget {
                kind: crate::network::TargetKind::TcpEndpoint,
                host: "192.0.2.20".into(),
                port: Some(443),
            },
        };
        let s = |seq: u32, at: u64, outcome, rtt| {
            NetworkSample::new(
                crate::network::ProbeRunId(1),
                seq,
                target.clone(),
                None,
                kind,
                crate::network::MeasureSource::Replay,
                crate::network::MeasurePhase::Standalone,
                at,
                0,
                outcome,
                rtt,
            )
        };
        let before: Vec<_> = (1..=10u32)
            .map(|i| {
                s(
                    i,
                    AT - 50_000 + u64::from(i - 1) * 1000,
                    ProbeOutcome::Success,
                    Some(f64::from(i)),
                )
            })
            .collect();
        let mut after = vec![
            s(200, AT + 1000, ProbeOutcome::Timeout, None),
            s(201, AT + 2000, ProbeOutcome::InternalError, None),
        ];
        after.extend((0..9u32).map(|i| {
            s(
                202 + i,
                AT + 3000 + u64::from(i) * 1000,
                ProbeOutcome::Success,
                Some(20.0 + f64::from(i)),
            )
        }));
        let spike = s(100, AT, ProbeOutcome::Success, Some(200.0));
        for x in before.iter().chain([&spike]).chain(after.iter()) {
            app.net.ingest(x.clone());
        }
        app.net.replay = Some(AT + 20_000);
        for _ in 0..4 {
            if app.net.key().map(|k| k.kind) == Some(kind) {
                break;
            }
            app.net.cycle(true);
        }
        assert_eq!(app.net.key().unwrap().kind, kind);
        (app, before, after)
    }

    #[test]
    fn correlation_window_stats_match_the_engine() {
        let (app, before, after) = rw012(ProbeKind::Icmp);
        let (pre, post) = around(&app.net, AT);
        let text = format!("{pre} | {post}");
        let eb = LatencyStats::of(ProbeKind::Icmp, &before);
        let ea = LatencyStats::of(ProbeKind::Icmp, &after);
        assert_eq!(eb.p50_ms, Some(5.0));
        assert!(pre.contains("P50 5.00 ms"), "{text}");
        assert!(pre.contains("10 replies"), "{text}");
        assert_eq!(ea.loss_pct.map(|l| l.round()), Some(10.0));
        assert!(post.contains("loss 10%"), "{text}");
        assert!(
            post.contains(&format!("P50 {} ms", value(ea.p50_ms))),
            "{text}"
        );
        // The spike at the instant belongs to neither side.
        assert!(!text.contains("200"), "{text}");
        // TCP: refusals and timeouts are outcomes, never a loss percentage.
        let (app, _, after) = rw012(ProbeKind::Tcp);
        assert_eq!(LatencyStats::of(ProbeKind::Tcp, &after).loss_pct, None);
        let (pre, post) = around(&app.net, AT);
        let text = format!("{pre} | {post}");
        assert!(!text.contains("loss"), "{text}");
        assert!(text.contains("P50 5.00 ms"), "{text}");
    }

    #[test]
    fn overview_headline_uses_the_engine() {
        let (app, before, after) = rw012(ProbeKind::Icmp);
        let all: Vec<_> = app.net.visible().to_vec();
        let e = LatencyStats::of(ProbeKind::Icmp, &all);
        let ok = all.iter().filter(|x| x.rtt_ms.is_some()).count();
        assert_eq!(e.replies as usize, ok);
        assert!(
            ok > before.len() + after.len() / 2,
            "the fixture is visible"
        );
        let frame = crate::ui::render_to_string(&app, 120, 34);
        let strip: String = frame.lines().skip(3).take(3).collect::<Vec<_>>().join("\n");
        assert!(
            strip.contains(&format!("{} ms", trimmed(e.p50_ms.unwrap()))),
            "{strip}"
        );
        let loss = format!("{:.1} %", e.loss_pct.unwrap());
        assert!(strip.contains(&loss), "{strip} vs {loss}");
    }

    #[test]
    fn one_sample_set_reads_the_same_on_every_page() {
        use crate::network::view::NetworkPage as P;
        for kind in [ProbeKind::Icmp, ProbeKind::Tcp] {
            let (mut app, _, _) = rw012(kind);
            let e = app.net.stats();
            let p50 = value(e.p50_ms);
            for page in [P::Overview, P::Latency, P::Diagnostics] {
                app.net.page = (0..PAGES.len())
                    .find(|&i| NetworkPage::page_at(i) == Some(page))
                    .unwrap();
                let text = crate::ui::render_to_string(&app, 200, 55);
                assert!(
                    text.contains(&p50),
                    "{page:?} {kind:?} lacks P50 {p50}\n{text}"
                );
                if kind == ProbeKind::Tcp {
                    assert!(!text.contains("loss 9%"), "{page:?} invents TCP loss");
                }
                assert!(
                    !text.contains("6.00"),
                    "{page:?} prints the upper median\n{text}"
                );
            }
        }
        // Odd count: nearest rank of 1..9 is 5, the true median.
        let xs: Vec<f64> = (1..=9).map(f64::from).collect();
        assert_eq!(crate::network::stats::nearest_rank(&xs, 50), Some(5.0));
        // Fewer than three replies on a side reads as insufficient.
        let (mut app, _, _) = rw012(ProbeKind::Icmp);
        app.net.replay = Some(AT + 20_000);
        let text = around(&app.net, AT - 49_500).0;
        assert!(text.contains("insufficient"), "{text}");
    }

    /// Every title must appear in the frame at its size, and every title in
    /// `absent` must not: the approved structure per size, read from the
    /// rendered production frame.
    pub(super) fn boxes_per_size(app: &App, sizes: &[(u16, u16, &[&str], &[&str])]) {
        for &(w, h, want, absent) in sizes {
            let frame = crate::ui::render_to_string(app, w, h);
            for title in want {
                assert!(frame.contains(title), "{w}x{h} lacks {title:?}\n{frame}");
            }
            for title in absent {
                assert!(!frame.contains(title), "{w}x{h} shows {title:?}\n{frame}");
            }
        }
    }

    #[test]
    fn diagnostics_b_boxes_per_size() {
        let (mut app, _, _) = rw012(ProbeKind::Icmp);
        app.net.page = 5;
        let inspector = "ICMP 192.0.2.10";
        boxes_per_size(
            &app,
            &[
                (
                    80,
                    24,
                    &["TARGETS", inspector, "ACTIVITY", "LOCAL AND ROUTER"],
                    &["RADIO CONTEXT", "RTT DISTRIBUTION"],
                ),
                (
                    100,
                    30,
                    &["TARGETS", inspector, "ACTIVITY"],
                    &["RADIO CONTEXT"],
                ),
                (
                    120,
                    34,
                    &["TARGETS", inspector, "ACTIVITY", "Router API"],
                    &["ATTEMPTS · newest"],
                ),
                (
                    140,
                    40,
                    &[
                        "TARGETS",
                        inspector,
                        "ATTEMPTS · newest first",
                        "ACTIVITY",
                        "MEASUREMENT SLOTS",
                    ],
                    &["RADIO CONTEXT"],
                ),
                (
                    160,
                    45,
                    &[
                        "TARGETS",
                        inspector,
                        "ATTEMPTS · newest first",
                        "ACTIVITY",
                        "RTT DISTRIBUTION",
                        "RADIO CONTEXT",
                    ],
                    &[],
                ),
                (
                    200,
                    55,
                    &[
                        "TARGETS",
                        inspector,
                        "ATTEMPTS · newest first",
                        "ACTIVITY",
                        "RTT DISTRIBUTION",
                        "RADIO CONTEXT",
                    ],
                    &["EVENT LOG", "CONNECTIVITY"],
                ),
            ],
        );
        // `a` swaps the activity for the attempts where both do not fit.
        app.net.attempts_view = true;
        boxes_per_size(
            &app,
            &[(
                80,
                24,
                &["ATTEMPTS · newest first", "a closes"],
                &["ACTIVITY"],
            )],
        );
    }

    #[test]
    fn correlation_b_boxes_per_size() {
        let (mut app, _, _) = rw012(ProbeKind::Icmp);
        app.net.page = (0..PAGES.len())
            .find(|&i| NetworkPage::page_at(i) == Some(NetworkPage::Correlation))
            .unwrap();
        boxes_per_size(
            &app,
            &[
                (
                    80,
                    24,
                    &[
                        "EVENTS · ",
                        "FILTER",
                        "AROUND THE SELECTED EVENT",
                        "1 of 6 lanes",
                    ],
                    &["SELECTED EVENT DETAIL", "RTT DISTRIBUTION"],
                ),
                (
                    100,
                    30,
                    &[
                        "EVENTS ",
                        "FILTER",
                        "AROUND THE SELECTED EVENT",
                        "3 of 6 lanes",
                    ],
                    &["in window · f filter", "SELECTED EVENT DETAIL"],
                ),
                (
                    120,
                    34,
                    &["FILTER", "3 of 6 lanes", "Aligned in time only"],
                    &["SELECTED EVENT DETAIL"],
                ),
                (
                    140,
                    40,
                    &[
                        "in window · f filter · </> select",
                        "SELECTED EVENT DETAIL",
                        "4 of 6 lanes",
                    ],
                    &["RTT DISTRIBUTION"],
                ),
                (
                    160,
                    45,
                    &["SELECTED EVENT DETAIL", "5 of 6 lanes", "no data: "],
                    &["RTT DISTRIBUTION"],
                ),
                (200, 50, &["RTT DISTRIBUTION", "6 of 6 lanes", "RSRQ"], &[]),
                (200, 55, &["RTT DISTRIBUTION", "6 of 6 lanes"], &[]),
            ],
        );
        // Selecting the event at the instant puts its detail and both minutes
        // on the page.
        let stale = app.refresh_ms.max(2000).saturating_mul(3);
        let k = app
            .net
            .marks(stale)
            .iter()
            .position(|e| e.at_ms == AT)
            .expect("an event at the instant");
        app.net.event = Some(k);
        app.net.pin_near(AT);
        let frame = crate::ui::render_to_string(&app, 160, 45);
        assert!(frame.contains(">"), "{frame}");
        assert!(frame.contains("60 s before: P50 5.00 ms"), "{frame}");
        assert!(frame.contains("60 s after:  P50"), "{frame}");
        // The filter hides a category and says so in its boxes.
        app.net.filter = crate::network::view::EventFilter::Radio;
        let frame = crate::ui::render_to_string(&app, 160, 45);
        assert!(frame.contains("[x] radio  [ ] measurement"), "{frame}");
        assert!(
            frame.contains("No events of this filter in window"),
            "{frame}"
        );
    }

    #[test]
    fn overview_b_boxes_per_size() {
        let (mut app, _, _) = rw012(ProbeKind::Icmp);
        app.net.page = 0;
        let common: &[&str] = &[
            "RTT P50",
            "LOSS",
            "ROUTER",
            "LAST 15 MIN",
            "STATE · live · saved",
            "EVENTS · important only",
        ];
        let chart = "RTT 192.0.2.10 · last run · ms";
        for (w, h) in [(80, 24), (100, 30), (120, 34)] {
            boxes_per_size(&app, &[(w, h, common, &[chart, "CELL", "LINK"])]);
        }
        for (w, h) in [(140, 40), (160, 45), (200, 50), (200, 55)] {
            boxes_per_size(&app, &[(w, h, common, &["CELL", "LINK"])]);
            boxes_per_size(&app, &[(w, h, &[chart], &[])]);
        }
        // Side by side from 100 columns, stacked below.
        let row_of = |frame: &str, s: &str| frame.lines().position(|l| l.contains(s));
        let wide = crate::ui::render_to_string(&app, 120, 34);
        assert_eq!(row_of(&wide, "STATE ·"), row_of(&wide, "EVENTS ·"));
        let narrow = crate::ui::render_to_string(&app, 80, 24);
        assert!(row_of(&narrow, "STATE ·") < row_of(&narrow, "EVENTS ·"));
    }

    #[test]
    fn latency_c_boxes_per_size() {
        let (mut app, _, _) = rw012(ProbeKind::Icmp);
        // A second measured target, so the per-target charts have one to draw.
        let other = crate::network::ProbeTarget {
            kind: crate::network::TargetKind::User,
            host: "198.51.100.1".into(),
            port: None,
        };
        for i in 0..40u32 {
            app.net.ingest(NetworkSample::new(
                crate::network::ProbeRunId(2),
                i,
                other.clone(),
                None,
                ProbeKind::Icmp,
                crate::network::MeasureSource::Replay,
                crate::network::MeasurePhase::Standalone,
                AT - 30_000 + u64::from(i) * 1000,
                0,
                ProbeOutcome::Success,
                Some(0.6),
            ));
        }
        app.net.target("192.0.2.10").unwrap();
        app.net.page = (0..PAGES.len())
            .find(|&i| NetworkPage::page_at(i) == Some(NetworkPage::Latency))
            .unwrap();
        let primary = "ICMP 192.0.2.10 · n=";
        let second = "ICMP 198.51.100.1 · n=";
        boxes_per_size(
            &app,
            &[
                (
                    80,
                    24,
                    &["TARGET ICMP 192.0.2.10", primary, "x local error"],
                    &["INSPECTOR", "Current", "P99"],
                ),
                (120, 34, &[primary, second, "ms    "], &["INSPECTOR"]),
                (140, 40, &[primary, second], &["INSPECTOR"]),
                (
                    160,
                    45,
                    &[
                        primary,
                        second,
                        "INSPECTOR · last run",
                        "RTT DISTRIBUTION",
                        "RUNS THIS SESSION",
                    ],
                    &[],
                ),
                (
                    200,
                    55,
                    &[primary, "INSPECTOR · last run", "RTT DISTRIBUTION"],
                    &[],
                ),
            ],
        );
        // No samples at all: the setup workspace, never an empty 0-1 chart.
        let mut empty = App::new(
            crate::theme::by_name("dark"),
            crate::theme::GraphStyle::Braille,
            crate::app::View::Full,
            100,
            2000,
        );
        empty.tab = crate::app::Tab::Network;
        empty.net.page = app.net.page;
        empty.net.target("edge.test").unwrap();
        boxes_per_size(
            &empty,
            &[
                (
                    120,
                    34,
                    &[
                        "MEASUREMENT SETUP",
                        "WHAT A RUN MEASURES",
                        "TARGETS ·",
                        "Enter start",
                    ],
                    &["n=0/0"],
                ),
                (80, 24, &["MEASUREMENT SETUP"], &["WHAT A RUN MEASURES"]),
            ],
        );
    }
    #[test]
    fn mbps_label_keeps_every_positive_rate_visible() {
        let cases: [(f64, &str); 16] = [
            (0.0, "0"),
            (0.0001, "<0.01"),
            (0.001, "<0.01"),
            (0.004, "<0.01"),
            (0.01, "0.01"),
            (0.04, "0.04"),
            (0.049, "0.05"),
            (0.05, "0.05"),
            (0.09, "0.09"),
            (0.1, "0.1"),
            (0.4, "0.4"),
            (0.99, "1.0"),
            (1.0, "1.0"),
            (9.99, "10.0"),
            (10.0, "10.0"),
            (100.0, "100"),
        ];
        for (v, want) in cases {
            assert_eq!(mbps_label(Some(v)), want, "{v}");
        }
        assert_eq!(mbps_label(None), "-");
        assert_eq!(mbps_label(Some(f64::NAN)), "?");
        assert_eq!(mbps_label(Some(f64::INFINITY)), "?");
        assert_eq!(mbps_label(Some(-1.0)), "?");
        assert_eq!(mbps_label(Some(123_456.7)), "123457");
        for k in 1..=2000u32 {
            let v = f64::from(k) * 0.000_05;
            let s = mbps_label(Some(v));
            assert!(s != "0" && s != "0.0" && s != "0.00", "{v} printed {s}");
        }
    }

    #[test]
    fn live_figures_follow_the_phase() {
        use crate::speedtest::{Phase, SpeedProgress};
        let fig = |a: &App| overview::live_figures(a);
        let pair = |v: &str, s: &str| (v.to_string(), s.to_string());
        let dash = pair("-", "-");
        let tick = |a: &mut App, id: u64, phase: Phase, bytes: u64, ms: u64| {
            a.on_speed_progress_at(
                id,
                SpeedProgress {
                    phase,
                    bytes,
                    rate_bps: 0.0,
                },
                ms,
            )
        };
        let fresh = || {
            let mut a = App::new(
                crate::theme::by_name("dark"),
                crate::theme::GraphStyle::Braille,
                crate::app::View::Full,
                100,
                2000,
            );
            a.select_tab(crate::app::Tab::Network);
            a
        };
        // 1 idle, nothing saved.
        let a = fresh();
        assert_eq!(fig(&a), [dash.clone(), dash.clone()]);
        // 2 and 6: download only, the first tick has no interval yet.
        let mut a = fresh();
        let (id, _, _) = a.start_speed_test();
        assert_eq!(fig(&a)[0], pair("-", "starting"));
        tick(&mut a, id, Phase::Download, 1_000_000, 100);
        assert_eq!(fig(&a), [pair("-", "measuring"), dash.clone()]);
        tick(&mut a, id, Phase::Download, 3_500_000, 1100);
        assert_eq!(fig(&a), [pair("20.0 Mbps", "live"), dash.clone()]);
        // A delayed tick closer than the meter's step keeps the reading.
        tick(&mut a, id, Phase::Download, 3_600_000, 1150);
        assert_eq!(fig(&a)[0], pair("20.0 Mbps", "live"));
        // 4 and 5: the transition; the download keeps its run average.
        tick(&mut a, id, Phase::Upload, 1, 1300);
        assert_eq!(fig(&a), [pair("20.0 Mbps", "run"), pair("-", "measuring")]);
        tick(&mut a, id, Phase::Upload, 5_001, 2300);
        assert_eq!(
            fig(&a),
            [pair("20.0 Mbps", "run"), pair("0.04 Mbps", "live")]
        );
        // 3: upload only, one run: 2,500,000 bytes in 1000 ms.
        let mut a = fresh();
        let (id, _, _) = a.start_speed_test();
        tick(&mut a, id, Phase::Upload, 1, 0);
        tick(&mut a, id, Phase::Upload, 2_500_001, 1000);
        assert_eq!(fig(&a), [dash.clone(), pair("20.0 Mbps", "live")]);
        a.net.page = 0;
        let frame = crate::ui::render_to_string(&a, 120, 34);
        let strip: Vec<&str> = frame.lines().filter(|l| l.contains("20.0 Mbps")).collect();
        assert_eq!(strip.len(), 1, "{frame}");
        let up = strip[0].find("20.0 Mbps").unwrap();
        let labels = frame
            .lines()
            .find(|l| l.contains("DOWN") && l.contains("UP"))
            .unwrap();
        let (down_at, up_at) = (labels.find("DOWN").unwrap(), labels.find("UP").unwrap());
        assert!(
            up >= up_at && down_at < up_at,
            "the 20.0 Mbps sits under UP:\n{frame}"
        );
        // 10: a saved test never leaks into a running one.
        let mut e = crate::history::Entry::blank();
        e.download_bps = 105e6;
        e.upload_bps = 21.8e6;
        e.bytes_up = 1;
        a.history.push(e.clone());
        assert_eq!(fig(&a), [dash.clone(), pair("20.0 Mbps", "live")]);
        // 7, 8, 9: completed, cancelled, failed runs show the saved record as
        // saved, or nothing.
        for ended in ["Completed", "Cancelled", "Failed"] {
            let mut a = fresh();
            a.speed_meter.ended = Some(ended);
            assert_eq!(fig(&a), [dash.clone(), dash.clone()], "{ended}");
            a.history.push(e.clone());
            assert_eq!(
                fig(&a),
                [pair("105 Mbps", "saved"), pair("21.8 Mbps", "saved")],
                "{ended}"
            );
        }
        // 11 and 12: a saved run without an upload, and a small positive one.
        let mut a = fresh();
        let mut no_up = crate::history::Entry::blank();
        no_up.download_bps = 40_000.0;
        a.history.push(no_up);
        assert_eq!(fig(&a), [pair("0.04 Mbps", "saved"), dash]);
    }
}
