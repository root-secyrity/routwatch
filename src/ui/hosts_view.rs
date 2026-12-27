//! The Clients tab: the Wi-Fi list and the cable list as one table, the
//! device under the cursor in an inspector, and what this run has seen of the
//! devices over its client reads. The panels are sized by
//! [`adapt::fit_panels`], so a larger terminal shows more rows instead of
//! blank space, and a small one keeps the table and the inspector.
//!
//! The router sends no per-client traffic, signal or uptime, so none is
//! drawn. A device is one row per MAC across both documents; a row without a
//! MAC stays its own row, because two of them cannot be told apart.

use crate::app::{wifi_band, App, ClientFilter, SortKey, WifiBand};
use crate::model::{Client, Snapshot, WiredHost};
use crate::theme::Theme;
use crate::ui::adapt::{self, PanelSpec};
use crate::ui::tabs::{collecting, panel, truncate};
use crate::ui::widgets::{dur, pad, width_of};
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Padding, Paragraph};
use ratatui::Frame;

/// Columns at which the inspector and the activity column sit beside the list.
const SIDE_W: u16 = 150;
/// Columns at which the inspector shares its row with the activity panels.
const LOW_ROW_W: u16 = 90;
/// Width of one name · IP · MAC group in the known-hosts panel, gap included.
const KNOWN_GROUP_W: usize = 50;

/// One device of the source documents.
#[derive(Debug, Clone, Copy)]
pub enum HostKind<'a> {
    Wifi(&'a Client),
    Wired(&'a WiredHost),
}

/// One row of the Clients table.
#[derive(Debug, Clone, Copy)]
pub struct HostRow<'a> {
    pub kind: HostKind<'a>,
}

impl<'a> HostRow<'a> {
    pub fn name(&self) -> Option<&'a str> {
        match self.kind {
            HostKind::Wifi(c) => c.name.as_deref(),
            HostKind::Wired(h) => h.name.as_deref(),
        }
    }

    pub fn ip(&self) -> Option<&'a str> {
        match self.kind {
            HostKind::Wifi(c) => c.ip.as_deref(),
            HostKind::Wired(h) => h.ip.as_deref(),
        }
    }

    pub fn mac(&self) -> Option<&'a str> {
        match self.kind {
            HostKind::Wifi(c) => c.mac.as_deref(),
            HostKind::Wired(h) => h.mac.as_deref(),
        }
        .map(str::trim)
        .filter(|m| !m.is_empty())
    }

    pub fn is_wifi(&self) -> bool {
        matches!(self.kind, HostKind::Wifi(_))
    }

    /// What the cursor pins: the MAC, else the IP within its own list.
    pub fn key(&self) -> Option<String> {
        row_key(self.mac(), self.ip(), self.is_wifi())
    }

    fn label(&self) -> String {
        self.name()
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .unwrap_or("(unnamed)")
            .to_string()
    }

    /// The Wi-Fi band, or none for a cable row.
    pub(crate) fn band(&self) -> Option<WifiBand> {
        match self.kind {
            HostKind::Wifi(c) => Some(wifi_band(c.freq.as_deref())),
            HostKind::Wired(_) => None,
        }
    }

    fn matches(&self, filter: ClientFilter, query: &str) -> bool {
        let kept = match filter {
            ClientFilter::All => true,
            ClientFilter::Wifi => self.is_wifi(),
            ClientFilter::Cable => !self.is_wifi(),
            ClientFilter::Only5 => self.band() == Some(WifiBand::Ghz5),
            ClientFilter::Only24 => self.band() == Some(WifiBand::Ghz24),
        };
        if !kept {
            return false;
        }
        let q = query.trim().to_lowercase();
        q.is_empty()
            || [self.name(), self.ip(), self.mac()]
                .into_iter()
                .flatten()
                .any(|v| v.to_lowercase().contains(&q))
    }
}

/// The key a row is pinned by: its MAC in lower case, else its list and its
/// IP. Two rows without a MAC are never one device, so a Wi-Fi row and a cable
/// row that report the same IP keep two keys.
pub fn row_key(mac: Option<&str>, ip: Option<&str>, wifi: bool) -> Option<String> {
    crate::app::mac_key(mac).or_else(|| {
        let list = if wifi { "wifi" } else { "lan" };
        ip.map(str::trim)
            .filter(|ip| !ip.is_empty())
            .map(|ip| format!("{list}:ip:{ip}"))
    })
}

/// The router's known devices that no device list names now: the panel's
/// rows and the list viewer's, in the router's order.
pub fn known_hosts(app: &App) -> Vec<&crate::model::KnownHost> {
    let Some(snap) = &app.snap else {
        return Vec::new();
    };
    let present: std::collections::HashSet<String> = all_host_rows(app)
        .iter()
        .filter_map(|r| crate::app::mac_key(r.mac()))
        .collect();
    snap.known_hosts
        .iter()
        .flatten()
        .filter(|k| crate::app::mac_key(k.mac.as_deref()).is_none_or(|m| !present.contains(&m)))
        .collect()
}

/// Every device of the snapshot, one row per MAC: the Wi-Fi list in the
/// display order, then the cable list in the same sort where it applies. A
/// MAC both documents list is the Wi-Fi row, so the count matches the one the
/// Network and Dashboard tabs print.
pub fn all_host_rows(app: &App) -> Vec<HostRow<'_>> {
    let Some(s) = &app.snap else {
        return Vec::new();
    };
    let mut seen = std::collections::HashSet::new();
    let mut rows = Vec::new();
    let mut keep = |row: HostRow<'_>| match crate::app::mac_key(row.mac()) {
        Some(mac) => seen.insert(mac),
        None => true,
    };
    for c in app.sorted_clients() {
        let row = HostRow {
            kind: HostKind::Wifi(c),
        };
        if keep(row) {
            rows.push(row);
        }
    }
    let mut wired: Vec<&WiredHost> = s.wired_hosts.iter().flatten().collect();
    match app.client_sort {
        SortKey::Name => wired.sort_by_cached_key(|h| {
            let name = h.name.as_deref().unwrap_or_default().to_lowercase();
            (name.is_empty(), name)
        }),
        SortKey::Ip => wired.sort_by_key(|h| crate::app::ip_key(h.ip.as_deref().unwrap_or(""))),
        // The cable list carries no band and no connected time.
        SortKey::Band | SortKey::Time => {}
    }
    for h in wired {
        let row = HostRow {
            kind: HostKind::Wired(h),
        };
        if keep(row) {
            rows.push(row);
        }
    }
    rows
}

/// The rows the table draws: [`all_host_rows`] narrowed by the filter and the
/// search.
pub fn host_rows(app: &App) -> Vec<HostRow<'_>> {
    all_host_rows(app)
        .into_iter()
        .filter(|r| r.matches(app.client_filter, &app.client_query))
        .collect()
}

/// The rows the dashboard lists: every device under the dashboard's band
/// filter, which keeps the Wi-Fi rows of one band and so leaves cable rows
/// out.
pub fn dash_rows(app: &App) -> Vec<HostRow<'_>> {
    dash_rows_of(app, &all_host_rows(app))
}

/// [`dash_rows`] taken from rows already built, so a frame builds them once.
pub(crate) fn dash_rows_of<'a>(app: &App, all: &[HostRow<'a>]) -> Vec<HostRow<'a>> {
    all.iter()
        .copied()
        .filter(|r| match app.dash_filter {
            crate::app::DashFilter::All => true,
            _ => matches!(r.kind, HostKind::Wifi(c) if app.dash_filter.matches(c)),
        })
        .collect()
}

/// The column header and the rows of a device table `width` cells wide,
/// scrolled so the selected row stays among the `visible` drawn.
pub(crate) fn table_lines(
    app: &App,
    rows: &[HostRow],
    sel: Option<usize>,
    width: usize,
    visible: usize,
) -> Vec<Line<'static>> {
    let t = &app.theme;
    let longest = rows.iter().map(|r| width_of(&r.label())).max().unwrap_or(4);
    let ip = rows
        .iter()
        .map(|r| width_of(r.ip().unwrap_or("-")))
        .max()
        .unwrap_or(2);
    let cols = Columns::fit(width, longest, ip);
    let mut lines = vec![Line::from(Span::styled(
        truncate(&cols.header(), width),
        Style::default().fg(t.dim),
    ))];
    let visible = visible.saturating_sub(1);
    let offset = match sel {
        Some(i) if visible > 0 && i >= visible => i + 1 - visible,
        _ => 0,
    };
    for (i, row) in rows.iter().enumerate().skip(offset).take(visible) {
        let selected = Some(i) == sel;
        let style = if selected {
            Style::default()
                .bg(t.selected)
                .fg(t.fg)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(t.fg)
        };
        lines.push(Line::from(Span::styled(
            truncate(&row_text(app, row, &cols, selected), width),
            style,
        )));
    }
    lines
}

/// The panel rectangles of one frame; `None` is a panel the frame had no room
/// for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct ClientAreas {
    pub devices: Option<Rect>,
    pub inspect: Option<Rect>,
    pub activity: Option<Rect>,
    pub presence: Option<Rect>,
    pub known: Option<Rect>,
}

/// Rows each panel needs to show all of its content, borders included.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct ClientNeeds {
    pub devices: u16,
    pub inspect: u16,
    pub activity: u16,
    pub presence: u16,
    /// Known, not connected hosts; their rows depend on the panel's width.
    pub known: usize,
}

/// How many name · IP · MAC groups fit beside each other in `width` cells of
/// text.
fn known_groups(width: usize) -> usize {
    ((width + 2) / KNOWN_GROUP_W).max(1)
}

/// Rows the known-hosts panel needs at `width` columns, borders included.
fn known_need(n: usize, width: u16) -> u16 {
    if n == 0 {
        return 0;
    }
    let groups = known_groups(width.saturating_sub(4) as usize);
    (n.div_ceil(groups) as u16).saturating_add(3)
}

fn opt_content(min: u16, need: u16, prio: u8) -> PanelSpec {
    PanelSpec::content(min, need.max(1), prio).optional()
}

