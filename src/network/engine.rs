//! Probe jobs: one thread per job, a fixed cadence, and delivery that never
//! makes the probe wait for the UI.
//!
//! A probe must not block on the UI: a blocked send would delay the next
//! attempt, and the history would show a gap that is not on the network.
//! Delivery is non-blocking: what the queue cannot take waits in a bounded
//! pending list, and what that list cannot take is counted in
//! [`DeliveryStats::dropped`], which the Latency page prints beside the
//! attempt counts.
use super::{
    probe::*, stats::WindowKey, MeasurePhase, MeasureSource, NetworkSample, ProbeKind,
    ProbeOutcome, ProbeRunId,
};
use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        mpsc::{sync_channel, Receiver, SyncSender, TrySendError},
        Arc,
    },
    time::{Duration, Instant},
};

/// Queue capacity and pending-list capacity, each. A UI that misses this many
/// attempts in a row loses the newest ones, counted.
pub const PENDING_CAP: usize = 256;
/// Attempts in one manual run.
pub const ATTEMPTS: u32 = 60;
/// How long the end of a run keeps retrying delivery of what is still pending.
const FLUSH_FOR: Duration = Duration::from_secs(2);
const FLUSH_STEP: Duration = Duration::from_millis(20);

/// How a run measures. Manual is the default; the other two start only on
/// an explicit Enter and stop on `x`, and nothing restarts them after the
/// app restarts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum MeasureMode {
    #[default]
    Manual,
    /// One attempt every `PERIODIC_SECS`, up to `PERIODIC_ATTEMPTS`.
    Periodic,
    /// One attempt a second until stopped.
    Continuous,
}

/// Seconds between two periodic attempts.
pub const PERIODIC_SECS: u64 = 300;
/// Periodic attempts in one run: `PERIODIC_SECS * PERIODIC_ATTEMPTS` of
/// measuring, a day. A pause for a speed test does not count against it.
pub const PERIODIC_ATTEMPTS: u32 = 288;
/// Continuous jobs that may run at once.
pub const MAX_CONTINUOUS: usize = 2;

impl MeasureMode {
    pub fn label(self) -> &'static str {
        match self {
            MeasureMode::Manual => "manual",
            MeasureMode::Periodic => "periodic",
            MeasureMode::Continuous => "continuous",
        }
    }
    pub fn next(self) -> MeasureMode {
        match self {
            MeasureMode::Manual => MeasureMode::Periodic,
            MeasureMode::Periodic => MeasureMode::Continuous,
            MeasureMode::Continuous => MeasureMode::Manual,
        }
    }
    pub fn attempts(self) -> u32 {
        match self {
            MeasureMode::Manual => ATTEMPTS,
            MeasureMode::Periodic => PERIODIC_ATTEMPTS,
            MeasureMode::Continuous => u32::MAX,
        }
    }
    pub fn interval(self) -> Duration {
        match self {
            MeasureMode::Periodic => Duration::from_secs(PERIODIC_SECS),
            _ => Duration::from_secs(1),
        }
    }
    /// Periodic and continuous runs monitor; a manual run measures once.
    pub fn monitors(self) -> bool {
        self != MeasureMode::Manual
    }
}

/// Delivery counters of one job, shared between its thread and the UI.
#[derive(Debug, Default)]
pub struct DeliveryStats {
    pub sent: AtomicU64,
    /// Attempts the run has not made yet, written by the probe thread.
    pub left: std::sync::atomic::AtomicU32,
    /// Samples measured but never delivered: local loss, not packet loss.
    pub dropped: AtomicU64,
    pub peak_pending: AtomicUsize,
}

/// How a job ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobEnd {
    Completed,
    Cancelled,
    /// The thread panicked, or the last attempt could not run on this host.
    Failed,
}

enum Flush {
    Done,
    Full,
    Closed,
}

