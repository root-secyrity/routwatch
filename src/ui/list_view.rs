//! The list windows the `:` menu opens: every day of the usage ledger, the
//! session's events or the saved event log, and every device the router
//! knows that is not connected. Drawn through the dialog window; the rows
//! come from `viewers`, which reads only what the session holds and, once
//! chosen, the saved log.

use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::Frame;

use crate::app::{App, LogLevel};
use crate::ui::dialog::{self, Dialog};
use crate::ui::tabs::{truncate, wrap_to_cells};
use crate::ui::widgets::{pad, width_of};
use crate::viewers::{self, EventSource, ListKind, ListRow, ListState};

/// The rows above a list's rows: a line about the source or the month, and
/// the column heads.
const HEAD: usize = 2;

/// The fewest rows a list's window takes, the same for every month, source,
/// filter and search, so the window never moves while it is open. The
/// ledger takes the longest month, its heads and the window's own rows, so
/// a whole month is one page wherever the screen holds it.
fn floor_rows(kind: ListKind) -> u16 {
    match kind {
        ListKind::Ledger => (31 + HEAD + 4) as u16,
        _ => dialog::MIN_VIEWER.1,
    }
}

/// The column heads and widths of a list; the last column takes the rest of
/// the row. A negative width aligns right.
fn columns(l: &ListState) -> (&'static [&'static str], &'static [i16]) {
    match (l.kind, l.source) {
        (ListKind::Ledger, _) => (
            &["day", "down", "up", "total", "watched"],
            &[10, -11, -11, -11, 0],
        ),
        (ListKind::Events, EventSource::Session) => (&["at", "level", "message"], &[7, 6, 0]),
        (ListKind::Events, EventSource::Saved) => (&["when", "kind", "what"], &[17, 7, 0]),
        (ListKind::Known, _) => (&["name", "IP", "MAC"], &[0, 16, 17]),
        (ListKind::ProbeTargets, _) => (&["host", "protocol", "last median"], &[0, 9, 13]),
        (ListKind::Gaps, _) => (&["from", "to", "without reads"], &[16, 16, 0]),
        (ListKind::SpeedTests, _) => (
            &["test", "started", "down Mbps", "up Mbps", "run"],
            &[5, 16, -9, -9, 0],
        ),
        (ListKind::Activity, _) => (&["event"], &[0]),
        (ListKind::ClientActivity, _) => (&["at", "event", "device"], &[8, 6, 0]),
    }
}

/// The cells of a row laid out in `width` columns. The flexible column gets
/// what the fixed ones leave, and its text is cut only when it is an event
/// message, which Enter shows whole.
fn layout(cells: &[String], widths: &[i16], width: usize) -> String {
    let fixed: usize = widths.iter().map(|w| w.unsigned_abs() as usize + 1).sum();
    let flex = width.saturating_sub(fixed).max(4);
    let mut out = String::new();
    for (i, (c, w)) in cells.iter().zip(widths).enumerate() {
        let cell = match *w {
            0 if i + 1 == cells.len() => truncate(c, flex),
            0 => pad(&truncate(c, flex), flex),
            w if w < 0 => format!("{c:>n$}", n = w.unsigned_abs() as usize),
            w => pad(c, w as usize),
        };
        if !out.is_empty() {
            out.push(' ');
        }
        out += &cell;
    }
    out
}

