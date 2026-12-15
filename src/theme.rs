//! Color themes - the same system netwatch, syswatch and diskwatch use.
//!
//! A struct of named color slots, a `by_name` lookup with the family's aliases,
//! a fixed `THEME_NAMES` cycle order, and `terminal` as the default: it resolves
//! every slot through the terminal's own palette (ANSI / `Reset`), so a
//! system-wide theme (a terminal profile, pywal, matugen, a rice) carries over
//! and routwatch sits beside the other three tools instead of fighting them.
//!
//! Slot names are routwatch's own; the palettes are netwatch's, mapped:
//! `accent←brand`, `title←active_tab`, `fg←text_primary`, `dim←text_muted`,
//! `ok/warn/danger←status_good/status_warn/status_error`, `border←border`,
//! `selected←selection_bg`, `inverse←text_inverse`, `bg←bg`. Byte-identical
//! hex values are deliberate - the same theme must look the same in all four
//! tools - so do not "tidy" them.

use ratatui::style::Color;
use std::collections::HashMap;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GraphStyle {
    /// One braille cell per two samples: the renderer every other one was a
    /// variation of, and the default.
    Braille,
    /// Single-width ASCII glyphs, for terminals whose font draws braille or
    /// block characters wider than one cell.
    Ascii,
}

/// The result of reading a `graph_style` setting or a `--graph` value: the
/// style to draw, plus the one line that must be said when the file or script
/// still names a renderer this build has retired.
#[derive(Debug)]
pub struct StyleChoice {
    pub style: GraphStyle,
    pub notice: Option<String>,
}

impl GraphStyle {
    /// Resolve a setting or flag value.
    ///
    /// A retired name is not an error: a config written by an older build must
    /// still load, so `dots` and `bars` map to braille and hand back one line
    /// naming what replaced them. A name this build never drew is an error that
    /// names the values it does take, never a panic and never a silent fall
    /// back.
    pub fn resolve(value: &str) -> Result<StyleChoice, String> {
        let v = value.trim().to_ascii_lowercase();
        let style = match v.as_str() {
            "braille" | "btop" => GraphStyle::Braille,
            "ascii" | "text" => GraphStyle::Ascii,
            "dots" | "dot" | "bars" | "bar" => {
                return Ok(StyleChoice {
                    style: GraphStyle::Braille,
                    // One short line: the status bar shares its row with the
                    // keys, and a notice that fills half of it clips them.
                    notice: Some(format!("graph {v} retired; braille")),
                });
            }
            other => {
                return Err(format!(
                    "unknown graph {other:?}; this build takes braille or ascii"
                ));
            }
        };
        Ok(StyleChoice {
            style,
            notice: None,
        })
    }

    pub fn name(&self) -> &'static str {
        match self {
            GraphStyle::Braille => "braille",
            GraphStyle::Ascii => "ascii",
        }
    }

    /// True for the single-width fallback, which the chart draws with ASCII.
    pub fn is_ascii(self) -> bool {
        matches!(self, GraphStyle::Ascii)
    }
}

#[derive(Debug, Clone)]
pub struct Theme {
    pub id: String,
    /// Panel fill. `Reset` means "never paint over the terminal".
    pub bg: Color,
    pub fg: Color,
    pub dim: Color,
    /// Neutral measurement value: bytes, rates, durations, counters. Never a
    /// state and never an identifier, so colour is never the only carrier of
    /// meaning; docs/limits.md states the rule.
    pub value: Color,
    pub accent: Color,
    pub ok: Color,
    pub warn: Color,
    pub danger: Color,
    pub border: Color,
    pub selected: Color,
    pub title: Color,
    /// Text drawn **on** the accent (active tab, cursor cells) - netwatch's
    /// `text_inverse`. Never reuse `bg` for this: on `terminal` it is `Reset`.
    pub inverse: Color,
}

/// Cycle order, identical to the family's: `dark` first, `terminal` second, the
/// painted-panel variants last.
pub const THEME_NAMES: &[&str] = &[
    "dark",
    "terminal",
    "auto",
    "ocean",
    "solarized",
    "dracula",
    "nord",
    "sky",
    "paper",
];

/// The theme used when the user has not asked for another one.
pub const DEFAULT_THEME: &str = "terminal";

pub fn names() -> &'static [&'static str] {
    THEME_NAMES
}

/// Resolve a theme name the way the family does: case-insensitive, with the
/// aliases users actually type. An unknown name is not an error here - it falls
/// back to `dark`; the CLI validates with [`validate`] instead.
pub fn by_name(name: &str) -> Theme {
    match name.trim().to_lowercase().as_str() {
        // "system" and "ansi" are what users coming from other TUIs reach for.
        "terminal" | "system" | "ansi" => terminal(),
        // `auto` is not a palette: it resolves whatever the desktop published,
        // and falls back to `terminal` when there is nothing to read.
        "auto" => live_auto(),
        // netwatch's alias ladder: the old transparent "light" theme became
        // `paper`, and "minimal" was its interim name.
        "light" | "minimal" => paper(),
        "ocean" => ocean(),
        "solarized" => solarized(),
        "dracula" => dracula(),
        "nord" => nord(),
        "sky" => sky(),
        "paper" => paper(),
        _ => dark(),
    }
}

/// True when the name (or an alias of it) is one this build ships.
pub fn is_known(name: &str) -> bool {
    let n = name.trim().to_lowercase();
    THEME_NAMES.contains(&n.as_str())
        || matches!(n.as_str(), "system" | "ansi" | "light" | "minimal")
}

/// The `--theme` validator's error text, worded like netwatch's.
pub fn validate(name: &str) -> Result<(), String> {
    if is_known(name) {
        Ok(())
    } else {
        Err(format!("Invalid theme. Use: {}", THEME_NAMES.join(", ")))
    }
}

