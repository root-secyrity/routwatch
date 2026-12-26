//! The state of the windows that open over a tab from the `:` key: the
//! command menu, and the lists it opens. The lists read what this session
//! already holds (the usage ledger, the session log, the router's known
//! devices) and, when chosen, the saved event log; nothing here asks the
//! router or the network, and nothing here writes a file.

use std::cell::Cell;
use std::path::Path;

use crate::app::{App, LogLevel, Tab};
use crate::events::{EventKind, ObsEvent};
use crate::ui::usage_view::{ledger_days, LedgerDay};

/// The `:` menu while it is open.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MenuState {
    /// The selected row, counted over the rows the menu lists.
    pub sel: usize,
    /// The rows listed when the menu opened: the window keeps the size they
    /// asked for until it closes.
    pub rows_at_open: usize,
}

impl MenuState {
    /// Move the selection by `delta` rows within `rows`.
    pub fn step(&mut self, delta: isize, rows: usize) {
        let last = rows.saturating_sub(1);
        self.sel = self.sel.saturating_add_signed(delta).min(last);
    }
}

/// A list the menu opens: each is the whole of a panel that shows a part.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListKind {
    /// Traffic's LEDGER: every day the usage ledger keeps.
    Ledger,
    /// Dashboard's EVENTS / ERRORS: this session's log, or the saved one.
    Events,
    /// Clients' KNOWN, NOT CONNECTED: every device the router remembers.
    Known,
}

impl ListKind {
    /// The list of a tab, if it has one.
    pub fn on(tab: Tab) -> Option<ListKind> {
        match tab {
            Tab::Traffic => Some(ListKind::Ledger),
            Tab::Dashboard => Some(ListKind::Events),
            Tab::Clients => Some(ListKind::Known),
            _ => None,
        }
    }

    /// The panel's name, which the window and the menu row carry too.
    pub fn title(self) -> &'static str {
        match self {
            ListKind::Ledger => "LEDGER",
            ListKind::Events => "EVENTS / ERRORS",
            ListKind::Known => "KNOWN, NOT CONNECTED",
        }
    }

    /// What the whole list holds, for the menu row.
    pub fn about(self) -> &'static str {
        match self {
            ListKind::Ledger => "every day kept",
            ListKind::Events => "this session and the saved log",
            ListKind::Known => "every known device",
        }
    }
}

/// The rows each panel drew on the last frame. Reset at the start of every
/// draw and set by the panels, so the menu's `shown of saved` is what the
/// reader just saw; a panel not drawn leaves `None`.
#[derive(Debug, Default)]
pub struct PanelCounts {
    ledger: Cell<Option<usize>>,
    events: Cell<Option<usize>>,
    known: Cell<Option<usize>>,
}

impl PanelCounts {
    fn cell(&self, k: ListKind) -> &Cell<Option<usize>> {
        match k {
            ListKind::Ledger => &self.ledger,
            ListKind::Events => &self.events,
            ListKind::Known => &self.known,
        }
    }
    pub fn reset(&self) {
        for k in [ListKind::Ledger, ListKind::Events, ListKind::Known] {
            self.cell(k).set(None);
        }
    }
    pub fn set(&self, k: ListKind, n: usize) {
        self.cell(k).set(Some(n));
    }
    pub fn get(&self, k: ListKind) -> Option<usize> {
        self.cell(k).get()
    }
}

/// Where the event list reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventSource {
    /// This session's log, newest first.
    Session,
    /// The saved event log on this machine, read when chosen.
    Saved,
}

/// The saved event log as read: newest first, each row laid out once with
/// its kind for the filter, the rows that would not parse counted, and the
/// time the read took.
#[derive(Clone, Debug, PartialEq)]
pub struct SavedLog {
    pub rows: Vec<(Option<EventKind>, ListRow)>,
    pub damaged: usize,
    pub warn: Option<String>,
    pub read_ms: f64,
}

