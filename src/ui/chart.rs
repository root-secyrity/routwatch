//! Shared chart rendering: one braille renderer, one time window.
//!
//! Behaviour ported from the family's `graph` module (netwatch 0.40.0, MIT):
//! a cell is coloured by how high it sits in the plot, the rx/tx pair grows
//! away from a single zero row, and a column is the same moment in every
//! series because the samples are resampled onto one window first.
//!
//! No `App`, no `Theme`, no network: a `Buffer`, a `Rect`, plain samples and
//! colours in, pixels out.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use std::collections::VecDeque;

pub(super) struct UnifiedChart {
    width: usize,
    height: usize,
    /// Rows of the horizontal guides: the geometric ticks by default, or the
    /// rows a value scale puts its labelled ticks on (`with_rows`).
    rows: Vec<usize>,
}

impl UnifiedChart {
    pub(super) fn new(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            rows: Self::y_ticks(height),
        }
    }

    /// The same plot with its horizontal guides on `rows`, the rows a value
    /// axis labels (`value_ticks`), so every guide names a value.
    pub(super) fn with_rows(mut self, rows: impl IntoIterator<Item = usize>) -> Self {
        self.rows = rows.into_iter().filter(|r| *r < self.height).collect();
        self
    }

    pub(super) fn project(value: u64, span: u64, width: usize) -> usize {
        if span == 0 {
            return 0;
        }
        ((u128::from(value.min(span)) * width.saturating_sub(1) as u128 + u128::from(span / 2))
            / u128::from(span)) as usize
    }

    pub(super) fn ordinate(value: f64, [lo, hi]: [f64; 2], height: usize) -> usize {
        (((hi - value) / (hi - lo)).clamp(0., 1.) * height.saturating_sub(1) as f64).round()
            as usize
    }

    /// The interior positions a guide line sits on along an axis of `size`
    /// cells: the midpoint, plus the quarters once `dense`. Axis labels read
    /// the same list, so a labelled tick and its guide share one column.
    fn ticks(size: usize, dense: bool) -> Vec<usize> {
        let Some(last) = size.checked_sub(1) else {
            return Vec::new();
        };
        if dense {
            vec![(last + 2) / 4, last.div_ceil(2), (3 * last + 2) / 4]
        } else {
            vec![last.div_ceil(2)]
        }
    }

    /// The columns of the vertical guides of a plot `width` cells wide.
    pub(super) fn x_ticks(width: usize) -> Vec<usize> {
        if width < 16 {
            return Vec::new();
        }
        Self::ticks(width, width >= 40)
    }

    /// The rows of the horizontal guides of a plot `height` rows high.
    pub(super) fn y_ticks(height: usize) -> Vec<usize> {
        if height < 3 {
            return Vec::new();
        }
        Self::ticks(height, height >= 8)
    }

    pub(super) fn guide(&self, x: usize, y: usize, ascii: bool) -> Option<&'static str> {
        if self.width < 16 || self.height < 3 {
            return None;
        }
        match (
            Self::x_ticks(self.width).contains(&x),
            self.rows.contains(&y),
        ) {
            (true, true) => Some(if ascii { "+" } else { "┼" }),
            (true, false) => Some(if ascii { "|" } else { "┆" }),
            (false, true) => Some(if ascii { "-" } else { "┄" }),
            _ => None,
        }
    }

    pub(super) fn background(&self, buf: &mut Buffer, area: Rect, ascii: bool) {
        for y in 0..area.height {
            for x in 0..area.width {
                if let Some(g) = self.guide(x.into(), y.into(), ascii) {
                    if let Some(cell) = buf.cell_mut((area.x + x, area.y + y)) {
                        if cell.symbol() == " " {
                            cell.set_symbol(g).set_fg(Color::DarkGray);
                        }
                    }
                }
            }
        }
    }

    pub(super) fn band(
        &self,
        row: &str,
        y: usize,
        ink: Color,
        dim: Style,
        ascii: bool,
    ) -> Vec<Span<'static>> {
        let mut spans = Vec::new();
        let mut text = String::new();
        let mut is_grid = false;
        for (x, ch) in row.chars().enumerate() {
            let guide = if ch == ' ' && y > 0 && y + 1 < self.height {
                self.guide(x, y, ascii)
            } else {
                None
            };
            if guide.is_some() != is_grid {
                if !text.is_empty() {
                    spans.push(Span::styled(
                        std::mem::take(&mut text),
                        if is_grid { dim } else { ink.into() },
                    ));
                }
                is_grid = !is_grid;
            }
            if let Some(g) = guide {
                text.push_str(g)
            } else if ascii {
                text.push(ascii_glyph(ch))
            } else {
                text.push(ch)
            }
        }
        spans.push(Span::styled(text, if is_grid { dim } else { ink.into() }));
        spans
    }
}

/// Cross-cutting preferences, built once per frame from `App::chart_opts`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChartOpts {
    /// Single-width ASCII glyphs instead of braille.
    pub ascii: bool,
    /// Draw a floor dot under a zero sample, so quiet reads as quiet.
    pub baseline: bool,
}

impl Default for ChartOpts {
    fn default() -> Self {
        Self {
            ascii: false,
            baseline: true,
        }
    }
}

/// Braille dot bit per sub-row, left then right column of a cell.
const BRAILLE_LEFT: [u8; 4] = [0x01, 0x02, 0x04, 0x40];
const BRAILLE_RIGHT: [u8; 4] = [0x08, 0x10, 0x20, 0x80];
const BRAILLE_BASE: u32 = 0x2800;

/// Braille area plot at two samples per cell column, growing up from the
/// bottom edge (`flip` grows down from the top: that is the mirrored half).
///
/// `samples` is oldest-first, and the whole series is one colour: the shape
/// carries the reading, so nothing about a cell depends on how high it sits.
pub fn area_graph(
    buf: &mut Buffer,
    area: Rect,
    samples: &[u64],
    max: u64,
    color: Color,
    flip: bool,
    baseline: bool,
) {
    area_graph_range(buf, area, samples, 0, max, color, flip, baseline);
}

