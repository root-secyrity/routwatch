//! Device C: the router's own state, what each endpoint answered, and how the
//! collection between routwatch and the router is doing.
//!
//! Three questions are kept apart on purpose. DEVICE is what the router says
//! about itself. CAPABILITIES is what each endpoint answered in this snapshot.
//! COLLECTION and FRESHNESS are the link between this program and the router:
//! a slow or failed read says something about that link, never about the
//! router's health. No CPU, memory or temperature figure is drawn unless the
//! snapshot carries one.

use crate::app::{App, LogLevel, SessionState};
use crate::model::Snapshot;
use crate::theme::Theme;
use crate::ui::adapt::{self, PanelSpec};
use crate::ui::tabs::{collecting, truncate, wrap_to_cells};
use crate::ui::usage_view::{boxed, column};
use crate::ui::widgets::{dur, opt_s, pad, width_of};
use crate::worker::{tier_cadence, tier_label, Tier};
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;
use std::time::Duration;

/// From this width the panels sit in a grid; below it they stack.
const GRID_W: u16 = 120;
/// Inner widths of the DEVICE box at which its blocks sit in two, three and
/// four columns.
const BLOCK_COLS_W: [usize; 3] = [76, 114, 152];
/// Cells between two block columns.
const BLOCK_GAP: usize = 3;
/// The width a kv label takes (`widgets::kv` pads to it).
const LABEL_W: usize = 10;

/// One endpoint the snapshot depends on, and what it answered.
pub(crate) struct CapRow {
    pub endpoint: &'static str,
    pub tier: String,
    pub result: String,
    /// `Some(true)` answered, `Some(false)` refused, `None` not known.
    pub answered: Option<bool>,
    pub used_by: &'static str,
    pub carries: &'static str,
}

/// A tier's cadence in the words the tab prints.
fn cadence_word(d: Duration) -> String {
    let ms = d.as_millis();
    if ms < 1000 {
        format!("{ms} ms")
    } else if ms.is_multiple_of(1000) {
        format!("{} s", ms / 1000)
    } else {
        format!("{:.1} s", ms as f64 / 1000.0)
    }
}

/// The endpoints behind the snapshot, each with what it answered. The radio
/// reads have no refusal path: a snapshot exists only when they answered. The
/// optional reads are judged by what the snapshot holds, and a refusal only by
/// the ids the collector wrote into `unsupported`.
pub(crate) fn capability_rows(app: &App, s: &Snapshot) -> Vec<CapRow> {
    let radio = cadence_word(tier_cadence(Tier::Radio, app.refresh_ms));
    let clients = cadence_word(tier_cadence(Tier::Clients, app.refresh_ms));
    let device = cadence_word(tier_cadence(Tier::Static, app.refresh_ms));
    let refused = |id: &str| s.unsupported.iter().any(|u| u == id);
    let held = |some: bool, none: &str| -> (String, Option<bool>) {
        if some {
            ("answers".into(), Some(true))
        } else {
            (none.into(), None)
        }
    };
    let mut rows = Vec::new();
    let mut push =
        |endpoint, tier: &String, (result, answered): (String, Option<bool>), used_by, carries| {
            rows.push(CapRow {
                endpoint,
                tier: tier.clone(),
                result,
                answered,
                used_by,
                carries,
            })
        };
    let answers = || ("answers".to_string(), Some(true));
    let gate = |id: &str| {
        if refused(id) {
            ("refused".to_string(), Some(false))
        } else {
            ("answers".to_string(), Some(true))
        }
    };
    push(
        "device/signal",
        &radio,
        answers(),
        "Dash · Signal",
        "RSRP, RSRQ, SINR, cell ids",
    );
    push(
        "monitoring/status",
        &radio,
        answers(),
        "Dash · header",
        "connection state, network type, ENDC",
    );
    push(
        "monitoring/traffic-statistics",
        &radio,
        answers(),
        "Traffic · Dash",
        "rates, session and total counters",
    );
    push(
        "wlan/host-list",
        &clients,
        gate("clients"),
        "Clients · Network",
        "Wi-Fi clients",
    );
    push(
        "lan/HostInfo",
        &clients,
        gate("wired"),
        "Clients · Network",
        "cable hosts, the known list",
    );
    push(
        "device/information",
        &device,
        answers(),
        "Device",
        "model, software, ids, WAN address, uptime",
    );
    push(
        "net/current-plmn",
        &device,
        answers(),
        "header",
        "operator name and code",
    );
    let quota = if refused("quota") {
        ("refused".to_string(), Some(false))
    } else {
        held(s.quota.is_some(), "no answer yet")
    };
    push(
        "monitoring/month_statistics",
        &device,
        quota,
        "Traffic",
        "the router's month counter",
    );
    push(
        "sms/sms-count",
        &device,
        held(s.sms.is_some(), "no answer"),
        "SMS",
        "inbox counts and capacity",
    );
    push(
        "dhcp/settings",
        &device,
        held(s.dns.is_some(), "no answer"),
        "DNS · Traffic",
        "LAN DHCP DNS",
    );
    push(
        "device/temperature",
        &device,
        held(s.temperature.is_some(), "no value"),
        "tiles",
        "a temperature, when sent",
    );
    push(
        "net/net-mode-list",
        &device,
        held(!s.supported_bands.is_empty(), "no band list"),
        "Bands",
        "the bands this modem offers",
    );
    let extras = "on R".to_string();
    match app.extras.as_ref() {
        None => {
            let word = if app.extras_requested {
                "reading…"
            } else {
                "not read · R reads"
            };
            for (endpoint, used_by, carries) in [
                ("pin/status", "Device", "SIM state, PIN tries"),
                ("dialup/mobile-dataswitch", "Device", "mobile data switch"),
                ("sms/sms-list", "SMS", "message pages"),
                (
                    "wlan/status-switch-settings",
                    "Device",
                    "Wi-Fi radios on or off",
                ),
            ] {
                push(
                    endpoint,
                    &extras,
                    (word.to_string(), None),
                    used_by,
                    carries,
                );
            }
        }
        Some(x) => {
            push(
                "pin/status",
                &extras,
                held(x.pin.is_some(), "no answer"),
                "Device",
                "SIM state, PIN tries",
            );
            push(
                "dialup/mobile-dataswitch",
                &extras,
                held(x.mobile_data.is_some(), "no answer"),
                "Device",
                "mobile data switch",
            );
            let list = match &x.sms_error {
                Some(e) => (format!("error · {e}"), Some(false)),
                None => ("answers (POST)".to_string(), Some(true)),
            };
            push("sms/sms-list", &extras, list, "SMS", "message pages");
            push(
                "wlan/status-switch-settings",
                &extras,
                held(!x.wifi_radios.is_empty(), "no answer"),
                "Device",
                "Wi-Fi radios on or off",
            );
            push(
                "net/net-feature-switch",
                &extras,
                held(x.cell_lock.is_some(), "no answer"),
                "Align",
                "whether cell lock is offered",
            );
        }
    }
    rows
}

