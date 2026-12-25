//! Network measurements from this host: typed probe outcomes, run ownership and
//! bounded probe processes.
//!
//! The Huawei worker stays the only router session; this module never talks to
//! the router API. A probe answers one question about the path from this host
//! (ICMP echo or a TCP connect) and reports it as a [`NetworkSample`] whose
//! outcome says what happened, so a tool that could not run is never counted as
//! packet loss and a timeout never becomes an RTT. [`dns`] times a DNS server and
//! has its own report.

use serde::{Deserialize, Serialize};

pub mod dns;
pub mod engine;
pub mod host;
pub mod probe;
pub mod radio;
pub mod speed;
pub mod stats;
pub mod store;
pub mod topology;
pub mod view;

/// The id of one measurement run. A result carries the id of the run that
/// asked for it, so an answer for a replaced run can be told apart and dropped.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct ProbeRunId(pub u64);

/// What one probe attempt observed. Only `Success` carries an RTT.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProbeOutcome {
    /// An answer arrived; the sample carries its RTT.
    Success,
    /// The deadline passed before an answer.
    Timeout,
    /// The request was sent and no answer came back.
    NoReply,
    /// The target refused a TCP connection (it answered, with a reset).
    ConnectionRefused,
    /// A router on the path reported the destination unreachable.
    Unreachable,
    /// The host refused to let this process send the probe.
    PermissionDenied,
    /// The probe tool is not installed or could not be started.
    ToolUnavailable,
    /// The name did not resolve to an address.
    ResolutionFailed,
    /// The user or the run owner stopped the probe.
    Cancelled,
    /// Output this code could not read, or an error it has no class for.
    InternalError,
    /// No probe ran for this slot.
    NotMeasured,
}

impl ProbeOutcome {
    pub const ALL: [ProbeOutcome; 11] = [
        ProbeOutcome::Success,
        ProbeOutcome::Timeout,
        ProbeOutcome::NoReply,
        ProbeOutcome::ConnectionRefused,
        ProbeOutcome::Unreachable,
        ProbeOutcome::PermissionDenied,
        ProbeOutcome::ToolUnavailable,
        ProbeOutcome::ResolutionFailed,
        ProbeOutcome::Cancelled,
        ProbeOutcome::InternalError,
        ProbeOutcome::NotMeasured,
    ];

    pub fn is_success(self) -> bool {
        self == ProbeOutcome::Success
    }

    /// The probe left this host and no answer came back: the outcomes that
    /// count toward packet loss. A tool, permission or resolver failure never
    /// does, because nothing was sent.
    pub fn is_loss(self) -> bool {
        matches!(
            self,
            ProbeOutcome::Timeout | ProbeOutcome::NoReply | ProbeOutcome::Unreachable
        )
    }

    /// The probe never measured the path (local failure, cancel, no probe).
    pub fn is_local_failure(self) -> bool {
        matches!(
            self,
            ProbeOutcome::PermissionDenied
                | ProbeOutcome::ToolUnavailable
                | ProbeOutcome::ResolutionFailed
                | ProbeOutcome::InternalError
        )
    }

    pub fn label(self) -> &'static str {
        match self {
            ProbeOutcome::Success => "reply",
            ProbeOutcome::Timeout => "timeout",
            ProbeOutcome::NoReply => "no reply",
            ProbeOutcome::ConnectionRefused => "refused",
            ProbeOutcome::Unreachable => "unreachable",
            ProbeOutcome::PermissionDenied => "permission denied",
            ProbeOutcome::ToolUnavailable => "tool unavailable",
            ProbeOutcome::ResolutionFailed => "name did not resolve",
            ProbeOutcome::Cancelled => "cancelled",
            ProbeOutcome::InternalError => "internal error",
            ProbeOutcome::NotMeasured => "not measured",
        }
    }
}

/// The address family a probe used, read from the address it reached.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AddrFamily {
    V4,
    V6,
    /// No address was learned (the name did not resolve, the tool did not run).
    Unknown,
}

impl AddrFamily {
    pub fn of(addr: &str) -> AddrFamily {
        match addr.trim().parse::<std::net::IpAddr>() {
            Ok(std::net::IpAddr::V4(_)) => AddrFamily::V4,
            Ok(std::net::IpAddr::V6(_)) => AddrFamily::V6,
            Err(_) => AddrFamily::Unknown,
        }
    }
}

