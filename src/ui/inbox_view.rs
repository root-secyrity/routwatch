//! The SMS tab: two head rows, the message table, the reader, and what the
//! read page and the sms-count answer carry beside them: senders, storage and
//! arrivals per day. The panels are sized by [`adapt::fit_panels`], so a taller
//! terminal gives the reader more lines and a wider one puts it beside the
//! table.
//!
//! Everything here is drawn from the page `R` read and from sms-count: the
//! tab sends nothing, marks nothing read and keeps a body in its stored order.
//! An inbox that was not read, a read the firmware refused and an empty inbox
//! are three states with three texts, never one blank table.

use crate::app::App;
use crate::model::{SmsCount, SmsMessage};
use crate::theme::Theme;
use crate::ui::adapt::{self, PanelSpec};
use crate::ui::tabs::{collecting, truncate};
use crate::ui::usage_view::{boxed, column};
use crate::ui::widgets::{dur, pad, width_of};
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Padding, Paragraph};
use ratatui::Frame;

/// Columns at which the reader sits beside the table.
const SIDE_W: u16 = 140;
/// Columns at which senders and storage share one row under the reader.
const FACTS_ROW_W: u16 = 120;
/// Days the arrivals chart reaches back from the newest stored date.
const ARRIVAL_DAYS: i64 = 35;

/// One sender of the read page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Sender {
    pub name: String,
    pub msgs: usize,
    pub unread: usize,
    /// The newest stored date of this sender's messages, as the router wrote it.
    pub last: String,
}

/// The read page grouped by sender, in the order the senders first appear in
/// the list (newest first, as sms-list sends it). A message without a sender
/// is grouped under "(no sender)" rather than dropped.
pub(crate) fn sms_senders(rows: &[SmsMessage]) -> Vec<Sender> {
    let mut out: Vec<Sender> = Vec::new();
    for m in rows {
        let name = m
            .phone
            .as_deref()
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .unwrap_or("(no sender)")
            .to_string();
        let date = m.date.clone().unwrap_or_default();
        match out.iter_mut().find(|s| s.name == name) {
            Some(s) => {
                s.msgs += 1;
                s.unread += usize::from(m.unread);
                if date_key(&date) > date_key(&s.last) {
                    s.last = date;
                }
            }
            None => out.push(Sender {
                name,
                msgs: 1,
                unread: usize::from(m.unread),
                last: date,
            }),
        }
    }
    out
}

/// A stored date as its numeric fields in order, so a firmware date written
/// without zero padding ("2026-1-9") still sorts before "2026-01-10".
fn date_key(date: &str) -> Vec<u64> {
    date.split(|c: char| !c.is_ascii_digit())
        .filter(|f| !f.is_empty())
        .map(|f| f.parse().unwrap_or(u64::MAX))
        .collect()
}

/// A body wrapped to `cells` terminal cells. Explicit newlines are kept, a
/// line breaks between words, and only a word wider than the pane is split.
/// Widths are measured in cells, so a wide character never overflows the
/// pane, and the words stay in the order they were stored: the terminal
/// shapes and orders right-to-left text, the tab never reverses it.
pub(crate) fn sms_reader_lines(body: &str, cells: usize) -> Vec<String> {
    let mut out = Vec::new();
    if cells == 0 {
        return out;
    }
    for raw in body.split('\n') {
        let mut line = String::new();
        let mut used = 0usize;
        for word in raw.split_whitespace() {
            let w = width_of(word);
            if used > 0 && used + 1 + w <= cells {
                line.push(' ');
                line.push_str(word);
                used += 1 + w;
                continue;
            }
            if used > 0 {
                out.push(std::mem::take(&mut line));
                used = 0;
            }
            if w <= cells {
                line.push_str(word);
                used = w;
                continue;
            }
            // A grapheme wider than the whole pane cannot be split: it is
            // marked with `…` rather than drawn past the border.
            for (g, cw) in crate::ui::widgets::graphemes(word) {
                let (g, cw) = if cw > cells {
                    ("…".to_string(), 1)
                } else {
                    (g, cw)
                };
                if used + cw > cells && used > 0 {
                    out.push(std::mem::take(&mut line));
                    used = 0;
                }
                line.push_str(&g);
                used += cw;
            }
        }
        out.push(line);
    }
    out
}

/// The writing direction of a body by its first strong letter: Arabic and
/// Hebrew letters read right to left, Latin letters left to right.
fn direction(text: &str) -> &'static str {
    for ch in text.chars() {
        let c = ch as u32;
        if (0x0590..=0x08FF).contains(&c)
            || (0xFB1D..=0xFDFF).contains(&c)
            || (0xFE70..=0xFEFF).contains(&c)
        {
            return "rtl";
        }
        if ch.is_alphabetic() {
            return "ltr";
        }
    }
    "-"
}

/// What the list part of the tab can show right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InboxState {
    /// `R` was never pressed: the list is read on demand only.
    NotRead,
    /// `R` was pressed and the answer has not arrived.
    Reading,
    /// The firmware answered with an error.
    Failed,
    /// The firmware answered with an empty page.
    Empty,
    /// Rows to draw.
    Rows,
}

fn inbox_state(app: &App) -> InboxState {
    match &app.extras {
        None if app.extras_requested => InboxState::Reading,
        None => InboxState::NotRead,
        Some(x) if x.sms_error.is_some() => InboxState::Failed,
        Some(_) if app.sms_rows().is_empty() => InboxState::Empty,
        Some(_) => InboxState::Rows,
    }
}