/// The next palette, carrying the name that was asked for.
///
/// `auto` resolves the running desktop and falls back to `terminal` when there
/// is nothing to read, so the resolved id can equal the one we came from and
/// the cycle looks stuck. Forcing the requested name keeps the key honest: the
/// settings store the choice, not the resolution.
pub fn cycle(current: &str) -> Theme {
    let next = next_name(current);
    let mut theme = by_name(next);
    theme.id = next.to_string();
    theme
}

/// Next theme in the family cycle; unknown input starts the cycle over.
pub fn next_name(current: &str) -> &'static str {
    let i = THEME_NAMES
        .iter()
        .position(|n| *n == current.trim().to_lowercase())
        .unwrap_or(THEME_NAMES.len() - 1);
    THEME_NAMES[(i + 1) % THEME_NAMES.len()]
}

/// Relative luminance of an RGB colour. A named or reset slot has none: the
/// terminal owns that colour and the application never learns its channels,
/// so there is no number to return and no honest default either.
fn luminance(c: Color) -> Option<f64> {
    let (r, g, b) = match c {
        Color::Rgb(r, g, b) => (r, g, b),
        _ => return None,
    };
    let ch = |v: u8| {
        let s = v as f64 / 255.0;
        if s <= 0.03928 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    Some(0.2126 * ch(r) + 0.7152 * ch(g) + 0.0722 * ch(b))
}

/// WCAG contrast ratio between two opaque colours (1.0 to 21.0), or no
/// verdict when either side is not an RGB value. Treating an unknown colour
/// as black reported 1.00:1 for pairs that were never measured, which reads
/// as the worst possible result instead of as no result.
pub fn contrast(a: Color, b: Color) -> Option<f64> {
    let (la, lb) = (luminance(a)?, luminance(b)?);
    let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
    Some((hi + 0.05) / (lo + 0.05))
}

/// Body text, and any slot that carries a reading the user must read: the
/// WCAG AA ratio for normal text.
pub const CONTRAST_FLOOR: f64 = 4.5;
/// Slots that carry meaning beside a word rather than the word itself: a
/// state colour, a title, muted text. The WCAG floor for non-text content.
pub const NONTEXT_FLOOR: f64 = 3.0;
/// Structure the eye follows rather than reads: a panel border, the fill of
/// the selected row. No standard sets this one, so it is declared regression
/// protection at the narrowest margin a shipped palette holds today.
pub const STRUCTURE_FLOOR: f64 = 1.5;

const fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color::Rgb(r, g, b)
}

/// True for a colour the owner's rule bans from a derived palette: pink,
/// magenta and anything between them. The rule is measured on the value, not
/// on the key that carried it, because a desktop palette is free to put
/// `#FF2BD1` under `blue`.
///
/// The band is hue 285 to 345 degrees with at least a fifth of full
/// saturation: below that a colour is grey enough that its hue is not what the
/// eye reads. A colour the terminal owns has no channels, so it is not judged
/// here: the terminal's own palette is the user's to choose.
fn is_magenta(c: Color) -> bool {
    let Color::Rgb(r, g, b) = c else {
        return false;
    };
    let (r, g, b) = (
        f64::from(r) / 255.0,
        f64::from(g) / 255.0,
        f64::from(b) / 255.0,
    );
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let span = max - min;
    if max <= 0.0 || span / max < 0.2 {
        return false;
    }
    let hue = if max == r {
        60.0 * (((g - b) / span) % 6.0)
    } else if max == g {
        60.0 * ((b - r) / span + 2.0)
    } else {
        60.0 * ((r - g) / span + 4.0)
    };
    let hue = if hue < 0.0 { hue + 360.0 } else { hue };
    (285.0..345.0).contains(&hue)
}

impl Theme {
    /// The spelling used across the app.
    pub fn get(id: &str) -> Theme {
        by_name(id)
    }

    /// `sky` and `paper` paint their own panel fill; everything else leaves the
    /// terminal's background alone.
    pub fn paints_bg(&self) -> bool {
        self.bg != Color::Reset
    }

    /// Quality of one reading on its own fixed scale: 2 good, 1 fair, 0 poor.
    ///
    /// The scale is `crate::radio`'s; the theme only paints it. Colour, the
    /// quality word and the heatmap glyph all read this step, so a reading
    /// cannot be painted fair in one panel and labelled poor in another.
    pub fn rsrp_step(&self, v: f32) -> u8 {
        crate::radio::classify_rsrp(v).step()
    }

    pub fn rsrq_step(&self, v: f32) -> u8 {
        crate::radio::classify_rsrq(v).step()
    }

    pub fn sinr_step(&self, v: f32) -> u8 {
        crate::radio::classify_sinr(v).step()
    }

    /// The colour of a step: good, fair, poor, in the theme's own palette.
    pub fn step_color(&self, step: u8) -> Color {
        match step {
            2 => self.ok,
            1 => self.warn,
            _ => self.danger,
        }
    }

    /// Quality colour for signal readings (3GPP-ish thresholds, same as the plan).
    pub fn rsrp_color(&self, v: f32) -> Color {
        self.step_color(self.rsrp_step(v))
    }

    /// RSSI has its own scale (`crate::radio::classify_rssi`).
    pub fn rssi_color(&self, v: f32) -> Color {
        self.step_color(crate::radio::classify_rssi(v).step())
    }

    pub fn sinr_color(&self, v: f32) -> Color {
        self.step_color(self.sinr_step(v))
    }

    pub fn rsrq_color(&self, v: f32) -> Color {
        self.step_color(self.rsrq_step(v))
    }

    pub fn rsrp_quality(&self, v: f32) -> &'static str {
        step_word(self.rsrp_step(v))
    }
}

/// Fixed domains of the three signal scales, in dBm and dB.
pub const RSRP_DOMAIN: (f32, f32) = (-140.0, -44.0);
pub const RSRQ_DOMAIN: (f32, f32) = (-20.0, -3.0);
pub const SINR_DOMAIN: (f32, f32) = (-10.0, 30.0);

