//! The dashboard, checked on the rendered buffer.
//!
//! These tests read the frame the way a person does: rows are found by their
//! labels, and a column is a character position. Nothing here reaches the
//! network. The signal map is drawn alone at a fixed width for the tests that
//! measure its geometry, so where `adapt` places it on the dashboard cannot
//! move the row they read. The map's three channels are checked separately:
//! the glyph height must carry the reading without colour, and the colour is
//! read from the buffer where the state channel lives.

use crate::app::{App, Tab};
use crate::theme::{GraphStyle, Theme};
use crate::ui::dash::{
    dash_layout, dash_throughput, metric_rows, signal_map, DashNeeds, Mode, DASH_THREE_COL_MAX_H,
    DASH_THREE_COL_W, DASH_TWO_COL_W, GAP_W, GUTTER_W, MAP_ROWS, STATS_W,
};
use crate::ui::{render_to_string, tab_from_key};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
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
    // The rows sit under the title line, which may name the same word.
    lines[start + 1..]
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

/// One panel drawn alone into a `width` x `height` buffer.
fn panel_buffer(width: u16, height: u16, draw: impl FnOnce(&mut ratatui::Frame, Rect)) -> Buffer {
    let backend = ratatui::backend::TestBackend::new(width, height);
    let mut terminal = ratatui::Terminal::new(backend).expect("test terminal");
    terminal.draw(|f| draw(f, f.area())).expect("draw panel");
    terminal.backend().buffer().clone()
}

fn text_of(buf: &Buffer) -> String {
    let mut out = String::new();
    for y in 0..buf.area.height {
        for x in 0..buf.area.width {
            out.push_str(buf[(x, y)].symbol());
        }
        out.push('\n');
    }
    out
}

/// The signal map alone, as tall as the dashboard draws it and with the
/// statistics field the dashboard gives a panel of that width.
fn map_buffer(app: &App, width: u16) -> Buffer {
    panel_buffer(width, MAP_ROWS, |f, r| {
        signal_map(
            f,
            r,
            app,
            Mode {
                stats: width >= 110,
            },
        )
    })
}

fn map_frame(app: &App, width: u16) -> String {
    text_of(&map_buffer(app, width))
}