fn dim_span(s: impl Into<String>, t: &Theme) -> Span<'static> {
    Span::styled(s.into(), Style::default().fg(t.dim))
}

fn value_span(s: impl Into<String>, t: &Theme) -> Span<'static> {
    Span::styled(s.into(), Style::default().fg(t.value))
}

/// The two head rows: the counters and the write state, then where the list
/// came from and how to move through it.
fn head_lines(app: &App, width: usize) -> Vec<Line<'static>> {
    let t = &app.theme;
    let counts = app.snap.as_ref().and_then(|s| s.sms.as_ref());
    let mut first = vec![Span::raw(" ")];
    match counts {
        Some(c) => {
            // The inbox count is the one the pager walks, so the two halves
            // of this line never disagree after a page read.
            let inbox = app.sms_total().unwrap_or(c.inbox);
            first.push(dim_span("inbox ", t));
            first.push(value_span(format!("{inbox}/{}", c.max), t));
            first.push(dim_span("  unread ", t));
            first.push(Span::styled(
                c.unread.to_string(),
                Style::default().fg(if c.unread > 0 { t.accent } else { t.value }),
            ));
        }
        None => first.push(dim_span("counters not read", t)),
    }
    first.push(dim_span("  marked ", t));
    first.push(value_span(app.sms.selected.len().to_string(), t));
    let page = app.sms.page_or_one();
    let pages = app
        .sms_total()
        .map(|n| n.div_ceil(crate::router::client::SMS_PAGE).max(1));
    first.push(dim_span(
        match pages {
            Some(p) => format!("  page {page} of {p}"),
            None => format!("  page {page}"),
        },
        t,
    ));
    match &app.sms.blocked {
        Some(why) => first.push(Span::styled(
            format!("  writes refused · {why}"),
            Style::default().fg(t.warn),
        )),
        None if app.allow_write => first.push(dim_span("  writes on · d or m, then y", t)),
        None => first.push(dim_span("  writes off · --allow-write", t)),
    }
    let second = match inbox_state(app) {
        InboxState::NotRead => " list not read · R reads it".to_string(),
        InboxState::Reading => " reading inbox…".to_string(),
        InboxState::Failed => " list refused · R tries again".to_string(),
        InboxState::Empty | InboxState::Rows => {
            let age = app
                .extras_at
                .map(|at| format!("{} ago", dur(at.elapsed().as_secs())))
                .unwrap_or_else(|| "-".into());
            format!(" list read {age} · newest first as sent · n/p page · R reads again")
        }
    };
    vec![
        clip(Line::from(first), width),
        Line::from(dim_span(truncate(&second, width), t)),
    ]
}

/// `line` cut to `width` cells, span by span.
fn clip(line: Line<'static>, width: usize) -> Line<'static> {
    let mut left = width;
    let mut spans = Vec::new();
    for s in line.spans {
        if left == 0 {
            break;
        }
        let text = truncate(&s.content, left);
        left = left.saturating_sub(width_of(&text));
        spans.push(Span::styled(text, s.style));
    }
    Line::from(spans)
}

/// The state panel shown in place of the table when there is no row.
fn state_lines(app: &App) -> Vec<Line<'static>> {
    let t = &app.theme;
    match inbox_state(app) {
        InboxState::NotRead => vec![
            Line::from(dim_span("press R to read the inbox", t)),
            Line::from(dim_span(
                "the counters come from sms/sms-count; the list is read only on R",
                t,
            )),
        ],
        InboxState::Reading => vec![Line::from(dim_span("reading inbox…", t))],
        InboxState::Failed => {
            let err = app
                .extras
                .as_ref()
                .and_then(|x| x.sms_error.clone())
                .unwrap_or_default();
            vec![
                Line::from(Span::styled(
                    format!("blocked: {err}"),
                    Style::default().fg(t.warn).add_modifier(Modifier::BOLD),
                )),
                Line::from(Span::styled(
                    "the request carries the Ascending field this firmware needs, so the answer above",
                    Style::default().fg(t.fg),
                )),
                Line::from(Span::styled(
                    "is the device's own: nothing was written and nothing was marked read.",
                    Style::default().fg(t.fg),
                )),
            ]
        }
        InboxState::Empty => vec![
            Line::from(dim_span("inbox is empty", t)),
            Line::from(dim_span(
                format!(
                    "sms-list answered page {} with no message",
                    app.sms.page_or_one()
                ),
                t,
            )),
        ],
        InboxState::Rows => Vec::new(),
    }
}

fn storage_lines(counts: Option<&SmsCount>, width: usize, t: &Theme) -> Vec<Line<'static>> {
    let Some(c) = counts else {
        return vec![Line::from(dim_span("counters unavailable", t))];
    };
    let row = |label: &str, value: String| {
        Line::from(vec![
            dim_span(format!("{label:<9}"), t),
            value_span(truncate(&value, width.saturating_sub(9)), t),
        ])
    };
    let mut lines = vec![
        row("inbox", format!("{} of {} on the router", c.inbox, c.max)),
        row("unread", c.unread.to_string()),
    ];
    if c.max > 0 {
        let pct = f64::from(c.inbox) * 100.0 / f64::from(c.max);
        let cells = 16usize;
        let full = ((pct / 100.0) * cells as f64).round() as usize;
        let full = full.min(cells);
        lines.push(Line::from(vec![
            dim_span(format!("{:<9}", "used"), t),
            Span::styled("█".repeat(full), Style::default().fg(t.accent)),
            dim_span("░".repeat(cells - full), t),
            value_span(format!(" {pct:.1} %"), t),
        ]));
    }
    lines.push(row(
        "outbox",
        format!("{} · drafts {} · sending is not built", c.outbox, c.draft),
    ));
    lines
}