/// The worst of the three steps, over whatever readings exist: `Some(0)` means
/// at least one of them is poor. The scales live in `crate::radio`, so a panel
/// and the observation log cannot disagree about what poor means.
pub fn worst_step(rsrp: Option<f32>, rsrq: Option<f32>, sinr: Option<f32>) -> Option<u8> {
    crate::radio::quality_of(rsrp, rsrq, sinr).map(crate::radio::QualityClass::step)
}

/// The word for a step, for a column that has to name the quality in text.
pub fn step_word(step: u8) -> &'static str {
    match step {
        2 => crate::radio::QualityClass::Good,
        1 => crate::radio::QualityClass::Fair,
        _ => crate::radio::QualityClass::Poor,
    }
    .word()
}

/// The glyph for a step: three densities, so the reading survives a terminal
/// that draws every colour the same.
pub fn step_glyph(step: u8) -> char {
    match step {
        2 => '▓',
        1 => '▒',
        _ => '░',
    }
}

/// Defers every slot to the terminal's palette: ANSI names and `Reset`, no RGB.
pub fn terminal() -> Theme {
    Theme {
        id: "terminal".into(),
        bg: Color::Reset,
        fg: Color::Reset,
        dim: Color::DarkGray,
        value: Color::LightCyan,
        accent: Color::Cyan,
        ok: Color::Green,
        warn: Color::Yellow,
        danger: Color::Red,
        border: Color::DarkGray,
        // The only slot conventionally a neutral mid-grey in light and dark.
        selected: Color::Indexed(8),
        title: Color::Yellow,
        inverse: Color::Black,
    }
}

/// The family's original palette: ANSI colors on the terminal's background.
pub fn dark() -> Theme {
    Theme {
        id: "dark".into(),
        bg: Color::Reset,
        fg: Color::White,
        dim: Color::DarkGray,
        value: rgb(0x7C, 0xC7, 0xF0),
        accent: Color::Cyan,
        ok: Color::Green,
        warn: Color::Yellow,
        danger: Color::Red,
        border: Color::DarkGray,
        selected: rgb(40, 40, 60),
        title: Color::Yellow,
        inverse: Color::Black,
    }
}

/// Terminal.app "Ocean": bright ANSI variants over the deep-blue profile.
pub fn ocean() -> Theme {
    let bright_white = rgb(0xFF, 0xFF, 0xFF);
    // bright_black (#818383) on this bg is below AA: use a lighter neutral.
    let muted = rgb(0xB5, 0xB6, 0xB7);
    Theme {
        id: "ocean".into(),
        bg: Color::Reset,
        fg: bright_white,
        dim: muted,
        value: rgb(0x9C, 0xD9, 0xFF),
        accent: rgb(0x14, 0xF0, 0xF0),
        ok: rgb(0x31, 0xE7, 0x22),
        warn: rgb(0xEA, 0xEC, 0x23),
        danger: rgb(0xFC, 0x39, 0x1F),
        border: muted,
        // #216DFF put white at 4.47:1, just under AA; #174EA6 is 7.9:1.
        selected: rgb(0x17, 0x4E, 0xA6),
        title: bright_white,
        inverse: rgb(0, 0, 0),
    }
}

pub fn solarized() -> Theme {
    let base01 = rgb(88, 110, 117);
    let muted = rgb(0x7d, 0x92, 0x96); // 4.6:1 on base03
    Theme {
        id: "solarized".into(),
        bg: Color::Reset,
        fg: rgb(131, 148, 150),
        dim: muted,
        // Solarized blue: readable on base03 and not the teal accent.
        value: rgb(38, 139, 210),
        accent: rgb(42, 161, 152),
        ok: rgb(133, 153, 0),
        warn: rgb(181, 137, 0),
        danger: rgb(220, 50, 47),
        border: base01,
        // base02 carried 4.11:1 against fg; base03 clears AA at 4.75:1.
        selected: rgb(0, 43, 54),
        title: rgb(181, 137, 0),
        inverse: rgb(0, 43, 54),
    }
}

pub fn dracula() -> Theme {
    Theme {
        id: "dracula".into(),
        bg: Color::Reset,
        fg: rgb(248, 248, 242),
        // Dracula's #6272A4 comment is 3.0:1; lightened to 4.5:1 for body text.
        dim: rgb(0x8b, 0x98, 0xbd),
        value: rgb(139, 233, 253),
        accent: rgb(189, 147, 249),
        ok: rgb(80, 250, 123),
        warn: rgb(241, 250, 140),
        danger: rgb(255, 85, 85),
        border: rgb(98, 114, 164),
        selected: rgb(68, 71, 90),
        title: rgb(255, 121, 198),
        inverse: rgb(40, 42, 54),
    }
}

pub fn nord() -> Theme {
    Theme {
        id: "nord".into(),
        bg: Color::Reset,
        fg: rgb(216, 222, 233),
        // nord3 is a background shade (1.7:1 as text); sit between nord3/nord4.
        dim: rgb(0x98, 0xa3, 0xb8),
        // nord9, one step cooler than the nord8 accent.
        value: rgb(0x81, 0xA1, 0xC1),
        accent: rgb(136, 192, 208),
        ok: rgb(163, 190, 140),
        warn: rgb(235, 203, 139),
        danger: rgb(191, 97, 106),
        border: rgb(67, 76, 94),
        selected: rgb(59, 66, 82),
        title: rgb(143, 188, 187),
        inverse: rgb(46, 52, 64),
    }
}

/// Painted-panel variant of `ocean` (Terminal.app Ocean profile background).
pub fn sky() -> Theme {
    // Saturated red on this deep blue is 2.0:1 - lightened to 3.9:1.
    let danger = rgb(0xFF, 0xA9, 0x9C);
    let muted = rgb(0xD2, 0xD3, 0xD4);
    Theme {
        id: "sky".into(),
        bg: rgb(0x22, 0x4F, 0xBC),
        fg: rgb(0xFF, 0xFF, 0xFF),
        dim: muted,
        value: rgb(0xBF, 0xE9, 0xFF),
        accent: rgb(0x14, 0xF0, 0xF0),
        ok: rgb(0x31, 0xE7, 0x22),
        warn: rgb(0xEA, 0xEC, 0x23),
        danger,
        border: muted,
        // Same AA fix as `ocean`: white on #216DFF is 4.47:1.
        selected: rgb(0x17, 0x4E, 0xA6),
        title: rgb(0xFF, 0xFF, 0xFF),
        inverse: rgb(0, 0, 0),
    }
}

