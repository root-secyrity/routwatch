//! The form window: fields reviewed together before a button acts. Drawn
//! through the dialog window at the size the form asked for when it opened,
//! so a choice or an error never moves it. The focused field carries the
//! dialog's marker, a chosen option and the button Enter presses are in
//! brackets, and the text cursor is a reversed cell, so nothing rests on
//! colour alone.

use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::Frame;

use crate::app::App;
use crate::ui::dialog::{self, Dialog};
use crate::ui::widgets::{pad, width_of};
use crate::viewers::{protocol, FormField, FormKind, FormState};

/// The columns a form asks for.
pub const WIDTH: u16 = 60;

/// The cells before a note or an error line, past the marker column.
const NOTE_INDENT: usize = 3;

/// The note lines a kind draws below its fields, counted into its size.
pub fn note_rows(kind: FormKind) -> usize {
    match kind {
        FormKind::LatencyRun => 2,
    }
}

/// The kind's notes, each under the field it follows: `(field, text)`. A
/// note with nothing to say is an empty line, so the rows below keep their
/// place while the host is typed.
fn notes(app: &App, f: &FormState, room: usize) -> Vec<(usize, String)> {
    use crate::network::engine::{
        MeasureMode, ATTEMPTS, MAX_CONTINUOUS, PERIODIC_ATTEMPTS, PERIODIC_SECS,
    };
    use crate::viewers::{RUN_HOST, RUN_MODE, RUN_PROTOCOL};
    match f.kind {
        FormKind::LatencyRun => {
            let host = f.text(RUN_HOST).unwrap_or_default().trim();
            let kind = if f.chosen(RUN_PROTOCOL) == Some(1) {
                crate::network::ProbeKind::Tcp
            } else {
                crate::network::ProbeKind::Icmp
            };
            let replaces = if crate::network::probe::validate_target(host).is_err() {
                String::new()
            } else {
                match app.net.replaced_by(host, kind) {
                    Ok(gone) if gone.is_empty() => String::new(),
                    Ok(gone) => {
                        let names: Vec<String> = gone
                            .iter()
                            .map(|k| format!("{} {}", k.target.host, protocol(k.kind)))
                            .collect();
                        let all = format!("replaces {}", names.join(" and "));
                        if width_of(&all) <= room {
                            all
                        } else {
                            format!("replaces {} stored targets", gone.len())
                        }
                    }
                    Err(why) => why,
                }
            };
            let mode = match f.chosen(RUN_MODE) {
                Some(1) => MeasureMode::Periodic,
                Some(2) => MeasureMode::Continuous,
                _ => MeasureMode::Manual,
            };
            let about = match mode {
                MeasureMode::Manual => format!("one run of {ATTEMPTS} attempts, then it stops"),
                MeasureMode::Periodic => format!(
                    "an attempt every {} min, {PERIODIC_ATTEMPTS} times; x stops it",
                    PERIODIC_SECS / 60
                ),
                MeasureMode::Continuous => {
                    format!("an attempt a second until x, {MAX_CONTINUOUS} at most")
                }
            };
            vec![(RUN_HOST, replaces), (RUN_MODE, about)]
        }
    }
}

/// The label column: the longest label and a gap before the value.
fn label_width(f: &FormState) -> usize {
    f.fields
        .iter()
        .map(|x| match x {
            FormField::Text { label, .. } | FormField::Choice { label, .. } => width_of(label),
        })
        .max()
        .unwrap_or(0)
        + 2
}

/// A text field in `width` cells: brackets around the value, the window of
/// it that holds the cursor, the cursor a reversed cell when focused.
fn text_spans(
    value: &str,
    cursor: usize,
    width: usize,
    (focused, fresh): (bool, bool),
    base: Style,
) -> Vec<Span<'static>> {
    let inner = width.saturating_sub(2).max(1);
    let chars: Vec<char> = value.chars().collect();
    // The cursor may stand after the last character, so the window holds
    // one more cell than the text.
    let start = (cursor + 1).saturating_sub(inner);
    let shown: String = chars.iter().skip(start).take(inner).collect();
    let mut out = vec![Span::styled("[", base)];
    if focused && fresh {
        // The text a letter replaces is reversed whole, as a selection.
        let used = width_of(&shown);
        out.push(Span::styled(shown, base.add_modifier(Modifier::REVERSED)));
        out.push(Span::styled(" ".repeat(inner.saturating_sub(used)), base));
    } else if focused {
        let at = cursor - start;
        let before: String = shown.chars().take(at).collect();
        let under: String = shown.chars().nth(at).map_or(" ".into(), String::from);
        let after: String = shown.chars().skip(at + 1).collect();
        let used = width_of(&before) + width_of(&under) + width_of(&after);
        out.push(Span::styled(before, base));
        out.push(Span::styled(under, base.add_modifier(Modifier::REVERSED)));
        out.push(Span::styled(
            format!("{after}{}", " ".repeat(inner.saturating_sub(used))),
            base,
        ));
    } else {
        out.push(Span::styled(pad(&shown, inner), base));
    }
    out.push(Span::styled("]", base));
    out
}