/// The table columns a width can hold. The message text takes what is left;
/// direction, length, date and sender leave in that order as the pane narrows.
#[derive(Debug, Clone, Copy)]
struct Columns {
    index: usize,
    from: usize,
    date: usize,
    len: bool,
    dir: bool,
    text: usize,
}

fn columns(rows: &[SmsMessage], inner: usize) -> Columns {
    let index = rows
        .iter()
        .map(|m| width_of(m.index.as_deref().unwrap_or("-")))
        .max()
        .unwrap_or(1)
        .max(1);
    let from = rows
        .iter()
        .map(|m| width_of(m.phone.as_deref().unwrap_or("-")))
        .max()
        .unwrap_or(4)
        .clamp(4, 16);
    let date = rows
        .iter()
        .map(|m| width_of(m.date.as_deref().unwrap_or("-")))
        .max()
        .unwrap_or(4)
        .clamp(4, 19);
    // ▶, the mark and a space, then the index.
    let lead = 4 + index + 1;
    let mut c = Columns {
        index,
        from,
        date,
        len: true,
        dir: true,
        text: 0,
    };
    let used = |c: &Columns| {
        lead + if c.from > 0 { c.from + 1 } else { 0 }
            + if c.date > 0 { c.date + 1 } else { 0 }
            + if c.len { 5 } else { 0 }
            + if c.dir { 4 } else { 0 }
    };
    const TEXT_MIN: usize = 16;
    if used(&c) + TEXT_MIN > inner {
        c.dir = false;
    }
    if used(&c) + TEXT_MIN > inner {
        c.len = false;
    }
    if used(&c) + TEXT_MIN > inner {
        c.date = 0;
    }
    if used(&c) + TEXT_MIN > inner {
        c.from = 0;
    }
    c.text = inner.saturating_sub(used(&c)).max(4);
    c
}

/// `s` right-aligned in `w` cells.
fn rpad(s: &str, w: usize) -> String {
    format!("{}{s}", " ".repeat(w.saturating_sub(width_of(s))))
}

fn flat(body: &str) -> String {
    body.split('\n')
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ⏎ ")
}

fn messages_panel(f: &mut Frame, area: Rect, app: &App) {
    let t = &app.theme;
    let rows = app.sms_rows();
    let inner_w = area.width.saturating_sub(4) as usize;
    let inner_h = area.height.saturating_sub(2) as usize;
    let c = columns(rows, inner_w);
    let mut title = String::from("MESSAGES");
    let range = app.sms_range();
    if !range.is_empty() {
        title.push_str(&format!(" · {range}"));
    }
    if !app.sms.selected.is_empty() {
        title.push_str(&format!(" · {} selected", app.sms.selected.len()));
    }
    let mut head = format!("{}{} ", " ".repeat(4), rpad("#", c.index));
    if c.from > 0 {
        head.push_str(&format!("{} ", pad("from", c.from)));
    }
    if c.date > 0 {
        head.push_str(&format!("{} ", pad("date", c.date)));
    }
    if c.len {
        head.push_str(" len ");
    }
    if c.dir {
        head.push_str("dir ");
    }
    head.push_str("message");
    let mut lines = vec![Line::from(dim_span(truncate(&head, inner_w), t))];
    let room = inner_h.saturating_sub(1);
    let offset = (app.sms.cursor + 1).saturating_sub(room);
    for (i, m) in rows.iter().enumerate().skip(offset).take(room) {
        let index = m.index.as_deref().unwrap_or("-");
        let marked = app.sms.selected.contains(index);
        let at = i == app.sms.cursor;
        let body = m.content.as_deref().unwrap_or("");
        // A body `--redact` replaced has no length or direction of its own.
        let masked = body == crate::scrub::HIDDEN;
        // The cursor row's background is the theme's selection colour, which
        // the dim colour can sit on with almost no contrast: there the quiet
        // columns take the foreground, as the Clients cursor row does.
        let quiet = |s: String| {
            if at {
                Span::styled(s, Style::default().fg(t.fg))
            } else {
                dim_span(s, t)
            }
        };
        // Every glyph on the cursor row takes the foreground: the theme
        // guarantees body text against the selection fill and nothing else,
        // and a palette whose accent is its selection colour would hide an
        // accent glyph there.
        let mark = Style::default().fg(if at { t.fg } else { t.accent });
        let mut spans = vec![
            Span::styled(if at { "▶ " } else { "  " }, mark),
            Span::styled(
                if marked {
                    "■ "
                } else if m.unread {
                    "● "
                } else {
                    "  "
                },
                mark,
            ),
            Span::styled(
                format!("{} ", rpad(index, c.index)),
                Style::default().fg(t.fg),
            ),
        ];
        if c.from > 0 {
            spans.push(Span::styled(
                format!(
                    "{} ",
                    pad(&truncate(m.phone.as_deref().unwrap_or("-"), c.from), c.from)
                ),
                Style::default().fg(t.fg),
            ));
        }
        if c.date > 0 {
            spans.push(quiet(format!(
                "{} ",
                pad(&truncate(m.date.as_deref().unwrap_or("-"), c.date), c.date)
            )));
        }
        if c.len {
            let len = if masked {
                "-".to_string()
            } else {
                body.chars().count().to_string()
            };
            spans.push(quiet(format!("{len:>4} ")));
        }
        if c.dir {
            spans.push(quiet(format!(
                "{:<3} ",
                if masked { "-" } else { direction(body) }
            )));
        }
        spans.push(Span::styled(
            truncate(&flat(body), c.text),
            Style::default().fg(t.fg),
        ));
        let mut line = Line::from(spans);
        if at {
            line = line.style(Style::default().bg(t.selected));
        }
        lines.push(line);
    }
    let block = Block::bordered()
        .border_type(BorderType::Thick)
        .border_style(Style::default().fg(t.accent))
        .title(Span::styled(
            format!(" {title} "),
            Style::default().fg(t.accent).add_modifier(Modifier::BOLD),
        ))
        .padding(Padding::horizontal(1));
    f.render_widget(Paragraph::new(lines).block(block), area);
}