/// The dashboard's THROUGHPUT panel alone.
fn throughput_frame(app: &App, width: u16, height: u16) -> String {
    text_of(&panel_buffer(width, height, |f, r| {
        dash_throughput(f, r, app)
    }))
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
    let narrow = map_frame(&app(120), 80);
    assert!(narrow.contains("last 240s"), "{narrow}");
    let wide = map_frame(&app(120), 200);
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
    let frame = map_frame(&app(10), 200);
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
    let frame = map_frame(&a, 200);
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
    let frame = map_frame(&app(120), 200);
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
fn the_insight_line_is_derived_and_disappears_when_samples_are_short() {
    let short = map_frame(&app(5), 120);
    assert!(!short.contains("worst"), "{short}");

    let long = map_frame(&app(120), 120);
    assert!(long.contains("worst"), "{long}");
    assert!(long.contains("dips"), "{long}");
}

#[test]
fn every_key_that_existed_still_works() {
    // `g graph` is not in the list: the renderer has no choice left to cycle,
    // so the key was retired with the modes it used to switch between. The
    // program's keys answer from the full view and its bar leaves them to the
    // help; the bar keeps the way out and the help.
    let a = app(4);
    for c in ['v', 'r', 'P', 'e', 'i'] {
        let (code, mods) = crate::keys::Chord::Key(c).key_event().unwrap();
        let mods = if c.is_ascii_uppercase() {
            ratatui::crossterm::event::KeyModifiers::SHIFT
        } else {
            mods
        };
        assert_eq!(
            crate::keys::admit(&a, code, mods),
            crate::keys::Admit::Yes,
            "{c}"
        );
    }
    let frame = render_to_string(&a, 212, 50);
    for key in ["q quit", "? help"] {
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
    let frame = map_frame(&app(120), 120);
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
    let frame = map_frame(&a, 120);
    let buf = map_buffer(&a, 120);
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
    let frame = map_frame(&a, 120);
    let buf = map_buffer(&a, 120);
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
    let frame = map_frame(&a, 120);
    let buf = map_buffer(&a, 120);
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
    let frame = map_frame(&a, 120);
    let buf = map_buffer(&a, 120);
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
        let frame = map_frame(&a, 120);
        let buf = map_buffer(&a, 120);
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
    let frame = map_frame(&app(120), 120);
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
    for w in [60u16, 80, 120, 200] {
        let frame = map_frame(&app(120), w);
        let row = row_of(&frame, "last 240s");
        let text = row.trim_matches(['│', ' ']);
        for word in ["good", "fair", "poor"] {
            assert!(text.contains(word), "{w} lost {word:?}: {row:?}");
        }
        assert!(
            text.ends_with("sample") || text.ends_with("blank") || text.ends_with("poor"),
            "{w} ends mid-word: {row:?}"
        );
    }
}

#[test]
fn the_stats_field_names_min_max_avg_and_now() {
    let frame = map_frame(&one_sample(-96.0, -6.0, 1.0), 120);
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
    let buf = map_buffer(&app, 120);
    let frame = map_frame(&app, 120);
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
    let frame = render_to_string(&app, 120, 42);
    // The wrapped rows of the entry, borders and indent stripped, read as the
    // stored sentence.
    let rows: Vec<&str> = frame
        .lines()
        .skip_while(|l| !l.contains("write refused"))
        .take_while(|l| !l.contains("session live") && !l.starts_with('└'))
        .collect();
    let joined = rows
        .iter()
        .map(|l| {
            let inner = l.trim_matches(|c| c == '│' || c == ' ');
            inner.trim_start_matches("0s error").trim()
        })
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        joined.ends_with("nothing on the air was lost here"),
        "the tail of the newest entry is gone: {joined}\n{frame}"
    );
    assert!(
        rows.len() >= 2,
        "a sentence wider than the pane takes more than one row, got {}:\n{frame}",
        rows.len()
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
    let frame = render_to_string(&app, 120, 42);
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

/// Below the two-column width the panel's border closes in the body's last
/// column.
#[test]
fn the_events_panel_spans_a_one_column_body() {
    let app = app(120);
    let frame = render_to_string(&app, 120, 42);
    let top = frame
        .lines()
        .find(|l| l.starts_with("┌ EVENTS / ERRORS"))
        .expect("the events panel is drawn");
    assert_eq!(
        top.chars().count(),
        120,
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

/// A message wider than a side column reads on one row at body width.
#[test]
fn a_wide_events_panel_reads_a_long_message_on_one_row() {
    let mut app = app(120);
    app.log(
        crate::app::LogLevel::Error,
        "write refused by the router: band lock rejected while the session was \
         still authenticating",
    );
    let frame = render_to_string(&app, 120, 42);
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
    let frame = render_to_string(&app, 120, 42);
    let row = frame
        .lines()
        .find(|l| l.contains("signal-1764419000"))
        .expect("the incident is drawn");
    assert!(
        row.contains("· no cause"),
        "the clause the row exists for is cut: {row}"
    );
}

#[test]
fn the_stats_field_holds_the_longest_state_word() {
    // The widest field the format can produce: a three digit negative reading
    // in every slot and the state word that follows it.
    let frame = map_frame(&one_sample(-140.0, -20.0, -10.0), 120);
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

/// The panel whose top border carries `title`, as (first row, column, rows
/// tall including both borders), read from the frame.
fn panel_at(frame: &str, title: &str) -> Option<(usize, usize, usize)> {
    let lines: Vec<Vec<char>> = frame.lines().map(|l| l.chars().collect()).collect();
    let needle: Vec<char> = title.chars().collect();
    for (y, row) in lines.iter().enumerate() {
        let Some(x) = row
            .windows(needle.len())
            .position(|w| w == needle.as_slice())
        else {
            continue;
        };
        // The corner sits two cells left of the title text.
        let x = x.checked_sub(2)?;
        let tall = lines[y + 1..]
            .iter()
            .take_while(|r| matches!(r.get(x), Some('│' | '┃')))
            .count();
        return Some((y, x, tall + 2));
    }
    None
}

#[test]
fn every_panel_is_drawn_once() {
    for (w, h) in [(200u16, 55u16), (240, 40), (150, 44)] {
        let frame = render_to_string(&app(120), w, h);
        for title in [
            "METRICS ·",
            "DEVICES ·",
            "EVENTS / ERRORS",
            "COUNTERS ·",
            "FRESHNESS ·",
            "THROUGHPUT ·",
            "SIGNAL MAP ·",
        ] {
            assert_eq!(
                frame.matches(title).count(),
                1,
                "{w}x{h}: {title} must own exactly one panel:\n{frame}"
            );
        }
    }
}

#[test]
fn the_throughput_paints_solid_columns_on_the_map_grid() {
    // Both plots resample the same store onto the same cells at the same panel
    // width, so one sample starts the same column in both.
    for (samples, width) in [(40usize, 120u16), (120, 200), (10, 90)] {
        let a = app(samples);
        let tput = throughput_frame(&a, width, 12);
        let map = map_frame(&a, width);
        for row in [row_of(&tput, "│ ↓ "), row_of(&tput, "│ ↑ ")] {
            for ch in row.chars().filter(|c| !c.is_ascii() && !"│↓↑".contains(*c)) {
                assert!(is_bar(ch), "{width}: the strip paints {ch:?}: {row}");
            }
        }
        // The bottom row of the download band always draws a floor glyph.
        let floor = row_of(&tput, "│  0 ");
        let map_row = row_of(&map, "▍RSRP");
        assert_eq!(
            floor.chars().position(is_bar),
            map_row.chars().position(is_bar),
            "{samples} samples at {width}:\nmap  {map_row}\ndown {floor}"
        );
    }
}

#[test]
fn the_throughput_grows_with_height() {
    let short = render_to_string(&app(120), 150, 36);
    let tall = render_to_string(&app(120), 150, 60);
    let (_, _, a) = panel_at(&short, "THROUGHPUT ·").expect("drawn at 150x36");
    let (_, _, b) = panel_at(&tall, "THROUGHPUT ·").expect("drawn at 150x60");
    assert!(b > a, "24 more rows must reach the chart: {a} then {b}");
    let bands = |f: &str| f.lines().filter(|l| l.contains('█')).count();
    assert!(bands(&tall) > bands(&short), "the extra rows hold bars");
}

/// The latency row reads the Network tab's window, not the router ring, so the
/// title names both spans, and the source legend goes when its column does.
#[test]
fn the_metrics_title_names_the_window_of_each_source() {
    let app = app(120);
    let top = |w: u16| {
        let frame = render_to_string(&app, w, 55);
        frame
            .lines()
            .find(|l| l.contains("METRICS"))
            .expect("metrics panel")
            .to_string()
    };
    let wide = top(200);
    assert!(
        wide.contains("router 4 min · latency 1 min (Network tab)"),
        "{wide}"
    );
    assert!(wide.contains("src r router"), "{wide}");
    let narrow = top(86);
    assert!(narrow.contains("METRICS · router"), "{narrow}");
    assert!(!narrow.contains("src r"), "{narrow}");
}

/// The radio panel is the map alone or the map with its whole history: never
/// a height between, which would pad the map with blank rows.
#[test]
fn the_radio_panel_never_stops_between_the_map_and_its_history() {
    let counters = |_: u16| 6u16;
    let mut refits = 0;
    for (devices, events) in [(4u16, 4u16), (30, 12)] {
        let needs = DashNeeds {
            metrics: 10,
            devices,
            events,
            counters: &counters,
            fresh: 6,
        };
        for w in (80u16..=240).step_by(10) {
            for h in 20u16..=80 {
                let area = Rect::new(0, 0, w, h);
                let Some(r) = dash_layout(area, needs).radio else {
                    continue;
                };
                assert!(
                    r.height <= MAP_ROWS
                        || r.height >= MAP_ROWS + crate::ui::dash::HISTORY_MIN_ROWS,
                    "{w}x{h} ({devices} devices): radio {} rows",
                    r.height
                );
                refits += usize::from(r.height == MAP_ROWS);
            }
        }
    }
    assert!(refits > 0, "the sweep reaches the map-only height");
}

#[test]
fn the_dashboard_columns_follow_their_thresholds() {
    let counters = |_: u16| 6u16;
    let needs = DashNeeds {
        metrics: 10,
        devices: 8,
        events: 6,
        counters: &counters,
        fresh: 6,
    };
    // The dashboard area is the body under the head line plus that line.
    let at = |w: u16, body: u16| {
        dash_layout(
            Rect {
                x: 0,
                y: 0,
                width: w,
                height: body + 1,
            },
            needs,
        )
        .columns
    };
    assert_eq!(at(DASH_TWO_COL_W - 1, 40), 1);
    assert_eq!(at(DASH_TWO_COL_W, 40), 2);
    assert_eq!(at(DASH_THREE_COL_W - 1, 40), 2);
    assert_eq!(at(DASH_THREE_COL_W, DASH_THREE_COL_MAX_H - 1), 3);
    assert_eq!(at(DASH_THREE_COL_W, DASH_THREE_COL_MAX_H), 2);
    // The frame agrees: the header, tab bar, head line and status row are the
    // four rows that are not body.
    let one = render_to_string(&app(120), DASH_TWO_COL_W - 1, 40);
    assert!(!row_of(&one, "METRICS ·").contains("DEVICES ·"), "{one}");
    let two = render_to_string(&app(120), DASH_TWO_COL_W, 40);
    assert!(row_of(&two, "METRICS ·").contains("DEVICES ·"), "{two}");
    let three = render_to_string(&app(120), DASH_THREE_COL_W, DASH_THREE_COL_MAX_H + 3);
    let top = row_of(&three, "METRICS ·");
    assert!(
        top.contains("DEVICES ·") && top.contains("THROUGHPUT ·"),
        "{three}"
    );
}

/// The map and THROUGHPUT read one clock: in a one-column body the same read
/// starts both plots on the same terminal column, with a partial or a full
/// history.
#[test]
fn signal_map_and_throughput_share_one_time_axis() {
    for samples in [40, 120] {
        for (w, h) in [(120u16, 42u16), (100, 46), (86, 60)] {
            let frame = render_to_string(&app(samples), w, h);
            let down_row = row_of(&frame, "│ ↓ ");
            let map_row = row_in(&frame, "SIGNAL MAP", "▍RSRP");
            // Absolute column of the first drawn cell in each row: the two
            // plots must start their bar on the same column, not merely look
            // similar.
            let a = map_row.chars().position(is_bar);
            let b = down_row.chars().position(is_bar);
            let (a, b) = (
                a.expect("the map draws a bar"),
                b.expect("the strip draws a bar"),
            );
            assert_eq!(
                a, b,
                "{samples} reads at {w}x{h}: the same read must start the same \
                 column in both plots:\nmap  {map_row}\ndown {down_row}"
            );
        }
    }
}

/// Each direction is drawn to its own scale: an upload a twentieth of the
/// download gets a ceiling a twentieth as high, so its band paints the same
/// heights as the download band instead of a sliver on the floor.
#[test]
fn each_throughput_band_reaches_its_own_peak() {
    let mut a = app(120);
    let dl: Vec<f64> = a.history_dl.iter().copied().collect();
    a.history_ul = dl.iter().map(|v| v / 20.0).collect();
    let frame = render_to_string(&a, 120, 46);
    let bars = |label: &str| -> String {
        row_of(&frame, label)
            .chars()
            .filter(|c| is_bar(*c))
            .collect()
    };
    let (down, up) = (bars("│ ↓ "), bars("│ ↑ "));
    assert!(!down.is_empty(), "the download top row paints:\n{frame}");
    assert_eq!(down, up, "the upload is drawn to its own scale:\n{frame}");
    assert!(
        frame.contains("↓ 10M") && frame.contains("↑ 500k"),
        "{frame}"
    );
}

/// THROUGHPUT draws solid bars for both directions, and the newest read
/// lands on the map's newest column.
#[test]
fn throughput_still_renders_and_still_shares_the_time_axis() {
    let frame = render_to_string(&app(120), 120, 42);
    for row in [row_of(&frame, "│ ↓ "), row_of(&frame, "│ ↑ ")] {
        let painted: Vec<char> = row
            .chars()
            .filter(|c| !c.is_whitespace() && !"│↓↑·".contains(*c) && !c.is_ascii())
            .collect();
        assert!(!painted.is_empty(), "the strip paints nothing: {row}");
        assert!(
            painted.iter().all(|c| is_bar(*c)),
            "the strip paints something other than a bar: {row}"
        );
    }
    let last = |row: &str| {
        row.chars()
            .collect::<Vec<_>>()
            .iter()
            .rposition(|c| is_bar(*c))
    };
    let map_row = row_in(&frame, "SIGNAL MAP", "▍RSRP");
    let down_row = row_of(&frame, "│ ↓ ");
    assert_eq!(
        last(map_row),
        last(down_row),
        "the newest read ends both plots:\nmap  {map_row}\ndown {down_row}"
    );
}

/// From the height the approved one-column layout fills, the signal map is on
/// the Dashboard at every taller height.
#[test]
fn the_signal_map_stays_on_a_one_column_dashboard() {
    for w in [100u16, 120, 129] {
        for h in 36u16..=70 {
            let frame = render_to_string(&app(120), w, h);
            assert!(
                frame.contains("SIGNAL MAP"),
                "{w}x{h} has no signal map:\n{frame}"
            );
        }
    }
}

/// No errors is one line inside EVENTS / ERRORS, not a panel of its own, and
/// the line counts what `on_error` records.
#[test]
fn the_errors_fold_into_one_line_of_the_events_panel() {
    let mut a = app(120);
    let frame = render_to_string(&a, 120, 42);
    assert_eq!(frame.matches("ERRORS").count(), 1, "{frame}");
    assert_eq!(frame.matches(" errors 0 · warnings ").count(), 1, "{frame}");
    let row = row_in(&frame, "EVENTS / ERRORS", "errors 0");
    assert!(row.contains("│ errors 0 · warnings "), "{row}");
    assert!(!frame.contains("not exposed by this firmware"), "{frame}");
    a.on_error("read refused".to_string());
    let frame = render_to_string(&a, 120, 42);
    assert_eq!(frame.matches(" errors 1 · warnings ").count(), 1, "{frame}");
    assert!(!frame.contains(" errors 0 "), "{frame}");
}

/// The radio identity is stated once, in the head line, and the WAN address
/// belongs to the Device tab.
#[test]
fn the_dashboard_states_band_and_pci_once_and_no_wan_address() {
    let a = app(120);
    let wan = a
        .snap
        .as_ref()
        .and_then(|s| s.device.wan_ip.clone())
        .expect("fixture WAN");
    for (w, h) in [(120u16, 42u16), (150, 44), (200, 55), (240, 40)] {
        let frame = render_to_string(&a, w, h);
        let head = frame.lines().nth(2).expect("the head line");
        assert!(
            head.contains("LTE B1") && head.contains("PCI 481"),
            "{w}x{h}: {head}"
        );
        assert_eq!(frame.matches("LTE B1").count(), 1, "{w}x{h}:\n{frame}");
        assert_eq!(frame.matches("PCI 481").count(), 1, "{w}x{h}:\n{frame}");
        assert!(!frame.contains(&wan), "{w}x{h}:\n{frame}");
    }
}

/// DEVICES comes before EVENTS / ERRORS in every layout: above it when the
/// panels stack, at the head of its column otherwise. A stacked DEVICES takes
/// the body width, and every device is named.
#[test]
fn the_devices_panel_comes_before_the_events_panel() {
    let a = app(120);
    for (w, h) in [(100u16, 24u16), (120, 34), (120, 42), (129, 42), (150, 44)] {
        let frame = render_to_string(&a, w, h);
        let (dy, dx, _) = panel_at(&frame, "DEVICES ·").expect("devices");
        let (ey, ex, _) = panel_at(&frame, "EVENTS / ERRORS").expect("events");
        if dx == ex {
            assert!(dy < ey, "{w}x{h}: devices above events:\n{frame}");
            let top: String = frame.lines().nth(dy).expect("devices top").into();
            assert_eq!(top.chars().count(), usize::from(w), "{w}x{h}");
        } else {
            assert!(dy <= ey, "{w}x{h}: devices head their column:\n{frame}");
        }
        // At 24 rows the list scrolls under the cursor; from 34 it is whole.
        if h < 34 {
            continue;
        }
        for name in [
            "living-room-tv",
            "phone-1",
            "(unnamed)",
            "desk-pc",
            "nas-box",
        ] {
            assert!(frame.contains(name), "{w}x{h}: {name} dropped:\n{frame}");
        }
    }
}

/// Each history band of the RADIO panel names its range with its unit, and a
/// panel without the statistics field drops the clause whole.
#[test]
fn the_radio_history_ranges_name_their_units() {
    let a = app(120);
    let frame = render_to_string(&a, 200, 55);
    let sinr = row_in(&frame, "┌ RADIO ·", "│ SINR ");
    let rsrp = row_in(&frame, "┌ RADIO ·", "│ RSRP ");
    assert!(sinr.contains(" dB ") && sinr.contains(".."), "{sinr}");
    assert!(rsrp.contains(" dBm ") && rsrp.contains(".."), "{rsrp}");
    for row in [sinr, rsrp] {
        assert!(!row.contains('…'), "the range is never cut: {row}");
    }
    let tall = MAP_ROWS + crate::ui::dash::HISTORY_MIN_ROWS + 6;
    let narrow = text_of(&panel_buffer(100, tall, |f, r| {
        crate::ui::dash::radio_panel(f, r, &a)
    }));
    assert!(
        narrow.contains("RADIO ·"),
        "the history is drawn:\n{narrow}"
    );
    assert!(
        !narrow.lines().any(|l| l.contains("..")),
        "no range clause without the field:\n{narrow}"
    );
}

#[test]
fn no_blank_run_in_the_body_exceeds_two_rows() {
    // A blank row has no panel wall: rows the panels could not use. Content
    // bound panels may leave a little, never a band of unused screen.
    for (w, h) in [
        (80u16, 24u16),
        (100, 30),
        (120, 36),
        (120, 42),
        (150, 44),
        (160, 45),
        (200, 55),
        (240, 40),
        (240, 70),
    ] {
        let frame = render_to_string(&app(120), w, h);
        let lines: Vec<&str> = frame.lines().collect();
        let mut run = 0;
        for line in &lines[3..lines.len() - 1] {
            let wall = line.chars().any(|c| "│┃┌┐└┘┏┓┗┛".contains(c));
            run = if wall { 0 } else { run + 1 };
            assert!(run <= 2, "{w}x{h} leaves {run} blank rows:\n{frame}");
        }
    }
}

#[test]
fn the_device_columns_hold_what_the_firmware_sent() {
    let frame = render_to_string(&app(120), 200, 55);
    let header = row_of(&frame, "┃   name")
        .split('┃')
        .nth(1)
        .expect("the device table");
    assert!(header.contains("ip"), "{header}");
    assert!(header.contains("band/link"), "{header}");
    // `Client` in the model carries no rssi and no rate: no column stands in
    // for a reading the firmware never sent.
    assert!(!header.contains("rssi"), "{header}");
    assert!(!header.contains("rate"), "{header}");
}

#[test]
fn the_device_count_is_the_network_tabs_count() {
    let a = app(120);
    let s = a.snap.as_ref().expect("fixture");
    let total = crate::ui::tabs::host_total(s);
    let frame = render_to_string(&a, 120, 36);
    assert!(
        frame.contains(&format!("devices {total} (")),
        "head line count:\n{frame}"
    );
    assert!(
        frame.contains(&format!("DEVICES · {total} ·")),
        "panel count:\n{frame}"
    );
    for name in [
        "living-room-tv",
        "phone-1",
        "(unnamed)",
        "desk-pc",
        "nas-box",
    ] {
        assert!(frame.contains(name), "{name} missing at 120x36:\n{frame}");
    }
}

#[test]
fn enter_opens_the_clients_tab_on_the_selected_device() {
    // A Wi-Fi row and a cable row: both are selectable and both open.
    for at in [1usize, 3] {
        let mut a = app(120);
        a.dash_cursor(at as isize);
        let rows = crate::ui::hosts_view::dash_rows(&a);
        let wanted = rows[at].key();
        assert!(a.dash_open_client());
        assert_eq!(a.tab, Tab::Clients);
        let rows = crate::ui::hosts_view::host_rows(&a);
        let shown = a.selected_host(&rows).and_then(|i| rows[i].key());
        assert_eq!(shown, wanted, "row {at}");
    }
}

#[test]
fn a_metric_row_prints_its_spread_and_its_sample_count() {
    let mut a = app(0);
    for v in 1..=20 {
        a.history_sinr.push_back(f64::from(v));
    }
    let rows = metric_rows(&a);
    let sinr = rows.iter().find(|r| r.label == "SINR").expect("SINR row");
    let s = sinr.stats.expect("a spread");
    // Nearest rank: the 10th and the 19th of twenty sorted samples.
    assert_eq!((s.min, s.p50, s.p95, s.max), (1.0, 10.0, 19.0, 20.0));
    assert_eq!(sinr.samples, 20);
    assert_eq!(sinr.capacity, crate::app::HISTORY);
    let snap_sinr = a
        .snap
        .as_ref()
        .and_then(|s| s.signal.sinr_db)
        .map(f64::from);
    assert_eq!(sinr.now, snap_sinr, "now is the snapshot's reading");
    let frame = render_to_string(&a, 120, 42);
    let row = row_in(&frame, "METRICS", "SINR");
    for cell in [
        "1.0",
        "10.0",
        "19.0",
        "20.0",
        &format!("20/{}", crate::app::HISTORY),
    ] {
        assert!(row.contains(cell), "{cell}: {row}");
    }
    // An empty ring is still collecting, not a zero.
    let rsrq = row_in(&frame, "METRICS", "RSRQ");
    assert!(rsrq.contains("collecting"), "{rsrq}");
}

#[test]
fn latency_reads_the_network_tab_or_says_it_was_not_measured() {
    use crate::network::*;
    let mut a = app(40);
    let frame = render_to_string(&a, 120, 42);
    let row = row_in(&frame, "METRICS", "latency");
    assert!(row.contains("not measured"), "{row}");
    assert!(!row.contains(" 0.0"), "no measurement is no zero: {row}");

    a.net.target("test.invalid").unwrap();
    let target = a.net.key().unwrap().target.clone();
    a.net.replay_frame(64, None);
    for i in 1..=20u32 {
        let at = u64::from(i) * 1000;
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
            ProbeOutcome::Success,
            Some(f64::from(i)),
        ));
    }
    let net = a.net.stats();
    let rows = metric_rows(&a);
    let lat = rows.iter().find(|r| r.label == "latency").expect("row");
    assert_eq!(lat.src, "n");
    assert_eq!(lat.samples, net.replies as usize);
    assert_eq!(lat.stats.map(|s| s.p95), net.p95_ms);
    let frame = render_to_string(&a, 120, 42);
    let row = row_in(&frame, "METRICS", "latency");
    assert!(!row.contains("not measured"), "{row}");
    assert!(
        row.contains(&format!("{}/{}", net.replies, net.attempts)),
        "{row}"
    );
}

#[test]
fn endc_alone_never_reads_as_an_nr_leg() {
    let mut a = app(40);
    let s = a.snap.as_mut().expect("fixture");
    s.connection.endc = true;
    s.signal.nr = None;
    let frame = render_to_string(&a, 160, 45);
    let head = frame.lines().nth(2).expect("the head line");
    assert!(head.contains("ENDC on, no NR reading"), "{head}");
    assert!(!head.contains("+ NR"), "{head}");

    let s = a.snap.as_mut().expect("fixture");
    s.signal.nr = Some(crate::model::Nr {
        band: Some("n78".into()),
        ..Default::default()
    });
    let frame = render_to_string(&a, 160, 45);
    let head = frame.lines().nth(2).expect("the head line");
    assert!(head.contains("+ NR n78"), "{head}");
    assert!(!head.contains("no NR reading"), "{head}");
}

#[test]
fn a_short_record_draws_only_the_samples_it_has() {
    // Ten polls at 2 s: the throughput, like the map, leaves the left of the
    // window blank instead of stretching ten samples across 240 seconds.
    let a = app(10);
    let tput = throughput_frame(&a, 200, 12);
    let floor: Vec<char> = row_of(&tput, "│  0 ").chars().collect();
    let cells = &floor[1 + GUTTER_W..floor.len() - 1 - GAP_W - STATS_W];
    let first = cells.iter().position(|c| is_bar(*c)).expect("a bar");
    assert!(
        first > cells.len() / 2,
        "a 20 s record belongs at the right edge, found at {first}"
    );
    let rows = metric_rows(&a);
    assert_eq!(rows[0].samples, 10, "the table counts what it holds");
}

#[test]
fn the_dashboard_hint_keeps_the_device_keys() {
    let hint = Tab::Dashboard.hints();
    for word in ["j/k", "enter open", "s sort", "f filter"] {
        assert!(
            hint.contains(word),
            "the dashboard hint lost {word}: {hint}"
        );
    }
}