/// [`area_graph`] over an explicit range, for a series with a physical domain
/// (RSRP lives between -140 and -44 dBm, and its floor is not zero).
#[allow(clippy::too_many_arguments)]
pub fn area_graph_range(
    buf: &mut Buffer,
    area: Rect,
    samples: &[u64],
    min: u64,
    max: u64,
    color: Color,
    flip: bool,
    baseline: bool,
) {
    if area.width == 0 || area.height == 0 || max <= min {
        return;
    }
    let w = area.width as usize;
    let h = area.height as usize;
    let sub_h = h * 4;

    for cx in 0..w {
        let lh = sub_height(samples.get(cx * 2).copied().unwrap_or(min), min, max, sub_h);
        let rh = sub_height(
            samples.get(cx * 2 + 1).copied().unwrap_or(min),
            min,
            max,
            sub_h,
        );
        // A zero sample still draws its baseline dot: a gap reads as "no data"
        // when what happened was "no traffic".
        let (lh, rh) = if baseline {
            (lh.max(1), rh.max(1))
        } else if lh == 0 && rh == 0 {
            continue;
        } else {
            (lh, rh)
        };

        for cy in 0..h {
            let mut bits: u8 = 0;
            for s in 0..4 {
                let from_top = cy * 4 + s;
                let depth = if flip { from_top + 1 } else { sub_h - from_top };
                if lh >= depth {
                    bits |= BRAILLE_LEFT[s];
                }
                if rh >= depth {
                    bits |= BRAILLE_RIGHT[s];
                }
            }
            if bits == 0 {
                continue;
            }
            let Some(ch) = char::from_u32(BRAILLE_BASE | bits as u32) else {
                continue;
            };
            if let Some(cell) = buf.cell_mut((area.x + cx as u16, area.y + cy as u16)) {
                cell.set_char(ch);
                cell.set_style(Style::default().fg(color));
            }
        }
    }
}

/// Sub-cell height of `v` inside `min..=max`, rounded half up in integers.
fn sub_height(v: u64, min: u64, max: u64, sub_h: usize) -> usize {
    if max <= min {
        return 0;
    }
    let v = v.clamp(min, max) - min;
    let span = max - min;
    ((v as u128 * sub_h as u128 * 2 + span as u128) / (span as u128 * 2)) as usize
}

/// Draw `data` (oldest first) into `area`, one value per column bucket.
pub fn render_with_max(
    buf: &mut Buffer,
    area: Rect,
    data: &[u64],
    max: u64,
    base: Color,
    opts: ChartOpts,
) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    if opts.ascii {
        render_ascii(buf, area, data, max, base, opts, false);
    } else {
        let samples = two_per_column(data, area.width);
        area_graph(buf, area, &samples, max, base, false, opts.baseline);
    }
}

/// Single-width fallback glyphs, bottom-anchored in the same order as the
/// eighths. A font that draws braille or blocks double-width still gets one
/// character per cell here, so a line cannot wrap in the middle of a plot.
const ASCII_LEVELS: [char; 9] = [' ', '.', ':', '-', '=', '+', '*', '#', '%'];

/// The mark a measured zero takes in ASCII mode: `.` is already the lowest
/// bar, so the zero sits on the baseline instead.
pub(crate) const ASCII_ZERO_MARK: char = '_';

/// The ASCII stand-in for one plot glyph: a block eighth becomes the level of
/// the same height, the middle-dot zero mark becomes [`ASCII_ZERO_MARK`], and
/// anything else passes through.
pub(crate) fn ascii_glyph(ch: char) -> char {
    match ch {
        '▁'..='█' => ASCII_LEVELS[(ch as u32 - '▁' as u32) as usize + 1],
        '·' => ASCII_ZERO_MARK,
        c => c,
    }
}

/// [`ascii_glyph`] when `ascii` is on, the glyph itself otherwise.
pub(crate) fn ascii_glyph_if(ch: char, ascii: bool) -> char {
    if ascii {
        ascii_glyph(ch)
    } else {
        ch
    }
}

/// [`ascii_glyph`] over a whole row when `ascii` is on.
pub(crate) fn ascii_row(row: &str, ascii: bool) -> String {
    if ascii {
        row.chars().map(ascii_glyph).collect()
    } else {
        row.to_string()
    }
}

/// One ASCII glyph per cell. `flip` hangs it from the top for the mirrored
/// half.
fn render_ascii(
    buf: &mut Buffer,
    area: Rect,
    data: &[u64],
    max: u64,
    color: Color,
    opts: ChartOpts,
    flip: bool,
) {
    if max == 0 || area.width == 0 || area.height == 0 {
        return;
    }
    let cell_w = area.width as usize;
    let cell_h = area.height as usize;
    let start = data.len().saturating_sub(cell_w);
    let samples = &data[start..];
    let offset = cell_w.saturating_sub(samples.len());
    for (i, &v) in samples.iter().enumerate() {
        let mut eighths = (v.min(max) as u128 * cell_h as u128 * 8 / max as u128) as usize;
        if opts.baseline {
            eighths = eighths.max(1);
        } else if eighths == 0 {
            continue;
        }
        let x = area.x + (offset + i) as u16;
        for cy in 0..cell_h {
            let from_bottom = if flip { cy } else { cell_h - 1 - cy };
            let level = eighths.saturating_sub(from_bottom * 8).min(8);
            let glyph = ASCII_LEVELS[level];
            if glyph == ' ' {
                continue;
            }
            if let Some(cell) = buf.cell_mut((x, area.y + cy as u16)) {
                cell.set_char(glyph);
                cell.set_style(Style::default().fg(color));
            }
        }
    }
}

/// Right-align `data` into exactly `2 * width` samples, zero-padding the left.
pub fn two_per_column(data: &[u64], width: u16) -> Vec<u64> {
    let want = width as usize * 2;
    let take = data.len().min(want);
    let mut out = vec![0u64; want - take];
    out.extend_from_slice(&data[data.len() - take..]);
    out
}