pub(crate) fn clients_layout(area: Rect, n: ClientNeeds) -> ClientAreas {
    let mut out = ClientAreas::default();
    if area.height == 0 || area.width == 0 {
        return out;
    }
    let presence = || (n.presence > 0).then(|| opt_content(4, n.presence, 2));
    let known = |w: u16| (n.known > 0).then(|| opt_content(4, known_need(n.known, w), 4));
    if area.width >= SIDE_W {
        let right_w = (area.width / 3).clamp(46, 72);
        let [left_area, right_area] = {
            let fit = adapt::fit_panels(
                area.width,
                &[
                    PanelSpec {
                        min: area.width.saturating_sub(right_w + 1),
                        pref: area.width.saturating_sub(right_w + 1),
                        max: None,
                        grow: 1,
                        prio: 0,
                        optional: false,
                    },
                    PanelSpec::fixed(right_w),
                ],
                1,
            );
            let cols = adapt::place(area, ratatui::layout::Direction::Horizontal, &fit, 1);
            [cols[0], cols[1]]
        };
        if let Some(left) = left_area {
            let mut specs = vec![PanelSpec {
                min: 5.min(n.devices),
                pref: n.devices,
                max: Some(n.devices),
                grow: 0,
                prio: 0,
                optional: false,
            }];
            let mut slots = vec![0u8];
            if let Some(p) = presence() {
                specs.push(p);
                slots.push(3);
            }
            if let Some(k) = known(left.width) {
                specs.push(k);
                slots.push(4);
            }
            assign(&mut out, &slots, &adapt::rows(left, &specs, 0));
        }
        if let Some(right) = right_area {
            let specs = [
                PanelSpec::content(6, n.inspect, 0),
                opt_content(3, n.activity, 1),
            ];
            assign(&mut out, &[1, 2], &adapt::rows(right, &specs, 0));
        }
        return out;
    }
    // The list keeps the rows the panels under it do not need, so a long
    // list scrolls instead of pushing the inspector off the frame.
    let devices = PanelSpec {
        min: 5.min(n.devices),
        pref: n.devices.min(area.height.saturating_sub(12).max(5)),
        max: Some(n.devices),
        grow: 2,
        prio: 0,
        optional: false,
    };
    if area.width >= LOW_ROW_W {
        let aside = n.activity + n.presence;
        let low_need = n.inspect.max(aside);
        let mut specs = vec![devices, PanelSpec::content(6, low_need, 1)];
        let mut slots = vec![0u8, 9];
        if let Some(k) = known(area.width) {
            specs.push(k);
            slots.push(4);
        }
        let rects = adapt::rows(area, &specs, 0);
        assign(&mut out, &slots, &rects);
        let low = slots
            .iter()
            .position(|&s| s == 9)
            .and_then(|i| rects.get(i).copied().flatten());
        if let Some(low) = low {
            let cols = adapt::cols(
                low,
                &[
                    PanelSpec {
                        min: 46,
                        pref: 60,
                        max: Some(60),
                        grow: 0,
                        prio: 0,
                        optional: false,
                    },
                    PanelSpec {
                        min: 30,
                        pref: 30,
                        max: None,
                        grow: 1,
                        prio: 2,
                        optional: true,
                    },
                ],
                1,
            );
            out.inspect = cols[0];
            if let Some(side) = cols[1] {
                let mut specs = vec![PanelSpec::content(3, n.activity, 1)];
                let mut slots = vec![2u8];
                if let Some(p) = presence() {
                    specs.push(p);
                    slots.push(3);
                }
                assign(&mut out, &slots, &adapt::rows(side, &specs, 0));
            }
        }
        return out;
    }
    let mut specs = vec![devices, PanelSpec::content(5, n.inspect, 1)];
    let mut slots = vec![0u8, 1];
    specs.push(opt_content(3, n.activity, 3));
    slots.push(2);
    if let Some(p) = presence() {
        specs.push(PanelSpec { prio: 4, ..p });
        slots.push(3);
    }
    if let Some(k) = known(area.width) {
        specs.push(PanelSpec { prio: 5, ..k });
        slots.push(4);
    }
    assign(&mut out, &slots, &adapt::rows(area, &specs, 0));
    out
}

fn assign(out: &mut ClientAreas, slots: &[u8], rects: &[Option<Rect>]) {
    for (slot, rect) in slots.iter().zip(rects) {
        match slot {
            0 => out.devices = *rect,
            1 => out.inspect = *rect,
            2 => out.activity = *rect,
            3 => out.presence = *rect,
            4 => out.known = *rect,
            _ => {}
        }
    }
}

/// A panel whose text keeps one blank cell from each border.
fn boxed(title: String, t: &Theme) -> Block<'static> {
    panel(title, t).padding(Padding::horizontal(1))
}

/// `s` in a column of exactly `w` cells whose last cell is the separator:
/// the text is cut with an ellipsis to `w - 1` cells by display width, so a
/// long or wide name can never run into the column after it.
fn cell(s: &str, w: usize) -> String {
    pad(&truncate(s, w.saturating_sub(1)), w)
}

/// `s` cut and right-aligned in exactly `w` cells.
fn rcell(s: &str, w: usize) -> String {
    let s = truncate(s, w);
    format!("{}{s}", " ".repeat(w.saturating_sub(width_of(&s))))
}

fn clock(unix: u64) -> String {
    let (_, _, _, hh, mm, ss) = crate::signal_history::local_parts(unix);
    format!("{hh:02}:{mm:02}:{ss:02}")
}

/// First and last listing as text: a clock time when both fall on the same
/// local day, a date and a time when they do not, so a run across midnight
/// never prints a last listing that reads earlier than the first.
fn stamps(first: u64, last: u64) -> (String, String) {
    let (fy, fm, fd, ..) = crate::signal_history::local_parts(first);
    let (ly, lm, ld, ..) = crate::signal_history::local_parts(last);
    if (fy, fm, fd) == (ly, lm, ld) {
        (clock(first), clock(last))
    } else {
        let dated = |u: u64, (y, m, d): (i64, u32, u32)| format!("{y}-{m:02}-{d:02} {}", clock(u));
        (dated(first, (fy, fm, fd)), dated(last, (ly, lm, ld)))
    }
}

/// How often the worker reads the client lists, from the scheduler itself.
fn clients_cadence(app: &App) -> String {
    let d = crate::worker::tier_cadence(crate::worker::Tier::Clients, app.refresh_ms);
    let ms = d.as_millis();
    if ms.is_multiple_of(1000) {
        format!("{} s", ms / 1000)
    } else {
        format!("{:.1} s", ms as f64 / 1000.0)
    }
}

/// The table columns a width can hold. The name takes what the fixed columns
/// leave, between 10 and 26 cells; the optional columns leave in the order
/// seen, source, connected, MAC. Without a source column the connected one
/// carries a cable host's address source: a Wi-Fi row has no source and a
/// cable row no connected time, so one column holds both without a guess.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Columns {
    name: usize,
    ip: usize,
    connected: bool,
    source: bool,
    mac: bool,
    seen: bool,
}

const COL_VIA: usize = 6;
const COL_LINK: usize = 10;
const COL_CONNECTED: usize = 10;
const COL_SOURCE: usize = 7;
const COL_MAC: usize = 18;
const COL_SEEN: usize = 12;

impl Columns {
    /// `longest` and `ip` are the widest name and address of the rows drawn.
    fn fit(width: usize, longest: usize, ip: usize) -> Self {
        let mut c = Columns {
            name: 0,
            ip: ip.max(2) + 1,
            connected: true,
            source: true,
            mac: true,
            seen: true,
        };
        // The marker and the blank after the name.
        let fixed = |c: &Columns| {
            3 + COL_VIA
                + c.ip
                + COL_LINK
                + if c.connected { COL_CONNECTED } else { 0 }
                + if c.source { COL_SOURCE } else { 0 }
                + if c.mac { COL_MAC } else { 0 }
                + if c.seen { COL_SEEN } else { 0 }
        };
        for drop in 0..4 {
            if fixed(&c) + 10 <= width {
                break;
            }
            match drop {
                0 => c.seen = false,
                1 => c.source = false,
                2 => c.connected = false,
                _ => c.mac = false,
            }
        }
        c.name = width
            .saturating_sub(fixed(&c))
            .min(longest.clamp(10, 26))
            .max(4);
        c
    }

    fn header(&self) -> String {
        let mut s = format!(
            "  {}{}{}{}",
            cell("name", self.name + 1),
            cell("via", COL_VIA),
            cell("ip", self.ip),
            cell("band/link", COL_LINK),
        );
        if self.connected {
            let label = if self.source {
                "connected"
            } else {
                "conn/addr"
            };
            s += &format!("{} ", rcell(label, COL_CONNECTED - 1));
        }
        if self.source {
            s += &cell("source", COL_SOURCE);
        }
        if self.mac {
            s += &cell("mac", COL_MAC);
        }
        if self.seen {
            s += &cell("seen", COL_SEEN);
        }
        s
    }
}

pub fn clients(f: &mut Frame, area: Rect, app: &App) {
    let t = &app.theme;
    let Some(snap) = &app.snap else {
        collecting(f, area, "DEVICES", t);
        return;
    };
    let all = all_host_rows(app);
    let rows: Vec<HostRow> = all
        .iter()
        .copied()
        .filter(|r| r.matches(app.client_filter, &app.client_query))
        .collect();
    let sel = app.selected_host(&rows);
    let picked = sel.and_then(|i| rows.get(i).copied());
    let known = known_hosts(app);
    let inspect = picked.map_or_else(
        || {
            vec![Line::from(Span::styled(
                "no device selected",
                Style::default().fg(t.dim),
            ))]
        },
        |row| inspect_lines(app, row, t),
    );
    let presence = presence_rows(app, &rows);
    let activity_n = app.client_events.len().max(1) as u16;
    let needs = ClientNeeds {
        devices: rows.len().max(1) as u16 + 4,
        inspect: inspect.len() as u16 + 2,
        activity: activity_n + 2,
        presence: if presence.is_empty() {
            0
        } else {
            // Header, legend, a blank row between devices, and the border.
            presence.len() as u16 * 2 + 3
        },
        known: known.len(),
    };
    let areas = clients_layout(area, needs);
    if let Some(a) = areas.devices {
        devices_panel(f, a, app, snap, &all, &rows, sel);
    }
    if let Some(a) = areas.inspect {
        let title = picked.map_or_else(
            || "INSPECT".to_string(),
            |r| format!("INSPECT · {}", r.label()),
        );
        // The border keeps its corners and the title its padding: the name is
        // cut by display width with an ellipsis instead of at the frame.
        let title = truncate(&title, a.width.saturating_sub(4) as usize);
        let room = a.width.saturating_sub(4) as usize;
        let inspect: Vec<Line> = inspect.into_iter().map(|l| fit_line(l, room)).collect();
        f.render_widget(Paragraph::new(inspect).block(boxed(title, t)), a);
    }
    if let Some(a) = areas.activity {
        activity_panel(f, a, app);
    }
    if let Some(a) = areas.presence {
        presence_panel(f, a, app, &presence);
    }
    if let Some(a) = areas.known {
        known_panel(f, a, app, &known);
    }
}