/// The message the reader shows: the open one, else the row under the cursor.
fn reader_target(app: &App) -> Option<(&SmsMessage, bool)> {
    let rows = app.sms_rows();
    if let Some(want) = &app.sms.open {
        if let Some(m) = rows.iter().find(|m| m.index.as_deref() == Some(want)) {
            return Some((m, true));
        }
    }
    rows.get(app.sms.cursor).map(|m| (m, false))
}

/// Rows the reader needs at `cells` inner width: the head, a blank, the
/// body, a blank, the length note, and its border.
fn reader_need(app: &App, cells: usize) -> u16 {
    reader_target(app)
        .map(|(m, _)| sms_reader_lines(m.content.as_deref().unwrap_or(""), cells).len() as u16 + 6)
        .unwrap_or(4)
}

fn reader_panel(f: &mut Frame, area: Rect, app: &App) {
    let t = &app.theme;
    let inner_w = area.width.saturating_sub(4) as usize;
    let inner_h = area.height.saturating_sub(2) as usize;
    let Some((m, open)) = reader_target(app) else {
        return;
    };
    let body = m.content.as_deref().unwrap_or("");
    let wrapped = sms_reader_lines(body, inner_w);
    let from = m.phone.as_deref().unwrap_or("-");
    let date = m.date.as_deref().unwrap_or("-");
    let title = format!(
        "MESSAGE · {from} · {date}{}",
        if open { "" } else { " · under the cursor" }
    );
    let mut lines = vec![clip(
        Line::from(vec![
            dim_span("from ", t),
            Span::styled(from.to_string(), Style::default().fg(t.accent)),
            dim_span("  date ", t),
            value_span(date.to_string(), t),
            dim_span(if m.unread { "  unread" } else { "  read" }, t),
            dim_span(format!("  index {}", m.index.as_deref().unwrap_or("-")), t),
        ]),
        inner_w,
    )];
    lines.push(Line::from(""));
    // The head and the note never scroll away, so the reader always knows
    // which message is on screen.
    let room = inner_h.saturating_sub(4);
    let scroll = if open {
        (app.sms.scroll as usize).min(wrapped.len().saturating_sub(1))
    } else {
        0
    };
    for line in wrapped.iter().skip(scroll).take(room) {
        lines.push(Line::from(Span::styled(
            line.clone(),
            Style::default().fg(t.fg),
        )));
    }
    let more = wrapped.len().saturating_sub(scroll + room);
    lines.push(Line::from(""));
    let dir = direction(body);
    let mut note = if body == crate::scrub::HIDDEN {
        "the text is hidden by --redact".to_string()
    } else {
        format!(
            "{} chars · {} cells · {} lines",
            body.chars().count(),
            width_of(body),
            wrapped.len()
        )
    };
    if dir == "rtl" {
        note.push_str(" · RTL text kept in stored order");
    }
    if more > 0 {
        note = format!("… {more} more lines · PgUp/PgDn scroll · {note}");
    }
    lines.push(Line::from(dim_span(truncate(&note, inner_w), t)));
    f.render_widget(Paragraph::new(lines).block(boxed(title, t)), area);
}

fn read_on_lines(app: &App, width: usize) -> Vec<Line<'static>> {
    let t = &app.theme;
    let rows = app.sms_rows();
    let after = match reader_target(app) {
        Some((m, _)) => rows
            .iter()
            .position(|r| std::ptr::eq(r, m))
            .map(|p| p + 1)
            .unwrap_or(rows.len()),
        None => rows.len(),
    };
    let mut lines = Vec::new();
    for m in &rows[after..] {
        if !lines.is_empty() {
            lines.push(Line::from(""));
        }
        lines.push(clip(
            Line::from(vec![
                Span::styled(
                    if m.unread { "● " } else { "  " },
                    Style::default().fg(t.accent),
                ),
                Span::styled(
                    m.phone.clone().unwrap_or_else(|| "-".into()),
                    Style::default().fg(t.fg),
                ),
                dim_span(format!("  {}", m.date.as_deref().unwrap_or("-")), t),
            ]),
            width,
        ));
        for l in sms_reader_lines(m.content.as_deref().unwrap_or(""), width.saturating_sub(2)) {
            lines.push(Line::from(Span::styled(
                format!("  {l}"),
                Style::default().fg(t.fg),
            )));
        }
    }
    lines
}

