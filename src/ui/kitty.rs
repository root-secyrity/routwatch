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
    fn line(
        &mut self,
        (x, y): (i32, i32),
        (xx, yy): (i32, i32),
        c: [u8; 3],
        bottom: i32,
        area: bool,
    ) {
        let dx = xx - x;
        let dy = yy - y;
        let n = dx.abs().max(dy.abs()).max(1);
        let mut prev = -1;
        for j in 0..=n {
            let t = j as f32 / n as f32;
            let a = x as f32 + t * dx as f32;
            let b = y as f32 + t * dy as f32;
            let u = a.round() as i32;
            let v = b.round() as i32;
            if area && u != prev {
                prev = u;
                for k in v..=bottom {
                    self.dot(
                        u,
                        k,
                        c,
                        (12 + 32 * (bottom - k) / ((bottom - v).max(1))) as u8,
                    )
                }
            }
            for i in u - 1..=u + 1 {
                for k in v - 1..=v + 1 {
                    let dist = ((a - i as f32).powi(2) + (b - k as f32).powi(2)).sqrt();
                    self.dot(i, k, c, ((1.55 - dist) * 255.) as u8)
                }
            }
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

fn raster(n: &NetworkView, w: usize, h: usize) -> Pic {
    let mut pic = Pic::new(w, h);
    let max = n.stats().max_ms.unwrap_or(1.).max(1.);
    for i in 1..4 {
        for x in 0..w {
            pic.dot(x as i32, (i * h / 4) as i32, [120, 150, 180], 46)
        }
    }
    for s in n.visible() {
        if s.rtt_ms.is_none() {
            let x = super::network::axis(n, s.at_unix_ms, w as u16);
            for y in (0..h).step_by(5) {
                pic.dot(x.into(), y as i32, [220, 90, 60], 180)
            }
        }
    }
    for seg in super::network::series(n) {
        let mut last = None;
        for (at, v) in seg {
            let p = (
                i32::from(super::network::axis(n, at, w as u16)),
                ((1. - v / max) * (h - 1) as f64).round() as i32,
            );
            pic.line(last.unwrap_or(p), p, [97, 198, 223], (h - 1) as i32, true);
            last = Some(p);
        }
    }
    pic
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

pub struct Layers {
    enabled: bool,
    id: u32,
    base: Option<(Rect, u16, u16, u64)>,
    cursor: Option<u16>,
}
impl Layers {
    pub fn new(enabled: bool) -> Self {
        let id = 0x40000000 | (std::process::id() << 1);
        Self {
            enabled: enabled && local().is_some(),
            id,
            base: None,
            cursor: None,
        }
    }
    pub fn prepare(&self, app: &App) {
        let n = &app.net;
        n.plot.set(None);
        n.pixels.set(None);
        if !self.enabled
            || app.tab != Tab::Network
            || app.view != View::Full
            || n.classic
            || n.page != 1
            || app.graph.is_ascii()
            || app.help
            || app.events_open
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
                n.pixels.set(Some((s.width / s.columns, s.height / s.rows)))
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
        let key = (r, cw, ch, n.revision);
        if self.base != Some(key) {
            self.clear(out)?;
            self.base = Some(key);
            let (bw, bh) = budget(w, h);
            out.write_all(&raster(n, bw, bh).send(self.id, r.x.into(), r.y.into(), cols, rows))?;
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
    pub fn finish(&mut self, app: &App) -> bool {
        let mut out = io::stdout().lock();
        if self.send(&app.net, &mut out).is_err() {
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
        let _ = self.clear(&mut io::stdout().lock());
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::network::*;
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
        assert!(raster(&n, 900, 420)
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
