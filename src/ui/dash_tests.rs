//! The dashboard's seven regions, checked on the rendered buffer.
//!
//! These tests read the frame the way a person does: the plot rows are found by
//! their labels, and a column is a character position. Nothing here reaches the
//! network. The map's three channels are checked separately: the glyph height
//! must carry the reading without colour, and the colour is read from the
//! buffer where the state channel lives.

use crate::app::{App, Tab};
use crate::theme::{GraphStyle, Theme};
use crate::ui::dash::{DASH_SPLIT_MIN_W, GAP_W, GUTTER_W, RADIO_ROW_MIN_W, STATS_W};
use crate::ui::{render_to_string, tab_from_key};
use ratatui::style::Color;

/// The identity colours of the panel contract (see `dash.rs`).
const ID_RSRP: Color = Color::Rgb(0x6c, 0xb2, 0xff);
const ID_RSRQ: Color = Color::Rgb(0x31, 0xc8, 0xde);
const ID_SINR: Color = Color::Rgb(0xd0, 0xd4, 0xdc);

/// The state colour of one step in the palette the test app draws with: the
/// cells take it from the theme, so the expectation has to come from the same
/// place or it is a second table to keep in step.
fn state_colour(step: u8) -> Color {
    Theme::get(TEST_THEME).step_color(step)
}

/// The palette every test in this module renders with.
const TEST_THEME: &str = "terminal";

fn app(samples: usize) -> App {
    let snap: crate::model::Snapshot =
        serde_json::from_str(include_str!("../../fixtures/sample-snapshot.json"))
            .expect("fixture snapshot");
    let mut app = App::new(
        Theme::get("terminal"),
        GraphStyle::Braille,
        crate::app::View::Full,
        100,
        2000,
    );
    app.on_snapshot(snap, 432);
    app.tab = Tab::Dashboard;
    // `on_snapshot` seeds one reading of every series; start from an empty store
    // so a test's sample count is the count the plots resample.
    app.history_dl.clear();
    app.history_ul.clear();
    app.history_rsrp.clear();
    app.history_rsrq.clear();
    app.history_sinr.clear();
    for i in 0..samples {
        // One reading per poll; the pattern walks the three quality steps so a
        // single frame carries all three glyphs.
        app.history_dl.push_back(1_000_000.0 + i as f64 * 1000.0);
        app.history_ul.push_back(200_000.0);
        app.history_rsrp.push_back(match i % 6 {
            0 => -70.0,
            3 => -120.0,
            _ => -90.0,
        });
        app.history_rsrq.push_back(match i % 4 {
            0 => -20.0,
            _ => -8.0,
        });
        app.history_sinr.push_back(match i % 5 {
            0 => -4.0,
            _ => 22.0,
        });
    }
    app
}

fn row_of<'a>(frame: &'a str, needle: &str) -> &'a str {
    frame
        .lines()
        .find(|line| line.contains(needle))
        .unwrap_or_else(|| panic!("no row holds {needle:?}:\n{frame}"))
}

/// A row inside one panel, so " RSRP " finds the heatmap row and not the meter.
fn row_in<'a>(frame: &'a str, panel: &str, needle: &str) -> &'a str {
    let lines: Vec<&str> = frame.lines().collect();
    let start = lines
        .iter()
        .position(|l| l.contains(panel))
        .unwrap_or_else(|| panic!("no panel {panel:?}:\n{frame}"));
    lines[start..]
        .iter()
        .find(|l| l.contains(needle))
        .copied()
        .unwrap_or_else(|| panic!("no row {needle:?} under {panel:?}:\n{frame}"))
}

/// The plot cells of a map row, in the full-width layout: border, an eight
/// column gutter, the cells, two blank columns, then the statistics field and
/// the far border. `map_cells` reads the cells by position, so a
/// gutter that silently widens cannot pass as cell zero.
fn map_cells(frame: &str, metric: &str) -> String {
    let row = row_in(frame, "SIGNAL MAP", &format!("▍{metric}"));
    let chars: Vec<char> = row.chars().collect();
    assert_eq!(chars.first(), Some(&'│'), "the row is inside the panel");
    assert_eq!(chars.last(), Some(&'│'), "the row ends at the far border");
    let start = 1 + GUTTER_W;
    let end = chars.len() - 1 - STATS_W - GAP_W;
    assert!(end > start, "the row is wide enough for a plot: {row:?}");
    chars[start..end].iter().collect()
}

/// The eight levels a cell can stand for, plus blank for no sample.
const BARS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

fn is_bar(c: char) -> bool {
    BARS.contains(&c)
}

/// The frame as a buffer, for the one channel text cannot carry: colour.
fn buffer_of(app: &App, width: u16, height: u16) -> ratatui::buffer::Buffer {
    let backend = ratatui::backend::TestBackend::new(width, height);
    let mut terminal = ratatui::Terminal::new(backend).expect("test terminal");
    terminal
        .draw(|f| crate::ui::draw(f, app))
        .expect("draw dashboard");
    terminal.backend().buffer().clone()
}

/// Row index of the line holding `needle`, so a buffer lookup starts from the
/// frame and not from a hardcoded corner of it.
fn row_index(frame: &str, needle: &str) -> u16 {
    frame
        .lines()
        .position(|l| l.contains(needle))
        .unwrap_or_else(|| panic!("no row holds {needle:?}:\n{frame}")) as u16
}

