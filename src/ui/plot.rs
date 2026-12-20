//! Time-series plots for Network: a connected thin line (portable), the same
//! line with half-diagonal corners (enhanced), spaced bars, a filled area from
//! zero, and an optional RGBA polyline for a local Kitty.
//!
//! Every renderer reads the same time projection as [`UnifiedChart`], draws
//! only measured samples, and breaks the line wherever a segment breaks: a
//! gap, a missing reply or a new run is never bridged. A value above the
//! scale draws `^` at its column, never a clipped line on the top row.
use super::chart::UnifiedChart;
use ratatui::{buffer::Buffer, layout::Rect, style::Color};

/// One measured point: Unix milliseconds and value.
pub type Pt = (u64, f64);

/// What a cell shows, so the caller can colour it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Line,
    Grid,
    Cursor,
    /// The highest sample of a column above the drawn median.
    Peak,
    /// A sample above the scale.
    Over,
    /// A measured zero in a bar or area plot.
    Zero,
    /// The body of an area below its top edge.
    Body,
    Top,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    pub ch: char,
    pub role: Role,
    pub bold: bool,
}

pub struct Canvas {
    pub w: usize,
    pub h: usize,
    cells: Vec<Option<Cell>>,
    /// The guide rows and the value each one names.
    pub rows: Vec<(usize, f64)>,
}

impl Canvas {
    fn new(w: usize, h: usize) -> Self {
        Canvas {
            w,
            h,
            cells: vec![None; w * h],
            rows: Vec::new(),
        }
    }

    fn set(&mut self, x: usize, y: usize, ch: char, role: Role, bold: bool) {
        if x < self.w && y < self.h {
            self.cells[y * self.w + x] = Some(Cell { ch, role, bold });
        }
    }

    pub fn get(&self, x: usize, y: usize) -> Option<Cell> {
        if x < self.w && y < self.h {
            self.cells[y * self.w + x]
        } else {
            None
        }
    }

    /// Empty or only a guide: a mark placed here hides no data.
    fn free(&self, x: usize, y: usize) -> bool {
        matches!(
            self.get(x, y),
            None | Some(Cell {
                role: Role::Grid,
                ..
            })
        )
    }

    /// Paint the cells into `area`; `color` picks each role's colour. Cells
    /// with nothing to show keep what is under them (a transparent plot).
    pub fn paint(&self, buf: &mut Buffer, area: Rect, color: impl Fn(Role) -> Color) {
        for y in 0..self.h.min(area.height.into()) {
            for x in 0..self.w.min(area.width.into()) {
                if let Some(c) = self.get(x, y) {
                    if let Some(cell) = buf.cell_mut((area.x + x as u16, area.y + y as u16)) {
                        cell.set_char(c.ch).set_fg(color(c.role));
                        if c.bold {
                            cell.modifier |= ratatui::style::Modifier::BOLD;
                        }
                    }
                }
            }
        }
    }
}

/// Which line glyphs a terminal gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Glyphs {
    /// Box Drawing only (U+2500 block): every terminal font has it.
    #[default]
    Portable,
    /// Portable plus the Legacy Computing half diagonals (U+1FBA0..U+1FBA3),
    /// which turn a one-row step into a connected slant. A font without them
    /// shows boxes, so this is an explicit choice.
    Enhanced,
    Ascii,
}

/// The plot geometry and scale.
#[derive(Debug, Clone, Default)]
pub struct Plot {
    pub w: usize,
    pub h: usize,
    pub lo: f64,
    pub hi: f64,
    pub t0: u64,
    pub t1: u64,
    pub cursor: Option<u64>,
    /// Values the horizontal guides name; empty draws no guides.
    pub ticks: Vec<f64>,
    /// Instants the vertical guides stand on (G2), the columns
    /// [`clock_axis`] labels; empty draws none.
    pub times: Vec<u64>,
    pub glyphs: Glyphs,
}

impl Plot {
    fn ascii(&self) -> bool {
        self.glyphs == Glyphs::Ascii
    }

    pub fn column(&self, t: u64) -> usize {
        UnifiedChart::project(
            t.saturating_sub(self.t0),
            self.t1.saturating_sub(self.t0).max(1),
            self.w,
        )
    }

    /// The row of `v`. A scale with no height puts every value on the floor.
    pub fn row(&self, v: f64) -> usize {
        if self.hi > self.lo {
            UnifiedChart::ordinate(v, [self.lo, self.hi], self.h)
        } else {
            self.h.saturating_sub(1)
        }
    }
}

/// The G2 grid: dashed rows at the value ticks, dashed columns at the
/// time guides, a cross where they meet. Data drawn first keeps its cell.
fn guides(cv: &mut Canvas, p: &Plot, rows: &[(usize, f64)]) {
    if cv.w < 16 || cv.h < 3 {
        return;
    }
    let (row, col, cross) = if p.ascii() {
        ('.', ':', '+')
    } else {
        ('┄', '┆', '┼')
    };
    let cols: Vec<usize> = p
        .times
        .iter()
        .filter(|&&t| t > p.t0 && t < p.t1)
        .map(|&t| p.column(t))
        .collect();
    for &x in &cols {
        for y in 0..cv.h {
            if cv.get(x, y).is_none() {
                cv.set(x, y, col, Role::Grid, false);
            }
        }
    }
    for &(y, _) in rows {
        for x in 0..cv.w {
            match cv.get(x, y) {
                None => cv.set(x, y, row, Role::Grid, false),
                Some(c) if c.role == Role::Grid && c.ch == col => {
                    cv.set(x, y, cross, Role::Grid, false)
                }
                _ => {}
            }
        }
    }
}

