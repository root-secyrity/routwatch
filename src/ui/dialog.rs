//! The one window the dialogs draw through: a box in the middle of the body
//! with an accent border and a title, its rows, a line for the rows below the
//! window, and a last line naming the window's keys. The screen behind it
//! stays on screen, dimmed, and the readings go on.
//!
//! The size is the caller's ask, never the content's: the same ask gives the
//! same box whatever the rows say, so a window does not jump when a choice
//! changes. A body too small for the ask gives the window the whole body
//! under the tab bar, as the help takes it.

use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Padding, Paragraph};
use ratatui::Frame;

use crate::app::App;
use crate::theme::Theme;
use crate::ui::widgets::width_of;

/// What a window shows.
pub struct Dialog<'a> {
    /// Fitted by the caller to [`title_room`].
    pub title: String,
    /// The rows in view, each fitted to [`text_width`]; at most [`room`].
    pub lines: Vec<Line<'a>>,
    /// Rows the window holds below the last one in view.
    pub hidden: usize,
    /// The window's keys, the first the last to give up its room.
    pub keys: Vec<&'a str>,
}

/// The separator of a line built from parts.
pub const SEP: &str = " · ";

/// The box for an ask of `want` columns and rows: centred in `body`, or the
/// whole body when the ask does not fit it.
pub fn rect_for(body: Rect, want: (u16, u16)) -> Rect {
    let (w, h) = want;
    if w >= body.width || h >= body.height {
        return body;
    }
    Rect {
        x: body.x + (body.width - w) / 2,
        y: body.y + (body.height - h) / 2,
        width: w,
        height: h,
    }
}

/// The smallest viewer: below it a list stops reading as one, so a body
/// that cannot hold it gives the viewer the whole body.
pub const MIN_VIEWER: (u16, u16) = (100, 32);

/// The narrowest menu, form or choice window, for the same reason; from this
/// width on an explanation goes beside the rows.
const MIN_WINDOW_WIDTH: u16 = 90;

/// The one rect of every window, from the body under the tab bar. A viewer
/// takes 85% of each side, at least `MIN_VIEWER`'s width and `height`
/// rows; a menu, a form or a choice window takes 60% of the width, at
/// least `MIN_WINDOW_WIDTH`, and `height` rows, its content's. A side
/// whose floor does not fit gives the window the whole body. Only the
/// terminal moves it: the same body and kind give the same rect.
pub fn window_rect(body: Rect, viewer: bool, height: u16) -> Rect {
    let part = |side: u16, pct: u32| (u32::from(side) * pct / 100) as u16;
    let want = if viewer {
        (
            part(body.width, 85).max(MIN_VIEWER.0),
            part(body.height, 85).max(height),
        )
    } else {
        (part(body.width, 60).max(MIN_WINDOW_WIDTH), height)
    };
    rect_for(body, want)
}

/// The rect of a menu, form or choice window whose rows depend on its text
/// width: the width the body gives, then the rows `rows_at` needs there. A
/// body too short for them gives the whole body, measured again at its width.
pub fn fitted_rect(body: Rect, rows_at: impl Fn(Rect) -> u16) -> Rect {
    let first = window_rect(body, false, 1);
    let rect = window_rect(body, false, rows_at(first));
    if rect.width == first.width {
        rect
    } else {
        window_rect(body, false, rows_at(rect))
    }
}

/// The text columns of a window split for an explanation beside its rows:
/// the rows' and the pane's, a line of three cells between. `None` in a
/// window narrower than `MIN_WINDOW_WIDTH`, where the explanation takes two
/// lines under the rows. The window's width alone decides, on every tab.
pub fn pane_split(rect: Rect) -> Option<(usize, usize)> {
    let width = text_width(rect);
    let pane = width / 3;
    (rect.width >= MIN_WINDOW_WIDTH).then_some((width.saturating_sub(pane + 3), pane))
}