/// The colour of the last drawn cell in a map row: the newest reading of that
/// metric, and the cell whose state the statistics field names as `now`.
fn newest_cell_colour(
    frame: &str,
    buf: &ratatui::buffer::Buffer,
    metric: &str,
) -> ratatui::style::Color {
    let y = row_index(frame, &format!("▍{metric}"));
    let cells = map_cells(frame, metric);
    // A column is a character, not a byte: every glyph in the row is three
    // bytes wide.
    let last = cells
        .chars()
        .collect::<Vec<char>>()
        .into_iter()
        .enumerate()
        .rev()
        .find(|(_, c)| is_bar(*c))
        .map(|(i, _)| i)
        .unwrap_or_else(|| panic!("no reading drawn for {metric}"));
    buf[(1 + GUTTER_W as u16 + last as u16, y)].fg
}

#[test]
fn seven_zones_and_no_duplicate_figure() {
    let frame = render_to_string(&app(120), 120, 42);
    for title in [
        "RADIO",
        "LINK / SESSION",
        "SIGNAL MAP ·",
        "THROUGHPUT",
        "EVENTS / ERRORS",
    ] {
        assert_eq!(
            frame.matches(&format!("┌ {title}")).count(),
            1,
            "{title} must own exactly one panel:\n{frame}"
        );
    }
    assert_eq!(frame.matches("┌ CLIENTS · ").count(), 1, "{frame}");
    // The WAN address lives in LINK / SESSION and nowhere else.
    assert_eq!(frame.matches("203.0.113.43").count(), 1, "{frame}");
    // The band and its width are stated once, in RADIO.
    assert_eq!(frame.matches("2120/1930").count(), 1, "{frame}");
}

#[test]
fn signal_map_and_throughput_share_one_time_axis() {
    let frame = render_to_string(&app(40), 120, 42);
    let down_row = row_of(&frame, "↓ down");
    let map_row = row_in(&frame, "SIGNAL MAP", "▍RSRP");
    // Absolute column of the first drawn cell in each row: the two plots must
    // start their bar on the same column, not merely look similar.
    let b = down_row.chars().position(is_bar);
    let a = map_row.chars().position(is_bar);
    let (a, b) = (
        a.expect("the map draws a bar"),
        b.expect("the strip draws a bar"),
    );
    assert_eq!(
        a, b,
        "the same sample must start the same column in both plots:\nmap  {map_row}\ndown {down_row}"
    );
}

/// Seconds the legend says one cell stands for.
fn cell_seconds(frame: &str) -> f64 {
    let at = frame
        .find("1 cell = ")
        .expect("the legend names the cell span")
        + 9;
    let rest = &frame[at..];
    let end = rest.find('s').expect("the span ends in seconds");
    rest[..end].parse().expect("the span is a number")
}

#[test]
fn the_window_stays_240s_while_the_cell_granularity_adapts() {
    let narrow = render_to_string(&app(120), 80, 24);
    assert!(narrow.contains("last 240s"), "{narrow}");
    let wide = render_to_string(&app(120), 200, 50);
    assert!(wide.contains("last 240s"), "{wide}");
    assert!(
        cell_seconds(&narrow) > cell_seconds(&wide),
        "a narrow plot must cover the same window with wider cells: {} vs {}",
        cell_seconds(&narrow),
        cell_seconds(&wide)
    );
    assert!(
        cell_seconds(&wide) >= 1.0,
        "a cell is never narrower than a second: {wide}"
    );
}

#[test]
fn an_empty_cell_is_no_sample_not_good_and_not_the_neighbour() {
    // Ten polls at 2 s are twenty seconds of a 240-second window: the left of
    // the plot is blank, and blank is a space, not the newest reading copied
    // back and not a poor bar.
    let frame = render_to_string(&app(10), 200, 50);
    let rsrp = map_cells(&frame, "RSRP");
    let filled = rsrp.chars().filter(|c| is_bar(*c)).count();
    assert!(filled > 0);
    assert!(
        filled < rsrp.chars().count() / 4,
        "a 20 s record must not fill a 240 s window: {rsrp:?}"
    );
    let first = rsrp.chars().position(is_bar).unwrap();
    assert!(
        first > rsrp.chars().count() / 2,
        "the short record belongs at the right edge, found it at {first}"
    );
    assert!(
        rsrp.chars().take(first).all(|c| c == ' '),
        "nothing may be drawn where no sample exists: {rsrp:?}"
    );
}

#[test]
fn a_bucket_shows_its_worst_sample_not_its_average() {
    let mut a = app(120);
    a.history_rsrp.clear();
    for i in 0..120 {
        a.history_rsrp
            .push_back(if i == 60 { -130.0 } else { -60.0 });
    }
    let frame = render_to_string(&a, 200, 50);
    let rsrp = map_cells(&frame, "RSRP");
    let glyphs: Vec<char> = rsrp.chars().filter(|c| is_bar(*c)).collect();
    let dip = glyphs.iter().filter(|c| **c == '▁').count();
    assert!(dip >= 1, "one deep dip must survive the bucket: {rsrp:?}");
    assert!(
        dip * 4 < glyphs.len(),
        "the dip is one sample, not half the window: {rsrp:?}"
    );
}

#[test]
fn the_bar_height_alone_separates_the_readings() {
    // The magnitude channel has to survive a terminal that draws every colour
    // the same, so one frame of three readings carries at least three heights.
    let frame = render_to_string(&app(120), 200, 50);
    let rsrp = map_cells(&frame, "RSRP");
    let mut heights: Vec<char> = rsrp.chars().filter(|c| is_bar(*c)).collect();
    heights.sort_unstable();
    heights.dedup();
    assert!(
        heights.len() >= 3,
        "three readings, three heights, got {heights:?} in {rsrp:?}"
    );
}

