//! The `:` menu: the tab's lists, then its commands from the key table,
//! drawn through the dialog window. A list row says how many of its rows
//! the panel shows of how many are kept; a command row names its key, what
//! it does and the value its key changes, where the code holds one. The
//! selected row is explained from its key table text, where the window's
//! width puts it (`dialog::pane_split`).

use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::Frame;

use crate::app::App;
use crate::keys::{MenuMark, MenuRow};
use crate::ui::dialog::{self, Dialog};
use crate::ui::tabs::{truncate, wrap_to_cells};
use crate::ui::widgets::{pad, width_of};
use crate::viewers::{list_len, menu_value, ListKind};

/// The note on a command that asks before it sends or deletes anything.
const ASKS: &str = "asks first";

/// A line of the menu: a section's heading, the blank between sections, or
/// a row by its index among the menu's rows.
enum Item {
    Heading(&'static str),
    Blank,
    Row(usize),
}

/// The count a list row carries: the rows its panel shows of the rows kept,
/// or the rows kept when the panel was not drawn or shows them all.
fn list_count(app: &App, kind: ListKind) -> String {
    let total = list_len(app, kind);
    match app.panel_counts.get(kind) {
        Some(shown) if shown < total => format!("{shown} of {total}"),
        _ => total.to_string(),
    }
}

/// The cells of a row: the key or the list's name, what it does, and the
/// value its key changes or the list's count. Beside a pane a list row is
/// its name and count; the pane says what it holds.
fn parts(app: &App, row: &MenuRow, pane: bool) -> (String, &'static str, String) {
    match row {
        MenuRow::List(k) => (
            k.title().to_string(),
            if pane { "" } else { k.about() },
            list_count(app, *k),
        ),
        MenuRow::Key(e) => (
            e.keys.to_string(),
            e.short,
            menu_value(app, e).unwrap_or_default(),
        ),
    }
}

/// What the selected row is, as whole parts: its name, what it does, then
/// the value in force and whether it asks first.
fn about(app: &App, row: &MenuRow) -> (&'static str, String, Vec<String>) {
    match row {
        MenuRow::List(k) => (
            k.title(),
            k.about().to_string(),
            vec![format!("{} kept", list_len(app, *k))],
        ),
        MenuRow::Key(e) => {
            let mut rest = Vec::new();
            if let Some(v) = menu_value(app, e) {
                rest.push(format!("now {v}"));
            }
            if e.menu == MenuMark::Asks {
                rest.push(ASKS.to_string());
            }
            (e.short, e.full.to_string(), rest)
        }
    }
}

/// The menu's lines in order: the Lists section when the tab has one, then
/// Actions.
fn items(rows: &[MenuRow]) -> Vec<Item> {
    let lists = rows
        .iter()
        .filter(|r| matches!(r, MenuRow::List(_)))
        .count();
    let mut out = Vec::new();
    if lists > 0 {
        out.push(Item::Heading("Lists"));
        out.extend((0..lists).map(Item::Row));
        out.push(Item::Blank);
    }
    out.push(Item::Heading("Actions"));
    out.extend((lists..rows.len()).map(Item::Row));
    out
}

/// The explanation of `row` in a pane `width` cells wide, its name first.
/// A value is wrapped whole, however long.
fn pane_lines(app: &App, row: &MenuRow, width: usize) -> Vec<String> {
    let (name, text, rest) = about(app, row);
    let mut out = vec![name.to_string(), String::new()];
    out.extend(wrap_to_cells(&text, width, usize::MAX));
    if !rest.is_empty() {
        out.push(String::new());
        for r in rest {
            out.extend(wrap_to_cells(&r, width, usize::MAX));
        }
    }
    out
}

/// The explanation of `row` in two lines under the rows: the full text
/// when it fits a line, else the short one, then the value and the note. A
/// value too long for its line takes both lines; the row names the command.
fn bottom_lines(app: &App, row: &MenuRow, width: usize) -> Vec<String> {
    let (name, text, rest) = about(app, row);
    let rest = rest.join(dialog::SEP);
    if width_of(&rest) > width {
        // Cut by cells, not at a space, so the value reads on across lines.
        let mut first = String::new();
        let mut chars = rest.chars().peekable();
        while let Some(c) = chars.next_if(|c| width_of(&format!("{first}{c}")) <= width) {
            first.push(c);
        }
        return vec![first, truncate(&chars.collect::<String>(), width)];
    }
    let first = if width_of(&text) <= width {
        text
    } else {
        match row {
            MenuRow::Key(e) => e.short.to_string(),
            MenuRow::List(_) => name.to_string(),
        }
    };
    vec![first, rest]
}

/// The rows the menu takes in `rect`: its lines, or the tallest explanation
/// beside them, or its lines with a blank and two lines under them. Nothing
/// read live enters it, so neither the selection nor a count that grows
/// while the menu is open moves the window.
fn height(app: &App, rows: &[MenuRow], rect: Rect) -> u16 {
    let lines = items(rows).len().max(1);
    let body = match dialog::pane_split(rect) {
        Some((_, pane)) => rows
            .iter()
            .map(|r| pane_lines(app, r, pane).len())
            .max()
            .unwrap_or(0)
            .max(lines),
        None => lines + 1 + 2,
    };
    (body + 4) as u16
}

/// The menu's rect: the width the body gives, then the rows that width
/// needs; a body too small for them gives the whole body.
pub fn menu_rect(app: &App, rows: &[MenuRow], body: Rect) -> Rect {
    dialog::fitted_rect(body, |r| height(app, rows, r))
}

pub fn draw_menu(f: &mut Frame, body: Rect, app: &App) {
    let Some(menu) = &app.menu else {
        return;
    };
    let t = &app.theme;
    let rows = &menu.rows;
    let rect = menu_rect(app, rows, body);
    let room = dialog::room(rect);
    let width = dialog::text_width(rect);
    let split = dialog::pane_split(rect);
    let row_w = split.map_or(width, |(left, _)| left);
    let cells: Vec<_> = rows
        .iter()
        .map(|r| parts(app, r, split.is_some()))
        .collect();
    let kw = cells.iter().map(|c| width_of(&c.0)).max().unwrap_or(0);
    let sw = cells.iter().map(|c| width_of(c.1)).max().unwrap_or(0);
    let items = items(rows);
    let selected = rows.get(menu.sel);
    // Under the rows, a blank and the explanation's two lines when they go
    // there.
    let list_room = if split.is_some() {
        room
    } else {
        room.saturating_sub(3).max(1)
    };
    // The window follows the selection: it starts where the selected row is
    // the last line in view.
    let at = items
        .iter()
        .position(|i| matches!(i, Item::Row(r) if *r == menu.sel))
        .unwrap_or(0);
    let top = at.saturating_sub(list_room.saturating_sub(1));
    let mut left: Vec<Line> = Vec::new();
    for item in items.iter().skip(top).take(list_room) {
        let i = match item {
            Item::Heading(h) => {
                left.push(Line::from(Span::styled(
                    pad(h, row_w),
                    Style::default().fg(t.title).add_modifier(Modifier::BOLD),
                )));
                continue;
            }
            Item::Blank => {
                left.push(Line::from(" ".repeat(row_w)));
                continue;
            }
            Item::Row(i) => *i,
        };
        let (keys, short, value) = &cells[i];
        let is_sel = i == menu.sel;
        let text = format!(
            "{} {}  {}",
            dialog::marker(app, is_sel),
            pad(keys, kw),
            pad(short, sw)
        );
        // The value keeps two cells after the name; one too long for the
        // rest of the row is cut, and the explanation shows it whole.
        let value = truncate(value, row_w.saturating_sub(width_of(&text) + 2));
        let gap = row_w.saturating_sub(width_of(&text) + width_of(&value));
        let style = if is_sel {
            dialog::selected_style(t)
        } else {
            Style::default().fg(t.fg)
        };
        let value_style = if is_sel {
            style
        } else {
            Style::default().fg(t.dim)
        };
        left.push(Line::from(vec![
            Span::styled(text, style),
            Span::styled(" ".repeat(gap), style),
            Span::styled(value, value_style),
        ]));
    }
    if rows.iter().all(|r| r.entry().is_none()) && list_room > left.len() {
        left.push(Line::from(Span::styled(
            pad("no command answers on this page now", row_w),
            Style::default().fg(t.dim),
        )));
    }
    let dim = Style::default().fg(t.dim);
    let lines = match split {
        Some((lw, pw)) => {
            let note = selected
                .map(|r| pane_lines(app, r, pw))
                .unwrap_or_default()
                .into_iter()
                .enumerate()
                .map(|(k, n)| {
                    let style = if k == 0 {
                        Style::default().fg(t.title).add_modifier(Modifier::BOLD)
                    } else {
                        dim
                    };
                    Line::from(Span::styled(n, style))
                })
                .collect();
            dialog::with_pane(app, left, lw, note, room)
        }
        None => {
            let mut lines = left;
            lines.resize(list_room, Line::from(""));
            lines.push(Line::from(""));
            if let Some(r) = selected {
                for n in bottom_lines(app, r, width) {
                    lines.push(Line::from(Span::styled(n, dim)));
                }
            }
            lines
        }
    };
    let hidden = items.len().saturating_sub(top + list_room);
    let (keys, _) = crate::keys::status_hints(app);
    let title = menu_title(app, dialog::title_room(rect));
    let d = Dialog {
        title,
        lines,
        hidden,
        keys,
    };
    dialog::draw_dialog(f, body, rect, app, &d);
}

/// `MENU`, the tab and, on Network, the page (and the Topology view, or
/// Classic). A title wider than `room` drops the tab first, then parts from
/// the end.
pub fn menu_title(app: &App, room: usize) -> String {
    let mut parts = vec!["MENU", app.tab.title()];
    if app.tab == crate::app::Tab::Network {
        let page = app.net.page_kind();
        parts.push(match page {
            _ if app.net.classic => "Classic",
            Some(p) => p.title(),
            None => "",
        });
        if !app.net.classic && page == Some(crate::network::view::NetworkPage::Topology) {
            parts.push(app.net.topo.view.label());
        }
        if width_of(&parts.join(dialog::SEP)) > room {
            parts.remove(1);
        }
    }
    dialog::fit_parts(&parts, room)
}
