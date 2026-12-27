//! The help screen: it fills the body between the tab bar and the status row,
//! so the header, the tabs and the status row stay drawn and owned by their own
//! functions, and polling and measurements go on underneath.
//!
//! The screen is a list of blocks. Each block has a heading and rows; a row is
//! one key, one line of text, one step or one sign. The rows of a section are
//! counted with each heading as one row, the unit `App::help_off` (the selected
//! row) and `App::help_cap` (the selectable rows one page shows) are kept in.
//! For All keys that list is exactly [`rows`], so the released readers of the
//! list still see what is drawn.
//!
//! From [`TWO_COLUMNS`] columns the blocks flow into two columns and a block
//! keeps its rows together; narrower, one column without borders. A row is
//! wrapped under its own column and never cut: a row whose lines do not fit
//! the window is left for the next one. The window follows the selection, and
//! the last line says how many rows are out of view and under which headings.
//!
//! A heading is its label on the title colour, the tab's number in the dim
//! colour and a thin rule to the end of the line. The fill is on the label
//! alone: some palettes give the heading and the keys the same colour, and the
//! fill keeps them apart. `inverse_reads_on_the_title_slot_in_every_palette` in
//! `theme::tests` holds the label readable on every palette this build ships.

use std::cell::Cell;

use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph};
use ratatui::Frame;

use crate::theme::Theme;

use super::tabs::{truncate, wrap_words};

/// Column the keys are padded to. Longer key groups are cut, never allowed to
/// run into their description.
const KEY_COL: u16 = 12;

/// The width from which the help draws two columns.
pub const TWO_COLUMNS: u16 = 100;

/// The frame height from which a blank line separates two blocks.
const ROOMY: u16 = 24;

/// Columns between the two columns.
const GAP: u16 = 3;

/// Column the keys of a step are padded to.
const STEP_KEYS: usize = 7;

/// Column the sign of a strange reading is padded to.
const ODD_SIGN: usize = 18;

/// Spaces between a sign and its meaning, so a sign as wide as its column
/// never reads as the first word of the sentence.
const ODD_GAP: usize = 2;

/// The description room from which one narrow column prints a key's full
/// text. Two columns always print it: there the short text would hide what
/// a wider screen has room to say.
const WIDE_ROOM: usize = 66;

/// The Metrics list's width beside the explanation: the longest name, its
/// fill and the group rule.
const METRIC_LIST: u16 = 22;

/// The most cells a radio ruler takes: past this a wider screen adds no
/// reading, only a longer bar.
pub(crate) const RULER_CELLS: usize = 60;

/// `help_top` value that asks the next frame to put the selected row's block
/// at the top of the window, as a fresh open or a tab switch wants.
pub const TOP_OF_SECTION: u16 = u16::MAX;

/// One line of the help. `keys` is what the user presses.
pub struct KeyRow {
    pub keys: &'static str,
    pub short: &'static str,
    pub full: &'static str,
}

/// A line of the help table: either a section heading or a key row. A heading
/// owns every key row under it until the next heading.
pub enum HelpRow {
    Heading(&'static str),
    Key(KeyRow),
}

/// The whole key list, in the order it is shown, with the section headings that
/// group it, built from [`crate::keys::KEY_TABLE`]. Global keys come first: a
/// user who is lost needs `q`, `?` and the section keys before anything else.
pub fn rows() -> Vec<HelpRow> {
    rows_for(false)
}

/// The list a session draws: a replay lists only the keys a replay answers to.
pub fn rows_for(replay: bool) -> Vec<HelpRow> {
    let mut out = Vec::new();
    for (head, entries) in crate::keys::table_rows(replay) {
        out.push(HelpRow::Heading(head));
        out.extend(entries.iter().map(|e| {
            HelpRow::Key(KeyRow {
                keys: e.keys,
                short: e.short,
                full: e.full,
            })
        }));
    }
    out
}

/// The row of `tab`'s heading in the key list.
pub fn section_row(tab: crate::app::Tab) -> u16 {
    section_row_in(&rows(), tab)
}

/// [`section_row`] in a given list: the heading that starts with the tab's
/// title in capitals, or the top when it has none.
pub fn section_row_in(rows: &[HelpRow], tab: crate::app::Tab) -> u16 {
    let title = tab.title().to_ascii_uppercase();
    rows.iter()
        .position(|row| matches!(row, HelpRow::Heading(h) if h.starts_with(&title)))
        .map_or(0, |i| i as u16)
}

/// The key rows alone, without the headings.
pub fn key_rows() -> Vec<KeyRow> {
    rows()
        .into_iter()
        .filter_map(|row| match row {
            HelpRow::Key(k) => Some(k),
            HelpRow::Heading(_) => None,
        })
        .collect()
}

/// The line under the help's top line. It says what this build can actually
/// do, instead of claiming read-only on a build that writes.
pub fn footer(allow_write: bool) -> &'static str {
    if allow_write {
        " writes enabled: a then y sends to the router"
    } else {
        " read-only build: start with --allow-write to write"
    }
}

/// One row of a help block.
pub enum HelpItem {
    /// A key from the table: what is pressed and the two lengths of its text.
    Key {
        keys: &'static str,
        short: &'static str,
        full: &'static str,
    },
    /// A sentence; `dim` for an aside. Never selected.
    Text { text: String, dim: bool },
    /// A numbered step: the keys it presses and what it does.
    Step {
        n: usize,
        keys: &'static str,
        text: &'static str,
    },
    /// A sign a page can show and what it means.
    Odd {
        sign: &'static str,
        text: &'static str,
    },
    /// A figure or a state of the Metrics list.
    Metric(crate::help_metrics::MetricId),
    /// A Network page `Enter` opens; `here` for the page in view.
    Goto {
        page: crate::help_pages::PageId,
        here: bool,
    },
}

impl HelpItem {
    /// Whether the selection can rest on this row.
    pub fn selectable(&self) -> bool {
        !matches!(self, HelpItem::Text { .. })
    }
}

/// A heading and the rows under it.
pub struct HelpBlock {
    /// The label drawn on the title colour.
    pub title: String,
    /// Drawn dim after the label: the tab's number, or what the block is.
    pub tag: String,
    /// Drawn in a border from [`TWO_COLUMNS`] columns, title on the border.
    pub framed: bool,
    /// Starts a new column in the two-column layout.
    pub new_column: bool,
    pub items: Vec<HelpItem>,
}

/// The All keys section: one block per section of the key table.
pub fn blocks_for(replay: bool) -> Vec<HelpBlock> {
    crate::keys::table_rows(replay)
        .iter()
        .map(|(head, entries)| {
            let (title, tag) = crate::keys::section_parts(head);
            HelpBlock {
                title: title.to_string(),
                tag: tag.to_string(),
                framed: false,
                new_column: false,
                items: entries
                    .iter()
                    .map(|e| HelpItem::Key {
                        keys: e.keys,
                        short: e.short,
                        full: e.full,
                    })
                    .collect(),
            }
        })
        .collect()
}

/// Per row of a section, headings included, whether the selection can rest
/// there.
pub fn help_selectable(blocks: &[HelpBlock]) -> Vec<bool> {
    let mut out = Vec::new();
    for b in blocks {
        out.push(false);
        out.extend(b.items.iter().map(HelpItem::selectable));
    }
    out
}

/// The blocks of the section on screen.
fn section_blocks(app: &crate::app::App) -> Vec<HelpBlock> {
    match shown_part(app) {
        crate::app::HelpPart::Page => page_blocks(app),
        crate::app::HelpPart::Metrics => metric_blocks(),
        crate::app::HelpPart::Keys => blocks_for(app.net.replay.is_some()),
    }
}

/// The section on screen: This page falls back to All keys where it is not
/// offered.
pub fn shown_part(app: &crate::app::App) -> crate::app::HelpPart {
    use crate::app::HelpPart;
    match app.help_part {
        HelpPart::Page if !crate::keys::help_has_page(app) => HelpPart::Keys,
        part => part,
    }
}

/// The sections `←` and `→` step through where the help is open.
pub fn offered_parts(app: &crate::app::App) -> Vec<crate::app::HelpPart> {
    use crate::app::HelpPart;
    if crate::keys::help_has_page(app) {
        vec![HelpPart::Page, HelpPart::Metrics, HelpPart::Keys]
    } else {
        vec![HelpPart::Metrics, HelpPart::Keys]
    }
}

/// One result of a help search: where it lives and what it says.
#[derive(Clone, Debug, PartialEq)]
pub struct HelpHit {
    pub part: crate::app::HelpPart,
    /// The row it lives on in its section, headings counted.
    pub row: u16,
    /// The key, the name or the sign.
    pub name: String,
    pub text: String,
}