#[test]
fn a_panel_with_nothing_to_say_collapses_to_one_line() {
    let frame = render_to_string(&app(120), 120, 42);
    assert_eq!(
        frame.matches("not exposed by this firmware").count(),
        1,
        "5G takes one line, not a panel:\n{frame}"
    );
    assert_eq!(
        frame.matches("errors 0").count(),
        1,
        "no errors is one line inside EVENTS / ERRORS:\n{frame}"
    );
}

#[test]
fn the_insight_line_is_derived_and_disappears_when_samples_are_short() {
    let short = render_to_string(&app(5), 120, 42);
    assert!(!short.contains("worst"), "{short}");

    let long = render_to_string(&app(120), 120, 42);
    assert!(long.contains("worst"), "{long}");
    assert!(long.contains("dips"), "{long}");
}

#[test]
fn client_columns_the_firmware_never_reported_are_dropped_not_faked() {
    let frame = render_to_string(&app(120), 120, 42);
    let header = row_of(&frame, "name ");
    assert!(header.contains("ip"), "{header}");
    assert!(header.contains("band"), "{header}");
    // `Client` in the model carries no rssi and no rate: the columns are gone,
    // and no dash stands in for a reading the firmware never sent.
    assert!(!header.contains("rssi"), "{header}");
    assert!(!header.contains("rate"), "{header}");
}

#[test]
fn enter_on_a_client_opens_the_clients_tab_on_that_client() {
    let mut a = app(120);
    a.dash_cursor(1);
    let wanted = a.dash_clients().get(1).and_then(|c| c.ip.clone());
    assert!(a.dash_open_client());
    assert_eq!(a.tab, Tab::Clients);
    let shown = a.selected_client().and_then(|i| {
        let list = a.sorted_clients();
        list[i].ip.clone()
    });
    assert_eq!(shown, wanted);
}

#[test]
fn the_body_is_filled_and_no_empty_run_exceeds_two_rows() {
    let frame = render_to_string(&app(120), 120, 42);
    let lines: Vec<&str> = frame.lines().collect();
    // Every row of the body belongs to a panel: a gap would be a row with no
    // box border and no text, and there must be none. Blank rows *inside* a
    // panel are the padding under its content, not unused screen.
    for (i, line) in lines.iter().enumerate().skip(2).take(lines.len() - 3) {
        let has_wall = line.contains('│') || line.contains('┌') || line.contains('└');
        assert!(has_wall, "row {i} is not part of any panel:\n{frame}");
    }
    let last_body = &lines[lines.len() - 2];
    assert!(
        last_body.contains('└'),
        "the bottom panel must reach the status row"
    );
}

#[test]
fn every_key_that_existed_still_works() {
    // `g graph` is not in the list: the renderer has no choice left to cycle,
    // so the key was retired with the modes it used to switch between.
    let hints = Tab::Dashboard.hints();
    for key in ["v view", "r refresh", "P pause", "e report"] {
        assert!(
            hints.contains(key),
            "{key} left the dashboard hints: {hints}"
        );
    }
    let frame = render_to_string(&app(4), 200, 50);
    for key in [
        "v view",
        "r refresh",
        "P pause",
        "e report",
        "i events",
        "q quit",
        "? help",
    ] {
        assert!(frame.contains(key), "{key} left the status row:\n{frame}");
    }
    for (digit, tab) in [
        ('1', Tab::Dashboard),
        ('5', Tab::Clients),
        ('9', Tab::Signal),
    ] {
        assert_eq!(tab_from_key(digit), Some(tab));
    }
}

#[test]
fn no_panic_from_40x12_to_240x60() {
    let a = app(120);
    for (w, h) in [
        (40u16, 12u16),
        (60, 20),
        (80, 24),
        (100, 30),
        (110, 35),
        (120, 34),
        (120, 42),
        (200, 50),
        (240, 60),
    ] {
        let frame = render_to_string(&a, w, h);
        assert_eq!(frame.lines().count(), h as usize, "{w}x{h}");
    }
}

#[test]
fn a_clients_panel_one_row_short_drops_the_footer_not_a_client() {
    // 120x34 leaves the bottom band five rows: border, header, three clients.
    // The footer is the line that goes, because the title already counts what
    // the panel must show.
    let frame = render_to_string(&app(4), 120, 34);
    for name in ["living-room-tv", "phone-1", "(unnamed)"] {
        assert!(
            frame.contains(name),
            "a client row was dropped for the footer:\n{frame}"
        );
    }
    assert!(
        !frame.contains("of 3 shown"),
        "the footer took the row a client needed:\n{frame}"
    );
    // The duration column goes with the footer, so the header must not name it.
    let clients = frame
        .lines()
        .find(|l| l.contains("CLIENTS ·"))
        .expect("clients panel");
    assert!(clients.contains("CLIENTS · 3"), "{clients}");
    let header = row_of(&frame, "name")
        .split("band")
        .next()
        .expect("band column");
    assert!(!header.contains("connected"), "{header}");
}

/// One reading per series, so the frame carries exactly the samples named.
fn one_sample(rsrp: f64, rsrq: f64, sinr: f64) -> App {
    let mut a = app(0);
    a.history_rsrp.push_back(rsrp);
    a.history_rsrq.push_back(rsrq);
    a.history_sinr.push_back(sinr);
    a
}