/// A choice: every option, the chosen one in brackets, the others padded
/// to the same cells so nothing moves when the choice changes.
fn choice_text(options: &[&str], chosen: usize) -> String {
    options
        .iter()
        .enumerate()
        .map(|(i, o)| {
            if i == chosen {
                format!("[{o}]")
            } else {
                format!(" {o} ")
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The button row: the one Enter presses in brackets.
fn buttons_text(f: &FormState) -> String {
    let pressed = f.pressed();
    f.buttons
        .iter()
        .enumerate()
        .map(|(i, b)| {
            if i == pressed {
                format!("[ {b} ]")
            } else {
                format!("  {b}  ")
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The form's lines in order, and the index of the line the focus is on.
fn lines<'a>(app: &App, f: &FormState, width: usize) -> (Vec<Line<'a>>, usize) {
    let t = &app.theme;
    let fg = Style::default().fg(t.fg);
    let dim = Style::default().fg(t.dim);
    let lw = label_width(f);
    let notes = notes(app, f, width.saturating_sub(NOTE_INDENT));
    let mut out: Vec<Line> = Vec::new();
    let mut at = 0;
    for (i, field) in f.fields.iter().enumerate() {
        let focused = f.focus == i;
        if focused {
            at = out.len();
        }
        let label = match field {
            FormField::Text { label, .. } | FormField::Choice { label, .. } => *label,
        };
        let style = if focused {
            Style::default().fg(t.accent).add_modifier(Modifier::BOLD)
        } else {
            fg
        };
        let mut spans = vec![Span::styled(
            format!("{}{}", dialog::marker(app, focused), pad(label, lw)),
            style,
        )];
        let room = width.saturating_sub(1 + lw);
        match field {
            FormField::Text { value, cursor, .. } => {
                spans.extend(text_spans(value, *cursor, room, (focused, f.fresh), fg));
            }
            FormField::Choice {
                options, chosen, ..
            } => spans.push(Span::styled(choice_text(options, *chosen), fg)),
        }
        out.push(Line::from(spans));
        if let Some((_, msg)) = f.error.as_ref().filter(|(e, _)| *e == i) {
            out.push(Line::from(Span::styled(
                format!("{}{msg}", " ".repeat(NOTE_INDENT)),
                Style::default().fg(t.danger),
            )));
        }
        for (_, n) in notes.iter().filter(|(after, _)| *after == i) {
            out.push(Line::from(Span::styled(
                format!("{}{n}", " ".repeat(NOTE_INDENT)),
                dim,
            )));
        }
    }
    // The lines an absent error and absent notes would take stay blank, so
    // the button row keeps its place.
    let fixed = f.fields.len() + note_rows(f.kind) + 1;
    while out.len() < fixed {
        out.push(Line::from(""));
    }
    out.push(Line::from(""));
    let on_buttons = f.focus >= f.fields.len();
    if on_buttons {
        at = out.len();
    }
    out.push(Line::from(Span::styled(
        format!("{}{}", dialog::marker(app, on_buttons), buttons_text(f)),
        if on_buttons {
            Style::default().fg(t.accent).add_modifier(Modifier::BOLD)
        } else {
            fg
        },
    )));
    (out, at)
}

pub fn draw_form(f: &mut Frame, body: Rect, app: &App) {
    let Some(form) = &app.form else {
        return;
    };
    let rect = dialog::rect_for(body, form.want);
    let width = dialog::text_width(rect);
    let room = dialog::room(rect).max(1);
    let (all, at) = lines(app, form, width);
    // A short body scrolls the rows so the focused one stays in view.
    let top = (at + 1)
        .saturating_sub(room)
        .min(all.len().saturating_sub(room));
    let shown: Vec<Line> = all.iter().skip(top).take(room).cloned().collect();
    let hidden = all.len().saturating_sub(top + room);
    let (keys, _) = crate::keys::status_hints(app);
    let title = if width_of(form.title) <= dialog::title_room(rect) {
        form.title.to_string()
    } else {
        String::new()
    };
    let d = Dialog {
        title,
        lines: shown,
        hidden,
        keys,
    };
    dialog::draw_dialog(f, body, rect, app, &d);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::View;
    use crate::viewers::form_key;
    use ratatui::backend::TestBackend;
    use ratatui::crossterm::event::KeyCode;
    use ratatui::Terminal;

    const SIZES: [(u16, u16); 5] = [(60, 12), (80, 24), (100, 28), (120, 40), (212, 68)];

    fn app() -> App {
        let mut a = App::new(
            crate::theme::by_name("default"),
            crate::theme::GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        let snap = serde_json::from_str(include_str!("../../fixtures/sample-snapshot.json"))
            .expect("the synthetic fixture parses");
        a.on_snapshot(snap, 0);
        a
    }

    fn sample() -> FormState {
        FormState::new(
            FormKind::LatencyRun,
            "A test form",
            vec![
                FormField::Text {
                    label: "Host",
                    value: "example.com".into(),
                    cursor: 11,
                },
                FormField::Choice {
                    label: "Protocol",
                    options: vec!["ICMP", "TCP 443"],
                    chosen: 0,
                },
            ],
            vec!["Start", "Select only", "Cancel"],
        )
    }

    /// The frame as rows of text, and the rect the form took.
    fn frame(a: &App, w: u16, h: u16) -> (Rect, Vec<String>) {
        let mut term = Terminal::new(TestBackend::new(w, h)).expect("test terminal");
        let mut at = Rect::default();
        term.draw(|f| {
            crate::ui::draw(f, a);
            let body = crate::ui::body_rect(f.area());
            at = dialog::rect_for(body, a.form.as_ref().expect("a form").want);
        })
        .expect("draw");
        let buf = term.backend().buffer();
        let rows = (0..h)
            .map(|y| (0..w).map(|x| buf[(x, y)].symbol()).collect::<String>())
            .collect();
        (at, rows)
    }

    #[test]
    fn a_form_reaches_every_field() {
        let mut a = app();
        a.form = Some(sample());
        let focus = |a: &App| a.form.as_ref().unwrap().focus;
        // Down walks every field, then the button row, and stops there.
        for want in [1, 2, 2] {
            form_key(&mut a, KeyCode::Down);
            assert_eq!(focus(&a), want);
        }
        for want in [1, 0, 0] {
            form_key(&mut a, KeyCode::Up);
            assert_eq!(focus(&a), want);
        }
        // Left and Right step the choice both ways and wrap.
        form_key(&mut a, KeyCode::Down);
        form_key(&mut a, KeyCode::Right);
        assert_eq!(a.form.as_ref().unwrap().chosen(1), Some(1));
        form_key(&mut a, KeyCode::Right);
        assert_eq!(a.form.as_ref().unwrap().chosen(1), Some(0));
        form_key(&mut a, KeyCode::Left);
        assert_eq!(a.form.as_ref().unwrap().chosen(1), Some(1));
        // On the button row they choose the button Enter presses.
        form_key(&mut a, KeyCode::Down);
        form_key(&mut a, KeyCode::Right);
        assert_eq!(a.form.as_ref().unwrap().pressed(), 1);
        // An error under a field keeps the box and the text where they are.
        for (w, h) in SIZES {
            for graph in [
                crate::theme::GraphStyle::Braille,
                crate::theme::GraphStyle::Ascii,
            ] {
                let mut a = app();
                a.graph = graph;
                a.form = Some(sample());
                let (before, rows) = frame(&a, w, h);
                let what = format!("{w}x{h} {graph:?}");
                assert!(rows.iter().any(|r| r.contains("example.com")), "{what}");
                a.form.as_mut().unwrap().error = Some((0, "not a host".into()));
                let (after, rows) = frame(&a, w, h);
                assert_eq!(before, after, "{what}: the error moved the box");
                assert!(rows.iter().any(|r| r.contains("example.com")), "{what}");
                assert!(
                    rows.iter().any(|r| r.contains("not a host")),
                    "{what}: the error is not drawn\n{}",
                    rows.join("\n")
                );
                assert_eq!(a.form.as_ref().unwrap().text(0), Some("example.com"));
            }
        }
    }

    /// A Latency session with `n` loopback streams stored, the last
    /// selected, its own probe pool and preview off.
    fn stored(n: usize) -> App {
        let mut a = app();
        a.net.isolate_probes();
        a.net.preview = false;
        a.select_tab(crate::app::Tab::Network);
        a.net.classic = false;
        a.net.page = crate::network::view::NetworkPage::Latency.index();
        for i in 1..=n {
            a.net.target(&format!("127.0.0.{i}")).expect("loopback");
        }
        a
    }

    fn type_host(a: &mut App, host: &str) {
        for _ in 0..80 {
            form_key(a, KeyCode::Backspace);
        }
        for c in host.chars() {
            form_key(a, KeyCode::Char(c));
        }
    }

    #[test]
    fn a_full_store_names_what_it_replaces() {
        use crate::network::store::STREAMS;
        for tcp in [false, true] {
            let mut a = stored(STREAMS);
            let before: Vec<String> = a
                .net
                .streams()
                .iter()
                .map(|(k, _, _)| crate::viewers::target_id(k))
                .collect();
            assert_eq!(before.len(), STREAMS);
            a.open_form(FormKind::LatencyRun);
            type_host(&mut a, "127.0.1.1");
            if tcp {
                form_key(&mut a, KeyCode::Down);
                form_key(&mut a, KeyCode::Right);
            }
            let (_, rows) = frame(&a, 120, 40);
            let line = rows
                .iter()
                .find(|r| r.contains("replaces "))
                .unwrap_or_else(|| panic!("tcp={tcp}: no replace line\n{}", rows.join("\n")))
                .clone();
            let named: Vec<String> = before
                .iter()
                .filter(|id| {
                    let (proto, host) = id.rsplit_once(' ').unwrap();
                    line.contains(&format!("{host} {proto}"))
                })
                .cloned()
                .collect();
            assert_eq!(named.len(), if tcp { 2 } else { 1 }, "tcp={tcp}: {line}");
            form_key(&mut a, KeyCode::Enter);
            assert!(a.form.is_none(), "tcp={tcp}: Start closes the form");
            let after: Vec<String> = a
                .net
                .streams()
                .iter()
                .map(|(k, _, _)| crate::viewers::target_id(k))
                .collect();
            let gone: Vec<String> = before
                .iter()
                .filter(|b| !after.contains(b))
                .cloned()
                .collect();
            assert_eq!(
                gone, named,
                "tcp={tcp}: the streams named are the streams removed"
            );
            a.net.cancel();
        }
    }

    #[test]
    fn forms_never_cut() {
        use crate::viewers::ListKind;
        for (w, h) in SIZES {
            for theme in crate::theme::names() {
                for graph in [
                    crate::theme::GraphStyle::Braille,
                    crate::theme::GraphStyle::Ascii,
                ] {
                    let mut a = stored(crate::network::store::STREAMS);
                    a.theme = crate::theme::by_name(theme);
                    a.graph = graph;
                    let what = format!("{theme} {graph:?} {w}x{h}");
                    let mut frames = Vec::new();
                    a.open_form(FormKind::LatencyRun);
                    type_host(&mut a, "127.0.1.1");
                    for focus in 0..=3 {
                        a.form.as_mut().unwrap().focus = focus;
                        frames.push((format!("focus {focus}"), frame(&a, w, h)));
                    }
                    a.form.as_mut().unwrap().error = Some((0, "not a host name or address".into()));
                    frames.push(("error".into(), frame(&a, w, h)));
                    let rect = frames[0].1 .0;
                    for (name, (at, rows)) in &frames {
                        assert_eq!(*at, rect, "{what} {name}: the box moved");
                        let inside: Vec<String> = rows[at.y as usize..at.bottom() as usize]
                            .iter()
                            .map(|r| {
                                r.chars()
                                    .skip(at.x as usize)
                                    .take(at.width as usize)
                                    .collect()
                            })
                            .collect();
                        assert!(
                            inside.iter().all(|r| !r.contains('…')),
                            "{what} {name}: cut\n{}",
                            inside.join("\n")
                        );
                        if w >= 80 {
                            let last = &inside[inside.len() - 2];
                            assert!(
                                last.contains("Esc close") && last.contains("Enter press"),
                                "{what} {name}: {last}"
                            );
                        }
                    }
                    a.form = None;
                    a.open_list(ListKind::ProbeTargets);
                    let mut term = Terminal::new(TestBackend::new(w, h)).expect("test terminal");
                    term.draw(|f| crate::ui::draw(f, &a)).expect("draw");
                    let buf = term.backend().buffer();
                    let text: String = (0..h)
                        .map(|y| (0..w).map(|x| buf[(x, y)].symbol()).collect::<String>() + "\n")
                        .collect();
                    let body = crate::ui::body_rect(Rect::new(0, 0, w, h));
                    let rect =
                        dialog::rect_for(body, (72, (crate::network::store::STREAMS + 7) as u16));
                    for line in text
                        .lines()
                        .skip(rect.y as usize)
                        .take(rect.height as usize)
                    {
                        let inside: String = line
                            .chars()
                            .skip(rect.x as usize)
                            .take(rect.width as usize)
                            .collect();
                        assert!(!inside.contains('…'), "{what} TARGETS: {inside}");
                    }
                    if w >= 80 {
                        assert!(text.contains("Enter start"), "{what} TARGETS keys\n{text}");
                    }
                    a.net.cancel();
                }
            }
        }
    }
}