impl HelpHit {
    pub fn section(&self) -> &'static str {
        match self.part {
            crate::app::HelpPart::Page => "This page",
            crate::app::HelpPart::Metrics => "Metrics",
            crate::app::HelpPart::Keys => "All keys",
        }
    }
}

/// The help rows that hold `query`, any case: the steps, signs, keys and
/// numbers of This page where it is offered, the Metrics entries with
/// every field of their explanations, and All keys. Empty for an empty query.
pub fn help_hits(app: &crate::app::App, query: &str) -> Vec<HelpHit> {
    use crate::app::HelpPart;
    use crate::help_metrics::{metric_help, Limits};
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    let has = |parts: &[&str]| parts.iter().any(|p| p.to_lowercase().contains(&q));
    let mut out = Vec::new();
    for part in offered_parts(app) {
        let blocks = match part {
            HelpPart::Page => page_blocks(app),
            HelpPart::Metrics => metric_blocks(),
            HelpPart::Keys => blocks_for(app.net.replay.is_some()),
        };
        let mut row = 0u16;
        for b in &blocks {
            row += 1;
            for item in &b.items {
                let hit = |name: &str, text: &str| HelpHit {
                    part,
                    row,
                    name: name.to_string(),
                    text: text.to_string(),
                };
                match item {
                    HelpItem::Key { keys, full, .. } if has(&[keys, full]) => {
                        out.push(hit(keys, full));
                    }
                    HelpItem::Step { keys, text, .. } if has(&[keys, text]) => {
                        out.push(hit(keys, text));
                    }
                    HelpItem::Odd { sign, text } if has(&[sign, text]) => out.push(hit(sign, text)),
                    HelpItem::Goto { page, here } => {
                        let (name, text) = (goto_name(*page), goto_text(*page, *here));
                        if has(&[&name, &text]) {
                            out.push(hit(&name, &text));
                        }
                    }
                    HelpItem::Metric(id) => {
                        let h = metric_help(*id, &Limits::CODE);
                        if has(&[
                            id.name(),
                            id.brief(),
                            &h.measures,
                            &h.read,
                            &h.absent,
                            &h.shown,
                        ]) {
                            out.push(hit(id.name(), id.brief()));
                        }
                    }
                    _ => {}
                }
                row += 1;
            }
        }
    }
    out
}