/// Read the saved log at `path` without writing to it.
pub fn read_saved(path: &Path) -> SavedLog {
    let started = std::time::Instant::now();
    let loaded = crate::events::load(path);
    let rows = loaded.rows.iter().rev().map(saved_row).collect();
    SavedLog {
        rows,
        damaged: loaded.damaged,
        warn: loaded.warn,
        read_ms: started.elapsed().as_secs_f64() * 1000.0,
    }
}

/// An open list.
#[derive(Clone, Debug, PartialEq)]
pub struct ListState {
    pub kind: ListKind,
    /// The selected row among the rows in view.
    pub sel: usize,
    /// This session's log: the entry the selection stands on, by its
    /// sequence number, so a new entry above it does not move it.
    pub pin: Option<u64>,
    /// The ledger: the month in view, counted back from the newest.
    pub month: usize,
    pub source: EventSource,
    /// The filter in view, an index into [`filters`].
    pub filter: usize,
    /// The search kept with Enter; empty when none.
    pub query: String,
    /// The selected event's whole text is on screen.
    pub full: bool,
    /// The saved log, once it is chosen.
    pub saved: Option<SavedLog>,
}

impl ListState {
    pub fn new(kind: ListKind) -> Self {
        ListState {
            kind,
            sel: 0,
            pin: None,
            month: 0,
            source: EventSource::Session,
            filter: 0,
            query: String::new(),
            full: false,
            saved: None,
        }
    }
}

/// One row of a list: its cells as drawn, the text a search and Enter read,
/// and what it carries for its keys.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ListRow {
    pub cells: Vec<String>,
    pub text: String,
    pub level: Option<LogLevel>,
    /// The MAC `c` copies.
    pub copy: Option<String>,
    /// The session log entry's sequence number.
    pub seq: Option<u64>,
}

/// What a key in a list asks the caller to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ListAction {
    /// Copy this text through the clipboard path of the Clients tab.
    Copy(String),
}

/// The filters of the event list's source: the session log knows only its
/// levels; the saved log has its kinds.
pub fn filters(source: EventSource) -> Vec<&'static str> {
    match source {
        EventSource::Session => vec!["all", "errors", "warnings"],
        EventSource::Saved => std::iter::once("all")
            .chain(EventKind::EVERY.iter().map(|k| k.as_str()))
            .collect(),
    }
}

/// Today for the ledger: the day of the last snapshot, else of the ledger's
/// last read.
fn ledger_today(a: &App) -> i64 {
    let now = a.snap.as_ref().map_or(a.usage.last_at, |s| s.generated_at);
    crate::usage::local_day(now).num
}

/// Every day the ledger holds, newest first, grouped by month.
pub(crate) fn ledger_months(a: &App) -> Vec<((i64, u32), Vec<LedgerDay>)> {
    let mut out: Vec<((i64, u32), Vec<LedgerDay>)> = Vec::new();
    for d in ledger_days(&a.usage, ledger_today(a), None) {
        let (y, m, _) = crate::usage::civil_from_days(d.day);
        match out.last_mut() {
            Some((ym, days)) if *ym == (y, m) => days.push(d),
            _ => out.push(((y, m), vec![d])),
        }
    }
    out
}

/// The days the ledger viewer lists over all its months.
pub fn ledger_len(a: &App) -> usize {
    ledger_days(&a.usage, ledger_today(a), None).len()
}

/// The rows a list holds before a search or a filter narrows them.
pub fn list_len(a: &App, kind: ListKind) -> usize {
    match kind {
        ListKind::Ledger => ledger_len(a),
        ListKind::Events => a.event_log.len(),
        ListKind::Known => crate::ui::hosts_view::known_hosts(a).len(),
    }
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// `Oct 2026`.
pub fn month_name((y, m): (i64, u32)) -> String {
    format!("{} {y}", MONTHS[(m as usize).clamp(1, 12) - 1])
}

/// The weekday of a day number (day 0, 1970-01-01, was a Thursday).
fn weekday(day: i64) -> &'static str {
    ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"][day.rem_euclid(7) as usize]
}