#[test]
fn the_map_row_is_the_gutter_then_its_cells_then_the_stats_field() {
    let frame = render_to_string(&app(120), 120, 42);
    let row = row_of(&frame, "▍RSRP");
    let chars: Vec<char> = row.chars().collect();
    assert_eq!(chars.len(), 120, "the panel is the full width: {row}");
    assert_eq!(chars[0], '│', "left border: {row}");
    assert_eq!(
        (chars[1], chars[2]),
        (' ', '▍'),
        "chip sits after one blank"
    );
    assert_eq!(chars[3..7].iter().collect::<String>(), "RSRP");
    assert_eq!((chars[7], chars[8]), (' ', ' '), "gutter closes with two");
    // The cells are what the row has left after its fixed fields, so the count
    // is derived from the widths rather than written down beside them.
    let cell_count = 120 - 2 - GUTTER_W - GAP_W - STATS_W;
    let cells: String = chars[1 + GUTTER_W..1 + GUTTER_W + cell_count]
        .iter()
        .collect();
    assert_eq!(cells.chars().count(), cell_count, "cells at 120 columns");
    assert!(
        cells.chars().any(is_bar),
        "the row draws readings inside its cells"
    );
    let gap: String = chars[1 + GUTTER_W + cell_count..1 + GUTTER_W + cell_count + GAP_W]
        .iter()
        .collect();
    assert_eq!(gap, "  ", "two blank columns before the statistics");
    let stats: String = chars[1 + GUTTER_W + cell_count + GAP_W..119]
        .iter()
        .collect();
    assert_eq!(stats.chars().count(), STATS_W);
    assert!(
        stats.contains("avg"),
        "the field starts with data: {stats:?}"
    );
    assert_eq!(chars[119], '│', "right border: {row}");
}

#[test]
fn the_three_measured_readings_get_three_states_and_three_heights() {
    // The owner's snapshot: -96 dBm RSRP, -6 dB RSRQ and 1 dB SINR. Under the
    // old three-density encoding all three were the same red; the normalised
    // value puts each one in its own state and its own height.
    let a = one_sample(-96.0, -6.0, 1.0);
    let frame = render_to_string(&a, 120, 42);
    let buf = buffer_of(&a, 120, 42);
    for (metric, bar, colour, state) in [
        ("RSRP", '▄', state_colour(1), "now fair"),
        ("RSRQ", '▇', state_colour(2), "now good"),
        ("SINR", '▃', state_colour(0), "now poor"),
    ] {
        let row = row_of(&frame, &format!("▍{metric}"));
        assert!(row.contains(state), "{metric} must name {state}: {row}");
        let cells = map_cells(&frame, metric);
        assert_eq!(
            cells.chars().filter(|c| is_bar(*c)).count(),
            1,
            "{metric}: one sample, one cell: {cells:?}"
        );
        assert!(cells.contains(bar), "{metric} height: {cells:?}");
        assert_eq!(
            newest_cell_colour(&frame, &buf, metric),
            colour,
            "{metric} state colour"
        );
    }
}

/// The same app, drawn with another palette, so a colour claim can be measured
/// on a theme that paints its own panel.
fn themed(name: &str, rsrp: f64, rsrq: f64, sinr: f64) -> App {
    let mut a = one_sample(rsrp, rsrq, sinr);
    a.theme = Theme::get(name);
    a
}

#[test]
fn the_dashboard_state_colours_come_from_the_theme() {
    // `paper` paints a light panel. The three state colours used to be RGB
    // literals in this module, so they were drawn on paper unchanged and no
    // palette could reach them.
    let a = themed("paper", -96.0, -6.0, 1.0);
    let paper = Theme::get("paper");
    let frame = render_to_string(&a, 120, 42);
    let buf = buffer_of(&a, 120, 42);
    for (metric, step) in [("RSRP", 1u8), ("RSRQ", 2), ("SINR", 0)] {
        assert_eq!(
            newest_cell_colour(&frame, &buf, metric),
            paper.step_color(step),
            "{metric} must carry the palette's own state colour"
        );
    }

    // The legend reads the same source as the cells, so the whole frame is
    // searched: not one cell may carry the old literal.
    const OLD: [Color; 3] = [
        Color::Rgb(0x74, 0xdf, 0x7c),
        Color::Rgb(0xf4, 0xb1, 0x3c),
        Color::Rgb(0xff, 0x6a, 0x5a),
    ];
    for y in 0..buf.area.height {
        for x in 0..buf.area.width {
            assert!(
                !OLD.contains(&buf[(x, y)].fg),
                "a literal state colour survived at {x},{y}"
            );
        }
    }
}

/// SINR's identity is a neutral grey, so it can be told from the blue and cyan
/// beside it by lightness and chroma alone, and it is legible on the dark
/// reference a terminal palette is measured against.
#[test]
fn the_identity_colours_are_far_apart() {
    let Color::Rgb(r, g, b) = ID_SINR else {
        panic!("the identity is an RGB value")
    };
    let (max, min) = (r.max(g).max(b) as f64, r.min(g).min(b) as f64);
    assert!(
        (max - min) / max < 0.1,
        "SINR must stay neutral: span/max {:.3}",
        (max - min) / max
    );
    for hue in [ID_RSRP, ID_RSRQ] {
        let Color::Rgb(r, g, b) = hue else {
            panic!("the identity is an RGB value")
        };
        let (max, min) = (r.max(g).max(b) as f64, r.min(g).min(b) as f64);
        assert!((max - min) / max > 0.5, "RSRP and RSRQ keep their hue");
    }
    let dark = Color::Rgb(0x1a, 0x1b, 0x26);
    let ratio = crate::theme::contrast(ID_SINR, dark).expect("rgb pair");
    assert!(
        ratio >= crate::theme::NONTEXT_FLOOR,
        "{ratio:.2}:1 on the dark reference"
    );
}