/// The results of the open help search, the selected one kept on screen.
fn draw_hits(f: &mut Frame, area: Rect, app: &crate::app::App) {
    f.render_widget(Clear, area);
    if area.height == 0 || area.width == 0 {
        return;
    }
    let t = &app.theme;
    let query = app.input.as_ref().map_or("", |i| i.value.as_str());
    let hits = help_hits(app, query);
    let w = area.width as usize;
    // The field is on the heading line, where the search is.
    let mut head = vec![Span::styled(
        " HELP".to_string(),
        Style::default().fg(t.title).add_modifier(Modifier::BOLD),
    )];
    let found = format!("{} found", hits.len());
    head.extend(crate::ui::dialog::field_line(app, w.saturating_sub(5), &found).spans);
    let mut lines = vec![Line::from(head)];
    let body_h = (area.height as usize).saturating_sub(2).max(1);
    let sel = (app.help_hit as usize).min(hits.len().saturating_sub(1));
    let mut drawn: Vec<(Line<'static>, Option<usize>)> = Vec::new();
    if hits.is_empty() {
        let say = if query.trim().is_empty() {
            "type to search the keys, metrics, states and steps".to_string()
        } else {
            format!("nothing matches {query}: Backspace edits, Esc returns")
        };
        for c in wrap_words(&say, w.saturating_sub(1).max(1)) {
            drawn.push((
                Line::from(Span::styled(format!(" {c}"), Style::default().fg(t.dim))),
                None,
            ));
        }
    }
    let sect_w = 10usize;
    let name_w = 14usize.min(w / 4);
    let room = w.saturating_sub(sect_w + name_w + 3).max(8);
    for (i, h) in hits.iter().enumerate() {
        let style = if i == sel {
            Style::default()
                .fg(t.inverse)
                .bg(t.accent)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(t.accent)
        };
        // A name wider than its column takes the text's place on the first line.
        let long = h.name.chars().count() > name_w;
        let mut text = wrap_words(&h.text, room);
        if long {
            text.insert(0, String::new());
        }
        for (j, c) in text.into_iter().enumerate() {
            let line = if j == 0 {
                let name = if long {
                    h.name.clone()
                } else {
                    format!("{:<name_w$}", h.name)
                };
                Line::from(vec![
                    Span::styled(
                        format!(" {:<sect_w$}", h.section()),
                        Style::default().fg(t.dim),
                    ),
                    Span::styled(name, style),
                    Span::styled(format!(" {c}"), Style::default().fg(t.fg)),
                ])
            } else {
                Line::from(Span::styled(
                    format!(" {}{c}", " ".repeat(sect_w + name_w + 1)),
                    Style::default().fg(t.fg),
                ))
            };
            drawn.push((line, Some(i)));
        }
    }
    // The window starts on a result and holds the selected one whole.
    let first = |i: usize| drawn.iter().position(|d| d.1 == Some(i)).unwrap_or(0);
    let last = |i: usize| drawn.iter().rposition(|d| d.1 == Some(i)).unwrap_or(0);
    let mut top = app.help_top.get() as usize;
    if top > first(sel) {
        top = first(sel);
    }
    while last(sel) >= top + body_h && top < first(sel) {
        top = drawn
            .iter()
            .enumerate()
            .skip(top + 1)
            .find(|(k, d)| d.1 != drawn[*k - 1].1)
            .map_or(first(sel), |(k, _)| k);
    }
    app.help_top.set(top as u16);
    let end = (top + body_h).min(drawn.len());
    lines.extend(drawn[top.min(end)..end].iter().map(|d| d.0.clone()));
    while lines.len() < (area.height as usize).saturating_sub(1) {
        lines.push(Line::from(""));
    }
    lines.truncate((area.height as usize).saturating_sub(1));
    let below = hits.len().saturating_sub(
        drawn[..end]
            .iter()
            .filter_map(|d| d.1)
            .max()
            .map_or(0, |m| m + 1),
    );
    let (_, down) = if app.graph.is_ascii() {
        ("^", "v")
    } else {
        ("▲", "▼")
    };
    lines.push(Line::from(Span::styled(
        if below > 0 {
            format!(" {down} {below} more results")
        } else {
            String::new()
        },
        Style::default().fg(t.dim),
    )));
    f.render_widget(Paragraph::new(lines), area);
}

/// The Metrics section: one block per group.
pub fn metric_blocks() -> Vec<HelpBlock> {
    crate::help_metrics::metric_list()
        .into_iter()
        .map(|(group, ids)| HelpBlock {
            title: group.title().to_string(),
            tag: String::new(),
            framed: false,
            new_column: false,
            items: ids.into_iter().map(HelpItem::Metric).collect(),
        })
        .collect()
}

/// The row of `id` in the Metrics section, headings counted.
pub fn metric_row(id: crate::help_metrics::MetricId) -> u16 {
    let mut row = 0u16;
    for b in metric_blocks() {
        row += 1;
        for item in &b.items {
            if matches!(item, HelpItem::Metric(m) if *m == id) {
                return row;
            }
            row += 1;
        }
    }
    0
}

/// The item the selection rests on in the section on screen.
pub fn selected_item(app: &crate::app::App) -> Option<HelpItem> {
    let blocks = section_blocks(app);
    let selectable = help_selectable(&blocks);
    let sel = clamp_sel(&selectable, app.help_off as usize);
    let mut row = 0usize;
    for b in blocks {
        row += 1;
        for item in b.items {
            if row == sel {
                return Some(item);
            }
            row += 1;
        }
    }
    None
}

/// The Metrics entry the selected row explains: a number or a sign with a
/// STATES entry on This page, the selected entry in Metrics.
pub fn selected_metric(app: &crate::app::App) -> Option<crate::help_metrics::MetricId> {
    match selected_item(app)? {
        HelpItem::Metric(id) => Some(id),
        HelpItem::Odd { sign, .. } => crate::help_metrics::state_of_sign(sign),
        _ => None,
    }
}

/// Move the selection by `delta` rows. In Metrics the move keys first read on
/// through an explanation taller than its window, by a line, or by the
/// window's height for a page key, and the selection moves only when nothing
/// is left; back the same way. A new entry starts at its first line.
pub fn step_selection(app: &mut crate::app::App, delta: i16) {
    if shown_part(app) == crate::app::HelpPart::Metrics && delta != 0 {
        let by = if delta.unsigned_abs() > 1 {
            app.help_detail_page.get().max(1)
        } else {
            1
        };
        let left = app.help_detail_left.get();
        if delta > 0 && left > 0 {
            let by = by.min(left);
            app.help_detail += by;
            app.help_detail_left.set(left - by);
            return;
        }
        if delta < 0 && app.help_detail > 0 {
            let by = by.min(app.help_detail);
            app.help_detail -= by;
            app.help_detail_left.set(left + by);
            return;
        }
    }
    let rows = selectable_rows(app);
    let mut at = (app.help_off as usize).min(rows.len().saturating_sub(1));
    // Start where the screen shows the selection: on this row or the next one
    // it can take.
    if let Some(i) = (at..rows.len())
        .find(|i| rows[*i])
        .or_else(|| (0..at).rev().find(|i| rows[*i]))
    {
        at = i;
    }
    for _ in 0..delta.unsigned_abs() {
        let next = if delta > 0 {
            (at + 1..rows.len()).find(|i| rows[*i])
        } else {
            (0..at).rev().find(|i| rows[*i])
        };
        match next {
            Some(n) => at = n,
            None => break,
        }
    }
    if at as u16 != app.help_off {
        app.help_detail = 0;
        app.help_detail_left.set(0);
    }
    app.help_off = at as u16;
}

/// Where This page starts its selection: the first step or key, never a
/// row of the Network page list above them.
pub fn page_start(app: &crate::app::App) -> u16 {
    let blocks = page_blocks(app);
    let mut row = 0u16;
    for b in &blocks {
        row += 1;
        for item in &b.items {
            if item.selectable() && !matches!(item, HelpItem::Goto { .. }) {
                return row;
            }
            row += 1;
        }
    }
    0
}

/// A Network page as the page bar names it, Topology with its view.
fn goto_name(page: crate::help_pages::PageId) -> String {
    use crate::help_pages::PageId;
    use crate::network::view::NetworkPage;
    match page {
        PageId::Net(p) => p.title().to_string(),
        PageId::Topo(v) => format!("{} {}", NetworkPage::Topology.title(), v.label()),
        _ => String::new(),
    }
}

/// What a row of the Network page list says: the page in view says so.
fn goto_text(page: crate::help_pages::PageId, here: bool) -> String {
    let brief = crate::help_pages::page_brief(page);
    if here {
        format!("you are here · {brief}")
    } else {
        brief.to_string()
    }
}

/// Whether This page is on screen: chosen, and offered where the help is.
fn on_page(app: &crate::app::App) -> bool {
    app.help_part == crate::app::HelpPart::Page && crate::keys::help_has_page(app)
}

/// This page: what the page answers, then its keys, which start a column.
pub fn page_blocks(app: &crate::app::App) -> Vec<HelpBlock> {
    let id = crate::help_pages::page_id(app);
    let help = crate::help_pages::page_help(id);
    let block = |title: &str, items: Vec<HelpItem>| HelpBlock {
        title: title.to_string(),
        tag: String::new(),
        framed: true,
        new_column: false,
        items,
    };
    let answer = block(
        "WHAT THIS PAGE ANSWERS",
        vec![HelpItem::Text {
            text: help.answer.to_string(),
            dim: false,
        }],
    );
    let mut blocks = vec![answer];
    let pages = crate::help_pages::network_pages();
    if id == crate::help_pages::PageId::Classic || pages.contains(&id) {
        let mut list = block(
            "NETWORK PAGES",
            pages
                .into_iter()
                .map(|page| HelpItem::Goto {
                    page,
                    here: page == id,
                })
                .collect(),
        );
        list.tag = "· Enter opens its help".to_string();
        blocks.push(list);
    }
    if !help.steps.is_empty() {
        let mut items: Vec<HelpItem> = help
            .steps
            .iter()
            .enumerate()
            .map(|(i, s)| HelpItem::Step {
                n: i + 1,
                keys: s.keys,
                text: s.text,
            })
            .collect();
        if !help.why.is_empty() {
            items.push(HelpItem::Text {
                text: help.why.to_string(),
                dim: true,
            });
        }
        let mut steps = block("DO THIS", items);
        steps.tag = format!("· {}", help.goal);
        blocks.push(steps);
    }
    if !help.odd.is_empty() {
        blocks.push(block(
            "IF IT LOOKS WRONG",
            help.odd
                .iter()
                .map(|(sign, text)| HelpItem::Odd { sign, text })
                .collect(),
        ));
    }
    let mut keys = block(
        "KEYS HERE",
        crate::keys::page_rows(app)
            .into_iter()
            .map(|e| HelpItem::Key {
                keys: e.keys,
                short: e.short,
                full: e.full,
            })
            .collect(),
    );
    keys.new_column = true;
    blocks.push(keys);
    let numbers = crate::help_metrics::numbers_on(id);
    if !numbers.is_empty() {
        let mut block = block(
            "NUMBERS HERE",
            numbers.iter().map(|m| HelpItem::Metric(*m)).collect(),
        );
        block.tag = "· Enter explains".to_string();
        blocks.push(block);
    }
    blocks
}

/// The rows of the section on screen, headings included: what `help_off`
/// counts and what the keys may select.
pub fn selectable_rows(app: &crate::app::App) -> Vec<bool> {
    help_selectable(&section_blocks(app))
}

/// The line under the top line: what works where the help was opened.
fn note(app: &crate::app::App) -> String {
    if on_page(app) || shown_part(app) == crate::app::HelpPart::Metrics {
        String::new()
    } else if app.net.replay.is_some() {
        " a replay answers only the keys below".to_string()
    } else if app.view != crate::app::View::Full {
        format!(
            " {} view: only GLOBAL KEYS work here; v cycles to full",
            app.view.name()
        )
    } else {
        footer(app.allow_write).to_string()
    }
}

/// Draw the help screen into `area`, the body between the tab bar and the
/// status row.
pub fn draw_screen(f: &mut Frame, area: Rect, app: &crate::app::App, frame_h: u16) {
    if crate::keys::help_searching(app) {
        draw_hits(f, area, app);
        return;
    }
    let blocks = section_blocks(app);
    let part = shown_part(app);
    let metric = (part == crate::app::HelpPart::Metrics)
        .then(|| selected_metric(app))
        .flatten()
        .map(|id| MetricView {
            id,
            reading: reading(app, id),
            detail: app.help_detail,
            left: &app.help_detail_left,
            page: &app.help_detail_page,
        });
    let screen = Screen {
        part,
        metric,
        theme: &app.theme,
        ascii: app.graph.is_ascii(),
        roomy: frame_h >= ROOMY,
        note: note(app),
        page: on_page(app).then(|| crate::help_pages::you_are_on(crate::help_pages::page_id(app))),
        offers_page: crate::keys::help_has_page(app),
        wide: area.width >= TWO_COLUMNS,
        sel: app.help_off,
        top: &app.help_top,
        cap: &app.help_cap,
    };
    screen.draw(f, area, &blocks);
}

/// Draw the All keys list into `area`. `off` is the selected row of
/// [`rows`], and the selectable rows one page shows are recorded through
/// `cap`.
pub fn draw(
    f: &mut Frame,
    area: Rect,
    theme: &Theme,
    allow_write: bool,
    off: u16,
    cap: &Cell<u16>,
) {
    let top = Cell::new(TOP_OF_SECTION);
    let screen = Screen {
        part: crate::app::HelpPart::Keys,
        metric: None,
        theme,
        ascii: false,
        roomy: area.height >= ROOMY,
        note: footer(allow_write).to_string(),
        page: None,
        offers_page: false,
        wide: area.width >= TWO_COLUMNS,
        sel: off,
        top: &top,
        cap,
    };
    screen.draw(f, area, &blocks_for(false));
}

/// What a Metrics entry shows of its value now.
enum Reading {
    /// A radio figure: the value with its class, or `-` and why, and the
    /// scale its ruler is drawn on.
    Radio {
        value: Option<f32>,
        unit: &'static str,
        class: &'static str,
        colour: ratatui::style::Color,
        range: (f32, f32),
        /// Fair from, then good from.
        bands: (f32, f32),
        stale: bool,
        why: &'static str,
    },
    /// A figure in words: its value now, or `-` and why.
    Plain(String),
    /// A state: no value of its own.
    State,
}

/// Why a radio figure has no value.
fn radio_why(app: &crate::app::App) -> &'static str {
    if app.snap.is_none() {
        "no radio read yet"
    } else {
        "the router sent no reading"
    }
}