/// Evenly spaced instants strictly inside `t0..t1` for the vertical
/// guides: one per `spacing` columns of a `w`-column plot, at least one
/// when the plot is wide enough to label it.
pub fn time_guides(t0: u64, t1: u64, w: usize, spacing: usize) -> Vec<u64> {
    let n = (w / spacing.max(1)).saturating_sub(1).min(8);
    if t1 <= t0 || w < 2 * CLOCK_W + 2 {
        return Vec::new();
    }
    (1..=n)
        .map(|k| t0 + (t1 - t0) * k as u64 / (n as u64 + 1))
        .collect()
}

const CLOCK_W: usize = 8;

/// The clock row under a plot: the window's start at the left edge, its end
/// at the right edge, and each guide's clock centred under its column. A
/// label that would touch its neighbour is left out, never overprinted.
pub fn clock_axis(p: &Plot, clock: impl Fn(u64) -> String) -> String {
    let mut out = vec![' '; p.w];
    let mut put = |x: usize, s: &str, taken: &mut Vec<(usize, usize)>| {
        let end = x + s.chars().count();
        if end > p.w || taken.iter().any(|&(a, b)| x < b + 1 && a < end + 1) {
            return;
        }
        for (i, c) in s.chars().enumerate() {
            out[x + i] = c;
        }
        taken.push((x, end));
    };
    let mut taken = Vec::new();
    let first = clock(p.t0);
    let last = clock(p.t1);
    put(0, &first, &mut taken);
    put(p.w.saturating_sub(last.chars().count()), &last, &mut taken);
    for &t in &p.times {
        let s = clock(t);
        let x = p.column(t).saturating_sub(s.chars().count() / 2);
        put(x, &s, &mut taken);
    }
    out.into_iter().collect()
}

/// Bits 1 left, 2 right, 4 up, 8 down, 16 a sample sits here: the walk
/// between two placed samples. A point left of the previous one starts a
/// fresh run instead of drawing backwards: only a wall-clock rate series can
/// regress.
fn mask_walk(mask: &mut [u8], w: usize, pts: &[(usize, usize)]) {
    let mut last: Option<(usize, usize)> = None;
    for &(x, y) in pts {
        let (mut a, mut z) = last.filter(|&(a, _)| a <= x).unwrap_or((x, y));
        let (start, prev) = (a, z);
        mask[z * w + a] |= 16;
        loop {
            if a < x {
                mask[z * w + a] |= 2;
                a += 1;
                mask[z * w + a] |= 1;
            }
            let k = if a == x {
                y
            } else {
                (prev as f64 + (y as f64 - prev as f64) * (a - start) as f64 / (x - start) as f64)
                    .round() as usize
            };
            while z != k {
                if z < k {
                    mask[z * w + a] |= 8;
                    z += 1;
                    mask[z * w + a] |= 4
                } else {
                    mask[z * w + a] |= 4;
                    z -= 1;
                    mask[z * w + a] |= 8
                }
            }
            if a >= x {
                break;
            }
        }
        last = Some((x, y));
    }
}

/// Thin mask glyphs. A cell with one arm is a half line ending at the cell
/// centre, where its sample sits, so a segment never ends in a dangling
/// full-height stroke.
const THIN: [char; 16] = [
    '•', '╴', '╶', '─', '╵', '╯', '╰', '┴', '╷', '╮', '╭', '┬', '│', '┤', '├', '┼',
];

fn ascii_shape(shape: usize) -> char {
    match shape {
        0 => '*',
        1..=3 => '-',
        4 | 8 | 12 => '|',
        _ => '+',
    }
}

/// One value per column: the upper median sample of the column (a measured
/// value, never an average), plus the column maximum as a peak dot when higher.
/// Column and value pairs.
type Cols = Vec<(usize, f64)>;

fn per_column(p: &Plot, seg: &[Pt]) -> (Cols, Cols) {
    let (mut out, mut peaks): (Cols, Cols) = (Vec::new(), Vec::new());
    let mut vals: Vec<f64> = Vec::new();
    let mut i = 0;
    while i < seg.len() {
        let x = p.column(seg[i].0);
        vals.clear();
        while i < seg.len() && p.column(seg[i].0) == x {
            vals.push(seg[i].1);
            i += 1;
        }
        vals.sort_by(f64::total_cmp);
        let med = vals[vals.len() / 2];
        out.push((x, med));
        if vals[vals.len() - 1] > med {
            peaks.push((x, vals[vals.len() - 1]));
        }
    }
    (out, peaks)
}

fn line_rows(p: &Plot) -> Vec<(usize, f64)> {
    p.ticks.iter().map(|&v| (p.row(v), v)).collect()
}

