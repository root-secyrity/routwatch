//! Frame composition: header, tab bar, body, status line, help screen.

pub(crate) mod adapt;
pub mod chart;
pub mod choice_view;
pub mod dash;
#[cfg(test)]
mod dash_tests;
pub mod device_view;
pub mod dialog;
pub mod dns_view;
pub mod form_view;
pub mod help;
pub mod hosts_view;
pub mod inbox_view;
pub mod kitty;
pub mod list_view;
pub mod menu_view;
pub mod network;
pub mod plot;
pub mod tabs;
pub mod tiles;
pub mod topology;
pub mod usage_view;
pub mod widgets;

use crate::app::{App, Tab};
use crate::theme::Theme;
use ratatui::backend::TestBackend;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph, Wrap};
use ratatui::{Frame, Terminal};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// The smallest frame that still says something: below this `too_small` speaks.
pub fn min_size() -> (u16, u16) {
    (24, 6)
}

/// A row the body needs more than the tab bar does. At nine rows the tabs cost
/// the difference between one usable panel and none.
pub fn shows_tabbar(area: Rect) -> bool {
    area.height >= 12
}

fn too_small(f: &mut Frame, area: Rect, app: &App) {
    let t = &app.theme;
    let (mw, mh) = min_size();
    let number = |value: u16, need: u16| {
        Span::styled(
            value.to_string(),
            Style::default().fg(if value < need { t.danger } else { t.fg }),
        )
    };
    // A 20-column window cannot hold "Needed: Width = 24  Height = 6"; say the
    // same thing in the room that exists instead of truncating it.
    let roomy = area.width >= 32 && area.height >= 5;
    let mut lines = vec![Line::from(Span::styled(
        if roomy {
            "routwatch: terminal too small"
        } else {
            "too small"
        },
        Style::default().fg(t.fg).add_modifier(Modifier::BOLD),
    ))];
    if roomy {
        lines.push(Line::from(vec![
            Span::styled("Width = ", Style::default().fg(t.dim)),
            number(area.width, mw),
            Span::styled("   Height = ", Style::default().fg(t.dim)),
            number(area.height, mh),
        ]));
        lines.push(Line::from(format!("Needed: Width = {mw}  Height = {mh}")));
        lines.push(Line::from(Span::styled(
            "80x24 is comfortable; 120x40 is roomy",
            Style::default().fg(t.dim),
        )));
    } else {
        lines.push(Line::from(vec![
            Span::raw("W="),
            number(area.width, mw),
            Span::raw(" H="),
            number(area.height, mh),
        ]));
        lines.push(Line::from(format!("Needed: {mw}x{mh}")));
    }
    let top = area.y + area.height.saturating_sub(lines.len() as u16) / 2;
    for (offset, line) in lines.into_iter().enumerate() {
        let y = top + offset as u16;
        if y >= area.bottom() {
            break;
        }
        f.render_widget(
            Paragraph::new(line).alignment(ratatui::layout::Alignment::Center),
            Rect {
                y,
                height: 1,
                ..area
            },
        );
    }
}

/// The header, the tab bar when there is room for it, the body and the
/// status row of a frame of `area`.
fn screen_areas(area: Rect) -> (Rect, Option<Rect>, Rect, Rect) {
    if shows_tabbar(area) {
        let [h, tb, b, s] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(3),
            Constraint::Length(1),
        ])
        .areas(area);
        (h, Some(tb), b, s)
    } else {
        let [h, b, s] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Min(4),
            Constraint::Length(1),
        ])
        .areas(area);
        (h, None, b, s)
    }
}

/// The body of a frame of `area`: what the help and the dialogs cover.
pub fn body_rect(area: Rect) -> Rect {
    screen_areas(area).2
}

pub fn draw(f: &mut Frame, app: &App) {
    let area = f.area();
    let (mw, mh) = min_size();
    if area.width < mw || area.height < mh {
        too_small(f, area, app);
        return;
    }
    let (header, tabbar, body, status) = screen_areas(area);
    app.panel_counts.reset();

    draw_header(f, header, app);
    if let Some(tabbar) = tabbar {
        draw_tabbar(f, tabbar, app);
    }
    tabs::body(f, body, app);
    if app.input.as_ref().is_some_and(|i| !in_place(i.kind)) {
        draw_input(f, status, app);
    } else {
        draw_status(f, status, app);
    }

    // The help takes the body only: the header, the tabs and the status row
    // stay as they are, so the session and the keys that answer stay in view.
    if app.help {
        help::draw_screen(f, body, app, area.height);
    }
    if app.events_open {
        draw_events(f, area, app);
        if app.detail_open {
            draw_entry_detail(f, area, app);
        }
    }
    if app.radio_details && app.on_radio_tab() {
        tabs::draw_radio_details(f, area, app);
    }
    if app.menu.is_some() {
        menu_view::draw_menu(f, body, app);
    }
    if app.list.is_some() {
        list_view::draw_list(f, body, app);
    }
    if app.form.is_some() {
        form_view::draw_form(f, body, app);
    }
    if app.choice.is_some() {
        choice_view::draw_choice(f, body, app);
    }

    if !matches!(app.write, crate::write::WriteState::Idle) {
        draw_write_modal(f, area, app);
    }
    if let Some(plan) = &app.sms.confirm {
        draw_sms_modal(f, area, app, plan);
    }
    if let Some(i) = app.preset_delete {
        draw_preset_delete_modal(f, area, app, i);
    }
    // Before settings, so an open settings overlay still wins.
    if app.reset_confirm {
        draw_reset_modal(f, area, app);
    }
    // The theme's choice window stands in for the settings while it is open.
    if app.settings_open && app.choice.is_none() {
        draw_settings(f, body, app);
    }
    if app.speed_confirm {
        draw_speed_modal(f, area, app);
    }

    // `sky` and `paper` own a panel fill. Applied last so it also covers the
    // modal's `Clear` cells, which otherwise fall back to the terminal default
    // and leave dark text on a dark terminal.
    if app.theme.paints_bg() {
        let bg = app.theme.bg;
        let buf = f.buffer_mut();
        for y in area.top()..area.bottom() {
            for x in area.left()..area.right() {
                let cell = &mut buf[(x, y)];
                if cell.bg == ratatui::style::Color::Reset {
                    cell.bg = bg;
                }
            }
        }
    }
}

/// The Save line of the settings, after the settings a key changes.
pub const SETTINGS_SAVE: usize = 5;

/// In-app settings: appearance and polling only - this window never touches
/// the router. Each row says what its own key does; `w` or Save persists the
/// values into config.toml at mode 0600.
fn draw_settings(f: &mut Frame, body: Rect, app: &App) {
    let t = &app.theme;
    let report = if app.report_identity {
        "full"
    } else {
        "redacted"
    };
    let theme = format!(
        "{} ({}/{})",
        app.theme.id,
        routwatch_index_of(&app.theme.id),
        crate::theme::names().len()
    );
    // The selectable index of each row; Graph is read from the file only.
    let rows = [
        (Some(0), "Theme", theme, "t cycles · system/ansi = terminal"),
        (Some(1), "View", app.view.name().to_string(), "v cycles"),
        (
            None,
            "Graph",
            app.graph.name().to_string(),
            "config file only",
        ),
        (
            Some(2),
            "Refresh",
            format!("{} ms", app.refresh_ms),
            "[ / ] adjust",
        ),
        (
            Some(3),
            "Budget",
            format!("{:.0} GiB", app.budget_gb),
            "- / + adjust",
        ),
        (
            Some(4),
            "Report",
            report.to_string(),
            "i identity · e writes it",
        ),
    ];
    let rect = dialog::window_rect(body, false, (rows.len() + 6 + 4) as u16);
    let width = dialog::text_width(rect);
    let row = |on: bool, text: String| {
        let style = if on {
            dialog::selected_style(t)
        } else {
            Style::default().fg(t.fg)
        };
        Line::from(Span::styled(
            format!("{}{text}", dialog::marker(app, on)),
            style,
        ))
    };
    let mut lines: Vec<Line> = rows
        .into_iter()
        .map(|(at, label, value, hint)| {
            let on = at == Some(app.settings_sel);
            // The key's hint stays only where it fits whole.
            let text = format!("{label:<9}{value:<20}{hint}");
            let fits = widgets::width_of(&text) < width;
            row(
                on,
                if fits {
                    text
                } else {
                    format!("{label:<9}{value}")
                },
            )
        })
        .collect();
    lines.push(Line::from(""));
    let note = "a change applies now, to this session; Save writes it to the config file";
    let mut two = crate::ui::tabs::wrap_to_cells(note, width, 2);
    two.resize(2, String::new());
    lines.extend(
        two.into_iter()
            .map(|l| Line::from(Span::styled(l, Style::default().fg(t.dim)))),
    );
    lines.push(Line::from(""));
    lines.push(row(app.settings_sel == SETTINGS_SAVE, "[ Save ]".into()));
    let room = dialog::room(rect).max(1);
    let at = lines
        .iter()
        .position(|l| {
            l.spans
                .first()
                .is_some_and(|s| s.content.starts_with(dialog::marker(app, true)))
        })
        .unwrap_or(0);
    let top = (at + 1).saturating_sub(room);
    let hidden = lines.len().saturating_sub(top + room);
    let (keys, _) = crate::keys::status_hints(app);
    let d = dialog::Dialog {
        title: dialog::fit_parts(
            &["Settings", "no router setting is changed here"],
            dialog::title_room(rect),
        ),
        lines: lines.into_iter().skip(top).collect(),
        hidden,
        keys,
    };
    dialog::draw_dialog(f, body, rect, app, &d);
}

/// `x` on Bands asks before a merge preset leaves the config file. The preset
/// is named, because the cursor that chose it may be off screen.
fn draw_preset_delete_modal(f: &mut Frame, area: Rect, app: &App, i: usize) {
    let t = &app.theme;
    let Some(preset) = app.band_presets.get(i) else {
        return;
    };
    let w = area.width.min(54);
    let h = 7.min(area.height);
    let rect = Rect {
        x: area.x + (area.width - w) / 2,
        y: area.y + (area.height - h) / 2,
        width: w,
        height: h,
    };
    f.render_widget(Clear, rect);
    let lines = vec![
        Line::from(Span::styled(
            format!("delete the merge preset {}?", preset.name),
            Style::default().fg(t.fg).add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
        Line::from(Span::styled(
            "it leaves the config file; the router is not touched",
            Style::default().fg(t.dim),
        )),
        Line::from(""),
        Line::from(Span::styled(
            "y delete   ·   n / Esc keep",
            Style::default().fg(t.dim),
        )),
    ];
    f.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: true })
            .block(tabs::panel("PRESET".into(), t)),
        rect,
    );
}

/// Local, not a router write: no preflight rows, no read-back. One sentence and
/// two answers.
fn draw_reset_modal(f: &mut Frame, area: Rect, app: &App) {
    let t = &app.theme;
    let w = area.width.min(54);
    let h = 7.min(area.height);
    let rect = Rect {
        x: area.x + (area.width - w) / 2,
        y: area.y + (area.height - h) / 2,
        width: w,
        height: h,
    };
    f.render_widget(Clear, rect);
    let used = app
        .snap
        .as_ref()
        .map(|s| crate::usage::used(&s.traffic, s.quota.as_ref(), &app.usage))
        .unwrap_or(0);
    let lines = vec![
        Line::from(Span::styled(
            "reset the traffic budget?",
            Style::default().fg(t.fg).add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
        Line::from(Span::styled(
            format!(
                "{} counted of {:.0} GiB",
                widgets::bytes(used),
                app.budget_gb
            ),
            Style::default().fg(t.dim),
        )),
        Line::from(""),
        Line::from(Span::styled(
            "the month counters are not touched",
            Style::default().fg(t.dim),
        )),
        Line::from(Span::styled(
            "y reset   ·   n / Esc cancel",
            Style::default().fg(t.dim),
        )),
    ];
    f.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: true })
            .block(tabs::panel("BUDGET".into(), t)),
        rect,
    );
}

/// The speed test spends data, so it asks first and names what it will spend.
/// The numbers come from the same clamped config the run reads.
fn draw_speed_modal(f: &mut Frame, area: Rect, app: &App) {
    let t = &app.theme;
    let w = area.width.min(58);
    let h = 7.min(area.height);
    let rect = Rect {
        x: area.x + (area.width - w) / 2,
        y: area.y + (area.height - h) / 2,
        width: w,
        height: h,
    };
    f.render_widget(Clear, rect);
    let cfg = app.speed_cfg.clone().sanitised();
    let spend = if cfg.download_only {
        format!("up to {} MB down, no upload", cfg.max_mb)
    } else {
        format!("up to {} MB down + {} MB up", cfg.max_mb, cfg.upload_mb)
    };
    let lines = vec![
        Line::from(Span::styled(
            "run a speed test?",
            Style::default().fg(t.fg).add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
        Line::from(Span::styled(
            "through this host, not the router",
            Style::default().fg(t.dim),
        )),
        Line::from(Span::styled(spend, Style::default().fg(t.dim))),
        Line::from(Span::styled(
            "counts in the router's month total",
            Style::default().fg(t.dim),
        )),
        Line::from(Span::styled(
            "Enter run   ·   Esc cancel",
            Style::default().fg(t.dim),
        )),
    ];
    f.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: true })
            .block(tabs::panel("SPEED TEST".into(), t)),
        rect,
    );
}

/// The write confirmation / result modal. One intent at a time, always modal:
/// nothing else in the UI can be triggered while it is open.
fn draw_write_modal(f: &mut Frame, area: Rect, app: &App) {
    use crate::write::WriteState;
    // The order in which a review's lines give way to a short frame; a KEEP
    // line never does.
    const KEEP: u8 = 0;
    const CLIENTS: u8 = 1;
    const SIGNAL: u8 = 2;
    const BLANK: u8 = 3;
    const CONTEXT: u8 = 4;
    let t = &app.theme;
    let (title, body, colour) = match &app.write {
        WriteState::Idle => return,
        WriteState::Confirming(intent) => {
            use crate::write::WriteIntent;
            let p = app.preflight().unwrap_or(crate::preflight::Preflight {
                rows: Vec::new(),
                warning: None,
            });
            let staged = app.undo_staged.as_ref();
            let title = match intent {
                WriteIntent::ApplyBands { .. } if staged.is_some() => " restore bands? ",
                WriteIntent::ApplyBands { .. } => " apply bands? ",
                WriteIntent::SetDns { .. } => " set dns? ",
                WriteIntent::ResetDns => " reset dns? ",
                WriteIntent::RenewIp => " renew wan ip? ",
                WriteIntent::SetWifi { .. } => " switch wifi radio? ",
            };
            // The band rows name the mode, the option and the bands, so a
            // first line would only repeat them.
            let mut body = if matches!(intent, WriteIntent::ApplyBands { .. }) {
                Vec::new()
            } else {
                vec![(intent.label(), KEEP), (String::new(), BLANK)]
            };
            for (key, value) in &p.rows {
                let rank = match key.as_str() {
                    "clients" => CLIENTS,
                    "signal now" => SIGNAL,
                    "bands now" => CONTEXT,
                    _ => KEEP,
                };
                body.push((format!("  {key:<12} {value}"), rank));
            }
            // A revert names both masks and the difference, so the review shows
            // what `y` would send rather than only the bands it adds up to.
            if let (Some(payload), WriteIntent::ApplyBands { bands: back, .. }) = (staged, intent) {
                let now_mask = app
                    .snap
                    .as_ref()
                    .and_then(|s| s.net_mode.lte_band.clone())
                    .map(|m| format!("0x{m}"))
                    .unwrap_or_else(|| "not reported".into());
                body.push((format!("  {:<12} {now_mask}", "mask now"), CONTEXT));
                body.push((
                    format!("  {:<12} 0x{}", "mask back", payload.lte_band),
                    KEEP,
                ));
                let now = crate::preflight::current_bands(app.snap.as_ref());
                let added: Vec<u8> = back.iter().copied().filter(|b| !now.contains(b)).collect();
                let dropped: Vec<u8> = now.iter().copied().filter(|b| !back.contains(b)).collect();
                let mut change: Vec<String> = crate::preflight::bands_ranges(&added)
                    .into_iter()
                    .map(|b| format!("+{b}"))
                    .collect();
                change.extend(
                    crate::preflight::bands_ranges(&dropped)
                        .into_iter()
                        .map(|b| format!("-{b}")),
                );
                let change = if change.is_empty() {
                    "none: the device already carries this mask".to_string()
                } else {
                    change.join(" ")
                };
                body.push((format!("  {:<12} {change}", "change"), KEEP));
            }
            if let Some(warning) = &p.warning {
                body.push((String::new(), BLANK));
                body.push((warning.clone(), KEEP));
            }
            body.push((String::new(), BLANK));
            body.push(("y confirm   ·   n / Esc cancel".into(), KEEP));
            (title, body, t.warn)
        }
        WriteState::Pending { .. } | WriteState::Verifying { .. } => (
            " working ",
            vec![
                (app.write.label(), KEEP),
                (String::new(), KEEP),
                ("waiting for the router…".into(), KEEP),
            ],
            t.accent,
        ),
        WriteState::Success { note, .. } => (
            " applied ",
            vec![
                (note.clone(), KEEP),
                (String::new(), KEEP),
                ("Enter / Esc to dismiss".into(), KEEP),
            ],
            t.ok,
        ),
        WriteState::Failed { err, .. } => (
            " failed ",
            vec![
                (err.clone(), KEEP),
                (String::new(), KEEP),
                ("Enter / Esc to dismiss".into(), KEEP),
            ],
            t.danger,
        ),
    };
    let w = 68.min(area.width);
    let inner_w = w.saturating_sub(2);
    // The paragraph decides the height: `line_count` on the same width it will be
    // drawn at, since one long reason is one body line and several drawn lines.
    let para = |body: &[(String, u8)]| {
        let lines: Vec<Line> = body
            .iter()
            .map(|(l, _)| Line::from(Span::styled(l.clone(), Style::default().fg(t.fg))))
            .collect();
        Paragraph::new(lines).wrap(Wrap { trim: false }).block(
            Block::bordered()
                .title(Span::styled(
                    title,
                    Style::default().fg(colour).add_modifier(Modifier::BOLD),
                ))
                .border_style(Style::default().fg(colour)),
        )
    };
    // A short frame gives up the clients row, then the signal, then the blank
    // lines, then what the device carries now; what is sent, the warning and
    // the line that answers stay.
    let mut body = body;
    for rank in [CLIENTS, SIGNAL, BLANK, CONTEXT] {
        if para(&body).line_count(inner_w) <= usize::from(area.height) {
            break;
        }
        body.retain(|(_, r)| *r != rank);
    }
    let para = para(&body);
    let h = (para.line_count(inner_w) as u16).min(area.height);
    let rect = Rect {
        x: area.x + (area.width.saturating_sub(w)) / 2,
        y: area.y + (area.height.saturating_sub(h)) / 2,
        width: w,
        height: h,
    };
    f.render_widget(Clear, rect);
    f.render_widget(para, rect);
}

/// The SMS confirmation, in the same shape as the band write modal: the plan,
/// what it does to the router, and the two keys that answer it.
fn draw_sms_modal(f: &mut Frame, area: Rect, app: &App, plan: &crate::app::SmsPlan) {
    use crate::write::SmsOp;
    let t = &app.theme;
    let deleting = plan.op == SmsOp::Delete;
    let title = if deleting {
        " delete messages? "
    } else {
        " mark read? "
    };
    let mut body = vec![plan.label(), String::new()];
    for index in plan.indices.iter().take(8) {
        body.push(format!("  index {index}"));
    }
    if plan.indices.len() > 8 {
        body.push(format!("  … and {} more", plan.indices.len() - 8));
    }
    body.push(String::new());
    if deleting {
        body.push("a deleted message cannot be recovered".into());
        body.push("every delete is verified by re-reading the inbox".into());
    } else {
        body.push("the flag is set on the router, then read back".into());
    }
    body.push(String::new());
    body.push("y confirm   ·   n / Esc cancel".into());

    let w = 68.min(area.width);
    let inner_w = w.saturating_sub(2);
    let lines: Vec<Line> = body
        .into_iter()
        .map(|l| Line::from(Span::styled(l, Style::default().fg(t.fg))))
        .collect();
    let para = Paragraph::new(lines).wrap(Wrap { trim: false }).block(
        Block::bordered()
            .title(Span::styled(
                title,
                Style::default().fg(t.warn).add_modifier(Modifier::BOLD),
            ))
            .border_style(Style::default().fg(t.warn)),
    );
    let h = (para.line_count(inner_w) as u16).min(area.height);
    let rect = Rect {
        x: area.x + (area.width.saturating_sub(w)) / 2,
        y: area.y + (area.height.saturating_sub(h)) / 2,
        width: w,
        height: h,
    };
    f.render_widget(Clear, rect);
    f.render_widget(para, rect);
}

/// `0.6s` under ten seconds, `41s` above: the header is one row, and the
/// difference between 12.3 and 12 does not earn two more columns.
fn short_age(age: std::time::Duration) -> String {
    let secs = age.as_secs_f32();
    if secs < 10.0 {
        format!("{secs:.1}s")
    } else {
        format!("{}s", age.as_secs())
    }
}

/// The version this binary was built from, as the header draws it after the
/// brand. A user reporting a defect reads it off the screen instead of being
/// asked for a flag, so it is built from the manifest and never typed.
fn header_version_text() -> String {
    format!("v{} ", env!("CARGO_PKG_VERSION"))
}

/// The room the left side needs before the version may join the brand. Under
/// it the header prints the brand alone, so a narrow terminal spends its room
/// on the PLMN and the state word instead.
const HEADER_VERSION_MIN_W: u16 = 70;

fn draw_header(f: &mut Frame, area: Rect, app: &App) {
    let t = &app.theme;
    if let Some(at) = app.net.replay {
        let operator = app.snap.as_ref().map_or("-", |s| s.plmn.name.as_str());
        f.render_widget(
            Paragraph::new(Span::styled(
                format!(
                    " routwatch {} Replay · {} · {} · offline",
                    header_version_text(),
                    operator,
                    crate::signal_history::local_iso(at / 1000)
                ),
                t.accent,
            )),
            area,
        );
        return;
    }
    let plmn = app
        .snap
        .as_ref()
        .map(|s| format!("{} · {}", s.plmn.name, s.plmn.numeric))
        .unwrap_or_else(|| "connecting…".into());
    let net = app
        .snap
        .as_ref()
        .map(|s| {
            format!(
                "{} · ENDC {}",
                s.connection.net_type,
                if s.connection.endc { "on" } else { "off" }
            )
        })
        .unwrap_or_default();

    // The state word already says "live"; repeating it here would read
    // "● live · live 0s". Only staleness needs its own word.
    let (age_text, age_style) = match app.age() {
        Some(a) => {
            let secs = a.as_secs();
            if app.stale() {
                (format!("stale {secs}s"), Style::default().fg(t.warn))
            } else {
                (format!("{secs}s"), Style::default().fg(t.ok))
            }
        }
        None => ("waiting".to_string(), Style::default().fg(t.dim)),
    };

    // The state comes first and is the last thing dropped: "restarting" tells
    // you why the numbers are frozen, "poll 2000ms" does not.
    let state = app.session.short();
    let state_style = match &app.session {
        crate::app::SessionState::Live => Style::default().fg(t.ok),
        crate::app::SessionState::Disconnected(_) => Style::default().fg(t.danger),
        crate::app::SessionState::Restarting => Style::default().fg(t.warn),
        _ => Style::default().fg(t.accent),
    };
    let mut right = vec![Span::styled(format!("● {state}"), state_style)];
    if app.paused {
        right.push(Span::styled(" · paused", Style::default().fg(t.warn)));
    }
    let mut right_width: u16 = right
        .iter()
        .map(|span| UnicodeWidthStr::width(span.content.as_ref()) as u16)
        .sum();
    // One age per tier: a single number could not say which group was late, so a
    // clients read that took 2.3 s looked like dead data behind a live state.
    let ages = crate::worker::Tier::ALL
        .iter()
        .filter_map(|tier| {
            app.age_for(*tier)
                .map(|age| format!("{} {}", crate::worker::tier_label(*tier), short_age(age)))
        })
        .collect::<Vec<_>>()
        .join(" · ");
    let age_span = if ages.is_empty() {
        format!(" · {age_text}")
    } else {
        format!(" · {ages}")
    };
    let age_w = UnicodeWidthStr::width(age_span.as_str()) as u16;
    if right_width + age_w + 34 <= area.width {
        right.push(Span::styled(age_span, age_style));
        right_width += age_w;
    }
    // The endpoint being read right now, and how far the scan got. Hidden when
    // no scan is in flight, so an idle header stays quiet.
    if let Some(phase) = app.current_phase() {
        let (done, total) = app.phase_progress();
        let tick = if done > 0 { "✓ " } else { "" };
        right.push(Span::styled(
            format!(" · {tick}{} {done}/{total}", phase.label()),
            Style::default().fg(t.accent),
        ));
    }
    let poll = format!(" · poll {}ms ", app.last_poll_ms);
    // Keep at least 34 columns for the left side: the PLMN is worth more than
    // the polling interval.
    if right_width + UnicodeWidthStr::width(poll.as_str()) as u16 + 34 <= area.width {
        right.push(Span::styled(poll.clone(), Style::default().fg(t.dim)));
        right_width += UnicodeWidthStr::width(poll.as_str()) as u16;
    }
    // The right side is drawn over the same row, so the left side has to know
    // how much room it may take - otherwise " routwatch " and "waiting" merge
    // into "routwaiting" on a narrow terminal.
    let room = area.width.saturating_sub(right_width + 1);
    let brand = 11u16;
    // The version joins the brand only where the line has room for it, and the
    // span it costs is added to `brand` before either gate reads it: the test
    // for the detail budget and the test for the brand itself must measure the
    // same width, or the header draws a name longer than it reserved and the
    // state word on the right is pushed off the row.
    let version = header_version_text();
    let head_w = if room >= HEADER_VERSION_MIN_W {
        brand + UnicodeWidthStr::width(version.as_str()) as u16
    } else {
        brand
    };
    let mut left = Vec::new();
    if room >= head_w {
        left.push(Span::styled(
            " routwatch ",
            Style::default().fg(t.accent).add_modifier(Modifier::BOLD),
        ));
        if head_w > brand {
            left.push(Span::styled(version, Style::default().fg(t.dim)));
        }
        let detail = format!("· {plmn} · {net}");
        if room > head_w + 6 {
            left.push(Span::styled(
                truncate(&detail, room.saturating_sub(head_w) as usize),
                Style::default().fg(t.fg),
            ));
        }
    }
    let left_w: u16 = left
        .iter()
        .map(|span| UnicodeWidthStr::width(span.content.as_ref()) as u16)
        .sum();
    f.render_widget(Paragraph::new(Line::from(left)), area);
    // Show the state whenever it actually fits: the old `>= 30` check hid it on
    // 24..29 columns even when the text had room.
    if (area.width as usize) > left_w as usize + right_width as usize {
        f.render_widget(
            Paragraph::new(Line::from(right)).alignment(ratatui::layout::Alignment::Right),
            area,
        );
    }
}

/// The narrowest bar that shows every short label whole: the labels plus the
/// separators between them, measured by the test beside the renderer.
const TABBAR_SHORT_MIN: u16 = 85;
/// The narrowest bar that shows every full title and the view name beside it.
const TABBAR_FULL_MIN: u16 = 116;

fn draw_tabbar(f: &mut Frame, area: Rect, app: &App) {
    let t = &app.theme;
    let mut spans: Vec<Span> = Vec::new();
    // The short bar is as wide as its own labels plus separators, measured in
    // `the_tab_bar_fits_its_two_thresholds`; below that, show where you are and
    // how to move instead of a clipped list.
    if area.width < TABBAR_SHORT_MIN {
        let index = app.tab.index() + 1;
        let label = format!(
            " {index}/{} {} · Tab next ",
            Tab::ALL.len(),
            app.tab.short()
        );
        f.render_widget(
            Paragraph::new(Line::from(Span::styled(
                label,
                Style::default()
                    .fg(active_text_colour(t))
                    .bg(t.accent)
                    .add_modifier(Modifier::BOLD),
            ))),
            area,
        );
        return;
    }
    // The full bar adds the view name, and the longest view name is `gauges`;
    // below the measured width, abbreviate instead of clipping.
    let narrow = area.width < TABBAR_FULL_MIN;
    for (i, tab) in Tab::ALL.iter().enumerate() {
        let active = *tab == app.tab;
        let name = if narrow { tab.short() } else { tab.title() };
        let label = format!(" {} {name} ", tab.key());
        let style = if active {
            Style::default()
                .fg(active_text_colour(t))
                .bg(t.accent)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(t.dim)
        };
        spans.push(Span::styled(label, style));
        if i + 1 < Tab::ALL.len() {
            spans.push(Span::styled("│", Style::default().fg(t.border)));
        }
    }
    if !narrow {
        // The view is a real axis (v cycles it); the renderer name was a second
        // half of a choice that no longer exists, so only the view is named.
        spans.push(Span::styled(
            format!("   {}", app.view.name()),
            Style::default().fg(t.dim),
        ));
    }
    f.render_widget(Paragraph::new(Line::from(spans)), area);
}

/// The width from which the status row always names `: menu`.
pub(crate) const MENU_COLUMNS: usize = 80;

fn draw_status(f: &mut Frame, area: Rect, app: &App) {
    let t = &app.theme;
    // The keys come from the table rows that answer now, so the row never
    // offers a key the window on top would drop.
    let (own, tail) = crate::keys::status_hints(app);
    // A dialog's last line names its keys, so the status row under it keeps
    // only the way out.
    let own = if matches!(
        crate::keys::top_layer(app),
        crate::keys::KeyLayer::Menu
            | crate::keys::KeyLayer::List
            | crate::keys::KeyLayer::Form
            | crate::keys::KeyLayer::Choice
    ) {
        Vec::new()
    } else {
        own
    };
    let joined = |parts: &[&str]| parts.iter().map(|p| format!(" · {p}")).collect::<String>();
    let width = area.width as usize;
    // From MENU_COLUMNS on, `: menu` stands before `q quit` on every tab: the
    // menu lists what the row has no room for. `i events` is discoverability
    // and only shows where there is room for it; below MENU_COLUMNS the tail
    // keeps only the keys that leave or explain.
    let with_menu = width >= MENU_COLUMNS;
    let short_tail = joined(
        &tail
            .iter()
            .copied()
            .filter(|p| *p != "i events" && (with_menu || *p != ": menu"))
            .collect::<Vec<_>>(),
    );
    if app.net.replay.is_some() {
        // The keys of the replay give way before its tail does.
        let lead = " Replay";
        let room = width.saturating_sub(lead.len() + short_tail.chars().count() + 3);
        let own = hint_fit(&own.join(" · "), room);
        let own = if own.is_empty() || room < 6 {
            String::new()
        } else {
            format!(" · {own}")
        };
        let line = format!("{lead}{own}{short_tail}");
        f.render_widget(
            Paragraph::new(Span::styled(truncate(&line, width), t.dim)),
            area,
        );
        return;
    }
    // Keys outrank every other fact: below 34 columns they get the whole row,
    // because a clipped "q quit" is a key the user cannot find.
    let keys = short_tail.as_str();
    if area.width < 60 {
        // Narrow terminals: one fact plus the keys, never a truncated key line.
        let room = (area.width as usize).saturating_sub(keys.chars().count() + 1);
        let mut spans = Vec::new();
        if area.width >= 34 {
            let (text, style) = match app.live_notice() {
                Some(note) => (truncate(note, room), Style::default().fg(t.accent)),
                None => (
                    truncate(app.tab.short(), room),
                    Style::default().fg(t.accent),
                ),
            };
            spans.push(Span::styled(format!(" {text}"), style));
        }
        spans.push(Span::styled(keys, Style::default().fg(t.dim)));
        f.render_widget(Paragraph::new(Line::from(spans)), area);
        return;
    }
    let router = if app.hide_router {
        "router (hidden)".to_string()
    } else {
        app.snap
            .as_ref()
            .map(|s| s.router.clone())
            .unwrap_or_default()
    };
    // The session state lives in the header; this row is keys and notes. The
    // refresh and then the router address give way before the notice is cut
    // or the section's first command leaves the row.
    let leads = [
        format!(" · {router} · refresh {}ms", app.refresh_ms),
        format!(" · {router}"),
        String::new(),
    ];
    let mut spans = Vec::new();
    for lead in &leads {
        let fits;
        (spans, fits) = bar_lead(app, width, lead, &own, &tail, &short_tail);
        if fits {
            break;
        }
    }
    f.render_widget(Paragraph::new(Line::from(spans)), area);
}

