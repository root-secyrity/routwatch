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
use crate::ui::tabs::{truncate, wrap_to_cells};
use crate::ui::widgets::{pad, width_of};
use crate::viewers::{form_refusals, protocol, FormField, FormKind, FormState};

/// The cells before a note or an error line, past the marker column.
const NOTE_INDENT: usize = 3;

/// The note lines a kind draws below its fields, counted into its size.
pub fn note_rows(kind: FormKind) -> usize {
    match kind {
        FormKind::LatencyRun => 2,
        FormKind::DnsName | FormKind::Ping | FormKind::RouterDns | FormKind::Reboot => 0,
    }
}

/// The kind's notes, each under the field it follows: `(field, text)`. A
/// note with nothing to say is an empty line, so the rows below keep their
/// place while the host is typed.
fn notes(app: &App, f: &FormState, room: usize) -> Vec<(usize, String)> {
    use crate::network::engine::MeasureMode;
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
                    Ok(None) => String::new(),
                    Ok(Some(k)) => {
                        let all = format!("replaces {} {}", k.target.host, protocol(k.kind));
                        if width_of(&all) <= room {
                            all
                        } else {
                            "replaces a stored target".into()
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
            let about = crate::viewers::mode_about(mode);
            vec![(RUN_HOST, replaces), (RUN_MODE, about)]
        }
        FormKind::DnsName | FormKind::Ping | FormKind::RouterDns | FormKind::Reboot => Vec::new(),
    }
}

/// The label column: the longest label and a gap before the value.
fn label_width(f: &FormState) -> usize {
    f.fields
        .iter()
        .map(|x| match x {
            FormField::Text { label, .. } | FormField::Choice { label, .. } => width_of(label),
            FormField::Pick { .. } => 0,
        })
        .max()
        .unwrap_or(0)
        + 2
}