/// `rows`, each padded to `left` cells, beside `pane` over `room` lines,
/// with the dividing line drawn on every one of them.
pub fn with_pane<'a>(
    app: &App,
    rows: Vec<Line<'a>>,
    left: usize,
    pane: Vec<Line<'a>>,
    room: usize,
) -> Vec<Line<'a>> {
    let bar = if app.graph.is_ascii() { " | " } else { " │ " };
    let (mut rows, mut pane) = (rows.into_iter(), pane.into_iter());
    (0..room)
        .map(|_| {
            let mut spans = rows.next().map(|l| l.spans).unwrap_or_default();
            let used: usize = spans.iter().map(|s| s.width()).sum();
            spans.push(Span::raw(" ".repeat(left.saturating_sub(used))));
            spans.push(Span::styled(bar, Style::default().fg(app.theme.dim)));
            spans.extend(pane.next().map(|l| l.spans).unwrap_or_default());
            Line::from(spans)
        })
        .collect()
}

/// The rows of the box left for its body: the borders, the line for the rows
/// below and the key line take the rest.
pub fn room(rect: Rect) -> usize {
    rect.height.saturating_sub(4) as usize
}

/// The columns of text inside the border and its one-cell margins.
pub fn text_width(rect: Rect) -> usize {
    rect.width.saturating_sub(4) as usize
}

/// The columns a title has between the corners and its padding.
pub fn title_room(rect: Rect) -> usize {
    rect.width.saturating_sub(4) as usize
}

/// `parts` joined by the middle dot, whole parts dropped from the end until
/// the line fits `width` cells. Never a part cut in two.
pub fn fit_parts(parts: &[&str], width: usize) -> String {
    let mut out = String::new();
    for p in parts.iter().filter(|p| !p.is_empty()) {
        let next = if out.is_empty() {
            (*p).to_string()
        } else {
            format!("{out}{SEP}{p}")
        };
        if width_of(&next) > width {
            break;
        }
        out = next;
    }
    out
}

/// A panel title that names the rows it hides and how to reach them:
/// `parts` (the panel's own name first) then `shown of total · : opens`. The
/// panel's describing words drop first, from the end; when even its name and
/// the hint do not fit, the hint drops whole and the title is `parts`.
pub fn with_hint(parts: &[&str], shown: usize, total: usize, panel_width: u16) -> String {
    let hint = format!("{shown} of {total}{SEP}: opens");
    let room = panel_width.saturating_sub(4) as usize;
    for keep in (1..=parts.len()).rev() {
        let title = format!("{}{SEP}{hint}", parts[..keep].join(SEP));
        if width_of(&title) <= room {
            return title;
        }
    }
    parts.join(SEP)
}

/// The cell before a row: a marker on the selected one, so a selection does
/// not rest on colour alone.
pub fn marker(app: &App, selected: bool) -> &'static str {
    match (selected, app.graph.is_ascii()) {
        (false, _) => " ",
        (true, false) => "›",
        (true, true) => ">",
    }
}

/// The style of the selected row: the accent behind the text, reversed.
pub fn selected_style(t: &Theme) -> Style {
    Style::default()
        .fg(t.accent)
        .add_modifier(Modifier::REVERSED | Modifier::BOLD)
}

/// The open search drawn on the line it searches: its label, the text in
/// brackets scrolled to keep the cursor inside them, then `extra` and the
/// field's keys as far as they fit whole.
pub fn field_line(app: &App, width: usize, extra: &str) -> Line<'static> {
    let t = &app.theme;
    let Some(i) = &app.input else {
        return Line::default();
    };
    let label = format!(" {}: ", i.label);
    let room = width.saturating_sub(width_of(&label));
    let field = room.min(width_of(&i.value) + 3).max(room.min(16));
    let n = i.value.chars().count();
    let fg = Style::default().fg(t.fg);
    let mut spans = vec![Span::styled(
        label,
        Style::default().fg(t.accent).add_modifier(Modifier::BOLD),
    )];
    spans.extend(crate::ui::form_view::text_spans(
        &i.value,
        n,
        field,
        (true, false),
        fg,
    ));
    // A list names the field's keys on its own key line.
    let hint = match i.kind {
        crate::app::InputKind::ListSearch => "",
        kind => crate::ui::input_hint(kind),
    };
    let parts: Vec<&str> = std::iter::once(extra).chain(hint.split(SEP)).collect();
    let rest = fit_parts(&parts, room.saturating_sub(field + 2));
    spans.push(Span::styled(
        format!("  {rest}"),
        Style::default().fg(t.dim),
    ));
    Line::from(spans)
}