/// The line above the rows, fitted to `width`: the month and its total,
/// the event source and filter, or the search in force. What went wrong
/// with the saved log leads its line, so a narrow window keeps it.
fn head_line(app: &App, l: &ListState, width: usize) -> String {
    let q = viewers::query(app);
    let search = (!q.is_empty()).then(|| format!("search \"{q}\""));
    let parts = match l.kind {
        ListKind::Ledger => {
            let months = viewers::ledger_months(app);
            let first = months.last().and_then(|(_, d)| d.last()).map(|d| d.day);
            return match months.get(l.month) {
                Some((ym, days)) => {
                    viewers::month_line(*ym, days, first, (l.month + 1, months.len()), width)
                }
                None => "0 days kept".into(),
            };
        }
        ListKind::Events => {
            let mut parts = Vec::new();
            if l.source == EventSource::Saved {
                match (&l.saved, viewers::saved_off(app)) {
                    (_, Some(why)) => parts.push(why.to_string()),
                    (Some(s), None) => {
                        if s.damaged > 0 {
                            parts.push(format!("{} damaged rows skipped", s.damaged));
                        }
                        if let Some(w) = &s.warn {
                            parts.push(w.clone());
                        }
                    }
                    (None, None) => {}
                }
            }
            let (this, saved) = match l.source {
                EventSource::Session => ("[this session]", "saved log"),
                EventSource::Saved => ("this session", "[saved log]"),
            };
            parts.push(format!("{this}  {saved}"));
            parts.push(format!("filter {}", viewers::filters(l.source)[l.filter]));
            parts.extend(search);
            parts
        }
        ListKind::Known
        | ListKind::Gaps
        | ListKind::SpeedTests
        | ListKind::Activity
        | ListKind::ClientActivity => {
            let lead = match l.kind {
                ListKind::Known => "the router's list, not active",
                ListKind::Gaps => "kept by the ledger, never filled",
                ListKind::SpeedTests => "saved on this machine",
                ListKind::Activity => "important events only",
                _ => "this run's client reads",
            };
            let mut parts = vec![lead.to_string()];
            parts.extend(search);
            parts
        }
        ListKind::ProbeTargets => {
            if app.net.replay.is_some() {
                vec!["the recording's targets".to_string()]
            } else {
                vec![
                    "this session's targets".to_string(),
                    "a new host replaces the oldest idle one".to_string(),
                ]
            }
        }
    };
    let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
    dialog::fit_parts(&parts, width)
}

fn level_style(app: &App, r: &ListRow) -> Style {
    let t = &app.theme;
    match r.level {
        Some(LogLevel::Error) => Style::default().fg(t.danger),
        Some(LogLevel::Warn) => Style::default().fg(t.warn),
        _ => Style::default().fg(t.fg),
    }
}

/// What a list says when it has no row to show. A saved log that was not
/// read says why, and one with no readable row says so, before any filter
/// or search: neither could have matched a row the log never gave.
fn empty_text(app: &App, l: &ListState) -> String {
    let unread = l.saved.as_ref().and_then(viewers::read_failed);
    let saved = (l.kind, l.source) == (ListKind::Events, EventSource::Saved);
    if saved {
        if let Some(why) = viewers::saved_off(app).or(unread) {
            return why.into();
        }
        if l.saved
            .as_ref()
            .is_some_and(|s| s.rows.is_empty() && s.damaged > 0)
        {
            return "the saved log holds no readable event".into();
        }
    }
    match (l.kind, l.source) {
        _ if !viewers::query(app).is_empty() => "no row matches the search".into(),
        (ListKind::Events, _) if l.filter > 0 => "no event matches the filter".into(),
        (ListKind::Events, EventSource::Saved) => "the saved log holds no event".into(),
        (ListKind::Events, EventSource::Session) => "no event in this session yet".into(),
        (ListKind::Ledger, _) => "the ledger holds no day yet".into(),
        (ListKind::Known, _) => "every device the router knows is connected".into(),
        (ListKind::ProbeTargets, _) => "the recording holds no target".into(),
        // The panel's own words for an empty list.
        (ListKind::Gaps, _) => format!(
            "no gap over {} among the kept reads",
            crate::usage::span(crate::usage::GAP_SECS)
        ),
        (ListKind::SpeedTests, _) => "No saved tests yet. T runs one; each run is saved.".into(),
        (ListKind::Activity, _) if app.net.replay.is_some() => "Not recorded".into(),
        (ListKind::Activity, _) => "Not measured".into(),
        (ListKind::ClientActivity, _) if app.replaying() => "client reads are not recorded".into(),
        (ListKind::ClientActivity, _) => "no client read yet".into(),
    }
}