fn bar_rows(p: &Plot) -> Vec<(usize, f64)> {
    p.ticks
        .iter()
        .map(|&v| {
            let f = if p.hi > p.lo {
                ((p.hi - v) / (p.hi - p.lo)).clamp(0., 1.)
            } else {
                1.0
            };
            ((f * p.h as f64).round() as usize, v)
        })
        .filter(|&(r, _)| r < p.h)
        .collect()
}

fn overlays(cv: &mut Canvas, p: &Plot, segs: &[Vec<Pt>], peaks: &[(usize, f64)]) {
    for &(x, v) in peaks {
        let y = p.row(v.min(p.hi));
        if cv.free(x, y) {
            cv.set(x, y, if p.ascii() { '\'' } else { '·' }, Role::Peak, false);
        }
    }
    for seg in segs {
        for &(t, v) in seg {
            if v > p.hi {
                cv.set(p.column(t), 0, '^', Role::Over, true);
            }
        }
    }
    if let Some(c) = p.cursor.map(|t| p.column(t)) {
        for y in 0..p.h {
            match cv.get(c, y) {
                Some(cell) if cell.role != Role::Grid => cv.set(c, y, cell.ch, cell.role, true),
                _ => cv.set(c, y, if p.ascii() { ':' } else { '│' }, Role::Cursor, false),
            }
        }
    }
}

fn line_mask(p: &Plot, segs: &[Vec<Pt>]) -> (Vec<u8>, Vec<(usize, f64)>) {
    let mut mask = vec![0u8; p.w * p.h];
    let mut peaks = Vec::new();
    for seg in segs {
        let (cols, pk) = per_column(p, seg);
        peaks.extend(pk);
        let pts: Vec<(usize, usize)> = cols.iter().map(|&(x, v)| (x, p.row(v.min(p.hi)))).collect();
        mask_walk(&mut mask, p.w, &pts);
    }
    (mask, peaks)
}

/// Legacy Computing half diagonals for the four corners: each runs from the
/// middle of one cell edge to the middle of another, the anchors box drawing
/// uses, so the slant joins the horizontal runs on either side.
fn diagonal(shape: usize) -> Option<char> {
    match shape {
        5 => Some('\u{1FBA0}'),
        6 => Some('\u{1FBA1}'),
        9 => Some('\u{1FBA2}'),
        10 => Some('\u{1FBA3}'),
        _ => None,
    }
}

/// A connected line: thin box drawing, or with half-diagonal corners when
/// the glyphs are `Enhanced`. The geometry is the same either way.
pub fn line(p: &Plot, segs: &[Vec<Pt>]) -> Canvas {
    let mut cv = Canvas::new(p.w, p.h);
    if p.w == 0 || p.h == 0 {
        return cv;
    }
    let (mask, peaks) = line_mask(p, segs);
    for y in 0..p.h {
        for x in 0..p.w {
            let m = mask[y * p.w + x];
            if m == 0 {
                continue;
            }
            let shape = (m & 15) as usize;
            let ch = match p.glyphs {
                Glyphs::Ascii => ascii_shape(shape),
                Glyphs::Enhanced => diagonal(shape).unwrap_or(THIN[shape]),
                Glyphs::Portable => THIN[shape],
            };
            cv.set(x, y, ch, Role::Line, false);
        }
    }
    let rows = line_rows(p);
    if !segs.is_empty() {
        guides(&mut cv, p, &rows);
    }
    cv.rows = rows;
    overlays(&mut cv, p, segs, &peaks);
    cv
}

const EIGHTHS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

/// One column from zero to `v` in eighths. A measured zero is a dot on the
/// floor, a positive value at least one eighth, so neither disappears.
fn column(cv: &mut Canvas, p: &Plot, x: usize, v: f64, body: bool) {
    let h = p.h;
    if v <= p.lo {
        if v == p.lo && cv.free(x, h - 1) {
            cv.set(
                x,
                h - 1,
                if p.ascii() { '.' } else { '·' },
                Role::Zero,
                false,
            );
        }
        return;
    }
    let f = if p.hi > p.lo {
        ((v.min(p.hi) - p.lo) / (p.hi - p.lo)).clamp(0., 1.)
    } else {
        0.0
    };
    let e = ((f * (h * 8) as f64).round() as usize).max(1);
    let (full, part) = (e / 8, e % 8);
    for k in 0..full {
        let top = part == 0 && k + 1 == full;
        let role = if body && !top { Role::Body } else { Role::Top };
        cv.set(x, h - 1 - k, if p.ascii() { '#' } else { '█' }, role, false);
    }
    if part > 0 && full < h {
        let ch = if p.ascii() {
            if part >= 4 {
                '#'
            } else {
                '_'
            }
        } else {
            EIGHTHS[part - 1]
        };
        cv.set(x, h - 1 - full, ch, Role::Top, false);
    }
    if v > p.hi {
        cv.set(x, 0, '^', Role::Over, true);
    }
}

