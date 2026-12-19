//! Small drawing helpers. No widget library beyond ratatui primitives, so the
//! braille sparkline can render the same "dots" look netwatch uses.

use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

/// A byte count in binary units: the divisor is 1024, so the label says so.
pub fn bytes(v: u64) -> String {
    const K: f64 = 1024.0;
    let f = v as f64;
    if f >= K * K * K * K {
        format!("{:.2} TiB", f / (K * K * K * K))
    } else if f >= K * K * K {
        format!("{:.2} GiB", f / (K * K * K))
    } else if f >= K * K {
        format!("{:.1} MiB", f / (K * K))
    } else if f >= K {
        format!("{:.0} KiB", f / K)
    } else {
        format!("{v} B")
    }
}

pub fn bps(v: f64) -> String {
    bitrate(v * 8.0)
}

/// A router-reported rate in bytes per second as text, `n/a` when the read
/// carried no rate: the placeholder 0 behind a missing flag is not a reading.
pub fn rate_text(bytes: u64, missing: bool) -> String {
    if missing {
        "n/a".into()
    } else {
        bps(bytes as f64)
    }
}

/// A byte counter, or `n/a` under `Traffic::session_missing`.
pub fn counter_text(v: u64, missing: bool) -> String {
    if missing {
        "n/a".into()
    } else {
        bytes(v)
    }
}

#[cfg(test)]
mod rate_text_tests {
    use super::rate_text;

    #[test]
    fn a_missing_rate_is_not_a_zero() {
        assert_eq!(rate_text(0, true), "n/a");
        assert_eq!(rate_text(125, true), "n/a", "the placeholder is ignored");
        assert_eq!(rate_text(0, false), "0 bps", "a measured zero stays zero");
        assert_eq!(rate_text(125, false), "1.0 kbps");
    }
}

/// `bps` is for byte counters: it multiplies by eight. A measured rate is
/// already in bits, so it needs this one instead. A positive rate too small
/// for the last printed digit reads `<1 bps`, never `0 bps`: zero is a
/// reading of its own.
pub fn bitrate(bits: f64) -> String {
    if bits >= 1e9 {
        format!("{:.2} Gbps", bits / 1e9)
    } else if bits >= 1e6 {
        format!("{:.2} Mbps", bits / 1e6)
    } else if bits >= 1e3 {
        format!("{:.1} kbps", bits / 1e3)
    } else if bits > 0.0 && bits < 0.5 {
        "<1 bps".into()
    } else {
        format!("{bits:.0} bps")
    }
}

/// A scale label for a rate in bits per second, short enough for a chart
/// gutter: an SI prefix (`k`, `M`, `G`, none for plain bits), at most three
/// significant digits and no trailing zeros, so `5M`, `1.25M`, `200k`, `40`.
/// The panel title names the unit. A positive value under one bit reads `<1`.
pub fn rate_tick(bits: f64) -> String {
    if !bits.is_finite() || bits <= 0.0 {
        return "0".into();
    }
    if bits < 1.0 {
        return "<1".into();
    }
    let (scaled, prefix) = if bits >= 1e9 {
        (bits / 1e9, "G")
    } else if bits >= 1e6 {
        (bits / 1e6, "M")
    } else if bits >= 1e3 {
        (bits / 1e3, "k")
    } else {
        (bits, "")
    };
    let digits = if scaled >= 100.0 {
        0
    } else if scaled >= 10.0 {
        1
    } else {
        2
    };
    let mut text = format!("{scaled:.digits$}");
    if text.contains('.') {
        while text.ends_with('0') {
            text.pop();
        }
        if text.ends_with('.') {
            text.pop();
        }
    }
    format!("{text}{prefix}")
}

pub fn dur(secs: u64) -> String {
    if secs >= 30 * 86_400 {
        format!("{}d", secs / 86_400)
    } else if secs >= 86_400 {
        format!("{}d {}h", secs / 86_400, (secs % 86_400) / 3600)
    } else if secs >= 3600 {
        format!("{}h {}m", secs / 3600, (secs % 3600) / 60)
    } else if secs >= 60 {
        format!("{}m", secs / 60)
    } else {
        format!("{secs}s")
    }
}