/// What the device lists hold, counted once for every summary that prints
/// them. A list the firmware does not expose, or one not read yet, is said
/// so in words: a 0 there would claim an empty list nobody saw.
pub(crate) struct Tally {
    pub wifi: usize,
    pub lan: usize,
    pub ghz5: usize,
    pub ghz24: usize,
    pub other: usize,
    pub unknown: usize,
    wifi_hidden: bool,
    lan_hidden: bool,
    lan_read: bool,
    wifi_missing: bool,
    lan_missing: bool,
}

impl Tally {
    pub(crate) fn of(s: &Snapshot, all: &[HostRow]) -> Tally {
        let mut t = Tally {
            wifi: 0,
            lan: 0,
            ghz5: 0,
            ghz24: 0,
            other: 0,
            unknown: 0,
            wifi_hidden: s.unsupported.iter().any(|id| id == "clients"),
            lan_hidden: s.unsupported.iter().any(|id| id == "wired"),
            lan_read: s.wired_hosts.is_some(),
            wifi_missing: s.client_source("clients") == crate::model::ClientSource::Missing,
            lan_missing: s.client_source("wired") == crate::model::ClientSource::Missing,
        };
        for r in all {
            match r.band() {
                None => t.lan += 1,
                Some(band) => {
                    t.wifi += 1;
                    match band {
                        WifiBand::Ghz5 => t.ghz5 += 1,
                        WifiBand::Ghz24 => t.ghz24 += 1,
                        WifiBand::Other => t.other += 1,
                        WifiBand::Unknown => t.unknown += 1,
                    }
                }
            }
        }
        t
    }

    /// `Wi-Fi 3`, or why there is no count.
    pub(crate) fn wifi_word(&self) -> String {
        match (self.wifi_hidden, self.wifi_missing) {
            (true, _) => "Wi-Fi not exposed".to_string(),
            (false, true) if self.wifi == 0 => "Wi-Fi not read".to_string(),
            (false, true) => format!("Wi-Fi {} held", self.wifi),
            (false, false) => format!("Wi-Fi {}", self.wifi),
        }
    }

    /// `LAN 2`, or why there is no count.
    pub(crate) fn lan_word(&self) -> String {
        match (self.lan_hidden, self.lan_read) {
            (true, _) => "LAN not exposed".to_string(),
            (false, true) if self.lan_missing => format!("LAN {} held", self.lan),
            (false, true) => format!("LAN {}", self.lan),
            (false, false) => "LAN not read".to_string(),
        }
    }

    /// The Wi-Fi count split by band, each client in exactly one part.
    pub(crate) fn wifi_bands(&self) -> String {
        if self.wifi_hidden {
            return "Wi-Fi not exposed by this firmware".to_string();
        }
        if self.wifi_missing && self.wifi == 0 {
            return "Wi-Fi not read".to_string();
        }
        let mut parts = vec![
            format!("5 GHz {}", self.ghz5),
            format!("2.4 GHz {}", self.ghz24),
        ];
        if self.other > 0 {
            parts.push(format!("other {}", self.other));
        }
        if self.unknown > 0 {
            parts.push(format!("band not sent {}", self.unknown));
        }
        let held = if self.wifi_missing { " held" } else { "" };
        format!("Wi-Fi {}{held} ({})", self.wifi, parts.join(" · "))
    }
}

fn devices_panel(
    f: &mut Frame,
    area: Rect,
    app: &App,
    s: &Snapshot,
    all: &[HostRow],
    rows: &[HostRow],
    sel: Option<usize>,
) {
    let t = &app.theme;
    let w = area.width.saturating_sub(4) as usize;
    let tally = Tally::of(s, all);
    let wired = if tally.lan_hidden {
        "LAN not exposed by this firmware".to_string()
    } else {
        tally.lan_word()
    };
    let mut summary = format!("{} devices · {} · {wired}", all.len(), tally.wifi_bands());
    if rows.len() != all.len() {
        summary += &format!(" · showing {}", rows.len());
    }
    if app.client_filter != ClientFilter::All {
        summary += &format!(" · filter {}", app.client_filter.name());
    }
    if !app.client_query.is_empty() {
        summary += &format!(" · search \"{}\"", app.client_query);
    }
    summary += &format!(" · sort {}", app.client_sort.name());
    // The search field takes the summary's line while it is open.
    let searching = app
        .input
        .as_ref()
        .is_some_and(|i| i.kind == crate::app::InputKind::ClientSearch);
    let mut lines = vec![if searching {
        crate::ui::dialog::field_line(app, w, "")
    } else {
        Line::from(Span::styled(
            truncate(&summary, w),
            Style::default().fg(t.fg),
        ))
    }];
    lines.extend(table_lines(
        app,
        rows,
        sel,
        w,
        area.height.saturating_sub(3) as usize,
    ));
    if rows.is_empty() {
        let why = if all.is_empty() {
            "no device in the lists the router sent"
        } else {
            "no device matches · Esc clears the search and the filter"
        };
        lines.push(Line::from(Span::styled(why, Style::default().fg(t.dim))));
    }
    // The list the keys act on carries the thick border.
    let block = boxed(
        format!(
            "DEVICES · Wi-Fi and cable in one list · read every {}",
            clients_cadence(app)
        ),
        t,
    )
    .border_type(BorderType::Thick);
    f.render_widget(Paragraph::new(lines).block(block), area);
}

fn row_text(app: &App, row: &HostRow, c: &Columns, selected: bool) -> String {
    let via = if row.is_wifi() { "Wi-Fi" } else { "LAN" };
    let link = match row.kind {
        HostKind::Wifi(cl) => cl.freq.clone().unwrap_or_else(|| "-".into()),
        HostKind::Wired(h) => h
            .speed_mbps
            .map_or_else(|| "-".into(), |m| format!("{m} Mb/s")),
    };
    let mut s = format!(
        "{} {}{}{}{}",
        if selected { "▶" } else { " " },
        cell(&row.label(), c.name + 1),
        cell(via, COL_VIA),
        cell(row.ip().unwrap_or("-"), c.ip),
        cell(&link, COL_LINK),
    );
    if c.connected {
        let connected = match row.kind {
            HostKind::Wifi(cl) => dur(cl.associated_secs),
            HostKind::Wired(h) if !c.source => address_source(h),
            HostKind::Wired(_) => "-".into(),
        };
        s += &format!("{} ", rcell(&connected, COL_CONNECTED - 1));
    }
    if c.source {
        let source = match row.kind {
            HostKind::Wired(h) => address_source(h),
            HostKind::Wifi(_) => "-".into(),
        };
        s += &cell(&source, COL_SOURCE);
    }
    if c.mac {
        s += &cell(row.mac().unwrap_or("-"), COL_MAC);
    }
    if c.seen {
        let seen = crate::app::mac_key(row.mac())
            .and_then(|k| app.client_seen.get(&k))
            // Listed over answered: a read that could not tell is in neither.
            .map_or_else(
                || "-".into(),
                |v| format!("{}/{} reads", v.listed, v.listed + v.absent),
            );
        s += &cell(&seen, COL_SEEN);
    }
    s
}

fn address_source(h: &WiredHost) -> String {
    match h.address_source.as_deref() {
        Some(v) if v.eq_ignore_ascii_case("static") => "static".into(),
        Some(v) if v.eq_ignore_ascii_case("dhcp") => "DHCP".into(),
        Some(v) if !v.trim().is_empty() => v.to_string(),
        _ => "-".into(),
    }
}

/// `line` cut to `room` cells with `…` as its last cell, each span keeping its
/// style: a value the column cannot hold says so instead of stopping at the
/// border.
fn fit_line(line: Line<'static>, room: usize) -> Line<'static> {
    if line.width() <= room {
        return line;
    }
    let mut left = room;
    let mut spans = Vec::new();
    for span in line.spans {
        if left == 0 {
            break;
        }
        let w = width_of(&span.content);
        if w < left {
            left -= w;
            spans.push(span);
        } else {
            spans.push(Span::styled(truncate(&span.content, left), span.style));
            left = 0;
        }
    }
    Line::from(spans).style(line.style)
}

fn inspect_lines(app: &App, row: HostRow, t: &Theme) -> Vec<Line<'static>> {
    let kv = |label: &str, value: String| Line::from(format!("{} {value}", pad(label, 9)));
    let dim = |label: &str, value: String| {
        Line::from(Span::styled(
            format!("{} {value}", pad(label, 9)),
            Style::default().fg(t.dim),
        ))
    };
    let mut lines = Vec::new();
    match row.kind {
        HostKind::Wifi(c) => {
            // Every field the client list carries, once; the name is the title.
            for (label, value) in crate::client_detail::rows(c) {
                match label {
                    "name" => {}
                    "mac" if row.mac().is_some() => {
                        lines.push(kv("mac", format!("{value} · c copies")))
                    }
                    "connected" => lines.push(kv("connected", format!("{value} · router"))),
                    _ => lines.push(kv(label, value)),
                }
            }
        }
        HostKind::Wired(h) => {
            lines.push(kv(
                "ip",
                format!(
                    "{} · {}",
                    crate::client_detail::word(&h.ip),
                    address_source(h)
                ),
            ));
            lines.push(kv(
                "mac",
                match row.mac() {
                    Some(m) => format!("{m} · c copies"),
                    None => crate::client_detail::word(&None),
                },
            ));
            lines.push(kv(
                "link",
                h.speed_mbps.map_or_else(
                    || "not reported".into(),
                    |m| format!("{m} Mb/s port speed, not traffic"),
                ),
            ));
            lines.push(dim("connected", "not sent for cable hosts".into()));
        }
    }
    let age = match app.age_for(crate::worker::Tier::Clients) {
        Some(age) => format!(
            "{} ago · every {}",
            crate::client_detail::age_word(age),
            clients_cadence(app)
        ),
        None if app.replaying() => "not recorded".into(),
        None => "not read yet".into(),
    };
    lines.push(dim("read", age));
    match crate::app::mac_key(row.mac()).and_then(|k| app.client_seen.get(&k)) {
        Some(seen) => {
            lines.push(kv(
                "seen",
                format!(
                    "{}/{} answered client reads",
                    seen.listed,
                    seen.listed + seen.absent
                ),
            ));
            let (first, last) = stamps(seen.first_at, seen.last_at);
            lines.push(kv("first", first));
            lines.push(kv("last", last));
            if seen.changes > 0 {
                lines.push(kv(
                    "changes",
                    format!("{} IP change(s) this run", seen.changes),
                ));
            }
            lines.push(dim(
                "identity",
                "MAC · a phone may use a random one per network".into(),
            ));
        }
        None if row.mac().is_none() => {
            lines.push(dim(
                "identity",
                "no MAC sent · this row is its own device".into(),
            ));
        }
        None if app.replaying() => lines.push(dim("seen", "not recorded".into())),
        None => lines.push(dim("seen", "not in a client read yet".into())),
    }
    let not_sent: Vec<&str> = crate::client_detail::NOT_REPORTED
        .iter()
        .map(|v| v.trim_start_matches("per-client "))
        .collect();
    lines.push(Line::from(Span::styled(
        format!("{} per-client {}", pad("not sent", 9), not_sent.join(", ")),
        Style::default().fg(t.warn),
    )));
    lines
}