/// Off-white painted-panel variant, tuned to WCAG AA+ against `#f5f5f2`.
pub fn paper() -> Theme {
    Theme {
        id: "paper".into(),
        bg: rgb(0xF5, 0xF5, 0xF2),
        fg: rgb(0x0d, 0x0d, 0x0d),
        dim: rgb(0x4a, 0x4a, 0x4a),
        value: rgb(0x0B, 0x5A, 0x66),
        accent: rgb(0, 100, 160),
        ok: rgb(0x00, 0x64, 0x28),
        warn: rgb(0x78, 0x50, 0x00),
        danger: rgb(180, 30, 30),
        border: rgb(160, 160, 160),
        selected: rgb(220, 230, 240),
        title: rgb(0x90, 0x58, 0x00),
        inverse: rgb(255, 255, 255),
    }
}

/// Environment override for the `auto` theme: any TOML with flat colour keys.
pub const THEME_FILE_ENV: &str = "ROUTWATCH_THEME_FILE";

/// `auto`: follow the desktop's published palette, silently falling back to
/// `terminal` when there is nothing to follow. Not a palette of its own, which
/// is why its id stays `auto` (the config stores what the user chose, not what
/// it resolved to on this machine).
pub fn live_auto() -> Theme {
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    let explicit = std::env::var_os(THEME_FILE_ENV).map(std::path::PathBuf::from);
    resolve_auto(home.as_deref(), explicit.as_deref()).unwrap_or_else(terminal)
}

/// The ladder, in order: an explicit file wins, then Omarchy, then Ryoku. Pure:
/// every input is a path, so tests point each rung at a temp directory.
pub fn resolve_auto(home: Option<&Path>, explicit: Option<&Path>) -> Option<Theme> {
    if let Some(path) = explicit {
        if let Some(theme) = read_flat(path) {
            return Some(theme);
        }
    }
    let home = home?;
    // The desktop that is actually running wins. A Ryoku machine also carries an
    // Omarchy-compatible `colors.toml`, and that copy can be stale - on this
    // machine it still described a theme from a week earlier, so preferring it
    // silently produced the wrong palette.
    if let Some(theme) = read_ryoku(home) {
        return Some(theme);
    }
    let omarchy = home.join(".local/state/omarchy/current/theme/colors.toml");
    read_flat(&omarchy)
}

fn read_flat(path: &Path) -> Option<Theme> {
    let text = std::fs::read_to_string(path).ok()?;
    theme_from_flat(&parse_flat(&text))
}

/// `background = "#131313"` plus the aliases desktop themes actually ship
/// (`bg`, `color0`, `fg`, `color7`).
fn parse_flat(text: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for line in text.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key: String = key
            .chars()
            .filter(|c| !matches!(c, '"' | '\'' | ' ' | '\t'))
            .collect();
        if key.is_empty() || key.starts_with('#') {
            continue;
        }
        // `#` starts a comment, but every colour *is* a `#RRGGBB` value, so only
        // a hash after whitespace can be a comment.
        let raw = value.trim();
        let raw = match raw.find(" #") {
            Some(at) => &raw[..at],
            None => raw,
        };
        let value = raw.trim().trim_matches(|c| c == '"' || c == '\'');
        if !value.is_empty() {
            map.insert(key, value.to_string());
        }
    }
    for (long, short) in [
        ("background", "bg"),
        ("foreground", "fg"),
        ("selection_background", "selection"),
    ] {
        if !map.contains_key(long) {
            if let Some(value) = map.get(short).cloned() {
                map.insert(long.to_string(), value);
            }
        }
    }
    map
}

fn theme_from_flat(map: &HashMap<String, String>) -> Option<Theme> {
    // A magenta value is dropped here rather than at the key: the keys below
    // never name magenta, and a palette file that hides one under `blue` must
    // not get it onto the screen.
    let pick = |keys: &[&str]| {
        keys.iter()
            .find_map(|k| map.get(*k))
            .and_then(|v| parse_hex(v))
            .filter(|c| !is_magenta(*c))
    };
    let bg = pick(&["background", "bg", "color0"])?;
    let fg = pick(&["foreground", "fg", "color7"])?;
    // Structure slots fall back to the terminal palette, never to the
    // background: a border the colour of the panel behind it draws nothing,
    // and a selected row the colour of the background marks nothing. This is
    // the same ladder `from_ryoku` uses.
    let fallback = terminal();
    Some(Theme {
        id: "auto".into(),
        bg,
        fg,
        dim: pick(&["dark_foreground", "dark_fg", "color8"]).unwrap_or(fg),
        value: pick(&["value", "cyan", "color6"]).unwrap_or(fg),
        accent: pick(&["accent", "blue", "color4"]).unwrap_or(fg),
        ok: pick(&["green", "color2"]).unwrap_or(fg),
        warn: pick(&["yellow", "color3"]).unwrap_or(fg),
        danger: pick(&["red", "color1"]).unwrap_or(fg),
        border: pick(&["lighter_background", "lighter_bg", "color0"]).unwrap_or(fallback.border),
        selected: pick(&["selection_background", "selection"]).unwrap_or(fallback.selected),
        title: pick(&["accent", "blue", "color4"]).unwrap_or(fg),
        inverse: pick(&["bright_foreground", "bright_fg"]).unwrap_or(fallback.inverse),
        // `magenta` / `color5` are deliberately never consulted: no pink here.
    })
}

