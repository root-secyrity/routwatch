//! The router thread: one serialized session, one queue, no shared mutable state.
//!
//! The UI thread never blocks on the network - it drains events with `try_recv`
//! and keeps drawing at its own tick, so a hung request can only make the data
//! old (which the header reports as `stale`), never freeze the interface.

use crate::app::SessionState;
use crate::config::Config;
use crate::error::ApiError;
use crate::headless;
use crate::model::Snapshot;
use crate::router::bands::BandPayload;
use crate::router::HuaweiClient;
use crate::write::{
    apply_bands_with, apply_dns, apply_wifi, renew_ip, run_delete, run_mark_read, RenewOutcome,
    VerifyLimits, WriteIntent, WriteState,
};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Debug)]
pub enum Cmd {
    Refresh,
    Pause(bool),
    /// Change the poll interval without respawning the worker: the loop's wait
    /// is recomputed from this value, so `[`/`]` take effect on the next tick.
    SetInterval(u64),
    /// Ask the worker to finish: it logs out, acknowledges, then exits. The UI
    /// waits on the acknowledgement so the session is closed before the
    /// process ends (a bare `break` left the router with an open session).
    Stop(SyncSender<()>),
    /// Write path: the payload plus the intent it belongs to (for the UI).
    ApplyBands {
        payload: BandPayload,
        intent: WriteIntent,
        /// Send the write even when the device already reports the target mask.
        /// The revert needs it: by the time its review is confirmed the apply it
        /// undoes has landed, so the device matches the payload it must be sent.
        force: bool,
    },
    ApplyDns {
        primary: String,
        secondary: String,
        reset: bool,
        intent: WriteIntent,
    },
    /// Ask the network for a new address: the data connection goes off and comes
    /// back on, and the device is watched for the address it reports.
    Renew {
        intent: WriteIntent,
    },
    /// One radio on or off, verified by reading the radio list back.
    ApplyWifi {
        index: String,
        on: bool,
        intent: WriteIntent,
    },
    /// Local `ping` - never HTTP, runs on its own short-lived thread in one
    /// of `network::probe::PROBE_SLOTS`. The id names the run the answer
    /// belongs to.
    Ping(crate::network::ProbeRunId, String),
    /// A throughput test through this host: the config, the ping host, its run
    /// id, and the flag `Esc` sets. Runs on its own thread, never on the router
    /// thread.
    SpeedTest(crate::config::Speedtest, String, u64, Arc<AtomicBool>),
    /// Lazily fetch PIN / mobile-data / SMS inbox for the SMS and Device tabs.
    Extras,
    /// Restart the router. Only sent after a typed confirmation.
    Restart,
    /// Write a full JSON dump to this path.
    Dump(std::path::PathBuf),
    /// One SMS write: delete the planned indexes, or mark one read. Every step
    /// runs through the same gate the band writes use, and the result is a
    /// report read back from the device, never the POST answer alone.
    SmsOp(crate::app::SmsPlan),
    /// Read one page of the inbox and hand it to the tab that asked for it.
    SmsList(u32),
}

/// Whether a command changes the device. The worker refuses every `Write`
/// when the session was started without `--allow-write`, whatever key or path
/// produced it, so a gate missed in the UI still sends nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WritePolicy {
    Read,
    Write,
}

/// The policy of each command. The match names every variant and the lint
/// forbids a catch-all arm, so a new command does not compile until someone
/// decides whether it writes.
#[deny(clippy::wildcard_enum_match_arm)]
pub fn write_policy(cmd: &Cmd) -> WritePolicy {
    match cmd {
        Cmd::ApplyBands { .. }
        | Cmd::ApplyDns { .. }
        | Cmd::Renew { .. }
        | Cmd::ApplyWifi { .. }
        | Cmd::Restart
        | Cmd::SmsOp(_) => WritePolicy::Write,
        Cmd::Refresh
        | Cmd::Pause(_)
        | Cmd::SetInterval(_)
        | Cmd::Stop(_)
        | Cmd::Ping(..)
        | Cmd::SpeedTest(..)
        | Cmd::Extras
        | Cmd::Dump(_)
        | Cmd::SmsList(_) => WritePolicy::Read,
    }
}

/// The text both gates answer with, so the UI and the worker say one thing.
pub const WRITES_OFF: &str = "writes are off: start with --allow-write";

/// The answer to a write the session may not make: a failed write for the
/// commands that carry an intent, an error line for `Restart` and `SmsOp`,
/// which carry no intent to echo back. A read never reaches it; the match
/// still names every command so a new write cannot compile without its text.
#[deny(clippy::wildcard_enum_match_arm)]
fn refuse_write(cmd: Cmd, ev_tx: &Sender<Ev>) {
    let ev = match cmd {
        Cmd::ApplyBands { intent, .. }
        | Cmd::ApplyDns { intent, .. }
        | Cmd::Renew { intent }
        | Cmd::ApplyWifi { intent, .. } => Ev::Write(WriteState::Failed {
            intent,
            err: WRITES_OFF.into(),
        }),
        Cmd::Restart => Ev::Error(format!("restart refused: {WRITES_OFF}")),
        Cmd::SmsOp(_) => Ev::Error(format!("sms not changed: {WRITES_OFF}")),
        Cmd::Refresh
        | Cmd::Pause(_)
        | Cmd::SetInterval(_)
        | Cmd::Stop(_)
        | Cmd::Ping(..)
        | Cmd::SpeedTest(..)
        | Cmd::Extras
        | Cmd::Dump(_)
        | Cmd::SmsList(_) => Ev::Error(format!("read refused: {WRITES_OFF}")),
    };
    let _ = ev_tx.send(ev);
}

#[derive(Debug)]
pub enum Ev {
    Snapshot {
        snap: Box<Snapshot>,
        poll_ms: u128,
        /// When each tier last answered. The stage a tier is in, not the age of
        /// the frame: a clients tick that took 2.3 s must not make the signal
        /// value look fresh.
        stamps: TierStamp,
    },
    Session(SessionState),
    Error(String),
    /// Intermediate and final write states (Pending → Verifying → Success/Failed).
    Write(WriteState),
    Ping(crate::network::ProbeRunId, PingOutcome),
    /// Intermediate throughput while a test runs, tagged with its run id.
    SpeedProgress(u64, crate::speedtest::SpeedProgress),
    /// The finished test, or the reason it stopped.
    SpeedDone(u64, Result<Box<SpeedRun>, String>),
    /// PIN / mobile-data / inbox, fetched on demand.
    Extras(Box<crate::model::DeviceExtras>),
    /// One endpoint read inside the current scan: what the header shows.
    Phase {
        phase: crate::headless::Phase,
        state: crate::headless::PhaseState,
    },
    /// One-line message for the status bar (dump written, restart accepted…).
    Notice(String),
    /// What an SMS write actually did, after the read-back.
    SmsReport(Box<crate::write::SmsReport>),
    /// One inbox page: the rows, the total when the device answered it, and why
    /// the page could not be read.
    SmsPage {
        page: u32,
        messages: Vec<crate::model::SmsMessage>,
        total: Option<u32>,
        error: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct PingOutcome {
    pub host: String,
    pub sent: u32,
    pub received: u32,
    pub loss_pct: u32,
    pub avg_ms: Option<f64>,
    pub ok: bool,
    pub detail: String,
}

/// Parse `ping -c N` output without guessing: counts from the summary lines.
pub fn parse_ping(host: &str, output: &str) -> PingOutcome {
    let mut sent = 0u32;
    let mut received = 0u32;
    let mut loss_pct = 100u32;
    let mut avg_ms = None;

    for line in output.lines() {
        let l = line.trim();
        if l.contains("packets transmitted") {
            let nums: Vec<u32> = l
                .split(|c: char| !c.is_ascii_digit())
                .filter(|t| !t.is_empty())
                .filter_map(|t| t.parse().ok())
                .collect();
            if nums.len() >= 2 {
                sent = nums[0];
                received = nums[1];
            }
            if let Some(p) = l.split('%').next().and_then(|head| {
                head.split(|c: char| !c.is_ascii_digit())
                    .next_back()
                    .and_then(|n| n.parse::<u32>().ok())
            }) {
                loss_pct = p;
            }
        }
        if l.starts_with("rtt ") || l.starts_with("round-trip") {
            if let Some(vals) = l.split('=').nth(1) {
                avg_ms = vals
                    .trim()
                    .split('/')
                    .nth(1)
                    .and_then(|v| v.trim().parse::<f64>().ok());
            }
        }
    }

    PingOutcome {
        host: host.to_string(),
        sent,
        received,
        loss_pct,
        avg_ms,
        ok: received > 0,
        detail: if received > 0 {
            format!("{received}/{sent} replies · {loss_pct}% loss")
        } else {
            format!("no reply ({loss_pct}% loss)")
        },
    }
}

/// Arguments for the system `ping`.
///
/// `-c N` + `-W <seconds>` is the spelling shared by iputils (Arch, Fedora,
/// Debian, Ubuntu) and BusyBox (Alpine): busybox has no millisecond timer, and
/// `-W 2` means two seconds on every Linux distribution routwatch targets.
/// (BSD/macOS `-W` is milliseconds - out of scope, `docs/platforms.md` lists the
/// platforms this is built and tested on.)
pub fn ping_args(count: u32, host: &str) -> Vec<String> {
    vec![
        "-c".to_string(),
        count.to_string(),
        "-W".to_string(),
        "2".to_string(),
        host.to_string(),
    ]
}

/// A ping that could not run: nothing was sent, so nothing was lost.
fn ping_refused(host: &str, detail: String) -> PingOutcome {
    PingOutcome {
        host: host.to_string(),
        sent: 0,
        received: 0,
        loss_pct: 100,
        avg_ms: None,
        ok: false,
        detail,
    }
}

/// Echoes one TUI ping sends.
const PING_ECHOES: u32 = 3;

/// Every echo at its `-W 2` wait plus slack for the tool to start and print;
/// past it the process is killed and reaped.
const PING_DEADLINE: Duration = Duration::from_secs(PING_ECHOES as u64 * 2 + 4);

/// Run the real ping binary off the UI thread in a supervisor slot and report
/// one event tagged with its run. A full supervisor answers at once instead of
/// starting another process.
fn spawn_ping(
    run: crate::network::ProbeRunId,
    host: String,
    ev_tx: Sender<Ev>,
    probes: &crate::network::probe::ProbeSupervisor,
) {
    if let Err(e) = crate::network::probe::validate_target(&host) {
        let _ = ev_tx.send(Ev::Ping(run, ping_refused(&host, e)));
        return;
    }
    let Some(slot) = probes.try_acquire() else {
        let detail = format!(
            "{} probes already running; try again when one ends",
            crate::network::probe::PROBE_SLOTS
        );
        let _ = ev_tx.send(Ev::Ping(run, ping_refused(&host, detail)));
        return;
    };
    let failed = (ev_tx.clone(), host.clone());
    let spawned = std::thread::Builder::new()
        .name("routwatch-ping".into())
        .spawn(move || {
            let _slot = slot;
            let mut cmd = std::process::Command::new("ping");
            cmd.args(ping_args(PING_ECHOES, &host)).env("LC_ALL", "C");
            let out =
                crate::network::probe::run_bounded(cmd, PING_DEADLINE, &AtomicBool::new(false));
            let outcome = match (&out.spawn_error, out.ended) {
                (Some(e), _) => ping_refused(&host, format!("cannot run ping: {e}")),
                (None, crate::network::ProbeState::TimedOut) => ping_refused(
                    &host,
                    format!("ping did not finish in {} s", PING_DEADLINE.as_secs()),
                ),
                (None, _) => {
                    let mut outcome = parse_ping(&host, &out.text());
                    match out.status {
                        Some(s) if !s.success() && outcome.received == 0 => {
                            outcome.ok = false;
                            outcome.detail = format!("no reply ({s})");
                        }
                        _ => {}
                    }
                    outcome
                }
            };
            let _ = ev_tx.send(Ev::Ping(run, outcome));
        });
    if spawned.is_err() {
        let (tx, host) = failed;
        let detail = "cannot start the ping thread".to_string();
        let _ = tx.send(Ev::Ping(run, ping_refused(&host, detail)));
    }
}

/// One measured run: the transfer, its two pings and its wall time.
#[derive(Debug, Clone)]
pub struct SpeedRun {
    pub result: crate::speedtest::SpeedResult,
    pub elapsed: Duration,
    pub pings: crate::history::Pings,
}

/// What the speed thread knows and `Ev` cannot carry without changing its
/// public shape: when each progress tick was measured, and every latency
/// attempt of the run. Both are filed by run id and read once by the UI.
/// Bounded: the oldest entries go first.
struct SpeedBook {
    clocks: std::collections::VecDeque<(u64, crate::speedtest::Phase, u64, u64)>,
    samples: std::collections::VecDeque<(u64, Vec<crate::network::NetworkSample>)>,
}

static SPEED_BOOK: std::sync::Mutex<SpeedBook> = std::sync::Mutex::new(SpeedBook {
    clocks: std::collections::VecDeque::new(),
    samples: std::collections::VecDeque::new(),
});
/// Progress ticks kept: a run emits at most one per 250 ms, so this covers
/// the longest test the config allows several times over.
const SPEED_CLOCKS: usize = 1024;
const SPEED_RUNS: usize = 4;

fn book() -> std::sync::MutexGuard<'static, SpeedBook> {
    SPEED_BOOK.lock().unwrap_or_else(|e| e.into_inner())
}

/// Files the producer time of one progress tick, in ms since the run began.
pub(crate) fn stamp_progress(run: u64, p: &crate::speedtest::SpeedProgress, ms: u64) {
    let mut b = book();
    if b.clocks.len() >= SPEED_CLOCKS {
        b.clocks.pop_front();
    }
    b.clocks.push_back((run, p.phase, p.bytes, ms));
}

/// When the speed thread measured this tick, if it said.
pub(crate) fn produced_at(run: u64, p: &crate::speedtest::SpeedProgress) -> Option<u64> {
    book()
        .clocks
        .iter()
        .rev()
        .find(|c| c.0 == run && c.1 == p.phase && c.2 == p.bytes)
        .map(|c| c.3)
}

pub(crate) fn file_speed_samples(run: u64, samples: Vec<crate::network::NetworkSample>) {
    let mut b = book();
    if b.samples.len() >= SPEED_RUNS {
        b.samples.pop_front();
    }
    b.samples.push_back((run, samples));
}

/// The latency attempts of a finished run, once; its clocks go with them.
pub(crate) fn take_speed_samples(run: u64) -> Vec<crate::network::NetworkSample> {
    let mut b = book();
    b.clocks.retain(|c| c.0 != run);
    match b.samples.iter().position(|s| s.0 == run) {
        Some(i) => b.samples.remove(i).map(|s| s.1).unwrap_or_default(),
        None => Vec::new(),
    }
}

/// Quiet window before the idle ping, so a poll already in flight can finish.
const PING_WARM_SECS: u64 = 2;
const PING_IDLE_COUNT: u32 = 4;
/// Loaded attempts per transfer phase (download, then upload).
const PING_LOADED_COUNT: u32 = 3;
/// Attempts after the transfer, one per `PING_SPACING`, to see whether the
/// latency came back to the idle baseline. The window ending says nothing
/// about recovery; only the replies in it do.
const PING_RECOVERY_COUNT: u32 = 4;
/// Space between two attempts, the system `ping` default interval.
const PING_SPACING: Duration = Duration::from_secs(1);
/// One attempt is `ping -c 1 -W 2`, so it answers or gives up in about two
/// seconds; the deadline only catches a `ping` that hangs.
const PING_ATTEMPT_DEADLINE: Duration = Duration::from_secs(4);

/// Ids for measured runs, so every sample of a run carries the same one.
static SPEED_PROBE_RUNS: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(crate::network::SPEED_RUN_BASE + 1);

/// One `ping -c 1` attempt with its own send time and answer time, both in
/// milliseconds since `start`.
fn ping_attempt(
    run: crate::network::ProbeRunId,
    seq: u32,
    host: &str,
    start: Instant,
    phase: crate::network::speed::SpeedPhase,
    stop: impl Fn() -> bool,
) -> (crate::network::NetworkSample, u64) {
    use crate::network::{
        probe, unix_ms_now, MeasurePhase, MeasureSource, NetworkSample, ProbeKind, ProbeOutcome,
        ProbeTarget, TargetKind,
    };
    let target = ProbeTarget {
        kind: TargetKind::User,
        host: host.to_string(),
        port: None,
    };
    let sent_ms = start.elapsed().as_millis() as u64;
    let at = unix_ms_now();
    let sample = |addr, outcome, rtt, detail: String| {
        NetworkSample::new(
            run,
            seq,
            target.clone(),
            addr,
            ProbeKind::Icmp,
            MeasureSource::SpeedTest,
            MeasurePhase::SpeedTest(phase),
            at,
            sent_ms,
            outcome,
            rtt,
        )
        .with_detail(detail)
    };
    if let Err(e) = probe::validate_target(host) {
        return (sample(None, ProbeOutcome::InternalError, None, e), sent_ms);
    }
    let mut cmd = std::process::Command::new("ping");
    cmd.args(["-c", "1", "-W", "2", host]).env("LC_ALL", "C");
    let out = probe::run_until(cmd, PING_ATTEMPT_DEADLINE, stop);
    let end_ms = start.elapsed().as_millis() as u64;
    let s = match out.failure_outcome() {
        Some(o) => sample(None, o, None, String::new()),
        None => match probe::parse_ping_attempts(&out.text(), 1)
            .into_iter()
            .next()
        {
            Some(a) => sample(a.addr, a.outcome, a.rtt_ms, String::new()),
            None => sample(
                None,
                ProbeOutcome::InternalError,
                None,
                "ping printed nothing this code reads".into(),
            ),
        },
    };
    (s, end_ms)
}

/// The legacy summary of a set of attempts, for the history fields that
/// predate phases. Attempts that never reached the network (a missing tool,
/// a refused permission) are not loss; a set of only those gives `None`.
fn summarise_attempts(
    host: &str,
    attempts: &[&crate::network::NetworkSample],
) -> Option<PingOutcome> {
    use crate::network::ProbeOutcome;
    let sent: Vec<_> = attempts
        .iter()
        .filter(|s| {
            matches!(
                s.outcome,
                ProbeOutcome::Success
                    | ProbeOutcome::Timeout
                    | ProbeOutcome::NoReply
                    | ProbeOutcome::Unreachable
            )
        })
        .collect();
    if sent.is_empty() {
        return None;
    }
    let rtts: Vec<f64> = sent.iter().filter_map(|s| s.rtt_ms).collect();
    let sent_n = sent.len() as u32;
    let received = rtts.len() as u32;
    let loss_pct = (sent_n - received) * 100 / sent_n;
    let avg_ms = (!rtts.is_empty()).then(|| rtts.iter().sum::<f64>() / rtts.len() as f64);
    Some(PingOutcome {
        host: host.to_string(),
        sent: sent_n,
        received,
        loss_pct,
        avg_ms,
        ok: received > 0,
        detail: if received > 0 {
            format!("{received}/{sent_n} replies · {loss_pct}% loss")
        } else {
            format!("no reply ({loss_pct}% loss)")
        },
    })
}

/// Sleep until `until`, waking early when `stop` is set. Returns false when
/// it was stopped.
fn wait_until(until: Instant, stop: &AtomicBool) -> bool {
    use std::sync::atomic::Ordering::Relaxed;
    while Instant::now() < until {
        if stop.load(Relaxed) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20).min(until - Instant::now()));
    }
    !stop.load(Relaxed)
}