fn flush(
    pending: &mut VecDeque<NetworkSample>,
    tx: &SyncSender<NetworkSample>,
    stats: &DeliveryStats,
) -> Flush {
    while let Some(s) = pending.pop_front() {
        match tx.try_send(s) {
            Ok(()) => {
                stats.sent.fetch_add(1, Ordering::Relaxed);
            }
            Err(TrySendError::Full(s)) => {
                pending.push_front(s);
                return Flush::Full;
            }
            Err(TrySendError::Disconnected(_)) => return Flush::Closed,
        }
    }
    Flush::Done
}

/// Local failures in a row that end a monitoring run: one transient tool
/// error must not end a day of periodic attempts, a missing tool must.
pub const MONITOR_FAILURES: u32 = 3;

/// Run `attempts` measurements `interval` apart and deliver each sample
/// without blocking, ending after `tolerate` local failures in a row. A
/// sample measured after `stop` was raised is not sent; one measured before
/// it is.
pub fn run_tolerant(
    attempts: u32,
    interval: Duration,
    tolerate: u32,
    mut measure: impl FnMut(u32) -> NetworkSample,
    tx: &SyncSender<NetworkSample>,
    stop: &AtomicBool,
    stats: &DeliveryStats,
) {
    let mut failures = 0u32;
    let mut pending: VecDeque<NetworkSample> = VecDeque::new();
    stats.left.store(attempts, Ordering::Release);
    for seq in 1..=attempts {
        if stop.load(Ordering::Acquire) {
            break;
        }
        let begin = Instant::now();
        let sample = measure(seq);
        if stop.load(Ordering::Acquire) {
            break;
        }
        // An attempt counts once its sample is kept; one a stop discarded
        // above is not spent.
        stats.left.store(attempts - seq, Ordering::Release);
        if sample.outcome.is_local_failure() || sample.outcome == ProbeOutcome::NotMeasured {
            failures += 1;
        } else {
            failures = 0;
        }
        let last = failures >= tolerate.max(1);
        if pending.len() >= PENDING_CAP {
            stats.dropped.fetch_add(1, Ordering::Relaxed);
        } else {
            pending.push_back(sample);
            stats
                .peak_pending
                .fetch_max(pending.len(), Ordering::Relaxed);
        }
        if let Flush::Closed = flush(&mut pending, tx, stats) {
            return;
        }
        if last {
            break;
        }
        while seq < attempts && begin.elapsed() < interval && !stop.load(Ordering::Acquire) {
            std::thread::sleep(FLUSH_STEP.min(interval))
        }
    }
    let end = Instant::now();
    loop {
        match flush(&mut pending, tx, stats) {
            Flush::Done | Flush::Closed => return,
            Flush::Full if end.elapsed() >= FLUSH_FOR => {
                stats
                    .dropped
                    .fetch_add(pending.len() as u64, Ordering::Relaxed);
                return;
            }
            Flush::Full => std::thread::sleep(FLUSH_STEP),
        }
    }
}