fn read_on_panel(f: &mut Frame, area: Rect, app: &App) {
    let t = &app.theme;
    let lines = read_on_lines(app, area.width.saturating_sub(4) as usize);
    let rows = app.sms_rows().len();
    let after = match reader_target(app) {
        Some((m, _)) => {
            rows - app
                .sms_rows()
                .iter()
                .position(|r| std::ptr::eq(r, m))
                .unwrap_or(0)
                - 1
        }
        None => 0,
    };
    f.render_widget(
        Paragraph::new(lines).block(boxed(
            format!("READ ON · the {after} message(s) after it in the list · j moves"),
            t,
        )),
        area,
    );
}

fn senders_panel(f: &mut Frame, area: Rect, app: &App, senders: &[Sender]) {
    let t = &app.theme;
    let inner_w = area.width.saturating_sub(4) as usize;
    let name_w = senders
        .iter()
        .map(|s| width_of(&s.name))
        .max()
        .unwrap_or(6)
        .clamp(6, 16);
    let mut lines = vec![Line::from(dim_span(
        truncate(
            &format!("{} msgs unread last", pad("sender", name_w)),
            inner_w,
        ),
        t,
    ))];
    for s in senders {
        lines.push(Line::from(vec![
            Span::styled(
                pad(&truncate(&s.name, name_w), name_w),
                Style::default().fg(t.fg),
            ),
            value_span(format!(" {:>4} {:>6} ", s.msgs, s.unread), t),
            dim_span(truncate(&s.last, inner_w.saturating_sub(name_w + 13)), t),
        ]));
    }
    f.render_widget(
        Paragraph::new(lines).block(boxed(
            format!(
                "SENDERS · {} · grouped from this page · no extra request",
                senders.len()
            ),
            t,
        )),
        area,
    );
}

fn storage_panel(f: &mut Frame, area: Rect, app: &App) {
    let t = &app.theme;
    let counts = app.snap.as_ref().and_then(|s| s.sms.as_ref());
    let lines = storage_lines(counts, area.width.saturating_sub(4) as usize, t);
    app.bars
        .meters(Rect::new(area.x + 11, area.y + 3, 16, 1).intersection(area));
    f.render_widget(
        Paragraph::new(lines).block(boxed("STORAGE · sms/sms-count".into(), t)),
        area,
    );
}

fn state_panel(f: &mut Frame, area: Rect, app: &App) {
    let t = &app.theme;
    let width = area.width.saturating_sub(4) as usize;
    let lines: Vec<Line> = state_lines(app)
        .into_iter()
        .map(|l| clip(l, width))
        .collect();
    f.render_widget(Paragraph::new(lines).block(boxed("INBOX".into(), t)), area);
}

/// Days since the epoch of a stored `YYYY-MM-DD...` date, or `None` when the
/// router sent something else.
fn stored_day(date: &str) -> Option<i64> {
    let y: i64 = date.get(0..4)?.parse().ok()?;
    let m: u32 = date.get(5..7)?.parse().ok()?;
    let d: u32 = date.get(8..10)?.parse().ok()?;
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    Some(crate::usage::days_from_civil(y, m, d))
}

fn arrivals_panel(f: &mut Frame, area: Rect, app: &App) {
    let t = &app.theme;
    let inner_w = area.width.saturating_sub(4) as usize;
    let inner_h = area.height.saturating_sub(2) as usize;
    let days: Vec<i64> = app
        .sms_rows()
        .iter()
        .filter_map(|m| m.date.as_deref().and_then(stored_day))
        .collect();
    let mut lines = Vec::new();
    if let (Some(&newest), true) = (days.iter().max(), inner_h >= 3) {
        const GUTTER: usize = 4;
        let span = ((inner_w.saturating_sub(GUTTER)) / 3)
            .min(ARRIVAL_DAYS as usize)
            .max(1) as i64;
        let first = newest - span + 1;
        let counts: Vec<u64> = (first..=newest)
            .map(|d| days.iter().filter(|x| **x == d).count() as u64)
            .collect();
        let top = counts.iter().copied().max().unwrap_or(1).max(1);
        let rows = inner_h - 2;
        let cols: Vec<Vec<char>> = counts
            .iter()
            .map(|&c| {
                if c == 0 {
                    vec![' '; rows]
                } else {
                    column(c as f64, top as f64, rows)
                }
            })
            .collect();
        for r in 0..rows {
            let gutter = if r == 0 {
                format!("{top:>3} ")
            } else if r + 1 == rows {
                format!("{:>3} ", 0)
            } else {
                " ".repeat(GUTTER)
            };
            let mut s = gutter;
            for c in &cols {
                s.push(c[r]);
                s.push(c[r]);
                s.push(' ');
            }
            lines.push(Line::from(Span::styled(s, Style::default().fg(t.value))));
        }
        let label = |d: i64| {
            let (_, m, dd) = crate::usage::civil_from_days(d);
            format!("{m:02}-{dd:02}")
        };
        let right = label(newest);
        let axis = format!(
            "{}{}{}",
            " ".repeat(GUTTER),
            pad(
                &label(first),
                (span as usize * 3).saturating_sub(width_of(&right))
            ),
            right
        );
        lines.push(Line::from(dim_span(truncate(&axis, inner_w), t)));
        lines.push(Line::from(dim_span(
            truncate(
                &format!(
                    "counts of the {} message(s) on this page by stored date; other pages are not read",
                    days.len()
                ),
                inner_w,
            ),
            t,
        )));
    } else {
        lines.push(Line::from(dim_span("no stored date on this page", t)));
    }
    f.render_widget(
        Paragraph::new(lines).block(boxed("ARRIVALS · per day · this page".into(), t)),
        area,
    );
}