/// Ping, transfer, ping, then ping again to see the recovery. Every attempt is its own `ping -c 1` with its own
/// send and answer time, and it belongs to a phase only when that whole window
/// lies inside the phase: the download runs from the request to the first
/// upload tick, the upload from there to the end of the transfer.
pub fn run_measured(
    cfg: &crate::config::Speedtest,
    host: &str,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(crate::speedtest::SpeedProgress),
) -> Result<SpeedRun, String> {
    run_measured_into(cfg, host, cancel, progress, &mut || {}, &mut Vec::new())
}

/// `run_measured` that also hands back every latency attempt with its phase.
/// `recovery` is called once, when the transfers are over and the recovery
/// pings start, so the panel can name the phase it is in.
fn run_measured_into(
    cfg: &crate::config::Speedtest,
    host: &str,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(crate::speedtest::SpeedProgress),
    recovery: &mut dyn FnMut(),
    attempts: &mut Vec<crate::network::NetworkSample>,
) -> Result<SpeedRun, String> {
    use crate::network::speed::{LoadedLatency, PhaseTimeline, SpeedPhase};
    use crate::network::ProbeRunId;
    use crate::speedtest::Phase;
    use std::sync::atomic::{AtomicBool as Flag, AtomicU64, Ordering::Relaxed};
    let run = ProbeRunId(SPEED_PROBE_RUNS.fetch_add(1, Relaxed));
    let start = Instant::now();
    let ms = |t: Instant| t.saturating_duration_since(start).as_millis() as u64;
    if !wait_until(start + Duration::from_secs(PING_WARM_SECS), cancel) {
        return Err("cancelled".into());
    }
    let idle_start = Instant::now();
    let mut samples = Vec::new();
    for i in 0..PING_IDLE_COUNT {
        if !wait_until(idle_start + PING_SPACING * i, cancel) {
            return Err("cancelled".into());
        }
        samples.push(ping_attempt(
            run,
            i + 1,
            host,
            start,
            SpeedPhase::IdleBaseline,
            || cancel.load(Relaxed),
        ));
    }
    if cancel.load(Relaxed) {
        return Err("cancelled".into());
    }
    let idle_end = Instant::now();

    // Milliseconds since `start` at the first upload tick; zero until then.
    let upload_at = AtomicU64::new(0);
    let busy = Flag::new(false);
    let done = Flag::new(false);
    let transfer_start = Instant::now();
    let (result, loaded) = std::thread::scope(|s| {
        let pinger = std::thread::Builder::new()
            .name("routwatch-loaded".into())
            .spawn_scoped(s, || {
                let mut out = Vec::new();
                let stopped = || done.load(Relaxed) || cancel.load(Relaxed);
                // Wait for the first byte for as long as the transfer runs: a slow
                // first byte is the congested link this measures, and a transfer
                // that ends first (or fails) raises `done`.
                while !busy.load(Relaxed) && !stopped() {
                    std::thread::sleep(Duration::from_millis(20));
                }
                if !busy.load(Relaxed) {
                    return out;
                }
                let mut seq = PING_IDLE_COUNT + 1;
                for phase in [SpeedPhase::Download, SpeedPhase::Upload] {
                    if phase == SpeedPhase::Upload {
                        while upload_at.load(Relaxed) == 0 && !stopped() {
                            std::thread::sleep(Duration::from_millis(20));
                        }
                    }
                    let began = Instant::now();
                    for i in 0..PING_LOADED_COUNT {
                        if stopped() || !wait_until(began + PING_SPACING * i, &done) {
                            break;
                        }
                        let in_phase = match phase {
                            SpeedPhase::Download => upload_at.load(Relaxed) == 0,
                            _ => true,
                        };
                        if !in_phase {
                            break;
                        }
                        out.push(ping_attempt(run, seq, host, start, phase, stopped));
                        seq += 1;
                    }
                    if stopped() {
                        break;
                    }
                }
                out
            })
            .map_err(|e| format!("cannot start loaded ping: {e}"))?;
        let mut on_progress = |p: crate::speedtest::SpeedProgress| {
            if p.bytes > 0 {
                busy.store(true, Relaxed);
            }
            if p.phase == Phase::Upload && upload_at.load(Relaxed) == 0 {
                upload_at.store(ms(Instant::now()).max(1), Relaxed);
            }
            progress(p);
        };
        // Raised on every exit, unwinding included, so the pinger never waits
        // on a transfer that is gone.
        struct Raise<'a>(&'a Flag);
        impl Drop for Raise<'_> {
            fn drop(&mut self) {
                self.0.store(true, Relaxed);
            }
        }
        let raise = Raise(&done);
        let r = crate::speedtest::run(cfg, cancel, &mut on_progress);
        drop(raise);
        let transfer_end = Instant::now();
        let loaded = pinger
            .join()
            .map_err(|_| "loaded ping stopped unexpectedly".to_owned())?;
        Ok::<_, String>((r, (loaded, transfer_end)))
    })?;
    let result = result?;
    let (loaded, transfer_end) = loaded;
    samples.extend(loaded);
    let cancelled_transfer = cancel.load(Relaxed);
    // Recovery: idle attempts after the transfer. A cancelled run skips it;
    // a cancel during it keeps what it measured and marks the phase.
    let mut recovery_end = None;
    if !cancelled_transfer {
        recovery();
        let rec_start = Instant::now();
        let first = samples.iter().map(|(s, _)| s.seq).max().unwrap_or(0) + 1;
        for (i, seq) in (0..PING_RECOVERY_COUNT).zip(first..) {
            if !wait_until(rec_start + PING_SPACING * i, cancel) {
                break;
            }
            samples.push(ping_attempt(
                run,
                seq,
                host,
                start,
                SpeedPhase::Recovery,
                || cancel.load(Relaxed),
            ));
        }
        recovery_end = Some(Instant::now());
    }

    let end_ms = ms(transfer_end);
    let up_ms = upload_at.load(Relaxed);
    let mut timeline = PhaseTimeline::default();
    timeline.push(run, SpeedPhase::Preparation, 0, ms(idle_start));
    timeline.push(run, SpeedPhase::IdleBaseline, ms(idle_start), ms(idle_end));
    let mut planned = vec![(SpeedPhase::IdleBaseline, PING_IDLE_COUNT)];
    if up_ms > 0 {
        timeline.push(run, SpeedPhase::Download, ms(transfer_start), up_ms);
        timeline.push(run, SpeedPhase::Upload, up_ms, end_ms);
        planned.push((SpeedPhase::Download, PING_LOADED_COUNT));
        planned.push((SpeedPhase::Upload, PING_LOADED_COUNT));
    } else {
        timeline.push(run, SpeedPhase::Download, ms(transfer_start), end_ms);
        planned.push((SpeedPhase::Download, PING_LOADED_COUNT));
    }
    if let Some(t) = recovery_end {
        timeline.push(run, SpeedPhase::Recovery, end_ms, ms(t));
        planned.push((SpeedPhase::Recovery, PING_RECOVERY_COUNT));
    }
    let cancelled_in = if cancelled_transfer {
        Some(if up_ms > 0 {
            SpeedPhase::Upload
        } else {
            SpeedPhase::Download
        })
    } else {
        cancel.load(Relaxed).then_some(SpeedPhase::Recovery)
    };
    let latency = LoadedLatency::build(run, host, timeline, &samples, &planned, cancelled_in);

    let in_phase = |want: &[SpeedPhase]| -> Vec<&crate::network::NetworkSample> {
        samples
            .iter()
            .filter(|(s, end)| {
                latency
                    .timeline
                    .contains(s.mono_ms, *end)
                    .is_some_and(|p| want.contains(&p))
            })
            .map(|(s, _)| s)
            .collect()
    };
    let idle = summarise_attempts(host, &in_phase(&[SpeedPhase::IdleBaseline]));
    let loaded = summarise_attempts(host, &in_phase(&[SpeedPhase::Download, SpeedPhase::Upload]));
    attempts.extend(samples.iter().map(|(s, _)| s.clone()));
    Ok(SpeedRun {
        result,
        elapsed: start.elapsed(),
        pings: crate::history::Pings {
            host: Some(host.to_string()),
            idle,
            loaded,
            latency: Some(latency),
        },
    })
}

/// True while a measured run holds the poll loop. The pause is an instant, not
/// a flag, so a thread that dies mid-run still lets polling resume on its own;
/// a restore message would never arrive from a dead sender.
fn pausing(pause_until: Option<Instant>, now: Instant) -> bool {
    pause_until.is_some_and(|t| now < t)
}

/// The pause after the speed thread reports its run over: polling resumes at
/// once instead of waiting out the worst-case budget.
pub fn resume_poll(pause_until: Option<Instant>, ended: &AtomicBool) -> Option<Instant> {
    if ended.load(std::sync::atomic::Ordering::Acquire) {
        None
    } else {
        pause_until
    }
}

/// The endpoint groups the loop schedules. One interval cannot serve a read that
/// answers in 43 ms (`monitoring/traffic-statistics`) and one that answers in
/// 1191 ms (`wlan/host-list`, p95 2297 ms, measured on the H122373 firmware
/// 2026-11-19), so each group carries its own deadline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tier {
    /// `device/signal`, `monitoring/status`, `monitoring/traffic-statistics`:
    /// what the panels behind the header repaint every second.
    Radio,
    /// `wlan/host-list` and `lan/HostInfo`: the two host documents, the slowest
    /// reads in the tree, and nothing else.
    Clients,
    /// The rest of the collection: identity, network mode, bands, DNS, SMS,
    /// quota and temperature.
    Static,
}

impl Tier {
    pub const ALL: [Tier; 3] = [Tier::Radio, Tier::Clients, Tier::Static];

    pub fn index(self) -> usize {
        Tier::ALL.iter().position(|t| *t == self).unwrap_or(0)
    }
}

/// The label the header prints next to a tier's age. `Static` reads as "device"
/// because `device/information` is the field a reader watches there.
pub fn tier_label(tier: Tier) -> &'static str {
    match tier {
        Tier::Radio => "signal",
        Tier::Clients => "clients",
        Tier::Static => "device",
    }
}

/// How often a tier is due. Only the radio tier follows the refresh knob: the
/// slower tiers hold reads whose cost is the firmware's answer time, and polling
/// them at the radio cadence is what made one cycle five seconds long.
///
/// The client list answers in p50 1191 ms and p95 2297 ms (measured 2026-11-19,
/// WEBUI 11.0.2.21), so it is read half as often as the screen: the worst gap
/// stays about 2860 ms and falls half as often, which is the honest trade a
/// thirty second cadence buys.
pub fn tier_cadence(tier: Tier, refresh_ms: u64) -> Duration {
    match tier {
        Tier::Radio => Duration::from_millis(refresh_ms.max(500)),
        Tier::Clients => Duration::from_secs(30),
        Tier::Static => Duration::from_secs(60),
    }
}

/// The deadline after a read that started at `started`. It is counted from the
/// start, so the read's own duration is not added to the cadence, which is the
/// 3088 ms the measured cycle carried. A read that overran its interval is due
/// again at once, not a full interval later: the overrun already spent the wait.
/// Missed deadlines are never replayed, so the next deadline is one interval
/// after that late start and a slow answer cannot start a burst of reads.
pub fn due_at(started: Instant, interval: Duration, now: Instant) -> Instant {
    (started + interval).max(now)
}

/// The tier the loop reads next on its single session, or `None` when it may
/// sleep until [`next_wake`].
///
/// A slow tier runs only straight after a radio read, and only when it was due
/// by the time that read ended. The session is serial, so a slow read that
/// starts late in a radio period pushes the next radio read back by its own
/// duration; started at the head of the period it spends the slack the radio
/// read left instead. The loop keeps `after_radio` open for a second stage
/// only when [`extra_stage_fits`] finds measured room before the radio
/// deadline, so two slow stages run back to back only when both fit.
pub fn next_tier(due: &[Instant; 3], now: Instant, after_radio: Option<Instant>) -> Option<Tier> {
    if let Some(ended) = after_radio {
        let slow = [Tier::Clients, Tier::Static]
            .into_iter()
            .filter(|t| due[t.index()] <= ended)
            .min_by_key(|t| due[t.index()]);
        if slow.is_some() {
            return slow;
        }
    }
    (due[Tier::Radio.index()] <= now).then_some(Tier::Radio)
}

/// When the loop must look again: at once when a slow tier is waiting for the
/// read that just ended, otherwise at the radio deadline, because every other
/// tier waits for a radio read.
pub fn next_wake(due: &[Instant; 3], after_radio: Option<Instant>) -> Instant {
    match after_radio {
        Some(ended)
            if [Tier::Clients, Tier::Static]
                .iter()
                .any(|t| due[t.index()] <= ended) =>
        {
            ended
        }
        _ => due[Tier::Radio.index()],
    }
}

/// The moment each tier last answered, carried to the UI on the event and not on
/// `Snapshot`: that struct is the `--json` contract, and a timestamp that only
/// the TUI needs does not belong in it.
#[derive(Clone, Debug, Default)]
pub struct TierStamp {
    pub observed_at: [Option<Instant>; Tier::ALL.len()],
}

impl TierStamp {
    pub fn get(&self, tier: Tier) -> Option<Instant> {
        self.observed_at[tier.index()]
    }

    pub fn set(&mut self, tier: Tier, at: Instant) {
        self.observed_at[tier.index()] = Some(at);
    }
}

fn speed_available(ended: &AtomicBool) -> bool {
    ended.load(std::sync::atomic::Ordering::Acquire)
}

/// Runs whose transfers are over and whose recovery pings are running, by
/// run id and the address of the run's cancel flag: the id is new for every
/// run, and the address keeps two apps in one process (the tests) apart. The
/// transfer sends nothing in that window; the UI reads this instead of an
/// event so `Ev` keeps the variants external code matches exhaustively.
static RECOVERING: std::sync::Mutex<Vec<(u64, usize)>> = std::sync::Mutex::new(Vec::new());