pub fn draw_list(f: &mut Frame, body: Rect, app: &App) {
    let Some(l) = &app.list else {
        return;
    };
    let t = &app.theme;
    let rect = dialog::window_rect(body, true, floor_rows(l.kind));
    let width = dialog::text_width(rect);
    let room = dialog::room(rect).saturating_sub(HEAD);
    app.list_page.set(room.max(1));
    let rows = viewers::list_rows(app);
    let sel = viewers::selected(l, &rows);
    let dim = Style::default().fg(t.dim);
    // The search field takes the line that names the search.
    let searching = app
        .input
        .as_ref()
        .is_some_and(|i| i.kind == crate::app::InputKind::ListSearch);
    let mut lines = vec![if searching {
        dialog::field_line(app, width, "")
    } else {
        Line::from(Span::styled(head_line(app, l, width), dim))
    }];
    let (heads, widths) = columns(l);
    let heads: Vec<String> = heads.iter().map(|h| (*h).to_string()).collect();
    let head = if l.full {
        // The whole text keeps its row's other cells above it.
        let cells = rows.get(sel).map(|r| r.cells.clone()).unwrap_or_default();
        let lead: Vec<&str> = cells
            .iter()
            .take(cells.len().saturating_sub(1))
            .map(String::as_str)
            .collect();
        format!(" {}", dialog::fit_parts(&lead, width - 1))
    } else {
        format!(" {}", layout(&heads, widths, width - 1))
    };
    lines.push(Line::from(Span::styled(
        head,
        Style::default().fg(t.title).add_modifier(Modifier::BOLD),
    )));
    let mut hidden = 0;
    if l.full {
        // The whole text, a window of it at a time.
        let text = rows.get(sel).map_or("", |r| r.text.as_str());
        let all = wrap_to_cells(text, width, usize::MAX);
        l.full_lines.set(all.len());
        let top = l.full_top.min(all.len().saturating_sub(room));
        for row in all.iter().skip(top).take(room) {
            lines.push(Line::from(Span::styled(
                row.clone(),
                Style::default().fg(t.fg),
            )));
        }
        hidden = all.len().saturating_sub(top + room);
    } else if rows.is_empty() {
        for row in wrap_to_cells(&empty_text(app, l), width, room) {
            lines.push(Line::from(Span::styled(row, dim)));
        }
    } else {
        // The window holds the row it starts with, so a row that arrives
        // above moves neither it nor the selection, and follows the
        // selection when it leaves the window.
        let held = l
            .top
            .borrow()
            .as_ref()
            .and_then(|k| viewers::position(&rows, k));
        let mut top = held
            .unwrap_or_else(|| app.list_top.get())
            .min(rows.len().saturating_sub(1));
        if sel < top {
            top = sel;
        } else if sel >= top + room {
            top = sel + 1 - room;
        }
        app.list_top.set(top);
        l.top.replace(rows.get(top).and_then(|r| r.key.clone()));
        for (i, r) in rows.iter().enumerate().skip(top).take(room) {
            let selected = i == sel;
            let text = format!(
                "{}{}",
                dialog::marker(app, selected),
                layout(&r.cells, widths, width - 1)
            );
            let text = pad(&text, width);
            let style = if selected {
                dialog::selected_style(t)
            } else {
                level_style(app, r)
            };
            lines.push(Line::from(Span::styled(text, style)));
        }
        hidden = rows.len().saturating_sub(top + room);
    }
    let keys = if searching {
        crate::ui::input_hint(crate::app::InputKind::ListSearch)
            .split(dialog::SEP)
            .collect()
    } else {
        crate::keys::status_hints(app).0
    };
    let title = viewers::list_title(app);
    let title = if width_of(&title) <= dialog::title_room(rect) {
        title
    } else {
        l.kind.title().to_string()
    };
    let d = Dialog {
        title,
        lines,
        hidden,
        keys,
    };
    dialog::draw_dialog(f, body, rect, app, &d);
}