/// Spaced bars (Solution C): one bar in every second column, newest at the
/// right edge. A bar is a fixed slice of the window (`span / bars`) and
/// shows the mean of the samples in it; an empty slice draws nothing.
pub fn bars(p: &Plot, segs: &[Vec<Pt>]) -> Canvas {
    let (w, h) = (p.w, p.h);
    let mut cv = Canvas::new(w, h);
    if w == 0 || h == 0 {
        return cv;
    }
    let nb = w.div_ceil(2);
    let span = p.t1.saturating_sub(p.t0).max(1) as f64;
    let slot = |t: u64| -> usize {
        ((t.saturating_sub(p.t0) as f64 / span * nb as f64).floor() as usize).min(nb - 1)
    };
    let mut sums = vec![(0.0f64, 0u32); nb];
    for &(t, v) in segs.iter().flatten() {
        let k = slot(t);
        sums[k].0 += v;
        sums[k].1 += 1;
    }
    let cur = p.cursor.map(slot);
    for (k, &(sum, n)) in sums.iter().enumerate() {
        if n == 0 {
            continue;
        }
        let x = w - 1 - 2 * (nb - 1 - k);
        column(&mut cv, p, x, sum / f64::from(n), false);
        if cur == Some(k) {
            for y in 0..h {
                if let Some(c) = cv.get(x, y) {
                    cv.set(x, y, c.ch, c.role, true);
                }
            }
        }
    }
    let rows = bar_rows(p);
    if !segs.is_empty() {
        guides(&mut cv, p, &rows);
    }
    cv.rows = rows;
    if let Some(k) = cur {
        let x = w - 1 - 2 * (nb - 1 - k);
        if x > 0 && cv.free(x - 1, h - 1) {
            cv.set(
                x - 1,
                h - 1,
                if p.ascii() { '>' } else { '▸' },
                Role::Cursor,
                false,
            );
        }
    }
    cv
}

/// The text layer under an RGBA line: guides and cursor stay terminal text,
/// so moving the cursor never re-sends pixels.
pub fn under_image(p: &Plot, data: bool) -> Canvas {
    let mut cv = Canvas::new(p.w, p.h);
    let rows = line_rows(p);
    if data {
        guides(&mut cv, p, &rows);
    }
    cv.rows = rows;
    if let Some(c) = p.cursor.map(|t| p.column(t)) {
        for y in 0..p.h {
            cv.set(c, y, if p.ascii() { ':' } else { '│' }, Role::Cursor, false);
        }
    }
    cv
}

/// Transparent RGBA pixels, `w` by `h`, rows top first.
pub struct Pixmap {
    pub w: usize,
    pub h: usize,
    pub buf: Vec<u8>,
}

impl Pixmap {
    fn put(&mut self, x: i64, y: i64, rgb: [u8; 3], a: f64) {
        if x < 0 || y < 0 || x as usize >= self.w || y as usize >= self.h || a <= 0.0 {
            return;
        }
        let a8 = (a.min(1.0) * 255.0 + 0.5).floor() as u8;
        let i = (y as usize * self.w + x as usize) * 4;
        if self.buf[i + 3] < a8 {
            self.buf[i..i + 3].copy_from_slice(&rgb);
            self.buf[i + 3] = a8;
        }
    }
}