/// The panels of one frame.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct InboxAreas {
    head: Option<Rect>,
    state: Option<Rect>,
    table: Option<Rect>,
    reader: Option<Rect>,
    read_on: Option<Rect>,
    senders: Option<Rect>,
    storage: Option<Rect>,
    arrivals: Option<Rect>,
}

/// What each panel wants, measured on the content it will draw.
struct InboxNeeds {
    rows: bool,
    table: u16,
    state: u16,
    senders: u16,
    storage: u16,
}

fn inbox_layout(area: Rect, n: &InboxNeeds, reader_need: &dyn Fn(u16) -> u16) -> InboxAreas {
    let mut a = InboxAreas::default();
    let head_h = area.height.min(2);
    if head_h > 0 {
        a.head = Some(Rect {
            height: head_h,
            ..area
        });
    }
    let body = Rect {
        y: area.y + head_h,
        height: area.height - head_h,
        ..area
    };
    if body.height < 3 {
        return a;
    }
    if !n.rows {
        // No row to draw: a compact state beside or above the counters, and
        // no reader with nothing in it.
        let h = n.state.max(n.storage);
        if body.width >= FACTS_ROW_W {
            let row = Rect {
                height: body.height.min(h),
                ..body
            };
            let v = adapt::cols(
                row,
                &[
                    PanelSpec {
                        min: 50,
                        pref: 70,
                        max: None,
                        grow: 1,
                        prio: 0,
                        optional: false,
                    },
                    PanelSpec {
                        min: 44,
                        pref: 58,
                        max: Some(60),
                        grow: 0,
                        prio: 1,
                        optional: true,
                    },
                ],
                1,
            );
            a.state = v[0];
            a.storage = v[1];
        } else {
            let v = adapt::rows(
                body,
                &[
                    PanelSpec::content(3, n.state, 0),
                    PanelSpec::content(4, n.storage, 1).optional(),
                ],
                0,
            );
            a.state = v[0];
            a.storage = v[1];
        }
        return a;
    }
    if body.width >= SIDE_W {
        let v = adapt::cols(
            body,
            &[
                PanelSpec {
                    min: 84,
                    pref: 84,
                    max: None,
                    grow: 2,
                    prio: 0,
                    optional: false,
                },
                PanelSpec {
                    min: 44,
                    pref: 60,
                    max: Some(110),
                    grow: 1,
                    prio: 1,
                    optional: true,
                },
            ],
            1,
        );
        if let Some(left) = v[0] {
            let l = adapt::rows(
                left,
                &[
                    // The list keeps the rows the senders and the storage
                    // leave, never fewer than in one column: the side mode
                    // must not drop the senders the narrower stacked frame
                    // still draws, nor give the arrivals rows the list wants.
                    PanelSpec {
                        min: 4,
                        pref: left
                            .height
                            .saturating_sub(n.senders + n.storage)
                            .clamp(n.table.min(10), n.table),
                        max: Some(n.table),
                        grow: 1,
                        prio: 0,
                        optional: false,
                    },
                    PanelSpec::content(4, n.senders, 3).optional(),
                    PanelSpec::content(4, n.storage, 2).optional(),
                    PanelSpec {
                        min: 6,
                        pref: 12,
                        max: Some(12),
                        grow: 0,
                        prio: 4,
                        optional: true,
                    },
                ],
                0,
            );
            a.table = l[0];
            a.senders = l[1];
            a.storage = l[2];
            a.arrivals = l[3];
        }
        if let Some(right) = v[1] {
            let r = adapt::rows(
                right,
                &[
                    PanelSpec::content(5, reader_need(right.width), 0),
                    PanelSpec {
                        min: 4,
                        pref: 4,
                        max: None,
                        grow: 1,
                        prio: 1,
                        optional: true,
                    },
                ],
                0,
            );
            a.reader = r[0];
            a.read_on = r[1];
        }
        return a;
    }
    let facts_row = body.width >= FACTS_ROW_W && n.senders > 4;
    let stack_need = reader_need(body.width);
    let mut specs = vec![
        PanelSpec {
            min: 4,
            pref: n.table.min(10),
            max: Some(n.table),
            grow: 1,
            prio: 0,
            optional: false,
        },
        PanelSpec {
            min: 5,
            pref: stack_need,
            max: Some(stack_need),
            grow: 2,
            prio: 1,
            optional: false,
        },
        PanelSpec {
            min: 4,
            pref: 5,
            max: None,
            grow: 1,
            prio: 4,
            optional: true,
        },
    ];
    if facts_row {
        specs.push(PanelSpec::content(4, n.senders.max(n.storage), 2).optional());
    } else {
        specs.push(PanelSpec::content(4, n.storage, 2).optional());
        specs.push(PanelSpec::content(4, n.senders, 3).optional());
    }
    let v = adapt::rows(body, &specs, 0);
    a.table = v[0];
    a.reader = v[1];
    a.read_on = v[2];
    if facts_row {
        if let Some(r) = v[3] {
            let c = adapt::cols(
                r,
                &[
                    PanelSpec {
                        min: 36,
                        pref: 56,
                        max: None,
                        grow: 1,
                        prio: 0,
                        optional: false,
                    },
                    PanelSpec {
                        min: 44,
                        pref: 56,
                        max: None,
                        grow: 1,
                        prio: 1,
                        optional: true,
                    },
                ],
                1,
            );
            a.senders = c[0];
            a.storage = c[1];
        }
    } else {
        a.storage = v[3];
        a.senders = v[4];
    }
    a
}