/// One tier's freshness: its cadence, the age of its last answer, and the
/// word [`crate::app::late`] gives that age at the tier's cadence.
pub(crate) fn freshness_rows(app: &App) -> Vec<(String, String, String, Option<bool>)> {
    let mut out = Vec::new();
    for tier in Tier::ALL {
        let cadence = tier_cadence(tier, app.refresh_ms);
        let (age, word, fresh) = match app.age_for(tier) {
            None if app.replaying() => ("-".to_string(), "not recorded".to_string(), None),
            None => ("-".to_string(), "not read by this run".to_string(), None),
            Some(age) => {
                let late = crate::app::late(age, cadence.as_millis() as u64);
                (
                    format!("{} ago", dur(age.as_secs())),
                    if late { "stale" } else { "fresh" }.to_string(),
                    Some(!late),
                )
            }
        };
        out.push((
            format!("{:<8}every {}", tier_label(tier), cadence_word(cadence)),
            age,
            word,
            fresh,
        ));
    }
    let (age, word, fresh) = match (&app.extras, app.extras_requested) {
        (Some(_), _) => ("-".to_string(), "read on R".to_string(), Some(true)),
        (None, true) => ("-".to_string(), "reading…".to_string(), None),
        (None, false) if app.replaying() => ("-".to_string(), "not recorded".to_string(), None),
        (None, false) => ("-".to_string(), "not read · R reads".to_string(), None),
    };
    out.push(("extras  on R".to_string(), age, word, fresh));
    out
}

/// The block header: a name and a rule to the block's edge.
fn block_head(name: &str, width: usize, t: &Theme) -> Line<'static> {
    let rule = width.saturating_sub(width_of(name) + 1);
    Line::from(vec![
        Span::styled(format!("{name} "), Style::default().fg(t.title)),
        Span::styled("─".repeat(rule), Style::default().fg(t.border)),
    ])
}

/// A label and its value, the value cut to the block.
fn row(
    label: &'static str,
    value: String,
    colour: Color,
    width: usize,
    t: &Theme,
) -> Line<'static> {
    let value = truncate(&value, width.saturating_sub(LABEL_W));
    Line::from(vec![
        Span::styled(format!("{label:<LABEL_W$}"), Style::default().fg(t.dim)),
        Span::styled(value, Style::default().fg(colour)),
    ])
}

fn identity_block(s: &Snapshot, width: usize, t: &Theme) -> Vec<Line<'static>> {
    let d = &s.device;
    vec![
        block_head("IDENTITY", width, t),
        row("model", opt_s(&d.name), t.accent, width, t),
        row("software", opt_s(&d.software), t.fg, width, t),
        row("webui", opt_s(&d.webui), t.fg, width, t),
        row("hardware", opt_s(&d.hardware), t.fg, width, t),
        row("serial", opt_s(&d.serial), t.fg, width, t),
        row("imei", opt_s(&d.imei), t.fg, width, t),
        row("lan mac", opt_s(&d.mac), t.fg, width, t),
        Line::from(Span::styled(
            truncate("source    device/information", width),
            Style::default().fg(t.dim),
        )),
    ]
}