/// An in-text sparkline: the same renderer, converted back to `Line`s so it
/// slots into a `Paragraph` beside its label.
#[allow(clippy::too_many_arguments)]
pub fn spark_lines(
    values: &VecDeque<f64>,
    width: usize,
    height: usize,
    base: Color,
    min: u64,
    max: u64,
    opts: ChartOpts,
) -> Vec<Line<'static>> {
    if width == 0 || height == 0 {
        return Vec::new();
    }
    let (min, max) = if max <= min {
        (min, min + 1)
    } else {
        (min, max)
    };
    let data: Vec<u64> = values
        .iter()
        .map(|v| (v.max(0.0) as u64).clamp(min, max) - min)
        .collect();
    let mut buf = Buffer::empty(Rect::new(0, 0, width as u16, height as u16));
    let area = buf.area;
    render_with_max(&mut buf, area, &data, max - min, base, opts);
    (0..height as u16)
        .map(|y| {
            let spans: Vec<Span<'static>> = (0..width as u16)
                .map(|x| {
                    let cell = &buf[(x, y)];
                    // Untouched cells stay spaces. A braille blank (U+2800)
                    // would be invisible in most fonts, but a font without that
                    // glyph paints a fallback box in every empty cell of the
                    // plot, which reads as a stray character.
                    Span::styled(cell.symbol().to_string(), Style::default().fg(cell.fg))
                })
                .collect();
            Line::from(spans)
        })
        .collect()
}

/// [`spark_lines`] for a series with a signed physical domain (RSRP -140..-44
/// dBm, RSRQ -20..-3 dB, SINR -10..30 dB).
///
/// The values are shifted onto zero here, so the renderer keeps one unsigned
/// range while the caller keeps its float domain. Casting a negative domain
/// straight to `u64` (`(-44.0).max(1.0) as u64 == 1`) collapsed every signal
/// graph to a flat line, and the existing tests did not catch it because a
/// baseline dot still paints.
#[allow(clippy::too_many_arguments)]
pub fn spark_lines_scaled(
    values: &VecDeque<f64>,
    width: usize,
    height: usize,
    base: Color,
    min: f64,
    max: f64,
    opts: ChartOpts,
) -> Vec<Line<'static>> {
    let span = (max - min).max(1.0);
    let shifted: VecDeque<f64> = values.iter().map(|v| v - min).collect();
    spark_lines(&shifted, width, height, base, 0, span.round() as u64, opts)
}

/// [`spark_lines`] with the ceiling derived from the data.
pub fn spark_auto(
    values: &VecDeque<f64>,
    width: usize,
    height: usize,
    base: Color,
    opts: ChartOpts,
) -> Vec<Line<'static>> {
    let max = values.iter().cloned().fold(0.0_f64, f64::max).max(1.0) as u64;
    spark_lines(values, width, height, base, 0, max, opts)
}

/// Right-align `data` onto one time window of `slots` columns, taking the
/// maximum of the samples that land in each slot.
///
/// The column a point on the ruler lands in.
///
/// One map from (seconds from the left edge, window, columns) to a column, so
/// two panels drawn over the same window cannot disagree about where a sample
/// sits. Every plot and both resamplers below call this and nothing else.
pub fn slot_of(from_left: u64, window_secs: u64, slots: usize) -> usize {
    if slots == 0 || window_secs == 0 {
        return 0;
    }
    let slot = (from_left as u128 * slots as u128 / window_secs as u128) as usize;
    slot.min(slots - 1)
}

/// The columns one sample covers: from the instant it was read back over the
/// interval it stands for, so a source coarser than the column grid still fills
/// every column it was measured over. `None` when the sample sits outside the
/// window.
pub fn sample_slots(
    age: u64,
    secs_per_sample: u64,
    window_secs: u64,
    slots: usize,
) -> Option<(usize, usize)> {
    if slots == 0 || window_secs == 0 || age >= window_secs {
        return None;
    }
    let secs_per_sample = secs_per_sample.max(1);
    let newest = window_secs - age - 1;
    let oldest = newest.saturating_sub(secs_per_sample - 1);
    Some((
        slot_of(oldest, window_secs, slots),
        slot_of(newest, window_secs, slots),
    ))
}

/// A sample stands for the whole interval it was measured over, not for one
/// instant: mapping only its timestamp leaves holes wherever the source is
/// coarser than a column, and the plot then reads as dropouts instead of a
/// steady series. Averaging is wrong for the same job: this is a spike hunt,
/// and a one-second stall disappears into the quiet seconds around it.
pub fn resample_to_window(
    data: &[u64],
    secs_per_sample: u64,
    window_secs: u64,
    slots: usize,
) -> Vec<u64> {
    let mut out = vec![0u64; slots];
    if slots == 0 || window_secs == 0 || data.is_empty() {
        return out;
    }
    let secs_per_sample = secs_per_sample.max(1);
    for (i, &v) in data.iter().enumerate() {
        let Some((first, last)) = sample_slots(
            (data.len() - 1 - i) as u64 * secs_per_sample,
            secs_per_sample,
            window_secs,
            slots,
        ) else {
            continue;
        };
        for slot in out.iter_mut().take(last + 1).skip(first) {
            *slot = (*slot).max(v);
        }
    }
    out
}

/// Right-align `data` onto one time window of `slots` columns, keeping the
/// smallest sample that lands in each slot.
///
/// The companion of [`resample_to_window`] for a quality series: what matters
/// there is the dip, so the bucket takes the worst reading instead of the
/// biggest. `None` means no sample covered that slot, which must stay blank
/// rather than read as "no signal".
pub fn resample_min_to_window(
    data: &[u64],
    secs_per_sample: u64,
    window_secs: u64,
    slots: usize,
) -> Vec<Option<u64>> {
    let mut out = vec![None; slots];
    if slots == 0 || window_secs == 0 || data.is_empty() {
        return out;
    }
    let secs_per_sample = secs_per_sample.max(1);
    for (i, &v) in data.iter().enumerate() {
        let Some((first, last)) = sample_slots(
            (data.len() - 1 - i) as u64 * secs_per_sample,
            secs_per_sample,
            window_secs,
            slots,
        ) else {
            continue;
        };
        for slot in out.iter_mut().take(last + 1).skip(first) {
            *slot = Some(match *slot {
                Some(current) => current.min(v),
                None => v,
            });
        }
    }
    out
}

/// Right-align a quality series onto one time window of `slots` columns,
/// keeping the smallest reading in each one.
///
/// The signed-domain companion of [`resample_min_to_window`]: values are
/// shifted by `min` for the integer resampler and back afterwards, so a series
/// in dBm or dB keeps its physical domain. A slot no sample reached holds
/// `min`, the floor of that domain, which draws nothing above the baseline.
pub fn resample_scaled_to_window(
    values: &VecDeque<f64>,
    min: f64,
    secs_per_sample: u64,
    window_secs: u64,
    slots: usize,
) -> VecDeque<f64> {
    let shifted: Vec<u64> = values.iter().map(|v| (*v - min).max(0.0) as u64).collect();
    resample_min_to_window(&shifted, secs_per_sample, window_secs, slots)
        .into_iter()
        .map(|slot| slot.map_or(min, |v| v as f64 + min))
        .collect()
}