fn measure(app: &App) -> InboxNeeds {
    let t = &app.theme;
    let rows = app.sms_rows();
    let senders = sms_senders(rows);
    let counts = app.snap.as_ref().and_then(|s| s.sms.as_ref());
    InboxNeeds {
        rows: inbox_state(app) == InboxState::Rows,
        table: rows.len() as u16 + 3,
        state: state_lines(app).len() as u16 + 2,
        senders: senders.len() as u16 + 3,
        storage: storage_lines(counts, 60, t).len() as u16 + 2,
    }
}

/// The SMS tab.
pub fn sms(f: &mut Frame, area: Rect, app: &App) {
    let t = &app.theme;
    if app.snap.is_none() {
        collecting(f, area, "SMS", t);
        return;
    }
    if area.height < 3 || area.width < 6 {
        return;
    }
    let needs = measure(app);
    let a = inbox_layout(area, &needs, &|w| {
        reader_need(app, w.saturating_sub(4) as usize)
    });
    if let Some(r) = a.head {
        let lines = head_lines(app, r.width as usize);
        f.render_widget(Paragraph::new(lines), r);
    }
    if let Some(r) = a.state {
        state_panel(f, r, app);
    }
    if let Some(r) = a.table {
        messages_panel(f, r, app);
    }
    if let Some(r) = a.reader {
        reader_panel(f, r, app);
    }
    if let Some(r) = a.read_on {
        read_on_panel(f, r, app);
    }
    if let Some(r) = a.senders {
        senders_panel(f, r, app, &sms_senders(app.sms_rows()));
    }
    if let Some(r) = a.storage {
        storage_panel(f, r, app);
    }
    if let Some(r) = a.arrivals {
        arrivals_panel(f, r, app);
    }
}

#[cfg(test)]
mod tests {
    use super::{head_lines, sms_reader_lines, sms_senders};
    use crate::app::{App, Tab, View};
    use crate::model::{DeviceExtras, SmsMessage, Snapshot};
    use crate::theme::{GraphStyle, Theme};
    use crate::ui::render_to_string;
    use crate::ui::widgets::width_of;

    fn app() -> App {
        let snap: Snapshot =
            serde_json::from_str(include_str!("../../fixtures/sample-snapshot.json")).unwrap();
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        app.on_snapshot(snap, 0);
        app.tab = Tab::Sms;
        app
    }

    fn message(index: &str, phone: &str, body: &str) -> SmsMessage {
        SmsMessage {
            index: Some(index.to_string()),
            phone: Some(phone.to_string()),
            content: Some(body.to_string()),
            date: Some("2026-01-02 03:04:05".to_string()),
            unread: true,
        }
    }

    fn with_rows(rows: Vec<SmsMessage>) -> App {
        let mut app = app();
        app.on_extras(DeviceExtras {
            sms_inbox: rows,
            ..Default::default()
        });
        app
    }

    /// Body rows of the reader: the lines between its head and its length note.
    fn reader_body_rows(text: &str) -> usize {
        text.lines().filter(|l| l.contains("word")).count()
    }

    #[test]
    fn the_reader_grows_with_height() {
        let body: String = (0..400).map(|i| format!("word{i:03} ")).collect();
        let app = with_rows(vec![message("1", "+0000000001", body.trim_end())]);
        let short = render_to_string(&app, 100, 30);
        let tall = render_to_string(&app, 100, 60);
        let (a, b) = (reader_body_rows(&short), reader_body_rows(&tall));
        assert!(
            b > a,
            "a taller terminal shows more of the body: {a} vs {b}\n{tall}"
        );
        assert!(
            tall.contains("word119"),
            "the whole body fits at 100x60\n{tall}"
        );
    }

    #[test]
    fn an_empty_inbox_draws_no_reader() {
        let app = with_rows(Vec::new());
        let text = render_to_string(&app, 200, 55);
        assert!(text.contains("inbox is empty"), "\n{text}");
        assert!(text.contains("STORAGE"), "\n{text}");
        assert!(
            !text.contains("MESSAGE ·"),
            "no reader for no message\n{text}"
        );
        assert!(!text.contains("READ ON"), "\n{text}");
    }

    #[test]
    fn the_inbox_states_stay_apart() {
        let mut app = app();
        let not_read = render_to_string(&app, 120, 36);
        app.extras_requested = true;
        let reading = render_to_string(&app, 120, 36);
        let mut failed_app = self::app();
        failed_app.on_extras(DeviceExtras {
            sms_error: Some("request rejected by the firmware (100005)".into()),
            ..Default::default()
        });
        let failed = render_to_string(&failed_app, 120, 36);
        app.on_extras(DeviceExtras::default());
        let empty = render_to_string(&app, 120, 36);
        let marks = [
            ("press R to read the inbox", &not_read),
            ("reading inbox…", &reading),
            (
                "blocked: request rejected by the firmware (100005)",
                &failed,
            ),
            ("inbox is empty", &empty),
        ];
        for (i, (mark, frame)) in marks.iter().enumerate() {
            for (j, (other, _)) in marks.iter().enumerate() {
                assert_eq!(
                    frame.contains(other),
                    i == j,
                    "state {i} frame and mark {other:?}\n{frame}"
                );
            }
            assert!(frame.contains(mark));
        }
    }