/// The value of `id` now, from the reads the pages draw.
fn reading(app: &crate::app::App, id: crate::help_metrics::MetricId) -> Reading {
    use crate::help_metrics::{Limits, MetricId as M};
    use crate::ui::tabs::{quality_label, RSRP_RANGE, RSRQ_RANGE, RSSI_RANGE, SINR_RANGE};
    let t = &app.theme;
    let sig = app.snap.as_ref().map(|s| &s.signal);
    let l = Limits::CODE;
    let radio = |value: Option<f32>,
                 unit: &'static str,
                 range: (f32, f32),
                 (good, fair): (f32, f32),
                 colour: &dyn Fn(f32) -> ratatui::style::Color| Reading::Radio {
        value,
        unit,
        class: quality_label(id.name(), value),
        colour: value.map_or(t.dim, colour),
        range,
        bands: (fair, good),
        stale: app.stale(),
        why: radio_why(app),
    };
    let ms = |v: Option<f64>, why: &str| match v {
        Some(v) => format!("now {v:.1} ms"),
        None => format!("now - · {why}"),
    };
    let quiet = "no reply in this window";
    match id {
        M::Sinr => radio(
            sig.and_then(|s| s.sinr_db),
            "dB",
            SINR_RANGE,
            l.sinr,
            &|v| t.sinr_color(v),
        ),
        M::Rsrp => radio(
            sig.and_then(|s| s.rsrp_dbm),
            "dBm",
            RSRP_RANGE,
            l.rsrp,
            &|v| t.rsrp_color(v),
        ),
        M::Rsrq => radio(
            sig.and_then(|s| s.rsrq_db),
            "dB",
            RSRQ_RANGE,
            l.rsrq,
            &|v| t.rsrq_color(v),
        ),
        M::Rssi => radio(
            sig.and_then(|s| s.rssi_dbm),
            "dBm",
            RSSI_RANGE,
            l.rssi,
            &|v| t.rssi_color(v),
        ),
        M::Rtt | M::P50 | M::P95 | M::P99 | M::Jitter | M::Loss => {
            let st = app.net.stats();
            Reading::Plain(match id {
                M::Rtt => ms(st.current_ms, "the newest attempt got no reply"),
                M::P50 => ms(st.p50_ms, quiet),
                M::P95 => match st.p95_shown() {
                    Some(v) => format!("now {v:.1} ms"),
                    None => format!("now - · n<{} replies", l.p95_min),
                },
                M::P99 => match st.p99_shown() {
                    Some(v) => format!("now {v:.1} ms"),
                    None => format!("now - · n<{} replies", l.p99_min),
                },
                M::Jitter => ms(st.jitter_ms, quiet),
                _ => match st.loss_pct {
                    Some(v) => format!("now {v:.1} %"),
                    None => "now - · no ICMP attempt in this window".to_string(),
                },
            })
        }
        M::Repeated | M::NewNames | M::Confidence => {
            let Some((r, at)) = app.dns.report.as_ref() else {
                return Reading::Plain("now - · no DNS run in this session".to_string());
            };
            Reading::Plain(match id {
                M::Repeated => ms(r.repeated.stats.map(|s| s.median_ms), "too few answers"),
                M::NewNames => ms(r.new_names.stats.map(|s| s.median_ms), "too few answers"),
                _ => {
                    let reading = crate::network::dns::network_reading(app.net.all_samples(), *at);
                    match crate::network::dns::judge_dns(r, reading).confidence {
                        Some(c) => format!("now {}", c.label()),
                        None => "now - · nothing was judged".to_string(),
                    }
                }
            })
        }
        _ => Reading::State,
    }
}

/// The Metrics entry on screen and its reading.
struct MetricView<'a> {
    id: crate::help_metrics::MetricId,
    reading: Reading,
    /// Lines of the explanation scrolled past.
    detail: u16,
    /// Where the frame records the lines left below and the window's height.
    left: &'a Cell<u16>,
    page: &'a Cell<u16>,
}

/// What one frame of the help needs besides its blocks.
struct Screen<'a> {
    /// The section on screen.
    part: crate::app::HelpPart,
    /// Metrics: the selected entry.
    metric: Option<MetricView<'a>>,
    theme: &'a Theme,
    ascii: bool,
    roomy: bool,
    note: String,
    /// Where This page is, when it is on screen.
    page: Option<String>,
    /// Whether This page is offered beside All keys.
    offers_page: bool,
    /// Two columns: every key row prints its full text.
    wide: bool,
    sel: u16,
    top: &'a Cell<u16>,
    cap: &'a Cell<u16>,
}