fn uptime_block(app: &App, s: &Snapshot, width: usize, t: &Theme) -> Vec<Line<'static>> {
    let d = &s.device;
    let age = app.age_for(Tier::Static);
    // The moment the uptime was read: the tier stamp in a live run, the
    // snapshot's own time in a preview or replay that has no stamp.
    let read_at = match age {
        Some(a) => crate::record::now_unix().saturating_sub(a.as_secs()),
        None => s.generated_at,
    };
    let mut up = vec![Span::styled(
        format!("{:<LABEL_W$}", "uptime"),
        Style::default().fg(t.dim),
    )];
    match d.uptime_secs {
        Some(secs) => {
            let value = dur(secs);
            let tail = match age {
                Some(a) => format!(" at the read {} ago", dur(a.as_secs())),
                None => " at the read".to_string(),
            };
            let room = width.saturating_sub(LABEL_W + width_of(&value));
            up.push(Span::styled(value, Style::default().fg(t.value)));
            up.push(Span::styled(
                truncate(&tail, room),
                Style::default().fg(t.dim),
            ));
        }
        None => up.push(Span::styled("not reported", Style::default().fg(t.dim))),
    }
    let mut lines = vec![block_head("UPTIME", width, t), Line::from(up)];
    if let Some(secs) = d.uptime_secs {
        if read_at > secs {
            lines.push(row(
                "booted",
                format!(
                    "{} · read time minus uptime",
                    crate::signal_history::local_stamp(read_at - secs)
                ),
                t.fg,
                width,
                t,
            ));
        }
    }
    lines.push(row(
        "session",
        format!("{} connected · router", dur(s.traffic.session_secs)),
        t.fg,
        width,
        t,
    ));
    lines
}

fn connectivity_block(app: &App, s: &Snapshot, width: usize, t: &Theme) -> Vec<Line<'static>> {
    let c = &s.connection;
    let mut lines = vec![block_head("CONNECTIVITY", width, t)];
    let endc = if c.endc { "ENDC on" } else { "ENDC off" };
    lines.push(row(
        "status",
        format!("{} · {} · {endc}", c.status, c.net_type),
        t.fg,
        width,
        t,
    ));
    // Under `--redact` the name and the code are the same mask; it is printed once.
    let operator = if s.plmn.numeric.is_empty() || s.plmn.numeric == s.plmn.name {
        s.plmn.name.clone()
    } else {
        format!("{} ({})", s.plmn.name, s.plmn.numeric)
    };
    lines.push(row("operator", operator, t.fg, width, t));
    lines.push(row("wan ip", opt_s(&s.device.wan_ip), t.fg, width, t));
    if let Some(v6) = &s.device.wan_ipv6 {
        lines.push(row("wan ipv6", v6.clone(), t.fg, width, t));
    }
    if c.roaming {
        lines.push(row(
            "roaming",
            "yes, the router says so".into(),
            t.warn,
            width,
            t,
        ));
    }
    if let Some(x) = app.extras.as_ref() {
        if let Some(md) = x.mobile_data {
            lines.push(row(
                "mobile",
                if md { "data on" } else { "data off" }.into(),
                if md { t.ok } else { t.warn },
                width,
                t,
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
            lines.push(row(
                "wifi",
                format!("{} {word}{hint}", r.label()),
                colour,
                width,
                t,
            ));
        }
        if x.cell_lock == Some(false) {
            lines.push(row(
                "cell lock",
                "off on this firmware".into(),
                t.dim,
                width,
                t,
            ));
        }
    }
    lines
}

fn sim_block(app: &App, s: &Snapshot, width: usize, t: &Theme) -> Vec<Line<'static>> {
    let mut lines = vec![block_head("SIM", width, t)];
    match app.extras.as_ref().and_then(|x| x.pin.as_ref()) {
        Some(pin) => {
            let colour = if pin.locked() { t.danger } else { t.fg };
            lines.push(row(
                "sim",
                format!("state {}", pin.sim_state_label()),
                colour,
                width,
                t,
            ));
            lines.push(row(
                "pin",
                format!(
                    "opt {} · retries {} / puk {}",
                    pin.pin_state.clone().unwrap_or_else(|| "-".into()),
                    pin.pin_retries.clone().unwrap_or_else(|| "-".into()),
                    pin.puk_retries.clone().unwrap_or_else(|| "-".into())
                ),
                colour,
                width,
                t,
            ));
        }
        None if app.extras.is_some() => {
            lines.push(row("sim", "not reported".into(), t.dim, width, t));
        }
        None => lines.push(Line::from(Span::styled(
            truncate(
                if app.extras_requested {
                    "reading SIM state…"
                } else {
                    "press R for SIM / data state"
                },
                width,
            ),
            Style::default().fg(t.dim),
        ))),
    }
    let sms = match &s.sms {
        Some(n) => format!("{}/{} in the inbox · {} unread", n.inbox, n.max, n.unread),
        None => "count not read".into(),
    };
    lines.push(row("sms", sms, t.fg, width, t));
    lines
}

/// How many block columns an inner width holds.
fn block_cols(inner: usize) -> usize {
    1 + BLOCK_COLS_W.iter().filter(|w| inner >= **w).count()
}