fn recovery_mark(id: u64, cancel: &Arc<AtomicBool>, on: bool) {
    let key = (id, Arc::as_ptr(cancel) as usize);
    let mut set = RECOVERING.lock().unwrap_or_else(|e| e.into_inner());
    set.retain(|&k| k != key);
    if on {
        set.push(key);
    }
}

/// Clears a run's recovery mark when the speed thread leaves, by return or
/// by unwinding.
struct RecoveryGuard(u64, Arc<AtomicBool>);

impl Drop for RecoveryGuard {
    fn drop(&mut self) {
        recovery_mark(self.0, &self.1, false);
    }
}

/// True while run `id`, owner of `cancel`, measures its recovery pings.
pub(crate) fn recovering(id: u64, cancel: &Arc<AtomicBool>) -> bool {
    let key = (id, Arc::as_ptr(cancel) as usize);
    RECOVERING
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .contains(&key)
}

#[cfg(test)]
pub(crate) fn set_recovering(id: u64, cancel: &Arc<AtomicBool>, on: bool) {
    recovery_mark(id, cancel, on)
}

/// Run the transfer off both the UI thread and the router thread: a test can
/// last a minute and must not delay a poll or a redraw. `id` comes back on
/// every event, so a late answer can be recognised and dropped.
fn spawn_speed(
    cfg: crate::config::Speedtest,
    host: String,
    id: u64,
    ev_tx: Sender<Ev>,
    cancel: Arc<AtomicBool>,
    ended: Arc<AtomicBool>,
) {
    let tx = ev_tx.clone();
    let flag = ended.clone();
    let spawned = std::thread::Builder::new()
        .name("routwatch-speed".into())
        .spawn(move || {
            // read_for and the upload meter already emit at most every 250 ms;
            // throttling again here only discarded ticks.
            // A tick's time is taken here, where it is measured, so a UI
            // that drains a burst of ticks at once still sees their spacing.
            let t0 = Instant::now();
            let mut attempts = Vec::new();
            let _guard = RecoveryGuard(id, cancel.clone());
            let out = run_measured_into(
                &cfg,
                &host,
                &cancel,
                &mut |p| {
                    stamp_progress(id, &p, t0.elapsed().as_millis() as u64);
                    let _ = tx.send(Ev::SpeedProgress(id, p));
                },
                &mut || recovery_mark(id, &cancel, true),
                &mut attempts,
            );
            recovery_mark(id, &cancel, false);
            file_speed_samples(id, attempts);
            // Set before the result goes out, so the poll loop resumes no
            // later than the UI hears the run is over.
            flag.store(true, std::sync::atomic::Ordering::Release);
            let _ = tx.send(Ev::SpeedDone(id, out.map(Box::new)));
        });
    // A failed spawn must not take the router thread down with it; the UI gets
    // an answer it can render instead of a silent forever-running test.
    if let Err(e) = spawned {
        ended.store(true, std::sync::atomic::Ordering::Release);
        let _ = ev_tx.send(Ev::SpeedDone(
            id,
            Err(format!("could not start the test thread: {e}")),
        ));
    }
}

/// `tier_cadence` with the loop's live interval, which `SetInterval` moves away
/// from the configured value.
fn cadence(cadences: Cadences, tier: Tier, interval: Duration) -> Duration {
    cadences(tier, interval.as_millis() as u64)
}

/// The cadence table the loop runs: [`tier_cadence`] in the product, a shorter
/// one in a test that must see a thirty second tier inside a few seconds.
type Cadences = fn(Tier, u64) -> Duration;

/// One failed read: reported, and a session-level failure hands the next tick
/// back to the login ladder instead of retrying against a dead cookie.
fn collect_failed(
    e: ApiError,
    authed: &mut bool,
    attempt: &mut usize,
    next_try: &mut Instant,
    ev_tx: &Sender<Ev>,
) {
    let _ = ev_tx.send(Ev::Error(e.to_string()));
    if matches!(
        e,
        ApiError::Invalid(_) | ApiError::Denied(_) | ApiError::Network(_) | ApiError::Http(_)
    ) {
        *authed = false;
        let wait_s = BACKOFF[(*attempt).min(BACKOFF.len() - 1)];
        *attempt = (*attempt + 1).min(BACKOFF.len());
        let _ = ev_tx.send(Ev::Session(SessionState::Recovering {
            attempt: *attempt as u8,
            wait_s,
        }));
        *next_try = Instant::now() + Duration::from_secs(wait_s);
    }
}

/// Backoff ladder for a lost session (plan §4.1): 2/5/10/20s inside a 60s window.
const BACKOFF: [u64; 4] = [2, 5, 10, 20];

/// `allow_write` is the session's `--allow-write`: without it the worker answers
/// every write command with a refusal and sends nothing to the router.
pub fn spawn(cfg: Config, password: String, allow_write: bool) -> (Sender<Cmd>, Receiver<Ev>) {
    spawn_at(cfg, password, crate::events::path(), allow_write)
}

/// The log path is a parameter so a test can pass `None`: a suite that writes the
/// real user's event log is a suite that edits their machine.
pub fn spawn_at(
    cfg: Config,
    password: String,
    log: Option<PathBuf>,
    allow_write: bool,
) -> (Sender<Cmd>, Receiver<Ev>) {
    let (cmd_tx, cmd_rx) = channel::<Cmd>();
    let (ev_tx, ev_rx) = channel::<Ev>();
    std::thread::Builder::new()
        .name("routwatch-router".into())
        .spawn(move || run(cfg, password, log, allow_write, cmd_rx, ev_tx))
        .expect("spawn router thread");
    (cmd_tx, ev_rx)
}

fn run(
    cfg: Config,
    password: String,
    log: Option<PathBuf>,
    allow_write: bool,
    cmd_rx: Receiver<Cmd>,
    ev_tx: Sender<Ev>,
) {
    run_with(cfg, password, log, allow_write, cmd_rx, ev_tx, tier_cadence)
}