/// One drawn line and the section row it belongs to (`None` for a blank line
/// or a border).
type Drawn = (Line<'static>, Option<usize>);

impl Screen<'_> {
    fn draw(&self, f: &mut Frame, area: Rect, blocks: &[HelpBlock]) {
        f.render_widget(Clear, area);
        if area.height == 0 || area.width == 0 {
            return;
        }
        let mut lines: Vec<Line> = vec![self.top_line(area.width)];
        // The note wraps rather than being cut; a short frame keeps its rows.
        if area.height >= 4 && !self.note.is_empty() {
            let room = area.width.saturating_sub(1).max(1) as usize;
            let mut note = wrap_words(self.note.trim_start(), room);
            note.truncate(if area.height >= 12 { 2 } else { 1 });
            for chunk in note {
                lines.push(Line::from(Span::styled(
                    format!(" {chunk}"),
                    Style::default().fg(self.theme.dim),
                )));
            }
        }
        let fixed = lines.len() as u16 + 1;
        let body_h = area.height.saturating_sub(fixed).max(1) as usize;
        let selectable = help_selectable(blocks);
        let sel = clamp_sel(&selectable, self.sel as usize);
        let (shown, hidden) = if let Some(m) = &self.metric {
            self.metrics(area.width, body_h, blocks, sel, m)
        } else if area.width >= TWO_COLUMNS {
            self.columns(area.width, body_h, blocks, sel)
        } else {
            self.single(area.width, body_h, blocks, sel)
        };
        lines.extend(shown);
        while lines.len() < (area.height as usize).saturating_sub(1) {
            lines.push(Line::from(""));
        }
        lines.truncate((area.height as usize).saturating_sub(1));
        lines.push(Line::from(Span::styled(
            truncate(&hidden, area.width as usize),
            Style::default().fg(self.theme.dim),
        )));
        f.render_widget(Paragraph::new(lines), area);
    }

    /// `HELP`, the build, and the sections with the one on screen filled.
    fn top_line(&self, width: u16) -> Line<'static> {
        let t = self.theme;
        let version = format!(" v{}", env!("CARGO_PKG_VERSION"));
        let mut spans = vec![Span::styled(
            " HELP".to_string(),
            Style::default().fg(t.title).add_modifier(Modifier::BOLD),
        )];
        use crate::app::HelpPart;
        let mut parts = vec![
            (HelpPart::Metrics, " Metrics "),
            (HelpPart::Keys, " All keys "),
        ];
        if self.offers_page {
            parts.insert(0, (HelpPart::Page, " This page "));
        }
        if 5 + version.chars().count() + 12 <= width as usize {
            spans.push(Span::styled(version, Style::default().fg(t.dim)));
        }
        let on = Style::default()
            .fg(t.inverse)
            .bg(t.title)
            .add_modifier(Modifier::BOLD);
        let off = Style::default().fg(t.accent);
        spans.push(Span::raw("  "));
        for (i, (part, label)) in parts.into_iter().enumerate() {
            if i > 0 {
                spans.push(Span::raw(" "));
            }
            let style = if part == self.part { on } else { off };
            spans.push(Span::styled(label.to_string(), style));
        }
        // Where the reader is, at the right end when it fits. A narrow line
        // drops the leading tab of a nested place: the tab bar names it.
        if let Some(full) = &self.page {
            let used: usize = spans.iter().map(|s| s.content.chars().count()).sum();
            let room = (width as usize).saturating_sub(used);
            let fits = |p: &str| format!("you are on {p} ").chars().count() + 2 <= room;
            let place = match full.split_once(" › ") {
                Some((_, inner)) if !fits(full) => inner.to_string(),
                _ => full.clone(),
            };
            let text = format!("you are on {place} ");
            if fits(&place) {
                spans.push(Span::raw(" ".repeat(room - text.chars().count())));
                spans.push(Span::styled(
                    "you are on ".to_string(),
                    Style::default().fg(t.dim),
                ));
                spans.push(Span::styled(format!("{place} "), Style::default().fg(t.fg)));
            }
        }
        Line::from(spans)
    }

    /// One column without borders: the rows as one list of lines, and the
    /// window that holds the selected row.
    fn single(
        &self,
        width: u16,
        h: usize,
        blocks: &[HelpBlock],
        sel: usize,
    ) -> (Vec<Line<'static>>, String) {
        let mut drawn: Vec<Drawn> = Vec::new();
        // The first line of every row, and of every block with the blank before it.
        let mut row_start: Vec<usize> = Vec::new();
        let mut block_start: Vec<usize> = Vec::new();
        let mut row = 0usize;
        for (bi, b) in blocks.iter().enumerate() {
            block_start.push(drawn.len());
            if bi > 0 && self.roomy {
                drawn.push((Line::from(""), None));
            }
            row_start.push(drawn.len());
            drawn.push((self.heading(b, width), Some(row)));
            row += 1;
            for item in &b.items {
                row_start.push(drawn.len());
                for l in self.item_lines(item, width, row == sel) {
                    drawn.push((l, Some(row)));
                }
                row += 1;
            }
        }
        let total = drawn.len();
        let row_end = |r: usize| row_start.get(r + 1).copied().unwrap_or(total);
        // The window starts on a row (or the blank before a block), never inside one.
        let starts: Vec<usize> = {
            let mut s: Vec<usize> = row_start.iter().chain(&block_start).copied().collect();
            s.sort_unstable();
            s.dedup();
            s
        };
        // The heading comes along when the first row under it is selected.
        let want = if is_first_row(blocks, sel) {
            row_start[sel - 1]
        } else {
            row_start[sel]
        };
        let mut top = self.top.get() as usize;
        if self.top.get() == TOP_OF_SECTION || top > want {
            top = want;
        }
        while row_end(sel) > top + h {
            match starts.iter().find(|s| **s > top) {
                Some(next) if *next <= row_start[sel] => top = *next,
                _ => break,
            }
        }
        // No empty space under the last row while earlier rows wait above.
        while top > 0 && total - top < h {
            let prev = starts.iter().rev().find(|s| **s < top).copied();
            match prev {
                Some(p) if total - p <= h => top = p,
                _ => break,
            }
        }
        top = top.min(total.saturating_sub(1));
        self.top.set(top as u16);
        // Whole rows only: a row that does not fit is left for the next window.
        let mut end = (top + h).min(total);
        while end < total && end > top {
            let r = drawn[end].1;
            if r.is_some() && drawn[end - 1].1 == r {
                end -= 1;
            } else {
                break;
            }
        }
        // A heading whose rows all fell below the window says nothing.
        let heads = heading_rows(blocks);
        while end > top + 1 && drawn[end - 1].1.is_none_or(|r| heads.contains(&r)) {
            end -= 1;
        }
        let shown: Vec<Line<'static>> = drawn[top..end].iter().map(|d| d.0.clone()).collect();
        let visible: std::collections::BTreeSet<usize> =
            drawn[top..end].iter().filter_map(|d| d.1).collect();
        self.cap.set(selectable_in(blocks, &visible).max(1) as u16);
        (shown, self.hidden(blocks, &visible, width))
    }

    /// From [`TWO_COLUMNS`] columns: the blocks flow down a column and on to
    /// the next, a block kept whole where it fits, and two columns are shown,
    /// the pair that holds the selected row.
    fn columns(
        &self,
        width: u16,
        h: usize,
        blocks: &[HelpBlock],
        sel: usize,
    ) -> (Vec<Line<'static>>, String) {
        let cw = (width - GAP) / 2;
        let mut cols: Vec<Vec<Drawn>> = vec![Vec::new()];
        let mut row = 0usize;
        for b in blocks {
            let first = row;
            let items: Vec<(usize, Vec<Line<'static>>)> = b
                .items
                .iter()
                .enumerate()
                .map(|(i, item)| {
                    let r = first + 1 + i;
                    (r, self.item_lines(item, cw - frame_pad(b), r == sel))
                })
                .collect();
            row += 1 + b.items.len();
            let frame = if b.framed { 2 } else { 1 };
            let need: usize = frame + items.iter().map(|(_, l)| l.len()).sum::<usize>();
            let col = cols.last_mut().expect("a column");
            if !col.is_empty() && (b.new_column || col.len() + gap_lines(self.roomy) + need > h) {
                cols.push(Vec::new());
            }
            let mut part = 0usize;
            let mut rest = items.as_slice();
            loop {
                let col = cols.last_mut().expect("a column");
                if !col.is_empty() && self.roomy {
                    col.push((Line::from(""), None));
                }
                let room = h.saturating_sub(col.len() + frame);
                // Whole rows that fit, at least one so a tall row still moves on.
                let mut take = 0usize;
                let mut used = 0usize;
                for (_, l) in rest {
                    if used + l.len() > room && take > 0 {
                        break;
                    }
                    used += l.len();
                    take += 1;
                }
                let head_row = if part == 0 { Some(first) } else { None };
                self.push_block(col, b, cw, head_row, &rest[..take]);
                rest = &rest[take..];
                part += 1;
                if rest.is_empty() {
                    break;
                }
                cols.push(Vec::new());
            }
        }
        if cols.last().is_some_and(Vec::is_empty) {
            cols.pop();
        }
        let col_of_sel = cols
            .iter()
            .position(|c| c.iter().any(|d| d.1 == Some(sel)))
            .unwrap_or(0);
        let last_pair = cols.len().saturating_sub(2);
        let mut c = if self.top.get() == TOP_OF_SECTION {
            col_of_sel
        } else {
            self.top.get() as usize
        };
        if col_of_sel < c {
            c = col_of_sel;
        }
        if col_of_sel > c + 1 {
            c = col_of_sel - 1;
        }
        c = c.min(last_pair);
        self.top.set(c as u16);
        let empty: Vec<Drawn> = Vec::new();
        let left = cols.get(c).unwrap_or(&empty);
        let right = cols.get(c + 1).unwrap_or(&empty);
        let mut shown = Vec::new();
        for i in 0..left.len().max(right.len()) {
            let mut spans: Vec<Span<'static>> = Vec::new();
            let l = left.get(i).map(|d| d.0.clone()).unwrap_or_default();
            let lw = l.width();
            spans.extend(l.spans);
            spans.push(Span::raw(
                " ".repeat((cw as usize + GAP as usize).saturating_sub(lw)),
            ));
            if let Some(r) = right.get(i) {
                spans.extend(r.0.spans.clone());
            }
            shown.push(Line::from(spans));
        }
        let visible: std::collections::BTreeSet<usize> = left
            .iter()
            .chain(right.iter())
            .filter_map(|d| d.1)
            .collect();
        self.cap.set(selectable_in(blocks, &visible).max(1) as u16);
        (shown, self.hidden(blocks, &visible, width))
    }

    /// The explanation of the selected entry in `width` columns: its name and
    /// unit, its value now, then what it measures, how to read it, what a
    /// missing value means and where it shows.
    fn explanation(&self, m: &MetricView, width: u16) -> Vec<Line<'static>> {
        use crate::help_metrics::{metric_help, Limits};
        let t = self.theme;
        let help = metric_help(m.id, &Limits::CODE);
        let room = (width as usize).saturating_sub(2).max(4);
        let mut out = vec![Line::from(vec![
            Span::styled(
                format!(" {}", m.id.name()),
                Style::default().fg(t.title).add_modifier(Modifier::BOLD),
            ),
            Span::styled(format!(" · {}", help.unit), Style::default().fg(t.dim)),
        ])];
        let text = |out: &mut Vec<Line<'static>>, text: &str, style: Style| {
            for c in wrap_words(text, room) {
                out.push(Line::from(Span::styled(format!("  {c}"), style)));
            }
        };
        match &m.reading {
            Reading::Radio {
                value,
                unit,
                class,
                colour,
                range,
                bands,
                stale,
                why,
            } => match value {
                Some(v) => {
                    let mut now = format!("now {v:.0} {unit} · {class}");
                    if *stale {
                        now.push_str(" · stale");
                    }
                    text(&mut out, &now, Style::default().fg(*colour));
                    // A scale, not a fill: it stops short of the edge.
                    let bar_w = room.saturating_sub(1).min(RULER_CELLS);
                    let spec = super::widgets::RulerSpec {
                        min: f64::from(range.0),
                        max: f64::from(range.1),
                        poor_until: f64::from(bands.0),
                        fair_until: f64::from(bands.1),
                        width: bar_w,
                    };
                    let mut bar =
                        super::widgets::ruler(f64::from(*v), &spec, t.ok, t.warn, t.danger);
                    if self.ascii {
                        for span in &mut bar.spans {
                            let plain: String = span
                                .content
                                .chars()
                                .map(|c| match c {
                                    '█' => '#',
                                    '░' => '.',
                                    '┊' => ':',
                                    other => other,
                                })
                                .collect();
                            span.content = plain.into();
                        }
                    }
                    bar.spans.insert(0, Span::raw("  "));
                    out.push(bar);
                    let (lo, hi) = (format!("{:.0}", range.0), format!("{:.0} {unit}", range.1));
                    let gap = bar_w.saturating_sub(lo.chars().count() + hi.chars().count());
                    out.push(Line::from(Span::styled(
                        format!("  {lo}{}{hi}", " ".repeat(gap)),
                        Style::default().fg(t.dim),
                    )));
                }
                None => text(
                    &mut out,
                    &format!("now - · {why}"),
                    Style::default().fg(t.dim),
                ),
            },
            Reading::Plain(now) => text(&mut out, now, Style::default().fg(t.fg)),
            Reading::State => {}
        }
        for (label, body) in [
            ("What it measures", help.measures.as_str()),
            ("How to read it", help.read.as_str()),
            ("With no value", help.absent.as_str()),
            ("Shown on", help.shown.as_str()),
        ] {
            out.push(Line::from(Span::styled(
                format!(" {label}"),
                Style::default().fg(t.accent).add_modifier(Modifier::BOLD),
            )));
            text(&mut out, body, Style::default().fg(t.fg));
        }
        out
    }

    /// Metrics: the list and the explanation of the selected entry, side by
    /// side from [`TWO_COLUMNS`] columns, under the selected row below that.
    /// An explanation taller than its window is read on with the move keys,
    /// never cut; the frame records what is left for them.
    fn metrics(
        &self,
        width: u16,
        h: usize,
        blocks: &[HelpBlock],
        sel: usize,
        m: &MetricView,
    ) -> (Vec<Line<'static>>, String) {
        let wide = width >= TWO_COLUMNS;
        let list_w: u16 = if wide { METRIC_LIST } else { width };
        // The list: a heading per group, an entry per row.
        let mut list: Vec<Drawn> = Vec::new();
        let mut row = 0usize;
        let mut sel_line = 0usize;
        for (bi, b) in blocks.iter().enumerate() {
            if bi > 0 && self.roomy {
                list.push((Line::from(""), None));
            }
            list.push((self.heading(b, list_w), Some(row)));
            row += 1;
            for item in &b.items {
                if row == sel {
                    sel_line = list.len();
                }
                for l in self.item_lines(item, list_w, row == sel) {
                    list.push((l, Some(row)));
                }
                row += 1;
            }
        }
        let explain_w = if wide {
            width.saturating_sub(METRIC_LIST + GAP)
        } else {
            width.saturating_sub(2)
        };
        let all = self.explanation(m, explain_w);
        // Narrow: the selected row stays on screen above its explanation.
        let room = if wide { h } else { h.saturating_sub(1) }.max(1);
        let detail = (m.detail as usize).min(all.len().saturating_sub(room));
        let shown_e: Vec<Line<'static>> = all.iter().skip(detail).take(room).cloned().collect();
        m.left
            .set(all.len().saturating_sub(detail + shown_e.len()) as u16);
        m.page.set(shown_e.len().max(1) as u16);
        // The list window: the selected row on screen, kept still while it is.
        let mut combined: Vec<Drawn> = list.clone();
        if !wide {
            let indent: Vec<Drawn> = shown_e
                .iter()
                .map(|l| {
                    let mut spans = vec![Span::raw("  ")];
                    spans.extend(l.spans.clone());
                    (Line::from(spans), Some(sel))
                })
                .collect();
            combined.splice(sel_line + 1..sel_line + 1, indent);
        }
        let need_end = if wide {
            sel_line + 1
        } else {
            sel_line + 1 + shown_e.len()
        };
        let total = combined.len();
        let mut top = self.top.get() as usize;
        if self.top.get() == TOP_OF_SECTION {
            top = 0;
        }
        // The heading comes along when the first row under it is selected.
        let want = if is_first_row(blocks, sel) {
            sel_line.saturating_sub(1)
        } else {
            sel_line
        };
        if top > want {
            top = want;
        }
        if need_end > top + h {
            top = need_end - h;
        }
        top = top.min(total.saturating_sub(h)).min(sel_line);
        self.top.set(top as u16);
        let end = (top + h).min(total);
        let window = &combined[top..end];
        let visible: std::collections::BTreeSet<usize> =
            window.iter().filter_map(|d| d.1).collect();
        self.cap.set(selectable_in(blocks, &visible).max(1) as u16);
        let mut shown: Vec<Line<'static>> = Vec::new();
        if wide {
            for i in 0..h.min(window.len().max(shown_e.len())) {
                let mut spans: Vec<Span<'static>> = Vec::new();
                let l = window.get(i).map(|d| d.0.clone()).unwrap_or_default();
                let lw = l.width();
                spans.extend(l.spans);
                spans.push(Span::raw(" ".repeat(
                    (METRIC_LIST + GAP) as usize - lw.min((METRIC_LIST + GAP) as usize),
                )));
                if let Some(r) = shown_e.get(i) {
                    spans.extend(r.spans.clone());
                }
                shown.push(Line::from(spans));
            }
        } else {
            shown.extend(window.iter().map(|d| d.0.clone()));
        }
        let left = m.left.get();
        let last = if left > 0 {
            let (_, down) = if self.ascii {
                ("^", "v")
            } else {
                ("▲", "▼")
            };
            format!(" {down} {left} more lines of {}: j reads on", m.id.name())
        } else {
            self.hidden(blocks, &visible, width)
        };
        (shown, last)
    }

    /// One block, or one part of a block split over two columns, into `col`.
    fn push_block(
        &self,
        col: &mut Vec<Drawn>,
        b: &HelpBlock,
        cw: u16,
        head_row: Option<usize>,
        rows: &[(usize, Vec<Line<'static>>)],
    ) {
        if b.framed {
            col.push((self.frame_top(b, cw), head_row));
            for (r, lines) in rows {
                for l in lines {
                    col.push((self.frame_side(l.clone(), cw), Some(*r)));
                }
            }
            col.push((self.frame_bottom(cw), None));
        } else {
            col.push((self.heading(b, cw), head_row));
            for (r, lines) in rows {
                for l in lines {
                    col.push((l.clone(), Some(*r)));
                }
            }
        }
    }

    /// A heading: the label on the title colour, the tag dim, then a thin
    /// dim rule to `width`.
    fn heading(&self, b: &HelpBlock, width: u16) -> Line<'static> {
        heading_line(&b.title, &b.tag, width, self.theme, self.ascii)
    }

    fn frame_top(&self, b: &HelpBlock, cw: u16) -> Line<'static> {
        let t = self.theme;
        let (corner_l, rule, corner_r) = if self.ascii {
            ("+", "-", "+")
        } else {
            ("┌", "─", "┐")
        };
        let label = format!(" {} ", b.title);
        let label = truncate(&label, (cw as usize).saturating_sub(4));
        let room = (cw as usize).saturating_sub(4 + label.chars().count());
        // The tag only where it fits whole.
        let tag = if !b.tag.is_empty() && b.tag.chars().count() < room {
            format!("{} ", b.tag)
        } else {
            String::new()
        };
        let fill = (cw as usize).saturating_sub(3 + label.chars().count() + tag.chars().count());
        Line::from(vec![
            Span::styled(format!("{corner_l}{rule}"), Style::default().fg(t.border)),
            Span::styled(
                label,
                Style::default().fg(t.title).add_modifier(Modifier::BOLD),
            ),
            Span::styled(tag, Style::default().fg(t.dim)),
            Span::styled(
                format!("{}{corner_r}", rule.repeat(fill)),
                Style::default().fg(t.border),
            ),
        ])
    }

    fn frame_side(&self, l: Line<'static>, cw: u16) -> Line<'static> {
        let t = self.theme;
        let side = if self.ascii { "|" } else { "│" };
        let pad = (cw as usize).saturating_sub(4 + l.width());
        let mut spans = vec![Span::styled(
            format!("{side} "),
            Style::default().fg(t.border),
        )];
        spans.extend(l.spans);
        spans.push(Span::raw(" ".repeat(pad)));
        spans.push(Span::styled(
            format!(" {side}"),
            Style::default().fg(t.border),
        ));
        Line::from(spans)
    }

    fn frame_bottom(&self, cw: u16) -> Line<'static> {
        let (l, rule, r) = if self.ascii {
            ("+", "-", "+")
        } else {
            ("└", "─", "┘")
        };
        Line::from(Span::styled(
            format!("{l}{}{r}", rule.repeat((cw as usize).saturating_sub(2))),
            Style::default().fg(self.theme.border),
        ))
    }

    /// The lines one row draws in `width` columns.
    fn item_lines(&self, item: &HelpItem, width: u16, selected: bool) -> Vec<Line<'static>> {
        let t = self.theme;
        match item {
            HelpItem::Key { keys, short, full } => {
                let key_w = KEY_COL.min(width.saturating_sub(10));
                let room = width.saturating_sub(key_w + 2).max(4) as usize;
                let row = KeyRow { keys, short, full };
                row_lines(
                    &row,
                    key_w,
                    room,
                    self.wide || room >= WIDE_ROOM,
                    t,
                    selected,
                )
            }
            HelpItem::Step { n, keys, text } => {
                let lead = format!(" {n:<2} ");
                let keys_w = STEP_KEYS.min(width.saturating_sub(12) as usize);
                let indent = lead.chars().count() + keys_w + 1;
                let room = (width as usize).saturating_sub(indent).max(4);
                let keys = if keys.is_empty() { "-" } else { keys };
                let key_style = if selected {
                    Style::default().fg(t.inverse).bg(t.accent)
                } else {
                    Style::default().fg(t.accent)
                }
                .add_modifier(Modifier::BOLD);
                let mut chunks = wrap_words(text, room);
                if chunks.is_empty() {
                    chunks.push(String::new());
                }
                chunks
                    .into_iter()
                    .enumerate()
                    .map(|(i, c)| {
                        if i == 0 {
                            Line::from(vec![
                                Span::styled(lead.clone(), Style::default().fg(t.title)),
                                Span::styled(format!("{keys:<keys_w$}"), key_style),
                                Span::raw(" "),
                                Span::styled(c, Style::default().fg(t.fg)),
                            ])
                        } else {
                            Line::from(vec![
                                Span::raw(" ".repeat(indent)),
                                Span::styled(c, Style::default().fg(t.fg)),
                            ])
                        }
                    })
                    .collect()
            }
            HelpItem::Odd { sign, text } => {
                let sign_w = ODD_SIGN.min((width as usize) / 3);
                let sign_style = if selected {
                    Style::default().fg(t.inverse).bg(t.title)
                } else {
                    Style::default().fg(t.title)
                };
                let mut out = Vec::new();
                // A sign wider than its column takes a line of its own, so it
                // is never cut.
                let own_line = sign.chars().count() > sign_w;
                let indent = if own_line { 3 } else { 1 + sign_w + ODD_GAP };
                let room = (width as usize).saturating_sub(indent).max(4);
                if own_line {
                    out.push(Line::from(vec![
                        Span::raw(" "),
                        Span::styled(sign.to_string(), sign_style),
                    ]));
                }
                for (i, c) in wrap_words(text, room).into_iter().enumerate() {
                    if i == 0 && !own_line {
                        out.push(Line::from(vec![
                            Span::raw(" "),
                            Span::styled(format!("{sign:<sign_w$}"), sign_style),
                            Span::raw(" ".repeat(ODD_GAP)),
                            Span::styled(c, Style::default().fg(t.fg)),
                        ]));
                    } else {
                        out.push(Line::from(vec![
                            Span::raw(" ".repeat(indent)),
                            Span::styled(c, Style::default().fg(t.fg)),
                        ]));
                    }
                }
                out
            }
            HelpItem::Metric(id) if self.part == crate::app::HelpPart::Metrics => {
                let style = if selected {
                    Style::default()
                        .fg(t.inverse)
                        .bg(t.accent)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(t.fg)
                };
                let name = format!(" {} ", id.name());
                vec![Line::from(vec![Span::raw(" "), Span::styled(name, style)])]
            }
            HelpItem::Metric(id) => {
                // One cell past the longest name, so a name never runs into its
                // line.
                let names = crate::help_metrics::MetricId::ALL.iter().map(|m| m.name());
                let key_w = (name_col(names) + 1).min(width.saturating_sub(10));
                let room = width.saturating_sub(key_w + 2).max(4) as usize;
                let row = KeyRow {
                    keys: id.name(),
                    short: id.brief(),
                    full: id.brief(),
                };
                row_lines(&row, key_w, room, true, t, selected)
            }
            HelpItem::Goto { page, here } => {
                let names = crate::help_pages::network_pages()
                    .into_iter()
                    .map(goto_name);
                let name_w = names.map(|n| n.chars().count()).max().unwrap_or(0);
                let name_w = name_w.min((width as usize).saturating_sub(12));
                let room = (width as usize).saturating_sub(name_w + 3).max(4);
                let name_style = if selected {
                    Style::default()
                        .fg(t.inverse)
                        .bg(t.accent)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(t.accent).add_modifier(Modifier::BOLD)
                };
                let text_style = Style::default().fg(if *here { t.title } else { t.fg });
                let mut chunks = wrap_words(&goto_text(*page, *here), room);
                if chunks.is_empty() {
                    chunks.push(String::new());
                }
                chunks
                    .into_iter()
                    .enumerate()
                    .map(|(i, c)| {
                        let lead = if i == 0 {
                            Span::styled(format!(" {:<name_w$} ", goto_name(*page)), name_style)
                        } else {
                            Span::raw(" ".repeat(name_w + 2))
                        };
                        Line::from(vec![lead, Span::raw(" "), Span::styled(c, text_style)])
                    })
                    .collect()
            }
            HelpItem::Text { text, dim } => {
                let style = Style::default().fg(if *dim { t.dim } else { t.fg });
                let mut chunks = wrap_words(text, width.saturating_sub(1).max(1) as usize);
                if chunks.is_empty() {
                    chunks.push(String::new());
                }
                chunks
                    .into_iter()
                    .map(|c| Line::from(Span::styled(format!(" {c}"), style)))
                    .collect()
            }
        }
    }

    /// The last line: how many rows are out of view, and the headings below.
    fn hidden(
        &self,
        blocks: &[HelpBlock],
        visible: &std::collections::BTreeSet<usize>,
        width: u16,
    ) -> String {
        let (up, down) = if self.ascii {
            ("^", "v")
        } else {
            ("▲", "▼")
        };
        let first = visible.iter().next().copied().unwrap_or(0);
        let last = visible.iter().next_back().copied().unwrap_or(0);
        let mut above = 0usize;
        let mut below = 0usize;
        let mut names: Vec<&str> = Vec::new();
        let mut row = 0usize;
        for b in blocks {
            let head = row;
            row += 1;
            for _ in &b.items {
                if row < first {
                    above += 1;
                } else if row > last {
                    below += 1;
                    if !names.contains(&b.title.as_str()) && !visible.contains(&head) {
                        names.push(&b.title);
                    }
                }
                row += 1;
            }
        }
        let mut parts = Vec::new();
        if above > 0 {
            parts.push(format!(
                "{up} {above} {} above",
                if above == 1 { "row" } else { "rows" }
            ));
        }
        if below > 0 {
            let more = format!(
                "{down} {below} more {}",
                if below == 1 { "row" } else { "rows" }
            );
            parts.push(more);
        }
        if parts.is_empty() {
            return String::new();
        }
        // The headings below, as many as fit whole; the rest are counted.
        let mut line = format!(" {}", parts.join(" · "));
        for (i, name) in names.iter().enumerate() {
            let left = names.len() - i - 1;
            let sep = if i == 0 { ": " } else { ", " };
            let tail = if left > 0 {
                format!(", +{left}")
            } else {
                String::new()
            };
            if line.chars().count() + sep.len() + name.chars().count() + tail.chars().count()
                > width as usize
            {
                line.push_str(&format!("{}+{}", sep, names.len() - i));
                break;
            }
            line.push_str(sep);
            line.push_str(name);
        }
        line
    }
}