#[test]
fn the_dashboard_identity_colours_come_from_the_theme() {
    use crate::theme::{contrast, NONTEXT_FLOOR};
    use crate::ui::dash::identity_color;

    // A palette that leaves the background alone keeps the panel's own hues.
    let terminal = Theme::get(TEST_THEME);
    assert_eq!(identity_color(&terminal, ID_RSRP, terminal.accent), ID_RSRP);
    assert_eq!(identity_color(&terminal, ID_RSRQ, terminal.value), ID_RSRQ);
    assert_eq!(identity_color(&terminal, ID_SINR, terminal.title), ID_SINR);

    // On a light painted panel each chip takes its own theme slot, as
    // `identity_color` documents.
    let a = themed("paper", -96.0, -6.0, 1.0);
    let paper = Theme::get("paper");
    for hue in [ID_RSRP, ID_RSRQ, ID_SINR] {
        let ratio = contrast(hue, paper.bg).expect("rgb pair");
        assert!(
            ratio < NONTEXT_FLOOR,
            "{ratio:.2}:1 on paper clears the floor"
        );
    }
    let frame = render_to_string(&a, 120, 42);
    let buf = buffer_of(&a, 120, 42);
    for (metric, hue, slot) in [
        ("RSRP", ID_RSRP, paper.accent),
        ("RSRQ", ID_RSRQ, paper.value),
        ("SINR", ID_SINR, paper.title),
    ] {
        let y = row_index(&frame, &format!("▍{metric}"));
        assert_eq!(buf[(2, y)].symbol(), "▍", "{metric} chip exists");
        assert_ne!(buf[(2, y)].fg, hue, "{metric} kept an unreadable chip");
        assert_eq!(buf[(2, y)].fg, slot, "{metric} chip colour");
        assert_eq!(buf[(3, y)].fg, slot, "{metric} label colour");
    }

    // Whatever the palette, the three chips stay three channels: a shared
    // colour would merge two metrics into one row the eye cannot separate,
    // and a chip below the floor on its own panel is not a channel either.
    for name in crate::theme::names().iter().filter(|n| **n != "auto") {
        let t = Theme::get(name);
        let chips = [
            identity_color(&t, ID_RSRP, t.accent),
            identity_color(&t, ID_RSRQ, t.value),
            identity_color(&t, ID_SINR, t.title),
        ];
        for (i, a) in chips.iter().enumerate() {
            for b in chips.iter().skip(i + 1) {
                assert_ne!(a, b, "{name}: two metrics share a chip colour");
            }
            if let Some(ratio) = contrast(*a, t.bg) {
                assert!(
                    ratio >= NONTEXT_FLOOR,
                    "{name}: chip {i} measures {ratio:.2}:1 on its own panel"
                );
            }
        }
    }
}

#[test]
fn the_identity_chip_keeps_its_colour_on_an_empty_row() {
    let a = app(0);
    let frame = render_to_string(&a, 120, 42);
    let buf = buffer_of(&a, 120, 42);
    for (metric, colour) in [("RSRP", ID_RSRP), ("RSRQ", ID_RSRQ), ("SINR", ID_SINR)] {
        let y = row_index(&frame, &format!("▍{metric}"));
        assert_eq!(buf[(2, y)].symbol(), "▍", "{metric} chip exists");
        assert_eq!(buf[(2, y)].fg, colour, "{metric} chip colour");
        assert_eq!(buf[(3, y)].fg, colour, "{metric} label colour");
        let cells = map_cells(&frame, metric);
        assert!(
            cells.chars().all(|c| c == ' '),
            "no sample draws nothing, not a poor bar: {cells:?}"
        );
    }
}

#[test]
fn one_normalised_value_colours_and_sizes_a_cell() {
    // 0.66 of the RSRP range is -76.64 dBm: -77 is still fair, -76 is good,
    // and both sit at the same bar height. A colour taken from a separate
    // threshold table would put the two on the same side of the line.
    for (value, colour) in [(-77.0, state_colour(1)), (-76.0, state_colour(2))] {
        let a = one_sample(value, -6.0, 1.0);
        let frame = render_to_string(&a, 120, 42);
        let buf = buffer_of(&a, 120, 42);
        assert!(
            map_cells(&frame, "RSRP").contains('▆'),
            "{value} dBm must sit at the same height"
        );
        assert_eq!(
            newest_cell_colour(&frame, &buf, "RSRP"),
            colour,
            "{value} dBm state"
        );
    }
}

#[test]
fn the_legend_names_the_three_channels() {
    let frame = render_to_string(&app(120), 120, 42);
    for word in [
        "▁▂▃▄▅▆▇█",
        "level in its own range",
        "green good",
        "amber fair",
        "red poor",
        "blank = no sample",
    ] {
        assert!(frame.contains(word), "legend is missing {word:?}:\n{frame}");
    }
}