    /// The SMS head names the keys that actually write: `d` deletes, `m`
    /// marks read, and `y` confirms either. `a` selects every row.
    #[test]
    fn the_write_hint_names_the_sms_write_keys() {
        let mut app = with_rows(vec![message("1", "+0000000001", "hello")]);
        app.allow_write = true;
        let text = render_to_string(&app, 160, 45);
        assert!(text.contains("d or m, then y"), "\n{text}");
        assert!(!text.contains("a then y"), "\n{text}");
    }

    /// The cursor row sits on the theme's selection colour, and the theme
    /// guarantees only its body text against that fill: every glyph on the
    /// row takes the foreground, and where a fixed palette is RGB the pair
    /// clears the body-text floor. `auto` reads this machine's desktop
    /// palette, so only the foreground rule is asserted for it.
    #[test]
    fn the_cursor_row_stays_readable_in_every_theme() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;
        for name in crate::theme::names() {
            let mut app = with_rows(vec![
                message("1", "+0000000001", "first body"),
                message("2", "+0000000002", "second body"),
            ]);
            app.theme = Theme::get(name);
            let t = app.theme.clone();
            let mut term = Terminal::new(TestBackend::new(160, 45)).unwrap();
            term.draw(|f| crate::ui::draw(f, &app)).unwrap();
            let buf = term.backend().buffer();
            let row = (0..45)
                .find(|&y| (0..160).any(|x| buf[(x, y)].symbol() == "▶"))
                .expect("cursor row");
            let start = (0..160).find(|&x| buf[(x, row)].symbol() == "▶").unwrap();
            let mut checked = 0;
            for x in start..160 {
                let cell = &buf[(x, row)];
                if cell.symbol().trim().is_empty() || cell.bg != t.selected {
                    continue;
                }
                checked += 1;
                assert_eq!(cell.fg, t.fg, "{name}: {:?} at {x}", cell.symbol());
                if *name == "auto" {
                    continue;
                }
                if let Some(ratio) = crate::theme::contrast(cell.fg, cell.bg) {
                    assert!(
                        ratio >= crate::theme::CONTRAST_FLOOR,
                        "{name}: {:?} at {x} {ratio:.2}:1 (fg {:?} on {:?})",
                        cell.symbol(),
                        cell.fg,
                        cell.bg
                    );
                }
            }
            assert!(
                checked > 10,
                "{name}: the cursor row was measured ({checked})"
            );
        }
    }

    #[test]
    fn wrapping_counts_cells_and_keeps_the_text() {
        let bodies = [
            "رسالة اصطناعية للاختبار فقط، ولا تحمل أي بيانات حقيقية من الجهاز أو الشبكة",
            "mixed نص عربي with English words and 123 numbers في سطر واحد",
            "全角文字の合成メッセージです。幅は二セルずつ数えます。",
            "emoji 📶📶 signal ✅ ok\nsecond line\n\nafter a blank line",
            "averyveryverylongwordwithoutanyspacethatmustbesplitbycells",
            "الاستقبال لا يعمل، لا إشارة ولا اتصال",
            "مَرْحَبًا بِكُمْ e\u{301}te\u{301}",
        ];
        for body in bodies {
            for cells in [2usize, 8, 13, 20, 37] {
                let lines = sms_reader_lines(body, cells);
                for l in &lines {
                    assert!(width_of(l) <= cells, "{l:?} wider than {cells}");
                }
                let joined: String = lines
                    .concat()
                    .chars()
                    .filter(|c| !c.is_whitespace())
                    .collect();
                let stored: String = body.chars().filter(|c| !c.is_whitespace()).collect();
                assert_eq!(joined, stored, "the reader keeps every character in order");
            }
        }
        // One cell cannot hold a wide glyph: it is marked, never drawn past
        // the border.
        let narrow = sms_reader_lines("桌a", 1);
        assert_eq!(narrow, ["…", "a"]);
        let rows = vec![
            message("1", "+0000000001", "a"),
            message("2", "+0000000002", "b"),
            message("3", "+0000000001", "c"),
        ];
        let s = sms_senders(&rows);
        assert_eq!(s.len(), 2);
        assert_eq!((s[0].msgs, s[1].msgs), (2, 1));
    }

    /// A sender's newest message is found by its date fields, not by text
    /// order, so a date without zero padding is not taken for the newest.
    #[test]
    fn a_sender_keeps_the_newest_date_by_value() {
        let mut rows = vec![
            message("1", "+0000000001", "a"),
            message("2", "+0000000001", "b"),
        ];
        rows[0].date = Some("2026-01-10 08:00:00".into());
        rows[1].date = Some("2026-1-9 23:00:00".into());
        assert_eq!(sms_senders(&rows)[0].last, "2026-01-10 08:00:00");
        rows.swap(0, 1);
        assert_eq!(sms_senders(&rows)[0].last, "2026-01-10 08:00:00");
    }

    /// The inbox count and the page count read one total, so a page read
    /// that brings a fresher total moves both.
    #[test]
    fn the_inbox_count_and_the_pager_read_one_total() {
        let mut app = with_rows(vec![message("1", "+0000000001", "a")]);
        let mut snap = app.snap.clone().unwrap();
        snap.sms = Some(crate::model::SmsCount {
            unread: 1,
            inbox: 3,
            outbox: 0,
            draft: 0,
            max: 500,
        });
        app.snap = Some(snap);
        app.sms.total = Some(41);
        let text: String = head_lines(&app, 120)
            .iter()
            .flat_map(|l| l.spans.iter().map(|s| s.content.to_string()))
            .collect();
        assert!(text.contains("inbox 41/500"), "{text}");
        assert!(text.contains("page 1 of 3"), "{text}");
    }
}