/// The DEVICE blocks grouped into columns for `inner` cells: every column is a
/// list of blocks drawn one under the other with a blank row between them.
fn device_columns(app: &App, s: &Snapshot, inner: usize, t: &Theme) -> Vec<Vec<Line<'static>>> {
    let n = block_cols(inner);
    let width = (inner.saturating_sub(BLOCK_GAP * (n - 1)) / n).max(1);
    let id = identity_block(s, width, t);
    let up = uptime_block(app, s, width, t);
    let conn = connectivity_block(app, s, width, t);
    let sim = sim_block(app, s, width, t);
    let stack = |blocks: Vec<Vec<Line<'static>>>| -> Vec<Line<'static>> {
        let mut out = Vec::new();
        for (i, b) in blocks.into_iter().enumerate() {
            if i > 0 {
                out.push(Line::from(""));
            }
            out.extend(b);
        }
        out
    };
    match n {
        1 => vec![stack(vec![id, up, conn, sim])],
        2 => vec![stack(vec![id, sim]), stack(vec![up, conn])],
        3 => vec![id, stack(vec![up, sim]), conn],
        _ => vec![id, up, conn, sim],
    }
}

fn device_rows(app: &App, s: &Snapshot, width: u16, t: &Theme) -> u16 {
    let inner = width.saturating_sub(4) as usize;
    let tallest = device_columns(app, s, inner, t)
        .iter()
        .map(Vec::len)
        .max()
        .unwrap_or(0);
    tallest as u16 + 2
}

fn device_panel(f: &mut Frame, area: Rect, app: &App, s: &Snapshot) {
    let t = &app.theme;
    let block = boxed("DEVICE · the router's own state".into(), t);
    let inner = block.inner(area);
    f.render_widget(block, area);
    let columns = device_columns(app, s, inner.width as usize, t);
    let n = columns.len() as u16;
    let width = inner.width.saturating_sub(BLOCK_GAP as u16 * (n - 1)) / n;
    for (i, lines) in columns.into_iter().enumerate() {
        let x = inner.x + i as u16 * (width + BLOCK_GAP as u16);
        let rect = Rect::new(x, inner.y, width, inner.height);
        f.render_widget(Paragraph::new(lines), rect);
    }
}

/// The capability table's columns at `width` inner cells: endpoint, tier,
/// result, then used-by and carries while they fit.
struct CapCols {
    endpoint: usize,
    tier: usize,
    result: usize,
    used: usize,
    carries: usize,
}

fn cap_cols(width: usize, rows: &[CapRow]) -> CapCols {
    let endpoint = rows.iter().map(|r| r.endpoint.len()).max().unwrap_or(10) + 1;
    let tier = 8;
    let result = rows
        .iter()
        .map(|r| width_of(&r.result))
        .max()
        .unwrap_or(8)
        .clamp(8, 22)
        + 1;
    let fixed = 2 + endpoint + tier + result;
    let used = if width >= fixed + 18 { 18 } else { 0 };
    let carries = width.saturating_sub(fixed + used);
    let carries = if carries >= 12 { carries } else { 0 };
    CapCols {
        endpoint,
        tier,
        result,
        used,
        carries,
    }
}

fn caps_panel(f: &mut Frame, area: Rect, app: &App, rows: &[CapRow]) {
    let t = &app.theme;
    let width = area.width.saturating_sub(4) as usize;
    let c = cap_cols(width, rows);
    let dim = Style::default().fg(t.dim);
    let mut head = format!(
        "  {}{}{}",
        pad("endpoint", c.endpoint),
        pad("every", c.tier),
        pad("result", c.result)
    );
    if c.used > 0 {
        head += &pad("used by", c.used);
    }
    if c.carries > 0 {
        head += "what it carries";
    }
    let mut lines = vec![Line::from(Span::styled(truncate(&head, width), dim))];
    let room = area.height.saturating_sub(3) as usize;
    let shown = if rows.len() > room {
        room.saturating_sub(1)
    } else {
        rows.len()
    };
    for r in rows.iter().take(shown) {
        let (mark, colour) = match r.answered {
            Some(true) => ("● ", t.ok),
            Some(false) => ("× ", t.warn),
            None => ("· ", t.dim),
        };
        let mut spans = vec![
            Span::styled(mark, Style::default().fg(colour)),
            Span::styled(
                pad(&truncate(r.endpoint, c.endpoint - 1), c.endpoint),
                Style::default().fg(t.fg),
            ),
            Span::styled(pad(&r.tier, c.tier), dim),
            Span::styled(
                pad(&truncate(&r.result, c.result - 1), c.result),
                Style::default().fg(colour),
            ),
        ];
        if c.used > 0 {
            spans.push(Span::styled(
                pad(&truncate(r.used_by, c.used - 1), c.used),
                dim,
            ));
        }
        if c.carries > 0 {
            spans.push(Span::styled(truncate(r.carries, c.carries), dim));
        }
        lines.push(Line::from(spans));
    }
    if shown < rows.len() {
        lines.push(Line::from(Span::styled(
            truncate(
                &format!(
                    "+{} more endpoints · a taller terminal lists them",
                    rows.len() - shown
                ),
                width,
            ),
            dim,
        )));
    }
    f.render_widget(
        Paragraph::new(lines).block(boxed("CAPABILITIES · what each read answered".into(), t)),
        area,
    );
}

