//! The `:` menu: the commands of the tab in view, from the key table, drawn
//! through the dialog window. A command row names its key, what it does,
//! and whether it asks before it sends or deletes anything.

use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::Frame;

use crate::app::App;
use crate::keys::{menu_rows, MenuMark, MenuRow};
use crate::ui::dialog::{self, Dialog};
use crate::ui::widgets::width_of;

/// The tag of a command that acts at once, and of one that asks first.
const RUN: &str = "run";
const ASKS: &str = "asks first";

/// The menu's own rows before its commands: the heading and a blank line.
const HEAD_ROWS: usize = 2;

/// The text of one command row: keys, what it does, and its tag.
fn parts(row: &MenuRow) -> (&'static str, &'static str, &'static str) {
    match row {
        MenuRow::Key(e) => (
            e.keys,
            e.short,
            if e.menu == MenuMark::Asks { ASKS } else { RUN },
        ),
    }
}

/// The size the menu asks for: its rows at opening, each whole.
fn want(rows: &[MenuRow], at_open: usize) -> (u16, u16) {
    let (mut kw, mut sw) = (0, 0);
    for r in rows {
        let (k, s, _) = parts(r);
        kw = kw.max(width_of(k));
        sw = sw.max(width_of(s));
    }
    // A marker cell, the keys, two spaces, the text, two spaces, the tag,
    // inside the border and its margins.
    let line = 1 + 1 + kw + 2 + sw + 2 + width_of(ASKS);
    let w = (line + 4).max(44) as u16;
    let h = (at_open.max(1) + HEAD_ROWS + 4) as u16;
    (w, h)
}

pub fn draw_menu(f: &mut Frame, body: Rect, app: &App) {
    let Some(menu) = &app.menu else {
        return;
    };
    let t = &app.theme;
    let rows = menu_rows(app);
    let rect = dialog::rect_for(body, want(&rows, menu.rows_at_open));
    let room = dialog::room(rect).saturating_sub(HEAD_ROWS);
    let width = dialog::text_width(rect);
    let kw = rows.iter().map(|r| width_of(parts(r).0)).max().unwrap_or(0);
    // The window follows the selection: it starts where the selected row is
    // the last in view.
    let top = menu.sel.saturating_sub(room.saturating_sub(1));
    let mut lines = vec![
        Line::from(Span::styled(
            "Actions",
            Style::default().fg(t.title).add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
    ];
    if rows.is_empty() {
        lines.push(Line::from(Span::styled(
            "no command answers on this page now",
            Style::default().fg(t.dim),
        )));
    }
    for (i, row) in rows.iter().enumerate().skip(top).take(room) {
        let (keys, short, tag) = parts(row);
        let selected = i == menu.sel;
        let text = format!(
            "{} {}{}  {}",
            dialog::marker(app, selected),
            keys,
            " ".repeat(kw - width_of(keys)),
            short
        );
        let gap = width.saturating_sub(width_of(&text) + width_of(tag)).max(2);
        let style = if selected {
            dialog::selected_style(t)
        } else {
            Style::default().fg(t.fg)
        };
        let tag_style = if selected {
            style
        } else if tag == ASKS {
            Style::default().fg(t.warn)
        } else {
            Style::default().fg(t.dim)
        };
        lines.push(Line::from(vec![
            Span::styled(text, style),
            Span::styled(" ".repeat(gap), style),
            Span::styled(tag, tag_style),
        ]));
    }
    let hidden = rows.len().saturating_sub(top + room);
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