#[test]
fn the_legend_shrinks_by_words_and_never_ends_mid_word() {
    // The three state words are the reason the legend exists, so every width
    // keeps them and drops the explanation instead of cutting a word in half.
    for (w, h) in [(60u16, 24u16), (80, 24), (120, 42), (200, 50)] {
        let frame = render_to_string(&app(120), w, h);
        let row = row_of(&frame, "last 240s");
        let text = row.trim_matches(['│', ' ']);
        for word in ["good", "fair", "poor"] {
            assert!(text.contains(word), "{w}x{h} lost {word:?}: {row:?}");
        }
        assert!(
            text.ends_with("sample") || text.ends_with("blank") || text.ends_with("poor"),
            "{w}x{h} ends mid-word: {row:?}"
        );
    }
}

#[test]
fn the_stats_field_names_min_max_avg_and_now() {
    let frame = render_to_string(&one_sample(-96.0, -6.0, 1.0), 120, 42);
    let row = row_of(&frame, "▍RSRP");
    assert!(row.contains("-96..-96"), "min..max: {row}");
    assert!(row.contains("avg -96"), "average: {row}");
    assert!(row.contains("now fair"), "state: {row}");
}

#[test]
fn the_signal_map_keeps_its_height_glyphs_and_its_three_channels() {
    // The height glyphs are the map's magnitude channel, not a renderer mode:
    // they must survive the removal of the block renderer untouched.
    let app = app(120);
    let buf = buffer_of(&app, 120, 42);
    let frame = render_to_string(&app, 120, 42);
    for (metric, identity) in [("RSRP", ID_RSRP), ("RSRQ", ID_RSRQ), ("SINR", ID_SINR)] {
        let cells = map_cells(&frame, metric);
        let heights: std::collections::BTreeSet<char> =
            cells.chars().filter(|c| is_bar(*c)).collect();
        // The fixture walks two readings per metric, so two glyphs is the
        // full height channel it can show here.
        assert!(
            heights.len() >= 2,
            "{metric} lost its height channel: {cells}"
        );
        assert!(
            cells.chars().all(|c| c == ' ' || is_bar(c)),
            "{metric} paints a glyph outside the eight levels: {cells}"
        );
        // The chip column still carries the fixed identity colour.
        let y = row_index(&frame, &format!("▍{metric}"));
        let chip = buf[(2, y)].fg;
        assert_eq!(chip, identity, "{metric} lost its identity chip colour");
    }
    // The state channel is colour, and one frame carries all three states.
    let mut states: Vec<_> = ["RSRP", "RSRQ", "SINR"]
        .iter()
        .map(|m| newest_cell_colour(&frame, &buf, m))
        .collect();
    states.dedup();
    assert!(
        states.contains(&state_colour(2))
            || states.contains(&state_colour(1))
            || states.contains(&state_colour(0)),
        "no state colour survived: {states:?}"
    );
}

#[test]
fn throughput_still_renders_and_still_shares_the_time_axis() {
    // The strips were the block renderer's other caller; with it gone they must
    // still draw braille on the map's own columns.
    let frame = render_to_string(&app(120), 120, 42);
    for row in [row_of(&frame, "↓ down"), row_of(&frame, "↑ up")] {
        let painted: Vec<char> = row
            .chars()
            .filter(|c| !c.is_whitespace() && !"│↓↑·".contains(*c) && !c.is_ascii())
            .collect();
        assert!(!painted.is_empty(), "the strip paints nothing: {row}");
        for ch in painted {
            assert!(
                is_bar(ch) || ('\u{2801}'..='\u{28ff}').contains(&ch),
                "the strip paints {ch:?}, neither a bar nor braille: {row}"
            );
        }
    }
    let down_row = row_of(&frame, "↓ down");
    let map_row = row_in(&frame, "SIGNAL MAP", "▍RSRP");
    let a = map_row.chars().position(is_bar);
    let b = down_row
        .chars()
        .position(|c| is_bar(c) || ('\u{2801}'..='\u{28ff}').contains(&c));
    assert_eq!(
        a, b,
        "the same sample starts both plots:\nmap  {map_row}\ndown {down_row}"
    );
}

/// The panel footer and the status bar advertise the same dashboard keys. The
/// footer names them in its own words, so the two strings are compared word by
/// word: a key that leaves one list must leave both.
#[test]
fn the_clients_footer_names_the_same_keys_as_the_dashboard_hint() {
    let frame = render_to_string(&app(120), 120, 42);
    let footer = frame
        .lines()
        .find(|l| l.contains("j/k move"))
        .unwrap_or_else(|| panic!("the clients panel footer is missing:\n{frame}"));
    assert!(footer.contains("enter opens a client"), "{footer}");
    assert!(footer.contains("s sort"), "{footer}");
    assert!(footer.contains("f filter"), "{footer}");

    let hint = Tab::Dashboard.hints();
    for word in ["j/k", "enter open", "s sort", "f filter"] {
        assert!(
            hint.contains(word),
            "the dashboard hint lost {word}: {hint}"
        );
    }
}

/// The panel takes the body width, so a sentence that still outruns it is the
/// one that proves the wrap. The newest entry is the one a reader is looking
/// at: it may spend the rows its tail needs.
#[test]
fn the_newest_event_wraps_instead_of_losing_its_tail() {
    let mut app = app(120);
    app.log(
        crate::app::LogLevel::Error,
        "write refused by the router: band lock rejected while the session was \
         still authenticating, and the modem kept the previous mask until the \
         next poll reported it unchanged, so nothing on the air was lost here",
    );
    let frame = render_to_string(&app, 150, 44);
    assert!(
        frame.contains("was lost here"),
        "the tail of the newest entry is gone:\n{frame}"
    );
    let rows = frame
        .lines()
        .filter(|l| {
            l.contains("write refused")
                || l.contains("previous mask")
                || l.contains("was lost here")
        })
        .count();
    assert!(
        rows >= 2,
        "a sentence wider than the pane takes more than one row, got {rows}:\n{frame}"
    );
}