fn read_ryoku(home: &Path) -> Option<Theme> {
    let name = std::fs::read_to_string(home.join(".config/ryoku/current/theme.name")).ok()?;
    let name = name.trim().to_string();
    if name.is_empty() {
        return None;
    }
    let path = home
        .join(".local/share/ryoku/themes")
        .join(&name)
        .join("scheme.json");
    let text = std::fs::read_to_string(path).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    let scheme = value.get("dark").or_else(|| value.get("light"))?;
    Some(from_ryoku(&name, scheme))
}

/// Ryoku's own scheme file: material-ish slot names plus the terminal palette.
/// `terminal.normal.magenta` is never read.
pub fn from_ryoku(_name: &str, scheme: &serde_json::Value) -> Theme {
    // Same rule as the flat files: the value decides, not the slot name.
    let pick = |key: &str| {
        scheme
            .get(key)
            .and_then(|v| v.as_str())
            .and_then(parse_hex)
            .filter(|c| !is_magenta(*c))
    };
    let terminal_slot = |slot: &str| {
        scheme
            .get("terminal")
            .and_then(|t| t.get("normal"))
            .and_then(|n| n.get(slot))
            .and_then(|v| v.as_str())
            .and_then(parse_hex)
            .filter(|c| !is_magenta(*c))
    };
    let fallback = terminal();
    Theme {
        id: "auto".into(),
        bg: pick("mSurface").unwrap_or(fallback.bg),
        fg: pick("mOnSurface").unwrap_or(fallback.fg),
        dim: pick("mOutline").unwrap_or(fallback.dim),
        value: terminal_slot("cyan").unwrap_or(fallback.value),
        accent: pick("mPrimary").unwrap_or(fallback.accent),
        ok: terminal_slot("green").unwrap_or(fallback.ok),
        warn: pick("mTertiary").unwrap_or(fallback.warn),
        danger: pick("mError").unwrap_or(fallback.danger),
        border: pick("mSurfaceVariant").unwrap_or(fallback.border),
        selected: pick("mHover").unwrap_or(fallback.selected),
        title: pick("mPrimary").unwrap_or(fallback.title),
        inverse: pick("mOnPrimary").unwrap_or(fallback.inverse),
    }
}