/// The search in force: the field's text while it is typed, else the kept one.
pub fn query(a: &App) -> String {
    match &a.input {
        Some(i) if i.kind == crate::app::InputKind::ListSearch => i.value.clone(),
        _ => a.list.as_ref().map(|l| l.query.clone()).unwrap_or_default(),
    }
}

/// The rows of the open list in view: the month, the source and filter, and
/// the search applied.
pub fn list_rows(a: &App) -> Vec<ListRow> {
    let Some(l) = &a.list else {
        return Vec::new();
    };
    let rows = match l.kind {
        ListKind::Ledger => ledger_months(a)
            .into_iter()
            .nth(l.month)
            .map(|(_, days)| days.iter().map(ledger_row).collect())
            .unwrap_or_default(),
        ListKind::Events => match l.source {
            EventSource::Session => session_rows(a, l.filter),
            EventSource::Saved => l
                .saved
                .as_ref()
                .map(|s| saved_rows(s, l.filter))
                .unwrap_or_default(),
        },
        ListKind::Known => crate::ui::hosts_view::known_hosts(a)
            .into_iter()
            .map(|k| {
                let name = k.name.clone().unwrap_or_else(|| "(unnamed)".into());
                let ip = k.ip.clone().unwrap_or_else(|| "-".into());
                let mac = k.mac.clone().unwrap_or_else(|| "-".into());
                ListRow {
                    text: format!("{name} {ip} {mac}"),
                    copy: k.mac.clone(),
                    cells: vec![name, ip, mac],
                    ..ListRow::default()
                }
            })
            .collect(),
    };
    let q = query(a).to_lowercase();
    if q.is_empty() {
        return rows;
    }
    rows.into_iter()
        .filter(|r| r.text.to_lowercase().contains(&q))
        .collect()
}

fn ledger_row(d: &LedgerDay) -> ListRow {
    use crate::ui::widgets::bytes;
    let (_, m, dd) = crate::usage::civil_from_days(d.day);
    let (a, b, c) = match d.bytes {
        Some((dl, ul)) => (bytes(dl), bytes(ul), bytes(dl.saturating_add(ul))),
        None => ("-".into(), "-".into(), "-".into()),
    };
    let label = format!("{m:02}-{dd:02} {}", weekday(d.day));
    ListRow {
        text: format!("{label} {}", d.watched),
        cells: vec![label, a, b, c, d.watched.to_string()],
        ..ListRow::default()
    }
}

fn level_word(l: LogLevel) -> &'static str {
    match l {
        LogLevel::Error => "error",
        LogLevel::Warn => "warn",
        LogLevel::Info => "info",
    }
}

fn session_rows(a: &App, filter: usize) -> Vec<ListRow> {
    a.event_log
        .iter()
        .enumerate()
        .filter(|(_, e)| match filter {
            1 => e.level == LogLevel::Error,
            2 => e.level == LogLevel::Warn,
            _ => true,
        })
        .map(|(i, e)| ListRow {
            cells: vec![
                format!("{}s", e.at),
                level_word(e.level).into(),
                e.msg.clone(),
            ],
            text: e.msg.clone(),
            level: Some(e.level),
            seq: Some(a.event_seq.saturating_sub(1 + i as u64)),
            ..ListRow::default()
        })
        .collect()
}

fn saved_row(e: &ObsEvent) -> (Option<EventKind>, ListRow) {
    let mut text = format!("{} · {}", e.tier, e.outcome);
    if let Some(d) = &e.detail {
        text += &format!(" · {d}");
    }
    let row = ListRow {
        cells: vec![
            crate::signal_history::local_stamp(e.at_unix),
            e.kind.clone(),
            text.clone(),
        ],
        text,
        ..ListRow::default()
    };
    (e.event_kind(), row)
}