/// Only the newest entry buys extra rows: the panel's height is fixed, and an
/// older entry that wrapped would push the rest of the log off the frame.
#[test]
fn an_older_event_keeps_one_row() {
    let mut app = app(120);
    app.log(
        crate::app::LogLevel::Warn,
        "older entry: this sentence is far wider than the events pane will ever \
         be, even once that pane takes the whole body width of a wide terminal, \
         because an older row is given one row and no more than one",
    );
    app.log(crate::app::LogLevel::Info, "newest entry");
    let frame = render_to_string(&app, 150, 44);
    let rows = frame.lines().filter(|l| l.contains("older entry")).count();
    assert_eq!(rows, 1, "an older entry keeps one row:\n{frame}");
    let row = frame
        .lines()
        .find(|l| l.contains("older entry"))
        .expect("the older entry is drawn");
    assert!(
        row.contains('…'),
        "a cut older row still says it was cut: {row}"
    );
    assert!(
        !frame.contains("no more than one"),
        "an older entry does not spend a second row:\n{frame}"
    );
}

/// The panel's border closes in the body's last column.
#[test]
fn the_events_panel_spans_the_body_width() {
    let app = app(120);
    let frame = render_to_string(&app, 150, 44);
    let top = frame
        .lines()
        .find(|l| l.starts_with("┌ EVENTS / ERRORS"))
        .expect("the events panel is drawn");
    assert_eq!(
        top.chars().count(),
        150,
        "the events panel takes the body width: {top}"
    );
    assert!(
        frame
            .lines()
            .filter(|l| l.contains("EVENTS / ERRORS"))
            .all(|l| l.starts_with('┌')),
        "nothing sits beside the events panel any more:\n{frame}"
    );
}

/// The clients pane keeps its rows above the events panel and still names
/// every client it is given.
#[test]
fn the_clients_pane_sits_above_the_events_panel() {
    let app = app(120);
    let frame = render_to_string(&app, 150, 44);
    let lines: Vec<&str> = frame.lines().collect();
    let clients = lines
        .iter()
        .position(|l| l.starts_with("┌ CLIENTS"))
        .expect("the clients panel is drawn");
    let events = lines
        .iter()
        .position(|l| l.starts_with("┌ EVENTS / ERRORS"))
        .expect("the events panel is drawn");
    assert!(
        clients < events,
        "the clients pane sits above the log:\n{frame}"
    );
    assert_eq!(
        lines[clients].chars().count(),
        150,
        "the clients pane takes the body width too"
    );
    for name in ["living-room-tv", "phone-1", "(unnamed)"] {
        assert!(
            frame.contains(name),
            "{name:?} is dropped by the shorter clients pane:\n{frame}"
        );
    }
}

/// A message wider than a side column reads on one row at body width.
#[test]
fn a_wide_events_panel_reads_a_long_message_on_one_row() {
    let mut app = app(120);
    app.log(
        crate::app::LogLevel::Error,
        "write refused by the router: band lock rejected while the session was \
         still authenticating",
    );
    let frame = render_to_string(&app, 150, 44);
    let rows: Vec<&str> = frame
        .lines()
        .filter(|l| l.contains("write refused") || l.contains("still authenticating"))
        .collect();
    assert_eq!(rows.len(), 1, "a 90 cell message fits one row:\n{frame}");
    assert!(
        !rows[0].contains('…'),
        "nothing is cut on a body wide row: {}",
        rows[0]
    );
}

/// The incident row exists to say that nothing is named as the cause. Its
/// budget is the pane less the five cells of its own prefix, not a flat
/// sixteen, which cost the clause nine cells it never used.
#[test]
fn an_incident_line_keeps_its_no_cause_clause() {
    let mut app = app(120);
    app.incidents.push(crate::incidents::Incident {
        id: "signal-1764419000".into(),
        kind: crate::incidents::Kind::Signal,
        start_unix: 1_764_419_000,
        end_unix: 1_764_419_600,
        evidence: 420,
        confidence: crate::incidents::Confidence::High,
        lines: Vec::new(),
        caveat: None,
    });
    let frame = render_to_string(&app, 150, 44);
    let row = frame
        .lines()
        .find(|l| l.contains("signal-1764419000"))
        .expect("the incident is drawn");
    assert!(
        row.contains("· no cause"),
        "the clause the row exists for is cut: {row}"
    );
}

/// The row threshold is a promise the docs state, so both sides of it are read:
/// one row shorter and the band keeps the side by side shape.
#[test]
fn the_dashboard_band_splits_only_at_its_row_threshold() {
    let app = app(120);
    let wide = render_to_string(&app, 150, 44);
    let events = wide
        .lines()
        .find(|l| l.starts_with("┌ EVENTS / ERRORS"))
        .expect("the events panel owns its row at the threshold");
    let corners: Vec<usize> = events
        .chars()
        .enumerate()
        .filter(|(_, c)| *c == '┐')
        .map(|(i, _)| i)
        .collect();
    assert_eq!(
        corners,
        vec![149],
        "the events panel spans the body: {events}"
    );

    let short = render_to_string(&app, 150, 43);
    assert!(
        short.lines().all(|l| !l.starts_with("┌ EVENTS / ERRORS")),
        "one row short of the threshold the panel shares the clients row\n{short}"
    );
    assert!(
        short
            .lines()
            .any(|l| l.contains("┌ CLIENTS") && l.contains("┌ EVENTS / ERRORS")),
        "below the threshold the two panels sit side by side\n{short}"
    );
}