fn run_with(
    cfg: Config,
    password: String,
    log: Option<PathBuf>,
    allow_write: bool,
    cmd_rx: Receiver<Cmd>,
    ev_tx: Sender<Ev>,
    cadences: Cadences,
) {
    let mut interval = Duration::from_millis(cfg.app.refresh_ms.max(500));
    let mut client = HuaweiClient::new(&cfg.router.ip, cfg.app.timeout_ms);
    let mut authed = false;
    let mut paused = false;
    // Set while a speed run measures the link; it lapses on its own so a dead
    // speed thread cannot stop polling for good.
    let mut pause_until: Option<Instant> = None;
    // Raised by the speed thread when its run is over; a fresh one per run, so
    // a flag from a finished run cannot end the pause of the next.
    let mut speed_ended = Arc::new(AtomicBool::new(true));
    let probes = crate::network::view::slots();
    let mut attempt: usize = 0;
    let mut next_try = Instant::now();
    // The frame the loop mutates one group at a time. It is held rather than
    // rebuilt so a tier that has not run yet cannot blank a panel it does not
    // own; the first frame is still one full collect, so every field exists
    // before any group is replaced.
    let mut held: Option<Snapshot> = None;
    let mut due = [Instant::now(); Tier::ALL.len()];
    let mut stamps = TierStamp::default();
    // When the last read was the radio tier, the moment it ended: the only
    // point a slow tier may start (see `next_tier`).
    let mut after_radio: Option<Instant> = None;
    // A slow tier in flight: read one stage per radio period into a copy, and
    // merged into `held` only when its last stage answered.
    let mut staged: Option<Staged> = None;
    // When the last Refresh that was acted on arrived.
    let mut refresh_at: Option<Instant> = None;
    // Slow stages run since the last radio read.
    let mut stages_per_slot: u32 = 0;
    let mut stage_times = StageTimes::default();
    let mut deferred = [0u32; Tier::ALL.len()];
    let timing = TimingLog::from_env();
    // Rows are earned by a change, so the watch carries the previous read. A
    // failed event write is dropped: an observation log that can stop the poller
    // is a liability, and the next transition is another row.
    let mut watch = crate::events::Watch::default();
    let note = |watch: &mut crate::events::Watch, snap: &Snapshot| {
        if let Some(path) = log.as_deref() {
            for e in watch.radio(snap, crate::record::now_unix()) {
                let _ = crate::events::append(path, &e);
            }
        }
    };

    let _ = ev_tx.send(Ev::Session(SessionState::Connecting));

    loop {
        // Wait for the tick, or handle a command immediately.
        // The wait is the distance to the earliest deadline, not the interval:
        // a 600 ms tier and a 60 s tier cannot share one sleep.
        let wait = if !authed {
            let now = Instant::now();
            next_try.saturating_duration_since(now).min(interval)
        } else if held.is_none() {
            Duration::ZERO
        } else {
            next_wake(&due, after_radio).saturating_duration_since(Instant::now())
        };
        let got = match cmd_rx.recv_timeout(wait) {
            // The second gate: the UI refuses first, and this one holds for any
            // path the UI missed.
            Ok(cmd) if !allow_write && write_policy(&cmd) == WritePolicy::Write => {
                refuse_write(cmd, &ev_tx);
                continue;
            }
            other => other,
        };
        // A refresh is still being answered until every slow tier has started
        // a read after it, for at most the longest slow cadence: a held key
        // then changes nothing. Otherwise each press would reset every
        // deadline, close the slot and drop the copy in flight, and a key held
        // through the reads would starve the slow tiers.
        if matches!(got, Ok(Cmd::Refresh))
            && refresh_at.is_some_and(|at| {
                at.elapsed() < cadence(cadences, Tier::Static, interval)
                    && [Tier::Clients, Tier::Static]
                        .iter()
                        .any(|t| stamps.get(*t).is_none_or(|read| read < at))
            })
        {
            continue;
        }
        if let Ok(cmd) = &got {
            // A command can spend the line or change the deadlines, so the
            // moment after the last radio read is no longer the head of a
            // radio period: a slow tier waits for the next radio read.
            after_radio = None;
            // A refresh asks for a whole new read, so a copy begun before it is
            // dropped. A write can change what a half-read tier already holds,
            // and a pause or a speed test can hold the loop for minutes, so a
            // stage read before them would land under a fresh stamp: those drop
            // the copy as well.
            if matches!(cmd, Cmd::Refresh) {
                refresh_at = Some(Instant::now());
            }
            if matches!(cmd, Cmd::Refresh | Cmd::Pause(true) | Cmd::SpeedTest(..))
                || write_policy(cmd) == WritePolicy::Write
            {
                staged = None;
            }
        }
        match got {
            Ok(Cmd::Stop(ack)) => {
                if client.is_authed() {
                    client.logout();
                }
                let _ = ack.send(());
                break;
            }
            Ok(Cmd::Pause(p)) => {
                paused = p;
                continue;
            }
            Ok(Cmd::SetInterval(ms)) => {
                interval = Duration::from_millis(ms.clamp(500, 10_000));
                // The radio tier is the one the knob speaks to, and the change
                // takes effect on this pass: a deadline already stored under the
                // old interval would keep the old cadence for one round.
                let radio = Tier::Radio.index();
                due[radio] = due[radio].min(Instant::now());
                continue;
            }
            Ok(Cmd::ApplyDns {
                primary,
                secondary,
                reset,
                intent,
            }) => {
                let mut progress = |st: WriteState| {
                    let _ = ev_tx.send(Ev::Write(st));
                };
                let (p, sec) = if reset {
                    (String::new(), String::new())
                } else {
                    (primary, secondary)
                };
                let settled = apply_dns(&mut client, &p, &sec, intent, false, &mut progress);
                let reset_ok = matches!(&settled, WriteState::Success { .. });
                if let Some(path) = log.as_deref() {
                    let e =
                        crate::events::write_verdict(crate::record::now_unix(), &settled, "dns");
                    let _ = crate::events::append(path, &e);
                }
                let _ = ev_tx.send(Ev::Write(settled));
                if reset_ok {
                    // DNS does not restart the radio; just refresh on the next tick.
                    let _ = ev_tx.send(Ev::Session(SessionState::Live));
                }
                continue;
            }
            Ok(Cmd::ApplyWifi { index, on, intent }) => {
                let mut progress = |st: WriteState| {
                    let _ = ev_tx.send(Ev::Write(st));
                };
                let limits = VerifyLimits::from_secs(cfg.app.verify_secs);
                let settled = apply_wifi(
                    &mut client,
                    &index,
                    on,
                    intent,
                    limits,
                    std::thread::sleep,
                    &mut progress,
                );
                if let Some(path) = log.as_deref() {
                    let e =
                        crate::events::write_verdict(crate::record::now_unix(), &settled, "wifi");
                    let _ = crate::events::append(path, &e);
                }
                let _ = ev_tx.send(Ev::Write(settled));
                continue;
            }
            Ok(Cmd::Ping(run, host)) => {
                spawn_ping(run, host, ev_tx.clone(), &probes);
                continue;
            }
            Ok(Cmd::SpeedTest(cfg, host, id, cancel)) => {
                if !speed_available(&speed_ended)
                    || cancel.load(std::sync::atomic::Ordering::Acquire)
                {
                    let _ = ev_tx.send(Ev::SpeedDone(
                        id,
                        Err("speed test cancelled or already running".into()),
                    ));
                    continue;
                }
                // While the run measures the link, polling would make the
                // "idle" ping a lie. The pause expires by itself, so a dead
                // speed thread cannot freeze the poller.
                pause_until = Some(
                    Instant::now()
                        + Duration::from_secs(crate::speedtest::worst_case_secs(&cfg) + 5),
                );
                speed_ended = Arc::new(AtomicBool::new(false));
                spawn_speed(cfg, host, id, ev_tx.clone(), cancel, speed_ended.clone());
                continue;
            }
            Ok(Cmd::Extras) => {
                let extras = headless::fetch_extras(&mut client);
                let _ = ev_tx.send(Ev::Extras(Box::new(extras)));
                continue;
            }
            Ok(Cmd::SmsList(page)) => {
                match client.sms_list(page) {
                    Ok(node) => {
                        let messages = crate::router::parse::parse_sms_list(&node);
                        let total = client
                            .get("sms/sms-count")
                            .ok()
                            .map(|n| crate::router::parse::parse_sms_count(&n).inbox);
                        let _ = ev_tx.send(Ev::SmsPage {
                            page,
                            messages,
                            total,
                            error: None,
                        });
                    }
                    Err(e) => {
                        let _ = ev_tx.send(Ev::SmsPage {
                            page,
                            messages: Vec::new(),
                            total: None,
                            error: Some(e.to_string()),
                        });
                    }
                }
                continue;
            }
            Ok(Cmd::SmsOp(plan)) => {
                // One client, two closures: the report reads the inbox back
                // through the same session, so the borrow is shared and scoped.
                let cell = std::cell::RefCell::new(&mut client);
                let limits = VerifyLimits::from_secs(cfg.app.verify_secs);
                let sleep = |d: Duration| std::thread::sleep(d);
                let reread = || -> Result<Vec<String>, ApiError> {
                    let mut seen = Vec::new();
                    let mut page = 1u32;
                    loop {
                        let node = std::cell::RefCell::borrow_mut(&cell).sms_list(page)?;
                        let rows = crate::router::parse::parse_sms_list(&node);
                        if rows.is_empty() {
                            break;
                        }
                        for m in &rows {
                            if let Some(i) = &m.index {
                                seen.push(i.clone());
                            }
                        }
                        page += 1;
                        if page > 25 {
                            break;
                        }
                    }
                    Ok(seen)
                };
                let report = match plan.op {
                    crate::write::SmsOp::Delete => {
                        let indexes = plan.indices.clone();
                        run_delete(
                            &indexes,
                            |i| {
                                std::cell::RefCell::borrow_mut(&cell)
                                    .sms_delete(i)
                                    .map(|_| ())
                            },
                            reread,
                            limits,
                            sleep,
                        )
                    }
                    crate::write::SmsOp::MarkRead => {
                        let index = plan.indices.first().cloned().unwrap_or_default();
                        run_mark_read(
                            &index,
                            |i| {
                                std::cell::RefCell::borrow_mut(&cell)
                                    .sms_set_read(i)
                                    .map(|_| ())
                            },
                            || -> Result<bool, ApiError> {
                                let node = std::cell::RefCell::borrow_mut(&cell).sms_list(1)?;
                                let rows = crate::router::parse::parse_sms_list(&node);
                                Ok(rows
                                    .iter()
                                    .find(|m| m.index.as_deref() == Some(index.as_str()))
                                    .is_some_and(|m| m.unread))
                            },
                            limits,
                            sleep,
                        )
                    }
                };
                let _ = ev_tx.send(Ev::SmsReport(Box::new(report)));
                continue;
            }
            Ok(Cmd::Dump(path)) => {
                // The TUI dump is a local file the user asked for; `x` has no
                // redaction flag, and `dump --redact` is the shareable path.
                match headless::dump_to(&mut client, &cfg.router.ip, &path, false, false) {
                    Ok(bytes) => {
                        let _ = ev_tx.send(Ev::Notice(format!(
                            "dump written: {} ({bytes} bytes)",
                            path.display()
                        )));
                    }
                    Err(e) => {
                        let _ = ev_tx.send(Ev::Error(format!("dump failed: {e}")));
                    }
                }
                continue;
            }
            Ok(Cmd::Restart) => {
                match client.restart() {
                    Ok(_) => {
                        let _ = ev_tx.send(Ev::Notice(
                            "restart accepted - waiting for the router to come back".into(),
                        ));
                        authed = false;
                        attempt = 0;
                        let _ = ev_tx.send(Ev::Session(SessionState::Restarting));
                        next_try = Instant::now() + Duration::from_secs(5);
                    }
                    Err(e) => {
                        let _ = ev_tx.send(Ev::Error(format!("restart refused: {e}")));
                    }
                }
                continue;
            }
            Ok(Cmd::ApplyBands {
                payload,
                intent,
                force,
            }) => {
                let mut progress = |st: WriteState| {
                    let _ = ev_tx.send(Ev::Write(st));
                };
                let limits = VerifyLimits::from_secs(cfg.app.verify_secs);
                let settled =
                    apply_bands_with(&mut client, &payload, intent, force, &mut progress, limits);
                let link_dropped = matches!(&settled, WriteState::Success { note, .. } if !note.contains("nothing sent"));
                if let Some(path) = log.as_deref() {
                    let e =
                        crate::events::write_verdict(crate::record::now_unix(), &settled, "bands");
                    let _ = crate::events::append(path, &e);
                }
                let _ = ev_tx.send(Ev::Write(settled));
                if link_dropped {
                    // Expected: the radio restarts. Do not call it an error.
                    authed = false;
                    attempt = 0;
                    let _ = ev_tx.send(Ev::Session(SessionState::Restarting));
                    next_try = Instant::now() + Duration::from_secs(2);
                }
                continue;
            }
            Ok(Cmd::Renew { intent }) => {
                // The renew waits inside its own loop, so the caller supplies the
                // wait and this one marks the move from pending to verifying: the
                // modal has nothing else to report while the switch is off.
                let _ = ev_tx.send(Ev::Write(WriteState::Pending {
                    intent: intent.clone(),
                    since: Instant::now(),
                }));
                let mut marked = false;
                let limits = VerifyLimits::from_secs(cfg.app.verify_secs);
                let outcome = renew_ip(&mut client, limits, |d| {
                    if !marked {
                        marked = true;
                        let _ = ev_tx.send(Ev::Write(WriteState::Verifying {
                            intent: intent.clone(),
                            since: Instant::now(),
                        }));
                    }
                    std::thread::sleep(d);
                });
                // The log takes the verdict and how long it took, never the
                // address: a WAN IP in a file on disk is the leak this bans.
                if let Some(path) = log.as_deref() {
                    let (word, detail) = renew_event(&outcome);
                    let e = crate::events::renew_settled(crate::record::now_unix(), word, detail);
                    let _ = crate::events::append(path, &e);
                }
                let _ = ev_tx.send(Ev::Write(renew_state(intent, &outcome)));
                // The link really went down and came back, so the polls taken
                // across the outage are a restart, not a lost session.
                authed = false;
                attempt = 0;
                let _ = ev_tx.send(Ev::Session(SessionState::Restarting));
                next_try = Instant::now() + Duration::from_secs(2);
                continue;
            }
            Ok(Cmd::Refresh) => {
                // A refresh is a request for every group now; the loop picks the
                // earliest deadline each pass, so this spreads one read per tick
                // instead of stacking three reads into one frame.
                due = [Instant::now(); Tier::ALL.len()];
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        pause_until = resume_poll(pause_until, &speed_ended);
        if paused || pausing(pause_until, Instant::now()) {
            continue;
        }

        if !authed {
            if Instant::now() < next_try {
                continue;
            }
            // A new session may face a router that restarted: nothing staged
            // under the old one is merged.
            staged = None;
            match client.login(&cfg.router.username, &password) {
                Ok(()) => {
                    authed = true;
                    attempt = 0;
                    let _ = ev_tx.send(Ev::Session(SessionState::Live));
                }
                Err(e) => {
                    let wait_s = BACKOFF[attempt.min(BACKOFF.len() - 1)];
                    attempt = (attempt + 1).min(BACKOFF.len());
                    // A hard auth failure will not fix itself: report it and stop
                    // retrying, so we never lock the account with a loop.
                    if matches!(e, ApiError::Auth(_)) || matches!(e, ApiError::Config(_)) {
                        let _ = ev_tx.send(Ev::Session(SessionState::Disconnected(e.to_string())));
                        let _ = ev_tx.send(Ev::Error(e.to_string()));
                        paused = true;
                        continue;
                    }
                    let _ = ev_tx.send(Ev::Session(SessionState::Recovering {
                        attempt: attempt as u8,
                        wait_s,
                    }));
                    let _ = ev_tx.send(Ev::Error(e.to_string()));
                    next_try = Instant::now() + Duration::from_secs(wait_s);
                    continue;
                }
            }
        }

        let tier = if held.is_none() {
            None
        } else {
            match next_tier(&due, Instant::now(), after_radio) {
                // A tier already half read finishes before another starts.
                Some(slow) if slow != Tier::Radio => {
                    let slow = staged.as_ref().map_or(slow, |st| st.tier);
                    let stage = staged.as_ref().map_or(0, |st| st.next);
                    let now = Instant::now();
                    let left = due[Tier::Radio.index()].saturating_duration_since(now);
                    let p95 = stage_times.p95(slow, stage);
                    // A second stage in the same radio period runs only on
                    // measured room; refused, it waits for the next radio read
                    // without counting as a deferral.
                    if stages_per_slot > 0
                        && !extra_stage_fits(
                            stage_times.extra_p95(slow, stage),
                            left,
                            stages_per_slot,
                        )
                    {
                        after_radio = None;
                        continue;
                    }
                    if stages_per_slot == 0
                        && !stage_fits(p95, left, interval, deferred[slow.index()])
                    {
                        deferred[slow.index()] += 1;
                        after_radio = None;
                        timing.write(&EndpointTiming {
                            at: timing.offset(now),
                            tier: slow,
                            stage,
                            deadline: timing.offset(due[Tier::Radio.index()]),
                            late_ms: 0,
                            took_ms: 0,
                            fail_p95_ms: 0,
                            result: "deferred",
                        });
                        continue;
                    }
                    deferred[slow.index()] = 0;
                    Some(slow)
                }
                Some(tier) => Some(tier),
                None => continue,
            }
        };
        let started = Instant::now();
        let mut trace = |phase, state| {
            let _ = ev_tx.send(Ev::Phase { phase, state });
        };
        match tier {
            None => match headless::collect_traced(&mut client, &cfg.router.ip, &mut trace) {
                Ok(snap) => {
                    staged = None;
                    watch.prime(&snap);
                    let at = Instant::now();
                    stamps = TierStamp::default();
                    for each in Tier::ALL {
                        stamps.set(each, at);
                        due[each.index()] = due_at(at, cadence(cadences, each, interval), at);
                    }
                    let _ = ev_tx.send(Ev::Snapshot {
                        snap: Box::new(snap.clone()),
                        poll_ms: started.elapsed().as_millis(),
                        stamps: stamps.clone(),
                    });
                    held = Some(snap);
                }
                Err(e) => collect_failed(e, &mut authed, &mut attempt, &mut next_try, &ev_tx),
            },
            Some(Tier::Radio) => {
                let clock = crate::record::now_unix;
                let Some(snap) = held.as_mut() else {
                    continue;
                };
                let deadline = due[Tier::Radio.index()];
                let read =
                    headless::collect_tier(&mut client, snap, Tier::Radio, &clock, &mut trace);
                let took = started.elapsed();
                timing.write(&EndpointTiming {
                    at: timing.offset(started),
                    tier: Tier::Radio,
                    stage: 0,
                    deadline: timing.offset(deadline),
                    late_ms: started.saturating_duration_since(deadline).as_millis() as u64,
                    took_ms: took.as_millis() as u64,
                    fail_p95_ms: 0,
                    result: result_kind(&read),
                });
                // Moved on either way: a tier that failed must not be retried in
                // the same breath, or a refusing endpoint becomes a hot loop.
                due[Tier::Radio.index()] = due_at(
                    started,
                    cadence(cadences, Tier::Radio, interval),
                    Instant::now(),
                );
                // Only an answered radio read opens the slot a slow tier may
                // use: a failed one left the period's slack unknown.
                after_radio = read.is_ok().then(Instant::now);
                stages_per_slot = 0;
                let at_unix = clock();
                match read {
                    Ok(()) => {
                        snap.generated_at = at_unix;
                        stamps.set(Tier::Radio, Instant::now());
                        note(&mut watch, snap);
                        let _ = ev_tx.send(Ev::Snapshot {
                            snap: Box::new(snap.clone()),
                            poll_ms: took.as_millis(),
                            stamps: stamps.clone(),
                        });
                    }
                    Err(e) => {
                        staged = None;
                        if let Some(path) = log.as_deref() {
                            let _ = crate::events::append(
                                path,
                                &crate::events::read_failed(Tier::Radio, at_unix, &e),
                            );
                        }
                        collect_failed(e, &mut authed, &mut attempt, &mut next_try, &ev_tx)
                    }
                }
            }
            Some(tier) => {
                let clock = crate::record::now_unix;
                let Some(snap) = held.as_mut() else {
                    continue;
                };
                let deadline = due[Tier::Radio.index()];
                let mut st = match staged.take() {
                    Some(st) if st.tier == tier => st,
                    _ => Staged {
                        tier,
                        next: 0,
                        copy: snap.clone(),
                        started,
                        busy: Duration::ZERO,
                    },
                };
                let stage = st.next;
                let read = headless::collect_stage(
                    &mut client,
                    &mut st.copy,
                    tier,
                    stage,
                    &clock,
                    &mut trace,
                );
                let took = started.elapsed();
                // Only answered reads describe how long a stage takes: a held
                // list or a timeout would lift the p95 over the period and end
                // deferral. Their durations go to a ring of their own, so a run
                // of expensive failures still shows in the timing log.
                let answered = matches!(read, Ok(headless::StageRead::Answered));
                stage_times.push(tier, stage, took, answered);
                st.busy += took;
                timing.write(&EndpointTiming {
                    at: timing.offset(started),
                    tier,
                    stage,
                    deadline: timing.offset(deadline),
                    late_ms: 0,
                    took_ms: took.as_millis() as u64,
                    fail_p95_ms: stage_times.fail_p95_ms(tier, stage),
                    result: stage_result_kind(&read),
                });
                // The slot stays open for one more stage only after an answered
                // one; a held or failed stage, or a full slot, closes it, and
                // the next stage waits for the next radio read.
                stages_per_slot += 1;
                if !answered || stages_per_slot >= MAX_SLOT_STAGES {
                    after_radio = None;
                }
                let at_unix = clock();
                match read {
                    Ok(_) if stage + 1 < headless::stage_count(tier) => {
                        st.next += 1;
                        staged = Some(st);
                    }
                    Ok(_) => {
                        // The cadence counts from the tier's first stage, so a
                        // split tier is not read less often than a whole one.
                        due[tier.index()] = due_at(
                            st.started,
                            cadence(cadences, tier, interval),
                            Instant::now(),
                        );
                        headless::merge_tier(snap, &st.copy, tier);
                        snap.generated_at = at_unix;
                        // The tier is as old as its first stage, so its age
                        // never reads younger than the data it carries.
                        stamps.set(tier, st.started);
                        let _ = ev_tx.send(Ev::Snapshot {
                            snap: Box::new(snap.clone()),
                            poll_ms: st.busy.as_millis(),
                            stamps: stamps.clone(),
                        });
                    }
                    Err(e) => {
                        // A failed stage drops the staged copy, so half a tier
                        // never lands, and the tier waits its cadence before the
                        // next try, so a refusal cannot loop.
                        due[tier.index()] = due_at(
                            st.started,
                            cadence(cadences, tier, interval),
                            Instant::now(),
                        );
                        if let Some(path) = log.as_deref() {
                            let _ = crate::events::append(
                                path,
                                &crate::events::read_failed(tier, at_unix, &e),
                            );
                        }
                        collect_failed(e, &mut authed, &mut attempt, &mut next_try, &ev_tx)
                    }
                }
            }
        }
    }
}

/// A slow tier part way through its stages.
struct Staged {
    tier: Tier,
    /// The stage the next read runs.
    next: usize,
    /// `held` as it was when the first stage started, with the stages read so
    /// far written into it.
    copy: Snapshot,
    started: Instant,
    /// Time the line spent on this tier's stages: the figure the UI's read
    /// ring files for the tier.
    busy: Duration,
}

/// How many recent durations each stage keeps for its p95.
const STAGE_SAMPLES: usize = 20;

/// The longest a stage waits for a radio period with room for it, in radio
/// periods. Past it the stage runs anyway: a slow tier that never fits would
/// otherwise never be read, and its age would grow without a bound.
pub const MAX_STAGE_DEFERRALS: u32 = 3;

type StageRings = std::collections::HashMap<(usize, usize), std::collections::VecDeque<u64>>;

/// Recent durations of each slow stage: answered reads in `ms`, which the
/// scheduler sizes slots by, and failed or held reads in `fail_times`, which
/// only the timing log reports.
#[derive(Default)]
pub struct StageTimes {
    ms: StageRings,
    fail_times: StageRings,
    /// Stages whose latest read failed or held.
    last_failed: std::collections::HashSet<(usize, usize)>,
}

impl StageTimes {
    pub fn push(&mut self, tier: Tier, stage: usize, took: Duration, answered: bool) {
        let key = (tier.index(), stage);
        if answered {
            self.last_failed.remove(&key);
        } else {
            self.last_failed.insert(key);
        }
        let rings = if answered {
            &mut self.ms
        } else {
            &mut self.fail_times
        };
        let ring = rings.entry((tier.index(), stage)).or_default();
        if ring.len() == STAGE_SAMPLES {
            ring.pop_front();
        }
        ring.push_back(took.as_millis() as u64);
    }

    /// The p95 of the answered reads of one stage; `None` before the first.
    pub fn p95(&self, tier: Tier, stage: usize) -> Option<Duration> {
        ring_p95(self.ms.get(&(tier.index(), stage))?).map(Duration::from_millis)
    }

    /// The p95 an extra stage is judged on: none while the stage's latest read
    /// failed, since an endpoint failing now can take its whole timeout, which
    /// its answered history does not describe.
    pub fn extra_p95(&self, tier: Tier, stage: usize) -> Option<Duration> {
        if self.last_failed.contains(&(tier.index(), stage)) {
            None
        } else {
            self.p95(tier, stage)
        }
    }

    /// The p95 of the failed or held reads of one stage, 0 when there are none.
    pub fn fail_p95_ms(&self, tier: Tier, stage: usize) -> u64 {
        self.fail_times
            .get(&(tier.index(), stage))
            .and_then(ring_p95)
            .unwrap_or(0)
    }
}

fn ring_p95(ring: &std::collections::VecDeque<u64>) -> Option<u64> {
    let mut v: Vec<u64> = ring.iter().copied().collect();
    if v.is_empty() {
        return None;
    }
    v.sort_unstable();
    let idx = (v.len() * 95).div_ceil(100).saturating_sub(1);
    Some(v[idx])
}

/// Whether a slow stage may start with `left` before the next radio deadline.
///
/// A stage with no history yet runs, which is how it gets one. A stage whose
/// p95 is longer than a whole radio period fits no slot, so waiting would only
/// age the tier: it runs, and the radio read after it is late by the router's
/// own answer time. Otherwise it runs when its p95 fits the slot, or once it
/// has waited `MAX_STAGE_DEFERRALS` radio periods.
pub fn stage_fits(p95: Option<Duration>, left: Duration, period: Duration, deferred: u32) -> bool {
    match p95 {
        None => true,
        Some(p) if p > period => true,
        Some(p) => p <= left || deferred >= MAX_STAGE_DEFERRALS,
    }
}

/// The most slow stages one radio period holds: the first, plus more while
/// measured room allows. Three lets a 10 s period carry the client tier and
/// the start of the device tier together; the virtual-clock comparison in
/// tests/tier_schedule.rs guards the cadence this buys.
pub const MAX_SLOT_STAGES: u32 = 3;

/// Room an extra stage must leave before the radio deadline, beyond its p95.
/// A p95 from at most `STAGE_SAMPLES` reads can sit below the true tail, so
/// about half the client list's p50 to p95 spread (measured on `tier_cadence`)
/// is kept back. The margin itself is unverified on a device.
pub const SLOT_MARGIN: Duration = Duration::from_millis(500);

/// Whether one more slow stage may run in the radio period that already ran
/// `taken` of them. Only a stage with answered history qualifies, and only when
/// its p95 plus `SLOT_MARGIN` ends before the radio deadline, so the extra
/// stage stays inside the radio deadline at its measured p95 plus the margin;
/// with no history, or a latest read that failed, it waits for the next slot.
pub fn extra_stage_fits(p95: Option<Duration>, left: Duration, taken: u32) -> bool {
    taken < MAX_SLOT_STAGES && p95.is_some_and(|p| p + SLOT_MARGIN <= left)
}

/// One line of the timing log: a radio read, a slow stage, or a stage that
/// waited for room. Offsets are milliseconds since the worker started, on the
/// monotonic clock, so a line carries no wall time, address or payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EndpointTiming {
    pub at: u64,
    pub tier: Tier,
    pub stage: usize,
    /// The radio deadline the read ran against.
    pub deadline: u64,
    /// How late a radio read started against its deadline.
    pub late_ms: u64,
    pub took_ms: u64,
    /// p95 of this stage's failed or held reads, 0 when it has none.
    pub fail_p95_ms: u64,
    pub result: &'static str,
}

/// The line `ROUTWATCH_TIMING_LOG` appends for `t`.
pub fn timing_line(t: &EndpointTiming) -> String {
    format!(
        "at_ms={} tier={} stage={} endpoints={} deadline_ms={} late_ms={} took_ms={} fail_p95_ms={} result={}",
        t.at,
        tier_label(t.tier),
        t.stage,
        headless::stage_name(t.tier, t.stage),
        t.deadline,
        t.late_ms,
        t.took_ms,
        t.fail_p95_ms,
        t.result
    )
}

/// The class of a read's outcome, never its text: an error message can carry
/// an address.
fn result_kind(read: &Result<(), ApiError>) -> &'static str {
    match read {
        Ok(()) => "ok",
        Err(ApiError::Unsupported(_) | ApiError::Denied(_)) => "refused",
        Err(ApiError::Busy(_)) => "busy",
        Err(ApiError::Network(_)) => "network",
        Err(ApiError::Http(_)) => "http",
        Err(ApiError::Auth(_) | ApiError::Invalid(_)) => "auth",
        Err(ApiError::Parse(_)) => "parse",
        Err(_) => "error",
    }
}