/// Place timed readings `(at_ms, value)`, oldest first, on one time window of
/// `slots` columns that ends at `now_ms`, keeping the smallest reading in each
/// column.
///
/// A reading stands for the poll interval it closes: back to the reading
/// before it unless [`crate::network::radio::is_missed_read`] calls the
/// silence missed, otherwise one `cadence_ms`. A missed read stays
/// blank, so a 30 s outage draws as 30 s of nothing instead of two adjacent
/// columns. A slot no reading reached holds `min`, which draws nothing above
/// the baseline.
///
/// The second half of the pair says which slots no reading reached, so a
/// renderer can leave them unlit ([`blank_unread`]) instead of drawing the
/// floor of the domain where nothing was measured.
pub fn resample_timed_to_window(
    points: &[(u64, f64)],
    min: f64,
    now_ms: u64,
    cadence_ms: u64,
    window_secs: u64,
    slots: usize,
) -> (VecDeque<f64>, Vec<bool>) {
    let mut out: Vec<Option<f64>> = vec![None; slots];
    let window_ms = window_secs.saturating_mul(1000);
    if slots == 0 || window_ms == 0 {
        return (out.iter().map(|_| min).collect(), vec![false; slots]);
    }
    let cadence_ms = cadence_ms.max(1);
    let mut prev: Option<u64> = None;
    for &(at, v) in points {
        let gap = prev.map(|p| at.saturating_sub(p));
        prev = Some(at);
        if at > now_ms || !v.is_finite() {
            continue;
        }
        let v = v.max(min);
        let age = now_ms - at;
        if age >= window_ms {
            continue;
        }
        let span = match gap {
            Some(g) if g > 0 && !crate::network::radio::is_missed_read(g, cadence_ms) => g,
            _ => cadence_ms,
        };
        let newest = window_ms - age - 1;
        let oldest = newest.saturating_sub(span - 1);
        let first = slot_of(oldest, window_ms, slots);
        let last = slot_of(newest, window_ms, slots);
        for slot in out.iter_mut().take(last + 1).skip(first) {
            *slot = Some(slot.map_or(v, |c: f64| c.min(v)));
        }
    }
    let read = out.iter().map(Option::is_some).collect();
    (out.into_iter().map(|s| s.unwrap_or(min)).collect(), read)
}

/// Clear every cell of a chart that no reading reached: a cell holds
/// `per_cell` slots (two in a braille plot), and it is blanked only when none
/// of them was read, so a silence is drawn as nothing at all rather than as a
/// baseline at the floor of the domain.
pub fn blank_unread(lines: &mut [Line<'static>], read: &[bool], per_cell: usize) {
    let per_cell = per_cell.max(1);
    for line in lines.iter_mut() {
        for (x, span) in line.spans.iter_mut().enumerate() {
            let slots = read.get(x * per_cell..((x + 1) * per_cell).min(read.len()));
            if slots.is_some_and(|s| !s.is_empty() && s.iter().all(|r| !r)) {
                span.content = " ".into();
            }
        }
    }
}

/// A ceiling one outlier cannot dominate: the 95th percentile, raised to half
/// again above the median so a steady series does not sit at the ceiling.
pub fn robust_max(data: &[u64], percentile: f64) -> u64 {
    let mut vals: Vec<u64> = data.iter().copied().filter(|&v| v > 0).collect();
    if vals.is_empty() {
        return 1;
    }
    vals.sort_unstable();
    let idx = ((vals.len() - 1) as f64 * percentile).round() as usize;
    let p = vals[idx.min(vals.len() - 1)];
    let median = vals[vals.len() / 2];
    let headroom = median.saturating_add(median / 2).max(median + 1);
    p.max(headroom).max(1)
}

/// A shared-axis pair: rx growing up from the zero line, tx hanging below it.
/// The zero line is one row and belongs to rx, so the two halves cannot draw
/// two parallel baselines a row apart.
///
/// Returns the height of the rx half so the caller can label that row `0`
/// without recomputing the split and drifting from it.
#[allow(clippy::too_many_arguments)]
pub fn render_mirrored_scaled(
    buf: &mut Buffer,
    plot: Rect,
    rx: &[u64],
    tx: &[u64],
    rx_max: u64,
    tx_max: u64,
    rx_color: Color,
    tx_color: Color,
    opts: ChartOpts,
) -> u16 {
    if plot.width == 0 || plot.height == 0 {
        return 0;
    }
    let tx_h = plot.height / 2;
    let rx_h = plot.height - tx_h;
    render_half(
        buf,
        Rect {
            height: rx_h,
            ..plot
        },
        rx,
        rx_max,
        rx_color,
        opts,
        false,
    );
    render_half(
        buf,
        Rect {
            y: plot.y + rx_h,
            height: tx_h,
            ..plot
        },
        tx,
        tx_max,
        tx_color,
        // The zero row the rx half draws is this half's floor too.
        ChartOpts {
            baseline: false,
            ..opts
        },
        true,
    );
    UnifiedChart::new(plot.width.into(), plot.height.into()).background(buf, plot, opts.ascii);
    rx_h
}

#[allow(clippy::too_many_arguments)]
fn render_half(
    buf: &mut Buffer,
    area: Rect,
    data: &[u64],
    max: u64,
    color: Color,
    opts: ChartOpts,
    flip: bool,
) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    if opts.ascii {
        render_ascii(buf, area, data, max, color, opts, flip);
    } else {
        // One sample owns one cell: both dot columns of the cell carry the same
        // value. Asking for two samples per cell instead stretched a short
        // history over the whole plot, so one reading painted a four-cell bar
        // and the bar width changed as the history grew.
        let pad = (area.width as usize).saturating_sub(data.len());
        let mut samples: Vec<u64> = vec![0; pad * 2];
        samples.extend(data.iter().flat_map(|&v| [v, v]));
        area_graph(buf, area, &samples, max, color, flip, opts.baseline);
    }
}

/// Compress `data` into exactly `cells` buckets, keeping the largest sample in
/// each one. A bucket feeds one cell, so a spike can never widen past a cell
/// however long the history is.
pub fn bucket_max(data: &[u64], cells: usize) -> Vec<u64> {
    let mut out = vec![0u64; cells];
    if cells == 0 || data.is_empty() {
        return out;
    }
    for (i, &v) in data.iter().enumerate() {
        let slot = (i * cells / data.len()).min(cells - 1);
        out[slot] = out[slot].max(v);
    }
    out
}

