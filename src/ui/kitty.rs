//! Direct local Kitty only. Never issue a query on the input stream owned by Crossterm.
use crate::{
    app::{App, Tab, View},
    network::view::NetworkView,
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use ratatui::{crossterm::terminal::window_size, layout::Rect};
use std::{
    env, fs,
    io::{self, Write},
    time::{Duration, Instant},
};

fn local() -> Option<()> {
    if env::var("TERM").ok()? != "xterm-kitty"
        || ["SSH_CONNECTION", "SSH_CLIENT", "SSH_TTY", "TMUX", "STY"]
            .iter()
            .any(|k| env::var_os(k).is_some())
    {
        return None;
    }
    let tty = fs::read_link("/proc/self/fd/1").ok()?;
    if fs::read_link("/proc/self/fd/0").ok()? != tty {
        return None;
    }
    let idx = tty
        .strip_prefix("/dev/pts")
        .ok()?
        .to_str()?
        .parse::<u32>()
        .ok()?;
    let pid = env::var("KITTY_PID").ok()?.parse::<u32>().ok()?;
    let dir = format!("/proc/{pid}");
    if fs::read_link(format!("{dir}/exe")).ok()?.file_name()? != "kitty" {
        return None;
    }
    let start = Instant::now();
    for entry in fs::read_dir(format!("{dir}/fdinfo"))
        .ok()?
        .take(512)
        .flatten()
    {
        if start.elapsed() > Duration::from_millis(50) {
            break;
        }
        if let Ok(info) = fs::read_to_string(entry.path()) {
            if info.lines().any(|l| {
                l.strip_prefix("tty-index:")
                    .and_then(|s| s.trim().parse::<u32>().ok())
                    == Some(idx)
            }) {
                return Some(());
            }
        }
    }
    None
}

struct Pic {
    w: usize,
    h: usize,
    buf: Vec<u8>,
}
impl Pic {
    fn new(w: usize, h: usize) -> Self {
        Self {
            w,
            h,
            buf: vec![0; 4 * w * h],
        }
    }
    fn dot(&mut self, x: i32, y: i32, col: [u8; 3], alpha: u8) {
        if x < 0 || y < 0 || x as usize >= self.w || y as usize >= self.h {
            return;
        }
        let i = (y as usize * self.w + x as usize) * 4;
        if self.buf[i + 3] <= alpha {
            self.buf[i..i + 3].copy_from_slice(&col);
            self.buf[i + 3] = alpha
        }
    }
    fn send(&self, id: u32, x: usize, y: usize, cols: usize, rows: usize) -> Vec<u8> {
        let s = STANDARD.encode(&self.buf);
        let mut out = format!("\x1b[{};{}H", y + 1, x + 1).into_bytes();
        for (i, chunk) in s.as_bytes().chunks(4096).enumerate() {
            let m = ((i + 1) * 4096 < s.len()) as u8;
            if i == 0 {
                write!(
                    out,
                    "\x1b_Ga=T,f=32,t=d,C=1,i={id},p=1,s={},v={},c={cols},r={rows},q=2,m={m};",
                    self.w, self.h
                )
                .unwrap()
            } else {
                write!(out, "\x1b_Gq=2,m={m};").unwrap()
            }
            out.extend(chunk);
            out.extend(b"\x1b\\")
        }
        out
    }
}
fn delete(out: &mut impl Write, id: u32) -> io::Result<()> {
    write!(out, "\x1b_Ga=d,d=I,i={id},q=2;\x1b\\")
}

/// The Latency image: the shared RGBA polyline on the scale the text page
/// prints, so the image and the labels under it agree. No-reply marks stay on
/// the text row under the plot.
fn raster(n: &NetworkView, w: usize, h: usize, cells: Rect) -> Pic {
    let (lo, hi) = n.bounds();
    let (floor, top, _) = super::network::latency_range(n);
    let spec = super::plot::Plot {
        w: cells.width.into(),
        h: cells.height.into(),
        lo: floor,
        hi: top,
        t0: lo,
        t1: hi,
        cursor: None,
        ticks: Vec::new(),
        times: Vec::new(),
        glyphs: Default::default(),
    };
    // 1.5 px at the cell size, thinner in the same ratio when the budget
    // shrinks the image.
    let scale = w as f64
        / (usize::from(cells.width) * usize::from(n.pixels.get().map_or(8, |c| c.0))).max(1) as f64;
    let px = super::plot::pixels(
        &spec,
        &super::network::series(n),
        w,
        h,
        (1.5 * scale).max(1.0),
        [97, 198, 223],
    );
    Pic {
        w: px.w,
        h: px.h,
        buf: px.buf,
    }
}

/// Largest base image, in pixels, sent per data change. A bigger plot is
/// rasterized to fit and scaled to its cells by the terminal (`c=`/`r=`).
const PIXEL_BUDGET: usize = 600_000;

fn budget(w: usize, h: usize) -> (usize, usize) {
    if w * h <= PIXEL_BUDGET {
        return (w, h);
    }
    let f = (PIXEL_BUDGET as f64 / (w * h) as f64).sqrt();
    (
        ((w as f64 * f) as usize).max(1),
        ((h as f64 * f) as usize).max(1),
    )
}

use ratatui::{buffer::Buffer, style::Color};
use std::cell::{Cell, RefCell};

#[derive(Default)]
pub struct SpacedBars {
    pub opt_in: bool,
    cell: Cell<Option<(u16, u16)>>,
    plots: RefCell<Vec<(Rect, bool)>>,
}

impl SpacedBars {
    pub(crate) fn band(&self, area: Rect, x: usize, y: usize, width: usize, height: usize) {
        if self.cell.get().is_none()
            || x + width > area.width as usize
            || y + height > area.height as usize
            || width == 0
            || height == 0
        {
            return;
        }
        self.plots.borrow_mut().push((
            Rect::new(
                area.x + x as u16,
                area.y + y as u16,
                width as u16,
                height as u16,
            ),
            false,
        ));
    }
    // A gauge is one continuous value. Only separate it from adjacent rows.
    pub(crate) fn meters(&self, area: Rect) {
        if self.cell.get().is_some() && !area.is_empty() {
            for y in area.top()..area.bottom() {
                self.plots
                    .borrow_mut()
                    .push((Rect::new(area.x, y, area.width, 1), true));
            }
        }
    }
    pub(crate) fn rows(&self, area: Rect, x: usize, y: usize, width: usize, count: usize) {
        if self.cell.get().is_some() {
            for row in y..y + count {
                self.band(area, x, row, width, 1);
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct BarGeometry {
    w: usize,
    h: usize,
}
impl BarGeometry {
    fn ink(width: usize) -> std::ops::Range<usize> {
        // About 45 percent of the cell stays transparent, split around the ink,
        // so two equal neighbours never merge into one block once the terminal
        // scales the image.
        let gap = (width * 9).div_ceil(20).max(1).min(width.saturating_sub(1));
        gap / 2..width - gap.div_ceil(2)
    }
}

#[derive(PartialEq, Eq)]
struct Band {
    rect: Rect,
    size: BarGeometry,
    meter: bool,
    marks: Vec<(u16, u16, char, Color)>,
}

fn pigment(c: Color) -> [u8; 3] {
    match c {
        Color::Rgb(r, g, b) => [r, g, b],
        Color::Red | Color::LightRed => [255, 95, 95],
        Color::Green | Color::LightGreen => [70, 235, 145],
        Color::Yellow | Color::LightYellow => [255, 189, 114],
        Color::Magenta | Color::LightMagenta => [190, 145, 252],
        Color::Blue | Color::LightBlue => [102, 159, 255],
        Color::Cyan | Color::LightCyan => [96, 207, 255],
        Color::Black | Color::DarkGray => [96, 106, 120],
        Color::Indexed(n @ 16..=231) => {
            let v = n - 16;
            let channel = |i: u8| if i == 0 { 0 } else { 55 + i * 40 };
            [channel(v / 36), channel(v / 6 % 6), channel(v % 6)]
        }
        Color::Indexed(n @ 232..=255) => [8 + (n - 232) * 10; 3],
        _ => [210, 224, 238],
    }
}

impl Band {
    fn raster(&self) -> Pic {
        let BarGeometry { w, h } = self.size;
        let mut pic = Pic::new(self.rect.width as usize * w, self.rect.height as usize * h);
        // A plot with a grid (three rows or more, `UnifiedChart::y_ticks`)
        // maps the eighths onto exactly the rows the grid, the gutter labels
        // and the fallback glyphs use, so a value sits on the row its label
        // names. A one- or two-row strip has no grid and stacks against its
        // neighbours, so it keeps a thin margin, applied before the eighths
        // are projected.
        let pad = if self.rect.height <= 2 {
            (h / 8).max(1)
        } else {
            0
        };
        let height = pic.h - 2 * pad;
        for &(x, y, ch, color) in &self.marks {
            let rgb = pigment(color);
            let mut paint = |left: usize, width: usize, top: usize, bottom: usize| {
                let from = pad + top * height / (pic.h * 8);
                let to = pad + (bottom * height).div_ceil(pic.h * 8);
                for py in from..to {
                    for dx in if self.meter {
                        0..width
                    } else {
                        BarGeometry::ink(width)
                    } {
                        pic.dot((x as usize * w + left + dx) as i32, py as i32, rgb, 255);
                    }
                }
            };
            let base = y as usize * 8;
            if ch == '░' {
                for py in pad..pic.h - pad {
                    for dx in 0..w {
                        pic.dot((x as usize * w + dx) as i32, py as i32, rgb, 55);
                    }
                }
            } else if ch >= '⠁' {
                let bits = ch as u8;
                for (left, width, masks) in [
                    (0, w / 2, [1, 2, 4, 64]),
                    (w / 2, w - w / 2, [8, 16, 32, 128]),
                ] {
                    for (i, mask) in masks.into_iter().enumerate() {
                        if bits & mask != 0 {
                            paint(left, width, (base + i * 2) * h, (base + i * 2 + 2) * h);
                        }
                    }
                }
            } else {
                let level = ch as usize - '▁' as usize + 1;
                paint(0, w, (base + 8 - level) * h, (base + 8) * h);
            }
        }
        pic
    }
}

/// What a Latency image was drawn for: the plot cells, the cell size, the
/// data revision and the range floor and top.
type ImageKey = (Rect, u16, u16, u64, (u64, u64));

pub struct Layers {
    enabled: bool,
    id: u32,
    base: Option<ImageKey>,
    cursor: Option<u16>,
    bars: Vec<Band>,
    pending: Vec<Band>,
}
impl Layers {
    pub fn new(enabled: bool) -> Self {
        let id = 0x40000000 | (std::process::id() << 1);
        Self {
            enabled: enabled && local().is_some(),
            id,
            base: None,
            cursor: None,
            bars: vec![],
            pending: vec![],
        }
    }
    pub fn prepare(&self, app: &App) {
        let n = &app.net;
        app.bars.cell.set(None);
        app.bars.plots.borrow_mut().clear();
        n.plot.set(None);
        n.pixels.set(None);
        if !self.enabled
            || (app.radio_details && app.on_radio_tab())
            || app.graph.is_ascii()
            || app.help
            || app.events_open
            || app.menu.is_some()
            || app.list.is_some()
            || app.form.is_some()
            || app.choice.is_some()
            || app.settings_open
            || app.speed_confirm
            || app.reset_confirm
            || app.input.is_some()
            || app.sms.confirm.is_some()
            || !matches!(app.write, crate::write::WriteState::Idle)
        {
            return;
        }
        if let Ok(s) = window_size() {
            if s.columns > 0
                && s.rows > 0
                && s.width >= s.columns
                && s.height >= s.rows
                && u32::from(s.width) * u32::from(s.height) <= 4_000_000
            {
                let cell = (s.width / s.columns, s.height / s.rows);
                if n.opt_in
                    && app.tab == Tab::Network
                    && app.view == View::Full
                    && !n.classic
                    && n.page_kind() == Some(crate::network::view::NetworkPage::Latency)
                {
                    n.pixels.set(Some(cell))
                } else if app.bars.opt_in && cell.0 >= 4 && cell.1 >= 6 {
                    app.bars.cell.set(Some(cell))
                }
            }
        }
    }
    fn clear(&mut self, out: &mut impl Write) -> io::Result<()> {
        if self.base.is_some() {
            delete(out, self.id)?;
            delete(out, self.id + 1)?;
            out.flush()?;
            self.base = None;
            self.cursor = None
        }
        Ok(())
    }
    fn send(&mut self, n: &NetworkView, out: &mut impl Write) -> io::Result<()> {
        let (Some(r), Some((cw, ch))) = (n.plot.get(), n.pixels.get()) else {
            return self.clear(out);
        };
        let (cols, rows) = (usize::from(r.width), usize::from(r.height));
        let w = cols * cw as usize;
        let h = rows * ch as usize;
        if w == 0 || h == 0 || w > 65535 || w * h > 4_000_000 {
            return Err(io::Error::other("invalid plot geometry"));
        }
        // The range floor and top are in the key: a rescale or `f` changes
        // the pixels without a new sample.
        let key = (r, cw, ch, n.revision, {
            let (floor, top, _) = super::network::latency_range(n);
            (floor.to_bits(), top.to_bits())
        });
        if self.base != Some(key) {
            self.clear(out)?;
            self.base = Some(key);
            let (bw, bh) = budget(w, h);
            out.write_all(&raster(n, bw, bh, r).send(self.id, r.x.into(), r.y.into(), cols, rows))?;
        }
        let x = n
            .selected()
            .map(|s| super::network::axis(n, s.at_unix_ms, w as u16));
        if x != self.cursor {
            if self.cursor.is_some() {
                delete(out, self.id + 1)?
            }
            if let Some(x) = x {
                let mut bar = Pic::new(cw.into(), h);
                for y in 0..h {
                    bar.dot((x % cw).into(), y as i32, [239, 192, 92], 230)
                }
                out.write_all(&bar.send(self.id + 1, (r.x + x / cw).into(), r.y.into(), 1, rows))?;
            }
            self.cursor = x;
        }
        out.flush()
    }
    // Convert only registered data cells after layout. The text pass keeps axes,
    // blank samples, event markers and grid lines at their original coordinates.
    pub fn capture(&mut self, app: &App, buf: &mut Buffer) {
        self.pending.clear();
        let Some((cw, ch)) = app.bars.cell.take() else {
            return;
        };
        let plots = app.bars.plots.borrow();
        let cells: usize = plots
            .iter()
            .map(|(r, _)| r.width as usize * r.height as usize)
            .sum();
        if cells == 0 || plots.len() > 128 {
            return;
        }
        let mut size = BarGeometry {
            w: cw.min(16) as usize,
            h: ch.min(24) as usize,
        };
        while cells * size.w * size.h > PIXEL_BUDGET {
            if size.h > 8 {
                size.h -= 1;
            } else if size.w > 4 {
                size.w -= 1;
            } else {
                return;
            }
        }
        for &(rect, meter) in plots.iter() {
            if rect.intersection(buf.area) != rect {
                continue;
            }
            let mut marks = Vec::new();
            for y in 0..rect.height {
                for x in 0..rect.width {
                    let cell = &mut buf[(rect.x + x, rect.y + y)];
                    if let Some(c) = cell
                        .symbol()
                        .chars()
                        .next()
                        .filter(|c| matches!(c,'▁'..='█'|'⠁'..='⣿') || (meter && *c == '░'))
                    {
                        marks.push((x, y, c, cell.fg));
                        cell.set_symbol(" ");
                    }
                }
            }
            if !marks.is_empty() {
                self.pending.push(Band {
                    rect,
                    size,
                    marks,
                    meter,
                });
            }
        }
    }

    fn send_bars(&mut self, out: &mut impl Write) -> io::Result<()> {
        let mut changed = false;
        for i in 0..self.bars.len().max(self.pending.len()) {
            if self.bars.get(i) == self.pending.get(i) {
                continue;
            }
            let id = self.id + 2 + i as u32;
            if i < self.bars.len() {
                delete(out, id)?;
            }
            if let Some(b) = self.pending.get(i) {
                let r = b.rect;
                out.write_all(&b.raster().send(
                    id,
                    r.x.into(),
                    r.y.into(),
                    r.width.into(),
                    r.height.into(),
                ))?;
            }
            changed = true;
        }
        if changed {
            out.flush()?;
        }
        std::mem::swap(&mut self.bars, &mut self.pending);
        self.pending.clear();
        Ok(())
    }
    fn erase_bars(&mut self, out: &mut impl Write) {
        let count = self.bars.len().max(self.pending.len());
        for i in 0..count {
            let _ = delete(out, self.id + 2 + i as u32);
        }
        if count > 0 {
            let _ = out.flush();
        }
        self.bars.clear();
        self.pending.clear();
    }
    pub fn finish(&mut self, app: &App) -> bool {
        let mut out = io::stdout().lock();
        if self.send(&app.net, &mut out).is_err() || self.send_bars(&mut out).is_err() {
            self.erase_bars(&mut out);
            let _ = self.clear(&mut out);
            self.enabled = false;
            app.net.pixels.set(None);
            return false;
        }
        true
    }
}
impl Drop for Layers {
    fn drop(&mut self) {
        self.erase_bars(&mut io::stdout().lock());
        let _ = self.clear(&mut io::stdout().lock());
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::network::*;
    fn demo() -> App {
        let mut app = App::new(
            crate::theme::by_name("dark"),
            crate::theme::GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        app.net.preview = true;
        app.on_snapshot(crate::app::fixture_snap(), 0);
        app.demo_history(100);
        app.bars.opt_in = true;
        app
    }

    /// A plot with a grid has no padding of its own: a full column fills its
    /// rect top to bottom, a half column ends on the middle row edge, so the
    /// pixels and the text rows share one vertical geometry.
    #[test]
    fn grid_plots_share_the_text_row_geometry() {
        let h = 16;
        let band = Band {
            rect: Rect::new(0, 0, 3, 4),
            size: BarGeometry { w: 10, h },
            meter: false,
            marks: vec![
                (0, 0, '█', Color::Green),
                (0, 1, '█', Color::Green),
                (0, 2, '█', Color::Green),
                (0, 3, '█', Color::Green),
                (1, 2, '█', Color::Green),
                (1, 3, '█', Color::Green),
                (2, 3, '▄', Color::Green),
            ],
        };
        let p = band.raster();
        let alpha = |x: usize, y: usize| p.buf[(y * p.w + x) * 4 + 3];
        for y in 0..4 * h {
            assert!(alpha(5, y) > 0, "full column row {y}");
            assert_eq!(alpha(15, y) > 0, y >= 2 * h, "half column row {y}");
            assert_eq!(alpha(25, y) > 0, y >= 3 * h + h / 2, "half cell row {y}");
            // Equal neighbours keep a transparent seam between them.
            assert_eq!(alpha(9, y), 0);
            assert_eq!(alpha(10, y), 0);
        }
    }

    #[test]
    fn spaced_columns_keep_clear_edges_and_contiguous_stacks() {
        for w in [4, 7, 9, 15, 18] {
            let band = Band {
                rect: Rect::new(0, 0, 4, 2),
                size: BarGeometry { w, h: 16 },
                meter: false,
                marks: vec![
                    (0, 0, '█', Color::Green),
                    (1, 0, '█', Color::Green),
                    (0, 1, '█', Color::Green),
                    (1, 1, '█', Color::Green),
                    (3, 1, '▁', Color::Blue),
                ],
            };
            let p = band.raster();
            let alpha = |x: usize, y: usize| p.buf[(y * p.w + x) * 4 + 3];
            for y in 0..32 {
                assert_eq!(alpha(w - 1, y), 0);
                assert_eq!(alpha(2 * w + w / 2, y), 0);
                assert_eq!(alpha(w / 2, y) > 0, (2..30).contains(&y));
                assert_eq!(alpha(w + w / 2, y) > 0, (2..30).contains(&y));
            }
            assert!(alpha(3 * w + w / 2, 29) > 0);
        }
        // About 45 percent transparent at every raster width the capture uses.
        assert_eq!(BarGeometry::ink(15), 3..11);
        for w in 4..=16usize {
            let ink = BarGeometry::ink(w).len();
            let gap = w - ink;
            assert!(ink >= 1 && gap >= 1, "{w}: {ink} ink {gap} gap");
            if w >= 8 {
                assert!((40..=55).contains(&(gap * 100 / w)), "{w}: {gap} gap");
            }
        }
        let gauge = Band {
            rect: Rect::new(0, 0, 3, 1),
            size: BarGeometry { w: 8, h: 12 },
            meter: true,
            marks: vec![
                (0, 0, '█', Color::Green),
                (1, 0, '█', Color::Green),
                (2, 0, '░', Color::Green),
            ],
        }
        .raster();
        assert!(gauge.buf[..4 * 24].iter().all(|v| *v == 0));
        assert!(gauge.buf[4 * 24..4 * 40]
            .as_chunks::<4>()
            .0
            .iter()
            .all(|p| p[3] == 255));
        assert_eq!(gauge.buf[4 * 40 + 3], 55);
    }

    #[test]
    fn bars_cache_and_remove_images_without_latency() {
        let app = demo();
        let mut l = Layers::new(false);
        let mut out = Vec::new();
        for (index, col) in [Color::Blue, Color::Blue, Color::Red]
            .into_iter()
            .enumerate()
        {
            l.prepare(&app);
            app.bars.cell.set(Some((10, 18)));
            let r = Rect::new(0, 0, 5, 2);
            app.bars.rows(r, 1, 0, 3, 2);
            let mut buf = Buffer::empty(r);
            for cell in &mut buf.content {
                cell.set_symbol("█").set_fg(col);
            }
            l.capture(&app, &mut buf);
            assert_eq!(buf[(0, 0)].symbol(), "█");
            assert_eq!(buf[(1, 0)].symbol(), " ");
            out.clear();
            l.send_bars(&mut out).unwrap();
            assert_eq!(
                String::from_utf8_lossy(&out).matches("a=T").count(),
                if index == 1 { 0 } else { 2 }
            );
        }
        out.clear();
        l.send_bars(&mut out).unwrap();
        assert_eq!(String::from_utf8_lossy(&out).matches("d=I").count(), 2);
    }

    /// The READ TIME plot is the full width from the first read: the band the
    /// image covers keeps one rect however many reads the ring holds, ends on
    /// the sample axis, and stops one padding cell short of the right border.
    #[test]
    fn device_read_time_bars_register_spaced_plot() {
        for (w, h) in [(120u16, 34u16), (160, 45), (200, 55)] {
            let mut seen: Option<Rect> = None;
            for n in [1usize, 2, 5, 10, 40, 120, 239, 240, 241, 480] {
                let mut app = demo();
                for i in 0..n as u128 {
                    app.reads
                        .push(None, if i % 5 == 0 { 3000 } else { 400 + i % 3 });
                }
                app.select_tab(Tab::Device);
                let mut layers = Layers::new(false);
                layers.enabled = true;
                let mut term =
                    ratatui::Terminal::new(ratatui::backend::TestBackend::new(w, h)).unwrap();
                layers.prepare(&app);
                app.bars.cell.set(Some((11, 21)));
                term.draw(|f| {
                    crate::ui::draw(f, &app);
                    let buf = f.buffer_mut();
                    let rows: Vec<String> = (0..h)
                        .map(|y| (0..w).map(|x| buf[(x, y)].symbol().to_string()).collect())
                        .collect();
                    let top = rows.iter().position(|r| r.contains("READ TIME")).unwrap() as u16;
                    let axis =
                        rows.iter().position(|r| r.contains("reads kept")).unwrap() as u16 - 1;
                    assert!(rows[axis as usize].contains("newest"), "{w}x{h} n={n}");
                    layers.capture(&app, buf);
                    let band = layers
                        .pending
                        .iter()
                        .find(|b| b.rect.y == top + 1)
                        .unwrap_or_else(|| panic!("READ TIME not spaced at {w}x{h} n={n}"));
                    assert_eq!(band.rect.bottom(), axis, "{w}x{h} n={n}");
                    let border = rows[top as usize + 1]
                        .chars()
                        .nth(band.rect.right() as usize + 1);
                    assert_eq!(border, Some('│'), "{w}x{h} n={n}: {:?}", band.rect);
                    // The newest read sits in the rightmost cell of the plot.
                    let newest = band.rect.width - 1;
                    assert!(
                        band.marks.iter().any(|m| m.0 == newest),
                        "{w}x{h} n={n}: newest read not at the right edge"
                    );
                    // A short ring leaves the cells it has not reached empty.
                    if n < band.rect.width as usize {
                        let first = band.rect.width as usize - n;
                        assert!(
                            band.marks.iter().all(|m| m.0 as usize >= first),
                            "{w}x{h} n={n}: a read was stretched left"
                        );
                    }
                    match seen {
                        None => seen = Some(band.rect),
                        Some(r) => assert_eq!(r, band.rect, "{w}x{h} n={n}: the plot moved"),
                    }
                })
                .unwrap();
            }
        }
    }

    #[test]
    fn spaced_frame_matrix_preserves_text_and_budget() {
        let mut app = demo();
        let mut layers = Layers::new(false);
        layers.enabled = true;
        for (w, h) in [(80, 24), (120, 34), (120, 42), (160, 45), (200, 55)] {
            let mut term =
                ratatui::Terminal::new(ratatui::backend::TestBackend::new(w, h)).unwrap();
            for tab in Tab::ALL {
                app.select_tab(tab);
                for view in View::ALL {
                    app.view = view;
                    layers.prepare(&app);
                    app.bars.cell.set(Some((11, 21)));
                    term.draw(|f| {
                        crate::ui::draw(f, &app);
                        let buf = f.buffer_mut();
                        let native = buf.clone();
                        layers.capture(&app, buf);
                        let mut area = 0;
                        for (i, b) in layers.pending.iter().enumerate() {
                            assert!(layers.pending[..i]
                                .iter()
                                .all(|prev| prev.rect.intersection(b.rect).is_empty()));
                            area += b.rect.width as usize
                                * b.size.w
                                * b.rect.height as usize
                                * b.size.h;
                            for &(x, y, ch, _) in &b.marks {
                                let pos = (b.rect.x + x, b.rect.y + y);
                                assert_eq!(native[pos].symbol(), ch.to_string());
                                assert_eq!(buf[pos].symbol(), " ");
                            }
                        }
                        assert!(area <= PIXEL_BUDGET);
                        if w == 200
                            && view == View::Full
                            && matches!(tab, Tab::Dashboard | Tab::Traffic | Tab::Signal)
                        {
                            assert!(!layers.pending.is_empty(), "{tab:?}");
                        }
                    })
                    .unwrap();
                    app.help = true;
                    layers.prepare(&app);
                    assert!(app.bars.cell.get().is_none());
                    app.help = false;
                    app.radio_details = true;
                    if app.on_radio_tab() {
                        layers.prepare(&app);
                        assert!(app.bars.cell.get().is_none());
                    }
                    app.radio_details = false;
                }
            }
        }
        layers.pending.clear();
    }

    #[test]
    fn net_image_marks_a_spike_and_leaves_gaps_transparent() {
        let mut n = NetworkView::default();
        n.target("demo.test").unwrap();
        let rtt = |i: u32| match i {
            30 => Some(125.5),
            10..=14 => None,
            _ => Some(22.0 + f64::from(i % 15)),
        };
        for i in 1..=60u32 {
            n.ingest(NetworkSample::new(
                ProbeRunId(7),
                i,
                n.key().unwrap().target.clone(),
                None,
                ProbeKind::Icmp,
                MeasureSource::Replay,
                MeasurePhase::Standalone,
                100_000 + 1000 * u64::from(i),
                0,
                if rtt(i).is_some() {
                    ProbeOutcome::Success
                } else {
                    ProbeOutcome::NoReply
                },
                rtt(i),
            ));
        }
        n.pixels.set(Some((9, 20)));
        let top = crate::ui::network::latency_range(&n).1;
        assert!(top < 125.5, "robust top {top}");
        let r = Rect::new(10, 5, 60, 10);
        let pic = raster(&n, 540, 200, r);
        let px = pic.buf.as_chunks::<4>().0;
        assert!(px.iter().any(|p| p[..3] == [255, 189, 114] && p[3] > 0));
        // No ink between the last reply before the no-reply run (seq 9) and
        // the first after it (seq 15), beyond the stroke's round ends.
        let x = |seq: f64| (seq * 59.0 / 60.0 + 0.5) * 9.0;
        for col in (x(9.0) as usize + 3)..(x(15.0) as usize - 3) {
            for row in 0..200 {
                assert_eq!(px[row * 540 + col][3], 0, "ink at {col},{row}");
            }
        }
    }

    #[test]
    fn net_ui_layers_are_silent_scoped_and_idle() {
        let mut n = NetworkView::default();
        n.target("demo.test").unwrap();
        for i in 1..=4 {
            n.ingest(NetworkSample::new(
                ProbeRunId(7),
                i,
                n.key().unwrap().target.clone(),
                None,
                ProbeKind::Icmp,
                MeasureSource::Replay,
                MeasurePhase::Standalone,
                100000 + 10000 * i as u64,
                0,
                ProbeOutcome::Success,
                Some(i as f64),
            ));
        }
        n.plot.set(Some(Rect::new(10, 5, 100, 21)));
        n.pixels.set(Some((9, 20)));
        let mut l = Layers::new(false);
        let mut b = vec![];
        l.send(&n, &mut b).unwrap();
        let full = b.len();
        assert!(raster(&n, 900, 420, Rect::new(10, 5, 100, 21))
            .buf
            .as_chunks::<4>()
            .0
            .iter()
            .any(|p| p[3] == 0));
        assert_eq!(String::from_utf8_lossy(&b).matches("a=T").count(), 2);
        b.clear();
        l.send(&n, &mut b).unwrap();
        assert!(b.is_empty());
        n.step(-1);
        l.send(&n, &mut b).unwrap();
        let cursor = b.len();
        assert!(cursor > 0 && cursor < full);
        assert_eq!(String::from_utf8_lossy(&b).matches("a=T").count(), 1);
        assert!(String::from_utf8_lossy(&b)
            .split("\x1b_G")
            .skip(1)
            .all(|cmd| cmd.contains("q=2")));
        n.plot.set(None);
        b.clear();
        l.send(&n, &mut b).unwrap();
        assert_eq!(String::from_utf8_lossy(&b).matches("d=I").count(), 2);
        println!("full={full} cursor={cursor} cleanup={}", b.len());
    }

    /// The image is drawn on the text chart's adaptive range, so
    /// a reply sits in the pixel band of the text row that labels it, and a
    /// change of the floor alone sends a new image.
    #[test]
    fn kitty_and_text_share_the_rtt_range() {
        let mut n = NetworkView::default();
        n.target("192.0.2.10").unwrap();
        let v = |i: u64| 129.5 + (i % 20) as f64 * 1.2;
        for i in 0..60u64 {
            n.ingest(NetworkSample::new(
                ProbeRunId(7),
                i as u32,
                n.key().unwrap().target.clone(),
                None,
                ProbeKind::Icmp,
                MeasureSource::Replay,
                MeasurePhase::Standalone,
                100_000 + 1000 * i,
                0,
                ProbeOutcome::Success,
                Some(v(i)),
            ));
        }
        n.pixels.set(Some((9, 20)));
        let (floor, top, _) = crate::ui::network::latency_range(&n);
        assert!(floor > 0.0, "an adaptive floor: {floor}..{top}");
        let r = Rect::new(10, 5, 60, 10);
        let pic = raster(&n, 540, 200, r);
        let px = pic.buf.as_chunks::<4>().0;
        let (t0, t1) = n.bounds();
        let spec = crate::ui::plot::Plot {
            w: 60,
            h: 10,
            lo: floor,
            hi: top,
            t0,
            t1,
            ..Default::default()
        };
        // The highest and the lowest ink sit in the text rows of the fastest
        // and the slowest reply (stroke width aside).
        let ink: Vec<usize> = (0..200)
            .filter(|&y| (0..540).any(|x| px[y * 540 + x][3] > 128))
            .collect();
        let (hi_row, lo_row) = (spec.row(v(19)), spec.row(v(0)));
        let (first, last) = (ink[0], ink[ink.len() - 1]);
        assert!(
            (hi_row * 20..(hi_row + 1) * 20 + 2).contains(&first),
            "top ink {first} vs text row {hi_row}"
        );
        assert!(
            (lo_row * 20 - 2..(lo_row + 1) * 20).contains(&last),
            "bottom ink {last} vs text row {lo_row}"
        );
        // The floor is in the cache key: the same top on another floor is
        // another image.
        n.plot.set(Some(r));
        let mut l = Layers::new(false);
        let mut b = vec![];
        l.send(&n, &mut b).unwrap();
        let key = l.base.unwrap().4;
        assert_eq!(key, (floor.to_bits(), top.to_bits()));
    }

    #[test]
    fn net_ui_layers_keep_a_large_plot_inside_the_pixel_budget() {
        let mut n = NetworkView::default();
        n.target("demo.test").unwrap();
        n.ingest(NetworkSample::new(
            ProbeRunId(7),
            1,
            n.key().unwrap().target.clone(),
            None,
            ProbeKind::Icmp,
            MeasureSource::Replay,
            MeasurePhase::Standalone,
            110000,
            0,
            ProbeOutcome::Success,
            Some(1.0),
        ));
        n.plot.set(Some(Rect::new(10, 5, 190, 40)));
        n.pixels.set(Some((9, 20)));
        let mut l = Layers::new(true);
        l.enabled = true;
        let mut b = Vec::new();
        l.send(&n, &mut b).unwrap();
        let text = String::from_utf8_lossy(&b);
        let head = text.split("\x1b_G").find(|c| c.contains("a=T")).unwrap();
        let dim = |k: &str| -> usize {
            head.split(',')
                .find_map(|p| p.strip_prefix(k))
                .unwrap()
                .parse()
                .unwrap()
        };
        assert!(dim("s=") * dim("v=") <= PIXEL_BUDGET, "{head}");
        assert!(head.contains("c=190") && head.contains("r=40"), "{head}");
        assert!(b.len() < 3_300_000, "{}", b.len());
    }
}