/// The timing log's word for one stage read: a held list is neither a success
/// nor an error, so the row says the figure on screen is the previous one.
fn stage_result_kind(read: &Result<headless::StageRead, ApiError>) -> &'static str {
    match read {
        Ok(headless::StageRead::Answered) => "ok",
        Ok(headless::StageRead::Held(_)) => "held",
        Err(e) => result_kind(&Err(e.clone())),
    }
}

/// The size past which the timing log is moved to `<path>.1`, replacing the
/// previous rotation, so the pair never holds more than twice this.
const TIMING_LOG_MAX_BYTES: u64 = 4 * 1024 * 1024;

/// The opt-in timing log. Unset, each write is one branch on `None`.
struct TimingLog {
    path: Option<PathBuf>,
    origin: Instant,
}

impl TimingLog {
    fn from_env() -> Self {
        TimingLog {
            path: std::env::var_os("ROUTWATCH_TIMING_LOG")
                .filter(|p| !p.is_empty())
                .map(PathBuf::from),
            origin: Instant::now(),
        }
    }

    fn offset(&self, at: Instant) -> u64 {
        at.saturating_duration_since(self.origin).as_millis() as u64
    }

    /// A failed write is dropped: a diagnostic log must not stop the poller.
    fn write(&self, t: &EndpointTiming) {
        if let Some(path) = self.path.as_deref() {
            let _ = append_timing(path, &timing_line(t));
        }
    }
}

/// Appends one line to `path`, created owner-only, moving the file to
/// `<path>.1` once it passes `TIMING_LOG_MAX_BYTES`. The directory must exist:
/// the log never creates a directory or changes the mode of one the user named.
fn append_timing(path: &std::path::Path, line: &str) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    if std::fs::metadata(path).is_ok_and(|m| m.len() >= TIMING_LOG_MAX_BYTES) {
        let mut old = path.as_os_str().to_owned();
        old.push(".1");
        std::fs::rename(path, old)?;
    }
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(path)?;
    writeln!(f, "{line}")
}

/// The renew in the words the events log already uses, so one log reads the same
/// whichever path ran it: the CLI writes these four verdicts too, and the address
/// is never part of any of them.
fn renew_event(outcome: &RenewOutcome) -> (&'static str, Option<String>) {
    match outcome {
        RenewOutcome::Changed { secs, .. } => ("changed", Some(format!("{secs} s"))),
        RenewOutcome::Unchanged { secs, .. } => ("unchanged", Some(format!("{secs} s"))),
        RenewOutcome::LinkDown { .. } => ("link down", None),
        RenewOutcome::NoAddress { attempts, .. } => {
            ("no address", Some(format!("{attempts} reads")))
        }
    }
}

