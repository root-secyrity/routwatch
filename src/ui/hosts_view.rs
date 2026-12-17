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
    let present: std::collections::HashSet<String> = all
        .iter()
        .filter_map(|r| crate::app::mac_key(r.mac()))
        .collect();
    let known: Vec<&crate::model::KnownHost> = snap
        .known_hosts
        .iter()
        .flatten()
        .filter(|k| crate::app::mac_key(k.mac.as_deref()).is_none_or(|m| !present.contains(&m)))
        .collect();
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
            presence.len() as u16 + 3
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
        known_panel(f, a, &known, t);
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
        if self.wifi_hidden {
            "Wi-Fi not exposed".to_string()
        } else {
            format!("Wi-Fi {}", self.wifi)
        }
    }

    /// `LAN 2`, or why there is no count.
    pub(crate) fn lan_word(&self) -> String {
        match (self.lan_hidden, self.lan_read) {
            (true, _) => "LAN not exposed".to_string(),
            (false, true) => format!("LAN {}", self.lan),
            (false, false) => "LAN not read".to_string(),
        }
    }

    /// The Wi-Fi count split by band, each client in exactly one part.
    pub(crate) fn wifi_bands(&self) -> String {
        if self.wifi_hidden {
            return "Wi-Fi not exposed by this firmware".to_string();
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
        format!("Wi-Fi {} ({})", self.wifi, parts.join(" · "))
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
    let mut lines = vec![Line::from(Span::styled(
        truncate(&summary, w),
        Style::default().fg(t.fg),
    ))];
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
        "DEVICES · Wi-Fi and cable in one list · read every 30 s".into(),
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
            .map_or_else(|| "-".into(), |v| format!("{}/{} reads", v.listed, v.reads));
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
        Some(age) => format!("{} ago · every 30 s", crate::client_detail::age_word(age)),
        None if app.replaying() => "not recorded".into(),
        None => "not read yet".into(),
    };
    lines.push(dim("read", age));
    match crate::app::mac_key(row.mac()).and_then(|k| app.client_seen.get(&k)) {
        Some(seen) => {
            lines.push(kv(
                "seen",
                format!(
                    "{}/{} client reads · first {} · last {}",
                    seen.listed,
                    seen.reads,
                    clock(seen.first_at),
                    clock(seen.last_at)
                ),
            ));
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

/// One presence row: the label and the device's read marks, newest last.
struct Presence {
    label: String,
    marks: u128,
    reads: u32,
}

fn presence_rows(app: &App, rows: &[HostRow]) -> Vec<Presence> {
    let mut out = Vec::new();
    let mut taken = std::collections::HashSet::new();
    for row in rows {
        if let Some(key) = crate::app::mac_key(row.mac()) {
            if let Some(seen) = app.client_seen.get(&key) {
                taken.insert(key);
                out.push(Presence {
                    label: row.label(),
                    marks: seen.marks,
                    reads: seen.reads,
                });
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
        for (_, seen) in gone {
            out.push(Presence {
                label: seen.name.clone().unwrap_or_else(|| "(unnamed)".into()),
                marks: seen.marks,
                reads: seen.reads,
            });
        }
    }
    out
}

fn presence_panel(f: &mut Frame, area: Rect, app: &App, rows: &[Presence]) {
    let t = &app.theme;
    let w = area.width.saturating_sub(4) as usize;
    let name_w = 17.min(w / 3);
    let cells = w.saturating_sub(name_w).min(128);
    let mut lines = Vec::new();
    for p in rows {
        let shown = (p.reads as usize).min(cells);
        let mut marks = " ".repeat(cells - shown);
        for bit in (0..shown).rev() {
            marks.push(if p.marks >> bit & 1 == 1 { '▆' } else { '·' });
        }
        lines.push(Line::from(vec![
            Span::raw(cell(&p.label, name_w)),
            Span::styled(marks, Style::default().fg(t.ok)),
        ]));
    }
    lines.push(Line::from(Span::styled(
        truncate("▆ listed · · not listed · newest at the right", w),
        Style::default().fg(t.dim),
    )));
    let title = format!(
        "PRESENCE · one cell per client read · {} read{}",
        app.client_reads,
        if app.client_reads == 1 { "" } else { "s" }
    );
    f.render_widget(Paragraph::new(lines).block(boxed(title, t)), area);
}

fn known_panel(f: &mut Frame, area: Rect, known: &[&crate::model::KnownHost], t: &Theme) {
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
    let mut title = format!(
        "KNOWN, NOT CONNECTED · {} · the router's list, not active · no time sent",
        known.len()
    );
    if shown < known.len() {
        title += &format!(" · {shown} shown");
    }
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
        assert!(frame.contains("▆·▆") || frame.contains("▆··▆"), "{frame}");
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
                if !text.starts_with("seen") {
                    continue;
                }
                if text.ends_with('…') {
                    cut += 1;
                } else {
                    let last = text.rsplit(" · last ").next().unwrap_or_default();
                    assert_eq!(last.len(), 8, "{w} cols: the clock is whole: {text}");
                }
            }
        }
        assert!(cut > 0, "no width cut the seen row");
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
