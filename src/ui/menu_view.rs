//! The `:` menu: the tab's list, then its commands from the key table, drawn
//! through the dialog window. A list row says how many of its rows the
//! panel shows of how many are kept; a command row names its key, what it
//! does, and whether it asks before it sends or deletes anything.

use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::Frame;

use crate::app::App;
use crate::keys::{MenuMark, MenuRow};
use crate::ui::dialog::{self, Dialog};
use crate::ui::widgets::width_of;
use crate::viewers::{list_len, ListKind};

/// The tag of a command that acts at once, and of one that asks first.
const RUN: &str = "run";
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

/// The cells of a row: the key or the list's name, what it does, and
/// the tag or the count.
fn parts(app: &App, row: &MenuRow) -> (String, &'static str, String) {
    match row {
        MenuRow::List(k) => (k.title().to_string(), k.about(), list_count(app, *k)),
        MenuRow::Key(e) => (
            e.keys.to_string(),
            e.short,
            if e.menu == MenuMark::Asks { ASKS } else { RUN }.to_string(),
        ),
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

/// The cells a list row's count may take as it changes while the menu is
/// open, `9999 of 9999`.
const COUNT_CELLS: usize = 12;

/// The size the menu asks for when it opens: its rows, each whole, with its
/// headings, and room for a list's count to grow.
pub fn want(app: &App, rows: &[MenuRow]) -> (u16, u16) {
    let (mut kw, mut sw, mut tw) = (0, 0, width_of(ASKS));
    if rows.iter().any(|r| matches!(r, MenuRow::List(_))) {
        tw = tw.max(COUNT_CELLS);
    }
    for r in rows {
        let (k, s, tag) = parts(app, r);
        kw = kw.max(width_of(&k));
        sw = sw.max(width_of(s));
        tw = tw.max(width_of(&tag));
    }
    // A marker cell and a space, the keys, two spaces, the text, two
    // spaces, the tag, inside the border and its margins.
    let line = 2 + kw + 2 + sw + 2 + tw;
    let w = (line + 4).max(44) as u16;
    let headings = items(rows).len() - rows.len();
    let h = (rows.len().max(1) + headings + 4) as u16;
    (w, h)
}

pub fn draw_menu(f: &mut Frame, body: Rect, app: &App) {
    let Some(menu) = &app.menu else {
        return;
    };
    let t = &app.theme;
    let rows = &menu.rows;
    let rect = dialog::rect_for(body, menu.want);
    let room = dialog::room(rect);
    let width = dialog::text_width(rect);
    let kw = rows
        .iter()
        .map(|r| width_of(&parts(app, r).0))
        .max()
        .unwrap_or(0);
    let items = items(rows);
    // The window follows the selection: it starts where the selected row is
    // the last line in view.
    let at = items
        .iter()
        .position(|i| matches!(i, Item::Row(r) if *r == menu.sel))
        .unwrap_or(0);
    let top = at.saturating_sub(room.saturating_sub(1));
    let mut lines = Vec::new();
    for item in items.iter().skip(top).take(room) {
        let i = match item {
            Item::Heading(h) => {
                lines.push(Line::from(Span::styled(
                    *h,
                    Style::default().fg(t.title).add_modifier(Modifier::BOLD),
                )));
                continue;
            }
            Item::Blank => {
                lines.push(Line::from(""));
                continue;
            }
            Item::Row(i) => *i,
        };
        let (keys, short, tag) = parts(app, &rows[i]);
        let selected = i == menu.sel;
        let text = format!(
            "{} {}{}  {}",
            dialog::marker(app, selected),
            keys,
            " ".repeat(kw - width_of(&keys)),
            short
        );
        let gap = width
            .saturating_sub(width_of(&text) + width_of(&tag))
            .max(2);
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
    if rows.len() == rows.iter().filter(|r| r.entry().is_none()).count() && room > lines.len() {
        lines.push(Line::from(Span::styled(
            "no command answers on this page now",
            Style::default().fg(t.dim),
        )));
    }
    let hidden = items.len().saturating_sub(top + room);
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