fn saved_rows(s: &SavedLog, filter: usize) -> Vec<ListRow> {
    let kind = filter
        .checked_sub(1)
        .and_then(|i| EventKind::EVERY.get(i).copied());
    s.rows
        .iter()
        .filter(|(k, _)| kind.is_none() || *k == kind)
        .map(|(_, r)| r.clone())
        .collect()
}

/// The selected row of `rows`: the pinned session entry when it is still
/// listed, else the index held.
pub fn selected(l: &ListState, rows: &[ListRow]) -> usize {
    let at = l
        .pin
        .and_then(|p| rows.iter().position(|r| r.seq.is_some_and(|s| s <= p)));
    at.unwrap_or(l.sel).min(rows.len().saturating_sub(1))
}

/// Why the saved log is not read in this session, if it is not.
pub fn saved_off(a: &App) -> Option<&'static str> {
    if a.events_file.is_some() {
        None
    } else if a.net.replay.is_some() {
        Some("a replay does not read this machine's saved log")
    } else if a.net.preview {
        Some("a preview does not read this machine's saved log")
    } else {
        Some("no data directory: the saved log is off")
    }
}

/// The title of the open list: its name and the rows the source holds, or
/// the rows in view of them when a filter or a search narrows them.
pub fn list_title(a: &App) -> String {
    let Some(l) = &a.list else {
        return String::new();
    };
    let shown = list_rows(a).len();
    let total = match (l.kind, l.source) {
        (ListKind::Events, EventSource::Saved) => l.saved.as_ref().map_or(0, |s| s.rows.len()),
        (ListKind::Ledger, _) => ledger_months(a)
            .get(l.month)
            .map_or(0, |(_, days)| days.len()),
        (k, _) => list_len(a, k),
    };
    let narrowed = l.filter > 0 || !query(a).is_empty();
    let count = if narrowed {
        format!("{shown} of {total}")
    } else {
        total.to_string()
    };
    match (l.kind, l.source) {
        (ListKind::Ledger, _) => format!(
            "LEDGER · {count} days in the month · {} kept",
            ledger_len(a)
        ),
        (ListKind::Events, EventSource::Session) => {
            format!("EVENTS / ERRORS · {count} in this session")
        }
        (ListKind::Events, EventSource::Saved) => {
            format!("EVENTS / ERRORS · {count} in the saved log")
        }
        (ListKind::Known, _) => format!("KNOWN, NOT CONNECTED · {count}"),
    }
}

/// Hold the selection on the session entry it stands on, so an entry that
/// arrives above it does not move it.
pub fn repin(a: &mut App) {
    let rows = list_rows(a);
    if let Some(l) = a.list.as_mut() {
        if l.pin.is_none() {
            l.pin = rows.get(l.sel).and_then(|r| r.seq);
        }
    }
}