/// How a probe measured the path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProbeKind {
    /// ICMP echo through the system `ping`.
    Icmp,
    /// A TCP connect to a port: the time is the handshake, never an ICMP RTT.
    Tcp,
}

/// Which front end asked for the measurement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MeasureSource {
    Tui,
    Cli,
    SpeedTest,
    Replay,
}

/// Where in a run a sample was taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MeasurePhase {
    /// A probe on its own, outside any speed test.
    Standalone,
    /// A probe taken inside a speed run, in this phase.
    SpeedTest(speed::SpeedPhase),
}

/// What the target is to this host.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetKind {
    /// The CPE's own address from the config.
    Router,
    /// The default gateway this host routes through.
    HostGateway,
    /// A host the user typed.
    User,
    /// A host and port measured with a TCP connect.
    TcpEndpoint,
}

/// A probe target. `port` is set only for TCP.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ProbeTarget {
    pub kind: TargetKind,
    pub host: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
}

/// One probe attempt with everything needed to place it on a timeline.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NetworkSample {
    pub run: ProbeRunId,
    /// The attempt's position inside its run, from 1.
    pub seq: u32,
    pub target: ProbeTarget,
    /// The address the probe reached, when the tool reported it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub addr: Option<String>,
    pub family: AddrFamily,
    pub kind: ProbeKind,
    pub source: MeasureSource,
    pub phase: MeasurePhase,
    /// Wall clock when the attempt was sent, Unix milliseconds.
    pub at_unix_ms: u64,
    /// Monotonic milliseconds since the run started: ordering never depends
    /// on a wall clock that can step.
    pub mono_ms: u64,
    /// Present only when `outcome` is `Success`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rtt_ms: Option<f64>,
    pub outcome: ProbeOutcome,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub detail: String,
}

impl NetworkSample {
    /// A sample whose RTT survives only on `Success`, and a `Success` without a
    /// finite non-negative RTT is an `InternalError`: the two never disagree.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        run: ProbeRunId,
        seq: u32,
        target: ProbeTarget,
        addr: Option<String>,
        kind: ProbeKind,
        source: MeasureSource,
        phase: MeasurePhase,
        at_unix_ms: u64,
        mono_ms: u64,
        outcome: ProbeOutcome,
        rtt_ms: Option<f64>,
    ) -> NetworkSample {
        let family = addr
            .as_deref()
            .map(AddrFamily::of)
            .unwrap_or(AddrFamily::Unknown);
        let rtt = rtt_ms.filter(|v| v.is_finite() && *v >= 0.0);
        let (outcome, rtt_ms, detail) = match (outcome, rtt) {
            (ProbeOutcome::Success, Some(v)) => (ProbeOutcome::Success, Some(v), String::new()),
            (ProbeOutcome::Success, None) => (
                ProbeOutcome::InternalError,
                None,
                "a reply without a readable time".to_string(),
            ),
            (o, _) => (o, None, String::new()),
        };
        NetworkSample {
            run,
            seq,
            target,
            addr,
            family,
            kind,
            source,
            phase,
            at_unix_ms,
            mono_ms,
            rtt_ms,
            outcome,
            detail,
        }
    }

    pub fn with_detail(mut self, detail: impl Into<String>) -> NetworkSample {
        self.detail = detail.into();
        self
    }
}

/// The life of one probe. Terminal states never move again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProbeState {
    Requested,
    Queued,
    Running,
    Completed,
    Failed,
    TimedOut,
    Cancelled,
}

impl ProbeState {
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            ProbeState::Completed
                | ProbeState::Failed
                | ProbeState::TimedOut
                | ProbeState::Cancelled
        )
    }

    /// The legal moves: forward through the queue, and from any live state to
    /// a terminal one. A request can be refused or cancelled before it runs.
    pub fn can_move_to(self, next: ProbeState) -> bool {
        use ProbeState::*;
        matches!(
            (self, next),
            (Requested, Queued)
                | (Queued, Running)
                | (Requested | Queued, Failed | Cancelled)
                | (Running, Completed | Failed | TimedOut | Cancelled)
        )
    }

    /// Move to `next` when the move is legal; an illegal move leaves the state
    /// as it was and says so.
    pub fn advance(&mut self, next: ProbeState) -> bool {
        if self.can_move_to(next) {
            *self = next;
            true
        } else {
            false
        }
    }
}