/// Independent samples on exactly `cells` cells, newest on the right. A short
/// record leaves the older cells empty (`None`) instead of repeating a sample
/// to fill them; a longer one keeps the largest sample of each bucket, so a
/// spike survives the squeeze. A measured zero stays `Some(0)`.
pub fn place_samples(data: &[u64], cells: usize) -> Vec<Option<u64>> {
    if data.len() > cells {
        return bucket_max(data, cells).into_iter().map(Some).collect();
    }
    let mut out = vec![None; cells - data.len()];
    out.extend(data.iter().copied().map(Some));
    out
}

/// The smallest 1, 2 or 5 times a power of ten at or above `peak`: the top of
/// a zero-based scale, so the label names a round value the plot really
/// reaches. A non-positive or non-finite peak has no scale and returns 0.
pub fn nice_ceiling(peak: f64) -> f64 {
    if !peak.is_finite() || peak <= 0.0 {
        return 0.0;
    }
    let mut step = 10f64.powf(peak.log10().floor());
    loop {
        for m in [1.0, 2.0, 5.0] {
            let v = m * step;
            // Tolerate the rounding of `powf`, never a value below the peak.
            if v >= peak * (1.0 - 1e-12) {
                return v.max(peak);
            }
        }
        step *= 10.0;
    }
}

/// Rows for two stacked plots that share one time axis: equal heights within
/// one row, the extra row to the first, and a separator row between them once
/// both keep at least two rows. Returns `(first, second, separator)`.
pub fn split_even(bands: usize) -> (usize, usize, bool) {
    let sep = bands >= 5;
    let rows = bands - usize::from(sep);
    let first = if bands >= 2 { rows.div_ceil(2) } else { bands };
    (first, rows - first, sep)
}

/// The labelled ticks of a zero-based bar scale topped at `top` over `rows`
/// text rows: the quarters of the scale once the plot is tall enough for them,
/// else its half, each on the row whose upper edge is nearest that value. The
/// top row and the floor row carry the ceiling and 0, so a tick that rounds
/// onto either is dropped. The rows depend on `rows` alone, so the guides
/// stand at their final place before a scale exists (`top` of 0 names 0).
/// Returns `(row, value)`, top first.
pub fn value_ticks(top: f64, rows: usize) -> Vec<(usize, f64)> {
    if rows < 3 {
        return Vec::new();
    }
    let top = if top.is_finite() { top.max(0.0) } else { 0.0 };
    let quarters: &[usize] = if rows >= 8 { &[3, 2, 1] } else { &[2] };
    let mut out: Vec<(usize, f64)> = Vec::new();
    for &k in quarters {
        let row = (rows as f64 * (4 - k) as f64 / 4.0).round() as usize;
        if row == 0 || row + 1 >= rows || out.iter().any(|(r, _)| *r == row) {
            continue;
        }
        out.push((row, top * k as f64 / 4.0));
    }
    out
}

/// The x-axis strip under a plot indexed by sample, not by time: `newest` on
/// the right edge, and each vertical guide of `UnifiedChart` labelled with how
/// many reads back its column sits. `span` is the number of reads the whole
/// width stands for (the width itself while each read owns one cell), so a
/// squeezed record names its true distance. The strip is the plot's full width
/// from the first frame, so it never moves as reads arrive.
pub fn sample_axis(width: usize, span: usize) -> String {
    let mut out = vec![b' '; width];
    if width == 0 {
        return String::new();
    }
    let last = width - 1;
    let span = span.max(width);
    let mut cols = vec![last, 0];
    cols.extend(UnifiedChart::x_ticks(width));
    for (i, col) in cols.into_iter().enumerate() {
        let back = (last - col) * span / width;
        let label = if i == 0 {
            "newest".to_string()
        } else {
            format!("-{back}")
        };
        let len = label.len();
        if len > width || (i > 0 && back == 0) {
            continue;
        }
        let center = col;
        let start = center.saturating_sub(len / 2).min(width - len);
        let end = start + len;
        if out[start.saturating_sub(1)..(end + 1).min(width)]
            .iter()
            .all(|c| *c == b' ')
        {
            out[start..end].copy_from_slice(label.as_bytes());
        }
    }
    String::from_utf8(out).expect("ASCII ticks")
}

/// The x-axis strip under a time-series plot: the record's start, its
/// midpoint and `now`, each at its own position inside the window.
///
/// The strip is always the plot's full width. The ticks follow the record: a
/// plot that has only collected part of the window labels that part at its true
/// place on the ruler and leaves the older columns unlabelled, rather than
/// compressing ticks into the few columns the record covers. Reserve the right
/// edge for now, then prefer the start and midpoint over the quarter ticks.
pub fn time_axis_window(width: u16, window_secs: u64, record_secs: u64) -> String {
    let w = width as usize;
    let window = window_secs.max(1);
    let record = record_secs.clamp(1, window);
    let mut out = vec![b' '; w];
    for age in [0, record, record / 2, record / 4, record - record / 4] {
        let label = if age == 0 {
            "now".to_string()
        } else {
            format!("-{age}s")
        };
        let len = label.len();
        if len > w {
            continue;
        }
        let center = UnifiedChart::project(window - age, window, w);
        let start = center.saturating_sub(len / 2).min(w - len);
        let end = start + len;
        if out[start.saturating_sub(1)..(end + 1).min(w)]
            .iter()
            .all(|c| *c == b' ')
        {
            out[start..end].copy_from_slice(label.as_bytes());
        }
    }
    String::from_utf8(out).expect("ASCII ticks")
}

/// The axis of a plot that has collected its whole window: the window start on
/// the left, its midpoint, and `now` on the right.
pub fn time_axis(width: u16, secs: u64) -> String {
    time_axis_window(width, secs, secs)
}