/// The row from the section's name on, after `lead` (the router facts it
/// keeps), and whether the notice and the section's first command are whole.
fn bar_lead(
    app: &App,
    width: usize,
    lead: &str,
    own: &[&str],
    tail: &[&'static str],
    short_tail: &str,
) -> (Vec<Span<'static>>, bool) {
    let t = &app.theme;
    let joined = |parts: &[&str]| parts.iter().map(|p| format!(" · {p}")).collect::<String>();
    let with_menu = width >= MENU_COLUMNS;
    let mut spans = vec![
        Span::styled(
            format!(" {}", app.tab.short()),
            Style::default().fg(t.accent),
        ),
        Span::styled(lead.to_string(), Style::default().fg(t.dim)),
    ];
    // Bands: the mask and the write's own progress belong on this row. The
    // panel spells the same keys above, but this row survives when the panel is
    // too short to draw one, and the mask is what `a` is about. The open help
    // needs the room for its way out, and the mask is not what it is about.
    if app.tab == crate::app::Tab::Bands && width >= 80 {
        if !app.help {
            spans.push(Span::styled(
                format!(" · 0x{}", app.band_mask_hex()),
                Style::default().fg(t.dim),
            ));
        }
        if app.write.is_busy() {
            spans.push(Span::styled(
                format!(" · {}", app.write.label()),
                Style::default().fg(t.warn),
            ));
        }
    }
    // SMS: the marks, the last outcome and a refusal all belong on this row.
    // The list title repeats the count, because a pane can be scrolled away.
    if app.tab == crate::app::Tab::Sms {
        if !app.sms.selected.is_empty() {
            spans.push(Span::styled(
                format!(" · {} selected", app.sms.selected.len()),
                Style::default().fg(t.accent),
            ));
        }
        if app.sms.busy {
            spans.push(Span::styled(
                " · working…".to_string(),
                Style::default().fg(t.warn),
            ));
        }
        if let Some(line) = &app.sms.notice {
            spans.push(Span::styled(
                format!(" · {line}"),
                Style::default().fg(t.accent),
            ));
        }
        if let Some(why) = &app.sms.blocked {
            spans.push(Span::styled(
                format!(" · {why}"),
                Style::default().fg(t.danger),
            ));
        }
    }
    let mut used = spans
        .iter()
        .map(|s| s.content.chars().count())
        .sum::<usize>();
    // The revert offer sits beside the section name: it is a fact about the
    // write that just landed, not a notice that replaces the last one.
    if let Some(line) = app.watch_line() {
        let text = format!(" · {line}");
        used += text.chars().count();
        spans.push(Span::styled(text, Style::default().fg(t.accent)));
    }
    // This section's own keys sit next to the global ones. They are the first
    // thing to give up space on a narrow terminal (never `q quit · ? help`).
    // `i events` is discoverability, not a requirement: it is advertised only
    // when the line has room left for it (the rule per tab is below).
    let note = app
        .live_notice()
        .map(|n| (n, t.accent))
        .or_else(|| app.error_log.front().map(|e| (e.as_str(), t.danger)));
    // A notice is bounded by the keys behind it, not by half the row: half the
    // row plus a router name and a key list still overflows 80 columns, and then
    // the row ends mid-key.
    let note_room = |tail: &str| width.saturating_sub(used + tail.chars().count() + 4).max(8);
    // A message the row cannot hold whole takes the place of `: menu` while
    // it is on the row: the message is what happened, the key is in `?`.
    let mut with_menu = with_menu;
    let mut global_tail = short_tail.to_string();
    let note_whole =
        note.is_none_or(|(text, _)| UnicodeWidthStr::width(text) <= note_room(&global_tail));
    if let Some((text, _)) = note {
        if with_menu && UnicodeWidthStr::width(text) > note_room(&global_tail) {
            with_menu = false;
            global_tail = joined(
                &tail
                    .iter()
                    .copied()
                    .filter(|p| *p != "i events" && *p != ": menu")
                    .collect::<Vec<_>>(),
            );
        }
    }
    let global_tail = global_tail.as_str();
    if let Some((note, color)) = note {
        let text = format!(" · {}", truncate(note, note_room(global_tail)));
        used += text.chars().count();
        spans.push(Span::styled(text, Style::default().fg(color)));
    }

    let hint = own.join(" · ");
    // The tail with `i events` too, where it fits.
    let wide_tail = joined(
        &tail
            .iter()
            .copied()
            .filter(|p| with_menu || *p != ": menu")
            .collect::<Vec<_>>(),
    );
    let hint_cols = if hint.is_empty() {
        0
    } else {
        hint.chars().count() + 3
    };
    // The section's first key whole, with the `…` that says more follow and
    // the separator before it: below this the hint is not drawn at all.
    let first_cols = hint
        .split(" · ")
        .next()
        .map_or(0, |k| k.chars().count() + 4);
    // `i events` is the first to give way: it shows only where the whole
    // hint fits beside it, with the one spare column the line ends with.
    let wide_room = |tail: &str| used + hint_cols + tail.chars().count();
    let tail = if width > wide_room(&wide_tail) {
        wide_tail.as_str()
    } else {
        global_tail
    };
    let available = width
        .saturating_sub(used + tail.chars().count())
        .saturating_sub(1);
    let first_whole = hint.is_empty() || available >= first_cols;
    if !hint.is_empty() && (available >= hint_cols || available >= first_cols) {
        // " · " costs three columns; the hint gets what is left, no more.
        let room = available.saturating_sub(3);
        spans.push(Span::styled(
            format!(" · {}", hint_fit(&hint, room)),
            Style::default().fg(t.accent),
        ));
    }
    spans.push(Span::styled(tail.to_string(), Style::default().fg(t.dim)));
    (spans, note_whole && first_whole)
}

/// What the keys of a text field do, for the line it is drawn on.
pub(crate) fn input_hint(kind: crate::app::InputKind) -> &'static str {
    match kind {
        crate::app::InputKind::Target => "Enter select · Esc cancel",
        crate::app::InputKind::PingHost => "Enter run · Esc cancel",
        crate::app::InputKind::Dns => "Enter confirm · Esc cancel · format primary,secondary",
        crate::app::InputKind::DnsTestName => "Enter set · Esc cancel · a domain name",
        crate::app::InputKind::ClientSearch => "Enter keeps it · Esc cancel · empty clears",
        crate::app::InputKind::HelpSearch => "Esc back · Enter shows it · ↑/↓ result",
        crate::app::InputKind::ListSearch => "Enter keeps it · Esc puts the last one back",
        crate::app::InputKind::RestartConfirm => {
            "Enter runs it · Esc cancels · this drops the connection"
        }
    }
}

/// A search is drawn on the line of the window or panel it searches.
fn in_place(kind: crate::app::InputKind) -> bool {
    use crate::app::InputKind as K;
    matches!(kind, K::HelpSearch | K::ListSearch | K::ClientSearch)
}

/// One-line text prompt (the DNS pair, the restart word) drawn in place of
/// the status bar.
fn draw_input(f: &mut Frame, area: Rect, app: &App) {
    let t = &app.theme;
    let Some(input) = &app.input else { return };
    let hint = input_hint(input.kind);
    // The help's search fits its hint between entries, never mid-word.
    let hint = if input.kind == crate::app::InputKind::HelpSearch {
        let used = input.label.chars().count() + input.value.chars().count() + 7;
        hint_fit(hint, (area.width as usize).saturating_sub(used))
    } else {
        hint.to_string()
    };
    let line = Line::from(vec![
        Span::styled(
            format!(" {}: ", input.label),
            Style::default().fg(t.accent).add_modifier(Modifier::BOLD),
        ),
        Span::styled(input.value.clone(), Style::default().fg(t.fg)),
        Span::styled("█", Style::default().fg(t.accent)),
        Span::styled(format!("   {hint}"), Style::default().fg(t.dim)),
    ]);
    f.render_widget(Paragraph::new(line), area);
}

/// Fit a `·`-separated hint list into `room` columns, cutting between entries
/// so it never ends mid-word (`… · o nr…` reads as a typo).
fn hint_fit(s: &str, room: usize) -> String {
    if s.chars().count() <= room {
        return s.to_string();
    }
    let mut kept = String::new();
    for part in s.split(" · ") {
        let candidate = if kept.is_empty() {
            part.to_string()
        } else {
            format!("{kept} · {part}")
        };
        if candidate.chars().count() + 1 > room {
            break;
        }
        kept = candidate;
    }
    if kept.is_empty() {
        truncate(s, room)
    } else {
        format!("{kept}…")
    }
}

fn truncate(s: &str, n: usize) -> String {
    if UnicodeWidthStr::width(s) <= n {
        return s.to_string();
    }
    let mut out = String::new();
    let mut w = 0usize;
    let room = n.saturating_sub(1);
    for ch in s.chars() {
        let cw = UnicodeWidthChar::width(ch).unwrap_or(0);
        if w + cw > room {
            break;
        }
        out.push(ch);
        w += cw;
    }
    out + "…"
}

/// One entry as the whole thing it says: the level, how long ago it was
/// written, and the message wrapped over as many rows as the box has. This is
/// the view that answers a cut row anywhere else, so it never truncates while
/// it has a row left.
pub(crate) fn detail_rows(
    level: crate::app::LogLevel,
    at: u64,
    msg: &str,
    width: usize,
    rows: usize,
) -> Vec<String> {
    let word = match level {
        crate::app::LogLevel::Error => "error",
        crate::app::LogLevel::Warn => "warn",
        crate::app::LogLevel::Info => "info",
    };
    let mut out = vec![format!("{word} · +{at}s"), String::new()];
    let left = rows.saturating_sub(out.len());
    out.extend(crate::ui::tabs::wrap_to_cells(msg, width, left));
    out
}

fn draw_entry_detail(f: &mut Frame, area: Rect, app: &App) {
    let t = &app.theme;
    let Some(back) = app.event_cursor() else {
        return;
    };
    let Some(entry) = app.event_log.get(back) else {
        return;
    };
    let w = area.width.saturating_sub(14).clamp(16, 90).min(area.width);
    let h = (area.height.saturating_sub(10)).max(7).min(area.height);
    let rect = Rect {
        x: area.x + (area.width.saturating_sub(w)) / 2,
        y: area.y + (area.height.saturating_sub(h)) / 2,
        width: w,
        height: h,
    };
    f.render_widget(Clear, rect);
    // The box, its footer and the blank line above it: what is left is the
    // message's own rows.
    let inner = h.saturating_sub(2) as usize;
    let mut lines: Vec<Line> = detail_rows(
        entry.level,
        entry.at,
        &entry.msg,
        w.saturating_sub(4) as usize,
        inner.saturating_sub(2),
    )
    .into_iter()
    .map(|row| Line::from(Span::styled(format!(" {row}"), Style::default().fg(t.fg))))
    .collect();
    while lines.len() + 2 < inner {
        lines.push(Line::from(""));
    }
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        " enter or esc back to the feed ",
        Style::default().fg(t.dim),
    )));
    f.render_widget(
        Paragraph::new(lines).block(tabs::panel("EVENT".into(), t)),
        rect,
    );
}

/// The event feed: a window over `app.event_log`, newest line at the top.
///
/// The selection is counted from the newest entry (`events_back`), so an event
/// arriving while the reader is stopped here cannot shift the line they are on.
fn draw_events(f: &mut Frame, area: Rect, app: &App) {
    let t = &app.theme;
    let w = area.width.saturating_sub(8).clamp(16, 110).min(area.width);
    let h = (area.height.saturating_sub(6)).max(8).min(area.height);
    let rect = Rect {
        x: area.x + (area.width.saturating_sub(w)) / 2,
        y: area.y + (area.height.saturating_sub(h)) / 2,
        width: w,
        height: h,
    };
    f.render_widget(Clear, rect);

    // A bordered box loses two rows; the footer and its blank line lose two more.
    let inner = h.saturating_sub(2) as usize;
    let visible = inner.saturating_sub(2);
    let selected = app.events_back;
    // The box is where a long entry is read, so this is the one place that must
    // not clip: the marker and the stamp take nine cells, the rest is the
    // message, and the selected entry may spend up to three rows on it. The
    // window is counted in rendered rows, not in entries, or a wrap would push
    // the footer off the bottom edge.
    let msg_w = (w as usize).saturating_sub(2).saturating_sub(9);
    let mut lines: Vec<Line> = Vec::new();
    let mut left = visible;
    let mut first = true;
    for entry in app.event_log.iter().skip(selected) {
        if left == 0 {
            break;
        }
        let colour = match entry.level {
            crate::app::LogLevel::Error => t.danger,
            crate::app::LogLevel::Warn => t.warn,
            crate::app::LogLevel::Info => t.fg,
        };
        let rows = if first { left.min(3) } else { 1 };
        for (row, part) in crate::ui::tabs::wrap_to_cells(&entry.msg, msg_w, rows)
            .into_iter()
            .enumerate()
        {
            // The cursor stays on the first row of the entry it selects.
            let marker = if first && row == 0 { "›" } else { " " };
            let stamp = if row == 0 {
                format!(" {:>5}s ", entry.at)
            } else {
                " ".repeat(8)
            };
            lines.push(Line::from(vec![
                Span::styled(marker, Style::default().fg(t.accent)),
                Span::styled(stamp, Style::default().fg(t.dim)),
                Span::styled(part, Style::default().fg(colour)),
            ]));
            left -= 1;
        }
        first = false;
    }
    if lines.is_empty() {
        lines.push(Line::from(Span::styled(
            " no events yet ",
            Style::default().fg(t.dim),
        )));
    }
    // The footer belongs to the bottom edge, not to the last event.
    while lines.len() + 2 < inner {
        lines.push(Line::from(""));
    }
    lines.push(Line::from(""));
    // `events_back > 0` is already a held position, even if nothing toggled the
    // pause: saying "following" there would be a lie.
    let state = if app.events_paused || app.events_back > 0 {
        "paused"
    } else {
        "following"
    };
    let footer = if w >= 64 {
        format!(
            " {} events · {state} · j/k · enter opens · space pause · i close ",
            app.event_log.len()
        )
    } else {
        format!(" {} events · {state} · i close ", app.event_log.len())
    };
    lines.push(Line::from(Span::styled(footer, Style::default().fg(t.dim))));
    f.render_widget(
        Paragraph::new(lines).block(
            Block::bordered()
                .title(Span::styled(
                    " events ",
                    Style::default().fg(t.title).add_modifier(Modifier::BOLD),
                ))
                .border_style(Style::default().fg(t.accent)),
        ),
        rect,
    );
}

/// Render one frame to text - the screenshot substitute for tests and for
/// `routwatch preview`, which lets a human see the layout without a TTY.
pub fn render_to_string(app: &App, width: u16, height: u16) -> String {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("test terminal");
    terminal.draw(|f| draw(f, app)).expect("draw");
    let buffer = terminal.backend().buffer();
    let mut out = String::new();
    for y in 0..height {
        for x in printed_cells(buffer, y, width) {
            out.push_str(buffer[(x, y)].symbol());
        }
        out.push('\n');
    }
    out
}

/// The columns of row `y` a terminal prints, as ratatui's own diff does: a
/// wide glyph covers the cells after it, and the blank the buffer keeps in
/// them is not printed, so a row is exactly `width` cells on screen.
fn printed_cells(buffer: &ratatui::buffer::Buffer, y: u16, width: u16) -> Vec<u16> {
    let mut out = Vec::with_capacity(width as usize);
    let mut x = 0;
    while x < width {
        out.push(x);
        let w = widgets::width_of(buffer[(x, y)].symbol()).max(1);
        x = x.saturating_add(w as u16);
    }
    out
}

/// Render one frame with real SGR escapes, like a terminal would receive.
///
/// `render_to_string` deliberately drops styling so tests can assert on text;
/// this one keeps it, which is what README screenshots and `preview --ansi`
/// need. Colors follow the same rules ratatui's crossterm backend uses:
/// named ANSI slots, `38;5;n` for indexed, `38;2;r;g;b` for RGB, `Reset`
/// falls back to the terminal defaults.
pub fn render_ansi(app: &App, width: u16, height: u16) -> String {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("test terminal");
    terminal.draw(|f| draw(f, app)).expect("draw");
    let buffer = terminal.backend().buffer();

    let mut out = String::new();
    for y in 0..height {
        let mut current: Option<Style> = None;
        for x in printed_cells(buffer, y, width) {
            let cell = &buffer[(x, y)];
            let style = Style::default()
                .fg(cell.fg)
                .bg(cell.bg)
                .add_modifier(cell.modifier);
            if current != Some(style) {
                out.push_str("\x1b[0m");
                out.push_str(&sgr(style));
                current = Some(style);
            }
            out.push_str(cell.symbol());
        }
        out.push_str("\x1b[0m\n");
    }
    out
}

fn sgr(style: Style) -> String {
    let mut codes: Vec<String> = Vec::new();
    if style.add_modifier.contains(Modifier::BOLD) {
        codes.push("1".into());
    }
    if style.add_modifier.contains(Modifier::DIM) {
        codes.push("2".into());
    }
    if style.add_modifier.contains(Modifier::ITALIC) {
        codes.push("3".into());
    }
    if style.add_modifier.contains(Modifier::UNDERLINED) {
        codes.push("4".into());
    }
    if style.add_modifier.contains(Modifier::REVERSED) {
        codes.push("7".into());
    }
    let (fg, bg) = match (style.fg, style.bg) {
        (Some(f), Some(b)) => (Some(f), Some(b)),
        _ => (style.fg, style.bg),
    };
    if let Some(fg) = fg {
        codes.push(color_code(fg, false));
    }
    if let Some(bg) = bg {
        codes.push(color_code(bg, true));
    }
    if codes.is_empty() {
        String::new()
    } else {
        format!("\x1b[{}m", codes.join(";"))
    }
}

fn color_code(c: ratatui::style::Color, background: bool) -> String {
    use ratatui::style::Color as C;
    let base = if background { 40 } else { 30 };
    let bright = if background { 100 } else { 90 };
    let simple = |n: u8| (base + n).to_string();
    let bright_code = |n: u8| (bright + n).to_string();
    match c {
        C::Reset => {
            if background {
                "49".into()
            } else {
                "39".into()
            }
        }
        C::Black => simple(0),
        C::Red => simple(1),
        C::Green => simple(2),
        C::Yellow => simple(3),
        C::Blue => simple(4),
        C::Magenta => simple(5),
        C::Cyan => simple(6),
        C::Gray => simple(7),
        C::White => simple(7),
        C::DarkGray => bright_code(0),
        C::LightRed => bright_code(1),
        C::LightGreen => bright_code(2),
        C::LightYellow => bright_code(3),
        C::LightBlue => bright_code(4),
        C::LightMagenta => bright_code(5),
        C::LightCyan => bright_code(6),
        C::Indexed(n) => format!("{};5;{n}", if background { 48 } else { 38 }),
        C::Rgb(r, g, b) => format!("{};2;{r};{g};{b}", if background { 48 } else { 38 }),
    }
}

/// 1-based position of the active theme in the family cycle, for the settings row.
fn routwatch_index_of(id: &str) -> usize {
    crate::theme::names()
        .iter()
        .position(|n| *n == id)
        .map(|i| i + 1)
        .unwrap_or(0)
}

/// Text colour that reads on top of the accent colour (active tab, cursor
/// cells). This is the palette's own `text_inverse` slot - netwatch and
/// syswatch do exactly this rather than guessing per theme.
pub fn active_text_colour(theme: &Theme) -> ratatui::style::Color {
    theme.inverse
}

/// The digit a tab answers to. One mapping for the handler and the bar: the
/// label prints `Tab::key`, so a key the bar shows is a key the handler takes.
pub fn tab_from_key(c: char) -> Option<Tab> {
    Tab::from_key(c)
}

pub fn view_note(app: &App) -> String {
    app.view.name().to_string()
}