pub fn opt_f(v: Option<f32>, unit: &str) -> String {
    match v {
        Some(x) => format!("{x:.0} {unit}"),
        None => "-".to_string(),
    }
}

pub fn opt_s(v: &Option<String>) -> String {
    v.clone().unwrap_or_else(|| "-".into())
}

pub fn kv<'a>(label: &'a str, value: String, value_style: Style, dim: Color) -> Line<'a> {
    Line::from(vec![
        Span::styled(format!("{label:<10}"), Style::default().fg(dim)),
        Span::styled(value, value_style),
    ])
}

/// A horizontal fill bar, e.g. a local data budget. `ascii` draws it with
/// `#` and `.` for terminals without block glyphs.
pub fn bar<'a>(fraction: f64, width: usize, color: Color, dim: Color, ascii: bool) -> Line<'a> {
    let filled = ((fraction.clamp(0.0, 1.0)) * width as f64).round() as usize;
    let (full, empty) = if ascii { ('#', '.') } else { ('█', '░') };
    let mut s = String::new();
    for i in 0..width {
        s.push(if i < filled { full } else { empty });
    }
    Line::from(vec![
        Span::styled(s, Style::default().fg(color)),
        Span::raw(" "),
        // Rounded down and uncapped: 99.6% must not read 100% beside a
        // budget that is not spent, and 150% stays 150% past a full bar.
        Span::styled(
            format!("{:.0}%", crate::usage::floor_percent(fraction, 0)),
            Style::default().fg(dim),
        ),
    ])
}

/// Sparkline scaled to a FIXED range (used for signal metrics, where the
/// physical domain is known). Auto-scaling made a single sample paint one column
/// at the right edge - invisible - and made two series incomparable.
/// Segmented threshold ruler: the bar itself carries the quality zones, and the
/// fill shows where the reading sits. It replaced the circular gauge for signal
/// metrics, and the last circle (download/upload on the Signal tab) is gone too:
/// the Speed section draws a mirrored plot now.
/// Domain + threshold zones for a `ruler`. Grouped so the call stays readable.
pub struct RulerSpec {
    pub min: f64,
    pub max: f64,
    pub poor_until: f64,
    pub fair_until: f64,
    pub width: usize,
}

pub fn ruler<'a>(value: f64, spec: &RulerSpec, ok: Color, warn: Color, danger: Color) -> Line<'a> {
    let (min, max, width) = (spec.min, spec.max, spec.width);
    let span = (max - min).max(1e-9);
    let frac = ((value - min) / span).clamp(0.0, 1.0);
    let filled = (frac * width as f64).round() as usize;

    // ONE colour for the whole row: the quality of this reading. A rainbow of
    // zones made a "fair" row look red, orange and green at once.
    let colour = if value < spec.poor_until {
        danger
    } else if value < spec.fair_until {
        warn
    } else {
        ok
    };

    // Threshold positions, so the zones stay readable without colouring the row.
    let tick_at = |bound: f64| -> Option<usize> {
        let f = (bound - min) / span;
        if f > 0.0 && f < 1.0 {
            Some((f * width as f64).round() as usize)
        } else {
            None
        }
    };
    let ticks: Vec<usize> = [spec.poor_until, spec.fair_until]
        .iter()
        .filter_map(|b| tick_at(*b))
        .collect();

    let mut spans: Vec<Span> = Vec::new();
    let mut run = String::new();
    let mut run_filled = true;
    for i in 0..width {
        let now_filled = i < filled;
        // Ticks only mark the EMPTY part, so the fill stays a solid block.
        let is_tick = ticks.contains(&i) && !now_filled;
        if now_filled != run_filled {
            spans.push(if run_filled {
                Span::styled(
                    std::mem::take(&mut run),
                    Style::default().fg(colour).add_modifier(Modifier::BOLD),
                )
            } else {
                Span::styled(std::mem::take(&mut run), Style::default().fg(colour))
            });
            run_filled = now_filled;
        }
        if is_tick {
            run.push('┊');
        } else {
            run.push(if now_filled { '█' } else { '░' });
        }
    }
    spans.push(if run_filled {
        Span::styled(
            run,
            Style::default().fg(colour).add_modifier(Modifier::BOLD),
        )
    } else {
        Span::styled(run, Style::default().fg(colour))
    });
    Line::from(spans)
}