/// A text field in `width` cells: brackets around the value, the window of
/// it that holds the cursor, the cursor a reversed cell when focused.
pub(crate) fn text_spans(
    value: &str,
    cursor: usize,
    width: usize,
    (focused, fresh): (bool, bool),
    base: Style,
) -> Vec<Span<'static>> {
    use unicode_width::UnicodeWidthChar;
    let inner = width.saturating_sub(2).max(1);
    let chars: Vec<(char, usize)> = value
        .chars()
        .map(|c| (c, UnicodeWidthChar::width(c).unwrap_or(0)))
        .collect();
    // The window is counted in cells and ends on the cursor's cell, which
    // stands after the last character when the cursor is at the end.
    let cursor = cursor.min(chars.len());
    let mut used = chars.get(cursor).map_or(1, |c| c.1.max(1));
    let mut start = cursor;
    while start > 0 && used + chars[start - 1].1 <= inner {
        start -= 1;
        used += chars[start].1;
    }
    let mut cells = 0;
    let shown: String = chars[start..]
        .iter()
        .take_while(|(_, w)| {
            cells += w;
            cells <= inner
        })
        .map(|(c, _)| *c)
        .collect();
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
        let mut after: String = shown.chars().skip(at + 1).collect();
        // A wide character after the cursor may not fit the last cell.
        while width_of(&before) + width_of(&under) + width_of(&after) > inner {
            after.pop();
        }
        let used = width_of(&before) + width_of(&under) + width_of(&after);
        out.push(Span::styled(before, base));
        out.push(Span::styled(under, base.add_modifier(Modifier::REVERSED)));
        out.push(Span::styled(
            format!("{after}{}", " ".repeat(inner.saturating_sub(used))),
            base,
        ));
    } else {
        let used = width_of(&shown);
        out.push(Span::styled(
            format!("{shown}{}", " ".repeat(inner.saturating_sub(used))),
            base,
        ));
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

/// The rows an error takes under its field at a text width: as many as the
/// kind's longest refusal wraps to there, so no refusal moves the buttons
/// and no empty rows wait for one that cannot come.
pub fn error_rows(kind: FormKind, width: usize) -> usize {
    form_refusals(kind)
        .iter()
        .map(|m| wrap_to_cells(m, width.saturating_sub(NOTE_INDENT), usize::MAX).len())
        .max()
        .unwrap_or(0)
}

/// The rows a form takes in `rect`: its fields, notes and error rows, a
/// blank and the buttons, its explanation beside them or under them, inside
/// the frame, the more line and the key line. It changes with the terminal
/// alone.
pub fn form_height(f: &FormState, rect: Rect) -> u16 {
    let about = explained(f.kind);
    let split = dialog::pane_split(rect).filter(|_| about.is_some());
    let width = split.map_or(dialog::text_width(rect), |(left, _)| left);
    let rows = field_rows(f) + note_rows(f.kind) + error_rows(f.kind, width) + 2;
    let rows = match (about, split) {
        (Some((pane, _)), Some((_, pw))) => rows.max(pane_text(&pane, pw).len()),
        (Some(_), None) => rows + 3,
        _ => rows,
    };
    (rows + 4) as u16
}

/// The lines the fields take: one each, a pick its heading, its lines and
/// the typed line's field.
fn field_rows(f: &FormState) -> usize {
    f.fields
        .iter()
        .map(|x| match x {
            FormField::Pick { options, .. } => options.len() + 3,
            _ => 1,
        })
        .sum()
}

/// The last line of a pick, the one whose field takes a typed text.
const TYPE_ANOTHER: &str = "type another…";

/// What a form explains beside its fields, or in two lines under them in a
/// narrow window: the pane's lines and the narrow text. The run form says
/// what it needs in its notes.
fn explained(kind: FormKind) -> Option<(Vec<String>, String)> {
    use crate::network::dns::MAX_QUERIES;
    match kind {
        FormKind::LatencyRun | FormKind::Ping => None,
        FormKind::Reboot => Some((
            vec![
                "About".into(),
                String::new(),
                "The router restarts: this drops the connection.".into(),
                String::new(),
                "Restart needs REBOOT typed exactly, and --allow-write.".into(),
            ],
            "This drops the connection: Restart needs REBOOT typed exactly, and --allow-write."
                .into(),
        )),
        FormKind::RouterDns => Some((
            vec![
                "About".into(),
                String::new(),
                "The pair the router's DHCP hands to every device.".into(),
                String::new(),
                "Review  opens set dns?".into(),
                "y       writes it".into(),
                String::new(),
                "Two IPv4 addresses; a pair pasted into Primary fills both.".into(),
            ],
            "Review opens set dns?, then y writes it: two IPv4 addresses, a pasted pair fills both."
                .into(),
        )),
        FormKind::DnsName => Some((
            vec![
                "About".into(),
                String::new(),
                "The name every resolver is asked for. Use one you know exists.".into(),
                String::new(),
                format!("sends   at most {MAX_QUERIES} queries"),
                "router  nothing written".into(),
                String::new(),
                "The name lasts for this session.".into(),
            ],
            format!(
                "Asked of every resolver: at most {MAX_QUERIES} queries, nothing written to the router, kept for this session."
            ),
        )),
    }
}

/// `about` wrapped to a pane `width` cells wide.
fn pane_text(about: &[String], width: usize) -> Vec<String> {
    about
        .iter()
        .flat_map(|l| wrap_to_cells(l, width, usize::MAX))
        .collect()
}

/// The form's lines in order, the index of the line the focus is on, and
/// the last line of an error when one is shown. `under` is the explanation
/// a narrow window puts above the buttons.
fn lines<'a>(
    app: &App,
    f: &FormState,
    width: usize,
    under: Option<&str>,
) -> (Vec<Line<'a>>, usize, Option<usize>) {
    let t = &app.theme;
    let fg = Style::default().fg(t.fg);
    let dim = Style::default().fg(t.dim);
    let lw = label_width(f);
    let notes = notes(app, f, width.saturating_sub(NOTE_INDENT));
    let mut out: Vec<Line> = Vec::new();
    let mut at = 0;
    let mut err_end = None;
    for (i, field) in f.fields.iter().enumerate() {
        let focused = f.focus == i;
        if focused {
            at = out.len();
        }
        let style = if focused {
            Style::default().fg(t.accent).add_modifier(Modifier::BOLD)
        } else {
            fg
        };
        let label = match field {
            FormField::Text { label, .. }
            | FormField::Choice { label, .. }
            | FormField::Pick { label, .. } => *label,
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
            FormField::Pick {
                options,
                chosen,
                value,
                cursor,
                ..
            } => {
                out.push(Line::from(Span::styled(format!(" {label}"), style)));
                let typed = options.len();
                let names = options.iter().map(String::as_str).chain([TYPE_ANOTHER]);
                for (j, o) in names.enumerate() {
                    let here = focused && j == *chosen;
                    if here {
                        at = out.len();
                    }
                    let dot = match (j == *chosen, app.graph.is_ascii()) {
                        (true, false) => "●",
                        (false, false) => "○",
                        (true, true) => "*",
                        (false, true) => "o",
                    };
                    let head = format!("{}{dot} ", dialog::marker(app, here));
                    let tag = if j == 0 { "default" } else { "" };
                    // A typed name too long for its line is cut there; the
                    // field under the last line shows it whole.
                    let room = width.saturating_sub(width_of(&head) + width_of(tag) + 2);
                    let text = if j < typed {
                        truncate(o, room)
                    } else {
                        o.to_string()
                    };
                    let gap =
                        width.saturating_sub(width_of(&head) + width_of(&text) + width_of(tag));
                    out.push(Line::from(Span::styled(
                        format!("{head}{text}{}{tag}", " ".repeat(gap)),
                        if here { dialog::selected_style(t) } else { fg },
                    )));
                }
                // The typed text's field keeps its line while a name above
                // is chosen, so choosing never moves the rows.
                let indent = NOTE_INDENT + 1;
                let mut field = vec![Span::raw(" ".repeat(indent))];
                if *chosen == typed {
                    let room = width.saturating_sub(indent);
                    field.extend(text_spans(value, *cursor, room, (focused, f.fresh), fg));
                }
                spans = field;
            }
        }
        out.push(Line::from(spans));
        if let Some((_, msg)) = f.error.as_ref().filter(|(e, _)| *e == i) {
            // Whole, however long: a refusal no list foresaw scrolls the form.
            let rows = wrap_to_cells(msg, width.saturating_sub(NOTE_INDENT), usize::MAX);
            for row in rows {
                out.push(Line::from(Span::styled(
                    format!("{}{row}", " ".repeat(NOTE_INDENT)),
                    Style::default().fg(t.danger),
                )));
            }
            err_end = Some(out.len() - 1);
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
    let fixed = field_rows(f) + note_rows(f.kind) + error_rows(f.kind, width);
    while out.len() < fixed {
        out.push(Line::from(""));
    }
    if let Some(text) = under {
        out.push(Line::from(""));
        let mut two = wrap_to_cells(text, width, 2);
        two.resize(2, String::new());
        out.extend(two.into_iter().map(|l| Line::from(Span::styled(l, dim))));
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
    (out, at, err_end)
}

pub fn draw_form(f: &mut Frame, body: Rect, app: &App) {
    let Some(form) = &app.form else {
        return;
    };
    let rect = dialog::fitted_rect(body, |r| form_height(form, r));
    let about = explained(form.kind);
    let split = dialog::pane_split(rect).filter(|_| about.is_some());
    let width = split.map_or(dialog::text_width(rect), |(left, _)| left);
    let room = dialog::room(rect).max(1);
    let under = about
        .as_ref()
        .filter(|_| split.is_none())
        .map(|a| a.1.as_str());
    let (all, at, err_end) = lines(app, form, width, under);
    // A short body scrolls the rows so an error, else the focused row,
    // stays in view.
    let at = err_end.unwrap_or(at);
    let top = (at + 1)
        .saturating_sub(room)
        .min(all.len().saturating_sub(room));
    let shown: Vec<Line> = all.iter().skip(top).take(room).cloned().collect();
    let hidden = all.len().saturating_sub(top + room);
    let shown = match (split, about) {
        (Some((lw, pw)), Some((pane, _))) => {
            let t = &app.theme;
            let pane = pane_text(&pane, pw)
                .into_iter()
                .enumerate()
                .map(|(k, l)| {
                    let style = if k == 0 {
                        Style::default().fg(t.title).add_modifier(Modifier::BOLD)
                    } else {
                        Style::default().fg(t.dim)
                    };
                    Line::from(Span::styled(l, style))
                })
                .collect();
            dialog::with_pane(app, shown, lw, pane, room)
        }
        _ => shown,
    };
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
            let form = a.form.as_ref().expect("a form");
            at = dialog::fitted_rect(body, |r| form_height(form, r));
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
            assert_eq!(named.len(), 1, "tcp={tcp}: {line}");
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
                    // The DNS form with a typed name too long for its line,
                    // offered and typed.
                    let long = format!("{}.example.net", "a".repeat(70));
                    a.dns.remember_name(&long);
                    a.dns.name = format!("a{long}");
                    a.open_form(FormKind::DnsName);
                    let mut dns = Vec::new();
                    for focus in 0..=1 {
                        a.form.as_mut().unwrap().focus = focus;
                        dns.push((format!("DNS focus {focus}"), frame(&a, w, h)));
                    }
                    let refused = form_refusals(FormKind::DnsName)[2].clone();
                    a.form.as_mut().unwrap().error = Some((0, refused));
                    dns.push(("DNS error".into(), frame(&a, w, h)));
                    a.ping_hosts = vec!["a".repeat(64)];
                    a.open_form(FormKind::Ping);
                    let mut ping = vec![("ping".to_string(), frame(&a, w, h))];
                    a.form.as_mut().unwrap().error =
                        Some((0, form_refusals(FormKind::Ping)[3].clone()));
                    ping.push(("ping error".into(), frame(&a, w, h)));
                    for frames in [frames, dns, ping] {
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
                            // The ellipsis is only in the typed line's label
                            // and in a typed name its line cannot hold.
                            assert!(
                                inside
                                    .iter()
                                    .all(|r| !r.replace("type another…", "").contains('…')
                                        || r.contains("aaaa")),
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
                    let rect = dialog::window_rect(body, true, dialog::MIN_VIEWER.1);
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

    /// Start one continuous run on each of `hosts`, already stored.
    fn continuous(a: &mut App, hosts: &[&str]) {
        use crate::network::engine::MeasureMode;
        while a.net.mode != MeasureMode::Continuous {
            a.net.cycle_mode();
        }
        for h in hosts {
            a.net.target(h).expect("loopback");
            a.net.start();
        }
        while a.net.mode != MeasureMode::Manual {
            a.net.cycle_mode();
        }
    }

    fn ids(a: &App) -> Vec<String> {
        a.net
            .streams()
            .iter()
            .map(|(k, _, _)| crate::viewers::target_id(k))
            .collect()
    }

    /// Checks `NetworkView::target_as`: one protocol stored, at most one
    /// stream dropped.
    #[test]
    fn a_new_host_stores_its_protocol_only() {
        use crate::network::store::STREAMS;
        let mut a = stored(STREAMS);
        let before = ids(&a);
        a.open_form(FormKind::LatencyRun);
        type_host(&mut a, "127.0.0.50");
        form_key(&mut a, KeyCode::Down);
        form_key(&mut a, KeyCode::Right);
        form_key(&mut a, KeyCode::Enter);
        assert!(a.form.is_none(), "Start closes the form");
        let after = ids(&a);
        assert!(
            after.contains(&"TCP 443 127.0.0.50".to_string()),
            "{after:?}"
        );
        assert!(!after.contains(&"ICMP 127.0.0.50".to_string()), "{after:?}");
        let gone = before.iter().filter(|b| !after.contains(b)).count();
        assert_eq!(gone, 1, "{before:?} -> {after:?}");
        a.net.cancel();
    }

    /// Guards the rule stated on `latency_run`, before Esc and after it.
    #[test]
    fn a_refused_start_changes_nothing() {
        use crate::network::store::STREAMS;
        let mut a = stored(STREAMS);
        continuous(&mut a, &["127.0.0.7", "127.0.0.8"]);
        assert_eq!(a.net.monitoring(), 2, "two continuous runs");
        a.net.target("127.0.0.3").expect("loopback");
        let look = |a: &App| (ids(a), a.net.key().cloned(), a.net.mode);
        let before = look(&a);
        a.open_form(FormKind::LatencyRun);
        type_host(&mut a, "127.0.0.60");
        form_key(&mut a, KeyCode::Down);
        form_key(&mut a, KeyCode::Down);
        form_key(&mut a, KeyCode::Right);
        form_key(&mut a, KeyCode::Right);
        form_key(&mut a, KeyCode::Enter);
        let err = a.form.as_ref().and_then(|f| f.error.clone());
        assert!(err.is_some(), "the start is refused in the form");
        assert_eq!(look(&a), before, "refused: {err:?}");
        form_key(&mut a, KeyCode::Esc);
        assert_eq!(look(&a), before, "after Esc");
        a.net.cancel();
    }

    fn refusals() -> Vec<String> {
        form_refusals(FormKind::LatencyRun)
    }

    /// The rows kept for an error are the rows the longest refusal takes at
    /// the width in force, and no refusal moves the buttons.
    #[test]
    fn m3_the_error_rows_fit_the_width() {
        let messages = refusals();
        // At 60x12 the body is shorter than the form, which scrolls.
        for (w, h) in &SIZES[1..] {
            let (w, h) = (*w, *h);
            let mut a = app();
            a.open_form(FormKind::LatencyRun);
            a.form.as_mut().unwrap().focus = 3;
            let (at, rows) = frame(&a, w, h);
            let buttons = |rows: &[String]| rows.iter().position(|r| r.contains("Select only"));
            let y = buttons(&rows);
            for msg in &messages {
                for field in [0usize, 2] {
                    a.form.as_mut().unwrap().error = Some((field, msg.clone()));
                    let (_, rows) = frame(&a, w, h);
                    assert_eq!(buttons(&rows), y, "{w}x{h} {msg}");
                }
            }
            if (w, h) == (120, 40) || (w, h) == (80, 24) {
                let width = dialog::text_width(at) - NOTE_INDENT;
                let need = messages
                    .iter()
                    .map(|m| crate::ui::tabs::wrap_to_cells(m, width, usize::MAX).len())
                    .max()
                    .unwrap();
                let about = crate::viewers::mode_about(crate::network::engine::MeasureMode::Manual);
                let note = rows.iter().position(|r| r.contains(&about)).unwrap();
                assert_eq!(
                    y.unwrap() - note - 1,
                    need + 1,
                    "{w}x{h}\n{}",
                    rows.join("\n")
                );
            }
        }
    }

    /// Every refusal the run form can show is drawn whole, to its last word,
    /// at every size.
    #[test]
    fn every_form_error_is_whole() {
        for (kind, fields) in [
            (FormKind::LatencyRun, &[0usize, 2][..]),
            (FormKind::DnsName, &[0][..]),
            (FormKind::Ping, &[0][..]),
            (FormKind::RouterDns, &[0, 1][..]),
            (FormKind::Reboot, &[0][..]),
        ] {
            for (w, h) in SIZES {
                for msg in &form_refusals(kind) {
                    for field in fields {
                        let mut a = app();
                        a.open_form(kind);
                        let f = a.form.as_mut().unwrap();
                        f.focus = f.fields.len();
                        f.error = Some((*field, msg.clone()));
                        let (_, rows) = frame(&a, w, h);
                        let last = msg.split_whitespace().last().unwrap();
                        assert!(
                            rows.iter().any(|r| r.contains(last)),
                            "{kind:?} {w}x{h} field {field}: {last:?} of {msg:?} missing\n{}",
                            rows.join("\n")
                        );
                    }
                }
            }
        }
    }

    /// Wide characters count two cells: the cursor and the closing bracket
    /// stay inside the box.
    #[test]
    fn a_wide_host_stays_in_its_box() {
        let wide: String = std::iter::repeat_n('中', 28).collect();
        for (w, h) in SIZES {
            let mut a = app();
            a.open_form(FormKind::LatencyRun);
            type_host(&mut a, &wide);
            let (_, rows) = frame(&a, w, h);
            let line = rows
                .iter()
                .find(|r| r.contains("Host"))
                .unwrap_or_else(|| panic!("{w}x{h}: no Host row"));
            assert!(line.contains(']'), "{w}x{h}: the field is cut\n{line}");
        }
    }
}