fn writes_lines(app: &App, width: usize) -> Vec<Line<'static>> {
    let t = &app.theme;
    let dim = Style::default().fg(t.dim);
    if app.replaying() {
        return vec![Line::from(Span::styled(
            truncate("replay: no key writes to a router", width),
            dim,
        ))];
    }
    let gate = crate::ui::help::footer(app.allow_write).trim().to_string();
    let mut lines = vec![Line::from(Span::styled(
        truncate(&gate, width),
        Style::default().fg(if app.allow_write { t.warn } else { t.dim }),
    ))];
    for (key, what) in [
        ("b", "restart the router · asks to confirm"),
        ("W", "renew the WAN address · asks to confirm"),
        ("f F", "switch Wi-Fi radio 0 / 1 · asks to confirm"),
    ] {
        lines.push(Line::from(vec![
            Span::styled(format!("{key:<4}"), Style::default().fg(t.accent)),
            Span::styled(truncate(what, width.saturating_sub(4)), dim),
        ]));
    }
    lines.push(Line::from(Span::styled(
        truncate("every write is checked by reading the router back", width),
        dim,
    )));
    lines
}

fn writes_panel(f: &mut Frame, area: Rect, app: &App) {
    let lines = writes_lines(app, area.width.saturating_sub(4) as usize);
    f.render_widget(
        Paragraph::new(lines).block(boxed("WRITES · guarded".into(), &app.theme)),
        area,
    );
}

/// `p50 · p95 · max` of a set of read times, or `None` when it is empty.
fn read_summary(ms: &[u32]) -> Option<String> {
    let mut v: Vec<f64> = ms.iter().map(|m| f64::from(*m)).collect();
    v.sort_by(|a, b| a.total_cmp(b));
    let p50 = crate::network::stats::nearest_rank_sorted(&v, 50)?;
    let p95 = crate::network::stats::nearest_rank_sorted(&v, 95)?;
    let max = v.last().copied()?;
    Some(format!(
        "p50 {p50:.0} · p95 {p95:.0} · max {max:.0} ms · {} reads",
        v.len()
    ))
}

fn session_word(app: &App) -> (String, Color) {
    let t = &app.theme;
    if app.replaying() {
        return ("replay · the router is not contacted".into(), t.dim);
    }
    match &app.session {
        SessionState::Connecting => ("connecting".into(), t.dim),
        SessionState::Live => ("live".into(), t.ok),
        SessionState::Restarting => ("restarting after a write".into(), t.warn),
        SessionState::Recovering { attempt, wait_s } => (
            format!("recovering · attempt {attempt} · next in {wait_s} s"),
            t.warn,
        ),
        SessionState::Disconnected(why) => (format!("disconnected · {why}"), t.danger),
    }
}

fn collection_lines(app: &App, width: usize) -> Vec<Line<'static>> {
    let t = &app.theme;
    let (session, colour) = session_word(app);
    let mut lines = vec![row("session", session, colour, width, t)];
    let reads = if app.replaying() {
        "not recorded · a recording keeps snapshots, not read times".to_string()
    } else if app.reads.answered() == 0 {
        "none timed by this run yet".to_string()
    } else {
        format!("{} answered this run", app.reads.answered())
    };
    lines.push(row("reads", reads, t.fg, width, t));
    for tier in Tier::ALL {
        if let Some(text) = read_summary(&app.reads.read_durations(Some(tier))) {
            lines.push(Line::from(vec![
                Span::styled(
                    format!("{:<LABEL_W$}", tier_label(tier)),
                    Style::default().fg(t.dim),
                ),
                Span::styled(
                    truncate(&text, width.saturating_sub(LABEL_W)),
                    Style::default().fg(t.value),
                ),
            ]));
        }
    }
    let errors = match app.error_log.len() {
        0 => "none this run".to_string(),
        n => format!("{n} logged this run · i opens them"),
    };
    let colour = if app.error_log.is_empty() {
        t.fg
    } else {
        t.warn
    };
    lines.push(row("errors", errors, colour, width, t));
    lines
}

fn collection_panel(f: &mut Frame, area: Rect, app: &App) {
    let lines = collection_lines(app, area.width.saturating_sub(4) as usize);
    f.render_widget(
        Paragraph::new(lines).block(boxed(
            "COLLECTION · routwatch ↔ router · not the router's health".into(),
            &app.theme,
        )),
        area,
    );
}

pub(crate) fn freshness_panel(f: &mut Frame, area: Rect, app: &App) {
    let t = &app.theme;
    let width = area.width.saturating_sub(4) as usize;
    let lines: Vec<Line> = freshness_rows(app)
        .into_iter()
        .map(|(what, age, word, fresh)| {
            let colour = match fresh {
                Some(true) => t.ok,
                Some(false) => t.warn,
                None => t.dim,
            };
            Line::from(vec![
                Span::styled(pad(&truncate(&what, 22), 22), Style::default().fg(t.dim)),
                Span::styled(pad(&age, 12), Style::default().fg(t.fg)),
                Span::styled(
                    truncate(&word, width.saturating_sub(34)),
                    Style::default().fg(colour),
                ),
            ])
        })
        .collect();
    f.render_widget(
        Paragraph::new(lines).block(boxed("FRESHNESS · per tier".into(), t)),
        area,
    );
}