fn parse_hex(text: &str) -> Option<Color> {
    let hex = text.trim().trim_start_matches('#');
    if hex.len() != 6 {
        return None;
    }
    let n = u32::from_str_radix(hex, 16).ok()?;
    Some(rgb((n >> 16) as u8, (n >> 8) as u8, n as u8))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every palette must paint each reading on the sweep exactly as the cuts
    /// written out here do, and a value that is not a number as poor.
    #[test]
    fn the_quality_class_paints_what_the_steps_painted() {
        fn step(v: f32, good: f32, fair: f32) -> u8 {
            if v >= good {
                2
            } else if v >= fair {
                1
            } else {
                0
            }
        }
        let sweep =
            |lo: f32, hi: f32| (0..=((hi - lo) * 2.0) as i32).map(move |k| lo + k as f32 * 0.5);
        for name in names() {
            let t = Theme::get(name);
            for paint in [
                Theme::rsrp_color,
                Theme::rssi_color,
                Theme::rsrq_color,
                Theme::sinr_color,
            ] {
                for v in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
                    let want = if v == f32::INFINITY { 2 } else { 0 };
                    assert_eq!(paint(&t, v), t.step_color(want), "{name} {v}");
                }
            }
            for v in sweep(-140.0, -40.0) {
                assert_eq!(
                    t.rsrp_color(v),
                    t.step_color(step(v, -80.0, -100.0)),
                    "{name} rsrp {v}"
                );
                assert_eq!(
                    t.rssi_color(v),
                    t.step_color(step(v, -75.0, -95.0)),
                    "{name} rssi {v}"
                );
            }
            for v in sweep(-20.0, 0.0) {
                assert_eq!(
                    t.rsrq_color(v),
                    t.step_color(step(v, -10.0, -15.0)),
                    "{name} rsrq {v}"
                );
            }
            for v in sweep(-20.0, 40.0) {
                assert_eq!(
                    t.sinr_color(v),
                    t.step_color(step(v, 20.0, 10.0)),
                    "{name} sinr {v}"
                );
            }
        }
        for (rsrp, rsrq, sinr) in [
            (-70.0, -5.0, 25.0),
            (-90.0, -5.0, 25.0),
            (-70.0, -16.0, 25.0),
            (-70.0, -5.0, 9.5),
        ] {
            let want = step(rsrp, -80.0, -100.0)
                .min(step(rsrq, -10.0, -15.0))
                .min(step(sinr, 20.0, 10.0));
            assert_eq!(worst_step(Some(rsrp), Some(rsrq), Some(sinr)), Some(want));
        }
        assert_eq!(worst_step(None, None, None), None);
    }

    /// The eight palettes this build ships. `auto` is a resolver, not a
    /// palette: it has no fixed colours, so it is not in any palette loop.
    fn palettes() -> impl Iterator<Item = &'static &'static str> {
        names().iter().filter(|name| **name != "auto")
    }

    #[test]
    fn every_builtin_loads_under_its_own_name() {
        for name in palettes() {
            assert_eq!(&Theme::get(name).id, name);
        }
        assert_eq!(palettes().count(), 8, "the family ships eight palettes");
        assert!(names().contains(&"auto"), "auto must be reachable by name");
    }

    /// The help draws a section heading as a band: `inverse` text on a `title`
    /// background. A palette that made the two the same colour would draw an
    /// invisible label, so the two slots must differ everywhere. The named ANSI
    /// slots are resolved by the terminal itself, so this proves the slots differ,
    /// not that the terminal paints them far apart.
    #[test]
    fn inverse_reads_on_the_title_slot_in_every_palette() {
        for name in palettes() {
            let theme = Theme::get(name);
            assert_ne!(
                theme.inverse, theme.title,
                "{name} resolves the band label to its own background"
            );
        }
    }

    #[test]
    fn unknown_theme_falls_back_to_dark_like_the_family() {
        assert_eq!(by_name("nonsense").id, "dark");
        assert_eq!(by_name("").id, "dark");
        assert_eq!(by_name("DARK").id, "dark", "lookup is case-insensitive");
    }

    #[test]
    fn aliases_resolve_to_the_canonical_theme() {
        for alias in ["terminal", "system", "ansi", "System", "ANSI"] {
            assert_eq!(by_name(alias).id, "terminal", "alias {alias} failed");
        }
        for alias in ["light", "minimal", "Light"] {
            assert_eq!(by_name(alias).id, "paper", "alias {alias} failed");
        }
    }

    #[test]
    fn validate_names_every_theme_netwatch_style() {
        assert!(validate("sky").is_ok());
        assert!(validate("system").is_ok());
        let err = validate("pink").unwrap_err();
        assert!(err.starts_with("Invalid theme. Use: "), "{err}");
        for name in THEME_NAMES {
            assert!(err.contains(name), "the error must list {name}");
        }
    }

    #[test]
    fn terminal_pins_no_rgb_and_paints_nothing() {
        // The whole contract of this theme: every slot resolves through the
        // terminal's own palette, so a Debug dump must contain no RGB at all.
        let t = terminal();
        let dump = format!("{t:?}");
        assert!(
            !dump.contains("Rgb"),
            "terminal theme must not pin RGB: {dump}"
        );
        assert_eq!(t.bg, Color::Reset);
        assert!(!t.paints_bg());
        assert_eq!(t.selected, Color::Indexed(8));
    }

    #[test]
    fn only_sky_and_paper_paint_a_background() {
        for name in palettes() {
            let t = by_name(name);
            assert_eq!(
                t.paints_bg(),
                *name == "sky" || *name == "paper",
                "{name} painting={}",
                t.paints_bg()
            );
        }
        assert_eq!(sky().bg, rgb(0x22, 0x4F, 0xBC));
        assert_eq!(paper().bg, rgb(0xF5, 0xF5, 0xF2));
    }

    #[test]
    fn the_cycle_advances_even_when_auto_resolves_nothing() {
        // `auto` with no desktop theme to read resolves to the terminal palette.
        // The cycle still has to name `auto` and land on the next id, or `t`
        // looks dead on exactly the machines that had nothing to follow.
        let auto = cycle("terminal");
        assert_eq!(auto.id, "auto", "the cycle must name what it asked for");
        assert_eq!(cycle("auto").id, "ocean");
        assert_eq!(cycle("paper").id, "dark", "the last one wraps home");
    }

    #[test]
    fn cycle_visits_every_theme_and_returns_home() {
        let mut cur = DEFAULT_THEME;
        let mut seen = vec![cur];
        for _ in 0..THEME_NAMES.len() - 1 {
            cur = next_name(cur);
            seen.push(cur);
        }
        assert_eq!(
            next_name(cur),
            DEFAULT_THEME,
            "a full cycle lands where it began"
        );
        let mut sorted = seen.clone();
        sorted.sort_unstable();
        let mut expected = THEME_NAMES.to_vec();
        expected.sort_unstable();
        assert_eq!(sorted, expected);
    }

    #[test]
    fn a_magenta_value_is_refused_whatever_key_carried_it() {
        // The ban used to be a comment beside the key list, so a palette that
        // wrote magenta under `blue` painted the accent pink.
        let mut map = HashMap::new();
        map.insert("background".to_string(), "#101214".to_string());
        map.insert("foreground".to_string(), "#e6e6e6".to_string());
        map.insert("blue".to_string(), "#FF2BD1".to_string());
        map.insert("cyan".to_string(), "#FF79C6".to_string());
        let t = theme_from_flat(&map).expect("background and foreground are present");
        let banned = [rgb(0xff, 0x2b, 0xd1), rgb(0xff, 0x79, 0xc6)];
        for (slot, colour) in [("accent", t.accent), ("title", t.title), ("value", t.value)] {
            assert!(
                !banned.contains(&colour),
                "the derived {slot} came out magenta"
            );
            assert!(
                !is_magenta(colour),
                "the derived {slot} is in the pink band"
            );
        }

        // The band is the rule, so it is measured on both sides of it: the
        // reds and blues a palette does carry must still get through.
        for keep in ["#C62828", "#FF6A5A", "#6CB2FF", "#31C8DE", "#8A8578"] {
            let c = parse_hex(keep).expect("six hex digits");
            assert!(!is_magenta(c), "{keep} is not magenta");
        }
        for drop in ["#FF2BD1", "#FF79C6", "#C06CB0", "#7A2A6A"] {
            let c = parse_hex(drop).expect("six hex digits");
            assert!(is_magenta(c), "{drop} is magenta");
        }

        // A shipped palette is not derived, and dracula's own title is part of
        // the upstream palette this build copies byte for byte.
        assert_eq!(by_name("dracula").title, rgb(0xff, 0x79, 0xc6));
    }

    #[test]
    fn no_derived_slot_resolves_to_the_background() {
        // A palette file that names only the two required colours. Every
        // other slot has to come from somewhere, and the background is the one
        // place it may not come from.
        let mut map = HashMap::new();
        map.insert("background".to_string(), "#101214".to_string());
        map.insert("foreground".to_string(), "#e6e6e6".to_string());
        let t = theme_from_flat(&map).expect("background and foreground are present");
        let fallback = terminal();

        assert_eq!(t.bg, rgb(0x10, 0x12, 0x14));
        for (slot, colour) in [
            ("border", t.border),
            ("selected", t.selected),
            ("inverse", t.inverse),
        ] {
            assert_ne!(colour, t.bg, "the derived {slot} vanished into the panel");
        }
        assert_eq!(t.border, fallback.border);
        assert_eq!(t.selected, fallback.selected);
        assert_eq!(t.inverse, fallback.inverse);
    }

    #[test]
    fn a_non_rgb_pair_reports_no_verdict() {
        // A named or reset colour is chosen by the terminal, so there is
        // nothing to measure. Reading it as black reported 1.00:1, which is a
        // number and a wrong one: it names the worst possible result for a
        // pair nobody measured.
        assert_eq!(contrast(Color::White, Color::Reset), None);
        assert_eq!(contrast(Color::White, Color::DarkGray), None);
        assert_eq!(contrast(Color::Red, Color::Green), None);
        assert_eq!(contrast(Color::Reset, rgb(0x00, 0x00, 0x00)), None);

        // An RGB pair still answers with the ratio it always answered.
        let white = contrast(rgb(0xff, 0xff, 0xff), rgb(0x00, 0x00, 0x00))
            .expect("two RGB values have a verdict");
        assert!((white - 21.0).abs() < 0.01, "{white}");
        let paper = by_name("paper");
        let body = contrast(paper.fg, paper.bg).expect("paper is all RGB");
        assert!((body - 17.79).abs() < 0.01, "paper body text: {body}");
    }

    /// How many pairs of the table below carry a verdict on each palette, and
    /// how many cannot be measured at all. `terminal` takes every colour from
    /// the user's palette, and `dark` takes all but one, so a change that made
    /// a palette unmeasurable would otherwise pass this test in silence.
    fn expected_counts(name: &str) -> (usize, usize) {
        match name {
            "terminal" => (0, 11),
            "dark" => (1, 10),
            _ => (11, 0),
        }
    }

    #[test]
    fn every_loaded_slot_clears_the_contrast_floor() {
        // A palette that leaves the background alone is measured against a
        // dark reference, like netwatch does.
        const DARK_REFERENCE: Color = rgb(0x1a, 0x1b, 0x26);
        for name in palettes() {
            let t = by_name(name);
            let bg = if t.paints_bg() { t.bg } else { DARK_REFERENCE };
            let mut measured = 0usize;
            let mut unmeasurable = 0usize;
            // Each row is the pair the eye actually sees: a slot against the
            // surface it is drawn on. `inverse` is text on the accent and
            // `selected` is a fill under body text, so neither is measured
            // against the panel background.
            for (what, front, back, floor) in [
                ("body text on the panel", t.fg, bg, CONTRAST_FLOOR),
                ("muted text on the panel", t.dim, bg, NONTEXT_FLOOR),
                ("a reading on the panel", t.value, bg, CONTRAST_FLOOR),
                ("the accent on the panel", t.accent, bg, NONTEXT_FLOOR),
                ("the ok state on the panel", t.ok, bg, NONTEXT_FLOOR),
                ("the warn state on the panel", t.warn, bg, NONTEXT_FLOOR),
                ("the danger state on the panel", t.danger, bg, NONTEXT_FLOOR),
                ("a title on the panel", t.title, bg, NONTEXT_FLOOR),
                ("a border on the panel", t.border, bg, STRUCTURE_FLOOR),
                (
                    "body text on the selected row",
                    t.fg,
                    t.selected,
                    CONTRAST_FLOOR,
                ),
                ("text on the accent", t.inverse, t.accent, NONTEXT_FLOOR),
            ] {
                // A colour the terminal owns has no channels to read, so the
                // pair is neither a pass nor a failure: it is counted, and the
                // counts below are what guard it.
                let Some(ratio) = contrast(front, back) else {
                    unmeasurable += 1;
                    continue;
                };
                measured += 1;
                assert!(
                    ratio >= floor,
                    "{name}: {what} measures {ratio:.2}:1, below its floor of {floor:.1}:1"
                );
            }
            assert_eq!(
                (measured, unmeasurable),
                expected_counts(name),
                "{name}: measured {measured} pairs and could not measure {unmeasurable}"
            );
        }
    }

    #[test]
    fn a_removed_value_prints_one_notice_naming_what_replaced_it() {
        for old in ["dots", "dot", "bars", "bar"] {
            let choice = GraphStyle::resolve(old).expect("a retired name still resolves");
            assert_eq!(choice.style, GraphStyle::Braille, "{old} maps to braille");
            let notice = choice.notice.expect("a retired name says so");
            assert!(
                notice.contains(old),
                "names the value it replaced: {notice}"
            );
            assert!(
                notice.contains("retired"),
                "says the renderer is gone: {notice}"
            );
            assert!(
                notice.contains("braille"),
                "names what is drawn instead: {notice}"
            );
            assert!(!notice.contains('\n'), "one line only: {notice:?}");
        }
        for live in ["braille", "btop", "ascii", "text"] {
            let choice = GraphStyle::resolve(live).expect("a live name resolves");
            assert!(choice.notice.is_none(), "{live} is still a choice");
        }
    }

    #[test]
    fn an_unknown_mode_value_is_rejected_with_a_clear_message_not_a_panic() {
        let err = GraphStyle::resolve("neon").expect_err("an unknown name is an error");
        assert!(err.contains("neon"), "names the value: {err}");
        assert!(
            err.contains("braille") && err.contains("ascii"),
            "names the values this build takes: {err}"
        );
    }

    const RYOKU_FIXTURE: &str = r##"{
      "dark": {
        "mPrimary": "#E63312",
        "mOnPrimary": "#0F0F0F",
        "mSecondary": "#1F4E9C",
        "mError": "#FF3B1F",
        "mSurface": "#131313",
        "mOnSurface": "#EFE9DD",
        "mHover": "#E63312",
        "mSurfaceVariant": "#1E1E1E",
        "mOutline": "#8A8578",
        "mTertiary": "#F2C230",
        "terminal": { "normal": { "green": "#5E8C4A", "magenta": "#8A8578" } }
      }
    }"##;

    const OMARCHY_FIXTURE: &str = r##"