/// A key in the open list. `page` is the rows the window shows. Moves,
/// choices and closing happen here; a copy comes back for the caller.
pub fn list_key(
    a: &mut App,
    code: ratatui::crossterm::event::KeyCode,
    page: usize,
) -> Option<ListAction> {
    use ratatui::crossterm::event::KeyCode as K;
    let rows = list_rows(a);
    let months = match a.list.as_ref().map(|l| l.kind) {
        Some(ListKind::Ledger) => ledger_months(a).len(),
        _ => 0,
    };
    let events_file = a.events_file.clone();
    let l = a.list.as_mut()?;
    let at = selected(l, &rows);
    let go = |l: &mut ListState, to: usize| {
        let to = to.min(rows.len().saturating_sub(1));
        l.sel = to;
        l.pin = rows.get(to).and_then(|r| r.seq);
    };
    let fresh = |l: &mut ListState| {
        l.sel = 0;
        l.pin = None;
    };
    match code {
        K::Esc if l.full => l.full = false,
        K::Esc => a.list = None,
        K::Enter if l.kind == ListKind::Events => l.full = !l.full,
        _ if l.full => {}
        K::Char('j') | K::Down => go(l, at + 1),
        K::Char('k') | K::Up => go(l, at.saturating_sub(1)),
        K::PageDown => go(l, at + page.max(1)),
        K::PageUp => go(l, at.saturating_sub(page.max(1))),
        K::Home => go(l, 0),
        K::End => go(l, usize::MAX),
        K::Right if l.kind == ListKind::Ledger => {
            if l.month + 1 < months {
                l.month += 1;
                fresh(l);
            }
        }
        K::Left if l.kind == ListKind::Ledger => {
            if l.month > 0 {
                l.month -= 1;
                fresh(l);
            }
        }
        K::Right if l.kind == ListKind::Events && l.source == EventSource::Session => {
            l.source = EventSource::Saved;
            l.filter = 0;
            fresh(l);
            if l.saved.is_none() {
                l.saved = events_file.as_deref().map(read_saved);
            }
        }
        K::Left if l.kind == ListKind::Events && l.source == EventSource::Saved => {
            l.source = EventSource::Session;
            l.filter = 0;
            fresh(l);
        }
        K::Char('f') if l.kind == ListKind::Events => {
            l.filter = (l.filter + 1) % filters(l.source).len();
            fresh(l);
        }
        K::Char('/') if l.kind != ListKind::Ledger => {
            a.open_input(crate::app::InputKind::ListSearch)
        }
        K::Char('c') if l.kind == ListKind::Known => {
            return rows
                .get(at)
                .and_then(|r| r.copy.clone())
                .map(ListAction::Copy);
        }
        _ => {}
    }
    repin(a);
    None
}