#[cfg(test)]
mod tests {
    /// ASCII mode draws no block eighth in any plot on any tab: every plot
    /// glyph has a single-width stand-in.
    #[test]
    fn ascii_glyphs_cover_every_plot() {
        assert_eq!(ascii_glyph('▁'), '.');
        assert_eq!(ascii_glyph('█'), '%');
        assert_eq!(ascii_glyph('·'), ASCII_ZERO_MARK);
        assert_eq!(ascii_glyph('a'), 'a');
        let mut app = crate::app::App::new(
            crate::theme::Theme::get("terminal"),
            crate::theme::GraphStyle::Ascii,
            crate::app::View::Full,
            100,
            1000,
        );
        app.on_snapshot(
            serde_json::from_str(include_str!("../../fixtures/sample-snapshot.json"))
                .expect("fixture"),
            0,
        );
        app.demo_history(480);
        for tab in crate::app::Tab::ALL {
            app.tab = tab;
            for (w, h) in [(112u16, 40u16), (160, 45)] {
                let frame = crate::ui::render_to_string(&app, w, h);
                // A meter (`███░░`) is a gauge, not a plot, and keeps its
                // blocks; every other row is a plot or text.
                let blocks: Vec<char> = frame
                    .lines()
                    .flat_map(|l| l.split('│'))
                    .filter(|cell| !cell.contains('░'))
                    .flat_map(str::chars)
                    .filter(|c| ('▁'..='█').contains(c))
                    .collect();
                assert!(blocks.is_empty(), "{tab:?} {w}x{h}: {blocks:?}\n{frame}");
            }
        }
    }

    use super::*;

    #[test]
    fn placed_samples_never_repeat_and_keep_the_newest_right() {
        assert_eq!(place_samples(&[], 4), vec![None; 4]);
        assert_eq!(place_samples(&[7], 4), vec![None, None, None, Some(7)]);
        // A measured zero is a reading, not a gap.
        assert_eq!(place_samples(&[0, 3], 3), vec![None, Some(0), Some(3)]);
        assert_eq!(
            place_samples(&[1, 2, 3], 3),
            vec![Some(1), Some(2), Some(3)]
        );
        // A longer record keeps the peak of each bucket.
        assert_eq!(place_samples(&[1, 9, 2, 3], 2), vec![Some(9), Some(3)]);
        for n in [0usize, 1, 2, 5, 10, 40, 120, 239, 240, 241, 480] {
            let data: Vec<u64> = (0..n as u64).collect();
            let cells = place_samples(&data, 120);
            assert_eq!(cells.len(), 120, "{n}");
            assert_eq!(cells.iter().flatten().count(), n.min(120), "{n}");
            if n > 0 {
                assert_eq!(cells[119], Some(n as u64 - 1), "{n}");
            }
        }
    }

    #[test]
    fn nice_ceilings_are_round_and_never_below_the_peak() {
        for (peak, want) in [
            (1.0, 1.0),
            (1.2, 2.0),
            (2.0, 2.0),
            (3.0, 5.0),
            (7.0, 10.0),
            (10.0, 10.0),
            (3001.0, 5000.0),
            (0.03, 0.05),
            (123_456.0, 200_000.0),
        ] {
            assert_eq!(nice_ceiling(peak), want, "{peak}");
        }
        for peak in [0.0, -4.0, f64::NAN, f64::INFINITY] {
            assert_eq!(nice_ceiling(peak), 0.0, "{peak}");
        }
        for i in 1..2000 {
            let peak = i as f64 * 0.731;
            let top = nice_ceiling(peak);
            assert!(top >= peak && top <= peak * 5.0, "{peak} -> {top}");
            let m = top / 10f64.powf(top.log10().floor());
            assert!(
                [1.0, 2.0, 5.0].iter().any(|k| (m - k).abs() < 1e-9),
                "{peak} -> {top}"
            );
        }
    }

    #[test]
    fn paired_plots_split_evenly_with_a_separator() {
        assert_eq!(split_even(0), (0, 0, false));
        assert_eq!(split_even(1), (1, 0, false));
        assert_eq!(split_even(2), (1, 1, false));
        assert_eq!(split_even(4), (2, 2, false));
        assert_eq!(split_even(5), (2, 2, true));
        for bands in 2..=60 {
            let (a, b, sep) = split_even(bands);
            assert_eq!(a + b + usize::from(sep), bands, "{bands}");
            assert!(a >= b && a - b <= 1, "{bands}: {a}/{b}");
            assert!(b >= 1, "{bands}");
            assert_eq!(sep, bands >= 5, "{bands}");
            if sep {
                assert!(b >= 2, "{bands}");
            }
        }
    }

    #[test]
    fn value_ticks_sit_on_the_row_of_their_value() {
        assert!(value_ticks(100.0, 2).is_empty());
        // No scale yet: the guide rows already stand, each naming 0.
        assert_eq!(
            value_ticks(0.0, 10).iter().map(|t| t.0).collect::<Vec<_>>(),
            value_ticks(500.0, 10)
                .iter()
                .map(|t| t.0)
                .collect::<Vec<_>>()
        );
        assert_eq!(value_ticks(100.0, 4), vec![(2, 50.0)]);
        for rows in 3..=40 {
            let ticks = value_ticks(1000.0, rows);
            assert_eq!(ticks.is_empty(), rows == 3, "{rows}");
            for (row, v) in &ticks {
                assert!(*row > 0 && row + 1 < rows, "{rows}: {row}");
                // The row's upper edge is within half a row of the value.
                let edge = 1000.0 * (rows - row) as f64 / rows as f64;
                assert!(
                    (edge - v).abs() <= 1000.0 / rows as f64 / 2.0 + 1e-9,
                    "{rows}: row {row} edge {edge} names {v}"
                );
            }
            let chart = UnifiedChart::new(40, rows).with_rows(ticks.iter().map(|t| t.0));
            for y in 0..rows {
                assert_eq!(
                    chart.guide(1, y, false).is_some(),
                    ticks.iter().any(|t| t.0 == y),
                    "{rows}: a guide row without a label, or a label without a guide"
                );
            }
        }
    }

    #[test]
    fn the_sample_axis_is_full_width_and_labels_its_guides() {
        for width in [1usize, 5, 16, 39, 40, 113, 193] {
            let axis = sample_axis(width, width);
            assert_eq!(axis.len(), width, "{width}");
        }
        let axis = sample_axis(100, 100);
        assert!(axis.ends_with("newest"), "{axis}");
        for col in UnifiedChart::x_ticks(100) {
            let back = 99 - col;
            let label = format!("-{back}");
            let at = axis
                .find(&label)
                .unwrap_or_else(|| panic!("{label}: {axis}"));
            assert!(
                at <= col && col < at + label.len(),
                "{label} at {at}, guide {col}"
            );
        }
        // A squeezed record names reads, not cells.
        assert!(
            sample_axis(100, 400).contains("-396"),
            "{}",
            sample_axis(100, 400)
        );
    }