fn activity_panel(f: &mut Frame, area: Rect, app: &App) {
    let t = &app.theme;
    let w = area.width.saturating_sub(4) as usize;
    let mut lines = Vec::new();
    for e in &app.client_events {
        lines.push(Line::from(vec![
            Span::styled(format!("{} ", clock(e.at)), Style::default().fg(t.dim)),
            Span::styled(
                format!("{} ", pad(e.kind, 6)),
                Style::default().fg(match e.kind {
                    "left" => t.warn,
                    "joined" | "back" => t.ok,
                    _ => t.accent,
                }),
            ),
            Span::raw(truncate(&e.text, w.saturating_sub(16))),
        ]));
    }
    if lines.is_empty() {
        lines.push(Line::from(Span::styled(
            if app.replaying() {
                "client reads are not recorded"
            } else {
                "no client read yet"
            },
            Style::default().fg(t.dim),
        )));
    }
    let title = "ACTIVITY · this run".to_string();
    f.render_widget(Paragraph::new(lines).block(boxed(title, t)), area);
}

/// One presence row: the device, keyed by its MAC, and what each client
/// read since it was first listed said about it.
struct Presence {
    label: String,
    key: String,
    marks: u128,
    unknown: u128,
    reads: u32,
    listed: u32,
    absent: u32,
    last_at: u64,
    missed: u8,
    gone: bool,
}

impl Presence {
    fn of(label: String, key: &str, seen: &crate::app::ClientSeen) -> Self {
        Presence {
            label,
            key: key.to_string(),
            marks: seen.marks,
            unknown: seen.unknown,
            reads: seen.reads,
            listed: seen.listed,
            absent: seen.absent,
            last_at: seen.last_at,
            missed: seen.missed,
            gone: seen.gone,
        }
    }

    /// What read `bit` (0 = newest) said: listed, not listed, or unknown.
    fn at(&self, bit: usize) -> Mark {
        if self.unknown >> bit & 1 == 1 {
            Mark::Unknown
        } else if self.marks >> bit & 1 == 1 {
            Mark::Listed
        } else {
            Mark::Absent
        }
    }

    /// Listed reads over the reads that answered; unknown reads are not in
    /// the denominator, and none before the device was first listed are.
    fn percent(&self) -> Option<u32> {
        let valid = self.listed + self.absent;
        (valid > 0).then(|| (u64::from(self.listed) * 100 / u64::from(valid)) as u32)
    }

    fn state(&self) -> &'static str {
        if self.gone {
            "gone"
        } else if self.unknown & 1 == 1 {
            "unknown"
        } else if self.missed > 0 {
            "not listed"
        } else {
            "listed"
        }
    }
}

/// What one client read said about one device. Ordered by how much a cell
/// that folds several reads must keep it visible: an absence outranks an
/// unknown read, which outranks a listing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Mark {
    Listed,
    Unknown,
    Absent,
}

fn presence_rows(app: &App, rows: &[HostRow]) -> Vec<Presence> {
    let mut out = Vec::new();
    let mut taken = std::collections::HashSet::new();
    for row in rows {
        if let Some(key) = crate::app::mac_key(row.mac()) {
            if let Some(seen) = app.client_seen.get(&key) {
                out.push(Presence::of(row.label(), &key, seen));
                taken.insert(key);
            }
        }
    }
    // A device that left is no row of the lists any more; with no filter or
    // search it is still a row here, newest departure first.
    if app.client_filter == ClientFilter::All && app.client_query.is_empty() {
        let mut gone: Vec<_> = app
            .client_seen
            .iter()
            .filter(|(k, s)| s.gone && !taken.contains(*k))
            .collect();
        gone.sort_by_key(|(_, s)| std::cmp::Reverse(s.last_at));
        for (key, seen) in gone {
            let label = seen.name.clone().unwrap_or_else(|| "(unnamed)".into());
            out.push(Presence::of(label, key, seen));
        }
    }
    // Two devices may share a name; the MAC tail tells their rows apart.
    let mut names: std::collections::HashMap<String, usize> = Default::default();
    for p in &out {
        *names.entry(p.label.clone()).or_default() += 1;
    }
    for p in &mut out {
        if names[&p.label] > 1 {
            let tail: String = p
                .key
                .chars()
                .rev()
                .take(5)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            p.label = format!("{} {tail}", p.label);
        }
    }
    out
}

/// The legend under the strip, in the words `Presence::state` uses. The long
/// form explains each mark; a narrow panel gets the short one, which still
/// names all three marks rather than losing the last of them to a cut.
fn presence_legend(ascii: bool, w: usize) -> String {
    let (l, a) = if ascii { ('#', 'x') } else { ('■', '×') };
    let long =
        format!("{l} listed · {a} answered without it · ? unknown, read failed · blank none");
    if width_of(&long) <= w {
        return long;
    }
    format!("{l} listed · {a} not listed · ? unknown")
}

/// The presence title names both scopes: `pres` is a share of every answered
/// read this run, while the strip covers only the newest `strip` reads.
fn presence_scope(reads: u32, strip: usize, per: usize, w: usize) -> String {
    let plural = |n: usize| if n == 1 { "" } else { "s" };
    let window = if per > 1 {
        format!("1 cell = worst of {per} reads")
    } else {
        "1 cell = 1 read".to_string()
    };
    let full = format!(
        "PRESENCE · pres over {reads} read{} this run · strip last {strip} read{} · {window}",
        plural(reads as usize),
        plural(strip)
    );
    if width_of(&full) <= w {
        return full;
    }
    let short = format!("PRESENCE · pres: this run · strip: last {strip}");
    for t in [format!("{short} · {window}"), short] {
        if width_of(&t) <= w {
            return t;
        }
    }
    truncate(&format!("PRESENCE · strip last {strip}"), w)
}

/// Width of the figures beside the timeline: SEEN, MISS, PRES, LAST, STATE.
const PRESENCE_FIGS_W: usize = 5 + 5 + 6 + 2 + 10 + 10;

/// The timeline of one device over `slots` cells, newest at the right. Each
/// cell is a glyph and a gap, so reads stay apart. With more reads than
/// cells, one cell folds `per` reads and shows the worst of them, so a single
/// absence or unknown read inside a run of listings is never voted away.
fn presence_marks(
    p: &Presence,
    slots: usize,
    per: usize,
    ascii: bool,
    t: &Theme,
) -> Vec<Span<'static>> {
    let history = (p.reads as usize).min(128);
    let used = history.div_ceil(per).min(slots);
    let mut spans = vec![Span::raw("  ".repeat(slots - used))];
    for slot in (0..used).rev() {
        let lo = slot * per;
        let hi = ((slot + 1) * per).min(history);
        let mark = (lo..hi).map(|b| p.at(b)).max().unwrap_or(Mark::Listed);
        let (glyph, colour) = match (mark, ascii) {
            (Mark::Listed, false) => ('■', t.ok),
            (Mark::Listed, true) => ('#', t.ok),
            (Mark::Absent, false) => ('×', t.warn),
            (Mark::Absent, true) => ('x', t.warn),
            (Mark::Unknown, _) => ('?', t.dim),
        };
        spans.push(Span::styled(
            format!("{glyph} "),
            Style::default().fg(colour),
        ));
    }
    spans
}

fn presence_panel(f: &mut Frame, area: Rect, app: &App, rows: &[Presence]) {
    let t = &app.theme;
    let ascii = app.graph.is_ascii();
    let w = area.width.saturating_sub(4) as usize;
    let inner_h = area.height.saturating_sub(2) as usize;
    let name_w = 17.min(w / 3);
    // The figures leave before the timeline drops under eight cells.
    let figs = w >= name_w + PRESENCE_FIGS_W + 16;
    let pct_w = if figs { 0 } else { 6 };
    let room = w.saturating_sub(name_w + pct_w + if figs { PRESENCE_FIGS_W } else { 0 });
    let slots = (room / 2).max(1);
    let longest = rows
        .iter()
        .map(|p| (p.reads as usize).min(128))
        .max()
        .unwrap_or(0);
    let per = longest.div_ceil(slots).max(1);
    // Header and legend take two rows; a blank row between devices when the
    // panel has room for it.
    let spaced = inner_h > rows.len() * 2;
    let mut lines = Vec::new();
    let mut head = cell("client", name_w) + &pad("presence history", slots * 2);
    if figs {
        head += &format!(
            "{:>5}{:>5}{:>6}  {:<10}{:<10}",
            "seen", "miss", "pres", "last", "state"
        );
    } else {
        head += &format!("{:>6}", "pres");
    }
    lines.push(Line::from(Span::styled(
        truncate(&head, w),
        Style::default().fg(t.dim),
    )));
    for (i, p) in rows.iter().enumerate() {
        if spaced && i > 0 {
            lines.push(Line::from(""));
        }
        let mut spans = vec![Span::raw(cell(&p.label, name_w))];
        spans.extend(presence_marks(p, slots, per, ascii, t));
        let pct = p
            .percent()
            .map_or_else(|| "n/a".to_string(), |v| format!("{v}%"));
        if figs {
            let state_colour = match p.state() {
                "listed" => t.ok,
                "unknown" => t.dim,
                _ => t.warn,
            };
            spans.push(Span::raw(format!(
                "{:>5}{:>5}{:>6}  {:<10}",
                p.listed,
                p.absent,
                pct,
                clock(p.last_at)
            )));
            spans.push(Span::styled(
                format!("{:<10}", p.state()),
                Style::default().fg(state_colour),
            ));
        } else {
            spans.push(Span::raw(format!("{pct:>6}")));
        }
        lines.push(fit_line(Line::from(spans), w));
    }
    lines.push(Line::from(Span::styled(
        truncate(&presence_legend(ascii, w), w),
        Style::default().fg(t.dim),
    )));
    let title = presence_scope(app.client_reads, longest.min(slots * per), per, w);
    f.render_widget(Paragraph::new(lines).block(boxed(title, t)), area);
}

