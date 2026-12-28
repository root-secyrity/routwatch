//! The choice window: every value a key steps through, the one in force in
//! brackets and the selected one with the dialog's marker, so neither rests
//! on colour, and a line on what the selected value does. Its size comes
//! from its values and the lines for that note, so moving never moves it.

use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::Frame;

use crate::app::App;
use crate::ui::dialog::{self, Dialog};
use crate::ui::widgets::width_of;
use crate::viewers::{choice_about, choice_values, ChoiceKind};

/// The rows the note on the selected value takes, kept from the opening.
const ABOUT_ROWS: usize = 2;

/// The rows a choice window of `kind` takes: its values, a blank line, the
/// note, inside the frame, the more line and the key line.
pub fn height(app: &App, kind: ChoiceKind) -> u16 {
    (choice_values(app, kind).0.len() + 1 + ABOUT_ROWS + 4) as u16
}

pub fn draw_choice(f: &mut Frame, body: Rect, app: &App) {
    let Some(c) = app.choice else {
        return;
    };
    let t = &app.theme;
    let rect = dialog::window_rect(body, false, height(app, c.kind));
    let width = dialog::text_width(rect);
    let room = dialog::room(rect).max(1);
    let (values, now) = choice_values(app, c.kind);
    // No preset is in force before one is loaded, so none is bracketed.
    let now = (c.kind != ChoiceKind::Preset || app.preset_cursor.is_some()).then_some(now);
    let all: Vec<Line> = values
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let selected = i == c.sel;
            let text = if Some(i) == now {
                format!("{}[{v}]", dialog::marker(app, selected))
            } else {
                format!("{} {v} ", dialog::marker(app, selected))
            };
            let style = if selected {
                dialog::selected_style(t)
            } else {
                Style::default().fg(t.fg)
            };
            Line::from(Span::styled(text, style))
        })
        .collect();
    // A short body scrolls the values and keeps the note on the selected
    // one in view under them.
    let value_room = room.saturating_sub(1 + ABOUT_ROWS).max(1);
    let top = (c.sel + 1)
        .saturating_sub(value_room)
        .min(all.len().saturating_sub(value_room));
    let mut lines: Vec<Line> = all.iter().skip(top).take(value_room).cloned().collect();
    let hidden = all.len().saturating_sub(top + value_room);
    lines.push(Line::from(""));
    for row in crate::ui::tabs::wrap_to_cells(&choice_about(c.kind, c.sel), width, ABOUT_ROWS) {
        lines.push(Line::from(Span::styled(row, Style::default().fg(t.dim))));
    }
    let (keys, _) = crate::keys::status_hints(app);
    let title = c.kind.title();
    let d = Dialog {
        title: if width_of(title) <= dialog::title_room(rect) {
            title.to_string()
        } else {
            String::new()
        },
        lines,
        hidden,
        keys,
    };
    dialog::draw_dialog(f, body, rect, app, &d);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::View;
    use crate::theme::GraphStyle;

    const SIZES: [(u16, u16); 5] = [(60, 12), (80, 24), (100, 28), (120, 40), (212, 68)];

    fn app(theme: &str, graph: GraphStyle) -> App {
        let mut a = App::new(crate::theme::by_name(theme), graph, View::Full, 100, 2000);
        let snap = serde_json::from_str(include_str!("../../fixtures/sample-snapshot.json"))
            .expect("the synthetic fixture parses");
        a.on_snapshot(snap, 0);
        a
    }

    /// Every value and its note drawn whole at every size, theme and graph
    /// style, the box the same for every selection, and the window's keys on
    /// its last line from 80 columns.
    #[test]
    fn choices_never_cut() {
        for kind in [
            ChoiceKind::Window,
            ChoiceKind::Mode,
            ChoiceKind::Theme,
            ChoiceKind::Sort,
            ChoiceKind::DashShown,
            ChoiceKind::ClientsShown,
            ChoiceKind::Lane,
            ChoiceKind::CorrFilter,
            ChoiceKind::View,
            ChoiceKind::BandMode,
            ChoiceKind::NrOption,
            ChoiceKind::Preset,
        ] {
            for (w, h) in SIZES {
                for theme in crate::theme::names() {
                    for graph in [GraphStyle::Braille, GraphStyle::Ascii] {
                        let mut a = app(theme, graph);
                        a.open_choice(kind);
                        let (values, _) = choice_values(&a, kind);
                        let body = crate::ui::body_rect(Rect::new(0, 0, w, h));
                        let rect = dialog::window_rect(body, false, height(&a, kind));
                        for (sel, value) in values.iter().enumerate() {
                            a.choice.as_mut().unwrap().sel = sel;
                            let screen = crate::ui::render_to_string(&a, w, h);
                            let what = format!("{kind:?} {theme} {graph:?} {w}x{h} sel {sel}");
                            let rows: Vec<String> = screen
                                .lines()
                                .skip(rect.y as usize)
                                .take(rect.height as usize)
                                .map(|r| {
                                    r.chars()
                                        .skip(rect.x as usize)
                                        .take(rect.width as usize)
                                        .collect()
                                })
                                .collect();
                            assert!(
                                rows.iter().all(|r| !r.contains('…')),
                                "{what}\n{}",
                                rows.join("\n")
                            );
                            assert!(
                                rows.iter().any(|r| r.contains(value.as_str())),
                                "{what}: the selected value is not drawn"
                            );
                            let about = choice_about(kind, sel);
                            let last = about.split_whitespace().last().unwrap();
                            assert!(rows.iter().any(|r| r.contains(last)), "{what}: {about}");
                            if w >= 80 {
                                let keys = &rows[rows.len() - 2];
                                assert!(
                                    keys.contains("Esc close") && keys.contains("Enter choose"),
                                    "{what}: {keys}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }
}