    #[test]
    fn a_full_sample_paints_the_whole_braille_cell() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 1, 1));
        let area = buf.area;
        area_graph(&mut buf, area, &[1, 1], 1, Color::Green, false, true);
        assert_eq!(
            buf[(0, 0)].symbol(),
            "\u{28ff}",
            "full height is eight dots"
        );
    }

    #[test]
    fn a_zero_sample_still_draws_its_baseline() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 1, 1));
        let area = buf.area;
        area_graph(&mut buf, area, &[0, 0], 1, Color::Green, false, true);
        assert_eq!(buf[(0, 0)].symbol(), "\u{28c0}", "bottom row of dots");
    }

    #[test]
    fn without_a_baseline_an_empty_column_stays_empty() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 1, 1));
        let area = buf.area;
        area_graph(&mut buf, area, &[0, 0], 1, Color::Green, false, false);
        assert_eq!(buf[(0, 0)].symbol(), " ");
    }

    #[test]
    fn render_covers_the_area_and_right_aligns() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 4, 2));
        let area = buf.area;
        render_with_max(
            &mut buf,
            area,
            &[10, 10],
            10,
            Color::Green,
            ChartOpts::default(),
        );
        // Two samples fill the right-most column only; the left three stay empty.
        assert_eq!(buf[(0, 0)].symbol(), " ");
        assert_eq!(buf[(3, 1)].symbol(), "\u{28ff}");
    }

    #[test]
    fn only_one_renderer_remains_and_its_glyphs_are_the_braille_family() {
        // One renderer: the plot paints braille and nothing else, whatever the
        // caller used to ask for.
        let mut buf = Buffer::empty(Rect::new(0, 0, 8, 2));
        let area = buf.area;
        render_with_max(
            &mut buf,
            area,
            &[1, 2, 3, 4, 5, 6, 7, 8],
            8,
            Color::Green,
            ChartOpts::default(),
        );
        let mut painted = 0usize;
        for y in 0..area.height {
            for x in 0..area.width {
                for ch in buf[(x, y)].symbol().chars() {
                    if ch == ' ' {
                        continue;
                    }
                    painted += 1;
                    assert!(
                        ('\u{2801}'..='\u{28ff}').contains(&ch),
                        "{ch:?} is not a braille cell"
                    );
                }
            }
        }
        assert!(painted > 0, "the plot painted nothing");
    }

    #[test]
    fn spark_lines_match_the_requested_size() {
        let mut v: VecDeque<f64> = VecDeque::new();
        for i in 0..40 {
            v.push_back(i as f64);
        }
        let lines = spark_auto(&v, 20, 3, Color::Green, ChartOpts::default());
        assert_eq!(lines.len(), 3);
        for line in &lines {
            assert_eq!(line.width(), 20);
        }
    }

    #[test]
    fn the_ascii_style_is_single_width_and_fills_the_row() {
        let mut v: VecDeque<f64> = VecDeque::new();
        for i in 0..40 {
            v.push_back(i as f64);
        }
        let opts = ChartOpts {
            ascii: true,
            ..ChartOpts::default()
        };
        let lines = spark_auto(&v, 20, 3, Color::Green, opts);
        assert_eq!(lines.len(), 3);
        for line in &lines {
            let text: String = line.spans.iter().map(|s| s.content.clone()).collect();
            assert_eq!(text.chars().count(), 20, "one glyph per cell: {text:?}");
            assert!(text.is_ascii(), "every glyph is single width: {text:?}");
        }
    }

    #[test]
    fn the_ascii_mirror_paints_both_halves() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 2, 3));
        let plot = buf.area;
        let opts = ChartOpts {
            ascii: true,
            ..ChartOpts::default()
        };
        render_mirrored_scaled(
            &mut buf,
            plot,
            &[9, 9],
            &[9, 9],
            9,
            9,
            Color::Green,
            Color::Cyan,
            opts,
        );
        assert_eq!(buf[(1, 0)].symbol(), "%", "rx grows up to the ceiling");
        assert_eq!(buf[(1, 2)].symbol(), "%", "tx hangs from the zero row");
    }

    #[test]
    fn a_short_history_paints_one_cell_per_sample() {
        // One sample owns one cell: five samples in a ten-cell panel paint five
        // cells, not a stretched two-cell bar each.
        let mut buf = Buffer::empty(Rect::new(0, 0, 10, 3));
        let plot = buf.area;
        let opts = ChartOpts {
            baseline: false,
            ..ChartOpts::default()
        };
        render_mirrored_scaled(
            &mut buf,
            plot,
            &[0, 0, 0, 0, 9],
            &[],
            9,
            9,
            Color::Green,
            Color::Cyan,
            opts,
        );
        let inked = (0..10).filter(|x| buf[(*x, 0)].symbol() != " ").count();
        assert_eq!(inked, 1, "one sample owns one cell, whatever the width");
        assert_ne!(buf[(9, 0)].symbol(), " ", "the newest sample sits right");
    }

    #[test]
    fn a_bucket_never_widens_a_spike() {
        let mut data = [1u64; 120];
        data[60] = 500;
        let out = bucket_max(&data, 95);
        assert_eq!(out.len(), 95, "one bucket per cell");
        assert_eq!(
            out.iter().filter(|v| **v == 500).count(),
            1,
            "the spike keeps exactly one cell: {out:?}"
        );
        assert!(out.iter().filter(|v| **v == 1).count() >= 94);
    }

    #[test]
    fn resample_takes_the_max_of_each_slot() {
        // Ten one-second samples over a ten-second window: one slot per two
        // seconds, so the first slot holds samples 1 and 2 and takes the
        // larger of them. The spike of 9 lands in the second slot.
        let data = [1u64, 2, 3, 9, 1, 1, 1, 1, 1, 1];
        let out = resample_to_window(&data, 1, 10, 5);
        assert_eq!(out, vec![2, 9, 1, 1, 1]);
    }

    #[test]
    fn a_coarse_source_fills_every_slot_it_spans() {
        // A five-second sample inside a sixty-second window must not leave the
        // plot reading as a comb of dropouts.
        let data = [7u64; 4];
        let out = resample_to_window(&data, 15, 60, 8);
        assert!(out.iter().all(|&v| v == 7), "every slot covered: {out:?}");
    }

    #[test]
    fn robust_max_keeps_one_spike_from_flatlining_the_plot() {
        let mut data = [2u64; 100];
        data[7] = 200;
        let m = robust_max(&data, 0.95);
        assert!(m > 2, "the body must still have room: {m}");
        assert!(m < 200, "one spike may not own the ceiling: {m}");
    }

    /// A missing rate reaches the plot as a zero height: the ceiling and the
    /// max-per-slot resample must not move because of it.
    #[test]
    fn a_missing_read_does_not_move_the_ceiling() {
        let read = [3u64, 5, 9, 4, 7, 6];
        let mut gapped = Vec::new();
        for v in read {
            gapped.extend([v, 0]);
        }
        assert_eq!(robust_max(&gapped, 0.95), robust_max(&read, 0.95));
        let merged = resample_to_window(&gapped, 1, 12, 6);
        assert_eq!(merged.iter().max(), read.iter().max());
        assert_eq!(robust_max(&merged, 0.95), robust_max(&read, 0.95));
    }

    #[test]
    fn the_mirror_shares_one_zero_row() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 2, 3));
        let plot = buf.area;
        let opts = ChartOpts::default();
        let rx_h = render_mirrored_scaled(
            &mut buf,
            plot,
            &[9, 9],
            &[9, 9],
            9,
            9,
            Color::Green,
            Color::Cyan,
            opts,
        );
        assert_eq!(rx_h, 2, "the odd row goes to the busier half");
        assert_ne!(buf[(1, 0)].symbol(), " ", "rx grows up from the zero row");
        assert_ne!(buf[(1, 1)].symbol(), " ", "the zero row is rx's floor");
        assert_ne!(buf[(1, 2)].symbol(), " ", "tx grows down from the same row");
    }

    #[test]
    fn grid_and_axis_keep_their_bounds() {
        for width in 0..160 {
            let axis = time_axis_window(width, 240, 1);
            assert_eq!(axis.len(), width as usize);
            if width >= 3 {
                assert!(axis.ends_with("now"));
            }
        }
        let grid = UnifiedChart::new(41, 9);
        assert_eq!(grid.guide(10, 4, false), Some("┼"));
        assert_eq!(grid.guide(20, 4, true), Some("+"));
        assert_eq!(UnifiedChart::project(u64::MAX, u64::MAX, 41), 40);
        assert_eq!(UnifiedChart::new(8, 2).guide(4, 1, false), None);
        let mut b = Buffer::empty(Rect::new(0, 0, 41, 9));
        b[(10, 4)].set_symbol("X");
        grid.background(&mut b, Rect::new(0, 0, 41, 9), false);
        assert_eq!(b[(10, 4)].symbol(), "X");
    }

    #[test]
    fn an_axis_names_its_own_window() {
        let s = time_axis(20, 240);
        assert!(s.ends_with("now"), "{s}");
        assert!(s.starts_with("-240s"), "{s}");
        assert!(s.contains("-120s"), "the midpoint is named: {s}");
        assert_eq!(s.chars().count(), 20, "the strip fills exactly the width");
    }

    #[test]
    fn a_braille_sparkline_paints_its_right_edge() {
        let mut v: VecDeque<f64> = VecDeque::new();
        for i in 0..50 {
            v.push_back(i as f64);
        }
        let lines = spark_auto(&v, 20, 3, Color::Reset, ChartOpts::default());
        assert_eq!(lines.len(), 3);
        let text: String = lines
            .iter()
            .map(|l| {
                l.spans
                    .iter()
                    .map(|s| s.content.clone())
                    .collect::<String>()
            })
            .collect();
        assert_eq!(text.chars().count(), 60, "20 cells x 3 rows");
        let ink = |c: char| c != ' ' && c != '\u{2800}';
        let painted = text.chars().filter(|c| ink(*c)).count();
        assert!(painted > 20, "expected filled cells, got {painted}");
        let last_col_painted =
            (0..3).any(|row| text.chars().nth(row * 20 + 19).map(ink).unwrap_or(false));
        assert!(last_col_painted, "right edge must show the newest value");
    }

    #[test]
    fn a_scaled_series_keeps_its_middle_height() {
        // -96 of a -140..-44 domain sits at 46%: seven of sixteen sub-rows, so
        // two of the four rows carry ink. A cast to u64 (min 0, max 1) collapses
        // every sample onto the baseline row, whose dot still paints.
        let mut v: VecDeque<f64> = VecDeque::new();
        for _ in 0..40 {
            v.push_back(-96.0);
        }
        let lines =
            spark_lines_scaled(&v, 20, 4, Color::Reset, -140.0, -44.0, ChartOpts::default());
        let painted_rows = lines
            .iter()
            .filter(|l| {
                l.spans
                    .iter()
                    .any(|s| s.content.chars().any(|c| c != ' ' && c != '\u{2800}'))
            })
            .count();
        assert_eq!(painted_rows, 2, "46% of the domain fills two of four rows");
    }

    #[test]
    fn a_single_scaled_sample_is_visible_at_the_edge() {
        let mut v: VecDeque<f64> = VecDeque::new();
        v.push_back(-96.0);
        let lines =
            spark_lines_scaled(&v, 20, 2, Color::Reset, -140.0, -44.0, ChartOpts::default());
        let last: String = lines
            .last()
            .unwrap()
            .spans
            .iter()
            .map(|s| s.content.clone())
            .collect();
        assert_eq!(last.chars().count(), 20, "full width is rendered");
        assert_ne!(
            last.chars().last(),
            Some('\u{2800}'),
            "the newest sample must paint the right edge"
        );
    }

    #[test]
    fn a_quality_window_keeps_the_worst_sample() {
        // Ten one-second samples over a twelve-second window: the dip of 1
        // must own its bucket, and every bucket a sample covers is filled.
        let mut data = [9u64; 10];
        data[3] = 1;
        let out = resample_min_to_window(&data, 1, 12, 4);
        assert_eq!(out[1], Some(1), "the dip owns its slot: {out:?}");
        assert!(out.iter().all(Option::is_some), "no gaps: {out:?}");
        assert_eq!(
            resample_min_to_window(&[5u64], 1, 10, 5).len(),
            5,
            "one sample still fills the requested width"
        );
    }
}