#[cfg(test)]
mod sms_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::View;
    use crate::theme::GraphStyle;

    /// A block of the eighths family: the glyphs the Signal history fills.
    fn eighths(c: char) -> bool {
        ('\u{2581}'..='\u{2588}').contains(&c)
    }

    #[test]
    fn the_signal_graphs_reach_the_panel_edge() {
        let mut app = fixture_app();
        app.tab = crate::app::Tab::Signal;
        let reads: Vec<f64> = (0..60).map(|i| -80.0 - (i as f64 % 20.0)).collect();
        app.radio_rsrp_series(2000, &reads);
        // The trace follows the panel, not a fixed gutter: without the figure
        // columns it ends in the panel's last cell, with them just before.
        for (width, figures) in [(130u16, 18usize), (100, 0), (80, 0)] {
            let text = render_to_string(&app, width, 40);
            let lines: Vec<Vec<char>> = text.lines().map(|l| l.chars().collect()).collect();
            let start = lines
                .iter()
                .position(|l| l.iter().collect::<String>().contains("RF HISTORY"))
                .expect("history panel");
            let last = width as usize - 2 - figures;
            let reaches_edge = lines
                .iter()
                .skip(start + 1)
                .take(30)
                .any(|l| l.get(last).copied().is_some_and(eighths));
            assert!(
                reaches_edge,
                "the newest read must paint column {last} at {width}\n{text}"
            );
        }
    }

    #[test]
    fn the_dashboard_waits_for_its_first_sample() {
        let mut app = fixture_app();
        app.history_dl.clear();
        app.history_ul.clear();
        let frame = crate::ui::render_to_string(&app, 120, 46);
        assert!(
            frame.contains("waiting for the first sample"),
            "an empty plot must say so"
        );
        assert!(
            !frame.contains("last 1s"),
            "no sample means no window: {frame}"
        );
    }

    #[test]
    fn the_dashboard_names_its_window_and_draws_an_axis() {
        let mut app = App::new(
            crate::theme::by_name("dark"),
            GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        app.snap = Some(
            serde_json::from_str(include_str!("../../fixtures/sample-snapshot.json")).unwrap(),
        );
        for i in 0..120 {
            app.history_dl.push_back(1_000_000.0 + i as f64);
            app.history_ul.push_back(100_000.0);
            app.history_rsrp.push_back(-100.0 + (i % 20) as f64);
            app.history_rsrq.push_back(-12.0);
            app.history_sinr.push_back(4.0);
        }
        // Two columns: the map has a column wide enough for its statistics.
        let frame = crate::ui::render_to_string(&app, 200, 55);
        assert!(
            frame.contains("SIGNAL MAP · 240s"),
            "the panel names the window it draws"
        );
        assert!(
            frame.contains("-240s") && frame.contains("-120s") && frame.contains("now"),
            "the ruler spans the window"
        );
        assert!(
            frame.contains("-100..-82  avg -91  now fair"),
            "the map carries its own statistics: range, average and the state of the newest reading"
        );
        assert!(!frame.contains("120 samples"), "the old claim is gone");
    }

    #[test]
    fn a_short_history_keeps_every_bar_one_cell_wide() {
        let mut app = App::new(
            crate::theme::by_name("dark"),
            GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        app.snap = Some(
            serde_json::from_str(include_str!("../../fixtures/sample-snapshot.json")).unwrap(),
        );
        for i in 0..15 {
            app.history_dl
                .push_back(if i == 14 { 4_000_000.0 } else { 1_000_000.0 });
            app.history_ul.push_back(100_000.0);
        }
        let frame = crate::ui::render_to_string(&app, 120, 42);
        let row = frame
            .lines()
            .find(|l| l.contains("│ ↓ "))
            .expect("throughput down row");
        let ramp: Vec<usize> = row
            .chars()
            .enumerate()
            .filter(|(_, c)| ('\u{2581}'..='\u{2588}').contains(c))
            .map(|(i, _)| i)
            .collect();
        assert!(!ramp.is_empty(), "a sample has to draw: {row:?}");
        assert!(
            ramp.len() <= 12,
            "fifteen samples at 2s each cover ten 3s cells, not the whole plot"
        );
        let cells = row.chars().filter(|c| *c == ' ' || *c == '│').count();
        assert!(
            *ramp.first().unwrap() > cells / 2,
            "a short record sits at the right edge, it is not stretched: {row:?}"
        );
        assert!(
            frame.contains("-240s") && frame.contains("now"),
            "the ruler stays the window, whatever the record holds"
        );
    }

    #[test]
    fn a_single_sample_says_collecting_and_draws_one_mark() {
        let mut app = App::new(
            crate::theme::by_name("dark"),
            GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        app.snap = Some(
            serde_json::from_str(include_str!("../../fixtures/sample-snapshot.json")).unwrap(),
        );
        app.history_dl.push_back(4_000_000.0);
        app.history_ul.push_back(200_000.0);
        let frame = crate::ui::render_to_string(&app, 120, 42);
        let row = frame
            .lines()
            .find(|l| l.contains("│ ↓ "))
            .expect("throughput down row");
        let marks = row
            .chars()
            .filter(|c| ('\u{2581}'..='\u{2588}').contains(c))
            .count();
        assert_eq!(marks, 1, "one reading is one mark: {row:?}");
        assert!(
            !frame.contains("worst "),
            "one sample supports no conclusion line: {frame}"
        );
    }

    fn fixture_app() -> App {
        let snap: crate::model::Snapshot =
            serde_json::from_str(include_str!("../../fixtures/sample-snapshot.json"))
                .expect("fixture snapshot");
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        app.on_snapshot(snap, 432);
        app
    }

    /// A wide glyph covers two cells and the buffer keeps a blank behind it;
    /// that blank is not a character of its own. Every preview row is the
    /// frame's width on every tab, in text and in ANSI, with CJK, emoji,
    /// Arabic (lam-alef among it) and a combining mark in a client name and
    /// in a synthetic SMS.
    #[test]
    fn preview_rows_keep_the_frame_width_with_wide_glyphs() {
        let mut snap: crate::model::Snapshot =
            serde_json::from_str(include_str!("../../fixtures/sample-snapshot.json"))
                .expect("fixture snapshot");
        snap.clients[0].name = Some("桌面电脑🎮 الاستقبال cafe\u{301}".into());
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        app.on_snapshot(snap, 432);
        app.on_extras(crate::model::DeviceExtras {
            sms_inbox: vec![crate::model::SmsMessage {
                index: Some("1".into()),
                phone: Some("لا 桌".into()),
                content: Some("الاستقبال لا يعمل 桌面 👍 cafe\u{301}".into()),
                date: Some("2026-01-02 03:04:05".into()),
                unread: true,
            }],
            ..Default::default()
        });
        let plain = |ansi: &str| {
            let mut out = String::new();
            let mut esc = false;
            for c in ansi.chars() {
                match (esc, c) {
                    (false, '\x1b') => esc = true,
                    (true, 'm') => esc = false,
                    (true, _) => {}
                    (false, c) => out.push(c),
                }
            }
            out
        };
        let mut wide_seen = std::collections::BTreeSet::new();
        for tab in Tab::ALL {
            app.select_tab(tab);
            for (w, h) in [(80, 24), (120, 36)] {
                let text = render_to_string(&app, w, h);
                if text.contains('桌') && text.contains("لا") {
                    wide_seen.insert(format!("{tab:?}"));
                }
                for line in text.lines() {
                    assert_eq!(
                        widgets::width_of(line),
                        w as usize,
                        "{tab:?} {w}x{h} {line:?}"
                    );
                }
                for line in render_ansi(&app, w, h).lines() {
                    let line = plain(line);
                    assert_eq!(
                        widgets::width_of(&line),
                        w as usize,
                        "{tab:?} {w}x{h} {line:?}"
                    );
                }
            }
        }
        for tab in ["Clients", "Sms"] {
            assert!(
                wide_seen.contains(tab),
                "{tab} drew the samples: {wide_seen:?}"
            );
        }
    }

    /// A busy inbox, a long event log and the fixture snapshot: the content
    /// that makes the adaptive tabs trade panels for rows.
    fn busy_app() -> App {
        let mut app = fixture_app();
        app.demo_history(480);
        for i in 0..150 {
            app.log(
                crate::app::LogLevel::Info,
                format!("synthetic event {i}: a line long enough to need its own row"),
            );
        }
        let mut extras = app.extras.clone().unwrap_or_default();
        extras.sms_inbox = (0..20)
            .map(|i| crate::model::SmsMessage {
                index: Some(format!("{}", 5000 + i)),
                phone: Some(format!("+00000000{:02}", i % 5)),
                content: Some("synthetic message body ".repeat(1 + i % 4)),
                date: Some(format!("2026-01-{:02} 10:{:02}:00", 1 + i, i)),
                unread: i % 2 == 0,
            })
            .collect();
        app.on_extras(extras);
        app
    }

    /// Panel titles drawn in a frame: the capital run after a top-left corner.
    fn panel_titles(frame: &str) -> std::collections::BTreeSet<String> {
        let mut out = std::collections::BTreeSet::new();
        for line in frame.lines() {
            let mut rest = line;
            while let Some(i) = rest.find(['┌', '┏']) {
                rest = &rest[i + '┌'.len_utf8()..];
                let title: String = rest
                    .trim_start()
                    .chars()
                    .take_while(|c| c.is_ascii_uppercase() || *c == ' ' || *c == '/')
                    .collect();
                let title = title.trim();
                if title.len() > 1 {
                    out.insert(title.to_string());
                }
            }
        }
        out
    }

    /// The panels a step loses, less the two trades the layouts make by
    /// priority with no hysteresis: in one dashboard column freshness,
    /// counters and throughput take turns for the same rows, and on Traffic
    /// the gaps panel outranks the ledger when a row lets it in.
    fn lost_panels(tab: Tab, small: &str, big: &str, w: u16) -> Vec<String> {
        let (a, b) = (panel_titles(small), panel_titles(big));
        let lost: Vec<String> = a.difference(&b).cloned().collect();
        let gained: Vec<&String> = b.difference(&a).collect();
        let only = |names: &[&str]| lost.iter().all(|p| names.contains(&p.as_str()));
        let traded = !gained.is_empty()
            && b.len() >= a.len()
            && match tab {
                Tab::Dashboard => {
                    (w < crate::ui::dash::DASH_TWO_COL_W
                        && only(&["FRESHNESS", "COUNTERS", "THROUGHPUT"]))
                        // The step onto three columns on a short terminal
                        // gives FRESHNESS's rows to the map and THROUGHPUT.
                        || (w == crate::ui::dash::DASH_THREE_COL_W
                            && only(&["FRESHNESS"])
                            && gained.len() > lost.len())
                }
                Tab::Traffic => only(&["LEDGER"]) && gained.iter().any(|g| *g == "GAPS"),
                _ => false,
            };
        if traded {
            Vec::new()
        } else {
            lost
        }
    }

    const ADAPTIVE_TABS: [Tab; 5] = [
        Tab::Dashboard,
        Tab::Traffic,
        Tab::Clients,
        Tab::Sms,
        Tab::Device,
    ];

    /// One column wider never hides a panel the narrower frame drew.
    #[test]
    fn a_wider_step_keeps_every_panel() {
        let mut app = busy_app();
        for tab in ADAPTIVE_TABS {
            app.select_tab(tab);
            for h in [24u16, 36, 46, 60] {
                let mut prev = render_to_string(&app, 80, h);
                for w in 81u16..=240 {
                    let next = render_to_string(&app, w, h);
                    let lost = lost_panels(tab, &prev, &next, w);
                    assert!(
                        lost.is_empty(),
                        "{tab:?} {}x{h} -> {w}x{h} loses {lost:?}\n{next}",
                        w - 1
                    );
                    prev = next;
                }
            }
        }
    }

    /// On a short terminal the step onto three columns gives FRESHNESS's rows
    /// to SIGNAL MAP and THROUGHPUT, and loses nothing else.
    #[test]
    fn the_step_onto_three_columns_trades_only_freshness() {
        let mut app = fixture_app();
        app.demo_history(480);
        app.select_tab(Tab::Dashboard);
        let w = crate::ui::dash::DASH_THREE_COL_W;
        let mut traded = 0;
        for h in 24u16..=60 {
            let (prev, next) = (
                render_to_string(&app, w - 1, h),
                render_to_string(&app, w, h),
            );
            let lost = lost_panels(Tab::Dashboard, &prev, &next, w);
            assert!(lost.is_empty(), "{}x{h} -> {w}x{h} loses {lost:?}", w - 1);
            if panel_titles(&prev).contains("FRESHNESS")
                && !panel_titles(&next).contains("FRESHNESS")
            {
                traded += 1;
                assert!(
                    panel_titles(&next).contains("SIGNAL MAP"),
                    "{w}x{h}\n{next}"
                );
                assert!(
                    panel_titles(&next).contains("THROUGHPUT"),
                    "{w}x{h}\n{next}"
                );
            }
        }
        assert!(traded > 0, "the short three-column frame is reached");
    }

    /// One row taller never hides a panel the shorter frame drew.
    #[test]
    fn a_taller_step_keeps_every_panel() {
        let mut app = busy_app();
        for tab in ADAPTIVE_TABS {
            app.select_tab(tab);
            for w in [80u16, 104, 105, 139, 140, 200, 240] {
                let mut prev = render_to_string(&app, w, 24);
                for h in 25u16..=70 {
                    let next = render_to_string(&app, w, h);
                    let lost = lost_panels(tab, &prev, &next, w);
                    assert!(
                        lost.is_empty(),
                        "{tab:?} {w}x{} -> {w}x{h} loses {lost:?}\n{next}",
                        h - 1
                    );
                    prev = next;
                }
            }
        }
    }

    /// A taller Dashboard never lists fewer devices and never drops a panel,
    /// with a few devices or more than the screen holds, in one, two or
    /// three columns: an extra row is never paid for with what was shown.
    #[test]
    fn a_taller_dashboard_never_lists_fewer_devices() {
        let few = busy_app();
        let mut many = busy_app();
        let mut snap = many.snap.clone().expect("fixture snapshot");
        let first = snap.clients[0].clone();
        snap.clients = (0..64u8)
            .map(|i| {
                let mut c = first.clone();
                c.name = Some(format!("zz-device-{i:02}"));
                c.mac = Some(format!("02:00:00:00:10:{i:02x}"));
                c.ip = Some(format!("192.168.8.{}", 100 + u16::from(i)));
                c
            })
            .collect();
        many.on_snapshot(snap, 432);
        // A device row opens with the heavy wall of the focused list, then
        // the cursor or its blank, then the name.
        let listed = |frame: &str| {
            frame
                .split("┃ ")
                .skip(1)
                .filter(|rest| {
                    rest.starts_with('▶')
                        || (rest.starts_with("  ")
                            && !rest[2..].starts_with([' ', '│'])
                            && !rest[2..].starts_with("name"))
                })
                .count()
        };
        for mut app in [few, many] {
            app.select_tab(Tab::Dashboard);
            for w in [86u16, 100, 120, 129, 130, 160, 199, 200, 220, 240] {
                let mut prev = render_to_string(&app, w, 24);
                for h in 25u16..=70 {
                    let next = render_to_string(&app, w, h);
                    let lost: Vec<String> = panel_titles(&prev)
                        .difference(&panel_titles(&next))
                        .cloned()
                        .collect();
                    assert!(lost.is_empty(), "{w}x{} -> {w}x{h} drops {lost:?}", h - 1);
                    assert!(
                        listed(&next) >= listed(&prev),
                        "{w}x{} -> {w}x{h} lists {} -> {} devices",
                        h - 1,
                        listed(&prev),
                        listed(&next)
                    );
                    prev = next;
                }
            }
        }
    }

    /// A recording keeps snapshots and Network data only. During a replay the
    /// panels built on read timings, client reads and writes say so, and none
    /// claims a live session or offers a write key.
    #[test]
    fn a_replay_names_what_the_recording_does_not_keep() {
        let mut app = fixture_app();
        app.net.replay_frame(1_765_000_000, None);
        app.select_tab(Tab::Device);
        let device = render_to_string(&app, 120, 36);
        for want in [
            "replay · the router is not contacted",
            "not recorded · a recording keeps snapshots",
            "replay: no key writes to a router",
        ] {
            assert!(device.contains(want), "{want:?} missing:\n{device}");
        }
        for gone in [
            "not read by this run",
            "restart the router",
            "session   live",
        ] {
            assert!(
                !device.contains(gone),
                "{gone:?} shown in a replay:\n{device}"
            );
        }
        app.select_tab(Tab::Clients);
        let clients = render_to_string(&app, 120, 36);
        assert!(
            clients.contains("client reads are not recorded"),
            "{clients}"
        );
        assert!(!clients.contains("not read yet"), "{clients}");
        assert!(!clients.contains("no client read yet"), "{clients}");
    }

    #[test]
    fn net_overview_spends_spare_rows_on_the_rtt_trend() {
        use crate::network::*;
        let mut a = fixture_app();
        a.select_tab(Tab::Network);
        a.net.page = 0;
        let empty = render_to_string(&a, 120, 40);
        assert!(!empty.contains("· last run · ms"), "{empty}");
        a.net.target("test.invalid").unwrap();
        let target = a.net.key().unwrap().target.clone();
        a.net.replay_frame(64, None);
        for i in 1..=60u32 {
            let at = i as u64 * 1000;
            let ok = i != 30;
            a.net.ingest(NetworkSample::new(
                ProbeRunId(9),
                i,
                target.clone(),
                None,
                ProbeKind::Icmp,
                MeasureSource::Replay,
                MeasurePhase::Standalone,
                at,
                at,
                if ok {
                    ProbeOutcome::Success
                } else {
                    ProbeOutcome::NoReply
                },
                ok.then_some(5.0 + f64::from(i % 7)),
            ));
        }
        for (w, h) in [(120, 40), (160, 45), (200, 55)] {
            let frame = render_to_string(&a, w, h);
            // Overview B gives the spare rows to the selected target's RTT.
            assert!(
                frame.contains("RTT test.invalid · last run · ms"),
                "{w}\n{frame}"
            );
            assert!(frame.contains("LAST 15 MIN"), "{w}\n{frame}");
        }
        let small = render_to_string(&a, 80, 24);
        assert!(small.contains("LAST 15 MIN"), "{small}");
    }

    #[test]
    fn net_chart_preserves_time_and_context() {
        use crate::network::{radio::*, *};
        let mut a = fixture_app();
        a.select_tab(Tab::Network);
        a.net.page = 4;
        a.net.target("test.invalid").unwrap();
        let target = a.net.key().unwrap().target.clone();
        a.net.replay_frame(64, None);
        for i in (1..=60u32).rev() {
            let ok = !(51..=53).contains(&i);
            let at = i as u64 * 1000;
            a.net.ingest(NetworkSample::new(
                ProbeRunId(8),
                i,
                target.clone(),
                None,
                ProbeKind::Icmp,
                MeasureSource::Replay,
                MeasurePhase::Standalone,
                at,
                at,
                if ok {
                    ProbeOutcome::Success
                } else {
                    ProbeOutcome::NoReply
                },
                ok.then_some(8.25),
            ));
            if i < 59 {
                a.net.radio.push(RadioSample {
                    at_ms: at,
                    rsrp_dbm: Some(-94.25),
                    sinr_db: Some(9.5),
                    ..Default::default()
                });
            }
        }
        a.net.step(-1);
        // Correlation B stacks as many lanes as the frame holds (RTT, SINR,
        // Throughput, Jitter, RSRP, RSRQ): RSRP is the fifth, SINR the second.
        for (w, h) in [(80, 24), (100, 30), (120, 40), (160, 45), (200, 55)] {
            let frame = render_to_string(&a, w, h);
            let mut want = vec!["PINNED", "RTT", "8.25", "1.0 s", "3 attempts"];
            if w >= 100 {
                want.extend([
                    "SINR",
                    "9.5",
                    crate::signal_history::local_clock_ms(59_000).leak() as &str,
                ]);
            }
            if h >= 45 {
                want.extend(["RSRP", "-94.25"]);
            }
            for s in want {
                assert!(frame.contains(s), "{s} {w}\n{frame}")
            }
            // A drawn lane starts with a half line (or a lone dot), which no
            // border uses.
            assert!(frame.contains('╶') || frame.contains('•'), "{w}\n{frame}");
            assert!(!frame.contains("Kitty RGBA"));
            let note = frame
                .lines()
                .find(|l| l.contains("3 attempts"))
                .unwrap_or_default();
            assert!(
                note.split_whitespace()
                    .any(|w| w.trim_start_matches('>').matches(':').count() == 2),
                "event row carries a local clock: {note}"
            );
        }
        assert_eq!(a.net.selected().unwrap().seq, 59);
        assert_eq!(a.net.stats().no_reply, 3);
        a.net.live();
        assert_eq!(a.net.selected().unwrap().seq, 60);
    }

    /// One replayed sample for the selected target.
    fn net_sample(
        a: &App,
        seq: u32,
        at: u64,
        outcome: crate::network::ProbeOutcome,
        rtt: Option<f64>,
    ) -> crate::network::NetworkSample {
        use crate::network::*;
        let k = a.net.key().expect("a selected target");
        NetworkSample::new(
            ProbeRunId(7),
            seq,
            k.target.clone(),
            None,
            k.kind,
            MeasureSource::Replay,
            MeasurePhase::Standalone,
            at,
            at,
            outcome,
            rtt,
        )
    }

    fn net_header(a: &App) -> String {
        render_to_string(a, 120, 40)
            .lines()
            .find(|l| {
                [
                    "LIVE",
                    "PINNED",
                    "READY",
                    "COMPLETED",
                    "CANCELLED",
                    "FAILED",
                    "REPLAY",
                ]
                .iter()
                .any(|w| l.contains(&format!(" {w}  ")))
            })
            .unwrap_or("")
            .trim_end()
            .to_string()
    }

    /// Host reachability lives on Diagnostics B (local and router checks).
    fn net_host_row(a: &mut App) -> String {
        let page = std::mem::replace(&mut a.net.page, 5);
        let frame = render_to_string(a, 120, 40);
        a.net.page = page;
        frame
            .lines()
            .find(|l| l.contains("IPv4"))
            .unwrap_or("")
            .trim_end()
            .to_string()
    }

    #[test]
    fn net_frame_status_belongs_to_its_target() {
        use crate::network::ProbeOutcome;
        use std::time::{Duration, Instant};
        let mut a = fixture_app();
        a.select_tab(Tab::Network);
        a.net.page = 1;
        a.net.target("127.0.0.1").unwrap();
        a.net.cycle(true);
        a.net.start();
        assert_eq!(a.net.active().count(), 1, "a job must be running");
        a.net.cancel();
        let t = Instant::now();
        while a.net.active().count() > 0 && t.elapsed() < Duration::from_secs(5) {
            a.net.drain();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(a.net.status, "Cancelled");
        a.net.target("other.test").unwrap();
        let head = net_header(&a);
        assert!(head.contains("other.test"), "{head}");
        assert!(!head.contains("Cancelled"), "{head}");
        assert!(head.contains("No samples"), "{head}");
        a.net.target("third.test").unwrap();
        let s = net_sample(&a, 1, a.net.now(), ProbeOutcome::Success, Some(4.0));
        a.net.ingest(s);
        let head = net_header(&a);
        assert!(
            head.contains("1 sample") && head.contains("third.test"),
            "{head}"
        );
        a.net.target("127.0.0.1").unwrap();
        let head = net_header(&a);
        assert!(
            head.contains("Cancelled") && head.contains("TCP 127.0.0.1:443"),
            "{head}"
        );
    }

    #[test]
    fn net_frame_exact_values_are_bounded() {
        use crate::network::ProbeOutcome;
        let mut a = fixture_app();
        a.select_tab(Tab::Network);
        a.net.page = 1;
        a.net.target("test.invalid").unwrap();
        a.net.replay_frame(64, None);
        let s = net_sample(
            &a,
            1,
            61_000,
            ProbeOutcome::Success,
            Some(103.82342799999999),
        );
        a.net.ingest(s);
        let frame = render_to_string(&a, 120, 40);
        assert!(!frame.contains("103.82342799999999"), "{frame}");
        assert!(frame.contains("103.823 ms"), "{frame}");
        let head = frame.lines().next().unwrap_or_default();
        assert!(!head.contains("64000 ms"), "{head}");
        assert!(
            head.contains(&crate::signal_history::local_iso(64)),
            "{head}"
        );
        let s = net_sample(&a, 2, 62_000, ProbeOutcome::Success, Some(134.131739));
        a.net.ingest(s);
        a.net.page = 4;
        let frame = render_to_string(&a, 160, 45);
        assert!(!frame.contains("134.131739"), "{frame}");
        assert!(frame.contains("134.132"), "{frame}");
        // Every time the pages print is a local clock, never a raw Unix stamp.
        for page in [1, 4, 5] {
            a.net.page = page;
            let frame = render_to_string(&a, 160, 45);
            assert!(!frame.contains("62000"), "{page}\n{frame}");
            assert!(!frame.contains("Unix ms"), "{page}\n{frame}");
            // Diagnostics lists attempts to the second, as its frames do.
            let clock = crate::signal_history::local_clock_ms(62_000);
            let clock = if page == 5 { &clock[..8] } else { &clock[..] };
            assert!(frame.contains(clock), "{page}\n{frame}");
        }
    }

    #[test]
    fn net_frame_loopback_is_not_host_reachability() {
        use crate::network::ProbeOutcome;
        let mut a = fixture_app();
        a.select_tab(Tab::Network);
        a.net.page = 0;
        a.net.replay_frame(64, None);
        a.net.target("127.0.0.1").unwrap();
        let s = net_sample(&a, 1, 60_000, ProbeOutcome::ConnectionRefused, None);
        a.net.ingest(s);
        let row = net_host_row(&mut a);
        assert!(row.contains("IPv4 -"), "{row}");
        a.net.target("192.0.2.10").unwrap();
        let s = net_sample(&a, 1, 50_000, ProbeOutcome::Success, Some(12.5));
        a.net.ingest(s);
        let row = net_host_row(&mut a);
        assert!(row.contains("IPv4 reply"), "{row}");
    }

    #[test]
    fn net_frame_speed_card_age_is_humanised() {
        let mut a = fixture_app();
        a.select_tab(Tab::Network);
        a.net.page = 0;
        let mut e = crate::history::Entry::blank();
        e.download_bps = 92e6;
        e.upload_bps = 12e6;
        e.ended_unix = crate::app::unix_now().saturating_sub(534_705);
        a.history = vec![e];
        let frame = render_to_string(&a, 120, 40);
        assert!(!frame.contains("534705s ago"), "{frame}");
        assert!(frame.contains("148h ago"), "{frame}");
    }

    #[test]
    fn net_frame_endc_is_reported_and_nr_stays_unknown() {
        let mut a = fixture_app();
        if let Some(s) = a.snap.as_mut() {
            s.connection.endc = true;
            s.signal.nr = None;
        }
        a.select_tab(Tab::Network);
        for classic in [false, true] {
            for page in 0..crate::network::view::PAGES.len() {
                a.net.classic = classic;
                a.net.page = page;
                for (w, h) in [(80, 24), (120, 40)] {
                    let frame = render_to_string(&a, w, h);
                    assert!(frame.contains("ENDC on"), "{page} {w} {frame}");
                    assert!(!frame.contains("ENDC unknown"), "{page} {w} {frame}");
                    assert!(!frame.contains("unknown · restricted"), "{page} {frame}");
                }
            }
        }
        a.net.classic = false;
        a.net.page = 0;
        let frame = render_to_string(&a, 120, 40);
        assert!(
            frame.contains("on (reported) · NR connection unknown"),
            "{frame}"
        );
        // The compact STATE card keeps three lines; the radio line joins from
        // 100 columns, where the cards sit side by side.
        let frame = render_to_string(&a, 100, 30);
        assert!(
            frame.contains("ENDC on (reported) · NR") && !frame.contains("NR metrics"),
            "{frame}"
        );
        a.net.page = 3;
        // On the layered map the radio box is short; the selection line
        // carries the whole detail.
        let topo = crate::ui::topology::model(&a);
        let radio = topo
            .nodes
            .iter()
            .find(|n| n.kind == crate::network::topology::NodeKind::Radio)
            .unwrap();
        a.net.topo.selected = Some(radio.id.clone());
        let frame = render_to_string(&a, 200, 50);
        assert!(
            frame.contains("ENDC on (reported) · NR connection unknown"),
            "{frame}"
        );
    }

    fn net_stream(a: &mut crate::app::App, host: &str, base: u64, rtt: impl Fn(u64) -> f64) {
        use crate::network::*;
        let target = ProbeTarget {
            kind: TargetKind::User,
            host: host.into(),
            port: None,
        };
        let now = a.net.now();
        for i in 0..30u64 {
            a.net.ingest(NetworkSample::new(
                ProbeRunId(base),
                i as u32 + 1,
                target.clone(),
                None,
                ProbeKind::Icmp,
                MeasureSource::Tui,
                MeasurePhase::Standalone,
                now - 29_000 + i * 1000,
                0,
                ProbeOutcome::Success,
                Some(rtt(i)),
            ));
        }
    }

    #[test]
    fn latency_draws_other_streams_on_the_same_axis() {
        let mut a = fixture_app();
        a.select_tab(Tab::Network);
        a.net.page = 1;
        net_stream(&mut a, "192.0.2.1", 1, |_| 10.0);
        net_stream(&mut a, "192.0.2.2", 2, |_| 20.0);
        net_stream(&mut a, "192.0.2.3", 3, |_| 30.0);
        a.net.target("192.0.2.1").unwrap();
        let big = render_to_string(&a, 120, 40);
        assert!(
            big.contains("ICMP 192.0.2.2") && big.contains("ICMP 192.0.2.3"),
            "{big}"
        );
        let small = render_to_string(&a, 80, 24);
        assert!(small.contains("of 3 targets shown"), "{small}");
    }

    #[test]
    fn selected_event_compares_before_and_after() {
        let mut a = fixture_app();
        a.select_tab(Tab::Network);
        a.net.page = 4;
        // 20 ms for 15 s, then 60 ms: the spike rule marks the change.
        net_stream(
            &mut a,
            "192.0.2.1",
            1,
            |i| if i < 15 { 20.0 } else { 600.0 },
        );
        a.net.target("192.0.2.1").unwrap();
        let marks = a.net.marks(u64::MAX).len();
        assert!(marks > 0, "the fixture has an event");
        a.net.event = Some(0);
        let frame = render_to_string(&a, 160, 45);
        assert!(
            frame.contains("60 s before:") && frame.contains("60 s after:"),
            "{frame}"
        );
        assert!(frame.contains("P50 20.00 ms"), "{frame}");
        // An event at the first reply has fewer than 3 replies before it.
        let first = a.net.rows()[0].at_unix_ms;
        let (before, _) = super::network::around(&a.net, first);
        assert_eq!(before, "insufficient (0 replies)");
    }

    #[test]
    fn overview_b_headline_names_each_source() {
        let mut a = fixture_app();
        a.select_tab(Tab::Network);
        a.net.page = 0;
        let frame = render_to_string(&a, 120, 34);
        let lines: Vec<&str> = frame.lines().collect();
        let at = lines
            .iter()
            .position(|l| l.contains("RTT P50"))
            .expect("the strip");
        for want in ["RTT P50", "LOSS", "DOWN", "UP", "SINR", "ROUTER"] {
            assert!(lines[at].contains(want), "{want} in {}", lines[at]);
        }
        // Values under the labels, the source under each value: nothing
        // measured reads `-`, the router figures name the router.
        assert!(lines[at + 1].contains(" - "), "{}", lines[at + 1]);
        assert!(lines[at + 2].contains("router"), "{}", lines[at + 2]);
        let pos = |w: &str| frame.find(w).unwrap_or(usize::MAX);
        assert!(
            pos("RTT P50") < pos("LAST 15 MIN"),
            "the figures come first"
        );
        assert!(
            pos("LAST 15 MIN") < pos("STATE"),
            "then the trend, then the state"
        );
    }

    #[test]
    fn last_test_card_is_the_newest_run_not_a_mean() {
        use crate::network::speed::*;
        let mut a = fixture_app();
        a.select_tab(Tab::Network);
        a.net.page = 0;
        let stats = |p50| crate::network::stats::LatencyStats {
            p50_ms: Some(p50),
            replies: 4,
            ..Default::default()
        };
        let mut newest = crate::history::Entry::blank();
        newest.download_bps = 37.8e6;
        newest.upload_bps = 5.6e6;
        newest.ping_idle_ms = Some(118.0);
        newest.ping_loaded_ms = Some(176.0);
        newest.ended_unix = crate::app::unix_now().saturating_sub(7_200);
        newest.latency = Some(LoadedLatency {
            run: crate::network::ProbeRunId(3),
            host: "demo.test".into(),
            timeline: Default::default(),
            phases: vec![
                PhaseLatency {
                    phase: SpeedPhase::IdleBaseline,
                    coverage: PhaseCoverage::Complete,
                    stats: stats(115.0),
                },
                PhaseLatency {
                    phase: SpeedPhase::Download,
                    coverage: PhaseCoverage::Partial,
                    stats: stats(179.0),
                },
                PhaseLatency {
                    phase: SpeedPhase::Upload,
                    coverage: PhaseCoverage::NotMeasured,
                    stats: stats(999.0),
                },
            ],
            download_delta_ms: Some(64.0),
            upload_delta_ms: None,
        });
        let mut older = crate::history::Entry::blank();
        older.download_bps = 90e6;
        older.ping_idle_ms = Some(20.0);
        older.ping_loaded_ms = Some(40.0);
        a.history = vec![newest, older.clone()];
        let frame = render_to_string(&a, 120, 40);
        // The saved test sits in Overview B's STATE card.
        for want in [
            "Saved test",
            "Down 37.8",
            "Idle 115.00  DL 179.00  UL - ms",
            "P50 per phase · partial: DL · not measured: UL",
            "2h ago · record, not live",
        ] {
            assert!(frame.contains(want), "{want} {frame}");
        }
        for gone in ["Historical", "retained runs", "999", "Legacy", "Down 63.9"] {
            assert!(!frame.contains(gone), "{gone} {frame}");
        }
        a.history = vec![older];
        let frame = render_to_string(&a, 100, 30);
        for want in [
            "Idle 20.00  Legacy loaded 40.00 ms",
            "Run means · loaded mixes DL+UL",
        ] {
            assert!(frame.contains(want), "{want} {frame}");
        }
        assert!(!frame.contains("DL 40"), "{frame}");
        a.history = vec![crate::history::Entry::blank()];
        let frame = render_to_string(&a, 120, 40);
        assert!(frame.contains("Latency not recorded"), "{frame}");
    }

    /// The dashboard and the Network tab name the same saved test, the most
    /// recent one, in either order of the list.
    #[test]
    fn dashboard_and_network_name_the_same_latest_test() {
        let mut newest = crate::history::Entry::blank();
        newest.ended_unix = 2_000;
        newest.started_unix = 1_980;
        newest.download_bps = 51.2e6;
        let mut older = crate::history::Entry::blank();
        older.ended_unix = 1_000;
        older.started_unix = 980;
        older.download_bps = 7.3e6;
        for rows in [vec![newest.clone(), older.clone()], vec![older, newest]] {
            let mut a = fixture_app();
            a.history = rows;
            a.select_tab(Tab::Dashboard);
            let dash = render_to_string(&a, 160, 50);
            assert!(dash.contains("51.20 Mbps"), "{dash}");
            assert!(!dash.contains("7.30 Mbps"), "{dash}");
            a.select_tab(Tab::Network);
            let net = render_to_string(&a, 120, 40);
            assert!(net.contains("Down 51.2"), "{net}");
            assert!(!net.contains("Down 7.3"), "{net}");
        }
    }

    #[test]
    fn net_frame_phases_and_log() {
        use crate::network::speed::*;
        let mut a = fixture_app();
        a.select_tab(Tab::Network);
        a.net.page = 2;
        let mut e = crate::history::Entry::blank();
        e.latency = Some(LoadedLatency {
            run: crate::network::ProbeRunId(8),
            host: "demo.test".into(),
            timeline: Default::default(),
            phases: [
                (SpeedPhase::IdleBaseline, PhaseCoverage::Insufficient),
                (SpeedPhase::Download, PhaseCoverage::Partial),
                (SpeedPhase::Upload, PhaseCoverage::Cancelled),
            ]
            .into_iter()
            .map(|(phase, coverage)| PhaseLatency {
                phase,
                coverage,
                stats: crate::network::stats::LatencyStats {
                    p50_ms: Some(34.5),
                    replies: 3,
                    ..Default::default()
                },
            })
            .collect(),
            download_delta_ms: None,
            upload_delta_ms: None,
        });
        a.history.push(e);
        let frame = render_to_string(&a, 80, 24);
        for w in [
            "idle too few replies",
            "download 34.5 ms n=3 partial",
            "upload cancelled",
            "recovery not measured",
        ] {
            assert!(frame.contains(w), "{w} {frame}")
        }
        let (id, _, _) = a.start_speed_test();
        for i in 1..=310 {
            // 5 Mbit/s: 156,250 bytes every 250 ms.
            a.on_speed_progress_at(
                id,
                crate::speedtest::SpeedProgress {
                    phase: crate::speedtest::Phase::Download,
                    bytes: i * 156_250,
                    rate_bps: 5e6,
                },
                i * 250,
            );
            a.net.log(i, format!("synthetic {i}"))
        }
        assert_eq!(a.net.rates.len(), 256);
        assert_eq!(a.net.events.len(), 128);
        let frame = render_to_string(&a, 120, 40);
        assert!(
            frame.contains("MEASUREMENT · DOWNLOAD · live") && frame.contains("now 5.0"),
            "{frame}"
        );
    }

    #[test]
    fn net_frame_native_and_legacy() {
        let mut a = fixture_app();
        a.select_tab(Tab::Network);
        let mut e = crate::history::Entry::blank();
        e.ping_loaded_ms = Some(42.5);
        e.download_bps = 92e6;
        e.upload_bps = 12e6;
        a.history = vec![e; 15];
        for (w, h) in [(80, 24), (100, 30), (120, 40), (160, 45), (200, 55)] {
            for (page, words) in [
                (0, vec!["RTT P50", "LAST 15 MIN", "STATE", "Saved test"]),
                (
                    2,
                    vec![
                        "MEASUREMENT",
                        "SAVED TESTS",
                        "legacy loaded",
                        "42.5 ms, download",
                    ],
                ),
                (
                    3,
                    // The tree below 120 columns, the layered map from there.
                    if w >= 120 {
                        vec![
                            "Topology",
                            "This host",
                            "host tables not read",
                            "RADIO",
                            "OPERATOR",
                            "[?]",
                        ]
                    } else {
                        vec![
                            "Topology",
                            "This host",
                            "host tables not read",
                            "Mobile radio",
                            "Operator",
                            "[unverified]",
                        ]
                    },
                ),
                (
                    5,
                    vec!["TARGETS", "LOCAL AND ROUTER", "Router API", "ACTIVITY"],
                ),
            ] {
                a.net.page = page;
                let frame = render_to_string(&a, w, h);
                for word in words {
                    assert!(frame.contains(word), "{word} {w}\n{frame}");
                }
                assert!(!frame.contains("Download loaded 42") && !frame.contains("download 42.5"));
                assert!(a.net.active().next().is_none());
            }
        }
    }

    /// A frame drawn before the first sample names what it is doing instead of
    /// drawing a zero. `snap == None` is the boot frame, and the router has not
    /// said anything yet.
    #[test]
    fn the_boot_frame_shows_a_collecting_marker() {
        let mut app = boot_app();
        app.tab = crate::app::Tab::Clients;
        let frame = render_to_string(&app, 120, 34);
        assert!(
            frame.contains("collecting the first sample"),
            "the boot frame must say it is collecting: {frame}"
        );
    }

    /// Nothing has arrived, so no field may carry a number: a lone dash is the
    /// only honest value in the panel.
    #[test]
    fn an_empty_field_is_a_dash_not_a_fabricated_value() {
        let mut app = boot_app();
        app.tab = crate::app::Tab::Clients;
        let frame = render_to_string(&app, 120, 34);
        let rows: Vec<&str> = frame.lines().collect();
        let top = rows
            .iter()
            .position(|r| r.contains("DEVICES"))
            .expect("the clients panel is named");
        let body: Vec<&str> = rows[top + 1..]
            .iter()
            .take_while(|r| !r.trim_start().starts_with('└'))
            .copied()
            .collect();
        assert!(
            body.iter().any(|r| r.contains('-')),
            "an unfilled field shows a dash: {frame}"
        );
        assert!(
            body.iter().all(|r| !r.chars().any(|c| c.is_ascii_digit())),
            "no field may carry a number before the first sample: {frame}"
        );
    }

    fn boot_app() -> App {
        App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            2000,
        )
    }

    #[test]
    fn the_signal_graphs_keep_their_vertical_range() {
        // The scale of a band is the range its reads cover, widened to a
        // floor span, so a flat line sits inside a labelled range instead of
        // on an edge that hides it.
        let scale = |app: &App| -> (f64, f64) {
            let text = render_to_string(app, 130, 40);
            let num = |l: &str, key: &str| -> f64 {
                let rest = l.split_once(key).expect("label").1;
                rest.split('┤')
                    .next()
                    .unwrap()
                    .trim()
                    .parse()
                    .expect("scale number")
            };
            let hi = text
                .lines()
                .find(|l| l.contains("RSRP") && l.contains('┤'))
                .map(|l| num(l, "RSRP"))
                .expect("RSRP top label");
            let lo = text
                .lines()
                .find(|l| l.contains("│ dBm") && l.contains('┤'))
                .map(|l| num(l, "dBm"))
                .expect("RSRP bottom label");
            (lo, hi)
        };
        for read in [-140.0, -92.0] {
            let mut app = fixture_app();
            app.tab = crate::app::Tab::Signal;
            app.radio_rsrp_series(2000, &[read; 60]);
            let (lo, hi) = scale(&app);
            assert!(lo < read && read < hi, "{read} sits inside {lo}..{hi}");
            assert!(
                hi - lo >= 8.0,
                "a flat RSRP keeps an 8 dB range: {lo}..{hi}"
            );
        }
    }

    #[test]
    fn dashboard_renders_expected_fields() {
        let app = fixture_app();
        // 120 columns is where the bar still prints full titles; below the
        // measured threshold it abbreviates, so a title check reads here.
        let text = render_to_string(&app, 120, 34);
        assert!(text.contains("routwatch"), "header missing\n{text}");
        assert!(text.contains("RSRP"));
        assert!(text.contains("-95"), "frozen fixture shows RSRP -95");
        assert!(text.contains("B1"));
        assert!(text.contains("Test Net"));
        assert!(text.contains("CLIENTS") || text.contains("Dashboard"));
    }

    #[test]
    fn every_tab_renders_without_panic() {
        let mut app = fixture_app();
        for tab in Tab::ALL {
            app.tab = tab;
            let text = render_to_string(&app, 120, 34);
            assert!(text.contains("routwatch"), "header missing on {:?}", tab);
            assert!(
                text.to_lowercase().contains(&tab.title().to_lowercase()),
                "tab title missing on {:?}",
                tab
            );
        }
    }

    #[test]
    fn the_too_small_screen_names_the_numbers_it_needs() {
        let app = fixture_app();
        let text = render_to_string(&app, 20, 5);
        assert!(text.contains("too small"), "no verdict line\n{text}");
        assert!(text.contains("Needed"), "no requirement line\n{text}");
        assert!(text.contains("24"), "width requirement missing\n{text}");
        assert!(text.contains("24x6"), "requirement missing\n{text}");
    }

    #[test]
    fn the_feed_names_its_pause_state() {
        let mut app = fixture_app();
        app.event_log.clear();
        app.events_open = true;
        app.log(crate::app::LogLevel::Info, "scan started".to_string());
        let live = render_to_string(&app, 100, 30);
        assert!(live.contains("following"), "a live feed says so:\n{live}");
        app.events_paused = true;
        let held = render_to_string(&app, 100, 30);
        assert!(held.contains("paused"), "a held feed says paused:\n{held}");
        assert!(held.contains("1 events"), "the count is missing:\n{held}");
    }

    #[test]
    fn the_feed_marks_the_line_it_is_reading() {
        let mut app = fixture_app();
        app.event_log.clear();
        app.events_open = true;
        app.events_paused = true;
        for i in 0..5 {
            app.log(crate::app::LogLevel::Info, format!("line {i}"));
        }
        // Newest first: line 4, line 3, line 2 … Reading two lines back starts
        // the window on line 2, with the cursor on that row.
        app.event_select(2);
        let text = render_to_string(&app, 100, 30);
        let rows: Vec<&str> = text.lines().filter(|line| line.contains("line ")).collect();
        assert!(rows[0].contains('›'), "no cursor mark: {:?}", rows[0]);
        assert!(
            rows[0].contains("line 2"),
            "wrong line selected: {:?}",
            rows[0]
        );
        assert!(
            rows[1].contains("line 1"),
            "order is not newest-first: {rows:?}"
        );

        // Following shows the newest line at the top of the window.
        app.events_paused = false;
        app.events_back = 0;
        let text = render_to_string(&app, 100, 30);
        let first = text
            .lines()
            .find(|line| line.contains("line "))
            .unwrap_or_default();
        assert!(
            first.contains("line 4"),
            "newest line not on top: {first:?}"
        );
    }

    #[test]
    fn the_feed_fits_a_forty_column_terminal() {
        let mut app = fixture_app();
        app.events_open = true;
        app.log(
            crate::app::LogLevel::Warn,
            "a line long enough that it must be clipped by the window".to_string(),
        );
        let text = render_to_string(&app, 40, 20);
        for line in text.lines() {
            assert!(
                line.chars().count() <= 40,
                "the feed overflowed 40 columns: {line:?}"
            );
        }
        assert!(text.contains("events"), "the feed did not render:\n{text}");
    }

    /// The feed is the detail view of the log: every other panel may cut a row,
    /// this one wrapped nothing and clipped at the box border with no ellipsis
    /// at all, so the tail of a refusal was lost in silence.
    #[test]
    fn the_feed_wraps_a_long_entry_instead_of_clipping_it() {
        let mut app = fixture_app();
        app.events_open = true;
        app.log(
            crate::app::LogLevel::Error,
            "write refused by the router: band lock rejected while the session \
             was still authenticating"
                .to_string(),
        );
        let text = render_to_string(&app, 100, 30);
        assert!(
            text.contains("authenticating"),
            "the box clipped the tail\n{text}"
        );
        let rows = text
            .lines()
            .filter(|l| l.contains("write refused") || l.contains("authenticating"))
            .count();
        assert!(rows >= 2, "the entry takes the rows it needs\n{text}");
    }

    /// The window is counted in rendered rows, not in entries: a wrap that
    /// forgot that pushed the footer and its keys off the bottom edge.
    #[test]
    fn the_feed_keeps_its_footer_when_an_entry_wraps() {
        let mut app = fixture_app();
        app.events_open = true;
        for i in 0..12 {
            app.log(
                crate::app::LogLevel::Warn,
                format!(
                    "entry {i}: a verdict far wider than the feed box will ever \
                     be, so every row of it has to be accounted for"
                ),
            );
        }
        let text = render_to_string(&app, 100, 30);
        assert!(text.contains("i close"), "the footer lost its keys\n{text}");
        assert!(
            text.contains("› "),
            "the cursor sits on the first row of the selected entry\n{text}"
        );
    }

    /// The box exists to answer every row cut anywhere else, so the whole
    /// message is on screen, with the level and the age of the entry above it.
    #[test]
    fn the_detail_box_prints_the_whole_message() {
        let mut app = fixture_app();
        app.events_open = true;
        app.detail_open = true;
        app.log(
            crate::app::LogLevel::Error,
            "write refused by the router: band lock B1+B3+B7 rejected at the \
             second attempt because the modem reported error 100006 while the \
             session was still authenticating"
                .to_string(),
        );
        let text = render_to_string(&app, 120, 36);
        assert!(text.contains("┌ EVENT"), "the box is drawn\n{text}");
        assert!(text.contains("error · +"), "the level and the age\n{text}");
        for word in ["write refused", "100006", "authenticating"] {
            assert!(text.contains(word), "the box lost {word}\n{text}");
        }
        // Nothing in the box is cut: the ellipsis belongs to the rows behind it.
        let rows: Vec<&str> = text
            .lines()
            .filter(|l| l.contains("100006") || l.contains("authenticating"))
            .collect();
        for row in &rows {
            assert!(!row.contains('…'), "the box cut a row: {row}");
        }
    }

    /// The box is a layer over the feed: closing it returns to the feed, not to
    /// the tab behind both of them.
    #[test]
    fn the_detail_box_returns_to_the_feed() {
        let mut app = fixture_app();
        app.events_open = true;
        app.detail_open = true;
        app.log(crate::app::LogLevel::Warn, "a verdict".to_string());
        let open = render_to_string(&app, 120, 36);
        assert!(open.contains("enter or esc back to the feed"), "{open}");
        app.detail_open = false;
        let feed = render_to_string(&app, 120, 36);
        assert!(!feed.contains("┌ EVENT "), "the box is gone\n{feed}");
        assert!(feed.contains("i close"), "the feed is still open\n{feed}");
    }

    #[test]
    fn a_short_terminal_drops_the_tab_bar_and_keeps_the_status_line() {
        let app = fixture_app();
        let text = render_to_string(&app, 100, 9);
        assert!(!text.contains("Bands"), "tab bar should be gone:\n{text}");
        assert!(text.contains("q quit"), "status line must survive:\n{text}");
    }

    #[test]
    fn a_tall_terminal_keeps_the_tab_bar() {
        let app = fixture_app();
        let text = render_to_string(&app, 100, 24);
        assert!(text.contains("Bands"), "tab bar missing at 100x24:\n{text}");
    }

    /// Every section, at the smallest supported sizes: nothing may panic, and
    /// the keys must stay on screen in all of them.
    #[test]
    fn every_section_survives_the_smallest_supported_size() {
        let mut app = fixture_app();
        for (w, h) in [(24, 6), (40, 10), (50, 45)] {
            for tab in Tab::ALL {
                app.select_tab(tab);
                let text = render_to_string(&app, w, h);
                assert!(
                    text.contains("q quit") || text.contains("Tab"),
                    "{tab:?} at {w}x{h} lost its key hints:\n{text}"
                );
            }
        }
    }

    /// Landscape, portrait, small, medium and large: the chrome must survive and
    /// nothing may panic or lose its last line.
    #[test]
    fn the_frame_survives_the_sizes_it_claims_to_support() {
        let app = fixture_app();
        for (w, h) in [
            (24, 6),
            (40, 10),
            (50, 45),
            (60, 20),
            (80, 24),
            (120, 40),
            (160, 24),
            (200, 60),
        ] {
            let text = render_to_string(&app, w, h);
            let lines: Vec<&str> = text.lines().collect();
            assert_eq!(lines.len(), h as usize, "{w}x{h} lost rows");
            assert!(
                text.contains("q quit"),
                "{w}x{h} lost the status line:\n{text}"
            );
            assert!(
                text.chars()
                    .any(|c| c == '│' || c == '─' || c.is_alphanumeric()),
                "{w}x{h} rendered nothing"
            );
        }
    }

    #[test]
    fn views_and_small_sizes_render() {
        let mut app = fixture_app();
        for view in [View::Full, View::Lite, View::Dense] {
            app.view = view;
            let text = render_to_string(&app, 80, 24);
            assert!(!text.trim().is_empty(), "{:?} rendered empty", view);
        }
        app.view = View::Full;
        let tiny = render_to_string(&app, 20, 5);
        assert!(tiny.contains("too small"));
    }

    #[test]
    fn bands_tab_shows_selection_and_mask() {
        let mut app = fixture_app();
        app.tab = Tab::Bands;
        app.bands_supported = vec![1, 3, 5, 8, 20];
        app.bands_selected = vec![1, 3, 5];
        let text = render_to_string(&app, 100, 22);
        assert!(
            text.contains("[B1]"),
            "selected band must be bracketed\n{text}"
        );
        assert!(text.contains("→ 0x15"), "mask preview missing\n{text}");
        assert!(text.contains("4G only") || text.contains("Auto"));
    }

    #[test]
    fn bands_grid_columns_line_up_across_classes() {
        let mut app = fixture_app();
        app.select_tab(Tab::Bands);
        app.bands_supported = vec![1, 3, 5, 8, 20, 28, 32, 34, 39, 41];
        app.bands_selected = vec![1, 20];
        let text = render_to_string(&app, 120, 40);
        let label_w = crate::ui::tabs::BANDS_LABEL_W;
        let row = |label: &str| -> Vec<char> {
            text.lines()
                .find(|l| l.starts_with(&format!("│ {label:<label_w$} ")))
                .unwrap_or_else(|| panic!("no {label} row\n{text}"))
                .chars()
                .collect()
        };
        let band = row("band");
        // A band token starts at its bracket, or at its B when unbracketed.
        let starts: Vec<usize> = (1..band.len())
            .filter(|i| band[*i] == '[' || (band[*i] == 'B' && band[*i - 1] == ' '))
            .collect();
        assert_eq!(starts.len(), 10, "one column per band: {band:?}");
        // Every mark of every source row sits under the start of its band.
        for label in ["supported", "allowed", "draft", "seen", "serving"] {
            let marks: Vec<usize> = row(label)
                .iter()
                .enumerate()
                .skip(label_w + 2)
                .filter(|(_, c)| !matches!(**c, ' ' | '│' | 'C'))
                .map(|(i, _)| i)
                .collect();
            assert_eq!(
                marks, starts,
                "the {label} row is off the band grid\n{text}"
            );
        }
    }

    #[test]
    fn confirm_modal_renders_and_cancels() {
        let mut app = fixture_app();
        app.tab = Tab::Bands;
        app.bands_supported = vec![1, 3];
        app.bands_selected = vec![1, 3];
        assert!(app.begin_confirm());
        let text = render_to_string(&app, 100, 26);
        assert!(text.contains("apply bands?"), "modal title missing\n{text}");
        assert!(text.contains("y confirm"));
        assert!(text.contains("offline"), "link-drop warning missing");
        app.cancel_confirm();
        assert!(matches!(app.write, crate::write::WriteState::Idle));
    }

    #[test]
    fn the_undo_review_names_both_masks() {
        let mut app = fixture_app();
        app.tab = Tab::Bands;
        let payload = crate::router::bands::BandPayload {
            network_mode: "03".into(),
            network_band: "5".into(),
            lte_band: "5".into(),
            network_option: None,
        };
        let intent = crate::write::WriteIntent::ApplyBands {
            mode: "03".into(),
            bands: vec![1, 3],
            mask: "5".into(),
            option: None,
        };
        app.stage_undo_write(payload, intent);
        let text = render_to_string(&app, 100, 30);
        assert!(
            text.contains("restore bands?"),
            "review title missing\n{text}"
        );
        assert!(
            text.contains("mask now     0x88080095"),
            "current mask missing\n{text}"
        );
        assert!(
            text.contains("mask back    0x5"),
            "restored mask missing\n{text}"
        );
        let change = text
            .lines()
            .find(|l| l.contains("change "))
            .unwrap_or_else(|| panic!("change row missing\n{text}"));
        assert!(change.contains("-B5") && change.contains("-B8"), "{change}");
        assert!(!change.contains("+B"), "nothing is added back: {change}");
        assert!(text.contains("y confirm"), "the review asks for y\n{text}");
    }

    #[test]
    fn the_header_names_the_session_state_not_only_the_age() {
        let mut app = fixture_app();
        app.session = crate::app::SessionState::Restarting;
        let text = render_to_string(&app, 120, 30);
        let head = text.lines().next().unwrap_or_default();
        assert!(
            head.to_lowercase().contains("restarting"),
            "header says nothing about the state: {head}"
        );
        assert!(text.contains("q quit"), "keys stay in the status line");
    }

    #[test]
    fn a_paused_session_says_paused_in_the_header() {
        let mut app = fixture_app();
        app.paused = true;
        let text = render_to_string(&app, 120, 30);
        let head = text.lines().next().unwrap_or_default();
        assert!(head.contains("paused"), "header hid the pause: {head}");
    }

    #[test]
    fn the_header_keeps_the_state_when_the_line_is_short() {
        let mut app = fixture_app();
        app.session = crate::app::SessionState::Recovering {
            attempt: 3,
            wait_s: 8,
        };
        let text = render_to_string(&app, 60, 20);
        let head = text.lines().next().unwrap_or_default();
        assert!(
            head.contains("recovering #3"),
            "state was dropped before the clock: {head}"
        );
        assert!(!head.contains("poll"), "poll should yield first: {head}");
    }

    #[test]
    fn a_running_scan_shows_its_phase_and_count_in_the_header() {
        use crate::headless::{Phase, PhaseState};
        let mut app = fixture_app();
        for phase in Phase::ALL.iter().take(4) {
            app.on_phase(*phase, PhaseState::Done);
        }
        app.on_phase(Phase::Device, PhaseState::Running);
        let text = render_to_string(&app, 120, 30);
        let head = text.lines().next().unwrap_or_default();
        assert!(head.contains("device"), "phase missing from header: {head}");
        assert!(head.contains("4/10"), "count missing from header: {head}");
        assert!(
            head.contains('✓'),
            "no tick for the finished phases: {head}"
        );
    }

    #[test]
    fn a_running_scan_fits_the_header_at_eighty_columns() {
        use crate::headless::{Phase, PhaseState};
        let mut app = fixture_app();
        app.session = crate::app::SessionState::Live;
        for phase in Phase::ALL.iter().take(5) {
            app.on_phase(*phase, PhaseState::Done);
        }
        app.on_phase(Phase::Clients, PhaseState::Running);
        let text = render_to_string(&app, 80, 30);
        let head = text.lines().next().unwrap_or_default();
        assert!(head.contains("clients"), "phase lost at 80 cols: {head}");
        assert!(head.contains("5/10"), "count lost at 80 cols: {head}");
        let state_at = head.find('●').expect("state marker");
        assert!(state_at > 0, "state lost at 80 cols: {head}");
        assert_eq!(
            head[..state_at].chars().last(),
            Some(' '),
            "left and right ran into each other: {head}"
        );
    }

    #[test]
    fn a_short_dashboard_keeps_sinr_before_rsrq() {
        let mut app = fixture_app();
        app.tab = Tab::Dashboard;
        // METRICS lists SINR before RSRQ, and 80x24 keeps the whole table.
        let text = render_to_string(&app, 80, 24);
        let at = |m: &str| {
            text.lines()
                .position(|l| l.contains(&format!("   {m} ")))
                .unwrap_or_else(|| panic!("{m} row at 80x24:\n{text}"))
        };
        assert!(at("SINR") < at("RSRQ"), "{text}");
        // The signal map, given fewer rows than it wants, gives up RSRQ before
        // SINR at every height.
        let mut seen_short = false;
        for h in 3u16..=crate::ui::dash::MAP_ROWS {
            let backend = TestBackend::new(80, h);
            let mut terminal = Terminal::new(backend).expect("test terminal");
            terminal
                .draw(|f| {
                    crate::ui::dash::signal_map(
                        f,
                        f.area(),
                        &app,
                        crate::ui::dash::Mode { stats: false },
                    )
                })
                .expect("draw map");
            let buf = terminal.backend().buffer();
            let rows: Vec<String> = (0..h)
                .map(|y| (0..80).map(|x| buf[(x, y)].symbol()).collect())
                .collect();
            let has = |m: &str| rows.iter().any(|r| r.contains(&format!("▍{m}")));
            assert!(!has("RSRQ") || has("SINR"), "{h} rows: {rows:#?}");
            seen_short |= has("SINR") && !has("RSRQ");
        }
        assert!(seen_short, "some short map keeps SINR alone of the two");
    }

    #[test]
    fn a_short_dashboard_keeps_its_core_panels() {
        let mut app = fixture_app();
        let mut snap = crate::model::Snapshot::default();
        snap.signal.rsrp_dbm = Some(-95.0);
        app.snap = Some(snap);
        let text = render_to_string(&app, 100, 24);
        // A short terminal keeps the table, the devices and the log; the
        // optional panels go first, and none is drawn cut.
        for title in ["METRICS ·", "DEVICES ·", "EVENTS / ERRORS"] {
            assert!(text.contains(title), "{title} disappeared: {text}");
        }
        let tops = text.matches('┌').count() + text.matches('┏').count();
        let bottoms = text.matches('└').count() + text.matches('┗').count();
        assert_eq!(tops, bottoms, "every panel closes: {text}");
        assert!(
            text.contains("no device in the lists the router sent"),
            "{text}"
        );
    }

    #[test]
    fn the_header_shows_an_age_per_tier() {
        use crate::worker::Tier;
        let mut app = fixture_app();
        let now = std::time::Instant::now();
        app.stamps.set(Tier::Radio, now);
        app.stamps
            .set(Tier::Clients, now - std::time::Duration::from_secs(12));
        app.stamps
            .set(Tier::Static, now - std::time::Duration::from_secs(41));
        let text = render_to_string(&app, 140, 30);
        let head = text.lines().next().unwrap_or_default();
        assert!(head.contains("signal "), "no radio age: {head}");
        assert!(head.contains("clients 12s"), "no clients age: {head}");
        assert!(head.contains("device 41s"), "no device age: {head}");
    }

    #[test]
    fn an_idle_header_says_nothing_about_phases() {
        let app = fixture_app();
        let head = render_to_string(&app, 120, 30);
        let head = head.lines().next().unwrap_or_default();
        assert!(!head.contains("/10"), "idle header shows a scan: {head}");
    }

    #[test]
    fn the_status_line_drops_the_session_and_names_the_section() {
        let app = fixture_app();
        let text = render_to_string(&app, 120, 30);
        let status = text.lines().last().unwrap_or_default();
        assert!(status.contains("Dash"), "section missing: {status}");
        assert!(
            !status.contains("connecting") && !status.contains("live"),
            "session state duplicated in the status bar: {status}"
        );
    }

    #[test]
    fn the_status_line_offers_the_revert_while_the_window_is_open() {
        let mut app = fixture_app();
        app.select_tab(Tab::Bands);
        assert_eq!(
            app.watch_line(),
            None,
            "no window before an apply lands: the row must stay as it was"
        );
        let plain = render_to_string(&app, 120, 34);
        assert!(!plain.contains("u reverts"), "{plain}");

        app.watch_until = Some(std::time::Instant::now() + std::time::Duration::from_secs(180));
        let text = render_to_string(&app, 120, 34);
        assert!(text.contains("watching "), "{text}");
        assert!(text.contains("u reverts"), "{text}");
        let status = text.lines().last().unwrap_or_default();
        assert!(
            status.contains("u reverts"),
            "the offer belongs in the status bar: {status}"
        );
        assert!(
            status.contains("q quit"),
            "keys are not displaced: {status}"
        );
    }

    #[test]
    fn the_settings_overlay_names_the_report_mode() {
        let mut app = fixture_app();
        app.settings_open = true;
        let text = render_to_string(&app, 100, 30);
        assert!(text.contains("Report"), "no report row\n{text}");
        assert!(text.contains("redacted"), "mode not named\n{text}");
        app.report_identity = true;
        let full = render_to_string(&app, 100, 30);
        assert!(full.contains("full"));
    }

    #[test]
    fn the_report_key_leaves_the_bar_but_sms_keeps_e_for_extras() {
        use crate::app::Tab;
        assert!(!Tab::Dashboard.hints().contains("e report"));
        assert!(!Tab::Bands.hints().contains("e report"));
        assert!(Tab::Sms.hints().contains("R inbox"));
        assert!(Tab::Device.hints().contains("R extras"));
    }

    #[test]
    fn the_confirm_modal_shows_the_after_state_and_the_outage() {
        let mut app = fixture_app();
        app.tab = Tab::Bands;
        app.bands_selected = vec![1, 3];
        assert!(app.begin_confirm());
        let text = render_to_string(&app, 100, 30);
        assert!(text.contains("bands after"), "no after-state\n{text}");
        assert!(
            text.contains("B1,B3"),
            "after-state is not the selection\n{text}"
        );
        assert!(text.contains("offline"), "outage line missing\n{text}");
    }

    #[test]
    fn busy_write_swallows_further_edits() {
        let mut app = fixture_app();
        app.bands_supported = vec![1, 3];
        app.bands_selected = vec![1];
        app.settle_write(crate::write::WriteState::Pending {
            intent: app.band_intent(),
            since: std::time::Instant::now(),
        });
        assert!(app.write.is_busy());
        app.band_toggle();
        assert_eq!(
            app.bands_selected,
            vec![1],
            "toggle must be ignored while writing"
        );
        assert!(!app.begin_confirm(), "a second confirm must be refused");
    }

    #[test]
    fn traffic_tab_names_the_resolver_in_one_row() {
        let mut app = fixture_app();
        app.tab = Tab::Traffic;
        for (w, h) in [(100, 26), (100, 20)] {
            let text = render_to_string(&app, w, h);
            let rows: Vec<&str> = text
                .lines()
                .filter(|l| l.contains("203.0.113.53"))
                .collect();
            assert_eq!(rows.len(), 1, "{w}x{h}: one resolver row\n{text}");
            assert!(rows[0].contains("dns"), "{}", rows[0]);
            assert!(rows[0].contains("tab 8 writes it"), "{}", rows[0]);
            assert!(!text.contains("┌ DNS"), "{w}x{h}: no DNS panel\n{text}");
            // The write is the DNS tab's: the row says so and the bar has no key for it.
            assert!(!text.contains("d edit DNS"), "{w}x{h}: the key moved");
        }
    }

    #[test]
    fn the_cell_panel_names_bandwidth_not_bands() {
        let mut app = fixture_app();
        app.tab = Tab::Network;
        app.net.classic = true;
        let text = render_to_string(&app, 120, 36);
        let row = text
            .lines()
            .find(|l| l.contains("20MHz"))
            .unwrap_or_else(|| panic!("the CELL panel shows the bandwidth:\n{text}"));
        assert!(row.contains("bandwidth"), "{row}");
        assert!(!row.contains("bands "), "{row}");
    }

    #[test]
    fn network_tab_renders_ping_panel_and_result() {
        let mut app = fixture_app();
        app.tab = Tab::Network;
        app.net.classic = true;
        let text = render_to_string(&app, 100, 26);
        assert!(text.contains("TEST · this host"));
        assert!(text.contains("no test yet"));

        let run = app.ping_runs.begin();
        app.set_ping(
            run,
            crate::worker::PingOutcome {
                host: "1.1.1.1".into(),
                sent: 3,
                received: 3,
                loss_pct: 0,
                avg_ms: Some(12.4),
                ok: true,
                detail: "3/3 replies · 0% loss".into(),
            },
        );
        let text = render_to_string(&app, 100, 26);
        assert!(text.contains("1.1.1.1"));
        assert!(text.contains("12.4 ms"));
        assert!(text.contains("3/3 replies"));
    }

    #[test]
    fn clients_tab_shows_sort_key() {
        let mut app = fixture_app();
        app.tab = Tab::Clients;
        let text = render_to_string(&app, 100, 20);
        assert!(text.contains("sort name"));
        app.sort_next();
        let text = render_to_string(&app, 100, 20);
        assert!(text.contains("sort ip"));
    }

    /// An unread list is not an empty one: a fact nobody measured must not
    /// look like a measurement.
    #[test]
    fn clients_tab_says_when_the_firmware_hides_the_list() {
        let mut app = fixture_app();
        app.tab = Tab::Clients;
        let snap = app.snap.as_mut().expect("fixture snapshot");
        snap.clients.clear();
        snap.unsupported = vec!["clients".into()];

        let text = render_to_string(&app, 100, 20);
        assert!(
            text.contains("Wi-Fi not exposed by this firmware"),
            "the reason is missing:\n{text}"
        );
        assert!(
            !text.contains("Wi-Fi 0"),
            "an unmeasured list is still counted as zero:\n{text}"
        );

        // The plain empty case keeps its own wording: no hosts is not a refusal.
        app.snap.as_mut().expect("fixture").unsupported.clear();
        let text = render_to_string(&app, 100, 20);
        assert!(text.contains("Wi-Fi 0 (5 GHz 0"), "{text}");
        assert!(!text.contains("not exposed by this firmware"), "{text}");
        let snap = app.snap.as_mut().expect("fixture");
        snap.wired_hosts = Some(Vec::new());
        let text = render_to_string(&app, 100, 20);
        assert!(
            text.contains("no device in the lists the router sent"),
            "{text}"
        );
    }

    #[test]
    fn the_clients_tab_lists_wired_hosts_after_wifi() {
        let mut app = fixture_app();
        app.tab = Tab::Clients;
        let text = render_to_string(&app, 120, 36);
        assert!(
            text.contains("Wi-Fi 3 (5 GHz 2 · 2.4 GHz 1) · LAN 2"),
            "{text}"
        );
        let wifi = text
            .find("living-room-tv")
            .unwrap_or_else(|| panic!("{text}"));
        let wired = text.find("nas-box").unwrap_or_else(|| panic!("{text}"));
        assert!(
            wifi < wired,
            "the cable rows follow the Wi-Fi rows:\n{text}"
        );
        let below = &text[wired..];
        for cell in ["desk-pc", "1000 Mb/s", "static", "DHCP"] {
            assert!(text.contains(cell), "{cell}:\n{text}");
        }
        assert!(below.lines().next().unwrap_or("").contains("LAN"), "{text}");
        // At 80 columns the address source stays in the table.
        let text = render_to_string(&app, 80, 24);
        for cell in ["conn/addr", "static", "DHCP"] {
            assert!(text.contains(cell), "{cell} cut at 80x24:\n{text}");
        }
    }

    #[test]
    fn wired_hosts_render_when_the_host_list_is_refused() {
        let mut app = fixture_app();
        app.tab = Tab::Clients;
        let snap = app.snap.as_mut().expect("fixture snapshot");
        snap.clients.clear();
        snap.unsupported = vec!["clients".into()];
        let text = render_to_string(&app, 120, 36);
        assert!(
            text.contains("Wi-Fi not exposed by this firmware"),
            "{text}"
        );
        assert!(
            text.contains("nas-box"),
            "the cable list is its own read:\n{text}"
        );

        // The other way round: the Wi-Fi rows stay when the cable list is refused.
        let mut app = fixture_app();
        app.tab = Tab::Clients;
        let snap = app.snap.as_mut().expect("fixture snapshot");
        snap.wired_hosts = None;
        snap.unsupported = vec!["wired".into()];
        let text = render_to_string(&app, 120, 36);
        assert!(text.contains("Wi-Fi 3"), "{text}");
        assert!(text.contains("living-room-tv"), "{text}");
        assert!(text.contains("LAN not exposed by this firmware"), "{text}");
    }

    #[test]
    fn dns_tab_lists_presets_and_current_state() {
        let mut app = fixture_app();
        app.tab = Tab::Dns;
        let text = render_to_string(&app, 100, 28);
        assert!(
            text.contains("Automatic (DHCP)"),
            "preset list missing\n{text}"
        );
        assert!(text.contains("Cloudflare") && text.contains("1.1.1.1 / 1.0.0.1"));
        assert!(text.contains("Custom"), "custom row missing\n{text}");
        assert!(text.contains("type any two IPv4 servers"));
        assert!(text.contains("current"), "current DNS row missing");
        assert!(text.contains("verified by reading dhcp/settings back"));

        app.dns_preset = 2;
        let text = render_to_string(&app, 100, 28);
        assert!(text.contains("Google"));
    }

    #[test]
    fn input_line_replaces_the_status_bar() {
        let mut app = fixture_app();
        app.open_input(crate::app::InputKind::Dns);
        let text = render_to_string(&app, 100, 24);
        assert!(
            text.contains("dns primary,secondary"),
            "prompt label missing\n{text}"
        );
        assert!(text.contains("Enter confirm"));
        assert!(
            !text.contains("q quit"),
            "status bar must yield to the prompt"
        );
    }

    #[test]
    fn sms_tab_states_the_blocker_honestly() {
        let mut app = fixture_app();
        app.tab = Tab::Sms;
        let text = render_to_string(&app, 100, 26);
        assert!(text.contains("STORAGE"), "\n{text}");
        assert!(text.contains("press R to read the inbox"));

        app.on_extras(crate::model::DeviceExtras {
            sms_error: Some("request rejected by the firmware (100005)".into()),
            ..Default::default()
        });
        let text = render_to_string(&app, 100, 26);
        assert!(
            text.contains("blocked: request rejected by the firmware (100005)"),
            "\n{text}"
        );
        assert!(text.contains("192.168.8.1"));
        assert!(
            !text.contains("inbox is empty"),
            "must never pretend it is empty"
        );
    }

    #[test]
    fn device_tab_shows_extras_and_event_log() {
        let mut app = fixture_app();
        app.tab = Tab::Device;
        app.on_extras(crate::model::DeviceExtras {
            pin: Some(crate::model::PinStatus {
                sim_state: Some("257".into()),
                pin_state: Some("258".into()),
                pin_retries: Some("3".into()),
                puk_retries: Some("10".into()),
            }),
            mobile_data: Some(true),
            ..Default::default()
        });
        app.log(crate::app::LogLevel::Info, "session live · Test Net · LTE");
        let text = render_to_string(&app, 100, 30);
        assert!(text.contains("EVENTS"), "event log panel missing\n{text}");
        assert!(text.contains("session live"));
        assert!(text.contains("mobile") && text.contains("data on"));
        assert!(text.contains("state ready (257)"));
    }

    /// Rows at the bottom of each box that hold nothing, per box in `frame`:
    /// `(title row, column, blank rows above the bottom border)`.
    fn trailing_blank_rows(frame: &str) -> Vec<(usize, usize, usize)> {
        let rows: Vec<Vec<char>> = frame.lines().map(|l| l.chars().collect()).collect();
        let mut out = Vec::new();
        for (y, row) in rows.iter().enumerate() {
            for (x, &c) in row.iter().enumerate() {
                if c != '┌' {
                    continue;
                }
                let Some(right) = (x + 1..row.len()).find(|&i| row[i] == '┐') else {
                    continue;
                };
                let Some(bottom) = (y + 1..rows.len()).find(|&j| rows[j].get(x) == Some(&'└'))
                else {
                    continue;
                };
                let blank = (y + 1..bottom)
                    .rev()
                    .take_while(|&j| {
                        rows[j]
                            .get(x + 1..right)
                            .is_some_and(|cells| cells.iter().all(|c| *c == ' '))
                    })
                    .count();
                out.push((y, x, blank));
            }
        }
        out
    }

    /// A tall pane leaves its surplus unpainted under the boxes instead of
    /// stretching a box around nothing: one closing blank row is a margin, more
    /// is a box drawn around space. The panels of one DNS row end together, so
    /// there the fullest box of each row answers for its neighbours.
    #[test]
    fn tall_tabs_end_on_their_content() {
        let extras: crate::model::DeviceExtras =
            serde_json::from_str(include_str!("../../fixtures/sample-extras.json"))
                .expect("fixture extras");
        let mut app = fixture_app();
        app.on_extras(extras);
        app.log(crate::app::LogLevel::Info, "inbox: 3 messages");
        app.log(crate::app::LogLevel::Info, "session live · Test Net · LTE");
        for tab in [Tab::Clients, Tab::Device, Tab::Dns, Tab::Network] {
            app.tab = tab;
            for (w, h) in [(120, 36), (120, 48)] {
                let frame = render_to_string(&app, w, h);
                let mut boxes = trailing_blank_rows(&frame);
                assert!(!boxes.is_empty(), "{tab:?} {w}x{h} drew no box:\n{frame}");
                if tab == Tab::Dns {
                    boxes.sort_by_key(|(y, _, blank)| (*y, *blank));
                    boxes.dedup_by_key(|(y, _, _)| *y);
                }
                for (y, x, blank) in boxes {
                    assert!(
                        blank <= 1,
                        "{tab:?} {w}x{h}: the box at row {y}, column {x} ends on {blank} blank rows:\n{frame}"
                    );
                }
            }
        }
    }

    fn wifi_extras() -> crate::model::DeviceExtras {
        crate::model::DeviceExtras {
            wifi_radios: vec![
                crate::model::WifiSwitch {
                    index: "0".into(),
                    id: "InternetGatewayDevice.X_Config.Wifi.Radio.1.".into(),
                    enabled: Some(true),
                },
                crate::model::WifiSwitch {
                    index: "1".into(),
                    id: "InternetGatewayDevice.X_Config.Wifi.Radio.2.".into(),
                    enabled: Some(false),
                },
            ],
            cell_lock: Some(false),
            ..Default::default()
        }
    }

    #[test]
    fn the_device_tab_lists_the_radios() {
        let mut app = fixture_app();
        app.tab = Tab::Device;
        app.allow_write = true;
        app.on_extras(wifi_extras());
        let text = render_to_string(&app, 120, 30);
        assert!(text.contains("radio 0 on  (f switches)"), "{text}");
        assert!(text.contains("radio 1 off  (F switches)"), "{text}");
        assert!(text.contains("off on this firmware"), "{text}");
        app.on_extras(crate::model::DeviceExtras::default());
        let text = render_to_string(&app, 120, 30);
        assert!(
            !text.contains("cell lock"),
            "an unanswered flag draws nothing\n{text}"
        );
    }

    #[test]
    fn the_align_tab_names_the_cell_lock_state() {
        let mut app = fixture_app();
        app.tab = Tab::Align;
        let before = render_to_string(&app, 120, 40);
        assert!(!before.contains("cell lock"), "{before}");
        app.on_extras(wifi_extras());
        let text = render_to_string(&app, 120, 40);
        assert!(
            text.contains("cell lock: not offered by this firmware"),
            "{text}"
        );
    }

    #[test]
    fn settings_overlay_renders() {
        let mut app = fixture_app();
        app.settings_open = true;
        let text = render_to_string(&app, 100, 28);
        assert!(text.contains("Settings"));
        assert!(text.contains("Save writes it to the config file"));
        assert!(text.contains("no router setting is changed here"));
    }

    #[test]
    fn all_three_signal_graphs_paint_with_history() {
        let mut app = fixture_app();
        app.tab = Tab::Signal;
        // 60 samples a second apart so each series has a visible trace: the
        // graphs draw on the time a read was taken.
        for i in 0..60 {
            app.net.replay_frame(1_000_000 + i, None);
            let mut snap = app.snap.clone().unwrap();
            snap.signal.rsrp_dbm = Some(-100.0 + (i % 20) as f32);
            snap.signal.rsrq_db = Some(-15.0 + (i % 8) as f32);
            snap.signal.sinr_db = Some(2.0 + (i % 15) as f32);
            app.on_snapshot(snap, 1);
        }
        let text = render_to_string(&app, 120, 34);
        for label in ["RSRP", "RSRQ", "SINR"] {
            assert!(text.contains(label), "{label} label missing");
        }
        let graph_block = text
            .split("RF HISTORY")
            .nth(1)
            .and_then(|rest| rest.split("RF CONTEXT").next())
            .expect("history panel missing");
        let painted = graph_block.chars().filter(|c| eighths(*c)).count();
        println!("painted blocks in the history: {painted}");
        println!("{graph_block}");
        assert!(painted > 30, "expected three traces, painted={painted}");
    }

    #[test]
    fn signal_tab_draws_design_a_in_full_but_yields_to_other_views() {
        let mut app = fixture_app();
        app.tab = Tab::Signal;

        app.view = View::Full;
        let full = render_to_string(&app, 120, 32);
        assert!(full.contains("SINR · now"), "\n{full}");
        assert!(full.contains("RF HISTORY"), "\n{full}");

        // Light and dense views must be able to take the screen over, otherwise
        // `v` looks dead while tab 9 is open.
        app.view = View::Lite;
        let lite = render_to_string(&app, 120, 32);
        assert!(
            !lite.contains("RF HISTORY"),
            "lite must replace the dashboard\n{lite}"
        );
        assert_ne!(lite, full);

        app.view = View::Dense;
        let dense = render_to_string(&app, 120, 32);
        assert!(
            !dense.contains("RF HISTORY"),
            "dense must replace the dashboard"
        );
        assert_ne!(dense, lite);
    }

    #[test]
    fn gauges_view_is_left_by_choosing_a_section() {
        let mut app = fixture_app();
        app.view = View::Gauges;
        app.tab = Tab::Bands;
        let gauges = render_to_string(&app, 120, 30);
        assert!(
            gauges.contains("SIGNAL · 4G"),
            "the gauges view owns the body"
        );

        app.select_tab(Tab::Traffic);
        assert_eq!(
            app.view,
            View::Full,
            "a section must escape the gauges view"
        );
        let traffic = render_to_string(&app, 120, 30);
        assert!(!traffic.contains("SIGNAL GRAPHS"), "\n{traffic}");
        assert_ne!(gauges, traffic);
    }

    #[test]
    fn gauges_view_renders_wide_and_compact() {
        let mut app = fixture_app();
        app.view = View::Gauges;
        let wide = render_to_string(&app, 120, 34);
        assert!(wide.contains("SIGNAL · 4G"), "\n{wide}");
        assert!(wide.contains("RSRP") && wide.contains("RSRQ") && wide.contains("SINR"));
        assert!(wide.contains("SPEED"));
        assert!(wide.contains("SIGNAL GRAPHS"));

        let compact = render_to_string(&app, 80, 24);
        assert!(compact.contains("SIGNAL"), "\n{compact}");
        assert!(!compact.trim().is_empty());
    }

    #[test]
    fn gauges_view_switches_to_bars_without_nr_metrics() {
        let mut app = fixture_app();
        app.view = View::Gauges;
        if let Some(s) = app.snap.as_mut() {
            s.connection.endc = true;
            s.connection.nr_bars = 4;
        }
        let text = render_to_string(&app, 120, 34);
        assert!(text.contains("5G NR (bars)"), "\n{text}");
        assert!(text.contains("the firmware sends the nr fields empty"));
        assert!(text.contains("4/5"));
    }

    fn fixture_5g_app() -> App {
        let snap: crate::model::Snapshot =
            serde_json::from_str(include_str!("../../fixtures/sample-snapshot-5g.json"))
                .expect("5g fixture");
        let mut app = fixture_app();
        app.on_snapshot(snap, 0);
        app.view = View::Gauges;
        app
    }

    #[test]
    fn the_link_phy_panel_shows_both_legs() {
        let app = fixture_5g_app();
        let text = render_to_string(&app, 120, 40);
        // The aux line of the base frame already holds `BLER 0.0%`, so only the
        // text after the panel title counts. The grid pads its columns, so the
        // runs of spaces collapse before the checks.
        let (_, phy) = text
            .split_once("LINK · PHY")
            .unwrap_or_else(|| panic!("no LINK · PHY panel\n{text}"));
        let phy = collapse(phy);
        for want in ["PUSCH 2 dBm", "PUCCH 1 dBm", "BLER 0.0%", "rank 4"] {
            assert!(phy.contains(want), "{want} missing from the panel\n{text}");
        }
        for (w, h) in [(120, 18), (80, 24)] {
            let small = render_to_string(&app, w, h);
            assert!(
                !small.contains("LINK · PHY"),
                "the graphs keep their rows at {w}x{h}\n{small}"
            );
        }
    }

    /// Text with every run of whitespace folded to one space.
    fn collapse(text: &str) -> String {
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// The rows inside the LINK · PHY panel: after its title row, before its
    /// closing corner. Empty when the frame has no such panel.
    fn phy_rows(text: &str) -> Vec<String> {
        text.lines()
            .skip_while(|l| !l.contains("LINK · PHY"))
            .skip(1)
            .take_while(|l| !l.starts_with('└'))
            .map(str::to_string)
            .collect()
    }

    /// Every bar on the PHY rows as (start column, length).
    fn phy_bar_runs(rows: &[String]) -> Vec<(usize, usize)> {
        let mut runs = Vec::new();
        for row in rows {
            let mut start = None;
            for (i, c) in row.chars().chain([' ']).enumerate() {
                match (matches!(c, '▄' | '▁'), start) {
                    (true, None) => start = Some(i),
                    (false, Some(s)) => {
                        runs.push((s, i - s));
                        start = None;
                    }
                    _ => {}
                }
            }
        }
        runs
    }

    /// One bar width for the whole panel and two columns of bars, so the
    /// eye reads every value against the same scale.
    #[test]
    fn link_phy_bars_share_one_column_and_width() {
        let mut lte = fixture_app();
        lte.view = View::Gauges;
        // LTE: MCS UL 30 is outside the index domain and draws no bar.
        // 5G: five LTE bars and four NR bars (BLER has no domain).
        for (app, want) in [(lte, 4usize), (fixture_5g_app(), 9)] {
            let text = render_to_string(&app, 120, 40);
            let runs = phy_bar_runs(&phy_rows(&text));
            assert_eq!(runs.len(), want, "bar count\n{text}");
            let widths: std::collections::BTreeSet<usize> = runs.iter().map(|r| r.1).collect();
            assert_eq!(widths.len(), 1, "one bar width: {runs:?}\n{text}");
            let starts: std::collections::BTreeSet<usize> = runs.iter().map(|r| r.0).collect();
            assert_eq!(starts.len(), 2, "two bar columns: {runs:?}\n{text}");
        }
    }

    /// Guards the bar colours stated in docs/limits.md. In NSA each row holds
    /// one kind in both legs: `MCS DL` an index, `PUSCH` beside NR `TX` a power.
    #[test]
    fn link_phy_bars_take_their_kind_colour() {
        let app = fixture_5g_app();
        let (w, h) = (120, 40);
        let buf = buffer_of(&app, w, h);
        let cells = |needle: &str, glyph: &str| -> Vec<ratatui::style::Style> {
            let y = row_with(&buf, w, h, needle);
            (0..w)
                .map(|x| &buf[(x, y)])
                .filter(|c| c.symbol() == glyph)
                .map(|c| c.style())
                .collect()
        };
        let t = &app.theme;
        let index = cells("MCS DL 27/13", "▄");
        assert!(!index.is_empty(), "the MCS DL row carries no bar");
        assert!(index.iter().all(|s| s.fg == Some(t.accent)), "{index:?}");
        let power = cells("PUSCH", "▄");
        assert!(!power.is_empty(), "the PUSCH row carries no bar");
        assert!(power.iter().all(|s| s.fg == Some(t.value)), "{power:?}");
        let floor = cells("PUSCH", "▁");
        assert!(!floor.is_empty(), "the PUSCH row carries no floor");
        assert!(floor.iter().all(|s| s.fg == Some(t.dim)), "{floor:?}");
        let text = render_to_string(&app, w, h);
        let rows = phy_rows(&text);
        assert!(!rows.is_empty(), "no LINK · PHY panel\n{text}");
        assert!(
            rows.iter().all(|r| !r.contains(['█', '░'])),
            "a full block or shade inside LINK · PHY\n{text}"
        );
    }

    #[test]
    fn nsa_link_phy_takes_a_row_per_metric() {
        let app = fixture_5g_app();
        let text = render_to_string(&app, 120, 40);
        let rows = phy_rows(&text);
        assert_eq!(rows.len(), 6, "a heading and five metrics\n{text}");
        let phy = collapse(&rows.join("\n"));
        for want in [
            "MCS DL 27/13",
            "MCS UL 3",
            "CQI 14",
            "PUSCH 2 dBm",
            "PUCCH 1 dBm",
            "MCS DL 28",
            "MCS UL 12",
            "CQI 10",
            "TX -25 dBm",
            "BLER 0.0%",
            "rank 4",
        ] {
            assert!(phy.contains(want), "{want} missing\n{text}");
        }
        // The two extra rows come out of the graphs, which still draw every
        // series at the smallest height that holds them.
        let short = render_to_string(&app, 120, 32);
        assert_eq!(phy_rows(&short).len(), 6, "\n{short}");
        let (_, graphs) = short
            .split_once("SIGNAL GRAPHS")
            .unwrap_or_else(|| panic!("no graphs\n{short}"));
        for label in ["RSRP", "RSRQ", "SINR"] {
            assert!(graphs.contains(label), "{label} missing at 120x32\n{short}");
        }
    }

    #[test]
    fn nsa_link_phy_falls_back_to_lte_when_short() {
        let app = fixture_5g_app();
        for (w, h, both) in [
            (120, 31, false),
            (120, 32, true),
            (79, 40, true),
            (78, 40, false),
        ] {
            let text = render_to_string(&app, w, h);
            let phy = collapse(&phy_rows(&text).join("\n"));
            assert!(
                phy.contains("PUSCH"),
                "the LTE leg stays at {w}x{h}\n{text}"
            );
            assert_eq!(phy.contains("NR · N41"), both, "NR leg at {w}x{h}\n{text}");
            assert_eq!(phy.contains("BLER"), both, "NR rows at {w}x{h}\n{text}");
        }
    }

    #[test]
    fn nsa_gauges_show_both_legs_side_by_side() {
        let app = fixture_5g_app();
        let text = render_to_string(&app, 120, 40);
        assert!(text.contains("SIGNAL · 5G NR"), "\n{text}");
        assert!(
            text.contains("RSSI"),
            "the LTE anchor keeps its gauges\n{text}"
        );
        assert!(text.contains("NR · N41 · 2644 MHz"), "\n{text}");
        let rsrp = text
            .lines()
            .find(|l| l.contains("│RSRP"))
            .unwrap_or_else(|| panic!("no RSRP gauge row\n{text}"));
        let runs = ruler_runs(rsrp);
        assert_eq!(runs.len(), 2, "one ruler per leg: {rsrp}");
        assert_eq!(runs[0], runs[1], "the legs split the panel evenly: {rsrp}");
        let narrow = render_to_string(&app, 100, 40);
        assert!(
            !narrow.contains("RSSI"),
            "100 columns keep the single NR leg\n{narrow}"
        );
    }

    /// Lengths of the gauge rulers on one rendered row, left to right.
    fn ruler_runs(line: &str) -> Vec<usize> {
        let mut runs = Vec::new();
        let mut cur = 0usize;
        for c in line.chars() {
            if matches!(c, '█' | '┊' | '░') {
                cur += 1;
            } else if cur > 0 {
                runs.push(cur);
                cur = 0;
            }
        }
        if cur > 0 {
            runs.push(cur);
        }
        runs
    }

    /// With the NR bars and no other NR field the right half would hold one
    /// line, so the LTE gauges take the whole panel and the bars ride on the
    /// LTE heading.
    #[test]
    fn the_bars_state_gives_the_lte_gauges_the_full_width() {
        let rsrp_runs = |bars: u8| {
            let mut app = fixture_app();
            app.view = View::Gauges;
            if let Some(s) = app.snap.as_mut() {
                s.connection.endc = bars > 0;
                s.connection.nr_bars = bars;
            }
            let text = render_to_string(&app, 120, 34);
            let row = text
                .lines()
                .find(|l| l.contains("│RSRP"))
                .unwrap_or_else(|| panic!("no RSRP gauge row\n{text}"))
                .to_string();
            (ruler_runs(&row), text)
        };
        let (bars, text) = rsrp_runs(4);
        let (single, lte) = rsrp_runs(0);
        assert!(
            lte.contains("SIGNAL · 4G"),
            "the reference is the LTE panel\n{lte}"
        );
        assert_eq!(bars.len(), 1, "one leg in the bars state\n{text}");
        assert_eq!(bars, single, "the same ruler as the LTE-only panel\n{text}");
        let heading = text
            .lines()
            .find(|l| l.contains("LTE · B1"))
            .unwrap_or_else(|| panic!("no LTE heading\n{text}"));
        assert!(
            heading.contains("4/5"),
            "the bars share the heading: {heading}"
        );
    }

    #[test]
    fn the_bars_panel_keeps_the_lte_gauges() {
        let mut app = fixture_app();
        app.view = View::Gauges;
        if let Some(s) = app.snap.as_mut() {
            s.connection.endc = true;
            s.connection.nr_bars = 4;
        }
        let text = render_to_string(&app, 120, 34);
        for want in ["RSSI", "4/5", "the firmware sends the nr fields empty"] {
            assert!(text.contains(want), "{want} missing\n{text}");
        }
    }

    /// The aux line must wrap to the panel width instead of being clipped by
    /// the non-wrapping paragraph.
    #[test]
    fn nr_aux_lines_wrap_to_width() {
        let nr = crate::model::Nr {
            earfcn: Some("DL:528980 UL:528980".into()),
            dl_bw: Some("90MHz".into()),
            ul_bw: Some("90MHz".into()),
            rank: Some(4),
            bler_pct: Some(0.0),
            cqi: Some(10),
            txpower_dbm: Some(-25.0),
            ..Default::default()
        };
        let wide = crate::ui::tabs::nr_aux_lines(&nr, 200);
        assert_eq!(wide.len(), 1, "one line when it fits");
        let narrow = crate::ui::tabs::nr_aux_lines(&nr, 40);
        assert!(narrow.len() > 1, "wraps when it does not fit");
        assert!(
            narrow.iter().all(|l| l.chars().count() <= 40),
            "no line exceeds the width: {narrow:?}"
        );
        assert_eq!(
            crate::ui::tabs::nr_aux_lines(&crate::model::Nr::default(), 80).len(),
            0,
            "nothing to show when the firmware sent no aux field"
        );
        assert_eq!(
            crate::ui::tabs::nr_aux_lines_head(&crate::model::Nr::default(), 80, "still reports")
                .len(),
            0,
            "a lead-in with nothing after it must not draw a bare word"
        );
    }

    /// The bars panel names the NR fields this firmware does send instead of
    /// dropping them: a unit can report an ARFCN while leaving RSRP empty.
    #[test]
    fn bars_panel_names_the_nr_fields_it_did_get() {
        let mut app = fixture_app();
        app.view = View::Gauges;
        if let Some(s) = app.snap.as_mut() {
            s.connection.endc = true;
            s.connection.nr_bars = 4;
            s.signal.nr = Some(crate::model::Nr {
                earfcn: Some("DL:528980 UL:528980".into()),
                dl_bw: Some("100MHz".into()),
                rank: Some(4),
                ..Default::default()
            });
        }
        let text = render_to_string(&app, 140, 34);
        assert!(text.contains("still reports"), "\n{text}");
        assert!(text.contains("ARFCN DL:528980 UL:528980"), "\n{text}");
        assert!(text.contains("DL 100 MHz"), "\n{text}");
        assert!(text.contains("rank 4"), "\n{text}");
    }

    #[test]
    fn a_digit_escapes_lite_and_draws_the_section() {
        let mut app = fixture_app();
        app.view = View::Lite;
        let lite = render_to_string(&app, 120, 30);
        app.select_tab(Tab::Bands);
        let after = render_to_string(&app, 120, 30);
        assert_eq!(app.view, View::Full);
        assert_ne!(lite, after, "the body must change, not just the tab bar");
        assert!(after.contains("SERVING CELL"), "\n{after}");
    }

    #[test]
    fn bands_tab_shows_merge_presets_and_the_merge_line() {
        let mut app = fixture_app();
        app.select_tab(Tab::Bands);
        let text = render_to_string(&app, 120, 30);
        assert!(
            text.contains("= device · nothing to apply"),
            "the proposal must spell the merge and its diff\n{text}"
        );
        app.radio_details = true;
        let text = render_to_string(&app, 120, 30);
        assert!(text.contains("PRESETS"), "preset region missing\n{text}");
        assert!(text.contains("B1+B3"), "ready-made merge missing\n{text}");
        assert!(
            text.contains("s saves the tick set"),
            "the save key must be discoverable\n{text}"
        );

        // an unsupported band in a preset is marked, not hidden
        app.band_presets = vec![crate::config::BandPreset::new(&[1, 3, 66])];
        app.bands_supported = vec![1, 3];
        let text = render_to_string(&app, 120, 30);
        assert!(
            text.contains("B1+B3+B66!"),
            "unsupported preset unmarked\n{text}"
        );
    }

    #[test]
    fn bands_tab_names_the_serving_band_and_the_nr_band() {
        // fixtures/sample-snapshot.json reports band = "B1" and signal.nr = null.
        let mut app = fixture_app();
        app.select_tab(Tab::Bands);
        let text = render_to_string(&app, 100, 30);
        assert!(text.contains("serving"), "no serving label\n{text}");
        assert!(text.contains("B1 LTE"), "serving LTE band missing\n{text}");
        assert!(
            !text.contains("N41"),
            "this firmware reports no NR band, so none may be invented\n{text}"
        );

        // fixtures/sample-snapshot-5g.json is the one that carries NR.
        let snap: crate::model::Snapshot =
            serde_json::from_str(include_str!("../../fixtures/sample-snapshot-5g.json"))
                .expect("5g fixture");
        let mut app5 = fixture_app();
        app5.on_snapshot(snap, 0);
        app5.select_tab(Tab::Bands);
        let text5 = render_to_string(&app5, 100, 30);
        assert!(
            text5.contains("N41 NR"),
            "the NR band the firmware reports must be named\n{text5}"
        );
    }

    #[test]
    fn bands_tab_says_nothing_to_apply_when_the_tick_matches_the_device() {
        let mut app = fixture_app();
        app.select_tab(Tab::Bands);
        let text = render_to_string(&app, 100, 30);
        assert!(
            text.contains("nothing to apply"),
            "an unchanged tick must say so\n{text}"
        );
        assert!(
            text.contains("re-apply"),
            "the re-attach case must stay reachable\n{text}"
        );
    }

    #[test]
    fn bands_tab_names_the_dropped_band_in_the_tick_row() {
        let mut app = fixture_app();
        app.select_tab(Tab::Bands);
        app.bands_selected.retain(|b| *b != 5);
        let text = render_to_string(&app, 100, 30);
        assert!(text.contains("-B5"), "the drop is not named\n{text}");
        assert!(
            text.contains("1 change to apply"),
            "the count is missing\n{text}"
        );
    }

    #[test]
    fn bands_tab_warns_when_a_whole_class_is_dropped() {
        let mut app = fixture_app();
        app.select_tab(Tab::Bands);
        app.bands_selected = vec![1, 3, 32, 34, 39, 7, 38, 40, 41, 42, 43];
        let text = render_to_string(&app, 100, 30);
        assert!(
            text.contains("no low band ticked"),
            "silent class loss\n{text}"
        );
        assert!(
            text.contains("B5"),
            "the warning must name the bands\n{text}"
        );
    }

    #[test]
    fn bands_tab_never_drops_a_band_it_cannot_classify() {
        let mut app = fixture_app();
        app.select_tab(Tab::Bands);
        // B66 has a class (mid), B99 has none: both must be drawn, and the
        // denominator must count every band the device listed.
        app.bands_supported = vec![1, 3, 66, 99];
        app.bands_selected = vec![1];
        let text = render_to_string(&app, 100, 30);
        assert!(
            text.contains("B66") && text.contains("B99"),
            "a band must never fall off the grid\n{text}"
        );
        assert!(
            text.contains("other"),
            "the unknown class needs a row\n{text}"
        );
        assert!(
            text.contains("1 of 4"),
            "the denominator must count every band\n{text}"
        );
    }

    #[test]
    fn bands_presets_are_numbered_and_keep_the_missing_mark() {
        let mut app = fixture_app();
        app.select_tab(Tab::Bands);
        app.radio_details = true;
        app.band_presets = vec![
            crate::config::BandPreset::new(&[1, 3]),
            crate::config::BandPreset::new(&[1, 3, 66]),
        ];
        app.bands_supported = vec![1, 3, 5, 20];
        let text = render_to_string(&app, 100, 30);
        assert!(text.contains("1:B1+B3"), "presets are not numbered\n{text}");
        assert!(
            text.contains("2:B1+B3+B66!"),
            "the missing mark moved\n{text}"
        );
    }

    #[test]
    fn bands_panel_keeps_its_deciding_rows_at_sixty_columns() {
        let mut app = fixture_app();
        app.select_tab(Tab::Bands);
        let text = render_to_string(&app, 60, 20);
        // The body is 17 rows here, 15 inside the border. The rows that decide
        // must survive; the ones that explain may not.
        for needle in [
            "now",
            "device now",
            "ticked",
            "low",
            "mid",
            "high",
            "10-30 s offline",
        ] {
            assert!(text.contains(needle), "{needle:?} lost at 60x20\n{text}");
        }
        assert!(
            !text.contains("! = band"),
            "the legend cannot fit at 60x20; if this fails the layout grew\n{text}"
        );
    }

    #[test]
    fn bands_tab_warns_when_the_tick_drops_the_serving_band() {
        let mut app = fixture_app();
        app.select_tab(Tab::Bands);
        let calm = render_to_string(&app, 100, 30);
        assert!(
            !calm.contains("not in the tick set"),
            "no warning while B1 is ticked\n{calm}"
        );
        app.bands_selected.retain(|b| *b != 1);
        let text = render_to_string(&app, 100, 30);
        assert!(
            text.contains("B1 carries the link"),
            "the drop must be named before it costs the link\n{text}"
        );
    }

    #[test]
    fn the_gap_warning_needs_a_real_selection_to_compare() {
        // Before the first snapshot lands, the tick list is empty and the device
        // mask is unknown. Warning there would fire on every start-up.
        let mut app = fixture_app();
        app.select_tab(Tab::Bands);
        app.bands_selected.clear();
        let empty = render_to_string(&app, 100, 30);
        assert!(
            !empty.contains("not in the tick set"),
            "an empty tick list is not a decision\n{empty}"
        );
        if let Some(snap) = app.snap.as_mut() {
            snap.net_mode.lte_band = None;
        }
        let unknown = render_to_string(&app, 100, 30);
        assert!(
            !unknown.contains("not in the tick set"),
            "an unknown device mask cannot be compared\n{unknown}"
        );
    }

    #[test]
    fn bands_tab_shows_the_undo_line_only_after_an_apply() {
        let mut app = fixture_app();
        app.select_tab(Tab::Bands);
        let before = render_to_string(&app, 100, 30);
        assert!(
            !before.contains("back to 0x"),
            "nothing to undo yet\n{before}"
        );

        app.undo_mask = Some(vec![1, 3, 5, 8, 20, 28, 32]);
        let after = render_to_string(&app, 100, 30);
        assert!(after.contains("undo"), "{after}");
        assert!(after.contains("· u"), "the key must be named\n{after}");
    }

    #[test]
    fn bands_tab_names_the_link_details_from_the_snapshot() {
        let mut app = fixture_app();
        app.select_tab(Tab::Bands);
        let text = render_to_string(&app, 100, 30);
        assert!(text.contains("link"), "no link row\n{text}");
        assert!(text.contains("2120 MHz"), "dl_mhz missing\n{text}");
        assert!(text.contains("20MHz"), "bandwidth missing\n{text}");
        assert!(text.contains("TM[4]"), "transmission mode missing\n{text}");
        assert!(text.contains("PCI 481"), "pci missing\n{text}");
        assert!(
            text.contains("EARFCN"),
            "earfcn missing on a wide panel\n{text}"
        );

        // Narrower panel: EARFCN is the first thing to go, and the row still fits.
        let narrow = render_to_string(&app, 80, 24);
        assert!(
            narrow.contains("PCI 481"),
            "the row must survive at 80\n{narrow}"
        );
    }

    #[test]
    fn bands_tab_names_the_secondary_carrier() {
        // fixtures/sample-snapshot.json carries dl_mcs_secondary = 9.
        let mut app = fixture_app();
        app.select_tab(Tab::Bands);
        let text = render_to_string(&app, 100, 30);
        assert!(text.contains("secondary DL carrier"), "{text}");
        assert!(text.contains("MCS 9"), "{text}");

        // No second carrier reported: the row must not invent one.
        let mut quiet = fixture_app();
        if let Some(snap) = quiet.snap.as_mut() {
            snap.signal.dl_mcs_secondary = None;
        }
        quiet.select_tab(Tab::Bands);
        let quiet_text = render_to_string(&quiet, 100, 30);
        assert!(!quiet_text.contains("secondary DL carrier"), "{quiet_text}");
    }

    #[test]
    fn bands_tab_names_the_last_apply_and_the_nr_band() {
        let mut app = fixture_app();
        app.select_tab(Tab::Bands);
        app.last_apply = Some(crate::app::LastApply {
            bands: vec![1, 3, 20],
            mode: "03".into(),
            verdict: "verified · router 100006".into(),
            at: std::time::Instant::now(),
        });
        let text = render_to_string(&app, 100, 30);
        assert!(text.contains("last"), "{text}");
        assert!(
            text.contains("0x80005"),
            "the applied mask must be named\n{text}"
        );
        assert!(
            text.contains("4G only"),
            "the mode is spelled, not a raw code\n{text}"
        );
        assert!(text.contains("router 100006"), "{text}");

        // NR comes only from the 5g fixture.
        let snap: crate::model::Snapshot =
            serde_json::from_str(include_str!("../../fixtures/sample-snapshot-5g.json"))
                .expect("5g");
        let mut app5 = fixture_app();
        app5.on_snapshot(snap, 0);
        app5.select_tab(Tab::Bands);
        let text5 = render_to_string(&app5, 100, 30);
        assert!(text5.contains("N41 serving"), "{text5}");

        // A firmware with no NR band: say so instead of inventing a list.
        let mut plain = fixture_app();
        plain.select_tab(Tab::Bands);
        let quiet = render_to_string(&plain, 100, 30);
        assert!(quiet.contains("no NR band reported"), "{quiet}");
    }

    #[test]
    fn the_fill_rows_stay_off_a_short_panel() {
        let mut app = fixture_app();
        app.select_tab(Tab::Bands);
        app.undo_mask = Some(vec![1, 3]);
        app.last_apply = Some(crate::app::LastApply {
            bands: vec![1, 3],
            mode: "03".into(),
            verdict: "verified".into(),
            at: std::time::Instant::now(),
        });
        // 60x20: the monitor zone goes whole and the write safety keeps the
        // chain, the outage and the keys row, which names the undo target.
        let tiny = render_to_string(&app, 60, 20);
        for gone in [
            "link ",
            "secondary DL carrier",
            "no NR band reported",
            "last ",
        ] {
            assert!(
                !tiny.contains(gone),
                "{gone:?} must not crowd 60x20\n{tiny}"
            );
        }
        for kept in ["VERIFIED", "10-30 s offline", "[a] apply", "undo to 0x5"] {
            assert!(tiny.contains(kept), "{kept:?} lost at 60x20\n{tiny}");
        }
        // 80x24: the monitor is back, the keys row still names the undo
        // target and the last write is the row the short safety gives up.
        let mid = render_to_string(&app, 80, 24);
        assert!(mid.contains("link"), "link shows at 80x24\n{mid}");
        assert!(mid.contains("secondary DL carrier"), "{mid}");
        assert!(mid.contains("no NR band reported"), "{mid}");
        assert!(mid.contains("undo to 0x5"), "{mid}");
        assert!(
            mid.contains("[d] write log"),
            "the log is one key away\n{mid}"
        );
        assert!(!mid.contains("last "), "{mid}");
        // 120x40: every row of the write safety fits.
        let wide = render_to_string(&app, 120, 40);
        for kept in ["back to 0x", "last "] {
            assert!(wide.contains(kept), "{kept:?} lost at 120x40\n{wide}");
        }
    }

    #[test]
    fn a_narrow_panel_truncates_the_long_rows_instead_of_wrapping() {
        // 60x30: narrow but tall, the only shape where the long rows survive and
        // the width is the binding constraint.
        let mut app = fixture_app();
        app.select_tab(Tab::Bands);
        app.bands_selected.retain(|b| *b != 1);
        app.last_apply = Some(crate::app::LastApply {
            bands: vec![1, 3, 20],
            mode: "03".into(),
            verdict: "verified · router 100006".into(),
            at: std::time::Instant::now(),
        });
        let text = render_to_string(&app, 60, 30);
        assert!(text.contains("B1 carries the link"), "{text}");
        let last_line = text
            .lines()
            .find(|l| l.contains("last"))
            .expect("the last row is on screen");
        assert!(
            last_line.contains('…'),
            "a long row is cut, not wrapped: {last_line}"
        );
        assert!(
            text.contains("10-30 s offline"),
            "the action row survives\n{text}"
        );
    }

    /// `--redact` on a preview names the router address as hidden on the status
    /// row of every tab, and the plain frame still names it there.
    #[test]
    fn a_redacted_status_row_never_prints_the_router_address() {
        const ADDR: &str = "10.250.77.31";
        let mut app = fixture_app();
        if let Some(s) = app.snap.as_mut() {
            s.router = ADDR.into();
        }
        for (w, h) in [(120u16, 36u16), (200, 55)] {
            for tab in Tab::ALL {
                app.select_tab(tab);
                app.hide_router = false;
                let plain = render_to_string(&app, w, h);
                let status = plain.lines().last().unwrap_or_default();
                assert!(status.contains(ADDR), "{tab:?} {w}x{h}: {status}");

                app.hide_router = true;
                let masked = render_to_string(&app, w, h);
                let status = masked.lines().last().unwrap_or_default();
                assert!(
                    status.contains("router (hidden)") && !status.contains(ADDR),
                    "{tab:?} {w}x{h}: {status}"
                );
                assert!(!masked.contains(ADDR), "{tab:?} {w}x{h}:\n{masked}");
            }
        }
    }

    /// A redacted preview prints the router address in no row of any tab, in
    /// every view, on every Network page and in classic Network, while the
    /// plain frame still prints it in Network LINK and PATH and in the Dense
    /// CONNECTION line. The panels stay the same: masking must not pass by
    /// dropping the panel that carries the address. The Full Network widths
    /// sweep the band where the shorter stand-in lets PATH take another form.
    #[test]
    fn a_redacted_preview_prints_the_router_address_nowhere() {
        const ADDR: &str = "10.250.77.31";
        let mut app = fixture_app();
        if let Some(s) = app.snap.as_mut() {
            s.router = ADDR.into();
        }
        let mut sizes = vec![(60u16, 20u16), (80, 24), (120, 36), (200, 55)];
        let mut checked = 0;
        let mut seen_plain = std::collections::BTreeSet::new();
        for view in View::ALL {
            for tab in Tab::ALL {
                // `select_tab` leaves the stripped views, so the view is set after it.
                app.select_tab(tab);
                app.view = view;
                let mut layouts = vec![(0, false)];
                if tab == Tab::Network {
                    layouts = (0..crate::network::view::PAGES.len())
                        .map(|p| (p, false))
                        .chain([(0, true)])
                        .collect();
                    if view == View::Full {
                        sizes.extend((56..=140).map(|w| (w, 30)));
                    }
                }
                for &(page, classic) in &layouts {
                    app.net.page = page;
                    app.net.classic = classic;
                    for &(w, h) in &sizes {
                        app.hide_router = false;
                        let plain = render_to_string(&app, w, h);
                        app.hide_router = true;
                        let masked = render_to_string(&app, w, h);
                        let at = format!("{view:?} {tab:?} page {page} classic {classic} {w}x{h}");
                        assert!(!masked.contains(ADDR), "{at}:\n{masked}");
                        assert_eq!(panel_titles(&plain), panel_titles(&masked), "{at}");
                        let body = plain.lines().rev().skip(1).collect::<Vec<_>>().join("\n");
                        if body.contains(ADDR) {
                            seen_plain.extend(
                                body.lines().filter(|l| l.contains(ADDR)).filter_map(|l| {
                                    ["lan ", "CPE"]
                                        .into_iter()
                                        .find(|k| l.contains(k))
                                        .map(|k| format!("{view:?} {k}"))
                                }),
                            );
                        }
                        checked += 1;
                    }
                }
                sizes.truncate(4);
            }
        }
        assert!(checked > 0);
        for want in ["Full lan ", "Full CPE", "Dense lan "] {
            assert!(seen_plain.contains(want), "{want}: {seen_plain:?}");
        }
    }

    #[test]
    fn a_message_that_does_not_fit_takes_the_place_of_the_menu_key() {
        let long = "settings saved to /home/someone/.config/routwatch/config.toml";
        for w in [80u16, 100] {
            for tab in [Tab::Dashboard, Tab::Traffic, Tab::Bands] {
                let mut app = fixture_app();
                app.select_tab(tab);
                app.note(long);
                let text = render_to_string(&app, w, 36);
                let status = text.lines().last().unwrap_or_default();
                // The router facts give way first; where the message is still
                // not whole it takes the place of `: menu`.
                if status.contains(long) {
                    assert!(!status.contains("refresh"), "{tab:?} {w}: {status}");
                } else {
                    assert!(!status.contains(": menu"), "{tab:?} {w}: {status}");
                }
                assert_eq!(status.contains(long), w == 100 && tab != Tab::Bands);
                // Bands also carries its mask, so less of the message fits.
                let shown = if tab == Tab::Bands && w == 80 {
                    "setting"
                } else {
                    "settings saved to /ho"
                };
                assert!(status.contains(shown), "{tab:?} {w}: {status}");
                assert!(
                    status.trim_end().ends_with("q quit · ? help"),
                    "{tab:?} {w}: {status}"
                );
            }
        }
        // A message that fits keeps the menu's key.
        let mut app = fixture_app();
        app.note("saved");
        let text = render_to_string(&app, 80, 36);
        let status = text.lines().last().unwrap_or_default();
        assert!(
            status.contains("saved") && status.contains(": menu · q quit"),
            "{status}"
        );
    }

    #[test]
    fn status_line_carries_the_current_tabs_own_keys() {
        let mut app = fixture_app();
        let cases = [
            (Tab::Bands, "s save"),
            (Tab::Network, "c Classic"),
            (Tab::Clients, "c copy mac"),
            (Tab::Dns, "Enter apply"),
            (Tab::Device, "x dump json"),
            (Tab::Signal, "d details"),
            (Tab::Traffic, "b reset budget"),
        ];
        for (tab, needle) in cases {
            app.select_tab(tab);
            let text = render_to_string(&app, 160, 30);
            let status = text.lines().last().unwrap_or_default();
            assert!(
                status.contains(needle),
                "{tab:?} status bar is missing {needle:?}: {status}"
            );
            assert!(
                status.contains("q quit"),
                "{tab:?}: global keys must survive"
            );
        }
        // At the widths the project screenshots, the Clients line still
        // names every key of its own.
        app.select_tab(Tab::Clients);
        for width in [120u16, 160] {
            let text = render_to_string(&app, width, 36);
            let status = text.lines().last().unwrap_or_default();
            // The tab's own rows; the global keys after them give way first.
            let own = crate::keys::KEY_TABLE.iter().filter(|e| {
                !e.bar.is_empty()
                    && matches!(e.scope, crate::keys::KeyScope::Tabs(ts) if ts.contains(&Tab::Clients))
                    && (e.when)(&app)
            });
            for key in own.map(|e| e.bar) {
                assert!(
                    status.contains(key),
                    "{width} columns drop {key:?}: {status}"
                );
            }
        }

        // The full view's bar ends with the way to the menu, out and the help
        // on every tab; `i events` is the help's, even at 300 columns.
        for tab in Tab::ALL {
            app.select_tab(tab);
            let wide = render_to_string(&app, 300, 36);
            let line = wide.lines().last().unwrap_or_default().trim_end();
            assert!(!line.contains("i events"), "{tab:?}: {line}");
            assert!(
                line.ends_with(": menu · q quit · ? help"),
                "{tab:?}: {line}"
            );
        }

        // A narrow terminal drops keys, never the global ones.
        app.select_tab(Tab::Bands);
        let status = render_to_string(&app, 60, 24)
            .lines()
            .last()
            .unwrap_or_default()
            .to_string();
        assert!(
            status.contains("q quit") && status.contains("? help"),
            "{status}"
        );
        assert!(
            !status.contains("a apply"),
            "hints must yield before globals: {status}"
        );
    }

    #[test]
    fn the_summary_views_do_not_promise_the_details_key() {
        let mut app = fixture_app();
        let status = |app: &App| {
            render_to_string(app, 200, 40)
                .lines()
                .last()
                .unwrap_or_default()
                .to_string()
        };
        for tab in [Tab::Align, Tab::Signal, Tab::Bands] {
            app.select_tab(tab);
            app.view = View::Full;
            let full = status(&app);
            assert!(full.contains("d details"), "{tab:?} full view: {full}");
            for view in [View::Lite, View::Dense, View::Gauges] {
                app.view = view;
                let bar = status(&app);
                assert!(
                    !bar.contains("d details") && bar.contains("q quit"),
                    "{tab:?} {view:?} offers a key that does nothing: {bar}"
                );
            }
            app.view = View::Full;
            app.write = crate::write::WriteState::Confirming(app.band_intent());
            let review = status(&app);
            assert!(
                !review.contains("d details"),
                "{tab:?} under a write review: {review}"
            );
            app.write = crate::write::WriteState::Idle;
        }
    }

    /// A refresh period the config holds by hand reaches every frame
    /// unclamped, so the ages, windows and stale limits derived from it
    /// saturate instead of overflowing (a panic in a debug build).
    #[test]
    fn a_wild_refresh_never_overflows_a_frame() {
        let mut app = fixture_app();
        app.demo_history(480);
        app.refresh_ms = u64::MAX;
        for tab in Tab::ALL {
            app.select_tab(tab);
            for view in [View::Full, View::Lite, View::Dense, View::Gauges] {
                app.view = view;
                assert!(
                    !render_to_string(&app, 120, 40).is_empty(),
                    "{tab:?} {view:?}"
                );
            }
        }
    }

    fn help_frame(w: u16, h: u16, allow_write: bool) -> String {
        let mut app = fixture_app();
        app.allow_write = allow_write;
        app.help = true;
        render_to_string(&app, w, h)
    }

    #[test]
    fn help_uses_the_room_a_wide_terminal_has() {
        // A column must use the width it is given: the short rows are what a
        // narrow column sees, so a needle that only exists in the full text
        // proves the room was used. Each of the two columns at 212 columns has
        // that room; the list is longer than one screen, so the window says so.
        let text = help_frame(212, 68, false);
        for needle in [
            "quit (logs out)",
            "a text field too",
            "0 is the tenth",
            "on the page in view",
        ] {
            assert!(text.contains(needle), "help lost {needle:?}\n{text}");
        }
        assert!(
            text.contains("more rows"),
            "the window must say what it hides\n{text}"
        );
    }

    #[test]
    fn help_falls_back_to_the_short_rows_and_keeps_them_whole() {
        // 60x20: the rows that survive the cut are the global ones, and the
        // three keys the whole change is about must be among them.
        let text = help_frame(60, 20, false);
        for needle in [
            "switch section",
            "this help",
            "event feed",
            "Markdown report",
        ] {
            assert!(text.contains(needle), "short row cut: {needle:?}\n{text}");
        }
    }

    #[test]
    fn help_keeps_quit_and_the_help_key_on_a_short_screen() {
        // 60x20 shows the first window of the list, and the last line counts
        // the rows below it, so the cut is announced instead of the rows
        // vanishing. The count is the list's own, never a hand-written number.
        let mut app = fixture_app();
        app.help = true;
        let text = render_to_string(&app, 60, 20);
        assert!(text.contains("quit"), "the q row must survive\n{text}");
        assert!(text.contains("this help"), "the ? row must survive\n{text}");
        let shown = app.help_cap.get() as usize;
        let keys = crate::ui::help::key_rows().len();
        assert!(
            text.contains(&format!("▼ {} more rows", keys - shown)),
            "the window must count what it hides\n{text}"
        );
        assert!(!text.contains("above"), "nothing is above the top\n{text}");
    }

    #[test]
    fn help_never_draws_a_key_into_its_description() {
        // The key column must hold `8 / j k / Enter` (14 characters), or the
        // keys run straight into the description.
        let text = help_frame(120, 30, false);
        let line = text
            .lines()
            .find(|l| l.contains("j k / ↑ ↓"))
            .expect("the move row");
        let at = line.find("j k / ↑ ↓").expect("keys") + "j k / ↑ ↓".len();
        let after = line[at..].chars().next().expect("padding");
        assert_eq!(after, ' ', "the key column collided: {line}");
    }

    /// The help names the build it belongs to: the key list is the first
    /// place a lost user opens, and the version is read from its top line
    /// rather than from a flag, at the widths where the header drops it.
    #[test]
    fn the_help_title_prints_the_version() {
        let want = format!("v{}", env!("CARGO_PKG_VERSION"));
        for (w, h) in [(60u16, 20u16), (120, 30)] {
            let text = help_frame(w, h, false);
            let top = text
                .lines()
                .find(|l| l.starts_with(" HELP"))
                .expect("the top line of the help")
                .to_string();
            assert!(
                top.contains(&want),
                "the help hid the version at {w}x{h}: {top}"
            );
        }
    }

    #[test]
    fn help_says_what_this_build_can_do() {
        let read_only = help_frame(120, 30, false);
        assert!(read_only.contains("read-only build"), "{read_only}");
        let writable = help_frame(120, 30, true);
        assert!(writable.contains("writes enabled"), "{writable}");
        assert!(
            !writable.contains("read-only build"),
            "a writable build must not claim read-only\n{writable}"
        );
    }

    /// The build is named on the screen: a user reporting a defect reads the
    /// version off the header. A narrow line keeps the brand alone, because the
    /// PLMN and the state word are worth more than the number.
    #[test]
    fn the_header_prints_the_version() {
        let want = format!("v{}", env!("CARGO_PKG_VERSION"));
        let wide = render_to_string(&fixture_app(), 150, 30);
        let head = wide.lines().next().unwrap_or_default();
        assert!(
            head.contains(&want),
            "the version is not in the header: {head}"
        );
        let narrow = render_to_string(&fixture_app(), 60, 20);
        let short = narrow.lines().next().unwrap_or_default();
        assert!(
            !short.contains(&want),
            "a 60 column header spent its room on the version: {short}"
        );
        // The threshold is a boundary, not a direction: one column below it the
        // version is gone, and from it up it is drawn at every width.
        let has = |w: u16| {
            render_to_string(&fixture_app(), w, 20)
                .lines()
                .next()
                .unwrap_or_default()
                .contains(&want)
        };
        let fit = (40..160u16).find(|w| has(*w)).expect("some width names it");
        assert!(!has(fit - 1), "the version appears below its threshold");
        assert!(
            (fit..160).all(has),
            "the version comes and goes above its threshold"
        );
    }

    #[test]
    fn the_header_keeps_the_state_at_twenty_nine_columns() {
        let mut app = fixture_app();
        app.session = crate::app::SessionState::Live;
        let text = render_to_string(&app, 29, 6);
        assert!(
            text.contains("live"),
            "the state fits but was hidden at 29 columns:\n{text}"
        );
    }

    /// A heading owns the rows under it: two headings in a row, a heading last,
    /// or a key row before any heading all say the list was assembled wrong.
    #[test]
    fn every_help_heading_has_a_row_under_it() {
        assert!(
            matches!(
                crate::ui::help::rows().first(),
                Some(crate::ui::help::HelpRow::Heading(_))
            ),
            "the first row must be a heading, not a key outside any section"
        );
        let mut sections = 0;
        let mut rows_under = 0;
        for row in crate::ui::help::rows() {
            match row {
                crate::ui::help::HelpRow::Heading(t) => {
                    assert!(
                        rows_under > 0 || sections == 0,
                        "the section {t:?} has no row under it"
                    );
                    sections += 1;
                    rows_under = 0;
                }
                crate::ui::help::HelpRow::Key(_) => rows_under += 1,
            }
        }
        assert!(sections > 1, "the list must be grouped");
        assert!(rows_under > 0, "the last section has no row under it");
    }

    /// Whether a help frame hides rows: its window line counts them.
    fn hides_rows(text: &str) -> bool {
        text.contains("more rows") || text.contains("more row:") || text.contains("above")
    }

    /// The first height at `w` columns that draws the whole wrapped list.
    fn whole_list_height(w: u16) -> u16 {
        (20..1000u16)
            .find(|h| !hides_rows(&help_frame(w, *h, false)))
            .expect("some height holds the whole list")
    }

    /// At a size that shows the whole list, every heading is drawn, in the data's
    /// order, directly above the keys it names.
    #[test]
    fn the_help_groups_the_keys_under_a_heading() {
        // Wrapping makes the list taller than its source rows, so the whole
        // list needs the drawn height, not the row count. One column, so the
        // order on screen is the order of the list.
        let w = crate::ui::help::TWO_COLUMNS - 1;
        let text = help_frame(w, whole_list_height(w), false);
        let lines: Vec<&str> = text.lines().collect();
        let mut at = 0usize;
        for row in crate::ui::help::rows() {
            if let crate::ui::help::HelpRow::Heading(t) = row {
                let label = format!(" {} ", crate::keys::section_parts(t).0);
                let found = lines
                    .iter()
                    .skip(at)
                    .position(|l| l.starts_with(&label))
                    .unwrap_or_else(|| panic!("the section {t:?} is not drawn\n{text}"));
                at += found + 1;
            }
        }
        let net = lines
            .iter()
            .position(|l| l.starts_with(" NETWORK  4 "))
            .expect("the network section");
        assert!(
            lines[net + 1].contains("speed test through this host"),
            "the row under the network heading must be T: {:?}",
            lines[net + 1]
        );
        // Each Network page has its own section, and the Correlation `m` is in
        // that page's, not folded into one line for the whole tab.
        let corr = lines
            .iter()
            .position(|l| l.contains("NETWORK · CORRELATION"))
            .expect("the Correlation section");
        assert!(
            lines[corr..]
                .iter()
                .take_while(|l| !l.contains("NETWORK · DIAGNOSTICS"))
                .any(|l| l.contains("next metric lane in focus")),
            "the Correlation key `m` has a row of its own\n{text}"
        );
    }

    /// A description that does not fit wraps, it is never cut to an ellipsis.
    /// At 34 columns the help is one column as wide as the body; at the height
    /// that holds the whole wrapped list no line of the help ends cut. The
    /// header, the tab bar and the status row are not the help's.
    #[test]
    fn the_help_never_cuts_a_description_it_can_wrap() {
        let text = help_frame(34, whole_list_height(34), false);
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines.len() > 3);
        for line in &lines[2..lines.len() - 1] {
            assert!(
                !line.contains('…'),
                "a help line was cut, not wrapped: {line:?}"
            );
        }
    }

    /// The height the wrapped list needs, measured from both sides: one row more
    /// fits it, one row less windows it. This is what holds the count in the
    /// panel-height arithmetic.
    #[test]
    fn the_panel_is_tall_enough_for_the_wrapped_list() {
        // The height the whole list needs is the list's own length plus the
        // rows that wrap at this width, so it is measured here rather than
        // written down: what the panel owes the reader is the boundary, that
        // one row less says where the window is instead of dropping rows.
        let fit = whole_list_height(120);
        let short = help_frame(120, fit - 1, false);
        assert!(
            hides_rows(&short),
            "one row less must window the list\n{short}"
        );
    }

    /// The window scrolls instead of hiding rows: it names the lines it shows,
    /// and a section scrolled past is gone from the frame.
    #[test]
    fn the_help_window_scrolls_and_names_the_rows_it_shows() {
        let mut app = fixture_app();
        app.help = true;
        let top = render_to_string(&app, 60, 20);
        assert!(top.contains("GLOBAL KEYS"), "{top}");
        // The renderer tells the keys how many rows one page shows: the key
        // rows drawn in this frame.
        let drawn = crate::ui::help::key_rows()
            .iter()
            .filter(|k| {
                top.lines()
                    .any(|l| l.starts_with(&format!(" {:<12} ", k.keys)))
            })
            .count();
        assert!(app.help_cap.get() > 0);
        assert!(
            usize::from(app.help_cap.get()) <= drawn,
            "the page is the rows drawn: {} of {drawn}",
            app.help_cap.get()
        );
        let last = crate::ui::help::rows()
            .into_iter()
            .rev()
            .find_map(|row| match row {
                crate::ui::help::HelpRow::Heading(h) => Some(h),
                crate::ui::help::HelpRow::Key(_) => None,
            })
            .expect("a last section");
        assert!(
            !top.contains(last),
            "the last section cannot fit in a 16 line window\n{top}"
        );
        app.help_off = u16::MAX;
        let end = render_to_string(&app, 60, 20);
        let (label, _) = crate::keys::section_parts(last);
        assert!(end.contains(label), "{end}");
        assert!(end.contains("rows above"), "{end}");
        assert!(!end.contains("more row"), "{end}");
        assert!(!end.contains("GLOBAL KEYS"), "{end}");
    }

    /// One frame shows one window of the list, so this reads the data: the
    /// sections are named once each and none is blank. What the frame shows of
    /// them is the grouping test's job.
    #[test]
    fn the_help_names_every_section_it_has() {
        let mut app = fixture_app();
        app.help = true;
        let text = render_to_string(&app, 100, 40);
        assert!(text.contains("0..9 / Tab"), "help is stale:\n{text}");
        let mut seen: Vec<&'static str> = Vec::new();
        for row in crate::ui::help::rows() {
            if let crate::ui::help::HelpRow::Heading(t) = row {
                assert!(!t.is_empty(), "a section must be named");
                assert!(!seen.contains(&t), "the section {t:?} is named twice");
                seen.push(t);
            }
        }
        assert!(seen.len() > 1, "the list must be grouped: {seen:?}");
    }

    /// The tab sections follow the tab bar, so `?` on a later tab never opens
    /// above an earlier one, and every tab has a section to open on.
    #[test]
    fn the_help_headings_follow_the_tab_order() {
        let mut last = 0;
        for tab in Tab::ALL {
            let row = crate::ui::help::section_row(tab);
            assert!(row > last, "{tab:?} at row {row} sits above row {last}");
            last = row;
        }
    }

    /// The help takes the body only: the header and the tab bar draw as they
    /// do without it, and the status row names the help's own keys.
    #[test]
    fn the_help_keeps_the_bars_and_fills_the_body() {
        let digits = |l: &str| {
            l.chars()
                .filter(|c| !c.is_ascii_digit())
                .collect::<String>()
        };
        for tab in Tab::ALL {
            let mut app = fixture_app();
            app.tab = tab;
            let closed = render_to_string(&app, 120, 40);
            app.help = true;
            let open = render_to_string(&app, 120, 40);
            let (c, o): (Vec<&str>, Vec<&str>) = (closed.lines().collect(), open.lines().collect());
            assert_eq!(digits(c[0]), digits(o[0]), "{tab:?}: the header moved");
            assert_eq!(c[1], o[1], "{tab:?}: the tab bar moved");
            assert!(o[2].starts_with(" HELP"), "{tab:?}: {}", o[2]);
            let status = o.last().expect("a status row");
            assert!(status.contains("j/k move"), "{tab:?}: {status}");
        }
    }

    /// No help line is cut at 80x24, on any tab, in any palette, ASCII
    /// included; 60x12 still draws the help with a key row and its window line.
    /// Metrics at every size: each entry is reached with the move keys, the
    /// selected entry is on screen, every line of its explanation is reached by
    /// reading on, and no line ends cut, in both glyph sets and every palette.
    #[test]
    fn metrics_reach_every_row_at_five_sizes() {
        use crate::help_metrics::{metric_help, Limits, MetricId};
        let flat = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
        for (w, h) in [(60u16, 12u16), (80, 24), (100, 28), (120, 40), (212, 68)] {
            for (n, name) in crate::theme::names().iter().enumerate() {
                for ascii in [false, true] {
                    let mut app = fixture_app();
                    app.theme = crate::theme::Theme::get(name);
                    if ascii {
                        app.graph = crate::theme::GraphStyle::Ascii;
                    }
                    app.help = true;
                    app.help_part = crate::app::HelpPart::Metrics;
                    app.help_off = 1;
                    let mut seen: Vec<(MetricId, String)> = Vec::new();
                    for _ in 0..400 {
                        let text = render_to_string(&app, w, h);
                        let lines: Vec<&str> = text.lines().collect();
                        let body = &lines[2..lines.len() - 1];
                        for line in body {
                            assert!(!line.contains('…'), "{w}x{h} {name}: cut: {line:?}\n{text}");
                            if ascii {
                                assert!(
                                    !line.contains(['─', '█', '░', '▼', '▲', '┊']),
                                    "{w}x{h} {name}: not ASCII: {line:?}"
                                );
                            }
                        }
                        let id = crate::ui::help::selected_metric(&app).expect("an entry");
                        assert!(
                            body.iter().any(|l| l.contains(&format!(" {} ", id.name()))),
                            "{w}x{h}: {id:?} is not on screen\n{text}"
                        );
                        let col = if w >= crate::ui::help::TWO_COLUMNS {
                            25
                        } else {
                            0
                        };
                        let right: String = body
                            .iter()
                            .map(|l| l.chars().skip(col).collect::<String>())
                            .collect::<Vec<_>>()
                            .join(" ");
                        seen.push((id, flat(&right)));
                        let (off, detail) = (app.help_off, app.help_detail);
                        crate::ui::help::step_selection(&mut app, 1);
                        if (app.help_off, app.help_detail) == (off, detail) {
                            break;
                        }
                    }
                    let reached: Vec<MetricId> = seen.iter().map(|(id, _)| *id).collect();
                    for id in MetricId::ALL {
                        assert!(reached.contains(id), "{w}x{h}: {id:?} never selected");
                    }
                    // The full text check once per size: it reads every field.
                    if n > 0 || ascii {
                        continue;
                    }
                    for id in MetricId::ALL {
                        let all: String = seen
                            .iter()
                            .filter(|(s, _)| s == id)
                            .map(|(_, t)| t.as_str())
                            .collect::<Vec<_>>()
                            .join(" ");
                        let help = metric_help(*id, &Limits::CODE);
                        for field in [&help.measures, &help.read, &help.absent] {
                            for word in field.split_whitespace() {
                                assert!(all.contains(word), "{w}x{h} {id:?}: {word:?} never shown");
                            }
                        }
                        assert!(all.contains(&flat(&help.shown)), "{w}x{h} {id:?}: shown on");
                    }
                }
            }
        }
    }

    /// Put a session on `id`, as the page keys would.
    fn put_on(app: &mut App, id: crate::help_pages::PageId) {
        use crate::help_pages::PageId;
        use crate::network::view::NetworkPage as P;
        match id {
            PageId::Tab(t) => app.select_tab(t),
            PageId::Classic => {
                app.select_tab(Tab::Network);
                app.net.classic = true;
            }
            PageId::Net(p) => {
                app.select_tab(Tab::Network);
                app.net.classic = false;
                app.net.page = p.index();
            }
            PageId::Topo(v) => {
                app.select_tab(Tab::Network);
                app.net.classic = false;
                app.net.page = P::Topology.index();
                app.net.topo.view = v;
            }
        }
    }

    /// No help line is cut anywhere in it, not only at its end: This page of
    /// every page, Metrics and All keys, a window at a time, at every size
    /// below.
    /// The header, the tab bar and the status row are not the help's.
    #[test]
    fn no_help_line_is_cut_anywhere() {
        use crate::app::HelpPart;
        use crate::help_pages::PageId;
        let walk = |app: &mut App, w: u16, h: u16, what: &str| {
            for _ in 0..200 {
                let text = render_to_string(app, w, h);
                let lines: Vec<&str> = text.lines().collect();
                for line in &lines[2..lines.len() - 1] {
                    assert!(!line.contains('…'), "{what} {w}x{h}: cut: {line:?}\n{text}");
                }
                let at = (app.help_off, app.help_detail);
                let page = app.help_cap.get().max(1) as i16;
                crate::ui::help::step_selection(app, page);
                if (app.help_off, app.help_detail) == at {
                    break;
                }
            }
        };
        for (w, h) in [(60u16, 12u16), (80, 24), (100, 28), (120, 40), (212, 68)] {
            for id in PageId::all() {
                let mut app = fixture_app();
                put_on(&mut app, id);
                app.help = true;
                app.help_part = HelpPart::Page;
                walk(&mut app, w, h, &format!("{id:?} This page"));
            }
            for part in [HelpPart::Metrics, HelpPart::Keys] {
                let mut app = fixture_app();
                app.help = true;
                app.help_part = part;
                walk(&mut app, w, h, &format!("{part:?}"));
            }
        }
        // The longest name keeps two spaces before its line.
        let mut app = fixture_app();
        app.select_tab(Tab::Dns);
        app.help = true;
        app.help_part = HelpPart::Page;
        let text = render_to_string(&app, 120, 40);
        assert!(text.contains("repeated name  one name"), "{text}");
    }

    /// A session with every figure the pages draw: the fixture's radio read,
    /// a history behind it, replies on one target and a DNS run.
    fn full_app() -> App {
        use crate::network::ProbeOutcome;
        // A public address, so the DNS page has an outside reading to judge by.
        const OUTSIDE: &str = "9.9.9.9";
        let mut app = fixture_app();
        app.demo_history(240);
        app.net.target(OUTSIDE).unwrap();
        let now = app.net.now();
        for i in 0..40u32 {
            let at = now - u64::from(40 - i) * 1000;
            let mut s = net_sample(
                &app,
                i,
                at,
                ProbeOutcome::Success,
                Some(20.0 + f64::from(i % 7)),
            );
            s.addr = Some(OUTSIDE.into());
            app.net.ingest(s);
        }
        let r = crate::network::dns::sample_report(&[5.0; 10], &[30.0; 10], None);
        app.dns.report = Some((r, now));
        app
    }

    /// Whether `word` stands in `text` as a word of its own, any case.
    fn has_word(text: &str, word: &str) -> bool {
        let (text, word) = (text.to_lowercase(), word.to_lowercase());
        text.match_indices(&word).any(|(i, _)| {
            let before = text[..i].chars().next_back();
            let after = text[i + word.len()..].chars().next();
            !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric)
        })
    }

    /// NUMBERS HERE lists what the page draws, under the word the page uses,
    /// and every figure's "Shown on" names exactly the pages that list it.
    /// Measured at 212x68, where every page draws all it can; the header,
    /// the tab bar, the Network page bar and the status row are skipped, so a
    /// page name or a key hint never counts as the figure.
    #[test]
    fn every_listed_number_is_drawn() {
        use crate::help_metrics::{
            metric_help, name_on, numbers_on, page_label, Limits, MetricGroup, MetricId,
        };
        use crate::help_pages::PageId;
        use crate::network::view::NetworkPage as P;
        for id in PageId::all() {
            let mut app = full_app();
            put_on(&mut app, id);
            let text = render_to_string(&app, 212, 68);
            let lines: Vec<&str> = text.lines().collect();
            let body: String = lines[2..lines.len() - 1]
                .iter()
                .filter(|l| {
                    !P::ALL
                        .iter()
                        .all(|p| l.contains(p.title()) || l.contains(&p.title().to_uppercase()))
                })
                .copied()
                .collect::<Vec<_>>()
                .join("\n");
            for m in numbers_on(id) {
                let word = name_on(*m, id);
                assert!(
                    has_word(&body, word),
                    "{id:?} lists {m:?} as {word:?} and draws none\n{text}"
                );
            }
        }
        for m in MetricId::ALL
            .iter()
            .filter(|m| m.group() != MetricGroup::States)
        {
            let shown = metric_help(*m, &Limits::CODE).shown;
            let named: Vec<&str> = shown.split(", ").collect();
            let want: Vec<String> = PageId::all()
                .into_iter()
                .filter(|p| numbers_on(*p).contains(m))
                .map(|p| match name_on(*m, p) {
                    w if w == m.name() => page_label(p),
                    w => format!("{} (as {w})", page_label(p)),
                })
                .collect();
            assert_eq!(named, want, "{m:?}");
        }
        assert_eq!(
            metric_help(MetricId::P50, &Limits::CODE).shown,
            "Dashboard, Network Overview, Network Latency, Network Speed, \
             Network Topology PATH, Network Diagnostics"
        );
        assert!(metric_help(MetricId::Rtt, &Limits::CODE)
            .shown
            .starts_with("Dashboard (as latency), "));
    }

    /// The other way round: a figure a page draws under its own word is a
    /// figure its NUMBERS HERE lists. Two exceptions: Traffic's p50 and p95
    /// are the router rate's percentiles, which Metrics does not explain (its
    /// P50 and P95 are reply times), and Device names radio fields without
    /// drawing their values.
    #[test]
    fn every_drawn_number_is_listed() {
        use crate::help_metrics::{name_on, numbers_on, MetricGroup, MetricId};
        use crate::help_pages::PageId;
        use crate::network::view::NetworkPage as P;
        let mut drawn_on_bands = Vec::new();
        let mut unlisted = Vec::new();
        for id in PageId::all() {
            let mut app = full_app();
            put_on(&mut app, id);
            let text = render_to_string(&app, 212, 68);
            let lines: Vec<&str> = text.lines().collect();
            let body: String = lines[2..lines.len() - 1]
                .iter()
                .filter(|l| {
                    !P::ALL
                        .iter()
                        .all(|p| l.contains(p.title()) || l.contains(&p.title().to_uppercase()))
                })
                .copied()
                .collect::<Vec<_>>()
                .join("\n");
            for m in MetricId::ALL
                .iter()
                .filter(|m| m.group() != MetricGroup::States)
            {
                let word = name_on(*m, id);
                let rate_percentile =
                    id == PageId::Tab(Tab::Traffic) && matches!(m, MetricId::P50 | MetricId::P95);
                // Device's endpoint table names the fields an endpoint
                // carries (`RSRP, RSRQ, SINR, cell ids`): a name, no value.
                let field_name = id == PageId::Tab(Tab::Device) && m.group() == MetricGroup::Radio;
                if !has_word(&body, word) || rate_percentile || field_name {
                    continue;
                }
                if id == PageId::Tab(Tab::Bands) {
                    drawn_on_bands.push(*m);
                }
                if !numbers_on(id).contains(m) {
                    unlisted.push(format!("{id:?} draws {m:?} as {word:?}"));
                }
            }
        }
        assert!(unlisted.is_empty(), "drawn and not listed: {unlisted:#?}");
        // The session draws the Bands table, so the check above had figures
        // to find there.
        assert!(
            drawn_on_bands.contains(&MetricId::Sinr) && drawn_on_bands.contains(&MetricId::Rsrp),
            "{drawn_on_bands:?}"
        );
    }

    /// Every Network page has a line of its own in NETWORK PAGES.
    #[test]
    fn every_network_page_has_a_brief() {
        for p in crate::help_pages::network_pages() {
            assert!(
                !crate::help_pages::page_brief(p).trim().is_empty(),
                "{p:?} has no brief"
            );
        }
    }

    /// The radio ruler is a scale, not a fill: at most `RULER_CELLS` wide and
    /// one column clear of the right edge, at every size.
    #[test]
    fn the_radio_ruler_stays_narrow() {
        for (w, h) in [(60u16, 12u16), (80, 24), (100, 28), (120, 40), (212, 68)] {
            let mut app = fixture_app();
            app.help = true;
            app.help_part = crate::app::HelpPart::Metrics;
            app.help_off = crate::ui::help::metric_row(crate::help_metrics::MetricId::Rsrp);
            let text = render_to_string(&app, w, h);
            let bar = text
                .lines()
                .find(|l| l.contains(['█', '░']))
                .unwrap_or_else(|| panic!("{w}x{h}: no ruler\n{text}"));
            let cells: Vec<char> = bar.chars().collect();
            let is_bar = |c: &char| ['█', '░', '┊'].contains(c);
            let first = cells.iter().position(is_bar).unwrap();
            let last = cells.iter().rposition(is_bar).unwrap();
            assert!(
                last - first < crate::ui::help::RULER_CELLS,
                "{w}x{h}: {} cells: {bar:?}",
                last - first + 1
            );
            assert!(
                last + 2 <= usize::from(w),
                "{w}x{h}: the ruler meets the edge: {bar:?}"
            );
        }
    }

    /// NETWORK PAGES lists every Network page on each of them and on Classic,
    /// whole at every size below: each name with its whole line, never cut, the
    /// name and its line starting together below two columns, and the page
    /// in view marked in words. The count follows the page list and the
    /// Topology views.
    #[test]
    fn network_pages_list_every_page() {
        use crate::app::HelpPart;
        use crate::help_pages::{network_pages, page_brief, PageId};
        use crate::network::view::{NetworkPage, TopoView};
        use crate::ui::help::{page_blocks, selected_item, step_selection, HelpItem};
        let flat = |s: &str| {
            s.replace(['│', '|'], " ")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        };
        let pages = network_pages();
        assert_eq!(
            pages.len(),
            NetworkPage::ALL.len() - 1 + TopoView::ALL.len()
        );
        let name = |p: PageId| match p {
            PageId::Net(n) => n.title().to_string(),
            PageId::Topo(v) => format!("Topology {}", v.label()),
            _ => unreachable!(),
        };
        let mut froms = pages.clone();
        froms.push(PageId::Classic);
        for (w, h) in [(60u16, 12u16), (80, 24), (100, 28), (120, 40), (212, 68)] {
            for from in &froms {
                let mut app = fixture_app();
                put_on(&mut app, *from);
                app.help = true;
                app.help_part = HelpPart::Page;
                let goto: Vec<(PageId, bool)> = page_blocks(&app)
                    .iter()
                    .flat_map(|b| b.items.iter())
                    .filter_map(|i| match i {
                        HelpItem::Goto { page, here } => Some((*page, *here)),
                        _ => None,
                    })
                    .collect();
                assert_eq!(goto.iter().map(|g| g.0).collect::<Vec<_>>(), pages);
                let marked: Vec<PageId> = goto.iter().filter(|g| g.1).map(|g| g.0).collect();
                let want: Vec<PageId> = pages.iter().copied().filter(|p| p == from).collect();
                assert_eq!(marked, want, "{from:?}: the page in view");
                app.help_off = 0;
                let mut seen = String::new();
                let mut lines_seen: Vec<String> = Vec::new();
                for _ in 0..40 {
                    let text = render_to_string(&app, w, h);
                    let lines: Vec<&str> = text.lines().collect();
                    for line in &lines[2..lines.len() - 1] {
                        assert!(!line.contains('…'), "{w}x{h} {from:?}: cut: {line:?}");
                        let col: String = if w >= crate::ui::help::TWO_COLUMNS {
                            line.chars().take(usize::from((w - 3) / 2)).collect()
                        } else {
                            line.to_string()
                        };
                        seen.push_str(&col);
                        seen.push(' ');
                        lines_seen.push(col);
                    }
                    if !matches!(selected_item(&app), Some(HelpItem::Goto { .. }))
                        && app.help_off > 0
                    {
                        break;
                    }
                    step_selection(&mut app, 1);
                }
                let seen = flat(&seen);
                for (p, here) in &goto {
                    let brief = page_brief(*p);
                    let line = if *here {
                        format!("{} you are here · {brief}", name(*p))
                    } else {
                        format!("{} {brief}", name(*p))
                    };
                    assert!(
                        seen.contains(&line),
                        "{w}x{h} {from:?}: {line:?} not whole in\n{seen}"
                    );
                    if w < crate::ui::help::TWO_COLUMNS {
                        let first = if *here {
                            "you"
                        } else {
                            brief.split(' ').next().unwrap()
                        };
                        assert!(
                            lines_seen
                                .iter()
                                .any(|l| flat(l).contains(&format!("{} {first}", name(*p)))),
                            "{w}x{h} {from:?}: {:?} and its line start apart",
                            name(*p)
                        );
                    }
                }
            }
        }
        // Other tabs carry no such list.
        let mut app = fixture_app();
        app.help = true;
        app.help_part = HelpPart::Page;
        assert!(!render_to_string(&app, 120, 40).contains("NETWORK PAGES"));
    }

    /// A limit reaches the screen: the RSRP explanation prints the bands the
    /// code judges by.
    #[test]
    fn the_metrics_screen_prints_the_code_limits() {
        let mut app = fixture_app();
        app.help = true;
        app.help_part = crate::app::HelpPart::Metrics;
        app.help_off = crate::ui::help::metric_row(crate::help_metrics::MetricId::Rsrp);
        let text = render_to_string(&app, 120, 40);
        for v in [crate::radio::RSRP_GOOD_DBM, crate::radio::RSRP_FAIR_DBM] {
            assert!(text.contains(&format!("from {v:.0} dBm")), "{v}\n{text}");
        }
    }

    /// From two columns every key row prints its full text, wrapped, on both
    /// sections: widening the screen never hides what a narrow one says.
    #[test]
    fn every_full_text_shows_from_100_columns() {
        use crate::app::HelpPart;
        use crate::ui::help::{blocks_for, help_selectable, page_blocks, HelpItem};
        let flat = |s: &str| {
            s.replace(['│', '|'], " ")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        };
        for (w, h) in [(100u16, 28u16), (120, 40), (140, 50)] {
            let cw = ((w - 3) / 2) as usize;
            for part in [HelpPart::Page, HelpPart::Keys] {
                for tab in Tab::ALL {
                    let mut app = fixture_app();
                    app.tab = tab;
                    app.help = true;
                    app.help_part = part;
                    let blocks = match part {
                        HelpPart::Page => page_blocks(&app),
                        _ => blocks_for(false),
                    };
                    let mut seen = String::new();
                    for (i, on) in help_selectable(&blocks).into_iter().enumerate() {
                        if !on {
                            continue;
                        }
                        app.help_off = i as u16;
                        let text = render_to_string(&app, w, h);
                        let lines: Vec<&str> = text.lines().collect();
                        for col in 0..2 {
                            let mut column = String::new();
                            for line in &lines[2..lines.len() - 1] {
                                let cells: Vec<char> = line.chars().collect();
                                let from = (col * (cw + 3)).min(cells.len());
                                let to = (from + cw).min(cells.len());
                                column.extend(&cells[from..to]);
                                column.push(' ');
                            }
                            seen.push_str(&flat(&column));
                            seen.push_str(" ¶ ");
                        }
                    }
                    for b in &blocks {
                        for item in &b.items {
                            if let HelpItem::Key { keys, full, .. } = item {
                                assert!(
                                    seen.contains(&flat(full)),
                                    "{w}x{h} {part:?} {tab:?}: {keys} lost {full:?}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    /// The help's status row starts with the way out and the sections, so an
    /// 80 column screen shows both on every tab.
    #[test]
    fn the_help_close_keys_fit_80_columns() {
        for tab in Tab::ALL {
            let mut app = fixture_app();
            app.tab = tab;
            app.help = true;
            let text = render_to_string(&app, 80, 24);
            let status = text.lines().last().unwrap_or_default();
            for want in ["? or Esc close", "←/→ section"] {
                assert!(status.contains(want), "{tab:?}: {want} missing: {status:?}");
            }
        }
    }

    #[test]
    fn the_help_fits_80x24_and_draws_at_60x12() {
        for name in crate::theme::names() {
            for ascii in [false, true] {
                for tab in Tab::ALL {
                    let mut app = fixture_app();
                    app.theme = crate::theme::Theme::get(name);
                    if ascii {
                        app.graph = crate::theme::GraphStyle::Ascii;
                    }
                    app.tab = tab;
                    app.help = true;
                    let text = render_to_string(&app, 80, 24);
                    let lines: Vec<&str> = text.lines().collect();
                    for line in &lines[2..lines.len() - 1] {
                        assert!(
                            !line.contains('…'),
                            "{name} {tab:?}: cut at 80x24: {line:?}"
                        );
                        if ascii {
                            assert!(
                                !line.contains('─') && !line.contains('▼') && !line.contains('▲'),
                                "{name} {tab:?}: not ASCII: {line:?}"
                            );
                        }
                    }
                }
            }
        }
        let mut app = fixture_app();
        app.help = true;
        let small = render_to_string(&app, 60, 12);
        assert!(small.contains(" HELP"), "{small}");
        assert!(small.contains("quit"), "{small}");
        assert!(small.contains("more rows"), "{small}");
        // This page of every page, both glyph sets, and at 60x12 too.
        use crate::help_pages::PageId;
        use crate::network::view::NetworkPage as P;
        for id in PageId::all() {
            for ascii in [false, true] {
                let mut app = fixture_app();
                if ascii {
                    app.graph = crate::theme::GraphStyle::Ascii;
                }
                match id {
                    PageId::Tab(t) => app.tab = t,
                    PageId::Classic => {
                        app.tab = Tab::Network;
                        app.net.classic = true;
                    }
                    PageId::Net(p) => {
                        app.tab = Tab::Network;
                        app.net.page = P::ALL.iter().position(|x| *x == p).unwrap();
                    }
                    PageId::Topo(v) => {
                        app.tab = Tab::Network;
                        app.net.page = P::ALL.iter().position(|x| *x == P::Topology).unwrap();
                        app.net.topo.view = v;
                    }
                }
                app.help = true;
                app.help_part = crate::app::HelpPart::Page;
                let text = render_to_string(&app, 80, 24);
                assert!(text.contains("you are on"), "{id:?}\n{text}");
                // The build stays on the help's top line beside the place.
                let version = concat!(" v", env!("CARGO_PKG_VERSION"), " ");
                assert!(
                    text.lines().nth(2).unwrap_or_default().contains(version),
                    "{id:?}\n{text}"
                );
                let lines: Vec<&str> = text.lines().collect();
                for line in &lines[2..lines.len() - 1] {
                    assert!(!line.contains('…'), "{id:?}: cut at 80x24: {line:?}");
                }
                let small = render_to_string(&app, 60, 12);
                assert!(small.contains(" HELP"), "{id:?}\n{small}");
            }
        }
    }

    /// From 100 columns the blocks sit in two columns: one line carries two
    /// headings. One column less, never.
    #[test]
    fn the_help_takes_two_columns_from_100() {
        let two = crate::ui::help::TWO_COLUMNS;
        let headings = |l: &str| l.matches(" ──").count();
        let wide = help_frame(two, 40, false);
        assert!(wide.lines().any(|l| headings(l) == 2), "{wide}");
        let narrow = help_frame(two - 1, 40, false);
        assert!(narrow.lines().all(|l| headings(l) < 2), "{narrow}");
    }

    #[test]
    fn wide_characters_never_widen_the_frame() {
        use unicode_width::UnicodeWidthStr;
        // A wide grapheme is two cells but one char; cutting by chars let
        // `Net📺📺📺📺📺` overflow the room it was given.
        let cut = truncate("Net📺📺📺📺📺", 10);
        assert!(
            UnicodeWidthStr::width(cut.as_str()) <= 10,
            "truncate kept {cut:?} at {} cells",
            UnicodeWidthStr::width(cut.as_str())
        );
        let mut app = fixture_app();
        if let Some(snap) = app.snap.as_mut() {
            snap.plmn.name = "Net📺📺📺📺📺".into();
        }
        // The header must still be the frame width, not wider.
        let text = render_to_string(&app, 80, 20);
        assert_eq!(text.lines().count(), 20);
    }

    #[test]
    fn a_painted_theme_fills_the_settings_modal_too() {
        let mut app = fixture_app();
        app.theme = crate::theme::by_name("paper");
        app.settings_open = true;
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        terminal.draw(|f| draw(f, &app)).unwrap();
        let buf = terminal.backend().buffer();
        let reset_cells = (0..24u16)
            .flat_map(|y| (0..80u16).map(move |x| (x, y)))
            .filter(|&(x, y)| buf[(x, y)].bg == ratatui::style::Color::Reset)
            .count();
        assert_eq!(
            reset_cells, 0,
            "a modal cell fell back to the terminal background"
        );
    }

    /// The failure popup shows its whole reason: every word of a realistic
    /// mismatch message must reach the screen, at two window widths.
    #[test]
    fn a_failed_write_shows_its_whole_reason() {
        for width in [80u16, 40u16] {
            let mut app = fixture_app();
            let err = "mismatch after write: wanted 1.1.1.1 / 1.0.0.1, device keeps 192.168.8.1 / 192.168.8.1";
            app.write = crate::write::WriteState::Failed {
                intent: crate::write::WriteIntent::SetDns {
                    primary: "1.1.1.1".into(),
                    secondary: "1.0.0.1".into(),
                },
                err: err.into(),
            };
            let text = render_to_string(&app, width, 24);
            for word in [
                "mismatch",
                "wanted",
                "1.1.1.1",
                "1.0.0.1",
                "device",
                "keeps",
                "192.168.8.1",
                "dismiss",
            ] {
                assert!(
                    text.contains(word),
                    "{word} was cut away at width {width}\n{text}"
                );
            }
        }
    }

    #[test]
    fn every_signal_series_has_a_row_at_eighteen_lines() {
        let mut app = fixture_app();
        app.tab = Tab::Signal;
        let text = render_to_string(&app, 120, 18);
        for label in ["RSRP", "RSRQ", "SINR"] {
            assert!(text.contains(label), "{label} missing at 120x18\n{text}");
        }
    }

    #[test]
    fn a_short_signal_panel_keeps_every_label() {
        let mut app = fixture_app();
        app.tab = Tab::Signal;
        let text = render_to_string(&app, 120, 15);
        for label in ["RSRP", "RSRQ", "SINR"] {
            assert!(text.contains(label), "{label} missing at 120x15\n{text}");
        }
    }

    #[test]
    fn painted_themes_fill_the_panel_and_keep_selection_backgrounds() {
        let mut app = fixture_app();
        let sky = crate::theme::by_name("sky");
        app.theme = sky.clone();
        let backend = TestBackend::new(60, 12);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|f| draw(f, &app)).unwrap();
        let buf = terminal.backend().buffer();
        assert_eq!(
            buf[(0u16, 0u16)].bg,
            sky.bg,
            "an unpainted cell must take the panel fill"
        );
        // The active-tab cell keeps its own accent background - the fill must
        // not steamroll deliberate backgrounds.
        let kept = (0..12u16)
            .flat_map(|y| (0..60u16).map(move |x| (x, y)))
            .any(|(x, y)| {
                buf[(x, y)].bg != sky.bg && buf[(x, y)].bg != ratatui::style::Color::Reset
            });
        assert!(
            kept,
            "the accent highlight disappeared under the panel fill"
        );

        // A transparent theme leaves every background to the terminal.
        app.theme = crate::theme::by_name("dark");
        let mut terminal = Terminal::new(TestBackend::new(60, 12)).unwrap();
        terminal.draw(|f| draw(f, &app)).unwrap();
        let buf = terminal.backend().buffer();
        assert_eq!(
            buf[(0u16, 0u16)].bg,
            ratatui::style::Color::Reset,
            "dark must not paint over the terminal"
        );
    }

    #[test]
    fn hints_are_cut_between_entries_never_mid_word() {
        assert_eq!(
            hint_fit("space tick · j/k · n preset", 40),
            "space tick · j/k · n preset"
        );
        assert_eq!(hint_fit("space tick · j/k · n preset", 12), "space tick…");
        // the ellipsis is inside the budget, so the line never overflows
        assert!(hint_fit("space tick · j/k · n preset", 12).chars().count() <= 12);
        assert_eq!(
            hint_fit("space tick · j/k", 3),
            "sp…",
            "no entry fits ⇒ plain truncation"
        );
    }

    /// Both bar thresholds are the width of the bar itself: the labels plus the
    /// separators, and the view name in the full case. A tab count that grows
    /// past them clips a name, so the numbers live in a test, not in a comment.
    #[test]
    fn the_tab_bar_fits_its_two_thresholds() {
        let mut app = fixture_app();
        let seps = Tab::ALL.len() - 1;
        let short: usize = Tab::ALL
            .iter()
            .map(|t| format!(" {} {} ", t.key(), t.short()).chars().count())
            .sum::<usize>()
            + seps;
        let longest_view = ["full", "gauges", "lite", "dense"]
            .iter()
            .map(|n| n.len())
            .max()
            .unwrap();
        let full: usize = Tab::ALL
            .iter()
            .map(|t| format!(" {} {} ", t.key(), t.title()).chars().count())
            .sum::<usize>()
            + seps
            + 3
            + longest_view;
        assert_eq!(
            short, TABBAR_SHORT_MIN as usize,
            "the short bar measures itself"
        );
        assert_eq!(
            full, TABBAR_FULL_MIN as usize,
            "the full bar carries the view"
        );

        // Exactly at each threshold every name is drawn whole.
        let bar = render_to_string(&app, TABBAR_SHORT_MIN, 24)
            .lines()
            .nth(1)
            .unwrap()
            .to_string();
        for t in Tab::ALL {
            assert!(
                bar.contains(&format!("{} {}", t.key(), t.short())),
                "{t:?} clipped at the short threshold: {bar}"
            );
        }
        let one_short = render_to_string(&app, TABBAR_SHORT_MIN - 1, 24)
            .lines()
            .nth(1)
            .unwrap()
            .to_string();
        assert!(
            one_short.contains("Tab next"),
            "one column short falls back to the badge: {one_short}"
        );

        app.select_tab(Tab::Align);
        let bar = render_to_string(&app, TABBAR_FULL_MIN, 34)
            .lines()
            .nth(1)
            .unwrap()
            .to_string();
        for t in Tab::ALL {
            assert!(
                bar.contains(&format!("{} {}", t.key(), t.title())),
                "{t:?} clipped at the full threshold: {bar}"
            );
        }
        assert!(bar.contains("full"), "the view name fits too: {bar}");
        let one_short = render_to_string(&app, TABBAR_FULL_MIN - 1, 34)
            .lines()
            .nth(1)
            .unwrap()
            .to_string();
        assert!(
            one_short.contains(" Dash "),
            "one column short of the full bar abbreviates: {one_short}"
        );
    }

    #[test]
    fn tab_keys_map_to_tabs() {
        assert_eq!(tab_from_key('1'), Some(Tab::Dashboard));
        assert_eq!(tab_from_key('7'), Some(Tab::Device));
        assert_eq!(tab_from_key('8'), Some(Tab::Dns));
        assert_eq!(tab_from_key('9'), Some(Tab::Signal));
        // The tenth tab answers to 0: the bar prints the key it takes.
        assert_eq!(tab_from_key('0'), Some(Tab::Align));
        assert_eq!(Tab::Align.key(), '0');
        assert_eq!(Tab::Dashboard.key(), '1');
    }

    /// A DNS panel that draws a writable setting a firmware does not have is the
    /// bug that produced the mismatch popup: the row must say so, in the same words
    /// the refusal uses, and must not appear on a router that has the setting.
    #[test]
    fn the_dns_tab_names_a_firmware_without_the_dns_row() {
        let mut app = fixture_app();
        app.tab = Tab::Dns;
        let before = render_to_string(&app, 110, 40);
        assert!(
            !before.contains("no LAN DHCP DNS setting"),
            "an unknown capability must not be reported as missing: {before}"
        );
        match app.snap.as_mut().and_then(|s| s.dns.as_mut()) {
            Some(d) => d.editable = Some(false),
            None => panic!("the fixture snapshot must carry dns"),
        }
        let frame = render_to_string(&app, 110, 40);
        assert!(
            frame.contains("no: this firmware has no LAN DHCP DNS setting"),
            "{frame}"
        );
    }

    /// The refusal reason is longer than the DNS panel below 140 columns. It used
    /// to run into the right border and lose its tail silently, so the box must
    /// cut the row itself and show the cut. Measured, not guessed: the row is
    /// shorter than the panel interior at 60, 80 and 100, and whole at 140.
    #[test]
    fn the_dns_write_row_is_cut_inside_the_panel() {
        const REASON: &str = "this firmware has no LAN DHCP DNS setting \
            (dhcpsdns_display=0), so the router would ignore it: nothing was sent";
        let mut app = fixture_app();
        app.tab = Tab::Dns;
        app.write = crate::write::WriteState::Failed {
            intent: crate::write::WriteIntent::SetDns {
                primary: "1.1.1.1".into(),
                secondary: "1.0.0.1".into(),
            },
            err: REASON.into(),
        };
        for width in [60u16, 80, 100] {
            let frame = render_to_string(&app, width, 30);
            let row = frame
                .lines()
                .find(|l| l.contains("failed ·"))
                .unwrap_or_else(|| panic!("no write row at {width}\n{frame}"));
            assert!(
                row.contains('…'),
                "at {width} the row must end in a cut mark, not at the border: {row:?}"
            );
            assert!(
                !row.contains("nothing was sent"),
                "the whole reason cannot fit at {width}: {row:?}"
            );
            assert!(
                row.trim_end().ends_with('│'),
                "the row must stay inside its own frame at {width}: {row:?}"
            );
        }
        // Beside other panels the row wraps, and nothing of it is lost. The
        // modal over the frame says it too, so only the panel is read.
        let area = ratatui::layout::Rect::new(0, 0, 140, 40);
        let mut term = Terminal::new(TestBackend::new(area.width, area.height)).unwrap();
        term.draw(|f| super::dns_view::dns(f, area, &app)).unwrap();
        let buf = term.backend().buffer();
        let words: String = (0..16)
            .flat_map(|y| (90..139).map(move |x| buf[(x, y)].symbol()))
            .collect();
        let words: Vec<&str> = words
            .split_whitespace()
            .filter(|w| !w.contains('│'))
            .collect();
        let whole = REASON.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(words.join(" ").contains(&whole), "{words:?}");
    }

    /// The Speed section is a trend, not two dials: the header line and a plot
    /// with real braille cells in it. Sliced at its own bottom border so no
    /// other section of the details can pass the test for it.
    #[test]
    fn the_speed_section_is_a_mirrored_plot_not_two_dials() {
        let mut app = fixture_app();
        app.tab = Tab::Signal;
        // Throughput is not a radio reading: the plot lives in the details.
        app.radio_details = true;
        for v in 1..=40 {
            app.history_dl.push_back(v as f64 * 1_000_000.0);
            app.history_ul.push_back(v as f64 * 120_000.0);
        }
        let text = render_to_string(&app, 120, 34);
        let lines: Vec<&str> = text.lines().collect();
        let start = lines
            .iter()
            .position(|l| l.contains("SPEED"))
            .expect("the SPEED panel is drawn");
        let end = lines[start + 1..]
            .iter()
            .position(|l| l.contains('└'))
            .map(|i| start + 1 + i)
            .unwrap_or(lines.len());
        let panel = lines[start..end].join("\n");
        assert!(panel.contains("peak") || panel.contains("↓"), "{panel}");
        let braille = panel
            .chars()
            .filter(|c| ('\u{2800}'..='\u{28ff}').contains(c))
            .count();
        assert!(
            braille > 40,
            "the plot drew {braille} braille cells in {} rows\n{panel}",
            end - start
        );
    }

    #[test]
    fn a_speed_panel_with_no_samples_says_so() {
        let mut app = fixture_app();
        app.tab = Tab::Signal;
        app.radio_details = true;
        app.history_dl.clear();
        app.history_ul.clear();
        let text = render_to_string(&app, 120, 34);
        assert!(text.contains("waiting for the first sample"));
    }

    #[test]
    fn the_traffic_tab_shows_the_ledger_when_tall() {
        let mut app = fixture_app();
        app.tab = Tab::Traffic;
        let text = render_to_string(&app, 120, 34);
        assert!(text.contains("LEDGER"), "{text}");
        assert!(text.contains("COUNTERS"), "{text}");
        assert!(text.contains("cycle"), "{text}");
    }

    #[test]
    fn the_budget_modal_answers_its_question() {
        let mut app = fixture_app();
        app.tab = Tab::Traffic;
        app.reset_confirm = true;
        let text = render_to_string(&app, 100, 30);
        assert!(text.contains("reset the traffic budget?"), "{text}");
        assert!(text.contains("not touched"));
    }

    #[test]
    fn the_traffic_status_line_names_the_reset_key() {
        let mut app = fixture_app();
        app.select_tab(Tab::Traffic);
        let text = render_to_string(&app, 160, 30);
        let status = text.lines().last().unwrap_or_default();
        assert!(status.contains("b reset budget"), "{status}");
        assert!(
            status.contains("q quit"),
            "global keys must survive: {status}"
        );
    }

    #[test]
    fn a_finished_test_is_drawn_with_its_radio_and_its_window() {
        let mut app = fixture_app();
        app.select_tab(Tab::Network);
        app.net.classic = true;
        app.speed = Some(crate::speedtest::SpeedResult {
            download_bps: 94_000_000.0,
            upload_bps: 12_000_000.0,
            ttfb_ms: 18.0,
            down_bytes: 50_000_000,
            up_bytes: 10_000_000,
            down_secs: 4.2,
            up_secs: 6.6,
            download_url: "http://x/".into(),
            upload_url: "http://y/".into(),
            partial: false,
            short_window: false,
            note: None,
            at_unix: crate::app::unix_now(),
        });
        app.speed_context = Some(crate::app::SpeedContext {
            net_type: "LTE".into(),
            band_at_start: Some("LTE B3".into()),
            band: "LTE B3".into(),
            rsrp_dbm: Some(-92.0),
            rsrq_db: Some(-9.0),
            sinr_db: Some(11.0),
            // The device counter is bytes per second: 11.5 MB/s is 92 Mbps and
            // must be rendered through `bps`, never through `bitrate`.
            router_peak_dl: 11_500_000,
            router_peak_ul: 2_000_000,
        });
        let text = render_to_string(&app, 120, 40);
        assert!(text.contains("94.00 Mbps"), "{text}");
        assert!(
            text.contains("through this host"),
            "the direction must be on screen\n{text}"
        );
        assert!(text.contains("LTE B3"), "{text}");
        assert!(
            text.contains("4.2 s"),
            "the window must be visible, not implied\n{text}"
        );
        assert!(
            text.contains("peak device ↓ 92.00 Mbps"),
            "the device peak is bytes and must go through bps\n{text}"
        );
    }

    #[test]
    fn a_short_window_is_labelled_ramp_limited() {
        let mut app = fixture_app();
        app.select_tab(Tab::Network);
        app.net.classic = true;
        app.speed = Some(crate::speedtest::SpeedResult {
            download_bps: 400_000_000.0,
            down_secs: 0.9,
            short_window: true,
            ..crate::speedtest::SpeedResult::default()
        });
        let text = render_to_string(&app, 120, 40);
        assert!(text.contains("ramp-limited"), "{text}");
    }

    #[test]
    fn a_running_test_shows_progress_not_a_stale_result() {
        let mut app = fixture_app();
        app.select_tab(Tab::Network);
        app.net.classic = true;
        let (run, _, _) = app.start_speed_test();
        app.on_speed_progress(
            run,
            crate::speedtest::SpeedProgress {
                phase: crate::speedtest::Phase::Upload,
                bytes: 4_000_000,
                rate_bps: 24_000_000.0,
            },
        );
        let text = render_to_string(&app, 120, 40);
        assert!(text.contains("uploading"), "{text}");
        assert!(text.contains("24.00 Mbps"), "{text}");
    }

    /// `network_tab` returns early when `snap` is None; the speed panel must be
    /// drawn before that guard, or a finished test disappears with the router.
    #[test]
    fn the_speed_panel_renders_before_the_first_snapshot() {
        let mut app = App::new(
            crate::theme::Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        app.select_tab(Tab::Network);
        app.net.classic = true;
        app.speed = Some(crate::speedtest::SpeedResult {
            download_bps: 20_000_000.0,
            ..crate::speedtest::SpeedResult::default()
        });
        let text = render_to_string(&app, 120, 40);
        assert!(text.contains("20.00 Mbps"), "{text}");
    }

    #[test]
    fn the_panel_survives_eighty_by_twenty_four() {
        let mut app = fixture_app();
        app.select_tab(Tab::Network);
        app.net.classic = true;
        app.speed = Some(crate::speedtest::SpeedResult {
            download_bps: 94_000_000.0,
            ..crate::speedtest::SpeedResult::default()
        });
        let text = render_to_string(&app, 80, 24);
        assert!(text.contains("TEST · this host"), "{text}");
        assert!(text.contains("94.00 Mbps"), "{text}");
    }

    #[test]
    fn the_dashboard_carries_one_test_line() {
        let mut app = fixture_app();
        app.speed = Some(crate::speedtest::SpeedResult {
            download_bps: 94_000_000.0,
            upload_bps: 12_000_000.0,
            down_secs: 4.2,
            at_unix: crate::app::unix_now(),
            ..crate::speedtest::SpeedResult::default()
        });
        let text = render_to_string(&app, 130, 40);
        assert!(text.contains("test"), "{text}");
        assert!(text.contains("94.00 Mbps"), "{text}");
    }

    #[test]
    fn the_help_lists_the_speed_key() {
        let rows = crate::ui::help::key_rows();
        assert!(
            rows.iter().any(|r| r.keys == "T"),
            "the help must name the key T opens"
        );
    }

    /// The Device tab advertises `W renew` in the status bar and the help only
    /// if the handler really answers to it, filed under the section whose key it
    /// is: the heading carries the section, not the row's own text.
    #[test]
    fn the_renew_row_is_in_the_help_and_the_device_hint() {
        let mut section: &'static str = "";
        let mut found = None;
        for row in crate::ui::help::rows() {
            match row {
                crate::ui::help::HelpRow::Heading(t) => section = t,
                crate::ui::help::HelpRow::Key(k) if k.keys == "W" => found = Some((section, k)),
                _ => {}
            }
        }
        let (section, row) = found.expect("the help must name the key W opens");
        assert!(row.short.contains("renew"), "{}", row.short);
        assert_eq!(
            section, "DEVICE (Tab 7)",
            "the row must sit under the section its key belongs to"
        );
        let hint = Tab::Device.hints();
        assert!(hint.contains("W renew"), "{hint}");
    }

    #[test]
    fn age_label_counts_from_the_result_time() {
        assert_eq!(crate::ui::tabs::age_label(1_000, 1_030), "30s ago");
        assert_eq!(crate::ui::tabs::age_label(1_000, 1_600), "10m ago");
        assert_eq!(crate::ui::tabs::age_label(1_000, 7_400), "1h ago");
    }

    #[test]
    fn bands_layout_draws_the_seven_regions() {
        let mut app = fixture_app();
        app.select_tab(Tab::Bands);
        for (w, h) in [(120, 38), (200, 50), (130, 30)] {
            let text = render_to_string(&app, w, h);
            let mut needles = vec![
                "SERVING CELL",
                "NR · CARRIER AGGREGATION",
                "BAND MATRIX",
                "CONTROL · everything below writes",
                "CURRENT CONFIGURATION",
                "PROPOSED CONFIGURATION",
                "WRITE SAFETY",
            ];
            if h >= 38 {
                needles.push("BAND HISTORY");
            }
            for needle in needles {
                assert!(
                    text.contains(needle),
                    "{needle:?} missing at {w}x{h}\n{text}"
                );
            }
            let status = text.lines().last().unwrap_or_default();
            assert!(status.contains("q quit"), "status row lost at {w}x{h}");
        }
    }

    #[test]
    fn bands_layout_stacks_below_a_hundred_columns() {
        let mut app = fixture_app();
        app.select_tab(Tab::Bands);
        let text = render_to_string(&app, 80, 24);
        let row = |needle: &str| {
            text.lines()
                .position(|l| l.contains(needle))
                .unwrap_or_else(|| panic!("{needle:?} missing at 80x24\n{text}"))
        };
        // One column of zones, the monitor first and the write safety last;
        // the two pairs share a row.
        assert!(
            text.contains("┌ SERVING CELL"),
            "the monitor is framed\n{text}"
        );
        assert_eq!(row("SERVING CELL"), row("NR · CA"));
        assert_eq!(row("CURRENT CONFIGURATION"), row("PROPOSED CONFIGURATION"));
        let order = [
            row("SERVING CELL"),
            row("BAND MATRIX"),
            row("CONTROL"),
            row("CURRENT CONFIGURATION"),
            row("WRITE SAFETY"),
        ];
        assert!(order.windows(2).all(|p| p[0] < p[1]), "{order:?}\n{text}");
        assert!(text.lines().last().unwrap_or_default().contains("q quit"));
    }

    #[test]
    fn bands_layout_never_paints_outside_the_panel() {
        let mut app = fixture_app();
        app.select_tab(Tab::Bands);
        for (w, h) in [(80, 24), (60, 20), (40, 12), (24, 10)] {
            let text = render_to_string(&app, w, h);
            for line in text.lines() {
                let n = line.chars().count();
                assert!(
                    n <= w as usize,
                    "a {n}-char row cannot fit {w} columns: {line:?}"
                );
            }
            assert!(!text.is_empty(), "no frame at {w}x{h}");
        }
    }

    #[test]
    fn the_tab_bar_offers_no_choice_that_does_not_exist() {
        let mut app = fixture_app();
        let text = render_to_string(&app, 120, 34);
        let bar = text
            .lines()
            .find(|l| l.contains("Dashboard"))
            .unwrap_or_default()
            .to_string();
        assert!(
            bar.contains(" full"),
            "the bar still names the view, which is a real axis: {bar}"
        );
        for gone in ["dots", "bars", "graph", "braille", "ascii", "full/"] {
            assert!(
                !bar.contains(gone),
                "the tab bar still names the retired renderer via {gone:?}: {bar}"
            );
        }
        // The settings overlay keeps a readings row, not a cycle.
        app.settings_open = true;
        let text = render_to_string(&app, 120, 34);
        assert!(text.contains("braille"), "\n{text}");
        assert!(
            !text.contains("g cycles") && !text.contains("cycle the graph"),
            "no key is offered for a choice that is gone\n{text}"
        );
    }

    /// The buffer itself, so a test can ask what colour a cell was drawn in.
    fn buffer_of(app: &App, width: u16, height: u16) -> ratatui::buffer::Buffer {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).expect("test terminal");
        terminal.draw(|f| draw(f, app)).expect("draw");
        terminal.backend().buffer().clone()
    }

    /// The first row whose text contains `needle`.
    fn row_with(buf: &ratatui::buffer::Buffer, width: u16, height: u16, needle: &str) -> u16 {
        (0..height)
            .find(|y| {
                let line: String = (0..width).map(|x| buf[(x, *y)].symbol()).collect();
                line.contains(needle)
            })
            .unwrap_or_else(|| panic!("no row contains {needle:?}"))
    }

    /// Colours of the glyph cells on a row, label included, deduplicated.
    fn row_colours(
        buf: &ratatui::buffer::Buffer,
        y: u16,
        width: u16,
    ) -> Vec<ratatui::style::Color> {
        let mut seen = Vec::new();
        for x in 0..width {
            let cell = &buf[(x, y)];
            if !cell.symbol().trim().is_empty() && !seen.contains(&cell.fg) {
                seen.push(cell.fg);
            }
        }
        seen
    }

    /// Value colours of one block on a row: from the label to the block's
    /// width, so a block drawn beside it on the same row is not counted.
    fn block_value_colours(
        buf: &ratatui::buffer::Buffer,
        y: u16,
        width: u16,
        label: &str,
        label_colour: ratatui::style::Color,
    ) -> Vec<ratatui::style::Color> {
        let line: String = (0..width).map(|x| buf[(x, y)].symbol()).collect();
        let start = line
            .find(label)
            .map(|b| line[..b].chars().count() as u16)
            .unwrap_or_else(|| panic!("{label:?} is not on row {y}"));
        let end = (start + 36).min(width);
        let mut seen = Vec::new();
        for x in start..end {
            let cell = &buf[(x, y)];
            if !cell.symbol().trim().is_empty()
                && cell.fg != label_colour
                && !seen.contains(&cell.fg)
            {
                seen.push(cell.fg);
            }
        }
        seen
    }

    /// Colours of the value part only: everything that is not the dim label.
    fn value_colours(
        buf: &ratatui::buffer::Buffer,
        y: u16,
        width: u16,
        label_colour: ratatui::style::Color,
    ) -> Vec<ratatui::style::Color> {
        let mut seen = Vec::new();
        for x in 0..width {
            let cell = &buf[(x, y)];
            if !cell.symbol().trim().is_empty()
                && cell.fg != label_colour
                && !seen.contains(&cell.fg)
            {
                seen.push(cell.fg);
            }
        }
        seen
    }

    /// A measurement is drawn in one colour, the palette's `value` slot, so a
    /// reader can tell a reading from a label at a glance.
    #[test]
    fn a_neutral_measurement_uses_the_value_colour() {
        let mut app = fixture_app();
        app.select_tab(Tab::Device);
        let buf = buffer_of(&app, 120, 34);
        let y = row_with(&buf, 120, 34, "uptime");
        let colours = block_value_colours(&buf, y, 120, "uptime", app.theme.dim);
        assert!(
            !colours.is_empty(),
            "the uptime row carries no value glyphs at all"
        );
        assert_eq!(
            colours,
            vec![app.theme.value],
            "a duration is a measurement and must use the value colour"
        );
    }

    /// A state keeps its own colour: the value slot must never repaint it.
    #[test]
    fn a_semantic_cell_keeps_its_state_colour() {
        let mut app = fixture_app();
        // The CONNECTION panel is drawn by the dense view, the one place a
        // connection state shares a frame with the measurements.
        app.view = View::Dense;
        let buf = buffer_of(&app, 120, 34);
        let y = row_with(&buf, 120, 34, "status");
        let colours = value_colours(&buf, y, 120, app.theme.dim);
        assert_eq!(
            colours,
            vec![app.theme.ok],
            "connection state is semantic, so it keeps `ok`: {colours:?}"
        );
        assert_ne!(
            app.theme.value, app.theme.ok,
            "the palette would collapse the distinction this test relies on"
        );
    }

    /// An identifier is one indivisible fact: `B1` or an IMEI must not arrive
    /// in two colours, so it keeps the body colour and is never split.
    #[test]
    fn an_identifier_is_never_split_into_two_colours() {
        let mut app = fixture_app();
        app.select_tab(Tab::Device);
        let buf = buffer_of(&app, 120, 34);
        for label in ["imei", "serial"] {
            let y = row_with(&buf, 120, 34, label);
            let colours = block_value_colours(&buf, y, 120, label, app.theme.dim);
            assert_eq!(
                colours.len(),
                1,
                "{label} is one identifier and must be one colour: {colours:?}"
            );
            assert_eq!(
                colours,
                vec![app.theme.fg],
                "{label} is an identifier, not a measurement"
            );
        }
    }

    /// The tab number is part of the navigation key, not a reading.
    #[test]
    fn a_tab_number_keeps_the_tab_bar_colour() {
        let app = fixture_app();
        let buf = buffer_of(&app, 120, 34);
        let bar = row_with(&buf, 120, 34, "Dashboard");
        let colours = row_colours(&buf, bar, 120);
        assert!(
            colours.contains(&active_text_colour(&app.theme)),
            "the active tab keeps its own text colour: {colours:?}"
        );
        assert!(
            !colours.contains(&app.theme.value),
            "the value colour leaked into the tab bar: {colours:?}"
        );
    }

    /// Colour is decoration on top of words that already say the fact: drop the
    /// value colour and the frame reads the same.
    #[test]
    fn the_meaning_survives_without_colour() {
        let mut app = fixture_app();
        app.view = View::Dense;
        let painted = render_to_string(&app, 120, 34);
        let mut plain = fixture_app();
        plain.view = View::Dense;
        plain.theme.value = plain.theme.fg;
        let unpainted = render_to_string(&plain, 120, 34);
        assert_eq!(
            painted, unpainted,
            "removing the value colour changed what the frame says"
        );
        assert!(
            painted.contains("status"),
            "the state is named in words, not only in colour"
        );
    }

    #[test]
    fn the_mask_bitmap_and_the_radio_bars_keep_their_glyphs() {
        // Removing a renderer must not touch the panels that use block glyphs
        // for their own meaning.
        let mut app = fixture_app();
        app.select_tab(Tab::Bands);
        app.radio_details = true;
        app.bands_supported = (1..=64).collect();
        app.bands_selected = vec![1, 3, 20];
        let bands = render_to_string(&app, 140, 40);
        for glyph in ['█', '▒', '·'] {
            assert!(bands.contains(glyph), "the mask lost {glyph:?}\n{bands}");
        }
        assert!(
            bands.contains("█ ticked"),
            "the mask legend still explains itself\n{bands}"
        );

        app.select_tab(Tab::Dashboard);
        let dash = render_to_string(&app, 200, 55);
        assert!(
            dash.contains("▁▂▃▄▅▆▇█"),
            "the map legend still names its eight levels\n{dash}"
        );
        let radio = dash
            .lines()
            .find(|l| l.contains("   RSRP  "))
            .unwrap_or_else(|| panic!("no RSRP metric row\n{dash}"))
            .to_string();
        assert!(
            radio.chars().any(|c| "▁▂▃▄▅▆▇█".contains(c)),
            "the RSRP trend lost its bar: {radio}"
        );
    }

    #[test]
    fn no_panic_from_40x12_to_240x60() {
        let mut app = fixture_app();
        for (w, h) in [
            (40, 12),
            (60, 20),
            (80, 24),
            (120, 34),
            (160, 40),
            (200, 50),
            (240, 60),
        ] {
            for tab in Tab::ALL {
                app.select_tab(tab);
                let text = render_to_string(&app, w, h);
                assert!(!text.is_empty(), "no frame for {tab:?} at {w}x{h}");
            }
        }
    }

    #[test]
    fn bands_mask_draws_all_sixty_four_bits() {
        let mut app = fixture_app();
        app.select_tab(Tab::Bands);
        app.radio_details = true;
        app.bands_supported = (1..=64).collect();
        app.bands_selected = vec![1, 2, 3];
        let wide = render_to_string(&app, 120, 38);
        let drawn = |t: &str, per_row: usize| {
            t.lines()
                .filter(|l| l.chars().filter(|c| "█▒·".contains(*c)).count() >= per_row)
                .count()
        };
        let rows = drawn(&wide, 32);
        assert_eq!(
            rows, 2,
            "64 bits are two rows of 32 in a wide panel\n{wide}"
        );
        let narrow = render_to_string(&app, 60, 30);
        let narrow_rows = drawn(&narrow, 16);
        assert!(
            narrow_rows >= rows,
            "a narrow panel wraps the mask onto more rows, never fewer\n{narrow}"
        );
    }

    #[test]
    fn bands_chips_mark_only_what_the_device_cannot_do() {
        let mut app = fixture_app();
        app.select_tab(Tab::Bands);
        // B66 is ticked but the device never advertised it; B5 is advertised
        // and unticked, so the mask shows the advertised-not-ticked mark.
        app.bands_supported = vec![1, 3, 5];
        app.bands_selected = vec![1, 66];
        let text = render_to_string(&app, 120, 38);
        assert!(
            text.contains("[B66]!"),
            "a ticked band the device lacks is marked\n{text}"
        );
        assert!(
            !text.contains("B5!"),
            "an advertised band is never marked missing\n{text}"
        );
        app.radio_details = true;
        let details = render_to_string(&app, 120, 38);
        assert!(
            details.contains("▒"),
            "an advertised band is not blank in the mask\n{details}"
        );
        assert!(
            !details.contains("B5!"),
            "an advertised band is never marked missing\n{details}"
        );
    }

    #[test]
    fn bands_delta_names_both_directions() {
        let mut app = fixture_app();
        app.select_tab(Tab::Bands);
        app.bands_selected.retain(|b| *b != 5);
        app.bands_selected.push(66);
        let text = render_to_string(&app, 120, 38);
        assert!(text.contains("-B5"), "the dropped band is named\n{text}");
        assert!(text.contains("+B66"), "the added band is named\n{text}");
        assert!(
            text.contains("2 changes to apply"),
            "the count is named\n{text}"
        );
    }

    #[test]
    fn bands_write_log_keeps_the_newest_and_caps_its_ring() {
        let mut app = fixture_app();
        app.select_tab(Tab::Bands);
        app.radio_details = true;
        for i in 0..40 {
            app.note_band_op(format!("op {i}"), "ok".into(), true);
        }
        assert_eq!(app.band_log.len(), crate::app::BAND_LOG_CAP);
        assert_eq!(app.band_log.front().map(|e| e.what.as_str()), Some("op 39"));
        let text = render_to_string(&app, 120, 90);
        let rows = text.lines().filter(|l| l.contains(" · ok")).count();
        assert_eq!(
            rows,
            crate::app::BAND_LOG_CAP,
            "one row per kept write\n{text}"
        );
        assert!(text.contains("op 39 · ok"), "the newest is kept\n{text}");
        assert!(
            !text.contains("op 7 · ok"),
            "the oldest left the ring\n{text}"
        );
        assert!(
            text.contains("session only · not persisted"),
            "the log lies about itself\n{text}"
        );
    }

    /// The write log is where a refusal is read, so the newest row may spend
    /// the rows its verdict needs. The panel's own footer survives it: a log
    /// that cannot say it is session only has no business showing rows.
    #[test]
    fn the_newest_write_row_wraps_and_keeps_the_footer() {
        let mut app = fixture_app();
        app.select_tab(Tab::Bands);
        app.radio_details = true;
        app.note_band_op(
            "lock B1+B3+B7".into(),
            "refused by the router: error 100006 while the session was still \
             authenticating, and the mask the device reports is the one it had \
             before the attempt, so the air interface never moved at all here"
                .into(),
            false,
        );
        let text = render_to_string(&app, 160, 44);
        // The tail is what a cut row loses; a wrap may put it on a row of its
        // own, so the frame is read for the word, not the phrase.
        assert!(
            text.contains("at all here"),
            "the verdict lost its tail\n{text}"
        );
        let rows = text
            .lines()
            .filter(|l| {
                l.contains("lock B1+B3+B7") || l.contains("100006") || l.contains("at all here")
            })
            .count();
        assert!(rows >= 2, "the verdict takes the rows it needs\n{text}");
        assert!(
            text.contains("session only · not persisted"),
            "the wrap ate the footer\n{text}"
        );
    }

    /// Only the newest row buys extra rows: the panel's height is fixed, and an
    /// older row that wrapped would push the newer ones out of the log.
    #[test]
    fn an_older_write_row_keeps_one_row() {
        let mut app = fixture_app();
        app.select_tab(Tab::Bands);
        app.radio_details = true;
        app.note_band_op(
            "lock B20".into(),
            "older verdict: this sentence is far wider than the write log will \
             ever be, even once that log takes the whole body width under both \
             columns, because an older row is given one row and no second one"
                .into(),
            false,
        );
        app.note_band_op("lock B3".into(), "accepted".into(), true);
        let text = render_to_string(&app, 160, 44);
        let rows = text.lines().filter(|l| l.contains("older verdict")).count();
        assert_eq!(rows, 1, "an older row keeps one row\n{text}");
        assert!(
            !text.contains("no second one"),
            "an older row does not spend a second row\n{text}"
        );
        assert!(
            text.contains("session only · not persisted"),
            "the footer still names the log\n{text}"
        );
    }

    /// The log lives in the radio details, whose panel spans the screen:
    /// its rows run between the two walls of that panel.
    #[test]
    fn the_write_log_spans_the_body_width() {
        let mut app = fixture_app();
        app.select_tab(Tab::Bands);
        app.radio_details = true;
        let text = render_to_string(&app, 160, 44);
        let head = text
            .lines()
            .find(|l| l.contains("WRITE LOG · this session"))
            .expect("the write log is drawn");
        let walls: Vec<usize> = head
            .chars()
            .enumerate()
            .filter(|(_, c)| *c == '│')
            .map(|(i, _)| i)
            .collect();
        assert_eq!(walls, vec![0, 159], "the log runs the screen width: {head}");
    }

    /// The footer follows the last kept write directly: a log that cannot
    /// say it is memory only has no business showing rows.
    #[test]
    fn the_write_log_keeps_its_footer_at_full_width() {
        let mut app = fixture_app();
        app.select_tab(Tab::Bands);
        app.radio_details = true;
        for i in 0..40 {
            app.note_band_op(format!("lock B{i}"), "accepted".into(), true);
        }
        let text = render_to_string(&app, 160, 90);
        let lines: Vec<&str> = text.lines().collect();
        let last = lines
            .iter()
            .rposition(|l| l.contains(" · accepted"))
            .expect("the write log is drawn");
        assert!(
            lines[last + 1].contains("session only · not persisted"),
            "the footer is the log's last row\n{text}"
        );
        let walls: Vec<usize> = lines[last + 1]
            .chars()
            .enumerate()
            .filter(|(_, c)| *c == '│')
            .map(|(i, _)| i)
            .collect();
        assert_eq!(walls, vec![0, 159], "the footer row runs the width");
    }

    /// A log longer than the screen is reached by scrolling the radio
    /// details, never cut: its footer comes into view at the end.
    #[test]
    fn the_write_log_is_reached_by_scrolling_the_overlay() {
        let mut app = fixture_app();
        app.select_tab(Tab::Bands);
        app.radio_details = true;
        for i in 0..40 {
            app.note_band_op(format!("lock B{i}"), "accepted".into(), true);
        }
        let top = render_to_string(&app, 160, 32);
        assert!(
            !top.contains("session only · not persisted"),
            "the footer sits below the first screen\n{top}"
        );
        assert!(app.radio_details_max.get() > 0, "the overlay can scroll");
        app.radio_details_off = app.radio_details_max.get();
        let end = render_to_string(&app, 160, 32);
        assert!(
            end.contains("session only · not persisted"),
            "scrolling reaches the footer\n{end}"
        );
    }

    /// A verdict wider than the left column reads on one row at body width.
    #[test]
    fn a_wide_write_log_reads_a_verdict_on_one_row() {
        let mut app = fixture_app();
        app.select_tab(Tab::Bands);
        app.radio_details = true;
        app.note_band_op(
            "lock B1+B3+B7".into(),
            "refused by the router: error 100006 while the session was still \
             authenticating"
                .into(),
            false,
        );
        let text = render_to_string(&app, 160, 44);
        let rows: Vec<&str> = text
            .lines()
            .filter(|l| l.contains("100006") || l.contains("authenticating"))
            .collect();
        assert_eq!(rows.len(), 1, "a 78 cell verdict fits one row\n{text}");
        assert!(
            !rows[0].contains('…'),
            "nothing is cut on a body wide row: {}",
            rows[0]
        );
    }

    /// The device log reads the same way the other two do: the newest line is
    /// the one being read, so it keeps its tail instead of ending at the panel
    /// border, and the session rows below it stay where they are.
    #[test]
    fn the_device_log_wraps_its_newest_line() {
        let mut app = fixture_app();
        app.select_tab(Tab::Device);
        app.log(
            crate::app::LogLevel::Error,
            "write refused by the router: band lock B1+B3+B7 rejected at the \
             second attempt because the modem reported error 100006 while the \
             session was still authenticating"
                .to_string(),
        );
        let text = render_to_string(&app, 120, 36);
        assert!(
            text.contains("authenticating"),
            "the device log cut its newest line\n{text}"
        );
        let rows = text
            .lines()
            .filter(|l| l.contains("write refused") || l.contains("authenticating"))
            .count();
        assert!(rows >= 2, "the newest line takes the rows it needs\n{text}");
        assert!(
            text.contains("session live"),
            "the wrap pushed the session rows out\n{text}"
        );
    }

    #[test]
    fn bands_presets_show_two_rows_each_and_the_device_note() {
        let mut app = fixture_app();
        app.select_tab(Tab::Bands);
        app.radio_details = true;
        app.band_presets = vec![crate::config::BandPreset::new(&[1, 3])];
        app.bands_supported = vec![1, 3];
        let text = render_to_string(&app, 130, 34);
        assert!(
            text.contains("1:B1+B3"),
            "the preset name and index\n{text}"
        );
        assert!(
            text.contains("2 bands · device"),
            "the preset's own count\n{text}"
        );
        assert!(text.contains("PRESETS"), "the region is titled\n{text}");
    }

    #[test]
    fn bands_status_row_carries_the_mask_only_for_bands() {
        let mut app = fixture_app();
        app.select_tab(Tab::Bands);
        let status = render_to_string(&app, 160, 30)
            .lines()
            .last()
            .unwrap_or_default()
            .to_string();
        assert!(
            status.contains(&format!("0x{}", app.band_mask_hex())),
            "the mask a applies belongs on the status row: {status}"
        );
        app.select_tab(Tab::Traffic);
        let other = render_to_string(&app, 160, 30)
            .lines()
            .last()
            .unwrap_or_default()
            .to_string();
        assert!(
            !other.contains(&format!("0x{}", app.band_mask_hex())),
            "the mask is a Bands fact, not a global one: {other}"
        );
    }

    #[test]
    fn bands_signal_strip_follows_the_history_it_is_given() {
        let mut app = fixture_app();
        app.select_tab(Tab::Bands);
        app.radio_details = true;
        const GLYPHS: &str = "▁▂▃▄▅▆▇█";
        // The strip is the row under its heading in the radio details.
        let strip = |text: &str| -> usize {
            let lines: Vec<&str> = text.lines().collect();
            let at = lines
                .iter()
                .position(|l| l.contains("RSRP · newest reads"))
                .unwrap_or_else(|| panic!("the strip heading is drawn\n{text}"));
            lines[at + 1]
                .chars()
                .filter(|c| GLYPHS.contains(*c))
                .count()
        };
        app.radio_rsrp_series(2000, &[]);
        let text = render_to_string(&app, 120, 60);
        assert_eq!(strip(&text), 0, "no samples, no cell\n{text}");
        app.radio_rsrp_series(2000, &[-90.0, -95.0, -100.0]);
        let text = render_to_string(&app, 120, 60);
        assert_eq!(
            strip(&text),
            3,
            "one cell per sample, no invented points\n{text}"
        );
    }

    #[test]
    fn the_dashboard_counts_incidents_and_never_names_a_cause() {
        let mut app = fixture_app();
        let quiet = render_to_string(&app, 120, 40);
        assert!(
            !quiet.contains(" INC "),
            "a quiet log must not draw an incident line: {quiet}"
        );
        app.incidents = vec![crate::incidents::Incident {
            id: "wan-4242".to_string(),
            kind: crate::incidents::Kind::Wan,
            start_unix: 4242,
            end_unix: 4300,
            evidence: 3,
            confidence: crate::incidents::Confidence::Medium,
            lines: vec!["signal wan: down".to_string()],
            caveat: Some("a read failed within 601 ms of this window".to_string()),
        }];
        let text = render_to_string(&app, 120, 40);
        assert!(text.contains(" INC "), "{text}");
        assert!(text.contains("wan-4242"), "the id must be named: {text}");
        assert!(text.contains("no cause"), "{text}");
    }
}