/// The event rows for `width` inner cells and at most `rows` rows: the newest
/// entry may spend up to three rows on its tail, every older one keeps one,
/// so a long message never pushes the rest of the session out.
fn event_lines(app: &App, width: usize, rows: usize) -> Vec<Line<'static>> {
    let t = &app.theme;
    let mut out = Vec::new();
    if app.event_log.is_empty() {
        out.push(Line::from(Span::styled(
            "no events this session",
            Style::default().fg(t.dim),
        )));
        return out;
    }
    let mut left = rows;
    let mut newest = true;
    for e in app.event_log.iter() {
        if left == 0 {
            break;
        }
        let colour = match e.level {
            LogLevel::Info => t.fg,
            LogLevel::Warn => t.warn,
            LogLevel::Error => t.danger,
        };
        let take = if newest { left.min(3) } else { 1 };
        newest = false;
        for (i, part) in wrap_to_cells(&e.msg, width.saturating_sub(8), take)
            .into_iter()
            .enumerate()
        {
            out.push(Line::from(vec![
                Span::styled(
                    if i == 0 {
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
    out
}

fn events_panel(f: &mut Frame, area: Rect, app: &App) {
    let lines = event_lines(
        app,
        area.width.saturating_sub(4) as usize,
        area.height.saturating_sub(2) as usize,
    );
    f.render_widget(
        Paragraph::new(lines).block(boxed(
            format!("EVENTS · {} · newest first", app.event_log.len()),
            &app.theme,
        )),
        area,
    );
}

/// Read times as zero-based columns, oldest at the left, each cell the
/// slowest read of its bucket so a spike is never averaged away. A read owns
/// one cell and is never stretched across several, so the spaced renderer
/// separates every read from its neighbour.
fn read_time_panel(f: &mut Frame, area: Rect, app: &App) {
    let t = &app.theme;
    let dim = Style::default().fg(t.dim);
    let inner_w = area.width.saturating_sub(4) as usize;
    let inner_h = area.height.saturating_sub(2) as usize;
    const GUTTER: usize = 7;
    let plot = inner_w.saturating_sub(GUTTER);
    let ms: Vec<u64> = app
        .reads
        .read_durations(None)
        .into_iter()
        .map(u64::from)
        .collect();
    let mut lines = Vec::new();
    // The sample axis takes a row of its own once the panel can spare it.
    let axis = inner_h >= 4;
    let rows = inner_h.saturating_sub(1 + usize::from(axis));
    if plot > 0 && rows > 0 {
        // The plot is the full width from the first read: one read per cell,
        // newest at the right edge, the older cells empty until reads reach
        // them. Only a record longer than the plot is squeezed, peak per cell.
        // Before the first read the frame, guides and axis still draw, every
        // cell blank and no value on the scale but its zero.
        let empty = ms.is_empty();
        let cells = super::chart::place_samples(&ms, plot);
        let peak = cells.iter().flatten().copied().max().unwrap_or(0) as f64;
        let top = super::chart::nice_ceiling(peak).max(1.0);
        let cols: Vec<Vec<char>> = cells
            .iter()
            .map(|v| match v {
                Some(v) => column(*v as f64, top, rows),
                None => vec![' '; rows],
            })
            .collect();
        app.bars.band(area, 2 + GUTTER, 1, plot, rows);
        let ticks = super::chart::value_ticks(top, rows);
        let chart =
            super::chart::UnifiedChart::new(plot, rows).with_rows(ticks.iter().map(|t| t.0));
        for r in 0..rows {
            let gutter = if empty && r + 1 < rows {
                " ".repeat(GUTTER - 1)
            } else if r == 0 {
                format!("{:>5} ", format!("{top:.0}"))
            } else if r + 1 == rows {
                format!("{:>5} ", "0")
            } else if let Some((_, v)) = ticks.iter().find(|t| t.0 == r) {
                format!("{:>5} ", format!("{v:.0}"))
            } else {
                " ".repeat(GUTTER - 1)
            };
            let bar: String = cols.iter().map(|c| c[r]).collect();
            let mut spans = vec![Span::styled(pad(&gutter, GUTTER), dim)];
            spans.extend(chart.band(&bar, r, t.value, dim, app.graph.is_ascii()));
            lines.push(Line::from(spans));
        }
        if axis {
            lines.push(Line::from(Span::styled(
                format!(
                    "{:GUTTER$}{}",
                    "",
                    super::chart::sample_axis(plot, ms.len().max(plot))
                ),
                dim,
            )));
        }
        let squeeze = if empty {
            " · no read answered yet"
        } else if ms.len() > plot {
            " · each cell the slowest of its reads"
        } else {
            " · one read per cell"
        };
        lines.push(Line::from(Span::styled(
            truncate(
                &format!(
                    "{:GUTTER$}{} reads kept · ms · newest right{squeeze}",
                    "",
                    ms.len()
                ),
                inner_w,
            ),
            dim,
        )));
    }
    f.render_widget(
        Paragraph::new(lines).block(boxed("READ TIME · every answered read".into(), t)),
        area,
    );
}

/// The rows each panel wants, measured on the content it will draw.
struct DeviceNeeds {
    device: u16,
    caps: u16,
    writes: u16,
    collection: u16,
    freshness: u16,
    events: u16,
    chart: bool,
}

/// The DEVICE box and the panels under it.
#[derive(Default)]
struct DeviceAreas {
    device: Option<Rect>,
    caps: Option<Rect>,
    writes: Option<Rect>,
    collection: Option<Rect>,
    freshness: Option<Rect>,
    events: Option<Rect>,
    chart: Option<Rect>,
}

/// `r` cut to at most `rows` rows from its top: a box drawn to its content
/// leaves the rest of the row unpainted instead of framing blank lines.
fn to_content(r: Option<Rect>, rows: u16) -> Option<Rect> {
    r.map(|mut r| {
        r.height = r.height.min(rows);
        r
    })
}

fn device_layout(area: Rect, n: &DeviceNeeds) -> DeviceAreas {
    let mut out = DeviceAreas::default();
    let chart_spec = PanelSpec {
        min: 6,
        pref: 10,
        max: None,
        grow: 1,
        prio: 5,
        optional: true,
    };
    if area.width >= GRID_W {
        let left_need = n.collection + n.freshness + n.events;
        let low_need = left_need.max(if n.chart { 10 } else { 0 });
        let v = adapt::rows(
            area,
            &[
                PanelSpec::content(8, n.device, 0),
                PanelSpec::content(4, n.caps, 2).optional(),
                PanelSpec {
                    min: 5,
                    pref: low_need,
                    max: if n.chart { None } else { Some(low_need) },
                    grow: 1,
                    prio: 1,
                    optional: false,
                },
            ],
            0,
        );
        out.device = v[0];
        if let Some(mid) = v[1] {
            let h = adapt::cols(
                mid,
                &[
                    PanelSpec {
                        min: 60,
                        pref: 70,
                        max: None,
                        grow: 2,
                        prio: 0,
                        optional: false,
                    },
                    PanelSpec {
                        min: 40,
                        pref: 52,
                        max: Some(64),
                        grow: 1,
                        prio: 3,
                        optional: true,
                    },
                ],
                1,
            );
            out.caps = to_content(h[0], n.caps);
            out.writes = to_content(h[1], n.writes);
        }
        if let Some(low) = v[2] {
            // Without the capability row the write list sits beside the low
            // panels, so a wider terminal never hides what the narrow one listed.
            let low = if v[1].is_none() {
                let h = adapt::cols(
                    low,
                    &[
                        PanelSpec {
                            min: 56,
                            pref: 64,
                            max: None,
                            grow: 1,
                            prio: 0,
                            optional: false,
                        },
                        PanelSpec {
                            min: 40,
                            pref: 52,
                            max: Some(64),
                            grow: 0,
                            prio: 3,
                            optional: true,
                        },
                    ],
                    1,
                );
                out.writes = to_content(h[1], n.writes);
                h[0].unwrap_or(low)
            } else {
                low
            };
            let (left, chart) = if n.chart {
                let h = adapt::cols(
                    low,
                    &[
                        PanelSpec {
                            min: 56,
                            pref: 64,
                            max: Some(84),
                            grow: 1,
                            prio: 0,
                            optional: false,
                        },
                        PanelSpec {
                            min: 40,
                            ..chart_spec
                        }
                        .grow(2),
                    ],
                    1,
                );
                (h[0], h[1])
            } else {
                (Some(low), None)
            };
            out.chart = chart;
            if let Some(left) = left {
                let s = adapt::rows(
                    left,
                    &[
                        PanelSpec::content(3, n.collection, 0),
                        PanelSpec::content(3, n.freshness, 3).optional(),
                        PanelSpec::content(3, n.events, 1),
                    ],
                    0,
                );
                out.collection = s[0];
                out.freshness = s[1];
                out.events = s[2];
            }
        }
        return out;
    }
    let mut specs = vec![
        PanelSpec::content(8, n.device, 0),
        PanelSpec::content(3, n.collection, 2),
        PanelSpec::content(3, n.events, 1),
        PanelSpec::content(4, n.caps, 4).optional(),
        PanelSpec::content(4, n.writes, 3).optional(),
        PanelSpec::content(3, n.freshness, 3).optional(),
    ];
    if n.chart {
        specs.push(chart_spec);
    }
    let v = adapt::rows(area, &specs, 0);
    out.device = v[0];
    out.collection = v[1];
    out.events = v[2];
    out.caps = v[3];
    out.writes = v[4];
    out.freshness = v[5];
    out.chart = v.get(6).copied().flatten();
    out
}

/// The Device tab.
pub fn device(f: &mut Frame, area: Rect, app: &App) {
    let t = &app.theme;
    let Some(s) = &app.snap else {
        collecting(f, area, "DEVICE", t);
        return;
    };
    let caps = capability_rows(app, s);
    // The event panel is measured at the width it would get in the grid's
    // left column, or the full width when the panels stack.
    let event_w = if area.width >= GRID_W { 64 } else { area.width }.saturating_sub(4) as usize;
    let needs = DeviceNeeds {
        device: device_rows(app, s, area.width, t),
        caps: caps.len() as u16 + 3,
        writes: writes_lines(app, 48).len() as u16 + 2,
        collection: collection_lines(app, 60).len() as u16 + 2,
        freshness: freshness_rows(app).len() as u16 + 2,
        events: event_lines(app, event_w, 40).len() as u16 + 2,
        // The read-time panel keeps its place before the first read, so the
        // grid does not jump when reads arrive.
        chart: true,
    };
    let a = device_layout(area, &needs);
    if let Some(r) = a.device {
        device_panel(f, r, app, s);
    }
    if let Some(r) = a.caps {
        caps_panel(f, r, app, &caps);
    }
    if let Some(r) = a.writes {
        writes_panel(f, r, app);
    }
    if let Some(r) = a.collection {
        collection_panel(f, r, app);
    }
    if let Some(r) = a.freshness {
        freshness_panel(f, r, app);
    }
    if let Some(r) = a.events {
        events_panel(f, r, app);
    }
    if let Some(r) = a.chart {
        read_time_panel(f, r, app);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{Tab, READ_RING_CAP};
    use crate::theme::{GraphStyle, Theme};
    use crate::ui::render_to_string;

    fn app_with(snap: Snapshot) -> App {
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            crate::app::View::Full,
            100,
            1000,
        );
        app.on_snapshot(snap, 0);
        app.tab = Tab::Device;
        app
    }

    fn fixture() -> Snapshot {
        serde_json::from_str(include_str!("../../fixtures/sample-snapshot.json")).expect("fixture")
    }

    fn row_of<'a>(frame: &'a str, needle: &str) -> &'a str {
        frame
            .lines()
            .find(|l| l.contains(needle))
            .unwrap_or_else(|| panic!("no row holds {needle:?}:\n{frame}"))
    }

    /// The four blocks share one row on a wide terminal, stack two by two
    /// on a narrow one, and the endpoint table lists every row once it fits.
    #[test]
    fn device_tab_fills_wide_terminals() {
        let app = app_with(fixture());
        let wide = render_to_string(&app, 200, 55);
        let heads = row_of(&wide, "IDENTITY");
        for block in ["UPTIME", "CONNECTIVITY", "SIM"] {
            assert!(heads.contains(block), "{block} beside IDENTITY:\n{wide}");
        }
        assert!(
            !wide.contains("more endpoints"),
            "every endpoint fits:\n{wide}"
        );
        assert!(wide.contains("WRITES"), "{wide}");
        let narrow = render_to_string(&app, 80, 24);
        let heads = row_of(&narrow, "IDENTITY");
        assert!(heads.contains("UPTIME") && !heads.contains("CONNECTIVITY"));
        assert!(narrow.contains("COLLECTION"), "{narrow}");
        let mid = render_to_string(&app, 120, 36);
        assert!(mid.contains("EVENTS"), "events survive at 120x36:\n{mid}");
    }

    /// Before the first answered read the panel still draws its frame, its
    /// zero label and its axis, with every cell blank and no invented value.
    #[test]
    fn read_time_draws_its_frame_before_the_first_read() {
        let mut app = app_with(fixture());
        app.reads = Default::default();
        assert!(app.reads.read_durations(None).is_empty());
        let frame = render_to_string(&app, 200, 55);
        assert!(frame.contains("no read answered yet"), "{frame}");
        assert!(frame.contains("newest"), "the axis stands:\n{frame}");
        let head = frame
            .lines()
            .position(|l| l.contains("READ TIME"))
            .expect("panel");
        let x = frame.lines().nth(head).unwrap().find("READ TIME").unwrap();
        for line in frame.lines().skip(head + 1).take(4) {
            let cell: String = line.chars().skip(x).take(40).collect();
            assert!(
                !cell.chars().any(|c| ('\u{2581}'..='\u{2588}').contains(&c)),
                "no bar before a read: {line}"
            );
        }
    }

    /// The read-time ring keeps a fixed number of entries however long the
    /// run, and still counts every answered read.
    #[test]
    fn the_read_ring_is_bounded() {
        let mut app = app_with(fixture());
        for i in 0..1000u128 {
            let tier = if i.is_multiple_of(2) {
                Tier::Radio
            } else {
                Tier::Clients
            };
            app.reads.push(Some(tier), 100 + i % 7);
        }
        assert_eq!(app.reads.len(), READ_RING_CAP);
        assert_eq!(app.reads.answered(), 1000);
        assert_eq!(
            app.reads.read_durations(Some(Tier::Clients)).len(),
            READ_RING_CAP / 2
        );
        let frame = render_to_string(&app, 200, 55);
        assert!(frame.contains("1000 answered this run"), "{frame}");
        assert!(frame.contains("READ TIME"), "{frame}");
        assert!(row_of(&frame, "p50").contains("ms"), "{frame}");
    }

    /// A refused endpoint says so; a missing temperature is "no value",
    /// never a figure, and no load or heat reading is drawn at all.
    #[test]
    fn a_refusal_and_a_missing_value_are_named() {
        let mut snap = fixture();
        snap.unsupported = vec!["clients".into(), "quota".into()];
        snap.temperature = None;
        let app = app_with(snap);
        let frame = render_to_string(&app, 200, 55);
        assert!(
            row_of(&frame, "wlan/host-list").contains("refused"),
            "{frame}"
        );
        assert!(
            row_of(&frame, "month_statistics").contains("refused"),
            "{frame}"
        );
        assert!(row_of(&frame, "device/temperature").contains("no value"));
        for word in ["°C", "CPU", "RAM", "memory"] {
            assert!(!frame.contains(word), "{word} has no source:\n{frame}");
        }
    }

    /// The collection panel speaks about routwatch's reads, not the router:
    /// a logged error is counted there and the router state stays as read.
    #[test]
    fn collection_errors_are_not_router_health() {
        let mut app = app_with(fixture());
        app.on_error("timed out".into());
        let frame = render_to_string(&app, 120, 36);
        assert!(
            row_of(&frame, "errors").contains("1 logged this run"),
            "{frame}"
        );
        assert!(row_of(&frame, "status").contains("connected"), "{frame}");
    }
}