/// Anti-aliased coverage of the segment `a`-`b` with round ends.
fn stroke(pm: &mut Pixmap, a: (f64, f64), b: (f64, f64), width: f64, rgb: [u8; 3]) {
    let hw = width / 2.0;
    let pad = hw + 1.0;
    let x0 = (a.0.min(b.0) - pad).floor().max(0.0) as i64;
    let x1 = (a.0.max(b.0) + pad).ceil().min(pm.w as f64) as i64;
    let y0 = (a.1.min(b.1) - pad).floor().max(0.0) as i64;
    let y1 = (a.1.max(b.1) + pad).ceil().min(pm.h as f64) as i64;
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    for y in y0..y1 {
        for x in x0..x1 {
            let (cx, cy) = (x as f64 + 0.5, y as f64 + 0.5);
            let t = if len2 > 0.0 {
                (((cx - a.0) * dx + (cy - a.1) * dy) / len2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let d = ((cx - a.0 - t * dx).powi(2) + (cy - a.1 - t * dy).powi(2)).sqrt();
            pm.put(x, y, rgb, hw + 0.5 - d);
        }
    }
}

fn triangle(pm: &mut Pixmap, p: [(f64, f64); 3], rgb: [u8; 3]) {
    let fold =
        |f: fn(f64, f64) -> f64, k: fn(&(f64, f64)) -> f64, s: f64| p.iter().map(k).fold(s, f);
    let x0 = fold(f64::min, |q| q.0, f64::INFINITY).floor().max(0.0) as i64;
    let x1 = fold(f64::max, |q| q.0, f64::NEG_INFINITY)
        .ceil()
        .min(pm.w as f64) as i64
        + 1;
    let y0 = fold(f64::min, |q| q.1, f64::INFINITY).floor().max(0.0) as i64;
    let y1 = fold(f64::max, |q| q.1, f64::NEG_INFINITY)
        .ceil()
        .min(pm.h as f64) as i64
        + 1;
    let area = (p[1].0 - p[0].0) * (p[2].1 - p[0].1) - (p[2].0 - p[0].0) * (p[1].1 - p[0].1);
    if area.abs() < 1e-9 {
        return;
    }
    let sgn = area.signum();
    for y in y0..y1 {
        for x in x0..x1 {
            let (cx, cy) = (x as f64 + 0.5, y as f64 + 0.5);
            let mut inside = f64::INFINITY;
            for k in 0..3 {
                let (a, b) = (p[k], p[(k + 1) % 3]);
                let (ex, ey) = (b.0 - a.0, b.1 - a.1);
                let l = (ex * ex + ey * ey).sqrt();
                if l > 0.0 {
                    inside = inside.min(sgn * (ex * (cy - a.1) - ey * (cx - a.0)) / l);
                }
            }
            pm.put(x, y, rgb, inside + 0.5);
        }
    }
}

/// An RGBA polyline over a `pw` by `ph` pixel image of the plot. A sample sits
/// at the centre of its column and of the row the text renderers pick, so the
/// image lines up with the guides and labels drawn as text under it.
pub fn pixels(
    p: &Plot,
    segs: &[Vec<Pt>],
    pw: usize,
    ph: usize,
    width: f64,
    rgb: [u8; 3],
) -> Pixmap {
    let mut pm = Pixmap {
        w: pw,
        h: ph,
        buf: vec![0; 4 * pw * ph],
    };
    if p.w == 0 || p.h == 0 {
        return pm;
    }
    let (cw, ch) = (pw as f64 / p.w as f64, ph as f64 / p.h as f64);
    let span = p.t1.saturating_sub(p.t0).max(1) as f64;
    let at = |t: u64, v: f64| {
        let xf =
            t.saturating_sub(p.t0).min(p.t1.saturating_sub(p.t0)) as f64 / span * (p.w - 1) as f64;
        let f = if p.hi > p.lo {
            ((p.hi - v) / (p.hi - p.lo)).clamp(0.0, 1.0)
        } else {
            1.0
        };
        ((xf + 0.5) * cw, (f * (p.h - 1) as f64 + 0.5) * ch)
    };
    for seg in segs {
        let pts: Vec<(f64, f64)> = seg.iter().map(|&(t, v)| at(t, v)).collect();
        if pts.len() == 1 {
            stroke(&mut pm, pts[0], pts[0], (width * 2.0).max(3.0), rgb);
        }
        for w2 in pts.windows(2) {
            stroke(&mut pm, w2[0], w2[1], width, rgb);
        }
        for &(t, v) in seg {
            if v > p.hi {
                let (x, _) = at(t, v);
                let hgt = (ch * 0.55).max(4.0);
                triangle(
                    &mut pm,
                    [(x - hgt * 0.5, hgt), (x + hgt * 0.5, hgt), (x, 0.0)],
                    [255, 189, 114],
                );
            }
        }
    }
    pm
}

// ----------------------------------------------------------------- scales --

/// Steps a zero-based scale may top out at, per decade.
const STEPS: [f64; 10] = [1.0, 1.2, 1.5, 2.0, 2.5, 3.0, 4.0, 5.0, 6.0, 8.0];

/// The smallest step at or above `peak` plus 10 percent: 120 tops out at 150,
/// not 200. Zero for a peak that is not positive.
pub fn ceiling(peak: f64) -> f64 {
    if !peak.is_finite() || peak <= 0.0 {
        return 0.0;
    }
    let target = peak * 1.1;
    let mut mag = 10f64.powf(target.log10().floor());
    loop {
        for m in STEPS {
            let v = m * mag;
            if v >= target * (1.0 - 1e-12) {
                return (v * 1e9).round() / 1e9;
            }
        }
        mag *= 10.0;
    }
}

fn clean(v: f64) -> bool {
    if v <= 0.0 {
        return false;
    }
    let mag = 10f64.powf(v.log10().floor());
    let m = (v / mag * 1000.0).round() / 1000.0;
    [1.0, 1.5, 2.0, 2.5, 3.0, 4.0, 5.0, 6.0, 8.0, 10.0]
        .iter()
        .any(|&c| (m - c).abs() < 1e-9)
}

/// Interior ticks of a zero-based scale: four intervals when each is a clean
/// number, else three, five or two. A label like 37.5 never appears.
pub fn ticks(top: f64, rows: usize) -> Vec<f64> {
    if rows < 3 || top <= 0.0 {
        return Vec::new();
    }
    let prefs: &[usize] = if rows >= 8 { &[4, 3, 5, 2] } else { &[2, 3] };
    for &n in prefs {
        if clean(top / n as f64) {
            return (1..n).rev().map(|k| top * k as f64 / n as f64).collect();
        }
    }
    vec![top / 2.0]
}

/// Bounds and step for a signed metric (SINR, RSRP, RSRQ): clean multiples
/// of the step around the data. A constant series gets a band of 20 percent
/// of its magnitude (at least 1) so it still has a height.
pub fn signed(min: f64, max: f64) -> (f64, f64, f64) {
    let span = if max - min < 1e-6 {
        max.abs().max(1.0) * 0.2
    } else {
        (max - min) * 1.15
    };
    let raw = span / 5.0;
    let mag = 10f64.powf(raw.log10().floor());
    let step = [1.0, 2.0, 2.5, 5.0, 10.0]
        .iter()
        .map(|m| m * mag)
        .find(|&s| s >= raw)
        .unwrap_or(10.0 * mag);
    let (mut lo, mut hi) = ((min / step).floor() * step, (max / step).ceil() * step);
    if hi - lo < step * 0.5 {
        lo -= step;
        hi += step;
    }
    (lo, hi, step)
}

/// Replies needed before the robust RTT range replaces the maximum.
pub const ROBUST_MIN: usize = 20;

/// The robust RTT peak: `max(P95 x 1.25, P50 x 2)`, never above the
/// maximum, from 20 replies; the maximum below that. A sample above it is
/// drawn as `^` and stays readable in the selected-sample line and in the
/// full range.
pub fn robust_peak(values: &[f64]) -> f64 {
    let mut s: Vec<f64> = values.iter().copied().filter(|v| v.is_finite()).collect();
    s.sort_by(f64::total_cmp);
    let n = s.len();
    let Some(&max) = s.last() else { return 0.0 };
    if n < ROBUST_MIN {
        return max;
    }
    let rank = |q: f64| s[((q * n as f64).ceil() as usize).clamp(1, n) - 1];
    let cap = (rank(0.95) * 1.25).max(rank(0.5) * 2.0);
    // The largest reply under the cap: a spike above it is drawn as `^`,
    // and the top is a value the line really reaches.
    s.iter().rev().copied().find(|&v| v <= cap).unwrap_or(max)
}

/// The vertical range of an RTT line chart, `(lo, hi, step)`: the top is
/// the robust peak (the largest reply with `full`), the floor sits under the
/// smallest reply, both on a clean step with padding. The span never falls
/// under 30 percent of the top (at least 1 ms), so a quiet link is not
/// magnified into noise, and a floor near zero becomes zero. A reply above
/// `hi` is drawn as `^`; statistics keep the real values.
pub fn rtt_range(values: &[f64], full: bool) -> (f64, f64, f64) {
    let v: Vec<f64> = values
        .iter()
        .copied()
        .filter(|x| x.is_finite() && *x >= 0.0)
        .collect();
    let Some(min) = v.iter().copied().reduce(f64::min) else {
        return (0.0, 1.0, 0.5);
    };
    let max = v.iter().copied().fold(0.0, f64::max);
    let top = if full { max } else { robust_peak(&v) }.max(min);
    let span = (top - min).max(top * 0.3).max(1.0);
    let pad = span * 0.1;
    let raw = span / 4.0;
    let mag = 10f64.powf(raw.log10().floor());
    let step = [1.0, 2.0, 2.5, 5.0, 10.0]
        .iter()
        .map(|m| m * mag)
        .find(|&s| s >= raw)
        .unwrap_or(10.0 * mag);
    let mid = (min + top) / 2.0;
    let mut lo = ((mid - span / 2.0 - pad) / step).floor() * step;
    let hi = ((mid + span / 2.0 + pad) / step).ceil() * step;
    if lo < 0.0 || lo < hi * 0.25 {
        lo = 0.0;
    }
    let clean = |x: f64| (x * 1e9).round() / 1e9;
    (clean(lo), clean(hi.max(lo + step)), clean(step))
}

/// The guide values strictly inside an [`rtt_range`], one per step, thinned
/// to at most `rows / 2` so two labels never sit on adjacent rows.
pub fn range_ticks(lo: f64, hi: f64, step: f64, rows: usize) -> Vec<f64> {
    if rows < 3 || step <= 0.0 || hi <= lo {
        return Vec::new();
    }
    let mut every = 1usize;
    let n = ((hi - lo) / step).round() as usize;
    while n / every > (rows / 2).max(1) {
        every += 1;
    }
    (1..n)
        .filter(|k| k % every == 0)
        .rev()
        .map(|k| ((lo + step * k as f64) * 1e9).round() / 1e9)
        .collect()
}

/// A zero-based scale that grows at once and shrinks only after the peak
/// stayed under 55 percent of it for 10 s, so a live chart does not rescale
/// on every sample.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Hysteresis {
    top: f64,
    since: Option<u64>,
}

impl Hysteresis {
    pub const HOLD_MS: u64 = 10_000;

    /// The top for `peak` observed at `now_ms`.
    pub fn top(&mut self, peak: f64, now_ms: u64) -> f64 {
        self.hold(ceiling(peak), peak, now_ms)
    }

    /// The held top when the wanted top is `want` and the data reaches
    /// `peak`: a higher `want` takes over at once, a lower one only after the
    /// peak stayed under 55 percent of the held top for the hold.
    pub fn hold(&mut self, want: f64, peak: f64, now_ms: u64) -> f64 {
        if want > self.top {
            *self = Hysteresis {
                top: want,
                since: None,
            };
        } else if peak < 0.55 * self.top {
            let since = *self.since.get_or_insert(now_ms);
            if now_ms.saturating_sub(since) >= Self::HOLD_MS {
                *self = Hysteresis {
                    top: want,
                    since: None,
                };
            }
        } else {
            self.since = None;
        }
        self.top
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rtt_range_follows_the_data() {
        // A spread of 129.5 to 187.2 ms around a 142.7 P50.
        let mut v: Vec<f64> = (0..60).map(|i| 129.5 + f64::from(i % 20) * 1.2).collect();
        v.push(187.16);
        let (lo, hi, step) = rtt_range(&v, true);
        assert_eq!((lo, hi, step), (120.0, 200.0, 20.0), "{lo} {hi} {step}");
        // The same spread with one 566 ms spike keeps 120 to 200 on the
        // robust range; the spike is drawn above it.
        let mut spiked = v.clone();
        spiked.push(566.0);
        assert_eq!(rtt_range(&spiked, false), (120.0, 200.0, 20.0));
        assert_eq!(range_ticks(lo, hi, step, 12), vec![180.0, 160.0, 140.0]);
        // A constant series keeps a span of 30 percent, not a flat line at
        // the edge, and an all-zero series stays on a zero floor.
        let (lo, hi, _) = rtt_range(&[20.0; 30], false);
        assert!(lo < 20.0 && hi > 20.0 && hi - lo >= 6.0, "{lo} {hi}");
        assert_eq!(rtt_range(&[0.0; 10], false).0, 0.0);
        // Sub-millisecond replies keep a 1 ms span from zero.
        let (lo, hi, _) = rtt_range(&[0.2, 0.3, 0.25], false);
        assert_eq!(lo, 0.0);
        assert!(hi >= 1.0, "{hi}");
        // A spike stays above the robust top, below the full one.
        let mut s: Vec<f64> = vec![20.0; 40];
        s.push(400.0);
        assert!(rtt_range(&s, false).1 < 400.0);
        assert!(rtt_range(&s, true).1 >= 400.0);
        // Empty and non-finite input.
        assert_eq!(rtt_range(&[], false), (0.0, 1.0, 0.5));
        assert_eq!(rtt_range(&[f64::NAN], false), (0.0, 1.0, 0.5));
        // A floor close to zero becomes zero.
        assert_eq!(rtt_range(&[5.0, 30.0, 40.0], true).0, 0.0);
    }

    #[test]
    fn vertical_guides_sit_under_clock_labels() {
        let t0 = 1_800_000_000_000u64;
        let mut p = plot(80, 6, 100., Glyphs::Portable);
        p.t0 = t0;
        p.t1 = t0 + 80_000;
        p.ticks = vec![50.];
        p.times = time_guides(p.t0, p.t1, p.w, 20);
        assert_eq!(p.times.len(), 3);
        let one = vec![vec![(t0 + 1000, 10.)]];
        let cv = line(&p, &one);
        let clock = |t: u64| format!("{:02}:{:02}", (t - t0) / 60_000, (t - t0) / 1000 % 60);
        let axis = clock_axis(&p, clock);
        assert_eq!(axis.chars().count(), p.w);
        assert!(
            axis.starts_with("00:00") && axis.ends_with("01:20"),
            "{axis}"
        );
        let guide_row = p.row(50.);
        for &t in &p.times {
            let x = p.column(t);
            let label = clock(t);
            let start = x - label.len() / 2;
            assert_eq!(&axis[start..start + label.len()], label, "{axis}");
            assert_eq!(cv.get(x, 0).unwrap().ch, '┆');
            assert_eq!(cv.get(x, guide_row).unwrap().ch, '┼');
        }
        assert_eq!(cv.get(1, guide_row).unwrap().ch, '┄');
        p.glyphs = Glyphs::Ascii;
        let cv = line(&p, &one);
        assert_eq!(cv.get(p.column(p.times[0]), guide_row).unwrap().ch, '+');
        // Too narrow to label: no guides at all.
        assert!(time_guides(p.t0, p.t1, 12, 20).is_empty());
    }

    fn plot(w: usize, h: usize, hi: f64, glyphs: Glyphs) -> Plot {
        Plot {
            w,
            h,
            lo: 0.0,
            hi,
            t0: 0,
            t1: 59_000,
            cursor: None,
            ticks: ticks(hi, h),
            times: Vec::new(),
            glyphs,
        }
    }

    fn ink(cv: &Canvas, x: usize) -> bool {
        (0..cv.h).any(|y| cv.get(x, y).is_some_and(|c| c.role != Role::Grid))
    }

    #[test]
    fn ascii_plots_use_ascii_only() {
        // Steps, slopes, a gap, a value above the scale and the cursor.
        let segs = vec![
            vec![(0, 5.0), (1000, 35.0), (2000, 10.0), (3000, 80.0)],
            (20..40).map(|i| (i * 1000, (i % 7) as f64 * 5.0)).collect(),
        ];
        let mut p = plot(60, 10, 40.0, Glyphs::Ascii);
        p.cursor = Some(25_000);
        for cv in [line(&p, &segs), bars(&p, &segs)] {
            for y in 0..cv.h {
                for x in 0..cv.w {
                    if let Some(c) = cv.get(x, y) {
                        assert!(c.ch.is_ascii(), "{:?} at {x},{y}", c.ch);
                    }
                }
            }
        }
    }

    #[test]
    fn gaps_stay_open_and_every_sample_has_ink() {
        let segs = vec![
            (0..10)
                .map(|i| (i * 1000, 20.0 + i as f64))
                .collect::<Vec<_>>(),
            (30..40).map(|i| (i * 1000, 25.0)).collect(),
        ];
        for g in [Glyphs::Portable, Glyphs::Enhanced, Glyphs::Ascii] {
            let p = plot(60, 10, 40.0, g);
            let cv = line(&p, &segs);
            for &(t, _) in segs.iter().flatten() {
                assert!(ink(&cv, p.column(t)), "{g:?} {t}");
            }
            for x in p.column(10_000)..p.column(29_000) {
                assert!(!ink(&cv, x), "{g:?} ink in the gap at {x}");
            }
        }
    }

    #[test]
    fn a_value_above_the_scale_is_marked_never_hidden() {
        let segs = vec![vec![(0, 20.0), (1000, 125.5), (2000, 22.0)]];
        for (cv, p) in [
            (line(&plot(60, 10, 40.0, Glyphs::Portable), &segs), 0),
            (bars(&plot(60, 10, 40.0, Glyphs::Portable), &segs), 1),
        ] {
            assert!(
                (0..cv.w).any(|x| cv.get(x, 0).is_some_and(|c| c.ch == '^')),
                "renderer {p}"
            );
        }
        let px = pixels(
            &plot(60, 10, 40.0, Glyphs::Portable),
            &segs,
            480,
            160,
            1.5,
            [1, 2, 3],
        );
        assert!(px
            .buf
            .chunks(4)
            .any(|c| c[..3] == [255, 189, 114] && c[3] > 0));
    }

    #[test]
    fn zero_and_small_values_stay_visible_and_distinct_from_missing() {
        // Line charts carry the throughput: a measured zero sits on the
        // floor row, a small positive rate is inked, a gap has no ink.
        let p = plot(20, 8, 120.0, Glyphs::Portable);
        let segs = vec![vec![(0, 0.0), (20_000, 0.4)]];
        let cv = line(&p, &segs);
        assert!(cv.get(0, 7).is_some(), "a zero is drawn on the floor");
        assert!(ink(&cv, p.column(20_000)), "0.4 of 120 is inked");
        assert!(!ink(&cv, p.column(50_000)), "no sample, no ink");
    }

    #[test]
    fn enhanced_glyphs_change_corners_only() {
        let segs = vec![(0..30).map(|i| (i * 2000, (i % 7) as f64 * 5.0)).collect()];
        let a = line(&plot(40, 10, 40.0, Glyphs::Portable), &segs);
        let b = line(&plot(40, 10, 40.0, Glyphs::Enhanced), &segs);
        let mut diagonals = 0;
        for y in 0..10 {
            for x in 0..40 {
                let (ca, cb) = (a.get(x, y), b.get(x, y));
                assert_eq!(ca.is_some(), cb.is_some(), "{x},{y}");
                if let (Some(ca), Some(cb)) = (ca, cb) {
                    if ca.ch != cb.ch {
                        assert!(matches!(ca.ch, '╯' | '╰' | '╮' | '╭'));
                        diagonals += 1;
                    }
                }
            }
        }
        assert!(diagonals > 0);
    }

    #[test]
    fn a_regressing_series_restarts_instead_of_wrapping() {
        let p = plot(40, 8, 5.0, Glyphs::Portable);
        let seg = vec![vec![(59_000, 4.0), (1_000, 2.0), (58_000, 3.0)]];
        let cv = line(&p, &seg);
        for &(t, _) in &seg[0] {
            assert!(ink(&cv, p.column(t)), "{t}");
        }
        let b = bars(&p, &seg);
        assert!(ink(&b, p.column(1_000)));
    }

    #[test]
    fn segment_ends_are_half_lines() {
        let p = plot(30, 6, 40.0, Glyphs::Portable);
        let cv = line(&p, &[vec![(0, 10.0), (10_000, 10.0)]]);
        let y = p.row(10.0);
        assert_eq!(cv.get(0, y).unwrap().ch, '╶');
        assert_eq!(cv.get(p.column(10_000), y).unwrap().ch, '╴');
        let one = line(&p, &[vec![(20_000, 10.0)]]);
        assert_eq!(one.get(p.column(20_000), y).unwrap().ch, '•');
    }

    #[test]
    fn scales_and_ticks_are_clean() {
        assert_eq!(ceiling(120.0), 150.0);
        assert_eq!(ceiling(0.68), 0.8);
        assert_eq!(ceiling(0.0), 0.0);
        assert_eq!(ticks(150.0, 10), vec![100.0, 50.0]);
        assert_eq!(ticks(200.0, 10), vec![150.0, 100.0, 50.0]);
        let (lo, hi, step) = signed(-12.0, 18.0);
        assert!(lo <= -12.0 && hi >= 18.0 && step > 0.0);
        let (lo, hi, _) = signed(-95.0, -95.0);
        assert!(hi > lo);
        let mut rtt: Vec<f64> = (0..59).map(|i| 22.0 + (i % 15) as f64).collect();
        rtt.push(125.5);
        let peak = robust_peak(&rtt);
        assert!((36.0..125.5).contains(&peak), "{peak}");
        assert_eq!(robust_peak(&rtt[..10]), 31.0);
    }

    #[test]
    fn hysteresis_grows_at_once_and_shrinks_after_the_hold() {
        let mut s = Hysteresis::default();
        assert_eq!(s.top(120.0, 0), 150.0);
        assert_eq!(s.top(20.0, 1_000), 150.0);
        assert_eq!(s.top(20.0, 10_999), 150.0);
        assert_eq!(s.top(20.0, 11_000), 25.0);
        assert_eq!(s.top(140.0, 12_000), 200.0);
        assert_eq!(s.top(130.0, 13_000), 200.0);
    }
}