/// The selection, moved onto the nearest selectable row at or after `sel`,
/// else before it.
fn clamp_sel(selectable: &[bool], sel: usize) -> usize {
    let sel = sel.min(selectable.len().saturating_sub(1));
    (sel..selectable.len())
        .find(|i| selectable[*i])
        .or_else(|| (0..sel).rev().find(|i| selectable[*i]))
        .unwrap_or(0)
}

/// The rows of a section that are headings.
fn heading_rows(blocks: &[HelpBlock]) -> std::collections::BTreeSet<usize> {
    let mut out = std::collections::BTreeSet::new();
    let mut row = 0usize;
    for b in blocks {
        out.insert(row);
        row += 1 + b.items.len();
    }
    out
}

/// Whether row `sel` is the first row under its heading.
fn is_first_row(blocks: &[HelpBlock], sel: usize) -> bool {
    let mut row = 0usize;
    for b in blocks {
        if sel == row + 1 {
            return true;
        }
        row += 1 + b.items.len();
    }
    false
}

/// How many of the `visible` rows the selection can rest on.
fn selectable_in(blocks: &[HelpBlock], visible: &std::collections::BTreeSet<usize>) -> usize {
    help_selectable(blocks)
        .iter()
        .enumerate()
        .filter(|(i, s)| **s && visible.contains(i))
        .count()
}