pub fn title_style(color: Color) -> Style {
    Style::default().fg(color).add_modifier(Modifier::BOLD)
}

/// The graphemes of `s` with the cells each takes, split and measured the
/// way ratatui's buffer writes them (`Span::styled_graphemes`, then
/// `CellWidth`). A column measured here is the column the frame draws: a
/// whole-string width disagrees with the buffer on text such as Arabic
/// lam-alef, which one string rule counts as one cell and the buffer writes
/// as two graphemes of one cell each. Control characters are dropped, as the
/// buffer drops them.
pub fn graphemes(s: &str) -> Vec<(String, usize)> {
    use ratatui::buffer::CellWidth;
    let span = Span::raw(s);
    span.styled_graphemes(Style::default())
        .map(|g| (g.symbol.to_string(), usize::from(g.symbol.cell_width())))
        .collect()
}

fn printable_ascii(s: &str) -> bool {
    s.bytes().all(|b| (0x20..0x7f).contains(&b))
}

/// Display width in terminal cells, as the frame draws `s` (see
/// [`graphemes`]), so names in any script keep the columns aligned.
pub fn width_of(s: &str) -> usize {
    if printable_ascii(s) {
        return s.len();
    }
    graphemes(s).iter().map(|(_, w)| w).sum()
}

/// Pad to an exact display width, cutting from the end when the text is wider.
pub fn pad(s: &str, width: usize) -> String {
    let mut out = String::new();
    let mut used = 0;
    if printable_ascii(s) {
        out.push_str(&s[..s.len().min(width)]);
        used = out.len();
    } else {
        for (g, w) in graphemes(s) {
            if used + w > width {
                break;
            }
            out.push_str(&g);
            used += w;
        }
    }
    while used < width {
        out.push(' ');
        used += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The width a column is measured with is the width the buffer writes,
    /// for every script the SMS and client names carry. A sample whose
    /// whole-string width differs from the buffer's (lam-alef) is the one
    /// that shifted a column before.
    #[test]
    fn a_measured_width_is_the_drawn_width() {
        use ratatui::buffer::Buffer;
        use ratatui::layout::Rect;
        let samples = [
            "plain ascii",
            "لا",
            "الاستقبال لا يعمل",
            "مَرْحَبًا",
            "e\u{301}te\u{301}",
            "مرحبا hello 123",
            "日本語のテキスト",
            "ok 👍 done",
            "👨‍👩‍👧 family",
            "ｶﾞｷﾞ",
            "tab\there",
        ];
        for s in samples {
            let mut buf = Buffer::empty(Rect::new(0, 0, 80, 1));
            let (x, _) = buf.set_stringn(0, 0, s, 80, Style::default());
            assert_eq!(width_of(s), usize::from(x), "{s:?}");
            for n in 0..=width_of(s) + 1 {
                let padded = pad(s, n);
                assert_eq!(width_of(&padded), n, "pad {s:?} to {n}");
                let cut = crate::ui::tabs::truncate(s, n);
                assert!(width_of(&cut) <= n, "truncate {s:?} to {n}: {cut:?}");
            }
        }
        assert_eq!(width_of("لا"), 2);
    }

    /// Every step divides by 1024, so every label is the binary one: a GiB
    /// is 7.4% larger than a GB, and a budget set in GiB must read in GiB.
    #[test]
    fn bytes_label_binary_units() {
        assert_eq!(bytes(1024 * 1024 * 1024), "1.00 GiB");
        assert_eq!(bytes(1_000_000_000), "953.7 MiB");
        assert_eq!(bytes(1023), "1023 B");
        assert_eq!(bytes(5 * 1024 * 1024 * 1024 * 1024 / 2), "2.50 TiB");
    }

    #[test]
    fn byte_and_rate_formatting() {
        assert_eq!(bytes(0), "0 B");
        assert_eq!(bytes(1024), "1 KiB");
        assert_eq!(bytes(1024 * 1024), "1.0 MiB");
        assert!(bytes(1024 * 1024 * 1024 * 1024).ends_with("TiB"));
        assert_eq!(bps(125_000.0), "1.00 Mbps");
        // The kilo prefix is lowercase, as SI writes it.
        assert_eq!(bps(25_000.0), "200.0 kbps");
        assert_eq!(bitrate(200_000.0), "200.0 kbps");
    }

    /// Every rate decade prints a non-zero label, and only a zero prints 0.
    #[test]
    fn a_positive_rate_never_prints_as_zero() {
        for (bytes, text) in [
            (0.0, "0 bps"),
            (0.01, "<1 bps"),
            (12.5, "100 bps"),
            (125.0, "1.0 kbps"),
            (12_500.0, "100.0 kbps"),
            (125_000.0, "1.00 Mbps"),
            (1_250_000.0, "10.00 Mbps"),
            (12_500_000.0, "100.00 Mbps"),
            (125_000_000.0, "1.00 Gbps"),
        ] {
            assert_eq!(bps(bytes), text, "{bytes} B/s");
        }
        for (bits, text) in [
            (0.0, "0"),
            (0.4, "<1"),
            (100.0, "100"),
            (1_000.0, "1k"),
            (100_000.0, "100k"),
            (1_250_000.0, "1.25M"),
            (10_000_000.0, "10M"),
            (100_000_000.0, "100M"),
            (1e9, "1G"),
            (f64::NAN, "0"),
        ] {
            assert_eq!(rate_tick(bits), text, "{bits} bit/s");
        }
    }

    #[test]
    fn ruler_marks_the_value_and_paints_zones() {
        let spec = RulerSpec {
            min: -140.0,
            max: -44.0,
            poor_until: -100.0,
            fair_until: -80.0,
            width: 40,
        };
        let line = ruler(
            -96.0,
            &spec,
            Color::Indexed(2),
            Color::Indexed(3),
            Color::Indexed(1),
        );
        let text: String = line.spans.iter().map(|s| s.content.clone()).collect();
        assert_eq!(
            text.chars().count(),
            40,
            "the ruler is exactly `width` cells"
        );
        let filled = text.chars().filter(|c| *c == '█').count();
        assert_eq!(filled, 18, "(-96 + 140) / 96 = 46% of 40 cells");
        assert!(
            text.contains('┊'),
            "threshold marks must stay visible: {text}"
        );
        let colours: std::collections::BTreeSet<String> = line
            .spans
            .iter()
            .map(|s| format!("{:?}", s.style.fg))
            .collect();
        assert_eq!(
            colours.len(),
            1,
            "one colour per row, not a rainbow: {colours:?}"
        );

        // out-of-range values clamp instead of overflowing the bar
        let wide = RulerSpec { width: 20, ..spec };
        let low = ruler(
            -200.0,
            &wide,
            Color::Indexed(2),
            Color::Indexed(3),
            Color::Indexed(1),
        );
        let low_text: String = low.spans.iter().map(|s| s.content.clone()).collect();
        assert_eq!(low_text.chars().filter(|c| *c == '█').count(), 0);
        assert_eq!(
            low.spans[0].style.fg,
            Some(Color::Indexed(1)),
            "out-of-range low must read as danger"
        );
        let high = ruler(
            0.0,
            &wide,
            Color::Indexed(2),
            Color::Indexed(3),
            Color::Indexed(1),
        );
        let high_text: String = high.spans.iter().map(|s| s.content.clone()).collect();
        assert_eq!(high_text.chars().filter(|c| *c == '█').count(), 20);
        assert_eq!(
            high.spans[0].style.fg,
            Some(Color::Indexed(2)),
            "top of range reads good"
        );
    }

    #[test]
    fn padding_counts_display_columns() {
        // Arabic host names must not shift the columns after them.
        let name = "الشاشة";
        assert_eq!(width_of(&pad(name, 20)), 20);
        assert_eq!(width_of(&pad("tv", 20)), 20);
        assert_eq!(pad("abcdef", 3), "abc");
        assert_eq!(width_of(&pad("غرفة المعيشة", 12)), 12);
    }

    #[test]
    fn bitrate_takes_bits_and_bps_takes_bytes() {
        // `bps` multiplies by eight (src/ui/widgets.rs:23) and is fed byte
        // counters. A measured rate is already bits; through `bps` it showed 8x.
        assert_eq!(bitrate(94_000_000.0), "94.00 Mbps");
        assert_eq!(bps(94_000_000.0 / 8.0), "94.00 Mbps");
    }
}