/// The month's line under its days: the total of its rows, the days read
/// in full, and where the ledger starts when it starts inside the month.
pub(crate) fn month_footer(
    month: (i64, u32),
    days: &[LedgerDay],
    first_kept: Option<i64>,
) -> Vec<String> {
    let (mut dl, mut ul) = (0u64, 0u64);
    for d in days {
        if let Some((a, b)) = d.bytes {
            dl = dl.saturating_add(a);
            ul = ul.saturating_add(b);
        }
    }
    let full = days.iter().filter(|d| d.watched == "full").count();
    use crate::ui::widgets::bytes;
    let mut out = vec![
        month_name(month),
        format!(
            "↓ {} ↑ {} = {}",
            bytes(dl),
            bytes(ul),
            bytes(dl.saturating_add(ul))
        ),
        format!("{full} of {} days read in full", days.len()),
    ];
    if let Some(first) = first_kept {
        let (y, m, d) = crate::usage::civil_from_days(first);
        if (y, m) == month && d > 1 {
            out.push(format!("the ledger starts {m:02}-{d:02}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::View;
    use crate::model::KnownHost;
    use crate::theme::GraphStyle;
    use crate::usage::DayBucket;
    use ratatui::crossterm::event::KeyCode as K;

    fn app() -> App {
        let mut a = App::new(
            crate::theme::by_name("default"),
            GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        let snap = serde_json::from_str(include_str!("../fixtures/sample-snapshot.json"))
            .expect("the synthetic fixture parses");
        a.on_snapshot(snap, 0);
        a
    }

    fn today(a: &App) -> i64 {
        crate::usage::local_day(a.snap.as_ref().unwrap().generated_at).num
    }

    /// A ledger of `n` days back from today, every day a different size.
    fn with_days(a: &mut App, n: i64) {
        let t = today(a);
        a.usage.days = (0..n)
            .map(|i| DayBucket {
                day: t - n + 1 + i,
                dl: 1_000_000 + i as u64 * 7_919,
                ul: 50_000 + i as u64 * 31,
            })
            .collect();
        a.usage.last_at = a.snap.as_ref().unwrap().generated_at;
    }

    /// `n` devices the router knows, none of them connected.
    fn with_known(a: &mut App, n: usize) {
        let snap = a.snap.as_mut().unwrap();
        snap.known_hosts = Some(
            (0..n)
                .map(|i| KnownHost {
                    name: Some(format!("known-{i:02}")),
                    ip: Some(format!("192.0.2.{}", i + 10)),
                    mac: Some(format!("02:00:00:00:09:{i:02x}")),
                })
                .collect(),
        );
    }

    /// Every row of the open list reached by `j`, one at a time, then `End`
    /// and `Home`; returns the rows' count.
    fn walk(a: &mut App) -> usize {
        let rows = list_rows(a);
        for i in 0..rows.len() {
            let l = a.list.as_ref().unwrap();
            assert_eq!(selected(l, &list_rows(a)), i, "{:?}", l.kind);
            assert_eq!(list_key(a, K::Char('j'), 20), None);
        }
        list_key(a, K::Home, 20);
        assert_eq!(selected(a.list.as_ref().unwrap(), &rows), 0);
        list_key(a, K::End, 20);
        assert_eq!(
            selected(a.list.as_ref().unwrap(), &rows),
            rows.len().saturating_sub(1)
        );
        rows.len()
    }

    #[test]
    fn every_day_of_the_ledger_is_reached_and_each_month_adds_up() {
        let mut a = app();
        with_days(&mut a, 200);
        a.open_list(ListKind::Ledger);
        let months = ledger_months(&a);
        let mut seen = 0;
        for (m, (ym, days)) in months.iter().enumerate() {
            assert_eq!(a.list.as_ref().unwrap().month, m);
            seen += walk(&mut a);
            // The month's line sums its own rows.
            let (dl, ul): (u64, u64) = a
                .usage
                .days
                .iter()
                .filter(|b| {
                    let (y, mm, _) = crate::usage::civil_from_days(b.day);
                    (y, mm) == *ym
                })
                .fold((0, 0), |(x, y), b| (x + b.dl, y + b.ul));
            let rows: (u64, u64) = days
                .iter()
                .filter_map(|d| d.bytes)
                .fold((0, 0), |(x, y), (p, q)| (x + p, y + q));
            assert_eq!(rows, (dl, ul), "{}", month_name(*ym));
            let foot = month_footer(*ym, days, None).join(" ");
            assert!(foot.contains(&crate::ui::widgets::bytes(dl + ul)), "{foot}");
            list_key(&mut a, K::Right, 20);
        }
        assert_eq!(seen, 200);
        // Newest first, and the oldest month says where the ledger starts
        // when it starts after the first.
        assert!(months[0].0 > months[months.len() - 1].0);
        let (oldest, days) = months.last().unwrap();
        let first = days.last().unwrap().day;
        let foot = month_footer(*oldest, days, Some(first)).join(" ");
        if crate::usage::civil_from_days(first).2 > 1 {
            assert!(foot.contains("the ledger starts"), "{foot}");
        }
    }

    #[test]
    fn every_event_is_reached_and_a_new_one_keeps_the_selection() {
        let mut a = app();
        for i in 0..200 {
            a.log(LogLevel::Warn, format!("event {i}"));
        }
        a.open_list(ListKind::Events);
        assert_eq!(walk(&mut a), 200);
        list_key(&mut a, K::Home, 20);
        list_key(&mut a, K::Char('j'), 20);
        let before = list_rows(&a)[selected(a.list.as_ref().unwrap(), &list_rows(&a))].clone();
        a.log(LogLevel::Error, "a newer event");
        let rows = list_rows(&a);
        assert_eq!(
            rows[selected(a.list.as_ref().unwrap(), &rows)].text,
            before.text
        );
        // The filter steps through the levels.
        list_key(&mut a, K::Char('f'), 20);
        assert_eq!(list_rows(&a).len(), 1, "errors");
        list_key(&mut a, K::Char('f'), 20);
        assert_eq!(
            list_rows(&a).len(),
            199,
            "warnings, the oldest dropped at 200"
        );
    }

    #[test]
    fn every_known_device_is_reached_and_copies_its_mac() {
        let mut a = app();
        with_known(&mut a, 63);
        a.open_list(ListKind::Known);
        assert_eq!(walk(&mut a), 63);
        assert_eq!(
            list_key(&mut a, K::Char('c'), 20),
            Some(ListAction::Copy("02:00:00:00:09:3e".into()))
        );
    }

    #[test]
    fn an_empty_list_takes_its_keys() {
        let mut a = app();
        with_known(&mut a, 0);
        a.usage.days.clear();
        a.event_log.clear();
        for kind in [ListKind::Ledger, ListKind::Events, ListKind::Known] {
            a.open_list(kind);
            assert!(list_rows(&a).is_empty(), "{kind:?}");
            for k in [
                K::Down,
                K::Up,
                K::End,
                K::Home,
                K::PageDown,
                K::Right,
                K::Left,
            ] {
                assert_eq!(list_key(&mut a, k, 20), None);
            }
            assert_eq!(list_key(&mut a, K::Char('c'), 20), None);
            list_key(&mut a, K::Esc, 20);
            assert!(a.list.is_none());
        }
    }

    #[test]
    fn the_saved_log_is_read_when_chosen_and_never_written() {
        let dir = std::env::temp_dir().join(format!("rw-viewers-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("events.jsonl");
        let mut text = String::new();
        for i in 0..2000u64 {
            let kind = EventKind::EVERY[i as usize % EventKind::EVERY.len()];
            let e = ObsEvent::new(
                kind,
                "status",
                1_790_000_000 + i,
                "ok",
                Some(format!("row {i}")),
            );
            text += &serde_json::to_string(&e).unwrap();
            text.push('\n');
        }
        text += "not json\n";
        std::fs::write(&path, &text).unwrap();
        let mut a = app();
        a.events_file = Some(path.clone());
        a.open_list(ListKind::Events);
        assert!(
            a.list.as_ref().unwrap().saved.is_none(),
            "not read at opening"
        );
        list_key(&mut a, K::Right, 20);
        let l = a.list.as_ref().unwrap();
        let saved = l.saved.as_ref().expect("read when chosen");
        assert_eq!((saved.rows.len(), saved.damaged), (2000, 1));
        eprintln!("saved log of 2000 rows read in {:.2} ms", saved.read_ms);
        assert_eq!(
            list_rows(&a)[0].text,
            "status · ok · row 1999",
            "newest first"
        );
        // `j` reaches the next row from every row (the walks above), and a
        // page of 20 lands on every 20th row to the last.
        for i in 0..100 {
            assert_eq!(selected(a.list.as_ref().unwrap(), &list_rows(&a)), i * 20);
            list_key(&mut a, K::PageDown, 20);
        }
        assert_eq!(selected(a.list.as_ref().unwrap(), &list_rows(&a)), 1999);
        // `f` steps from all through every kind.
        list_key(&mut a, K::Char('f'), 20);
        let n = EventKind::EVERY.len();
        assert_eq!(list_rows(&a).len(), 2000usize.div_ceil(n));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text, "unchanged");
        std::fs::remove_dir_all(&dir).unwrap();
        // No file: the reason, and nothing read.
        let mut a = app();
        a.open_list(ListKind::Events);
        list_key(&mut a, K::Right, 20);
        assert!(a.list.as_ref().unwrap().saved.is_none());
        let why = saved_off(&a).expect("a reason");
        let frame = crate::ui::render_to_string(&a, 60, 12);
        assert!(frame.contains(why), "{frame}");
    }

    #[test]
    fn the_menu_selection_stays_on_its_rows() {
        let mut m = MenuState::default();
        m.step(-1, 3);
        assert_eq!(m.sel, 0);
        m.step(5, 3);
        assert_eq!(m.sel, 2);
        m.step(1, 0);
        assert_eq!(m.sel, 0);
    }
}