/// Columns a framed block takes from its rows.
fn frame_pad(b: &HelpBlock) -> u16 {
    if b.framed {
        4
    } else {
        0
    }
}

/// The blank line a block takes above it inside a column.
fn gap_lines(roomy: bool) -> usize {
    usize::from(roomy)
}

/// A section heading: the label alone on the title colour with a space each
/// side, the tag in the dim colour, then a thin dim rule to `width` (`-` in
/// ASCII).
fn heading_line(title: &str, tag: &str, width: u16, theme: &Theme, ascii: bool) -> Line<'static> {
    let label = format!(" {} ", truncate(title, (width as usize).saturating_sub(2)));
    let mut spans = vec![Span::styled(
        label.clone(),
        Style::default()
            .fg(theme.inverse)
            .bg(theme.title)
            .add_modifier(Modifier::BOLD),
    )];
    let mut used = label.chars().count();
    if !tag.is_empty() && used + tag.chars().count() + 2 <= width as usize {
        let t = format!(" {tag}");
        used += t.chars().count();
        spans.push(Span::styled(t, Style::default().fg(theme.dim)));
    }
    if used + 2 <= width as usize {
        let rule = if ascii { "-" } else { "─" };
        let fill = (width as usize) - used - 1;
        spans.push(Span::styled(
            format!(" {}", rule.repeat(fill)),
            Style::default().fg(theme.dim),
        ));
    }
    Line::from(spans)
}

