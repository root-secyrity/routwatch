//! A single bounded history per endpoint. The cursor points into original samples.
use super::{probe::*, radio::*, stats::*, *};
use std::{
    cell::RefCell,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{sync_channel, Receiver},
        Arc, LazyLock,
    },
    time::{Duration, Instant},
};

pub(crate) fn slots() -> ProbeSupervisor {
    static POOL: LazyLock<ProbeSupervisor> = LazyLock::new(|| ProbeSupervisor::new(PROBE_SLOTS));
    POOL.clone()
}

pub const PAGES: [&str; 6] = [
    "Overview",
    "Latency",
    "Speed & Quality",
    "Topology",
    "Correlation",
    "Diagnostics",
];
const HISTORY: usize = 4320;
const STREAMS: usize = 8;
const WINDOWS: [u64; 4] = [60, 300, 900, 3600];

struct Stream {
    key: WindowKey,
    rows: Vec<NetworkSample>,
}
struct Job {
    id: ProbeRunId,
    stop: Arc<AtomicBool>,
    rx: Receiver<NetworkSample>,
    handle: std::thread::JoinHandle<()>,
    pub key: WindowKey,
    started: Instant,
}

struct Marks {
    stamp: (u64, u64, u64),
    entries: Vec<CorrelationEvent>,
}
pub struct NetworkView {
    pub page: usize,
    pub classic: bool,
    pub opt_in: bool,
    pub replay: Option<u64>,
    pub radio: RadioRing,
    pub preview: bool,
    pub gateway: Option<std::net::Ipv4Addr>,
    pub interface: String,
    pub mtu: Option<u32>,
    pub history_index: usize,
    pub metric: usize,
    phases: Vec<(u64, super::speed::PhaseSpan)>,
    marks: RefCell<Option<Marks>>,
    pub rates: std::collections::VecDeque<(u64, f64, crate::speedtest::Phase)>,
    pub events: std::collections::VecDeque<String>,
    streams: Vec<Stream>,
    index: usize,
    window: usize,
    pin: Option<(SampleRef, u64)>,
    end: Option<u64>,
    next: u64,
    jobs: Vec<Job>,
    pub status: String,
    /// The target `status` describes; `None` is a message about the whole view.
    status_key: Option<WindowKey>,
    pub revision: u64,
    cache: RefCell<Option<(u64, LatencyStats)>>,
    pub pixels: std::cell::Cell<Option<(u16, u16)>>,
    pub plot: std::cell::Cell<Option<ratatui::layout::Rect>>,
}
impl Default for NetworkView {
    fn default() -> Self {
        Self {
            page: 0,
            classic: false,
            opt_in: false,
            replay: None,
            radio: RadioRing::new(HISTORY),
            preview: false,
            gateway: None,
            interface: String::new(),
            mtu: None,
            history_index: 0,
            metric: 0,
            phases: vec![],
            marks: Default::default(),
            rates: Default::default(),
            events: Default::default(),
            streams: vec![],
            index: 0,
            window: 0,
            pin: None,
            end: None,
            next: 0,
            jobs: vec![],
            status: "Not measured".into(),
            status_key: None,
            revision: 0,
            cache: RefCell::new(None),
            pixels: Default::default(),
            plot: Default::default(),
        }
    }
}
impl NetworkView {
    pub fn key(&self) -> Option<&WindowKey> {
        self.streams.get(self.index).map(|s| &s.key)
    }
    fn note(&mut self, key: Option<WindowKey>, msg: impl Into<String>) {
        self.status_key = key;
        self.status = msg.into();
    }
    /// The state of the selected target. A job's last message belongs to the
    /// target that ran it, so another target reports its own state.
    pub fn status_of_selection(&self) -> String {
        let Some(sel) = self.key() else {
            return self.status.clone();
        };
        match &self.status_key {
            None => self.status.clone(),
            Some(k) if k == sel => self.status.clone(),
            _ => match self.jobs.iter().find(|j| &j.key == sel) {
                Some(j) => format!("Running #{}", j.id.0),
                None if self.streams[self.index].rows.is_empty() => "Not measured".into(),
                None => "Idle".into(),
            },
        }
    }
    pub fn now(&self) -> u64 {
        self.replay.unwrap_or_else(unix_ms_now)
    }
    pub fn seconds(&self) -> u64 {
        WINDOWS[self.window]
    }
    pub fn pinned(&self) -> bool {
        self.pin.is_some()
    }
    pub fn rows(&self) -> &[NetworkSample] {
        self.streams
            .get(self.index)
            .map_or(&[], |s| s.rows.as_slice())
    }
    pub fn selected(&self) -> Option<&NetworkSample> {
        match self.pin {
            None => self.rows().last(),
            Some((id, t)) => self
                .rows()
                .iter()
                .find(|s| s.at_unix_ms == t && SampleRef::of(s) == id),
        }
    }
    pub fn bounds(&self) -> (u64, u64) {
        let end = self
            .end
            .or_else(|| self.rows().last().map(|s| s.at_unix_ms))
            .unwrap_or_else(|| self.now());
        (end.saturating_sub(self.seconds() * 1000), end)
    }
    pub fn visible(&self) -> &[NetworkSample] {
        let rows = self.rows();
        let (lo, hi) = self.bounds();
        &rows[rows.partition_point(|s| s.at_unix_ms < lo)
            ..rows.partition_point(|s| s.at_unix_ms <= hi)]
    }
    pub fn stats(&self) -> LatencyStats {
        let mut cache = self.cache.borrow_mut();
        if let Some((r, ref s)) = *cache {
            if r == self.revision {
                return s.clone();
            }
        }
        let stats = self
            .key()
            .map(|k| LatencyStats::of(k.kind, self.visible()))
            .unwrap_or_default();
        *cache = Some((self.revision, stats.clone()));
        stats
    }
    pub fn live(&mut self) {
        self.pin = None;
        if self.end.take().is_some() {
            self.revision += 1
        }
    }
    pub fn step(&mut self, by: isize) {
        let Some(sel) = self.selected() else { return };
        let i = self
            .rows()
            .partition_point(|s| (s.at_unix_ms, s.run, s.seq) < (sel.at_unix_ms, sel.run, sel.seq));
        let s = &self.rows()[i.saturating_add_signed(by).min(self.rows().len() - 1)];
        let t = s.at_unix_ms;
        let (lo, hi) = self.bounds();
        self.pin = Some((SampleRef::of(s), t));
        self.end = Some(if t < lo {
            t.saturating_add(self.seconds() * 1000)
        } else if t > hi {
            t
        } else {
            hi
        });
        if self.end != Some(hi) {
            self.revision += 1
        }
    }
    pub fn window(&mut self) {
        self.window = (self.window + 1) % WINDOWS.len();
        self.revision += 1;
        self.step_if_pinned()
    }
    fn step_if_pinned(&mut self) {
        if self.pinned() {
            self.step(0)
        }
    }
    fn choose(&mut self, i: usize) {
        if self.index != i {
            self.live();
            self.index = i;
            self.revision += 1
        }
    }
    fn ensure(&mut self, key: WindowKey) -> Option<usize> {
        if let Some(i) = self.streams.iter().position(|s| s.key == key) {
            return Some(i);
        }
        if self.streams.len() >= STREAMS {
            let i =
                self.streams.iter().enumerate().position(|(i, s)| {
                    i != self.index && !self.jobs.iter().any(|j| j.key == s.key)
                })?;
            self.streams.remove(i);
            if i < self.index {
                self.index -= 1
            }
        }
        self.streams.push(Stream {
            key,
            rows: Vec::new(),
        });
        Some(self.streams.len() - 1)
    }
    pub fn target(&mut self, host: &str) -> Result<(), String> {
        validate_target(host)?;
        let kind = self.key().map_or(ProbeKind::Icmp, |k| k.kind);
        self.select_host(host.to_owned(), kind);
        Ok(())
    }
    fn select_host(&mut self, host: String, kind: ProbeKind) {
        let tcp = kind == ProbeKind::Tcp;
        let key = WindowKey {
            target: ProbeTarget {
                kind: if tcp {
                    TargetKind::TcpEndpoint
                } else {
                    TargetKind::User
                },
                host,
                port: tcp.then_some(443),
            },
            kind,
        };
        if let Some(i) = self.ensure(key) {
            self.choose(i)
        }
    }
    pub fn cycle(&mut self, protocol: bool) {
        let Some(k) = self.key().cloned() else { return };
        let n = self.streams.len();
        for step in 1..n {
            let i = (self.index + step) % n;
            let q = &self.streams[i].key;
            if if protocol {
                q.kind != k.kind && q.target.host == k.target.host
            } else {
                q.target != k.target && q.kind == k.kind
            } {
                self.choose(i);
                return;
            }
        }
        if protocol && self.replay.is_none() {
            self.select_host(
                k.target.host,
                if k.kind == ProbeKind::Tcp {
                    ProbeKind::Icmp
                } else {
                    ProbeKind::Tcp
                },
            )
        } else if self.replay.is_some() && n > 1 {
            self.choose((self.index + 1) % n)
        }
    }
    pub fn ingest(&mut self, mut s: NetworkSample) {
        if s.target.host.len() > 253 || s.target.host.chars().any(char::is_control) {
            return;
        }
        if s.outcome != ProbeOutcome::Success {
            s.rtt_ms = None
        } else if !s.rtt_ms.is_some_and(|v| v.is_finite() && v >= 0.) {
            s.rtt_ms = None;
            s.outcome = ProbeOutcome::InternalError
        }
        s.detail.clear();
        if s.addr.as_ref().is_some_and(|a| a.len() > 253) {
            s.addr = None
        }
        let Some(index) = self.ensure(WindowKey::of(&s)) else {
            return;
        };
        let rows = &mut self.streams[index].rows;
        let key = |s: &NetworkSample| (s.at_unix_ms, s.run, s.seq);
        let Err(i) = rows.binary_search_by_key(&key(&s), key) else {
            return;
        };
        let note = format!(
            "Host #{} {:?} {} {}",
            s.run.0,
            s.kind,
            s.outcome.label(),
            s.target.host
        );
        let at = s.at_unix_ms;
        rows.insert(i, s);
        if rows.len() > HISTORY {
            rows.remove(0);
        }
        self.log(at, note);
        if index == self.index {
            self.revision += 1;
            if self.pinned() && self.selected().is_none() {
                self.live();
                let key = self.key().cloned();
                self.note(key, "Pin expired")
            }
        }
    }
    pub fn phase(&mut self, base: u64, span: &super::speed::PhaseSpan) {
        if span.end_ms < span.start_ms {
            return;
        }
        let key = |(t, s): &(u64, super::speed::PhaseSpan)| (*t, s.run, s.start_ms);
        match self
            .phases
            .binary_search_by_key(&(base, span.run, span.start_ms), key)
        {
            Ok(i) => self.phases[i] = (base, span.clone()),
            Err(i) => self.phases.insert(i, (base, span.clone())),
        }
        if self.phases.len() > 256 {
            self.phases.remove(0);
        }
        self.marks.get_mut().take();
    }
    pub fn marks(&self, stale: u64) -> std::cell::Ref<'_, [CorrelationEvent]> {
        let stamp = (self.revision, self.radio.generation, stale);
        if !self
            .marks
            .borrow()
            .as_ref()
            .is_some_and(|m| m.stamp == stamp)
        {
            let entries = correlation_events(self.rows(), &self.radio, &self.phases, stale);
            *self.marks.borrow_mut() = Some(Marks { stamp, entries });
        }
        std::cell::Ref::map(self.marks.borrow(), |m| {
            m.as_ref().unwrap().entries.as_slice()
        })
    }
    pub fn replay_frame(&mut self, at: u64, data: Option<&NetworkAppendix>) {
        self.replay = Some(at.saturating_mul(1000));
        self.note(
            None,
            if data.is_some() {
                "Recorded"
            } else {
                "Not recorded"
            },
        );
        if let Some(data) = data {
            for span in &data.spans {
                if let Some(base) = data
                    .samples
                    .iter()
                    .find(|s| s.run == span.run && matches!(s.phase, MeasurePhase::SpeedTest(_)))
                    .and_then(|s| s.at_unix_ms.checked_sub(s.mono_ms))
                {
                    self.phase(base, span)
                }
            }
            for sample in &data.samples {
                self.ingest(sample.clone())
            }
        }
    }
    pub fn log(&mut self, at: u64, msg: String) {
        if self.events.len() >= 128 {
            self.events.pop_front();
        }
        self.events.push_back(format!(
            "{}  {msg}",
            crate::signal_history::local_clock_ms(at)
        ));
    }
    pub fn latest(&self) -> impl Iterator<Item = &NetworkSample> {
        self.streams.iter().filter_map(|s| s.rows.last())
    }
    pub fn used(&self) -> usize {
        slots().in_use()
    }
    pub fn active(&self) -> impl Iterator<Item = (u64, &WindowKey, u64, bool)> {
        self.jobs.iter().map(|j| {
            (
                j.id.0,
                &j.key,
                j.started.elapsed().as_secs(),
                j.stop.load(Ordering::Acquire),
            )
        })
    }
    pub fn start(&mut self) {
        let Some(key) = self.key().cloned() else {
            self.note(None, "Select a target first");
            return;
        };
        if self.preview || self.replay.is_some() || self.jobs.iter().any(|j| j.key == key) {
            return;
        }
        let Some(slot) = slots().try_acquire() else {
            self.note(Some(key), "All probe slots busy");
            return;
        };
        self.next += 1;
        let id = ProbeRunId(self.next);
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let (tx, rx) = sync_channel(4);
        let k = key.clone();
        let started = Instant::now();
        let result = std::thread::Builder::new()
            .name("network-probe".into())
            .spawn(move || {
                let _slot = slot;
                for seq in 1..=60 {
                    if flag.load(Ordering::Acquire) {
                        break;
                    }
                    let begin = Instant::now();
                    let wall = unix_ms_now();
                    let mono = started.elapsed().as_millis() as u64;
                    let host = &k.target.host;
                    let (outcome, rtt, addr) = match k.kind {
                        ProbeKind::Tcp => tcp_connect_cancel(
                            host,
                            k.target.port.unwrap_or(443),
                            Duration::from_secs(2),
                            &flag,
                        ),
                        ProbeKind::Icmp => {
                            let mut cmd = std::process::Command::new("ping");
                            cmd.args(crate::worker::ping_args(1, host))
                                .env("LC_ALL", "C");
                            let out = run_bounded(cmd, Duration::from_secs(3), &flag);
                            if let Some(reason) = out.failure_outcome() {
                                if reason == ProbeOutcome::Timeout {
                                    (ProbeOutcome::InternalError, None, None)
                                } else {
                                    (reason, None, None)
                                }
                            } else {
                                let a = parse_ping_attempts(&out.text(), 1).remove(0);
                                (a.outcome, a.rtt_ms, a.addr)
                            }
                        }
                    };
                    let sample = NetworkSample::new(
                        id,
                        seq,
                        k.target.clone(),
                        addr,
                        k.kind,
                        MeasureSource::Tui,
                        MeasurePhase::Standalone,
                        wall,
                        mono,
                        outcome,
                        rtt,
                    );
                    if flag.load(Ordering::Acquire)
                        || tx.send(sample).is_err()
                        || outcome.is_local_failure()
                        || outcome == ProbeOutcome::NotMeasured
                    {
                        break;
                    }
                    while begin.elapsed() < Duration::from_secs(1) && !flag.load(Ordering::Acquire)
                    {
                        std::thread::sleep(Duration::from_millis(20))
                    }
                }
            });
        match result {
            Ok(handle) => {
                self.jobs.push(Job {
                    id,
                    stop,
                    rx,
                    handle,
                    key: key.clone(),
                    started,
                });
                self.note(Some(key), format!("Running #{}", id.0))
            }
            Err(_) => self.note(Some(key), "Cannot start probe thread"),
        }
    }
    pub fn cancel(&mut self) {
        for job in &self.jobs {
            job.stop.store(true, Ordering::Release)
        }
        if !self.jobs.is_empty() {
            let key = self.key().cloned();
            self.note(key, "Cancelling")
        }
    }
    pub fn drain(&mut self) -> bool {
        let mut changed = false;
        for i in (0..self.jobs.len()).rev() {
            let done = self.jobs[i].handle.is_finished();
            // The probe thread sends only while its stop flag is clear, so a
            // queued sample was measured before the cancel and is kept.
            while let Ok(s) = self.jobs[i].rx.try_recv() {
                self.ingest(s);
                changed = true
            }
            if done {
                let j = self.jobs.swap_remove(i);
                let end = if j.handle.join().is_err() {
                    "Probe thread failed"
                } else if j.stop.load(Ordering::Acquire) {
                    "Cancelled"
                } else {
                    "Finished"
                };
                self.note(Some(j.key.clone()), end);
                self.log(self.now(), format!("Host #{} {}", j.id.0, self.status));
                changed = true
            }
        }
        changed
    }
}
impl Drop for NetworkView {
    fn drop(&mut self) {
        self.cancel();
        for j in self.jobs.drain(..) {
            drop(j.rx);
            let _ = j.handle.join();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn net_ui_pin_and_history() {
        let mut n = NetworkView::default();
        n.target("test.local").unwrap();
        let target = n.key().unwrap().target.clone();
        let sample = |seq: u32| {
            NetworkSample::new(
                ProbeRunId(1),
                seq,
                target.clone(),
                None,
                ProbeKind::Icmp,
                MeasureSource::Replay,
                MeasurePhase::Standalone,
                seq as u64 * 1000,
                0,
                ProbeOutcome::Success,
                Some(seq as f64),
            )
        };
        for i in [1, 3, 2, 3] {
            n.ingest(sample(i));
        }
        assert_eq!(n.rows().len(), 3);
        n.step(-1);
        n.ingest(sample(4));
        assert_eq!(n.selected().unwrap().seq, 2);
        assert_eq!(n.stats().max_ms, Some(3.));
        n.live();
        assert_eq!(n.stats().max_ms, Some(4.));
        for i in 5..=10000 {
            n.ingest(sample(i));
        }
        assert_eq!(n.rows().len(), HISTORY);
        n.replay_frame(10000, None);
        n.start();
        assert_eq!(n.active().count(), 0);
    }
    #[test]
    fn net_ui_manual_tcp_cancel() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let mut n = NetworkView::default();
        n.target("127.0.0.1").unwrap();
        n.cycle(true);
        n.streams[n.index].key.target.port = Some(listener.local_addr().unwrap().port());
        n.start();
        n.start();
        assert_eq!(n.active().count(), 1);
        let t = Instant::now();
        while n.rows().is_empty() && t.elapsed() < Duration::from_secs(3) {
            n.drain();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(n.selected().unwrap().outcome, ProbeOutcome::Success);
        n.cancel();
        while !n.jobs.is_empty() && t.elapsed() < Duration::from_secs(4) {
            n.drain();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(n.status, "Cancelled");
        assert_eq!(n.rows().len(), 1);
    }

    #[test]
    fn net_ui_cancel_keeps_a_sample_sent_before_it() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let mut n = NetworkView::default();
        n.target("127.0.0.1").unwrap();
        n.cycle(true);
        n.streams[n.index].key.target.port = Some(listener.local_addr().unwrap().port());
        n.start();
        std::thread::sleep(Duration::from_millis(500));
        n.cancel();
        let t = Instant::now();
        while !n.jobs.is_empty() && t.elapsed() < Duration::from_secs(4) {
            n.drain();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(n.status, "Cancelled");
        assert_eq!(n.rows().len(), 1);
    }
}