/// The renew as the modal shows it: a lease handed back is a result about the
/// ISP, not a failed write, and a link that never came back is a failure the user
/// has to see rather than a note.
fn renew_state(intent: WriteIntent, outcome: &RenewOutcome) -> WriteState {
    match outcome {
        RenewOutcome::Changed {
            before,
            after,
            secs,
        } => WriteState::Success {
            intent,
            note: format!("{before} → {after} in {secs} s"),
        },
        RenewOutcome::Unchanged { ip, secs } => WriteState::Success {
            intent,
            note: format!("{ip} again after {secs} s: the ISP kept the lease"),
        },
        RenewOutcome::LinkDown { why } => WriteState::Failed {
            intent,
            err: format!("the data connection did not come back: {why}"),
        },
        RenewOutcome::NoAddress { attempts, last_err } => WriteState::Failed {
            intent,
            err: match last_err {
                Some(e) => format!("no address after {attempts} reads: {e}"),
                None => format!("no address after {attempts} reads"),
            },
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The mock answers any password. The tests take it from the config rather
    /// than writing a second credential-shaped literal, which a scanner reads as
    /// a hard-coded password.
    fn cfg_for(mock: &crate::mock_cpe::MockCpe) -> Config {
        let mut cfg = Config::default();
        cfg.router.ip = mock.addr().to_string();
        cfg.router.password = format!("test-{}", mock.addr());
        cfg
    }

    /// The worker takes the password as its own argument, so a test hands it the
    /// value the config already carries.
    fn spawn_for(
        mock: &crate::mock_cpe::MockCpe,
        log: Option<PathBuf>,
    ) -> (Sender<Cmd>, Receiver<Ev>) {
        let cfg = cfg_for(mock);
        let password = cfg.router.password.clone();
        // The worker tests drive writes against the mock, so they hold the flag.
        spawn_at(cfg, password, log, true)
    }

    /// The cadence table the timing tests run, on a clock short enough for a
    /// unit test. The slow tiers are not whole multiples of the radio period:
    /// on a router the read durations jitter, so a slow deadline lands anywhere
    /// inside a radio period, and these offsets put it late in one, the phase
    /// that costs the most.
    fn quick_cadence(tier: Tier, refresh_ms: u64) -> Duration {
        let radio = refresh_ms.max(1);
        Duration::from_millis(match tier {
            Tier::Radio => radio,
            Tier::Clients => radio * 5 + radio * 9 / 10,
            Tier::Static => radio * 11 + radio * 8 / 10,
        })
    }

    /// What one timing run measured, all on the monotonic clock.
    #[derive(Debug)]
    struct Timing {
        radio_reads: usize,
        gaps: usize,
        longest_ms: u64,
        late_max_ms: u64,
        clients_ms: Vec<u64>,
        device_ms: Vec<u64>,
    }

    impl Timing {
        /// The worst radio silence may exceed the cadence by at most this
        /// much: the mock's own answer jitter, not a scheduling delay.
        fn on_time(&self, slack_ms: u64) -> bool {
            self.longest_ms > 0 && self.late_max_ms <= slack_ms
        }
    }

    /// Drive the worker against `mock` for `run` and measure the radio cadence
    /// from the mock's own request log: inter-arrival of `device/signal`,
    /// lateness against the cadence, the reads the missed-read rule counts, and
    /// how long each slow tier held the line.
    fn time_worker(
        mock: &crate::mock_cpe::MockCpe,
        cadence_ms: u64,
        run: Duration,
        drain: bool,
    ) -> Timing {
        let mut cfg = cfg_for(mock);
        cfg.app.refresh_ms = cadence_ms;
        cfg.app.timeout_ms = 5_000;
        let password = cfg.router.password.clone();
        let (cmd_tx, cmd_rx) = channel::<Cmd>();
        let (ev_tx, ev_rx) = channel::<Ev>();
        let worker = std::thread::spawn(move || {
            run_with(cfg, password, None, false, cmd_rx, ev_tx, quick_cadence)
        });
        let end = Instant::now() + run;
        while Instant::now() < end {
            if drain {
                while ev_rx.try_recv().is_ok() {}
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let (ack_tx, ack_rx) = std::sync::mpsc::sync_channel(0);
        let _ = cmd_tx.send(Cmd::Stop(ack_tx));
        let _ = ack_rx.recv_timeout(Duration::from_secs(10));
        let _ = worker.join();
        let log = mock.requests();
        // The first frame is one full collect; the cadence starts after it.
        let first_tier = log
            .iter()
            .position(|r| r.path.starts_with("/api/net/net-mode-list"))
            .map_or(0, |i| i + 1);
        let tail = &log[first_tier..];
        let signal: Vec<Instant> = tail
            .iter()
            .filter(|r| r.path.starts_with("/api/device/signal"))
            .filter_map(|r| r.end)
            .collect();
        let gaps_ms: Vec<u64> = signal
            .windows(2)
            .map(|w| w[1].duration_since(w[0]).as_millis() as u64)
            .collect();
        let span = |from: &str, to: &str| -> Vec<u64> {
            let mut out = Vec::new();
            let mut open: Option<Instant> = None;
            for r in tail {
                if r.path.starts_with(from) {
                    open = Some(r.start);
                }
                if r.path.starts_with(to) {
                    if let (Some(s), Some(e)) = (open.take(), r.end) {
                        out.push(e.duration_since(s).as_millis() as u64);
                    }
                }
            }
            out
        };
        Timing {
            radio_reads: signal.len(),
            gaps: gaps_ms
                .iter()
                .filter(|g| crate::network::radio::is_missed_read(**g, cadence_ms))
                .count(),
            longest_ms: gaps_ms.iter().copied().max().unwrap_or(0),
            late_max_ms: gaps_ms
                .iter()
                .map(|g| g.saturating_sub(cadence_ms))
                .max()
                .unwrap_or(0),
            clients_ms: span("/api/wlan/host-list", "/api/lan/HostInfo"),
            device_ms: span("/api/net/current-plmn", "/api/net/net-mode-list"),
        }
    }

    /// The scenarios of the cadence investigation, each against its own mock.
    /// Printed with `--nocapture`; the assertions are the regression guard.
    fn timing_scenario(
        name: &str,
        profile: crate::mock_cpe::Profile,
        delays: &[(&str, u64)],
        drain: bool,
    ) -> Timing {
        let _home = crate::test_env::isolate_data_home(&format!("worker-timing-{name}"));
        let mock = crate::mock_cpe::MockCpe::start(profile);
        for (prefix, ms) in delays {
            mock.delay(prefix, *ms);
        }
        let t = time_worker(&mock, 600, Duration::from_millis(15_000), drain);
        eprintln!("timing {name}: {t:?}");
        t
    }

    /// A slow client list delays the next radio read by its own duration on a
    /// single sequential session; the scheduler must not add the radio wait on
    /// top of it, so no radio silence passes the missed-read rule.
    #[test]
    #[ignore = "wall clock: 15 s against a live mock; run with --ignored"]
    fn a_slow_client_list_does_not_cost_a_radio_read() {
        let t = timing_scenario(
            "slow-clients",
            crate::mock_cpe::Profile::H122373,
            &[
                ("/api/device/signal", 100),
                ("/api/wlan/host-list", 400),
                ("/api/lan/HostInfo", 30),
            ],
            true,
        );
        assert!(t.clients_ms.iter().all(|ms| *ms >= 430), "{t:?}");
        assert!(t.radio_reads >= 8, "{t:?}");
        assert!(!t.device_ms.is_empty(), "the device tier never ran: {t:?}");
        assert_eq!(t.gaps, 0, "{t:?}");
        assert!(t.on_time(150), "{t:?}");
    }

    #[test]
    #[ignore = "wall clock: one 15 s run per scenario against a live mock; run with --ignored"]
    fn worker_timing_scenarios() {
        use crate::mock_cpe::Profile;
        let signal = ("/api/device/signal", 100);
        let clients = ("/api/wlan/host-list", 400);
        let device = ("/api/device/information", 400);
        // (name, profile, delays, UI drains events, gaps allowed). Every slow
        // read here fits inside the slack of one radio period, so a gap is the
        // scheduler's, except on the slow router: the device tier's endpoints
        // at 60 ms each take longer than one 600 ms radio period on one
        // session, so that silence is real, and it is measured, not hidden.
        let rows = [
            ("normal", Profile::H122373, vec![], true, false),
            (
                "slow-device",
                Profile::H122373,
                vec![signal, device],
                true,
                false,
            ),
            (
                "clients-and-device",
                Profile::H122373,
                vec![signal, clients, device],
                true,
                false,
            ),
            (
                "slow-router",
                Profile::H122373,
                vec![("/api/", 60)],
                true,
                true,
            ),
            (
                "client-failure",
                Profile::HostListReadError(500, "<response/>"),
                vec![signal],
                true,
                false,
            ),
            (
                "ui-not-draining",
                Profile::H122373,
                vec![signal, clients],
                false,
                false,
            ),
        ];
        for (name, profile, delays, drain, gaps_allowed) in rows {
            let t = timing_scenario(name, profile, &delays, drain);
            assert!(t.radio_reads >= 6, "{name}: {t:?}");
            assert!(
                !t.device_ms.is_empty(),
                "{name}: the device tier never ran: {t:?}"
            );
            if !gaps_allowed {
                assert_eq!(t.gaps, 0, "{name}: {t:?}");
                assert!(t.on_time(150), "{name}: {t:?}");
            }
        }
    }

    #[test]
    fn the_worker_settles_a_wifi_write() {
        let _home = crate::test_env::isolate_data_home("worker-wifi");
        let mock = crate::mock_cpe::MockCpe::start(crate::mock_cpe::Profile::WifiEcho);
        let (tx, rx) = spawn_for(&mock, None);
        let mut waited = 0u32;
        while mock.logins() == 0 && waited < 100 {
            std::thread::sleep(Duration::from_millis(50));
            waited += 1;
        }
        assert!(mock.logins() >= 1, "the worker never logged in");
        let intent = WriteIntent::SetWifi {
            index: "1".into(),
            on: false,
            last_on: false,
        };
        tx.send(Cmd::ApplyWifi {
            index: "1".into(),
            on: false,
            intent,
        })
        .unwrap();
        let settled = loop {
            match rx.recv_timeout(Duration::from_secs(30)).expect("an answer") {
                Ev::Write(st) if st.is_settled() => break st,
                _ => {}
            }
        };
        assert!(
            matches!(&settled, WriteState::Success { note, .. } if note.contains("verified")),
            "{settled:?}"
        );
    }

    #[test]
    fn stopping_the_worker_logs_out_before_acknowledging() {
        let _home = crate::test_env::isolate_data_home("worker-stop");
        let mock = crate::mock_cpe::MockCpe::start(crate::mock_cpe::Profile::H122373);
        let (tx, _rx) = spawn_for(&mock, None);

        // Give the worker its first login; it retries on its own schedule.
        let mut waited = 0u32;
        while mock.logins() == 0 && waited < 60 {
            std::thread::sleep(Duration::from_millis(50));
            waited += 1;
        }
        assert!(mock.logins() >= 1, "the worker never logged in");

        let (ack_tx, ack_rx) = std::sync::mpsc::sync_channel(0);
        tx.send(Cmd::Stop(ack_tx)).unwrap();
        ack_rx
            .recv_timeout(Duration::from_secs(3))
            .expect("the worker must acknowledge the stop");
        assert_eq!(
            mock.logouts(),
            1,
            "the TUI promised logout on quit, and only one session was open"
        );
    }

    #[test]
    fn changing_the_interval_takes_effect_without_a_respawn() {
        let _home = crate::test_env::isolate_data_home("worker-interval");
        let mock = crate::mock_cpe::MockCpe::start(crate::mock_cpe::Profile::H122373);
        let (tx, _rx) = spawn_for(&mock, None);

        let mut waited = 0u32;
        while mock.signals() == 0 && waited < 100 {
            std::thread::sleep(Duration::from_millis(50));
            waited += 1;
        }
        assert!(mock.signals() >= 1, "the worker never polled");

        tx.send(Cmd::SetInterval(600)).unwrap();
        let base = mock.signals();
        std::thread::sleep(Duration::from_millis(2000));
        let extra = mock.signals() - base;
        assert!(
            extra >= 2,
            "the new interval was ignored: {extra} polls in 2s at 600ms"
        );

        let (ack_tx, ack_rx) = std::sync::mpsc::sync_channel(0);
        tx.send(Cmd::Stop(ack_tx)).unwrap();
        let _ = ack_rx.recv_timeout(Duration::from_secs(3));
    }

    const SAMPLE: &str = "PING 1.1.1.1 (1.1.1.1) 56(84) bytes of data.\n\
64 bytes from 1.1.1.1: icmp_seq=1 ttl=57 time=12.3 ms\n\
64 bytes from 1.1.1.1: icmp_seq=2 ttl=57 time=12.5 ms\n\
\n--- 1.1.1.1 ping statistics ---\n\
3 packets transmitted, 3 received, 0% packet loss, time 2003ms\n\
rtt min/avg/max/mdev = 12.100/12.400/12.800/0.300 ms\n";

    #[test]
    fn parses_a_real_ping_summary() {
        let p = parse_ping("1.1.1.1", SAMPLE);
        assert_eq!(p.sent, 3);
        assert_eq!(p.received, 3);
        assert_eq!(p.loss_pct, 0);
        assert_eq!(p.avg_ms, Some(12.4));
        assert!(p.ok);
        assert_eq!(p.detail, "3/3 replies · 0% loss");
    }

    #[test]
    fn speed_guard() {
        let busy = AtomicBool::new(false);
        assert!(!speed_available(&busy));
        busy.store(true, std::sync::atomic::Ordering::Release);
        assert!(speed_available(&busy));
        assert!(
            PING_WARM_SECS
                + u64::from(PING_IDLE_COUNT + PING_RECOVERY_COUNT)
                    * PING_ATTEMPT_DEADLINE.as_secs()
                <= crate::speedtest::PING_BUDGET_SECS
        );
    }

    #[test]
    fn a_full_supervisor_answers_without_starting_ping() {
        use crate::network::probe::{ProbeSupervisor, PROBE_SLOTS};
        let sup = ProbeSupervisor::new(PROBE_SLOTS);
        let held: Vec<_> = (0..PROBE_SLOTS)
            .map(|_| sup.try_acquire().unwrap())
            .collect();
        let (tx, rx) = channel::<Ev>();
        let run = crate::network::ProbeRunId(7);
        spawn_ping(run, "192.0.2.1".into(), tx, &sup);
        match rx.try_recv() {
            Ok(Ev::Ping(r, out)) => {
                assert_eq!(r, run);
                assert!(!out.ok);
                assert_eq!(out.sent, 0, "nothing was sent");
                assert!(out.detail.contains("already running"), "{}", out.detail);
            }
            other => panic!("expected an immediate refusal, got {other:?}"),
        }
        assert_eq!(sup.in_use(), PROBE_SLOTS, "no slot was taken");
        drop(held);
    }

    #[test]
    fn parses_loss_and_no_reply() {
        let lossy = "--- 10.0.0.1 ping statistics ---\n3 packets transmitted, 1 received, 66% packet loss, time 2003ms\nrtt min/avg/max/mdev = 1.0/1.2/1.5/0.2 ms";
        let p = parse_ping("10.0.0.1", lossy);
        assert_eq!((p.sent, p.received, p.loss_pct), (3, 1, 66));
        assert!(p.ok);

        let dead = "--- 10.0.0.2 ping statistics ---\n3 packets transmitted, 0 received, 100% packet loss, time 2010ms";
        let p = parse_ping("10.0.0.2", dead);
        assert!(!p.ok);
        assert_eq!(p.avg_ms, None);
    }

    /// The thread, the run id, the events and the result, driven against the
    /// mock: a bare mpsc round-trip would pass even if `run` ignored the
    /// command.
    /// Whether this machine can run the probe the speed test's idle ping
    /// uses: `ping` from PATH with the same arguments, against loopback. A
    /// box without ping or without an ICMP socket answers no.
    fn icmp_available() -> bool {
        std::process::Command::new("ping")
            .args(ping_args(1, "127.0.0.1"))
            .env("LC_ALL", "C")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }

    /// Active endurance, local only: ICMP and TCP monitoring of 127.0.0.1 in
    /// continuous, periodic and manual runs, pauses, cancels, speed tests
    /// with their recovery against the mock CPE, and the App's own recording
    /// lifecycle (`toggle_recording`, a frame per router read, then
    /// `stop_recording`) on the schedule below, each file read back and checked.
    /// Every schedule runs on elapsed time, so a slow second never shifts
    /// it. Runs for `ROUTWATCH_ENDURANCE_SECS` and writes `active.csv` and
    /// `active.meta` to `ROUTWATCH_ENDURANCE_DIR`; recordings go under the
    /// isolated `XDG_DATA_HOME`.
    #[test]
    #[ignore = "a long local soak; set ROUTWATCH_ENDURANCE_SECS and ROUTWATCH_ENDURANCE_DIR"]
    fn active_endurance() {
        use crate::mock_cpe::{MockCpe, Profile};
        use std::io::Write as _;
        let (Some(secs), Some(dir)) = (
            std::env::var("ROUTWATCH_ENDURANCE_SECS")
                .ok()
                .and_then(|s| s.parse::<u64>().ok()),
            std::env::var_os("ROUTWATCH_ENDURANCE_DIR"),
        ) else {
            return;
        };
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        let proc_status = |key: &str| -> u64 {
            std::fs::read_to_string("/proc/self/status")
                .unwrap_or_default()
                .lines()
                .find(|l| l.starts_with(key))
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|v| v.parse().ok())
                .unwrap_or(0)
        };
        let fds = || std::fs::read_dir("/proc/self/fd").map_or(0, |d| d.count());
        let children = || {
            let me = std::process::id().to_string();
            std::fs::read_dir("/proc")
                .into_iter()
                .flatten()
                .flatten()
                .filter_map(|e| std::fs::read_to_string(e.path().join("stat")).ok())
                .filter(|s| {
                    s.rsplit_once(") ")
                        .and_then(|(_, rest)| rest.split_whitespace().nth(1))
                        == Some(me.as_str())
                })
                .count()
        };
        let cpe = MockCpe::start(Profile::H122373);
        let snap: crate::model::Snapshot =
            serde_json::from_str(include_str!("../fixtures/sample-snapshot.json")).unwrap();
        let mut app = crate::app::App::new(
            crate::theme::by_name("dark"),
            crate::theme::GraphStyle::Braille,
            crate::app::View::Full,
            100,
            2000,
        );
        app.select_tab(crate::app::Tab::Network);
        app.set_speed_cfg(crate::config::Speedtest {
            download_url: format!("http://{}/__down?bytes={{bytes}}", cpe.addr()),
            upload_url: format!("http://{}/__up", cpe.addr()),
            duration_secs: 2,
            max_mb: 5,
            upload_mb: 1,
            ..crate::config::Speedtest::default()
        });
        app.on_snapshot(snap.clone(), 10);
        app.net.target("127.0.0.1").unwrap();
        app.net.cycle(true);
        app.net.target("127.0.0.1").unwrap();
        let (tx, rx) = channel::<Ev>();
        let start = std::time::Instant::now();
        let mut csv = std::fs::File::create(dir.join("active.csv")).unwrap();
        writeln!(
            csv,
            "t_s,rss_kb,threads,fds,children,events,rates,samples,dropped,speed_runs,speed_done,recordings,recordings_ok,frames_rendered"
        )
        .unwrap();
        let sizes = [(80u16, 24u16), (120, 34), (160, 45), (200, 55)];
        let mut n = std::collections::BTreeMap::<&str, u64>::new();
        let mut failures: Vec<String> = Vec::new();
        // Stops the running recording through the App and checks the file:
        // every frame the recorder counted is in it, and the samples and
        // phase spans it carries are the ones the page measured.
        let finish = |app: &mut crate::app::App,
                      n: &mut std::collections::BTreeMap<&str, u64>,
                      failures: &mut Vec<String>| {
            let Some(r) = app.recorder.as_ref() else {
                return;
            };
            let path = r.path.clone();
            // The samples measured since the key press, which the file must
            // hold exactly once each.
            let since = r.since_ms;
            type Id = (u64, u32, u64, u64);
            let id = |s: &crate::network::NetworkSample| -> Id {
                (s.run.0, s.seq, s.at_unix_ms, s.mono_ms)
            };
            let want: std::collections::BTreeSet<Id> = app
                .net
                .all_samples()
                .filter(|s| s.at_unix_ms >= since)
                .map(id)
                .collect();
            let eligible = want.len();
            let page_spans: std::collections::BTreeSet<(u64, u64)> = app
                .net
                .phase_spans()
                .map(|s| (s.run.0, s.start_ms))
                .collect();
            app.stop_recording();
            let Ok(frames) = crate::record::load(&path) else {
                failures.push(format!("{}: unreadable", path.display()));
                return;
            };
            let samples: usize = frames
                .iter()
                .filter_map(|f| f.network.as_ref())
                .map(|x| x.samples.len())
                .sum();
            let spans: usize = frames
                .iter()
                .filter_map(|f| f.network.as_ref())
                .map(|x| x.spans.len())
                .sum();
            // Identity, not only count: every sample once, each one the page
            // measured since the key press, dated after it, in frame order;
            // every span once, and the replay places each span whose anchor
            // sample the file holds.
            let got: Vec<Id> = frames
                .iter()
                .filter_map(|f| f.network.as_ref())
                .flat_map(|x| x.samples.iter().map(id))
                .collect();
            let got_set: std::collections::BTreeSet<Id> = got.iter().copied().collect();
            if got_set.len() != got.len() {
                failures.push(format!(
                    "{}: {} duplicate samples",
                    path.display(),
                    got.len() - got_set.len()
                ));
            }
            if got_set != want {
                failures.push(format!(
                    "{}: {} samples missing, {} unexpected",
                    path.display(),
                    want.difference(&got_set).count(),
                    got_set.difference(&want).count()
                ));
            }
            if got.iter().any(|g| g.2 < since) {
                failures.push(format!(
                    "{}: a sample dated before the key press",
                    path.display()
                ));
            }
            if frames.windows(2).any(|p| p[1].at < p[0].at) {
                failures.push(format!("{}: frames out of order", path.display()));
            }
            let file_spans: Vec<(u64, u64)> = frames
                .iter()
                .filter_map(|f| f.network.as_ref())
                .flat_map(|x| x.spans.iter().map(|s| (s.run.0, s.start_ms)))
                .collect();
            let file_set: std::collections::BTreeSet<(u64, u64)> =
                file_spans.iter().copied().collect();
            if file_set.len() != file_spans.len() || !page_spans.is_subset(&file_set) {
                failures.push(format!(
                    "{}: spans {} written, {} distinct, {} on the page",
                    path.display(),
                    file_spans.len(),
                    file_set.len(),
                    page_spans.len()
                ));
            }
            let anchored: std::collections::BTreeSet<(u64, u64)> = file_set
                .iter()
                .copied()
                .filter(|(run, _)| {
                    frames
                        .iter()
                        .filter_map(|f| f.network.as_ref())
                        .flat_map(|x| x.samples.iter())
                        .any(|s| {
                            s.run.0 == *run
                                && matches!(s.phase, crate::network::MeasurePhase::SpeedTest(_))
                        })
                })
                .collect();
            let mut replay = crate::network::view::NetworkView::default();
            for f in &frames {
                replay.replay_frame(f.at, f.network.as_ref());
            }
            let restored: std::collections::BTreeSet<(u64, u64)> = replay
                .phase_spans()
                .map(|s| (s.run.0, s.start_ms))
                .collect();
            if restored != anchored {
                failures.push(format!(
                    "{}: replay restored {} of {} anchored spans",
                    path.display(),
                    restored.len(),
                    anchored.len()
                ));
            }
            *n.entry("verified_sample_ids").or_default() += got_set.len() as u64;
            *n.entry("restored_spans").or_default() += restored.len() as u64;
            let said = app.notice.as_ref().map(|x| x.0.clone()).unwrap_or_default();
            let counted = said
                .strip_prefix("recording stopped: ")
                .and_then(|s| s.split(' ').next())
                .and_then(|s| s.parse::<usize>().ok());
            if counted == Some(frames.len()) && samples == eligible && !said.contains("not written")
            {
                *n.entry("recordings_ok").or_default() += 1;
            } else {
                failures.push(format!(
                    "{said} / {} frames, {samples} of {eligible} samples",
                    frames.len()
                ));
            }
            *n.entry("recorded_samples").or_default() += samples as u64;
            *n.entry("recorded_spans").or_default() += spans as u64;
            let _ = std::fs::remove_file(&path);
        };
        let mut last = 0u64;
        while start.elapsed().as_secs() < secs {
            let now = start.elapsed().as_secs();
            // Each elapsed second since the last pass, once, so a long pass
            // never skips a scheduled step and never repeats one.
            for t in last + 1..=now {
                let net = &mut app.net;
                match t % 120 {
                    1 => {
                        net.mode = crate::network::engine::MeasureMode::Continuous;
                        net.start();
                    }
                    60 | 99 | 119 => net.cancel(),
                    61 => {
                        net.mode = crate::network::engine::MeasureMode::Periodic;
                        net.start();
                    }
                    100 => {
                        net.cycle(true);
                        net.mode = crate::network::engine::MeasureMode::Manual;
                        net.start();
                    }
                    _ => {}
                }
                if t % 420 == 200 {
                    net.monitor_pause();
                }
                if t % 420 == 230 {
                    net.monitor_resume();
                }
                if t % 180 == 60 && !app.speed_running {
                    let (id, cfg, cancel) = app.start_speed_test();
                    *n.entry("speed_runs").or_default() += 1;
                    spawn_speed(
                        cfg.clone(),
                        "127.0.0.1".into(),
                        id,
                        tx.clone(),
                        cancel,
                        Arc::new(AtomicBool::new(false)),
                    );
                }
                if t % 540 == 63 {
                    app.cancel_speed_test();
                }
                if t % 300 == 2 {
                    finish(&mut app, &mut n, &mut failures);
                    app.toggle_recording();
                    if app.recorder.is_some() {
                        *n.entry("recordings").or_default() += 1;
                    } else {
                        failures.push("recording did not start".into());
                    }
                }
                if t % 30 == 0 {
                    writeln!(
                        csv,
                        "{t},{},{},{},{},{},{},{},{},{},{},{},{},{}",
                        proc_status("VmRSS:"),
                        proc_status("Threads:"),
                        fds(),
                        children(),
                        app.net.events.len(),
                        app.net.rates.len(),
                        app.net.all_samples().count(),
                        app.net.store_counters().evicted,
                        n.get("speed_runs").unwrap_or(&0),
                        n.get("speed_done").unwrap_or(&0),
                        n.get("recordings").unwrap_or(&0),
                        n.get("recordings_ok").unwrap_or(&0),
                        n.get("frames_rendered").unwrap_or(&0),
                    )
                    .unwrap();
                    csv.flush().unwrap();
                }
            }
            last = now;
            app.net.drain();
            while let Ok(ev) = rx.try_recv() {
                match ev {
                    Ev::SpeedProgress(id, p) => app.on_speed_progress(id, p),
                    Ev::SpeedDone(id, res) => {
                        *n.entry("speed_done").or_default() += 1;
                        app.on_speed_done(id, res.map(|b| *b))
                    }
                    _ => {}
                }
            }
            app.speed_watchdog();
            // A router read each pass: the recording writes its frame with
            // the samples and phase spans measured since the last one.
            app.on_snapshot(snap.clone(), 10);
            app.net.page = (now % 6) as usize;
            let (w, h) = sizes[(now / 6 % 4) as usize];
            if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                crate::ui::render_to_string(&app, w, h)
            }))
            .is_err()
            {
                *n.entry("panics").or_default() += 1;
            }
            *n.entry("frames_rendered").or_default() += 1;
            std::thread::sleep(Duration::from_millis(1000));
        }
        // Shutdown: the last recording is finalised and checked like the
        // others, runs are cancelled and their threads waited for.
        finish(&mut app, &mut n, &mut failures);
        app.net.cancel();
        app.cancel_speed_test();
        let settle = std::time::Instant::now();
        while settle.elapsed() < Duration::from_secs(40) && (app.speed_running || children() > 0) {
            app.net.drain();
            while let Ok(ev) = rx.try_recv() {
                if let Ev::SpeedDone(id, res) = ev {
                    *n.entry("speed_done").or_default() += 1;
                    app.on_speed_done(id, res.map(|b| *b))
                }
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        let mut meta = format!("elapsed_s={}\n", start.elapsed().as_secs());
        for (k, v) in &n {
            meta.push_str(&format!("{k}={v}\n"));
        }
        meta.push_str(&format!(
            "children_at_end={}\nthreads_at_end={}\nfds_at_end={}\nspeed_running_at_end={}\nfailures={}\n",
            children(),
            proc_status("Threads:"),
            fds(),
            app.speed_running,
            failures.len()
        ));
        for f in &failures {
            meta.push_str(&format!("failure: {f}\n"));
        }
        std::fs::write(dir.join("active.meta"), meta).unwrap();
        assert_eq!(n.get("panics"), None, "no render panicked");
        assert!(failures.is_empty(), "{failures:#?}");
        assert_eq!(
            n.get("recordings"),
            n.get("recordings_ok"),
            "every recording verified"
        );
    }

    #[test]
    fn a_speed_test_sends_its_result_through_the_event_channel() {
        use crate::mock_cpe::{MockCpe, Profile};
        let icmp = icmp_available();
        let cpe = MockCpe::start(Profile::H122373);
        let (tx, rx) = channel();
        let cfg = crate::config::Speedtest {
            download_url: format!("http://{}/__down?bytes={{bytes}}", cpe.addr()),
            upload_url: format!("http://{}/__up", cpe.addr()),
            duration_secs: 1,
            max_mb: 5,
            upload_mb: 1,
            ..crate::config::Speedtest::default()
        };
        let ended = Arc::new(AtomicBool::new(false));
        spawn_speed(
            cfg,
            "127.0.0.1".into(),
            7,
            tx,
            Arc::new(AtomicBool::new(false)),
            ended.clone(),
        );
        let mut seen = Vec::new();
        loop {
            let out = rx.recv_timeout(Duration::from_secs(15)).expect("an answer");
            if let Ev::SpeedDone(id, res) = &out {
                assert_eq!(*id, 7, "the answer carries the run it belongs to");
                let run = res.as_ref().expect("a completed run");
                // The idle ping is measured before the first byte, so it is
                // always there; the loaded one is dropped when the transfer
                // ended before it could start, which this mock may do.
                assert_eq!(run.pings.host.as_deref(), Some("127.0.0.1"));
                if icmp {
                    assert!(
                        run.pings.idle.is_some(),
                        "the quiet ping runs before the transfer"
                    );
                } else {
                    assert!(
                        std::env::var_os("ROUTWATCH_EXPECT_ICMP").is_none(),
                        "ROUTWATCH_EXPECT_ICMP is set but ping to 127.0.0.1 does not answer"
                    );
                    eprintln!(
                        "idle ping not asserted: `ping {}` does not answer here \
                         (needs ping on PATH and an ICMP socket)",
                        ping_args(1, "127.0.0.1").join(" ")
                    );
                }
                assert!(
                    ended.load(std::sync::atomic::Ordering::Acquire),
                    "the run is marked over before its result is sent"
                );
                let latency = run.pings.latency.as_ref().expect("phases are measured");
                let idle = latency
                    .phase(crate::network::speed::SpeedPhase::IdleBaseline)
                    .expect("an idle phase");
                if icmp {
                    assert_eq!(idle.stats.attempts, PING_IDLE_COUNT);
                } else {
                    // No ping is a local failure, never counted as loss.
                    assert_eq!(idle.stats.replies, 0);
                    assert!(idle.stats.errors >= 1, "{:?}", idle.stats);
                    assert_eq!(idle.stats.loss_pct, None, "{:?}", idle.stats);
                }
                for span in &latency.timeline.spans {
                    assert!(span.start_ms <= span.end_ms);
                }
                break;
            }
            seen.push(out);
        }
        assert!(
            !seen.is_empty(),
            "a five megabyte transfer through the mock emits progress"
        );
    }

    /// The pause ends as soon as the speed thread marks its run over.
    #[test]
    fn resume_poll_clears_the_pause_when_the_run_ended() {
        let now = Instant::now();
        let held = Some(
            now + Duration::from_secs(crate::speedtest::worst_case_secs(&Default::default()) + 5),
        );
        let ended = AtomicBool::new(true);
        let after = resume_poll(held, &ended);
        assert_eq!(after, None);
        assert!(!pausing(after, now), "polling resumes at once");
    }

    #[test]
    fn resume_poll_keeps_the_pause_while_the_run_is_on() {
        let now = Instant::now();
        let held = Some(
            now + Duration::from_secs(crate::speedtest::worst_case_secs(&Default::default()) + 5),
        );
        let running = AtomicBool::new(false);
        assert_eq!(resume_poll(held, &running), held);
        assert!(pausing(resume_poll(held, &running), now));
    }

    /// A finished run's flag cannot cut short the next run's pause: each run
    /// carries a fresh flag, and the old one is not consulted again.
    #[test]
    fn resume_poll_pauses_a_second_run_again() {
        let now = Instant::now();
        let first = Arc::new(AtomicBool::new(false));
        first.store(true, std::sync::atomic::Ordering::Release);
        assert_eq!(
            resume_poll(Some(now + Duration::from_secs(5)), &first),
            None
        );
        let second = Arc::new(AtomicBool::new(false));
        let held = Some(
            now + Duration::from_secs(crate::speedtest::worst_case_secs(&Default::default()) + 5),
        );
        assert_eq!(
            resume_poll(held, &second),
            held,
            "the new run holds the loop"
        );
        // The default budget the pause falls back to, from the constants.
        let budget = crate::speedtest::worst_case_secs(&crate::config::Speedtest::default()) + 5;
        assert_eq!(budget, 134);
    }

    /// The poll pause expires on its own: nothing has to be sent back from the
    /// measuring thread for polling to resume.
    #[test]
    fn the_pause_expires_without_a_restore_message() {
        let now = Instant::now();
        assert!(!pausing(None, now), "no run, no pause");
        assert!(pausing(Some(now + Duration::from_secs(5)), now));
        assert!(
            !pausing(
                Some(now + Duration::from_secs(5)),
                now + Duration::from_secs(6)
            ),
            "past the budget the loop polls again"
        );
    }

    /// One renew through the real thread and the real mock: the arm has to send
    /// the two in-flight states, write one settled row and then ask for a fresh
    /// session, and a bare handler call would prove none of that.
    ///
    /// Returns the write states in order, whether a restart was asked for, and the
    /// events file the arm wrote.
    fn drive_renew(
        profile: crate::mock_cpe::Profile,
        name: &str,
    ) -> (Vec<WriteState>, bool, String) {
        let _home = crate::test_env::isolate_data_home(name);
        let mock = crate::mock_cpe::MockCpe::start(profile);
        let mut cfg = cfg_for(&mock);
        // The window only bounds the polling; the waits inside the renew are the
        // three seconds the device itself needs after the switch.
        cfg.app.verify_secs = 6;
        let log = crate::events::path().expect("a log path under the isolated home");
        let password = cfg.router.password.clone();
        let (tx, rx) = spawn_at(cfg, password, Some(log.clone()), true);

        // The command is answered after the first login, and this test wants the
        // renew it asked for rather than a reconnect.
        let mut waited = 0u32;
        while mock.logins() == 0 && waited < 100 {
            std::thread::sleep(Duration::from_millis(50));
            waited += 1;
        }
        assert!(mock.logins() >= 1, "the worker never logged in");

        tx.send(Cmd::Renew {
            intent: WriteIntent::RenewIp,
        })
        .unwrap();
        let mut states = Vec::new();
        let mut restart = false;
        loop {
            let ev = rx.recv_timeout(Duration::from_secs(30)).expect("an answer");
            match ev {
                Ev::Write(st) => {
                    let settled = st.is_settled();
                    states.push(st);
                    if settled {
                        break;
                    }
                }
                Ev::Session(SessionState::Restarting) => restart = true,
                _ => {}
            }
        }
        // The fresh session is asked for right after the settled state, so the
        // drain has to run past the write it was waiting for.
        while let Ok(ev) = rx.recv_timeout(Duration::from_secs(2)) {
            if matches!(ev, Ev::Session(SessionState::Restarting)) {
                restart = true;
                break;
            }
        }
        let (ack_tx, ack_rx) = std::sync::mpsc::sync_channel(0);
        let _ = tx.send(Cmd::Stop(ack_tx));
        let _ = ack_rx.recv_timeout(Duration::from_secs(3));

        let body = std::fs::read_to_string(&log).unwrap_or_default();
        (states, restart, body)
    }

    #[test]
    fn a_renew_that_keeps_the_lease_writes_one_settled_row() {
        let (states, restart, body) =
            drive_renew(crate::mock_cpe::Profile::RenewKeeps, "renew-keep");
        assert!(
            matches!(states.first(), Some(WriteState::Pending { .. })),
            "the modal has to say the write is in flight: {states:?}"
        );
        assert!(
            matches!(states.get(1), Some(WriteState::Verifying { .. })),
            "the wait is the only progress there is: {states:?}"
        );
        match states.last() {
            Some(WriteState::Success { note, .. }) => {
                assert!(note.contains("kept the lease"), "{note}");
            }
            other => panic!("a kept lease is a success, not a failure: {other:?}"),
        }
        assert!(restart, "the link went down, so the session is stale");
        assert_eq!(
            body.lines().filter(|l| l.contains("\"renew\"")).count(),
            1,
            "one renew, one row: {body}"
        );
        assert!(
            body.contains("unchanged"),
            "the row takes the verdict, not the silence: {body}"
        );
        assert!(
            !body.contains("203.0.113"),
            "the address must never reach the log: {body}"
        );
    }

    #[test]
    fn a_renew_that_changes_the_address_names_both() {
        let (states, _, body) = drive_renew(crate::mock_cpe::Profile::RenewChanges, "renew-change");
        match states.last() {
            Some(WriteState::Success { note, .. }) => {
                assert!(note.contains("203.0.113.77"), "{note}");
                assert!(note.contains("203.0.113.99"), "{note}");
            }
            other => panic!("a changed address is a success: {other:?}"),
        }
        assert!(body.contains("changed"), "{body}");
        assert!(
            !body.contains("203.0.113"),
            "the log keeps the verdict and the seconds, never the address: {body}"
        );
    }

    #[test]
    fn a_dead_link_after_a_renew_is_a_failure_not_a_note() {
        let (states, _, body) = drive_renew(crate::mock_cpe::Profile::RenewRefuses, "renew-dead");
        match states.last() {
            Some(WriteState::Failed { err, .. }) => {
                assert!(
                    err.contains("did not come back"),
                    "a link that never returned is a failure: {err}"
                );
            }
            other => panic!("expected a failure, got {other:?}"),
        }
        assert!(body.contains("link down"), "{body}");
    }

    /// Every write command, one of each, sent to a worker started without
    /// `--allow-write`: each is answered with a refusal and none reaches the
    /// device, while a read on the same worker still answers.
    #[test]
    fn the_worker_refuses_a_write_it_was_not_allowed() {
        let _home = crate::test_env::isolate_data_home("worker-read-only");
        let mock = crate::mock_cpe::MockCpe::start(crate::mock_cpe::Profile::H122373);
        let cfg = cfg_for(&mock);
        let password = cfg.router.password.clone();
        let (tx, rx) = spawn_at(cfg, password, None, false);
        let mut waited = 0u32;
        while mock.logins() == 0 && waited < 100 {
            std::thread::sleep(Duration::from_millis(50));
            waited += 1;
        }
        assert!(mock.logins() >= 1, "the worker never logged in");
        let writes_seen = || mock.posts() - mock.logins();
        let before = writes_seen();

        let bands = WriteIntent::ApplyBands {
            mode: "03".into(),
            bands: vec![1, 3],
            mask: "5".into(),
            option: None,
        };
        let cmds = vec![
            Cmd::ApplyBands {
                payload: BandPayload {
                    network_mode: "03".into(),
                    network_band: "5".into(),
                    lte_band: "5".into(),
                    network_option: None,
                },
                intent: bands,
                force: true,
            },
            Cmd::ApplyDns {
                primary: "192.0.2.1".into(),
                secondary: "192.0.2.2".into(),
                reset: false,
                intent: WriteIntent::SetDns {
                    primary: "192.0.2.1".into(),
                    secondary: "192.0.2.2".into(),
                },
            },
            Cmd::Renew {
                intent: WriteIntent::RenewIp,
            },
            Cmd::ApplyWifi {
                index: "1".into(),
                on: false,
                intent: WriteIntent::SetWifi {
                    index: "1".into(),
                    on: false,
                    last_on: false,
                },
            },
            Cmd::Restart,
            Cmd::SmsOp(crate::app::SmsPlan {
                op: crate::write::SmsOp::Delete,
                indices: vec!["40001".into()],
            }),
        ];
        let sent = cmds.len();
        for cmd in cmds {
            assert_eq!(write_policy(&cmd), WritePolicy::Write, "{cmd:?}");
            tx.send(cmd).unwrap();
        }
        let mut refusals = 0;
        while refusals < sent {
            match rx.recv_timeout(Duration::from_secs(10)).expect("a refusal") {
                Ev::Write(WriteState::Failed { err, .. }) => {
                    assert_eq!(err, WRITES_OFF);
                    refusals += 1;
                }
                Ev::Write(other) => panic!("a refused write moved on: {other:?}"),
                Ev::Error(e) if e.contains(WRITES_OFF) => refusals += 1,
                _ => {}
            }
        }
        assert_eq!(writes_seen(), before, "a refused write reached the device");
        assert_eq!(mock.sms_writes(), 0, "the inbox was changed");
        assert_eq!(mock.dhcp_posts(), 0, "dhcp settings were posted");
        assert_eq!(mock.link_downs(), 0, "the link was switched off");

        tx.send(Cmd::SmsList(1)).unwrap();
        let answered = loop {
            match rx.recv_timeout(Duration::from_secs(30)).expect("a page") {
                Ev::SmsPage { .. } => break true,
                Ev::Error(e) if e.contains(WRITES_OFF) => break false,
                _ => {}
            }
        };
        assert!(
            answered,
            "a read is not a write: the inbox list must answer"
        );
    }

    /// The fit rule at each edge: no history runs, a p95 past the period runs
    /// (it fits no slot), a p95 inside the slot runs, and a stage that does not
    /// fit waits at most `MAX_STAGE_DEFERRALS` periods.
    #[test]
    fn a_stage_waits_for_room_but_not_for_ever() {
        let ms = Duration::from_millis;
        let period = ms(2_000);
        assert!(stage_fits(None, ms(0), period, 0));
        assert!(stage_fits(Some(ms(2_001)), ms(0), period, 0));
        assert!(stage_fits(Some(ms(900)), ms(900), period, 0));
        assert!(!stage_fits(Some(ms(901)), ms(900), period, 0));
        assert!(!stage_fits(
            Some(ms(1_500)),
            ms(100),
            period,
            MAX_STAGE_DEFERRALS - 1
        ));
        assert!(stage_fits(
            Some(ms(1_500)),
            ms(100),
            period,
            MAX_STAGE_DEFERRALS
        ));
    }

    /// The p95 is over the most recent samples only, so one slow read ages out.
    #[test]
    fn the_stage_p95_follows_the_recent_reads() {
        let mut t = StageTimes::default();
        assert_eq!(t.p95(Tier::Clients, 0), None);
        t.push(Tier::Clients, 0, Duration::from_millis(2_300), true);
        for _ in 0..19 {
            t.push(Tier::Clients, 0, Duration::from_millis(400), true);
        }
        assert_eq!(t.p95(Tier::Clients, 0), Some(Duration::from_millis(400)));
        t.push(Tier::Clients, 0, Duration::from_millis(1_000), true);
        t.push(Tier::Clients, 0, Duration::from_millis(1_200), true);
        assert_eq!(t.p95(Tier::Clients, 0), Some(Duration::from_millis(1_000)));
        assert_eq!(t.p95(Tier::Clients, 1), None, "each stage keeps its own");
    }

    /// A held or failed stage does not size a slot: its duration goes to the
    /// failure ring, which the timing log reports, and the p95 keeps reading
    /// the answered reads only.
    #[test]
    fn a_failed_stage_does_not_lift_the_p95() {
        let mut t = StageTimes::default();
        for _ in 0..5 {
            t.push(Tier::Clients, 0, Duration::from_millis(400), true);
        }
        for _ in 0..5 {
            t.push(Tier::Clients, 0, Duration::from_millis(9_000), false);
        }
        assert_eq!(t.p95(Tier::Clients, 0), Some(Duration::from_millis(400)));
        assert_eq!(t.fail_p95_ms(Tier::Clients, 0), 9_000);
        assert_eq!(t.fail_p95_ms(Tier::Clients, 1), 0);
        // A stage that has only failed has no answered history, so it still
        // runs rather than waiting for room it cannot measure.
        let mut only_failed = StageTimes::default();
        only_failed.push(Tier::Static, 1, Duration::from_millis(9_000), false);
        assert_eq!(only_failed.p95(Tier::Static, 1), None);
        assert!(stage_fits(
            only_failed.p95(Tier::Static, 1),
            Duration::ZERO,
            Duration::from_millis(2_000),
            0
        ));
    }

    /// An extra stage is not judged on old answered history while its latest
    /// read failed: it waits for the next slot until a read answers again.
    #[test]
    fn a_failing_stage_gets_no_extra_place() {
        let mut t = StageTimes::default();
        for _ in 0..5 {
            t.push(Tier::Static, 3, Duration::from_millis(300), true);
        }
        assert_eq!(
            t.extra_p95(Tier::Static, 3),
            Some(Duration::from_millis(300))
        );
        t.push(Tier::Static, 3, Duration::from_millis(3_000), false);
        assert_eq!(t.extra_p95(Tier::Static, 3), None);
        assert!(!extra_stage_fits(
            t.extra_p95(Tier::Static, 3),
            Duration::from_secs(9),
            1
        ));
        t.push(Tier::Static, 3, Duration::from_millis(300), true);
        assert_eq!(
            t.extra_p95(Tier::Static, 3),
            Some(Duration::from_millis(300))
        );
    }

    /// The timing log names a held stage as held, neither ok nor an error.
    #[test]
    fn a_held_stage_is_logged_as_held() {
        let held: Result<headless::StageRead, ApiError> = Ok(headless::StageRead::Held("clients"));
        let answered: Result<headless::StageRead, ApiError> = Ok(headless::StageRead::Answered);
        let failed: Result<headless::StageRead, ApiError> = Err(ApiError::Busy(100004));
        assert_eq!(stage_result_kind(&held), "held");
        assert_eq!(stage_result_kind(&answered), "ok");
        assert_eq!(stage_result_kind(&failed), "busy");
    }

    /// Radio every period, one slow tier on a short cadence, the other never.
    fn clients_only(tier: Tier, refresh_ms: u64) -> Duration {
        match tier {
            Tier::Radio => Duration::from_millis(refresh_ms),
            Tier::Clients => Duration::from_millis(refresh_ms * 3),
            Tier::Static => Duration::from_secs(600),
        }
    }

    fn both_short(tier: Tier, refresh_ms: u64) -> Duration {
        match tier {
            Tier::Radio => Duration::from_millis(refresh_ms),
            Tier::Clients => Duration::from_millis(refresh_ms * 3),
            Tier::Static => Duration::from_millis(refresh_ms * 4),
        }
    }

    fn static_only(tier: Tier, refresh_ms: u64) -> Duration {
        match tier {
            Tier::Radio => Duration::from_millis(refresh_ms),
            Tier::Clients => Duration::from_secs(600),
            Tier::Static => Duration::from_millis(refresh_ms * 3),
        }
    }

    /// Poll `until` on the mock's request log, failing at `deadline`. The
    /// wait is on a condition, not a duration.
    fn wait_log(
        mock: &crate::mock_cpe::MockCpe,
        deadline: Instant,
        what: &str,
        until: impl Fn(&[crate::mock_cpe::Request]) -> Option<usize>,
    ) -> usize {
        loop {
            if let Some(i) = until(&mock.requests()) {
                return i;
            }
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The first answered request to `path` after `from`.
    fn answered_after(log: &[crate::mock_cpe::Request], from: usize, path: &str) -> Option<usize> {
        log.iter()
            .enumerate()
            .skip(from)
            .find(|(_, r)| r.path == path && r.end.is_some())
            .map(|(i, _)| i)
    }

    /// Run a slow tier until its first stage answered, change what the router
    /// holds, and send a Refresh before the second stage. Returns every
    /// snapshot the worker published after the Refresh, the moment it was
    /// sent, the tier stamp of the opening collect, and the write count.
    fn refresh_between_stages(
        tag: &str,
        cadences: Cadences,
        tier: Tier,
        first: &str,
        second: &str,
        swap: (&str, &str),
    ) -> (Vec<(Snapshot, TierStamp)>, Instant, Instant, usize) {
        let _home = crate::test_env::isolate_data_home(tag);
        let mock = crate::mock_cpe::MockCpe::start(crate::mock_cpe::Profile::H122373);
        let mut cfg = cfg_for(&mock);
        cfg.app.refresh_ms = 1_500;
        cfg.app.timeout_ms = 5_000;
        let password = cfg.router.password.clone();
        let (cmd_tx, cmd_rx) = channel::<Cmd>();
        let (ev_tx, ev_rx) = channel::<Ev>();
        let worker = std::thread::spawn(move || {
            run_with(cfg, password, None, false, cmd_rx, ev_tx, cadences)
        });
        let deadline = Instant::now() + Duration::from_secs(30);
        let opening = wait_log(&mock, deadline, "the opening collect", |log| {
            answered_after(log, 0, "/api/net/net-mode-list").map(|i| i + 1)
        });
        let stage0 = wait_log(&mock, deadline, "the first stage", |log| {
            answered_after(log, opening, first)
        });
        mock.set_route(swap.0, swap.1);
        let sent = Instant::now();
        cmd_tx.send(Cmd::Refresh).unwrap();
        let mut opened = None;
        let mut after = Vec::new();
        loop {
            assert!(
                Instant::now() < deadline,
                "the tier never landed after the refresh"
            );
            match ev_rx.recv_timeout(Duration::from_millis(50)) {
                Ok(Ev::Snapshot { snap, stamps, .. }) => {
                    opened.get_or_insert(stamps.get(tier).expect("opening stamp"));
                    if stamps.get(tier).is_some_and(|at| at > sent) {
                        after.push((*snap, stamps));
                        break;
                    }
                    after.push((*snap, stamps));
                }
                Ok(_) | Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => panic!("worker ended"),
            }
        }
        let (ack_tx, ack_rx) = std::sync::mpsc::sync_channel(0);
        let _ = cmd_tx.send(Cmd::Stop(ack_tx));
        let _ = ack_rx.recv_timeout(Duration::from_secs(10));
        let _ = worker.join();
        // The scenario holds only when the second stage of the first copy had
        // not started when the Refresh was sent.
        let log = mock.requests();
        if let Some(i) = answered_after(&log, stage0 + 1, second) {
            assert!(
                log[i].start > sent,
                "the second stage ran before the refresh: inconclusive"
            );
        }
        (
            after,
            sent,
            opened.expect("an opening snapshot"),
            // Login and logout are POSTs; anything else would be a write.
            mock.posts() - mock.logins() - mock.logouts(),
        )
    }

    const ONE_HOST: &str = "<response><Hosts><Host><HostName>new-host</HostName><IpAddress>192.168.8.109</IpAddress><MacAddress>02:00:00:00:00:09</MacAddress><WifiFrequency>5</WifiFrequency></Host></Hosts></response>";

    /// A Refresh between the Wi-Fi stage and the cable stage drops the half-read
    /// copy: the tier that lands holds only what the router held after the
    /// Refresh, and the list read before it is never merged.
    #[test]
    fn a_refresh_between_stages_drops_the_half_read_clients_tier() {
        let (snaps, sent, opened, posts) = refresh_between_stages(
            "refresh-clients",
            clients_only,
            Tier::Clients,
            "/api/wlan/host-list",
            "/api/lan/HostInfo",
            ("/api/wlan/host-list", ONE_HOST),
        );
        for (_, stamps) in &snaps {
            let at = stamps.get(Tier::Clients).unwrap();
            assert!(
                at == opened || at > sent,
                "a copy begun before the refresh was merged"
            );
        }
        let (last, _) = snaps.last().unwrap();
        let macs: Vec<_> = last.clients.iter().filter_map(|c| c.mac.clone()).collect();
        assert_eq!(macs, ["02:00:00:00:00:09"], "no ghost from the old list");
        assert!(last.wifi_read_at >= last.generated_at.saturating_sub(5));
        assert_eq!(posts, 0, "a refresh writes nothing");
    }

    /// The same for the device tier, cut between its first and second stage.
    #[test]
    fn a_refresh_between_stages_drops_the_half_read_device_tier() {
        let (snaps, sent, opened, posts) = refresh_between_stages(
            "refresh-device",
            static_only,
            Tier::Static,
            "/api/net/net-mode",
            "/api/device/temperature",
            (
                "/api/device/information",
                "<response><DeviceName>Swapped-CPE</DeviceName></response>",
            ),
        );
        for (_, stamps) in &snaps {
            let at = stamps.get(Tier::Static).unwrap();
            assert!(
                at == opened || at > sent,
                "a copy begun before the refresh was merged"
            );
        }
        let (last, _) = snaps.last().unwrap();
        assert_eq!(last.device.name.as_deref(), Some("Swapped-CPE"));
        assert_eq!(posts, 0);
    }

    /// A held refresh key coalesces until both slow tiers have started a read
    /// after the press it answers, so both land: a press every period must not
    /// restart the first stage for ever, nor starve the device tier.
    #[test]
    fn a_held_refresh_key_still_lands_both_slow_tiers() {
        let _home = crate::test_env::isolate_data_home("refresh-held");
        let mock = crate::mock_cpe::MockCpe::start(crate::mock_cpe::Profile::H122373);
        let mut cfg = cfg_for(&mock);
        cfg.app.refresh_ms = 600;
        cfg.app.timeout_ms = 5_000;
        let password = cfg.router.password.clone();
        let (cmd_tx, cmd_rx) = channel::<Cmd>();
        let (ev_tx, ev_rx) = channel::<Ev>();
        let worker = std::thread::spawn(move || {
            run_with(cfg, password, None, false, cmd_rx, ev_tx, both_short)
        });
        let deadline = Instant::now() + Duration::from_secs(30);
        let opening = wait_log(&mock, deadline, "the opening collect", |log| {
            answered_after(log, 0, "/api/net/net-mode-list").map(|i| i + 1)
        });
        // The opening collect is stamped after its last request closes, so the
        // key goes down only once its snapshot has arrived.
        loop {
            assert!(Instant::now() < deadline, "no opening snapshot");
            if let Ok(Ev::Snapshot { .. }) = ev_rx.recv_timeout(Duration::from_millis(50)) {
                break;
            }
        }
        // A held key repeats at about thirty presses a second.
        let repeat = Duration::from_millis(33);
        let first_press = Instant::now();
        let mut next_press = first_press;
        let mut landed = false;
        while !landed {
            assert!(
                Instant::now() < deadline,
                "a slow tier never landed under a held key"
            );
            if Instant::now() >= next_press {
                cmd_tx.send(Cmd::Refresh).unwrap();
                next_press += repeat;
            }
            let wait = next_press.saturating_duration_since(Instant::now());
            if let Ok(Ev::Snapshot { stamps, .. }) = ev_rx.recv_timeout(wait) {
                landed = [Tier::Clients, Tier::Static]
                    .iter()
                    .all(|t| stamps.get(*t).is_some_and(|at| at > first_press));
            }
        }
        let (ack_tx, ack_rx) = std::sync::mpsc::sync_channel(0);
        let _ = cmd_tx.send(Cmd::Stop(ack_tx));
        let _ = ack_rx.recv_timeout(Duration::from_secs(10));
        let _ = worker.join();
        let log = mock.requests();
        let paths: Vec<_> = log[opening..].iter().map(|r| r.path.as_str()).collect();
        assert!(
            answered_after(&log, opening, "/api/lan/HostInfo").is_some(),
            "{paths:?}"
        );
        assert_eq!(
            mock.posts(),
            mock.logins() + mock.logouts(),
            "login and logout only"
        );
    }

    /// A timing line names the tier, the stage's endpoints and a result class;
    /// an error's text, which can carry the router address, never appears.
    #[test]
    fn a_timing_line_carries_offsets_and_classes_only() {
        let read: Result<(), ApiError> = Err(ApiError::Network("192.0.2.1 timed out".into()));
        let line = timing_line(&EndpointTiming {
            at: 4_100,
            tier: Tier::Clients,
            stage: 0,
            deadline: 4_000,
            late_ms: 0,
            took_ms: 1_191,
            fail_p95_ms: 0,
            result: result_kind(&read),
        });
        assert_eq!(
            line,
            "at_ms=4100 tier=clients stage=0 endpoints=wlan/host-list deadline_ms=4000 \
             late_ms=0 took_ms=1191 fail_p95_ms=0 result=network"
        );
        assert!(!line.contains("192.0.2.1"));
    }

    /// The log file is created owner-only, appended to, and moved aside once
    /// it passes its cap, so two files bound it.
    #[test]
    fn the_timing_log_is_private_and_bounded() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("rw-timing-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("timing.log");
        append_timing(&path, "one").expect("append");
        append_timing(&path, "two").expect("append");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "one\ntwo\n");
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let f = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        f.set_len(TIMING_LOG_MAX_BYTES).unwrap();
        append_timing(&path, "three").expect("append after the cap");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "three\n");
        let rotated = dir.join("timing.log.1");
        assert_eq!(
            std::fs::metadata(&rotated).unwrap().len(),
            TIMING_LOG_MAX_BYTES
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Unset, the log has no path and a write touches nothing.
    #[test]
    fn an_unset_timing_log_writes_nothing() {
        let log = TimingLog {
            path: None,
            origin: Instant::now(),
        };
        let dir = std::env::temp_dir().join(format!("rw-timing-unset-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let cwd_before = std::fs::read_dir(&dir).unwrap().count();
        log.write(&EndpointTiming {
            at: 0,
            tier: Tier::Radio,
            stage: 0,
            deadline: 0,
            late_ms: 0,
            took_ms: 0,
            fail_p95_ms: 0,
            result: "ok",
        });
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), cwd_before);
        assert!(log.path.is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The policy table: one command of each kind, and the side it falls on.
    /// The match in `write_policy` already refuses to compile without a new
    /// variant; this pins which side each existing one is on.
    #[test]
    fn every_worker_command_has_a_write_policy() {
        let (ack, _ack_rx) = std::sync::mpsc::sync_channel(0);
        let intent = WriteIntent::RenewIp;
        let table = vec![
            (Cmd::Refresh, WritePolicy::Read),
            (Cmd::Pause(true), WritePolicy::Read),
            (Cmd::SetInterval(1_000), WritePolicy::Read),
            (Cmd::Stop(ack), WritePolicy::Read),
            (
                Cmd::Ping(crate::network::ProbeRunId(1), "192.0.2.1".into()),
                WritePolicy::Read,
            ),
            (
                Cmd::SpeedTest(
                    crate::config::Speedtest::default(),
                    "192.0.2.1".into(),
                    1,
                    Arc::new(AtomicBool::new(false)),
                ),
                WritePolicy::Read,
            ),
            (Cmd::Extras, WritePolicy::Read),
            (Cmd::Dump(PathBuf::from("dump.json")), WritePolicy::Read),
            (Cmd::SmsList(1), WritePolicy::Read),
            (
                Cmd::ApplyBands {
                    payload: BandPayload {
                        network_mode: "03".into(),
                        network_band: "5".into(),
                        lte_band: "5".into(),
                        network_option: None,
                    },
                    intent: intent.clone(),
                    force: false,
                },
                WritePolicy::Write,
            ),
            (
                Cmd::ApplyDns {
                    primary: String::new(),
                    secondary: String::new(),
                    reset: true,
                    intent: intent.clone(),
                },
                WritePolicy::Write,
            ),
            (
                Cmd::Renew {
                    intent: intent.clone(),
                },
                WritePolicy::Write,
            ),
            (
                Cmd::ApplyWifi {
                    index: "1".into(),
                    on: true,
                    intent,
                },
                WritePolicy::Write,
            ),
            (Cmd::Restart, WritePolicy::Write),
            (
                Cmd::SmsOp(crate::app::SmsPlan {
                    op: crate::write::SmsOp::MarkRead,
                    indices: vec!["40001".into()],
                }),
                WritePolicy::Write,
            ),
        ];
        for (cmd, want) in &table {
            assert_eq!(write_policy(cmd), *want, "{cmd:?}");
        }
    }
}