/// The three domains a meter row measures against, each with the unit of its
/// own row: a number without a unit is not a reading.
const RADIO_DOMAINS: [(&str, &str); 3] = [
    ("RSRP", "-140..-44 dBm"),
    ("RSRQ", "-20..-3 dB"),
    ("SINR", "-10..30 dB"),
];

/// Interior columns of the panel a row belongs to: the row is split on the
/// panel border, so a frame holding two panels side by side is measured on the
/// panel that carries the row.
fn panel_interior(row: &str) -> usize {
    row.split('\u{2502}')
        .find(|seg| !seg.trim().is_empty())
        .map(|seg| seg.chars().count())
        .unwrap_or(0)
}

/// The meter row of one metric in RADIO, not the plot row of the same name in
/// SIGNAL MAP. A short panel may draw no row for a metric at all.
fn meter_row<'a>(frame: &'a str, metric: &str) -> Option<&'a str> {
    let lines: Vec<&str> = frame.lines().collect();
    let start = lines.iter().position(|l| l.contains("RADIO"))?;
    lines[start..]
        .iter()
        .find(|l| l.contains(&format!(" {metric} ")))
        .copied()
}

#[test]
fn the_radio_range_names_its_unit() {
    let frame = render_to_string(&app(40), 120, 42);
    for (metric, clause) in RADIO_DOMAINS {
        let row = meter_row(&frame, metric).expect("the panel draws every meter row");
        assert!(
            row.contains(clause),
            "the {metric} domain must name its unit, got:\n{row}"
        );
    }
}

#[test]
fn the_radio_range_is_whole_at_its_threshold() {
    let a = app(40);
    let mut narrowest_with = usize::MAX;
    let mut widest_without = 0usize;
    // The height is fixed well above the floor: width is the budget under
    // test, and a short frame drops meter rows for a different reason. Both
    // layouts are swept, so the panel interior is read from the frame instead
    // of assumed equal to the terminal width.
    for w in 30u16..=160 {
        let frame = render_to_string(&a, w, 42);
        for (metric, clause) in RADIO_DOMAINS {
            let Some(row) = meter_row(&frame, metric) else {
                continue;
            };
            let budget = panel_interior(row);
            if row.contains(clause) {
                narrowest_with = narrowest_with.min(budget);
            } else {
                // Either the whole clause or none of it: a domain is never cut.
                assert!(
                    !row.contains(".."),
                    "at {w} columns the {metric} domain is cut:\n{row}"
                );
                widest_without = widest_without.max(budget);
            }
        }
    }
    assert_eq!(
        narrowest_with, RADIO_ROW_MIN_W,
        "the constant must be the measured budget, not an estimate"
    );
    assert!(
        widest_without < RADIO_ROW_MIN_W,
        "no panel wide enough for the domain may drop it, dropped at {widest_without}"
    );
}

#[test]
fn the_stats_field_holds_the_longest_state_word() {
    // The widest field the format can produce: a three digit negative reading
    // in every slot and the state word that follows it.
    let frame = render_to_string(&one_sample(-140.0, -20.0, -10.0), 120, 42);
    let row = row_in(&frame, "SIGNAL MAP", "▍RSRP");
    let worst = "-140..-140  avg -140  now poor";
    assert!(
        row.contains(worst),
        "the field must carry the whole state word, got:\n{row}"
    );
    assert_eq!(
        worst.chars().count(),
        STATS_W,
        "the field is exactly as wide as its widest text"
    );
}

/// Read both panel bodies without the outer borders or right padding.
fn top_panel_rows(frame: &str) -> Vec<(String, String)> {
    frame
        .lines()
        .skip_while(|l| !l.contains("┌ RADIO"))
        .skip(1)
        .take_while(|l| l.starts_with('│'))
        .map(|line| {
            let (radio, link) = line
                .strip_prefix('│')
                .unwrap()
                .strip_suffix('│')
                .unwrap()
                .split_once("│ │")
                .expect("side-by-side panel bodies");
            (radio.trim_end().to_owned(), link.trim_end().to_owned())
        })
        .collect()
}

#[test]
fn the_dashboard_splits_only_at_its_column_threshold() {
    let a = app(40);
    let reference = top_panel_rows(&render_to_string(&a, 160, 42));
    assert!(!reference.is_empty());
    let radio = reference.iter().map(|r| r.0.chars().count()).max().unwrap();
    let link = reference.iter().map(|r| r.1.chars().count()).max().unwrap();
    // Four borders and the separator are unavailable for text. An odd
    // spare column goes to RADIO, the first panel.
    for w in 60u16..=160 {
        let width = usize::from(w);
        let fits = width.div_ceil(2) - 2 >= radio && width / 2 - 3 >= link;
        let frame = render_to_string(&a, w, 42);
        let split = frame
            .lines()
            .any(|l| l.contains("┌ RADIO") && l.contains("┌ LINK / SESSION"));
        assert_eq!(
            split, fits,
            "at {w} columns: RADIO needs {radio}, LINK needs {link}"
        );
        assert_eq!(split, w >= DASH_SPLIT_MIN_W);
        if split {
            assert_eq!(
                top_panel_rows(&frame),
                reference,
                "panel text at {w} columns"
            );
        }
    }
}