background = "#131313"
foreground = "#EFE9DD"
accent = "#E63312"
color1 = "#E63312"
color2 = "#5E8C4A"
color3 = "#F2C230"
color5 = "#8A8578"
color7 = "#EFE9DD"
"##;

    fn temp_home(tag: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("routwatch-theme-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn auto_is_opt_in_and_terminal_stays_the_default() {
        assert_eq!(DEFAULT_THEME, "terminal");
        assert!(names().contains(&"auto"));
        assert!(validate("auto").is_ok(), "the CLI must accept --theme auto");
    }

    #[test]
    fn an_explicit_theme_file_wins_over_every_desktop_path() {
        let home = temp_home("explicit");
        let omarchy = home.join(".local/state/omarchy/current/theme");
        std::fs::create_dir_all(&omarchy).unwrap();
        std::fs::write(
            omarchy.join("colors.toml"),
            "background = \"#000000\"\nforeground = \"#0000FF\"\n",
        )
        .unwrap();
        let file = home.join("mine.toml");
        std::fs::write(&file, OMARCHY_FIXTURE).unwrap();

        let theme = resolve_auto(Some(&home), Some(&file)).expect("explicit file");
        assert_eq!(theme.accent, rgb(0xE6, 0x33, 0x12), "the file did not win");
        assert_eq!(theme.id, "auto");
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn the_omarchy_colors_file_maps_every_slot() {
        let home = temp_home("omarchy");
        let dir = home.join(".local/state/omarchy/current/theme");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("colors.toml"), OMARCHY_FIXTURE).unwrap();

        let theme = resolve_auto(Some(&home), None).expect("omarchy theme");
        assert_eq!(theme.bg, rgb(0x13, 0x13, 0x13));
        assert_eq!(theme.fg, rgb(0xEF, 0xE9, 0xDD));
        assert_eq!(theme.accent, rgb(0xE6, 0x33, 0x12));
        assert_eq!(theme.danger, rgb(0xE6, 0x33, 0x12));
        assert_eq!(theme.warn, rgb(0xF2, 0xC2, 0x30));
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn the_ryoku_scheme_maps_every_slot() {
        let home = temp_home("ryoku");
        std::fs::create_dir_all(home.join(".config/ryoku/current")).unwrap();
        std::fs::write(
            home.join(".config/ryoku/current/theme.name"),
            "fixture-triad",
        )
        .unwrap();
        let dir = home.join(".local/share/ryoku/themes/fixture-triad");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("scheme.json"), RYOKU_FIXTURE).unwrap();

        let theme = resolve_auto(Some(&home), None).expect("ryoku theme");
        assert_eq!(theme.accent, rgb(0xE6, 0x33, 0x12));
        assert_eq!(theme.bg, rgb(0x13, 0x13, 0x13));
        assert_eq!(theme.fg, rgb(0xEF, 0xE9, 0xDD));
        assert_eq!(theme.danger, rgb(0xFF, 0x3B, 0x1F));
        assert_eq!(theme.ok, rgb(0x5E, 0x8C, 0x4A));
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn a_running_ryoku_desktop_wins_over_a_stale_omarchy_directory() {
        // Both paths exist on a Ryoku box; the Omarchy copy is a compatibility
        // artefact and may lag behind the desktop's current theme.
        let home = temp_home("both");
        let omarchy = home.join(".local/state/omarchy/current/theme");
        std::fs::create_dir_all(&omarchy).unwrap();
        std::fs::write(
            omarchy.join("colors.toml"),
            "background = \"#181818\"\nforeground = \"#EAEAEA\"\naccent = \"#654321\"\n",
        )
        .unwrap();
        std::fs::create_dir_all(home.join(".config/ryoku/current")).unwrap();
        std::fs::write(
            home.join(".config/ryoku/current/theme.name"),
            "fixture-triad",
        )
        .unwrap();
        let dir = home.join(".local/share/ryoku/themes/fixture-triad");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("scheme.json"), RYOKU_FIXTURE).unwrap();

        let theme = resolve_auto(Some(&home), None).expect("ryoku theme");
        assert_eq!(
            theme.accent,
            rgb(0xE6, 0x33, 0x12),
            "a stale omarchy copy shadowed the running desktop"
        );
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn a_machine_with_no_desktop_theme_falls_back_to_terminal() {
        let home = temp_home("empty");
        assert!(resolve_auto(Some(&home), None).is_none());
        assert!(resolve_auto(None, None).is_none());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn no_derived_palette_takes_the_magenta_slot() {
        let home = temp_home("magenta");
        let dir = home.join(".local/state/omarchy/current/theme");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("colors.toml"), OMARCHY_FIXTURE).unwrap();
        let theme = resolve_auto(Some(&home), None).unwrap();
        for slot in [
            theme.dim,
            theme.accent,
            theme.border,
            theme.title,
            theme.selected,
        ] {
            assert_ne!(slot, rgb(0x8A, 0x85, 0x78), "magenta leaked into a slot");
        }
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn every_derived_palette_keeps_text_readable() {
        let home = temp_home("contrast");
        let dir = home.join(".local/state/omarchy/current/theme");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("colors.toml"), OMARCHY_FIXTURE).unwrap();
        let derived = resolve_auto(Some(&home), None).expect("derived");

        for name in palettes() {
            let theme = by_name(name);
            if let Some(ratio) = contrast(theme.fg, theme.bg) {
                assert!(
                    ratio >= CONTRAST_FLOOR,
                    "{name} body text measures {ratio:.2}:1, below its floor"
                );
            }
        }
        let ratio = contrast(derived.fg, derived.bg)
            .expect("a derived palette carries hex values, so it has a verdict");
        assert!(
            ratio >= CONTRAST_FLOOR,
            "the derived palette is unreadable: {ratio:.2}:1"
        );
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn rssi_uses_its_own_thresholds() {
        let t = Theme::get("terminal");
        assert_eq!(t.rssi_color(-70.0), t.ok);
        assert_eq!(t.rssi_color(-78.0), t.warn, "-78 is fair on the RSSI scale");
        assert_eq!(t.rssi_color(-100.0), t.danger);
    }
}