/// Which run owns the next result. One run is current at a time: beginning a
/// new run replaces the old one, and a finished or closed run accepts nothing.
#[derive(Debug, Clone, Default)]
pub struct RunLedger {
    last: u64,
    current: Option<ProbeRunId>,
}

impl RunLedger {
    /// A fresh id, never issued before by this ledger, and now current.
    pub fn begin(&mut self) -> ProbeRunId {
        self.last += 1;
        let id = ProbeRunId(self.last);
        self.current = Some(id);
        id
    }

    pub fn current(&self) -> Option<ProbeRunId> {
        self.current
    }

    /// True when a result for `id` belongs to the current run.
    pub fn accepts(&self, id: ProbeRunId) -> bool {
        self.current == Some(id)
    }

    /// Take the final result of `id`: true once for the current run, false for
    /// a replaced, finished or closed one.
    pub fn finish(&mut self, id: ProbeRunId) -> bool {
        if self.accepts(id) {
            self.current = None;
            true
        } else {
            false
        }
    }

    /// Stop accepting results for the current run (a watchdog gave up on it).
    pub fn close(&mut self) {
        self.current = None;
    }
}

/// Unix milliseconds now; 0 when the clock is before 1970.
/// Run ids of speed-test attempts on the Network page start here, so a speed
/// run never shares an id (and a line) with a manual probe run.
pub const SPEED_RUN_BASE: u64 = 1 << 40;