fn known_panel(f: &mut Frame, area: Rect, app: &App, known: &[&crate::model::KnownHost]) {
    let t = &app.theme;
    let w = area.width.saturating_sub(4) as usize;
    let groups = known_groups(w);
    let rows = area.height.saturating_sub(3) as usize;
    let shown = known.len().min(rows * groups);
    let group = |name: &str, ip: &str, mac: &str| {
        format!(
            "{}{}{}",
            cell(name, 14),
            cell(ip, 16),
            cell(mac, KNOWN_GROUP_W - 30)
        )
    };
    let mut header = String::new();
    for _ in 0..groups {
        header += &group("name", "ip", "mac");
    }
    let mut lines = vec![Line::from(Span::styled(
        truncate(&header, w),
        Style::default().fg(t.dim),
    ))];
    for r in 0..rows {
        let mut line = String::new();
        for g in 0..groups {
            // Column-major, so a column reads down like a list.
            let Some(k) = known.get(g * rows + r).filter(|_| g * rows + r < shown) else {
                break;
            };
            line += &group(
                k.name.as_deref().unwrap_or("(unnamed)"),
                k.ip.as_deref().unwrap_or("-"),
                k.mac.as_deref().unwrap_or("-"),
            );
        }
        if line.is_empty() {
            break;
        }
        lines.push(Line::from(truncate(line.trim_end(), w)));
    }
    app.panel_counts.set(crate::viewers::ListKind::Known, shown);
    let count = known.len().to_string();
    let parts = [
        "KNOWN, NOT CONNECTED",
        count.as_str(),
        "the router's list, not active",
        "no time sent",
    ];
    let title = if shown >= known.len() {
        parts.join(" · ")
    } else if app.view == crate::app::View::Full {
        crate::ui::dialog::with_hint(&parts, shown, known.len(), area.width)
    } else {
        format!("{} · {shown} shown", parts.join(" · "))
    };
    f.render_widget(Paragraph::new(lines).block(boxed(title, t)), area);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Tab;
    use crate::model::KnownHost;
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
        app.note_clients_read();
        app.tab = Tab::Clients;
        app
    }

    fn fixture() -> Snapshot {
        serde_json::from_str(include_str!("../../fixtures/sample-snapshot.json")).expect("fixture")
    }

    fn wifi(i: usize, name: &str) -> Client {
        Client {
            name: Some(name.into()),
            ip: Some(format!("192.168.8.{}", 20 + i)),
            mac: Some(format!("02:00:00:00:10:{i:02x}")),
            freq: Some(
                if i.is_multiple_of(2) {
                    "5GHz"
                } else {
                    "2.4GHz"
                }
                .into(),
            ),
            ssid: Some("TestNet".into()),
            associated_secs: 60 * i as u64,
        }
    }

    /// A MAC the firmware sent as blanks is no MAC: the inspector neither
    /// offers to copy it nor prints the blanks, on a Wi-Fi or a cable row.
    #[test]
    fn a_blank_mac_is_not_offered_for_copying() {
        use crate::model::WiredHost;
        let mut snap = fixture();
        snap.clients = vec![Client {
            mac: Some("  ".into()),
            ..wifi(0, "blank-wifi")
        }];
        snap.wired_hosts = Some(vec![WiredHost {
            name: Some("blank-cable".into()),
            ip: Some("192.168.8.41".into()),
            mac: Some(" ".into()),
            ..Default::default()
        }]);
        let mut app = app_with(snap);
        for (at, name) in [(0, "blank-wifi"), (1, "blank-cable")] {
            app.client_cursor(-10);
            app.client_cursor(at);
            let frame = render_to_string(&app, 200, 40);
            assert!(frame.contains(&format!("INSPECT · {name}")), "{frame}");
            assert!(!frame.contains("c copies"), "{name}\n{frame}");
            assert!(frame.contains("no MAC sent"), "{name}\n{frame}");
        }
    }

    /// Two MAC-less devices on one IP, one on Wi-Fi and one on a cable, are
    /// two rows the cursor can each land on.
    #[test]
    fn mac_less_rows_on_one_ip_stay_two_devices() {
        use crate::model::WiredHost;
        let mut snap = fixture();
        snap.clients = vec![Client {
            mac: None,
            ip: Some("192.168.8.99".into()),
            ..wifi(0, "ghost-wifi")
        }];
        snap.wired_hosts = Some(vec![WiredHost {
            name: Some("ghost-cable".into()),
            ip: Some("192.168.8.99".into()),
            ..Default::default()
        }]);
        let mut app = app_with(snap);
        assert_eq!(host_rows(&app).len(), 2);
        app.client_cursor(-10);
        assert_eq!(selected_name(&app).as_deref(), Some("ghost-wifi"));
        app.client_cursor(1);
        assert_eq!(selected_name(&app).as_deref(), Some("ghost-cable"));
        let frame = render_to_string(&app, 200, 40);
        assert!(frame.contains("INSPECT · ghost-cable"), "{frame}");
    }

    fn selected_name(app: &App) -> Option<String> {
        let rows = host_rows(app);
        app.selected_host(&rows).map(|i| rows[i].label())
    }

    /// Under `--redact` the list, its filters, its sort, its counts, the KNOWN
    /// panel and the cursor behave as they do with the real MACs: only the
    /// text a device shows changes.
    #[test]
    fn a_redacted_list_keeps_rows_counts_known_hosts_and_the_cursor() {
        use crate::app::{ClientFilter as F, SortKey as K};
        use crate::model::WiredHost;
        let mut snap = fixture();
        snap.clients = (0..5).map(|i| wifi(i, "same-name")).collect();
        snap.clients[4].mac = None;
        snap.clients[3].freq = None;
        snap.wired_hosts = Some(vec![
            WiredHost {
                name: Some("same-name".into()),
                ip: snap.clients[0].ip.clone(),
                mac: snap.clients[0].mac.clone(),
                ..Default::default()
            },
            WiredHost {
                name: Some("cable".into()),
                ip: Some("192.168.8.40".into()),
                mac: Some("02:00:00:00:20:01".into()),
                ..Default::default()
            },
            WiredHost {
                ip: Some("192.168.8.41".into()),
                mac: Some(String::new()),
                ..Default::default()
            },
        ]);
        snap.known_hosts = Some(vec![
            KnownHost {
                name: Some("away".into()),
                mac: Some("02:00:00:00:30:01".into()),
                ..Default::default()
            },
            KnownHost {
                name: Some("same-name".into()),
                mac: snap.clients[1].mac.clone(),
                ..Default::default()
            },
        ]);
        let mut mask = crate::report::Redactor::new();
        let mut plain = app_with(snap.clone());
        let mut hidden = app_with(mask.snapshot(&snap));
        let tally = |app: &App| {
            let t = Tally::of(app.snap.as_ref().unwrap(), &all_host_rows(app));
            (t.wifi, t.lan, t.ghz5, t.ghz24, t.other, t.unknown)
        };
        assert_eq!(tally(&plain), tally(&hidden));
        let keys = |app: &App| {
            all_host_rows(app)
                .iter()
                .filter_map(|r| r.key())
                .collect::<std::collections::HashSet<_>>()
                .len()
        };
        assert_eq!(keys(&plain), keys(&hidden));
        for filter in [F::All, F::Wifi, F::Cable, F::Only5, F::Only24] {
            for sort in [K::Name, K::Ip, K::Band, K::Time] {
                for app in [&mut plain, &mut hidden] {
                    app.client_filter = filter;
                    app.client_sort = sort;
                }
                assert_eq!(
                    host_rows(&plain).len(),
                    host_rows(&hidden).len(),
                    "{filter:?} {sort:?}"
                );
            }
        }
        plain.client_filter = F::All;
        hidden.client_filter = F::All;
        for (w, h) in [(80, 24), (120, 36), (200, 55)] {
            let (a, b) = (
                render_to_string(&plain, w, h),
                render_to_string(&hidden, w, h),
            );
            assert_eq!(a.contains("KNOWN"), b.contains("KNOWN"), "{w}x{h}\n{b}");
            assert!(!b.contains("02:00:00"), "{w}x{h}\n{b}");
        }
        assert!(render_to_string(&hidden, 200, 55).contains("KNOWN"));
        hidden.client_cursor(2);
        let picked = |app: &App| {
            let rows = host_rows(app);
            app.selected_host(&rows).and_then(|i| rows[i].key())
        };
        let before = picked(&hidden);
        assert!(before.is_some());
        hidden.on_snapshot(mask.snapshot(&snap), 1);
        assert_eq!(
            picked(&hidden),
            before,
            "a refresh keeps the redacted cursor"
        );
    }

    #[test]
    fn a_band_is_read_from_ghz_or_mhz() {
        for (freq, band) in [
            (Some("5GHz"), WifiBand::Ghz5),
            (Some("5.8GHz"), WifiBand::Ghz5),
            (Some("5180"), WifiBand::Ghz5),
            (Some("2.4GHz"), WifiBand::Ghz24),
            (Some("2437"), WifiBand::Ghz24),
            (Some("2457"), WifiBand::Ghz24),
            (Some("6GHz"), WifiBand::Other),
            (Some("5955"), WifiBand::Other),
            (Some("1.9GHz"), WifiBand::Other),
            (Some("2600"), WifiBand::Other),
            (Some("wifi"), WifiBand::Other),
            (Some(" "), WifiBand::Unknown),
            (None, WifiBand::Unknown),
        ] {
            assert_eq!(wifi_band(freq), band, "{freq:?}");
        }
    }

    /// Each band count in the summary is the number of rows its filter
    /// finds, and a client with no band is never counted as 2.4 GHz.
    #[test]
    fn every_band_count_matches_its_filter() {
        let mut snap = fixture();
        let freqs = [
            Some("5GHz"),
            Some("5180"),
            Some("2.4GHz"),
            Some("2437"),
            Some("2457"),
            Some("6GHz"),
            None,
            Some(""),
        ];
        snap.clients = freqs
            .iter()
            .enumerate()
            .map(|(i, f)| Client {
                freq: f.map(str::to_string),
                ..wifi(i, &format!("band-{i}"))
            })
            .collect();
        snap.wired_hosts = Some(Vec::new());
        let mut app = app_with(snap);
        let frame = render_to_string(&app, 200, 40);
        assert!(
            frame.contains("Wi-Fi 8 (5 GHz 2 · 2.4 GHz 3 · other 1 · band not sent 2)"),
            "{frame}"
        );
        for (filter, n) in [(ClientFilter::Only5, 2), (ClientFilter::Only24, 3)] {
            app.client_filter = filter;
            assert_eq!(host_rows(&app).len(), n, "{filter:?}");
        }
        let clients = &app.snap.as_ref().unwrap().clients;
        for (filter, n) in [
            (crate::app::DashFilter::Only5, 2),
            (crate::app::DashFilter::Only24, 3),
        ] {
            assert_eq!(
                clients.iter().filter(|c| filter.matches(c)).count(),
                n,
                "dashboard {filter:?}"
            );
        }
    }

    /// A cable list not read yet is not an empty one: every summary says so
    /// instead of printing LAN 0.
    #[test]
    fn an_unread_cable_list_is_not_lan_zero() {
        let mut snap = fixture();
        snap.wired_hosts = None;
        let mut app = app_with(snap);
        for tab in [Tab::Clients, Tab::Dashboard] {
            app.tab = tab;
            let frame = render_to_string(&app, 200, 55);
            assert!(frame.contains("LAN not read"), "{tab:?}\n{frame}");
            assert!(!frame.contains("LAN 0"), "{tab:?}\n{frame}");
        }
        let mut snap = fixture();
        snap.wired_hosts = None;
        snap.unsupported.push("wired".into());
        app.on_snapshot(snap, 0);
        app.tab = Tab::Dashboard;
        let frame = render_to_string(&app, 200, 55);
        assert!(frame.contains("LAN not exposed"), "{frame}");
    }

    /// A Wi-Fi row and a cable row without a MAC that report the same IP
    /// stay two rows with two keys, so the cursor can rest on either.
    #[test]
    fn rows_without_a_mac_keep_their_own_list_in_the_key() {
        let mut snap = fixture();
        snap.clients = vec![Client {
            mac: None,
            ..wifi(0, "phone")
        }];
        snap.wired_hosts = Some(vec![WiredHost {
            name: Some("desk".into()),
            ip: snap.clients[0].ip.clone(),
            mac: Some(" ".into()),
            ..WiredHost::default()
        }]);
        let mut app = app_with(snap.clone());
        let rows = host_rows(&app);
        assert_eq!(rows.len(), 2);
        assert_ne!(rows[0].key(), rows[1].key());
        app.client_cursor(1);
        assert_eq!(selected_name(&app).as_deref(), Some("desk"));
        app.on_snapshot(snap, 1);
        assert_eq!(
            selected_name(&app).as_deref(),
            Some("desk"),
            "kept across a read"
        );
    }

    /// Under `--redact` a recording or a replay masks every refresh with one
    /// numbering, so the cursor stays on the same device when the router
    /// lists its clients in another order or drops one of them.
    #[test]
    fn a_masked_stream_keeps_the_cursor_on_its_device() {
        let mut first = fixture();
        first.clients = (0..5).map(|i| wifi(i, "same-name")).collect();
        first.wired_hosts = Some(Vec::new());
        let mut mask = crate::report::Redactor::new();
        let mut app = app_with(mask.snapshot(&first));
        app.client_cursor(1);
        let rows = host_rows(&app);
        let picked = rows[app.selected_host(&rows).unwrap()]
            .mac()
            .unwrap()
            .to_string();
        let at = first
            .clients
            .iter()
            .zip(&app.snap.as_ref().unwrap().clients)
            .position(|(_, m)| m.mac.as_deref() == Some(picked.as_str()))
            .unwrap();
        let device = first.clients[at].mac.clone();
        let mut next = first.clone();
        next.clients.reverse();
        next.clients
            .retain(|c| c.mac != first.clients[0].mac || c.mac == device);
        let masked = mask.snapshot(&next);
        let expect = next
            .clients
            .iter()
            .zip(&masked.clients)
            .find(|(c, _)| c.mac == device)
            .map(|(_, m)| m.mac.clone().unwrap())
            .unwrap();
        assert_ne!(expect, "(mac 1)", "the device must move in the list");
        app.on_snapshot(masked, 0);
        let rows = host_rows(&app);
        let now = rows[app.selected_host(&rows).unwrap()].mac().unwrap();
        assert_eq!(now, expect, "the cursor moved to another device");
        assert_eq!(rows.len(), 4);
        for r in &rows {
            assert!(
                !r.mac().unwrap().contains(':'),
                "a MAC leaked: {:?}",
                r.mac()
            );
        }
    }

    /// The Wi-Fi and the cable hosts are one list the cursor walks.
    #[test]
    fn one_list_selects_wifi_and_cable_rows() {
        let mut app = app_with(fixture());
        assert_eq!(host_rows(&app).len(), 5);
        app.client_cursor(4);
        let rows = host_rows(&app);
        let at = app.selected_host(&rows).unwrap();
        assert!(!rows[at].is_wifi(), "the last row is a cable host");
        let frame = render_to_string(&app, 120, 36);
        let marked: Vec<&str> = frame.lines().filter(|l| l.contains('▶')).collect();
        assert_eq!(marked.len(), 1, "{frame}");
        assert!(marked[0].contains("LAN"), "{frame}");
        assert!(
            frame.contains(&format!("INSPECT · {}", rows[at].label())),
            "{frame}"
        );
        assert!(frame.contains("port speed, not traffic"), "{frame}");
    }

    /// A sort, a filter, a search or a re-read moves rows, not the cursor's
    /// device.
    #[test]
    fn the_cursor_follows_its_device() {
        let mut app = app_with(fixture());
        while selected_name(&app).as_deref() != Some("nas-box") {
            app.client_cursor(1);
        }
        app.sort_next();
        assert_eq!(selected_name(&app).as_deref(), Some("nas-box"), "sort");
        app.client_filter = ClientFilter::Cable;
        assert_eq!(selected_name(&app).as_deref(), Some("nas-box"), "filter");
        app.client_query = "NAS".into();
        assert_eq!(host_rows(&app).len(), 1, "the search ignores case");
        assert_eq!(selected_name(&app).as_deref(), Some("nas-box"), "search");
        app.client_clear();
        let mut snap = fixture();
        snap.clients.reverse();
        if let Some(w) = snap.wired_hosts.as_mut() {
            w.reverse();
        }
        app.on_snapshot(snap, 0);
        for (w, h) in [(80, 24), (120, 36), (240, 70)] {
            let frame = render_to_string(&app, w, h);
            assert!(
                frame.contains("INSPECT · nas-box"),
                "{w}x{h} re-read\n{frame}"
            );
        }
    }

    /// The inspector and the selected row stay on screen however long the
    /// list is, at the smallest and the largest frames.
    #[test]
    fn the_inspector_survives_any_list_length() {
        for n in [0usize, 1, 6, 12, 32, 64, 128] {
            let mut snap = fixture();
            snap.clients = (0..n).map(|i| wifi(i, &format!("host-{i:03}"))).collect();
            snap.wired_hosts = Some(Vec::new());
            let mut app = app_with(snap);
            app.client_cursor(isize::MAX / 2);
            for (w, h) in [(80, 24), (120, 36), (240, 70), (100, 60)] {
                let frame = render_to_string(&app, w, h);
                assert!(frame.contains("INSPECT"), "{n} devices at {w}x{h}\n{frame}");
                assert!(frame.contains("DEVICES"), "{n} devices at {w}x{h}");
                if n > 0 {
                    let last = format!("host-{:03}", n - 1);
                    let row = frame.lines().find(|l| l.contains('▶')).unwrap_or("");
                    assert!(
                        row.contains(&last),
                        "{n} devices at {w}x{h}: {row}\n{frame}"
                    );
                    assert!(
                        frame.contains(&format!("INSPECT · {last}")),
                        "{n} at {w}x{h}"
                    );
                } else {
                    assert!(frame.contains("no device in the lists"), "{w}x{h}\n{frame}");
                }
            }
        }
    }

    /// One Wi-Fi device and one cable host, with each list dated by its read
    /// and the frame published later than both.
    fn timed(wifi_at: u64, wired_at: u64, published: u64, names: (&str, &str)) -> Snapshot {
        Snapshot {
            generated_at: published,
            wifi_read_at: wifi_at,
            wired_read_at: wired_at,
            clients: vec![wifi(1, names.0)],
            wired_hosts: Some(vec![WiredHost {
                name: Some(names.1.into()),
                mac: Some("02:00:00:00:20:01".into()),
                ..Default::default()
            }]),
            ..Default::default()
        }
    }

    fn seen(app: &App, mac: &str) -> crate::app::ClientSeen {
        app.client_seen
            .iter()
            .find(|(k, _)| k.as_str() == mac)
            .map(|(_, v)| v.clone())
            .unwrap_or_else(|| panic!("{mac} not seen: {:?}", app.client_seen.keys()))
    }

    /// Wi-Fi read, cable read and publication at three different times: each
    /// device keeps its own list's time through rename, a held read, a
    /// departure and a return.
    #[test]
    fn each_device_is_dated_by_its_own_list() {
        let (wifi_mac, wired_mac) = ("02:00:00:00:10:01", "02:00:00:00:20:01");
        let mut app = app_with(timed(1_000, 1_002, 1_004, ("phone", "desk")));
        assert_eq!(seen(&app, wifi_mac).first_at, 1_000);
        assert_eq!(seen(&app, wired_mac).first_at, 1_002);
        assert_eq!(seen(&app, wired_mac).last_at, 1_002);

        // A renamed device keeps its identity and moves to the new read time.
        app.on_snapshot(timed(1_030, 1_032, 1_034, ("phone-renamed", "desk")), 0);
        app.note_clients_read();
        let phone = seen(&app, wifi_mac);
        assert_eq!((phone.first_at, phone.last_at), (1_000, 1_030));
        assert_eq!(phone.name.as_deref(), Some("phone-renamed"));

        // A held Wi-Fi read keeps its old stamp: the device is unknown for that
        // read and its last sighting does not move.
        let mut held = timed(1_030, 1_062, 1_064, ("phone-renamed", "desk"));
        held.unread = vec!["clients".into()];
        app.on_snapshot(held, 0);
        app.note_clients_read();
        let phone = seen(&app, wifi_mac);
        assert_eq!(phone.last_at, 1_030);
        assert_eq!(phone.unknown & 1, 1, "the held read is unknown");
        assert_eq!(seen(&app, wired_mac).last_at, 1_062);

        // Two reads without the phone: the departure carries the Wi-Fi read
        // time, and the return carries the read that listed it again.
        for (w, c, p) in [(1_090, 1_092, 1_094), (1_120, 1_122, 1_124)] {
            let mut gone = timed(w, c, p, ("phone-renamed", "desk"));
            gone.clients.clear();
            app.on_snapshot(gone, 0);
            app.note_clients_read();
        }
        let left = app
            .client_events
            .iter()
            .find(|e| e.kind == "left")
            .expect("left");
        assert_eq!(left.at, 1_120);
        app.on_snapshot(timed(1_150, 1_152, 1_154, ("phone-renamed", "desk")), 0);
        app.note_clients_read();
        assert_eq!(app.client_events[0].kind, "back");
        assert_eq!(app.client_events[0].at, 1_150);
    }

    /// Reads on either side of local midnight keep their own day: the cable
    /// list read after midnight is not dated by the Wi-Fi read before it, nor
    /// the Wi-Fi list by the publication after it.
    #[test]
    fn reads_across_midnight_keep_their_own_time() {
        let midnight = 1_796_598_000; // any instant; the ledger stores the second
        let app = app_with(timed(
            midnight - 1,
            midnight + 1,
            midnight + 3,
            ("phone", "desk"),
        ));
        assert_eq!(seen(&app, "02:00:00:00:10:01").last_at, midnight - 1);
        assert_eq!(seen(&app, "02:00:00:00:20:01").last_at, midnight + 1);
    }

    /// The session start event takes the read that answered, not the frame
    /// time, when the other list failed on the first read.
    #[test]
    fn the_start_event_takes_the_list_that_answered() {
        let mut s = timed(1_000, 0, 1_004, ("phone", "desk"));
        s.unread = vec!["wired".into()];
        s.wired_hosts = None;
        let app = app_with(s);
        let start = app
            .client_events
            .iter()
            .find(|e| e.kind == "start")
            .expect("start");
        assert_eq!(start.at, 1_000);
    }

    /// A frame without source stamps (a fixture, a replay of an older build)
    /// still dates its devices, from its own time.
    #[test]
    fn a_frame_without_source_stamps_falls_back_to_its_own_time() {
        let app = app_with(timed(0, 0, 2_000, ("phone", "desk")));
        assert_eq!(seen(&app, "02:00:00:00:10:01").first_at, 2_000);
        assert_eq!(seen(&app, "02:00:00:00:20:01").first_at, 2_000);
    }

    /// One read without a device is not a departure; the second is, and a
    /// read the firmware refused counts for nobody.
    #[test]
    fn a_device_leaves_after_two_missed_reads() {
        let mut app = app_with(fixture());
        let mut snap = fixture();
        snap.clients
            .retain(|c| c.name.as_deref() != Some("phone-1"));
        app.on_snapshot(snap.clone(), 0);
        app.note_clients_read();
        assert!(
            app.client_events.iter().all(|e| e.kind != "left"),
            "one read"
        );
        let mut refused = snap.clone();
        refused.unsupported.push("clients".into());
        app.on_snapshot(refused, 0);
        app.note_clients_read();
        assert!(
            app.client_events.iter().all(|e| e.kind != "left"),
            "a refused read"
        );
        app.on_snapshot(snap, 0);
        app.note_clients_read();
        let left: Vec<_> = app
            .client_events
            .iter()
            .filter(|e| e.kind == "left")
            .collect();
        assert_eq!(left.len(), 1, "{:?}", app.client_events);
        assert!(left[0].text.starts_with("phone-1"), "{:?}", left[0]);
        app.on_snapshot(fixture(), 0);
        app.note_clients_read();
        assert_eq!(app.client_events[0].kind, "back");
        let frame = render_to_string(&app, 120, 36);
        assert!(frame.contains("left"), "{frame}");
        // Listed, absent, refused (unknown), absent, listed: newest right.
        assert!(frame.contains("■ × ? × ■"), "{frame}");
    }

    /// A read that failed keeps the old list on screen; presence must count
    /// it as unknown, never as a listing, and the percentage leaves it out.
    #[test]
    fn a_failed_client_read_is_unknown_not_listed() {
        let mut app = app_with(fixture());
        let mut failed = fixture();
        failed.unread = vec!["clients".into(), "wired".into()];
        app.on_snapshot(failed, 0);
        app.note_clients_read();
        let mut snap = fixture();
        snap.clients
            .retain(|c| c.name.as_deref() != Some("phone-1"));
        app.on_snapshot(snap, 0);
        app.note_clients_read();
        let phone = app
            .client_seen
            .values()
            .find(|s| s.name.as_deref() == Some("phone-1"))
            .expect("phone-1 seen");
        assert_eq!(
            (phone.reads, phone.listed, phone.absent, phone.unknown_reads),
            (3, 1, 1, 1)
        );
        assert_eq!(phone.unknown, 0b10, "the middle read is the unknown one");
        let p = Presence::of("phone-1".into(), "k", phone);
        assert_eq!(p.percent(), Some(50), "unknown reads leave the denominator");
        assert_eq!(p.state(), "not listed");
        let fresh = crate::app::ClientSeen::default();
        assert_eq!(Presence::of("x".into(), "k", &fresh).percent(), None);
    }

    /// At 112 columns the presence title names both scopes and the legend
    /// names every mark whole: neither ends in a cut.
    #[test]
    fn presence_scope_and_legend_fit_at_112_columns() {
        let app = app_with(fixture());
        let frame = render_to_string(&app, 112, 40);
        // The panel is too narrow for the long title, so the short one
        // names both scopes.
        assert!(
            frame.contains("PRESENCE · pres: this run · strip: last"),
            "{frame}"
        );
        let legend = frame
            .lines()
            .find(|l| l.contains("listed ·"))
            .unwrap_or_else(|| panic!("legend row: {frame}"));
        assert!(legend.contains("? unknown"), "{legend}");
        assert!(!legend.contains('…'), "{legend}");
        for w in [20, 40, 60, 120] {
            let t = presence_scope(7, 7, 1, w);
            assert!(width_of(&t) <= w, "{w}: {t}");
            let l = presence_legend(false, w.max(40));
            assert!(l.contains("? unknown"), "{w}: {l}");
        }
        assert!(presence_legend(true, 200).starts_with("# listed · x "));
    }

    /// Four orders of failed and answered reads for one client: a failed
    /// read is unknown, never listed or absent, never resets the miss count
    /// and never ends the client by itself.
    #[test]
    fn unknown_reads_keep_their_meaning_in_any_order() {
        let phone_gone = || {
            let mut s = fixture();
            s.clients.retain(|c| c.name.as_deref() != Some("phone-1"));
            s
        };
        let failed = || {
            let mut s = fixture();
            s.unread = vec!["clients".into(), "wired".into()];
            s
        };
        let run = |reads: Vec<Snapshot>| {
            let mut app = app_with(fixture());
            for r in reads {
                app.on_snapshot(r, 0);
                app.note_clients_read();
            }
            let phone = app
                .client_seen
                .values()
                .find(|s| s.name.as_deref() == Some("phone-1"))
                .cloned()
                .expect("phone-1 seen");
            let p = Presence::of("phone-1".into(), "k", &phone);
            (p.percent(), p.state(), phone.unknown_reads)
        };
        // listed, unknown: the newest read is unknown, the share keeps 100%.
        assert_eq!(run(vec![failed()]), (Some(100), "unknown", 1));
        // listed, unknown, unknown: still no miss.
        assert_eq!(run(vec![failed(), failed()]), (Some(100), "unknown", 2));
        // listed, absent, unknown, absent: two answered misses end it.
        assert_eq!(
            run(vec![phone_gone(), failed(), phone_gone()]),
            (Some(33), "gone", 1)
        );
        // listed, absent, unknown, listed: back, the unknown read left out.
        assert_eq!(
            run(vec![phone_gone(), failed(), fixture()]),
            (Some(66), "listed", 1)
        );
    }

    /// One failed source leaves the other counted: a failed Wi-Fi read makes
    /// the Wi-Fi clients unknown while the LAN read still lists the wired
    /// ones. A renamed client keeps its history (the MAC is the identity), an
    /// absent one goes gone after two answered misses and a listed one comes
    /// back, and an always-listed client reads 100%.
    #[test]
    fn presence_survives_partial_failure_rename_and_reconnect() {
        let mut app = app_with(fixture());
        let seen = |app: &App, name: &str| {
            app.client_seen
                .values()
                .find(|s| s.name.as_deref() == Some(name))
                .cloned()
                .unwrap_or_else(|| panic!("{name} seen"))
        };
        let mut wifi_failed = fixture();
        wifi_failed.unread = vec!["clients".into()];
        app.on_snapshot(wifi_failed, 0);
        app.note_clients_read();
        let phone = seen(&app, "phone-1");
        assert_eq!((phone.listed, phone.unknown_reads, phone.absent), (1, 1, 0));
        let desk = seen(&app, "desk-pc");
        assert_eq!((desk.listed, desk.unknown_reads), (2, 0), "LAN still read");

        let mut renamed = fixture();
        for c in &mut renamed.clients {
            if c.name.as_deref() == Some("phone-1") {
                c.name = Some("phone-renamed".into());
            }
        }
        app.on_snapshot(renamed, 0);
        app.note_clients_read();
        let phone = seen(&app, "phone-renamed");
        assert_eq!(
            (phone.reads, phone.listed),
            (3, 2),
            "same MAC, same history"
        );

        let mut without = fixture();
        without
            .clients
            .retain(|c| c.name.as_deref() != Some("phone-1"));
        for _ in 0..2 {
            app.on_snapshot(without.clone(), 0);
            app.note_clients_read();
        }
        let phone = seen(&app, "phone-renamed");
        assert!(phone.gone, "two answered misses");
        let p = Presence::of("p".into(), "k", &phone);
        assert_eq!(p.percent(), Some(50), "2 listed of 4 answered");
        assert_eq!(p.state(), "gone");

        app.on_snapshot(fixture(), 0);
        app.note_clients_read();
        let phone = seen(&app, "phone-1");
        assert!(!phone.gone && phone.missed == 0, "back on the list");
        let tv = seen(&app, "living-room-tv");
        assert_eq!(tv.listed + tv.unknown_reads, tv.reads);
        let tv = Presence::of("tv".into(), "k", &tv);
        assert_eq!(tv.percent(), Some(100));
        assert_eq!(tv.state(), "listed");
    }

    /// With more reads than cells, a cell shows the worst read it folds, so a
    /// single absence among listings stays visible.
    #[test]
    fn folded_presence_cells_keep_a_single_absence() {
        let t = Theme::get("terminal");
        let seen = crate::app::ClientSeen {
            marks: !(1u128 << 37),
            reads: 100,
            listed: 99,
            absent: 1,
            ..Default::default()
        };
        let p = Presence::of("tv".into(), "k", &seen);
        let spans = presence_marks(&p, 10, 10, true, &t);
        let text: String = spans.iter().map(|s| s.content.as_ref()).collect();
        assert_eq!(text.matches('x').count(), 1, "{text}");
        assert_eq!(text.matches('#').count(), 9, "{text}");
        assert_eq!(p.percent(), Some(99));
    }

    /// Two devices with one name keep separate rows told apart by MAC.
    #[test]
    fn presence_rows_tell_same_named_devices_apart() {
        let mut snap = fixture();
        let n = snap.clients.len();
        assert!(n >= 2);
        for c in snap.clients.iter_mut().take(2) {
            c.name = Some("twin".into());
        }
        let app = app_with(snap);
        let rows: Vec<HostRow> = all_host_rows(&app);
        let presence = presence_rows(&app, &rows);
        let twins: Vec<_> = presence
            .iter()
            .filter(|p| p.label.starts_with("twin "))
            .collect();
        assert_eq!(
            twins.len(),
            2,
            "{:?}",
            presence.iter().map(|p| &p.label).collect::<Vec<_>>()
        );
        assert_ne!(twins[0].label, twins[1].label);
    }

    /// The table counts a MAC once across both documents, as the Network tab
    /// does, and a row without a MAC is its own device.
    #[test]
    fn the_count_matches_the_network_tab() {
        let mut snap = fixture();
        let shared = snap.clients[0].mac.clone();
        if let Some(w) = snap.wired_hosts.as_mut() {
            w[0].mac = shared.map(|m| m.to_uppercase());
            w.push(WiredHost {
                name: Some("no-mac".into()),
                ..Default::default()
            });
        }
        snap.clients.push(Client {
            name: Some("no-mac-wifi".into()),
            ..Default::default()
        });
        let app = app_with(snap.clone());
        assert_eq!(
            all_host_rows(&app).len(),
            crate::ui::tabs::host_total(&snap)
        );
        let frame = render_to_string(&app, 120, 36);
        let total = crate::ui::tabs::host_total(&snap);
        assert!(frame.contains(&format!("{total} devices · ")), "{frame}");
    }

    /// A host the router lists as not active is named with its address only:
    /// the document sends no time, and a host that is connected is not in it.
    #[test]
    fn known_hosts_carry_no_time() {
        let mut snap = fixture();
        let live = snap.clients[0].mac.clone();
        snap.known_hosts = Some(vec![
            KnownHost {
                name: Some("old-printer".into()),
                ip: Some("192.168.8.200".into()),
                mac: Some("02:00:00:00:09:01".into()),
            },
            KnownHost {
                name: Some("also-live".into()),
                mac: live,
                ..Default::default()
            },
        ]);
        let frame = render_to_string(&app_with(snap), 160, 45);
        let row = frame
            .lines()
            .find(|l| l.contains("old-printer"))
            .expect(&frame);
        assert!(row.contains("192.168.8.200"), "{row}");
        assert!(frame.contains("KNOWN, NOT CONNECTED · 1 "), "{frame}");
        assert!(!frame.contains("also-live"), "{frame}");
        assert!(frame.contains("no time sent"), "{frame}");
    }

    /// Arabic, long and mixed names are cut by display width, so the columns
    /// after them stay where the header puts them.
    #[test]
    fn wide_and_long_names_keep_the_columns() {
        let mut snap = fixture();
        snap.clients = vec![
            wifi(1, "غرفة المعيشة"),
            wifi(2, "a-very-long-device-name-that-will-not-fit-anywhere"),
            wifi(3, "هاتف Ali ٢"),
            wifi(4, "📺 tv"),
        ];
        let app = app_with(snap);
        for w in [80u16, 120, 200] {
            // Columns are read from the buffer cells: a wide glyph fills two
            // cells, and a string copy of the frame would count its blank twin.
            let backend = ratatui::backend::TestBackend::new(w, 36);
            let mut term = ratatui::Terminal::new(backend).expect("test terminal");
            term.draw(|f| crate::ui::draw(f, &app)).expect("draw");
            let buf = term.backend().buffer().clone();
            let row_text = |y: u16| -> Vec<String> {
                (0..w).map(|x| buf[(x, y)].symbol().to_string()).collect()
            };
            let find = |cells: &[String], needle: &str| -> Option<usize> {
                let n: Vec<char> = needle.chars().collect();
                (0..cells.len().saturating_sub(n.len())).find(|&x| {
                    n.iter()
                        .enumerate()
                        .all(|(i, ch)| cells[x + i] == ch.to_string())
                })
            };
            let rows: Vec<Vec<String>> = (0..36).map(row_text).collect();
            let header = rows
                .iter()
                .find(|r| find(r, "band/link").is_some())
                .expect("header row");
            let ip_col = find(header, " ip ").map(|c| c + 1);
            let mut seen = 0;
            let table = |r: &&Vec<String>| {
                r[0] == "┃"
                    && find(r, "192.168.8.2")
                        .is_some_and(|x| x < find(header, "band/link").unwrap_or(0))
            };
            for row in rows.iter().filter(table) {
                seen += 1;
                assert_eq!(
                    find(row, "192.168.8.2"),
                    ip_col,
                    "{w} cols: {}",
                    row.concat()
                );
            }
            assert_eq!(seen, 4, "{w} cols: every row is drawn");
        }
    }

    /// The name column keeps its separator cell whatever the name: a long
    /// Latin or Arabic name, mixed scripts, emoji, CJK, a combining mark or no
    /// name at all is cut by display width before the cell that parts it from
    /// `via`, and the inspector title is cut with an ellipsis inside its
    /// border instead of at the frame.
    #[test]
    fn long_names_keep_the_separator_and_the_inspector_title() {
        let mut snap = fixture();
        let mut nameless = wifi(7, "");
        nameless.name = None;
        snap.clients = vec![
            wifi(1, "a-very-long-device-name-that-will-not-fit-anywhere-at-all-not-even-in-the-inspector"),
            wifi(2, "الطابعة اللاسلكية في غرفة الاجتماعات الكبيرة"),
            wifi(3, "هاتف Ali الشخصي الجديد ٢٠٢٦ model"),
            wifi(4, "📺📺📺📺📺📺📺📺📺📺📺📺📺📺"),
            wifi(5, "会议室打印机会议室打印机会议室"),
            wifi(6, "cafe\u{301}-cafe\u{301}-cafe\u{301}-cafe\u{301}-cafe\u{301}"),
            nameless,
        ];
        let mut app = app_with(snap);
        for w in [80u16, 100, 120, 200] {
            let backend = ratatui::backend::TestBackend::new(w, 36);
            let mut term = ratatui::Terminal::new(backend).expect("test terminal");
            term.draw(|f| crate::ui::draw(f, &app)).expect("draw");
            let buf = term.backend().buffer().clone();
            let rows: Vec<Vec<String>> = (0..36)
                .map(|y| (0..w).map(|x| buf[(x, y)].symbol().to_string()).collect())
                .collect();
            let at = |r: &[String], needle: &str| {
                let n: Vec<String> = needle.chars().map(String::from).collect();
                (0..r.len().saturating_sub(n.len())).find(|&x| r[x..x + n.len()] == n[..])
            };
            let header = rows
                .iter()
                .find(|r| at(r, "band/link").is_some())
                .expect("header");
            let via = at(header, "via ").expect("via column");
            let mut seen = 0;
            for row in &rows {
                let cell = row[via..via + 3].concat();
                if row[0] == "┃" && (cell == "Wi-" || cell == "LAN") {
                    seen += 1;
                    assert_eq!(row[via - 1], " ", "{w} cols: {}", row.concat());
                }
            }
            assert!(seen >= 7, "{w} cols: every row is drawn ({seen})");
        }
        while !selected_name(&app).is_some_and(|n| n.starts_with("a-very-long")) {
            app.client_cursor(1);
        }
        let frame = crate::ui::render_to_string(&app, 80, 36);
        let title = frame
            .lines()
            .find(|l| l.contains("INSPECT"))
            .expect("inspector title");
        assert!(title.contains('…'), "{title}");
        assert!(
            title.trim_end().ends_with('┐') || title.trim_end().ends_with('┓'),
            "the corner survives: {title}"
        );
    }

    /// A value the inspector column cannot hold ends in `…` inside the
    /// border, at every width the column has.
    #[test]
    fn an_inspector_value_too_long_for_its_column_ends_in_an_ellipsis() {
        let mut app = app_with(fixture());
        app.tab = Tab::Clients;
        let mut cut = 0;
        for w in (80u16..=240).step_by(4) {
            let h = 40;
            let backend = ratatui::backend::TestBackend::new(w, h);
            let mut term = ratatui::Terminal::new(backend).expect("test terminal");
            term.draw(|f| crate::ui::draw(f, &app)).expect("draw");
            let buf = term.backend().buffer().clone();
            let row = |y: u16| -> Vec<String> {
                (0..w).map(|x| buf[(x, y)].symbol().to_string()).collect()
            };
            let Some((x0, y0)) = (0..h).find_map(|y| {
                let cells = row(y);
                (0..(w as usize).saturating_sub(9))
                    .find(|&x| {
                        matches!(cells[x].as_str(), "┌" | "┏")
                            && cells[x + 1..x + 9].concat() == " INSPECT"
                    })
                    .map(|x| (x, y))
            }) else {
                continue;
            };
            for y in y0 + 1..h {
                let cells = row(y);
                if cells[x0] != "│" && cells[x0] != "┃" {
                    break;
                }
                let inner: String = cells[x0 + 1..]
                    .iter()
                    .take_while(|c| *c != "│" && *c != "┃")
                    .cloned()
                    .collect();
                let text = inner.trim();
                if text.ends_with('…') {
                    cut += 1;
                }
                if let Some(clock) = text.strip_prefix("last") {
                    // The clock has its own row, so no width cuts it.
                    let clock = clock.trim();
                    assert!(
                        matches!(clock.len(), 8 | 19),
                        "{w} cols: the clock is whole: {text}"
                    );
                }
            }
        }
        assert!(cut > 0, "no width cut an inspector row");
    }

    /// The panels stay inside the body at every size the sweep covers.
    #[test]
    fn the_clients_layout_stays_inside_the_body() {
        let needs = ClientNeeds {
            devices: 132,
            inspect: 12,
            activity: 66,
            presence: 131,
            known: 65,
        };
        for w in (80..=240).step_by(7) {
            for h in (21..=67).step_by(3) {
                let area = Rect::new(0, 2, w, h);
                let a = clients_layout(area, needs);
                let rects: Vec<Rect> = [a.devices, a.inspect, a.activity, a.presence, a.known]
                    .into_iter()
                    .flatten()
                    .collect();
                assert!(a.devices.is_some() && a.inspect.is_some(), "{w}x{h}: {a:?}");
                for (i, r) in rects.iter().enumerate() {
                    assert!(area.union(*r) == area, "{w}x{h}: {r:?} outside");
                    for o in &rects[i + 1..] {
                        assert!(!r.intersects(*o), "{w}x{h}: {r:?} meets {o:?}");
                    }
                }
            }
        }
    }
}
