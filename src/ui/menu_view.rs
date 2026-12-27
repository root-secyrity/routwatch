//! The `:` menu: the tab's lists, then its commands from the key table,
//! drawn through the dialog window. A list row says how many of its rows
//! the panel shows of how many are kept; a command row names its key, what
//! it does and the value its key changes, where the code holds one. The
//! selected row is explained from its key table text: beside the rows when
//! the window has the room, else in two lines under them.

use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::Frame;

use crate::app::App;
use crate::keys::{MenuMark, MenuRow};
use crate::ui::dialog::{self, Dialog};
use crate::ui::tabs::wrap_to_cells;
use crate::ui::widgets::{pad, width_of};
use crate::viewers::{list_len, menu_value, ListKind};

/// The note on a command that asks before it sends or deletes anything.
const ASKS: &str = "asks first";

/// The columns an explanation beside the rows needs; with less it goes
/// under them.
const PANE_MIN: usize = 30;

/// The cells between the rows and the explanation beside them.
const GAP: usize = 2;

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
/// value its key changes or the list's count; empty when there is none.
fn parts(app: &App, row: &MenuRow) -> (String, &'static str, String) {
    match row {
        MenuRow::List(k) => (k.title().to_string(), k.about(), list_count(app, *k)),
        MenuRow::Key(e) => (
            e.keys.to_string(),
            e.short,
            menu_value(app, e).unwrap_or_default(),
        ),
    }
}

/// What the selected row is, as whole parts: what it does, then the value
/// in force and whether it asks first.
fn about(app: &App, row: &MenuRow) -> (String, Vec<String>) {
    match row {
        MenuRow::List(k) => (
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
            (e.full.to_string(), rest)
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

/// The widest key, text and value among the rows.
fn row_widths(app: &App, rows: &[MenuRow]) -> (usize, usize, usize) {
    let (mut kw, mut sw, mut vw) = (0, 0, 0);
    for r in rows {
        let (k, s, v) = parts(app, r);
        kw = kw.max(width_of(&k));
        sw = sw.max(width_of(s));
        vw = vw.max(width_of(&v));
    }
    (kw, sw, vw)
}

/// The explanation of `row` in a pane `width` cells wide.
fn pane_lines(app: &App, row: &MenuRow, width: usize) -> Vec<String> {
    let (text, rest) = about(app, row);
    let mut out = wrap_to_cells(&text, width, usize::MAX);
    if !rest.is_empty() {
        out.push(String::new());
        for r in rest {
            out.extend(wrap_to_cells(&r, width, usize::MAX));
        }
    }
    out
}

/// The explanation of `row` in two lines under the rows, whole parts only:
/// the full text when it fits a line, else the short one.
fn bottom_lines(app: &App, row: &MenuRow, width: usize) -> [String; 2] {
    let (text, rest) = about(app, row);
    let first = if width_of(&text) <= width {
        text
    } else {
        match row {
            MenuRow::Key(e) => dialog::fit_parts(&[e.short], width),
            MenuRow::List(k) => dialog::fit_parts(&[k.about()], width),
        }
    };
    let rest: Vec<&str> = rest.iter().map(String::as_str).collect();
    [first, dialog::fit_parts(&rest, width)]
}

/// The row width at a text width, and the pane's width when the
/// explanation goes beside the rows.
fn layout(app: &App, rows: &[MenuRow], width: usize) -> (usize, Option<usize>) {
    let (kw, sw, vw) = row_widths(app, rows);
    let row = 2 + kw + 2 + sw + if vw > 0 { 2 + vw } else { 0 };
    let pane = width.saturating_sub(row + GAP);
    (row, (pane >= PANE_MIN).then_some(pane))
}

/// The rows the menu takes at a text width: its lines, or its tallest
/// explanation beside them, or its lines with a blank and two lines under
/// them. The same for every selected row, so moving never moves the window.
fn height(app: &App, rows: &[MenuRow], width: usize) -> u16 {
    let lines = items(rows).len().max(1);
    let body = match layout(app, rows, width).1 {
        Some(pane) => rows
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
/// needs; a body too small for them gives the whole body, at its width.
pub fn menu_rect(app: &App, rows: &[MenuRow], body: Rect) -> Rect {
    let first = dialog::window_rect(body, false, 1);
    let rect = dialog::window_rect(body, false, height(app, rows, dialog::text_width(first)));
    if rect.width == first.width {
        rect
    } else {
        dialog::window_rect(body, false, height(app, rows, dialog::text_width(rect)))
    }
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
    let (row_w, pane) = layout(app, rows, width);
    let (kw, sw, _) = row_widths(app, rows);
    let row_w = if pane.is_some() { row_w } else { width };
    let items = items(rows);
    let selected = rows.get(menu.sel);
    // Under the rows, a blank and the explanation's two lines when they go
    // there.
    let list_room = if pane.is_some() {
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
    let mut left: Vec<Vec<Span>> = Vec::new();
    for item in items.iter().skip(top).take(list_room) {
        let i = match item {
            Item::Heading(h) => {
                left.push(vec![Span::styled(
                    pad(h, row_w),
                    Style::default().fg(t.title).add_modifier(Modifier::BOLD),
                )]);
                continue;
            }
            Item::Blank => {
                left.push(vec![Span::raw(" ".repeat(row_w))]);
                continue;
            }
            Item::Row(i) => *i,
        };
        let (keys, short, value) = parts(app, &rows[i]);
        let is_sel = i == menu.sel;
        let text = format!(
            "{} {}  {}",
            dialog::marker(app, is_sel),
            pad(&keys, kw),
            pad(short, sw)
        );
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
        left.push(vec![
            Span::styled(text, style),
            Span::styled(" ".repeat(gap), style),
            Span::styled(value, value_style),
        ]);
    }
    if rows.iter().all(|r| r.entry().is_none()) && list_room > left.len() {
        left.push(vec![Span::styled(
            pad("no command answers on this page now", row_w),
            Style::default().fg(t.dim),
        )]);
    }
    let dim = Style::default().fg(t.dim);
    let mut lines: Vec<Line> = Vec::new();
    match pane {
        Some(pw) => {
            let note = selected.map(|r| pane_lines(app, r, pw)).unwrap_or_default();
            for k in 0..room.min(left.len().max(note.len())) {
                let mut spans = left
                    .get(k)
                    .cloned()
                    .unwrap_or_else(|| vec![Span::raw(" ".repeat(row_w))]);
                if let Some(n) = note.get(k) {
                    spans.push(Span::raw(" ".repeat(GAP)));
                    spans.push(Span::styled(n.clone(), dim));
                }
                lines.push(Line::from(spans));
            }
        }
        None => {
            lines.extend(left.into_iter().map(Line::from));
            while lines.len() < list_room {
                lines.push(Line::from(""));
            }
            lines.push(Line::from(""));
            if let Some(r) = selected {
                for n in bottom_lines(app, r, width) {
                    lines.push(Line::from(Span::styled(n, dim)));
                }
            }
        }
    }
    let hidden = items.len().saturating_sub(top + list_room);
    let (keys, _) = crate::keys::status_hints(app);
    let title = dialog::fit_parts(&["MENU", app.tab.title()], dialog::title_room(rect));
    let d = Dialog {
        title,
        lines,
        hidden,
        keys,
    };
    dialog::draw_dialog(f, body, rect, app, &d);
}