pub fn unix_ms_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target() -> ProbeTarget {
        ProbeTarget {
            kind: TargetKind::User,
            host: "192.0.2.1".into(),
            port: None,
        }
    }

    fn sample(outcome: ProbeOutcome, rtt: Option<f64>) -> NetworkSample {
        NetworkSample::new(
            ProbeRunId(1),
            1,
            target(),
            Some("192.0.2.1".into()),
            ProbeKind::Icmp,
            MeasureSource::Tui,
            MeasurePhase::Standalone,
            1,
            0,
            outcome,
            rtt,
        )
    }

    #[test]
    fn only_a_success_carries_an_rtt() {
        for o in ProbeOutcome::ALL {
            let s = sample(o, Some(12.5));
            if o == ProbeOutcome::Success {
                assert_eq!(s.rtt_ms, Some(12.5));
            } else {
                assert_eq!(s.rtt_ms, None, "{o:?} must not carry a time");
                assert_eq!(s.outcome, o);
            }
        }
        let bad = sample(ProbeOutcome::Success, None);
        assert_eq!(bad.outcome, ProbeOutcome::InternalError);
        assert_eq!(bad.rtt_ms, None);
        let nan = sample(ProbeOutcome::Success, Some(f64::NAN));
        assert_eq!(nan.outcome, ProbeOutcome::InternalError);
    }

    #[test]
    fn local_failures_are_never_loss() {
        for o in ProbeOutcome::ALL {
            if o.is_local_failure()
                || o == ProbeOutcome::Cancelled
                || o == ProbeOutcome::NotMeasured
            {
                assert!(!o.is_loss(), "{o:?} sent nothing, so it is not loss");
            }
        }
        assert!(ProbeOutcome::Timeout.is_loss());
        assert!(ProbeOutcome::NoReply.is_loss());
        assert!(!ProbeOutcome::ConnectionRefused.is_loss());
    }

    #[test]
    fn the_family_follows_the_address() {
        assert_eq!(AddrFamily::of("192.0.2.1"), AddrFamily::V4);
        assert_eq!(AddrFamily::of("2001:db8::1"), AddrFamily::V6);
        assert_eq!(AddrFamily::of("example.invalid"), AddrFamily::Unknown);
        assert_eq!(
            sample(ProbeOutcome::Success, Some(1.0)).family,
            AddrFamily::V4
        );
        let none = NetworkSample::new(
            ProbeRunId(1),
            1,
            target(),
            None,
            ProbeKind::Tcp,
            MeasureSource::Cli,
            MeasurePhase::Standalone,
            1,
            0,
            ProbeOutcome::ResolutionFailed,
            None,
        );
        assert_eq!(none.family, AddrFamily::Unknown);
    }

    #[test]
    fn the_sample_shape_round_trips_with_snake_case_names() {
        let s = sample(ProbeOutcome::NoReply, None);
        let v = serde_json::to_value(&s).unwrap();
        assert_eq!(v["outcome"], "no_reply");
        assert_eq!(v["source"], "tui");
        assert_eq!(v["kind"], "icmp");
        assert_eq!(v["target"]["kind"], "user");
        assert!(v.get("rtt_ms").is_none());
        let back: NetworkSample = serde_json::from_value(v).unwrap();
        assert_eq!(back, s);
    }

    #[test]
    fn the_lifecycle_refuses_illegal_moves() {
        let mut s = ProbeState::Requested;
        assert!(!s.advance(ProbeState::Completed), "no result before it ran");
        assert!(s.advance(ProbeState::Queued));
        assert!(s.advance(ProbeState::Running));
        assert!(s.advance(ProbeState::Cancelled));
        assert!(
            !s.advance(ProbeState::Completed),
            "no Completed after Cancelled"
        );
        assert_eq!(s, ProbeState::Cancelled);
        for t in [
            ProbeState::Completed,
            ProbeState::Failed,
            ProbeState::TimedOut,
            ProbeState::Cancelled,
        ] {
            assert!(t.is_terminal());
            for n in [
                ProbeState::Requested,
                ProbeState::Queued,
                ProbeState::Running,
                ProbeState::Completed,
            ] {
                assert!(!t.can_move_to(n));
            }
        }
    }

    #[test]
    fn network_phase1() {
        // The ledger: unique ids, one current run, a replaced or closed run is
        // refused, and a run's final result is taken once.
        let mut ledger = RunLedger::default();
        let a = ledger.begin();
        let b = ledger.begin();
        assert_ne!(a, b);
        assert!(!ledger.accepts(a), "a replaced run is refused");
        assert!(ledger.finish(b));
        assert!(!ledger.finish(b), "a finished run is refused");
        let c = ledger.begin();
        ledger.close();
        assert!(!ledger.finish(c), "a closed run is refused");
        let mut seen = std::collections::HashSet::new();
        let mut l2 = RunLedger::default();
        for _ in 0..1000 {
            assert!(seen.insert(l2.begin()));
        }

        // The supervisor holds at most PROBE_SLOTS probes.
        assert_eq!(probe::PROBE_SLOTS, 4);
        let sup = probe::ProbeSupervisor::new(probe::PROBE_SLOTS);
        let held: Vec<_> = (0..probe::PROBE_SLOTS)
            .map(|_| sup.try_acquire().expect("a free slot"))
            .collect();
        assert!(sup.try_acquire().is_none(), "the fifth probe is refused");
        assert_eq!(sup.in_use(), 4);
        drop(held);
        assert_eq!(sup.in_use(), 0);

        // The App: a late ping for a replaced run is dropped, and the speed
        // watchdog raises the cancel flag and refuses the late answer.
        let mut app = crate::app::App::new(
            crate::theme::Theme::get("terminal"),
            crate::theme::GraphStyle::Braille,
            crate::app::View::Full,
            100,
            2000,
        );
        let first = app.ping_runs.begin();
        let second = app.ping_runs.begin();
        let outcome = |host: &str| crate::worker::PingOutcome {
            host: host.into(),
            sent: 1,
            received: 1,
            loss_pct: 0,
            avg_ms: Some(1.0),
            ok: true,
            detail: "1/1 replies".into(),
        };
        app.set_ping(first, outcome("late"));
        assert!(app.ping.is_none(), "a replaced run's answer is dropped");
        app.set_ping(second, outcome("current"));
        assert_eq!(app.ping.as_ref().map(|p| p.host.as_str()), Some("current"));

        let (run, _, cancel) = app.start_speed_test();
        let past = crate::speedtest::worst_case_secs(&app.speed_cfg) + 1;
        app.speed_started =
            std::time::Instant::now().checked_sub(std::time::Duration::from_secs(past));
        app.speed_watchdog();
        assert!(
            cancel.load(std::sync::atomic::Ordering::Relaxed),
            "the watchdog stops the thread it gave up on"
        );
        let result = crate::speedtest::SpeedResult::default();
        app.on_speed_done(
            run,
            Ok(crate::worker::SpeedRun {
                result,
                elapsed: std::time::Duration::from_secs(1),
                pings: crate::history::Pings::default(),
            }),
        );
        assert!(
            app.speed.is_none(),
            "a late answer after the watchdog is dropped"
        );
        assert!(app.history.is_empty(), "and it keeps no history row");
        assert!(!app.speed_running);
    }
}