/// The line for the rows below the window.
fn more_line(app: &App, hidden: usize) -> String {
    let arrow = if app.graph.is_ascii() { "v" } else { "▼" };
    format!("{arrow} {hidden} more")
}

/// Draw `d` in `rect` over `body`: the body behind dims, the box clears, and
/// the frame, the rows, the hidden count and the keys follow.
pub fn draw_dialog(f: &mut Frame, body: Rect, rect: Rect, app: &App, d: &Dialog) {
    let t = &app.theme;
    let buf = f.buffer_mut();
    for y in body.top()..body.bottom() {
        for x in body.left()..body.right() {
            let cell = &mut buf[(x, y)];
            cell.set_style(cell.style().add_modifier(Modifier::DIM));
        }
    }
    f.render_widget(Clear, rect);
    let dim = Style::default().fg(t.dim);
    let room = room(rect);
    let width = text_width(rect);
    let mut lines: Vec<Line> = d.lines.iter().take(room).cloned().collect();
    while lines.len() < room {
        lines.push(Line::from(""));
    }
    lines.push(if d.hidden > 0 {
        Line::from(Span::styled(more_line(app, d.hidden), dim))
    } else {
        Line::from("")
    });
    lines.push(Line::from(Span::styled(fit_parts(&d.keys, width), dim)));
    let block = Block::bordered()
        .title(Span::styled(
            format!(" {} ", d.title),
            Style::default().fg(t.title).add_modifier(Modifier::BOLD),
        ))
        .border_style(Style::default().fg(t.accent))
        .padding(Padding::horizontal(1));
    f.render_widget(Paragraph::new(lines).block(block), rect);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{App, View};
    use crate::theme::GraphStyle;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    fn app(theme: &str, graph: GraphStyle) -> App {
        let mut a = App::new(crate::theme::by_name(theme), graph, View::Full, 100, 2000);
        let snap = serde_json::from_str(include_str!("../../fixtures/sample-snapshot.json"))
            .expect("the synthetic fixture parses");
        a.on_snapshot(snap, 0);
        a
    }

    const SIZES: [(u16, u16); 5] = [(60, 12), (80, 24), (100, 28), (120, 40), (212, 68)];

    /// The frame with `d` drawn over the body, as rows of text.
    fn with_dialog(a: &App, w: u16, h: u16, want: (u16, u16), d: &Dialog) -> (Rect, Vec<String>) {
        let mut term = Terminal::new(TestBackend::new(w, h)).expect("test terminal");
        let mut at = Rect::default();
        term.draw(|f| {
            crate::ui::draw(f, a);
            let body = crate::ui::body_rect(f.area());
            at = rect_for(body, want);
            draw_dialog(f, body, at, a, d);
        })
        .expect("draw");
        let buf = term.backend().buffer();
        let rows = (0..h)
            .map(|y| (0..w).map(|x| buf[(x, y)].symbol()).collect::<String>())
            .collect();
        (at, rows)
    }

    fn body_of(n: usize, a: &App) -> Vec<Line<'static>> {
        (0..n)
            .map(|i| {
                Line::from(vec![
                    Span::raw(marker(a, i == 1)),
                    Span::raw(format!("row {i} of the fixture")),
                ])
            })
            .collect()
    }

    #[test]
    fn a_dialog_keeps_its_size_and_fits() {
        let want = (56, 18);
        for (w, h) in SIZES {
            for theme in crate::theme::names() {
                for graph in [GraphStyle::Braille, GraphStyle::Ascii] {
                    let a = app(theme, graph);
                    let plain = crate::ui::render_to_string(&a, w, h);
                    let plain: Vec<&str> = plain.lines().collect();
                    let mut rects = Vec::new();
                    for n in [3usize, 40] {
                        let d = Dialog {
                            title: "A TEST · fixed".into(),
                            lines: body_of(n, &a),
                            hidden: 7,
                            keys: vec!["Esc close", "↑/↓ move", "a much longer key text"],
                        };
                        let (at, rows) = with_dialog(&a, w, h, want, &d);
                        let what = format!("{theme} {graph:?} {w}x{h} n={n}");
                        rects.push(at);
                        // The border's corner sits where the rect says.
                        let corner: String = rows[at.y as usize]
                            .chars()
                            .nth(at.x as usize)
                            .into_iter()
                            .collect();
                        assert_eq!(corner, "┌", "{what}");
                        assert!(rows[at.y as usize].contains("A TEST · fixed"), "{what}");
                        // Every row that fits is drawn whole.
                        let fits = room(at).min(n);
                        for i in 0..fits {
                            let text = format!("row {i} of the fixture");
                            assert!(
                                rows.iter().any(|r| r.contains(&text)),
                                "{what}: {text} missing\n{}",
                                rows.join("\n")
                            );
                        }
                        let mark = if graph.is_ascii() { ">" } else { "›" };
                        if fits > 1 {
                            assert!(
                                rows.iter()
                                    .any(|r| r.contains(&format!("{mark}row 1 of the fixture"))),
                                "{what}: the selected row has no marker"
                            );
                        }
                        // No cut inside the box, and the chrome outside the
                        // body unchanged.
                        for r in &rows[at.y as usize..at.bottom() as usize] {
                            let inside: String = r
                                .chars()
                                .skip(at.x as usize)
                                .take(at.width as usize)
                                .collect();
                            assert!(!inside.contains('…'), "{what}: {inside}");
                        }
                        let body = crate::ui::body_rect(Rect::new(0, 0, w, h));
                        for y in 0..h {
                            if y < body.y || y >= body.bottom() {
                                assert_eq!(
                                    rows[y as usize].trim_end(),
                                    plain[y as usize].trim_end(),
                                    "{what} row {y}"
                                );
                            }
                        }
                        if w == 60 {
                            assert_eq!(at, body, "{what}: a small screen gives the body");
                        }
                    }
                    assert_eq!(rects[0], rects[1], "{theme} {w}x{h}: the box moved");
                }
            }
        }
    }

    /// The sizes the owner set for each terminal: the body under the tab
    /// bar, a viewer, and a menu's width.
    #[test]
    fn a_window_fits_the_terminal() {
        type Case = ((u16, u16), (u16, u16), Option<(u16, u16)>, Option<u16>);
        let cases: [Case; 5] = [
            ((212, 68), (212, 65), Some((180, 55)), Some(127)),
            ((120, 40), (120, 37), Some((102, 32)), Some(90)),
            ((100, 28), (100, 25), None, Some(90)),
            ((80, 24), (80, 21), None, None),
            ((60, 12), (60, 9), None, None),
        ];
        for ((w, h), area, viewer, menu) in cases {
            let body = crate::ui::body_rect(Rect::new(0, 0, w, h));
            assert_eq!((body.width, body.height), area, "{w}x{h} body");
            let v = window_rect(body, true, MIN_VIEWER.1);
            match viewer {
                Some(size) => assert_eq!((v.width, v.height), size, "{w}x{h} viewer"),
                None => assert_eq!(v, body, "{w}x{h}: the viewer fills"),
            }
            let m = window_rect(body, false, 8);
            match menu {
                Some(width) => assert_eq!(m.width, width, "{w}x{h} menu"),
                None => assert_eq!(m, body, "{w}x{h}: the menu fills"),
            }
            // A taller content asks more rows, never more columns.
            assert_eq!(window_rect(body, false, 6).width, m.width);
            // LEDGER: a month of 31 days under its two head rows, where the
            // body holds that many.
            if h >= 40 {
                let ledger = window_rect(body, true, 31 + 2 + 4);
                assert!(room(ledger) >= 31 + 2, "{w}x{h}: {ledger:?}");
            }
        }
    }

    #[test]
    fn fit_parts_drops_whole_parts() {
        assert_eq!(
            fit_parts(&["Esc close", "↑/↓ move"], 40),
            "Esc close · ↑/↓ move"
        );
        assert_eq!(fit_parts(&["Esc close", "↑/↓ move"], 12), "Esc close");
        assert_eq!(fit_parts(&["Esc close", "↑/↓ move"], 3), "");
        assert_eq!(fit_parts(&["a", "", "b"], 10), "a · b");
    }
}