/// The column that holds the longest of `names` whole.
fn name_col<'a>(names: impl Iterator<Item = &'a str>) -> u16 {
    names.map(|n| n.chars().count()).max().unwrap_or(0) as u16
}

/// The lines one key row draws. The description is wrapped, never cut, so a long
/// one continues on the next line indented under the description column; the keys
/// cell is still cut to `key_w`, because a key group that ran into its description
/// would read as one word. The selected row's keys cell is filled.
fn row_lines(
    row: &KeyRow,
    key_w: u16,
    room: usize,
    use_full: bool,
    theme: &Theme,
    selected: bool,
) -> Vec<Line<'static>> {
    let text = if use_full { row.full } else { row.short };
    let mut chunks = wrap_words(text, room);
    if chunks.is_empty() {
        chunks.push(String::new());
    }
    let keys = truncate(row.keys, key_w as usize);
    let pad = " ".repeat(key_w as usize + 2);
    let key_style = if selected {
        Style::default()
            .fg(theme.inverse)
            .bg(theme.accent)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default()
            .fg(theme.accent)
            .add_modifier(Modifier::BOLD)
    };
    chunks
        .into_iter()
        .enumerate()
        .map(|(i, chunk)| {
            let lead = if i == 0 {
                Span::styled(
                    format!(" {keys:<width$} ", width = key_w as usize),
                    key_style,
                )
            } else {
                Span::styled(pad.clone(), Style::default().fg(theme.fg))
            };
            Line::from(vec![
                lead,
                Span::styled(chunk, Style::default().fg(theme.fg)),
            ])
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The room a 120 column panel gives a description, and the rooms an 80
    /// column one and the narrowest panel give.
    const WIDE: usize = WIDE_ROOM;
    const NARROW: usize = 18;

    #[test]
    fn a_help_row_wraps_instead_of_being_cut() {
        // A description is read to its end: at the widest panel every row's text
        // comes back whole when the chunks are put back together, and no chunk on
        // any width is wider than the room it was wrapped to.
        for row in key_rows() {
            for text in [row.short, row.full] {
                let chunks = wrap_words(text, WIDE);
                assert!(!chunks.is_empty(), "{:?} wrapped to nothing", row.keys);
                assert_eq!(chunks.join(" "), text, "{:?} lost text at {WIDE}", row.keys);
            }
            for room in [NARROW, 38, WIDE] {
                let chunks = wrap_words(row.full, room);
                assert!(!chunks.is_empty(), "{:?} wrapped to nothing", row.keys);
                for chunk in &chunks {
                    assert!(
                        chunk.chars().count() <= room,
                        "{:?} drew {} columns in a {room} column room",
                        row.keys,
                        chunk.chars().count()
                    );
                }
            }
        }
    }

    /// A sign that shares a line with its meaning leaves two spaces at least
    /// before it, on every page at 80 and 120 columns, so the sign never reads
    /// as the first word of the sentence.
    #[test]
    fn odd_signs_keep_two_spaces() {
        use crate::help_pages::{page_help, PageId};
        let theme = Theme::get("terminal");
        let top = Cell::new(0);
        let cap = Cell::new(1);
        for width in [80u16, 120] {
            let screen = Screen {
                part: crate::app::HelpPart::Page,
                metric: None,
                theme: &theme,
                ascii: false,
                roomy: true,
                note: String::new(),
                page: None,
                offers_page: false,
                wide: width >= TWO_COLUMNS,
                sel: 0,
                top: &top,
                cap: &cap,
            };
            let room = if width >= TWO_COLUMNS {
                (width - GAP) / 2
            } else {
                width
            };
            for id in PageId::all() {
                for (sign, text) in page_help(id).odd {
                    let item = HelpItem::Odd { sign, text };
                    let first: String = screen.item_lines(&item, room, false)[0]
                        .spans
                        .iter()
                        .map(|s| s.content.as_ref())
                        .collect();
                    let Some(rest) = first.trim_start().strip_prefix(sign) else {
                        panic!("{id:?} {width}: the sign leads: {first:?}");
                    };
                    if rest.trim().is_empty() {
                        continue; // the sign took a line of its own
                    }
                    assert!(rest.starts_with("  "), "{id:?} {width}: {first:?}");
                }
            }
        }
    }

    /// The step texts read as the round 2 review asked.
    #[test]
    fn the_step_texts_read_as_reviewed() {
        use crate::help_pages::{page_help, PageId};
        use crate::network::view::NetworkPage as P;
        let has = |p: P, text: &str| {
            page_help(PageId::Net(p))
                .steps
                .iter()
                .any(|s| s.text == text)
        };
        assert!(has(
            P::Diagnostics,
            "where both do not fit, swap the activity and the attempts list"
        ));
        assert!(has(P::Latency, "open DNS and time it beside these replies"));
    }

    #[test]
    fn a_wrapped_row_continues_under_the_description_column() {
        // A description that runs past one line is drawn on, under the
        // description column, and the whole text is still there, with no ellipsis.
        let theme = Theme::get("terminal");
        let key_w = 12u16;
        let row = key_rows()
            .into_iter()
            .find(|r| r.full.len() > WIDE)
            .expect("a row longer than one description line");
        let lines = row_lines(&row, key_w, WIDE, true, &theme, false);
        assert!(lines.len() > 1, "the row must wrap, not cut");
        let mut drawn = Vec::new();
        for (i, line) in lines.iter().enumerate() {
            let lead = line.spans[0].content.to_string();
            if i == 0 {
                assert_eq!(lead.chars().count(), key_w as usize + 2, "keys cell");
            } else {
                assert_eq!(lead, " ".repeat(key_w as usize + 2), "continuation indent");
            }
            drawn.push(line.spans[1].content.to_string());
        }
        assert_eq!(drawn.join(" "), row.full);
        assert!(!drawn.join(" ").contains('…'), "a description is never cut");
    }

    /// The fill sits behind the label alone, the tab number is dim, and a thin
    /// dim rule runs to the end of the line, `-` in ASCII; a key row that is not
    /// selected has no fill at all. On every palette.
    #[test]
    fn a_heading_fills_its_label_only() {
        let width = 80u16;
        for name in crate::theme::names() {
            let theme = Theme::get(name);
            for ascii in [false, true] {
                let head = heading_line("BANDS", "2", width, &theme, ascii);
                let label = &head.spans[0];
                assert_eq!(label.content, " BANDS ", "{name}");
                assert_eq!(label.style.bg, Some(theme.title), "{name}: the label fill");
                assert_eq!(label.style.fg, Some(theme.inverse), "{name}: the label ink");
                assert_eq!(head.spans[1].content, " 2", "{name}: the tab number");
                assert_eq!(head.spans[1].style.fg, Some(theme.dim), "{name}");
                let rule = &head.spans[2];
                assert_eq!(rule.style.fg, Some(theme.dim), "{name}: the rule is dim");
                let mark = if ascii { '-' } else { '─' };
                assert!(
                    rule.content.trim_start().chars().all(|c| c == mark),
                    "{name}: {:?}",
                    rule.content
                );
                for span in &head.spans[1..] {
                    assert_eq!(span.style.bg, None, "{name}: only the label is filled");
                }
                assert_eq!(head.width(), width as usize, "the rule runs to the end");
            }
            for row in key_rows() {
                for line in row_lines(&row, 12, WIDE, true, &theme, false) {
                    for span in &line.spans {
                        assert_eq!(span.style.bg, None, "a key row is not filled");
                    }
                }
            }
        }
    }

    /// The All keys blocks carry the rows of the released list, in its order,
    /// so a reader of `rows()` sees what the screen draws.
    #[test]
    fn the_drawn_blocks_carry_the_rows() {
        for replay in [false, true] {
            let mut flat: Vec<String> = Vec::new();
            for b in blocks_for(replay) {
                flat.push(format!("head {}", b.title));
                for item in &b.items {
                    match item {
                        HelpItem::Key { keys, full, .. } => flat.push(format!("{keys} {full}")),
                        _ => panic!("All keys draws keys only"),
                    }
                }
            }
            let want: Vec<String> = rows_for(replay)
                .into_iter()
                .map(|r| match r {
                    HelpRow::Heading(h) => {
                        format!("head {}", crate::keys::section_parts(h).0)
                    }
                    HelpRow::Key(k) => format!("{} {}", k.keys, k.full),
                })
                .collect();
            assert_eq!(flat, want, "replay {replay}");
        }
    }
}