/// One attempt of the real probe for `key`.
fn probe_once(
    key: &WindowKey,
    id: ProbeRunId,
    seq: u32,
    started: Instant,
    flag: &AtomicBool,
) -> NetworkSample {
    let wall = super::unix_ms_now();
    let mono = started.elapsed().as_millis() as u64;
    let host = &key.target.host;
    let (outcome, rtt, addr) = match key.kind {
        ProbeKind::Tcp => tcp_connect_cancel(
            host,
            key.target.port.unwrap_or(443),
            Duration::from_secs(2),
            flag,
        ),
        ProbeKind::Icmp => {
            let mut cmd = std::process::Command::new("ping");
            cmd.args(crate::worker::ping_args(1, host))
                .env("LC_ALL", "C");
            let out = run_bounded(cmd, Duration::from_secs(3), flag);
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
    NetworkSample::new(
        id,
        seq,
        key.target.clone(),
        addr,
        key.kind,
        MeasureSource::Tui,
        MeasurePhase::Standalone,
        wall,
        mono,
        outcome,
        rtt,
    )
}

pub(crate) struct Job {
    pub id: ProbeRunId,
    pub stop: Arc<AtomicBool>,
    rx: Receiver<NetworkSample>,
    handle: std::thread::JoinHandle<()>,
    pub key: WindowKey,
    pub started: Instant,
    pub stats: Arc<DeliveryStats>,
    pub mode: MeasureMode,
    local_failure: bool,
}

/// A finished job, as `drain` reports it.
#[derive(Debug, Clone)]
pub struct Finished {
    pub id: ProbeRunId,
    pub key: WindowKey,
    pub mode: MeasureMode,
    /// Attempts the run had left when its thread exited.
    pub left: u32,
    pub end: JobEnd,
    pub dropped: u64,
}

/// The running probe jobs. The probe pool (`PROBE_SLOTS`) bounds them.
#[derive(Default)]
pub struct MeasureEngine {
    pub(crate) jobs: Vec<Job>,
    next: u64,
}

impl MeasureEngine {
    pub fn len(&self) -> usize {
        self.jobs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.jobs.is_empty()
    }

    pub fn keys(&self) -> Vec<WindowKey> {
        self.jobs.iter().map(|j| j.key.clone()).collect()
    }

    pub fn running(&self, key: &WindowKey) -> Option<ProbeRunId> {
        self.jobs.iter().find(|j| &j.key == key).map(|j| j.id)
    }

    /// Samples dropped so far by the running jobs of `key`.
    pub fn dropped(&self, key: &WindowKey) -> u64 {
        self.jobs
            .iter()
            .filter(|j| &j.key == key)
            .map(|j| j.stats.dropped.load(Ordering::Relaxed))
            .sum()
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

    /// Start a manual run for `key` on a slot from `pool`.
    pub fn start(&mut self, key: WindowKey, pool: &ProbeSupervisor) -> Result<ProbeRunId, String> {
        self.start_mode(key, pool, MeasureMode::Manual)
    }

    /// Running periodic and continuous jobs.
    pub fn monitoring(&self) -> usize {
        self.jobs.iter().filter(|j| j.mode.monitors()).count()
    }

    /// The mode of the running job on `key`.
    pub fn mode_of(&self, key: &WindowKey) -> Option<MeasureMode> {
        self.jobs.iter().find(|j| &j.key == key).map(|j| j.mode)
    }

    /// Start a run in `mode`. Monitoring jobs hold a slot for their whole
    /// run, so they may take all slots but two. At most `MAX_CONTINUOUS`
    /// continuous jobs run at once.
    pub fn start_mode(
        &mut self,
        key: WindowKey,
        pool: &ProbeSupervisor,
        mode: MeasureMode,
    ) -> Result<ProbeRunId, String> {
        self.start_budget(key, pool, mode, mode.attempts())
    }

    /// Why a run of `mode` would be refused now, read before anything is
    /// stored or selected so a refused start changes nothing.
    pub fn refusal(&self, pool: &ProbeSupervisor, mode: MeasureMode) -> Option<String> {
        if mode == MeasureMode::Continuous
            && self.jobs.iter().filter(|j| j.mode == mode).count() >= MAX_CONTINUOUS
        {
            return Some(format!("At most {MAX_CONTINUOUS} continuous streams"));
        }
        // Two slots stay free: one for a manual run, one for the router
        // ping (`p`), which draws on the same pool.
        if mode.monitors()
            && self.jobs.iter().filter(|j| j.mode.monitors()).count() + 2
                >= crate::network::probe::PROBE_SLOTS
        {
            return Some("Two probe slots stay free for manual runs and p".into());
        }
        if !pool.has_room() {
            return Some("All probe slots busy".into());
        }
        None
    }

    /// `start_mode` with a budget of `attempts`: a run resumed after a pause
    /// carries what its first part left.
    pub fn start_budget(
        &mut self,
        key: WindowKey,
        pool: &ProbeSupervisor,
        mode: MeasureMode,
        attempts: u32,
    ) -> Result<ProbeRunId, String> {
        if let Some(why) = self.refusal(pool, mode) {
            return Err(why);
        }
        let slot = pool
            .try_acquire()
            .ok_or_else(|| "All probe slots busy".to_string())?;
        self.next += 1;
        let id = ProbeRunId(self.next);
        let stop = Arc::new(AtomicBool::new(false));
        let stats = Arc::new(DeliveryStats::default());
        let (tx, rx) = sync_channel(PENDING_CAP);
        let (flag, k, st) = (stop.clone(), key.clone(), stats.clone());
        let started = Instant::now();
        let handle = std::thread::Builder::new()
            .name("network-probe".into())
            .spawn(move || {
                let _slot = slot;
                run_tolerant(
                    attempts,
                    mode.interval(),
                    if mode.monitors() { MONITOR_FAILURES } else { 1 },
                    |seq| probe_once(&k, id, seq, started, &flag),
                    &tx,
                    &flag,
                    &st,
                )
            })
            .map_err(|_| "Cannot start probe thread".to_string())?;
        self.jobs.push(Job {
            id,
            stop,
            rx,
            handle,
            key,
            started,
            stats,
            mode,
            local_failure: false,
        });
        Ok(id)
    }

    /// Raise the stop flag of the job on `key`.
    pub fn stop(&self, key: &WindowKey) {
        for job in self.jobs.iter().filter(|j| &j.key == key) {
            job.stop.store(true, Ordering::Release)
        }
    }

    pub fn cancel(&self) {
        for job in &self.jobs {
            job.stop.store(true, Ordering::Release)
        }
    }

    /// Hand every delivered sample to `sink` and collect the jobs that ended.
    pub fn drain(&mut self, mut sink: impl FnMut(NetworkSample)) -> Vec<Finished> {
        let mut done = Vec::new();
        for i in (0..self.jobs.len()).rev() {
            let finished = self.jobs[i].handle.is_finished();
            while let Ok(s) = self.jobs[i].rx.try_recv() {
                self.jobs[i].local_failure = s.outcome.is_local_failure();
                sink(s);
            }
            if finished {
                let j = self.jobs.swap_remove(i);
                let panicked = j.handle.join().is_err();
                // The user's stop outranks a local failure the run met on
                // its way out.
                let end = if panicked {
                    JobEnd::Failed
                } else if j.stop.load(Ordering::Acquire) {
                    JobEnd::Cancelled
                } else if j.local_failure {
                    JobEnd::Failed
                } else {
                    JobEnd::Completed
                };
                done.push(Finished {
                    id: j.id,
                    key: j.key,
                    mode: j.mode,
                    left: j.stats.left.load(Ordering::Acquire),
                    end,
                    dropped: j.stats.dropped.load(Ordering::Relaxed),
                });
            }
        }
        done
    }

    /// Stop every job and wait for its thread: the receiver goes first, so a
    /// thread still delivering sees the closed queue and returns.
    pub fn shutdown(&mut self) {
        self.cancel();
        for j in self.jobs.drain(..) {
            drop(j.rx);
            let _ = j.handle.join();
        }
    }
}

impl Drop for MeasureEngine {
    fn drop(&mut self) {
        self.shutdown()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::network::probe::ProbeSupervisor;
    use crate::network::{ProbeTarget, TargetKind};

    fn sample(seq: u32) -> NetworkSample {
        NetworkSample::new(
            ProbeRunId(1),
            seq,
            ProbeTarget {
                kind: TargetKind::User,
                host: "192.0.2.1".into(),
                port: None,
            },
            None,
            ProbeKind::Icmp,
            MeasureSource::Tui,
            MeasurePhase::Standalone,
            super::super::unix_ms_now(),
            0,
            ProbeOutcome::Success,
            Some(1.0),
        )
    }

    #[test]
    fn a_consumer_that_does_not_read_never_delays_an_attempt() {
        let (tx, rx) = sync_channel(4);
        let (stop, stats) = (AtomicBool::new(false), DeliveryStats::default());
        let mut taken = Vec::new();
        let t = Instant::now();
        std::thread::scope(|s| {
            let h = s.spawn(|| {
                let mut at = Vec::new();
                run_tolerant(
                    20,
                    Duration::from_millis(5),
                    1,
                    |seq| {
                        at.push(t.elapsed());
                        sample(seq)
                    },
                    &tx,
                    &stop,
                    &stats,
                );
                at
            });
            // Read nothing until every attempt was taken.
            while t.elapsed() < Duration::from_millis(400) {
                std::thread::sleep(Duration::from_millis(10));
            }
            while let Ok(s) = rx.recv_timeout(Duration::from_millis(500)) {
                taken.push(s.seq);
            }
            let at = h.join().unwrap();
            let span = at[19] - at[0];
            assert!(
                span < Duration::from_secs(2),
                "attempts spread over {span:?}"
            );
        });
        assert_eq!(taken, (1..=20).collect::<Vec<_>>());
        assert_eq!(stats.dropped.load(Ordering::Relaxed), 0);
        assert_eq!(stats.sent.load(Ordering::Relaxed), 20);
        assert!(stats.peak_pending.load(Ordering::Relaxed) >= 16);
    }

    #[test]
    fn an_overflow_is_counted_exactly() {
        let (tx, rx) = sync_channel(1);
        let (stop, stats) = (AtomicBool::new(false), DeliveryStats::default());
        let n = (PENDING_CAP + 1 + 7) as u32;
        let t = Instant::now();
        run_tolerant(n, Duration::ZERO, 1, sample, &tx, &stop, &stats);
        // One in the queue, PENDING_CAP pending that the flush could not
        // place, and the rest that found the pending list full.
        assert!(t.elapsed() >= FLUSH_FOR);
        assert_eq!(rx.try_iter().count(), 1);
        assert_eq!(stats.sent.load(Ordering::Relaxed), 1);
        assert_eq!(
            stats.dropped.load(Ordering::Relaxed),
            (PENDING_CAP + 7) as u64
        );
    }

    #[test]
    fn cancel_and_a_closed_receiver_end_the_run() {
        let (tx, rx) = sync_channel(1);
        let stats = DeliveryStats::default();
        let stop = AtomicBool::new(false);
        let t = Instant::now();
        std::thread::scope(|s| {
            s.spawn(|| {
                std::thread::sleep(Duration::from_millis(100));
                stop.store(true, Ordering::Release)
            });
            run_tolerant(
                1000,
                Duration::from_millis(50),
                1,
                sample,
                &tx,
                &stop,
                &stats,
            );
        });
        assert!(t.elapsed() < Duration::from_secs(3), "{:?}", t.elapsed());
        drop(rx);
        let t = Instant::now();
        let stop = AtomicBool::new(false);
        run_tolerant(
            1000,
            Duration::from_millis(1),
            1,
            sample,
            &tx,
            &stop,
            &stats,
        );
        assert!(t.elapsed() < Duration::from_millis(500));
    }

    #[test]
    fn monitoring_limits_leave_manual_room_and_cap_continuous() {
        use crate::network::{ProbeTarget, TargetKind};
        let pool = ProbeSupervisor::new(crate::network::probe::PROBE_SLOTS);
        // Loopback ports only: closed ports refuse at once and nothing
        // leaves this host.
        let key = |h: &str| WindowKey {
            target: ProbeTarget {
                kind: TargetKind::User,
                host: "127.0.0.1".into(),
                port: Some(9 + h.rsplit('.').next().unwrap().parse::<u16>().unwrap()),
            },
            kind: ProbeKind::Tcp,
        };
        assert_eq!(MeasureMode::default(), MeasureMode::Manual);
        assert_eq!(MeasureMode::Manual.attempts(), 60);
        assert_eq!(MeasureMode::Periodic.interval(), Duration::from_secs(300));
        let mut e = MeasureEngine::default();
        e.start_mode(key("192.0.2.1"), &pool, MeasureMode::Continuous)
            .unwrap();
        e.start_mode(key("192.0.2.2"), &pool, MeasureMode::Continuous)
            .unwrap();
        let third = e.start_mode(key("192.0.2.3"), &pool, MeasureMode::Continuous);
        assert!(third.unwrap_err().contains("At most 2"));
        let periodic = e.start_mode(key("192.0.2.4"), &pool, MeasureMode::Periodic);
        assert!(
            periodic.unwrap_err().contains("manual"),
            "two slots are kept"
        );
        let manual = e.start(key("192.0.2.6"), &pool).unwrap();
        assert_eq!(e.mode_of(&key("192.0.2.6")), Some(MeasureMode::Manual));
        assert!(manual.0 > 2 && manual.0 < crate::network::SPEED_RUN_BASE);
        e.start(key("192.0.2.7"), &pool).unwrap();
        e.shutdown();
        assert!(e.is_empty());
        assert_eq!(pool.in_use(), 0, "every slot came back");
    }

    #[test]
    fn periodic_budget_survives_a_pause() {
        assert_eq!(
            PERIODIC_SECS * u64::from(PERIODIC_ATTEMPTS),
            86_400,
            "a day"
        );
        for (k, want) in [(0u32, 288u32), (1, 287), (200, 88), (287, 1)] {
            let (tx, _rx) = sync_channel(PENDING_CAP);
            let (stop, stats) = (AtomicBool::new(false), DeliveryStats::default());
            let mut made = 0;
            run_tolerant(
                PERIODIC_ATTEMPTS,
                Duration::ZERO,
                MONITOR_FAILURES,
                |seq| {
                    // The pause lands after attempt k: the stop is seen
                    // before the next attempt starts.
                    if seq > k {
                        stop.store(true, Ordering::Release);
                    } else {
                        made += 1;
                    }
                    sample(seq)
                },
                &tx,
                &stop,
                &stats,
            );
            assert_eq!(made, k);
            assert_eq!(stats.left.load(Ordering::Acquire), want, "after {k}");
        }
    }

    #[test]
    fn a_cancel_after_a_local_failure_reads_as_cancelled() {
        let pool = ProbeSupervisor::new(4);
        let key = WindowKey {
            target: ProbeTarget {
                kind: TargetKind::Router,
                host: "127.0.0.1".into(),
                port: Some(1),
            },
            kind: ProbeKind::Tcp,
        };
        let mut e = MeasureEngine::default();
        e.start_mode(key, &pool, MeasureMode::Continuous).unwrap();
        e.jobs[0].local_failure = true;
        e.cancel();
        let t = Instant::now();
        let mut ends = Vec::new();
        while ends.is_empty() && t.elapsed() < Duration::from_secs(10) {
            ends = e.drain(|_| {});
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(ends.first().map(|f| f.end), Some(JobEnd::Cancelled));
    }

    #[test]
    fn a_monitoring_run_survives_one_local_failure_and_stops_at_three() {
        let (tx, rx) = sync_channel(64);
        let (stop, stats) = (AtomicBool::new(false), DeliveryStats::default());
        let bad = [2u32, 5, 6, 7, 8];
        run_tolerant(
            20,
            Duration::ZERO,
            MONITOR_FAILURES,
            |seq| {
                let mut s = sample(seq);
                if bad.contains(&seq) {
                    s.outcome = ProbeOutcome::InternalError;
                    s.rtt_ms = None;
                }
                s
            },
            &tx,
            &stop,
            &stats,
        );
        let got: Vec<_> = rx.try_iter().map(|s| s.seq).collect();
        assert_eq!(
            got,
            vec![1, 2, 3, 4, 5, 6, 7],
            "2 is survived, 5 to 7 end it"
        );
    }

    #[test]
    fn a_local_failure_ends_the_run_after_its_sample() {
        let (tx, rx) = sync_channel(8);
        let (stop, stats) = (AtomicBool::new(false), DeliveryStats::default());
        run_tolerant(
            5,
            Duration::ZERO,
            1,
            |seq| {
                let mut s = sample(seq);
                if seq == 2 {
                    s.outcome = ProbeOutcome::ToolUnavailable;
                    s.rtt_ms = None;
                }
                s
            },
            &tx,
            &stop,
            &stats,
        );
        let got: Vec<_> = rx.try_iter().map(|s| s.seq).collect();
        assert_eq!(got, vec![1, 2]);
    }
}
