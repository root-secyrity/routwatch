//! The phases of a measured speed run and the latency inside each one.
//!
//! A ping attempt belongs to a phase only when its whole send-to-answer window
//! lies inside that phase's span, so an attempt that straddles the switch from
//! download to upload is counted in neither. A delta against the idle baseline
//! exists only when both sides carry at least two replies.

use super::stats::LatencyStats;
use super::{NetworkSample, ProbeKind, ProbeRunId, ProbeState};
use serde::{Deserialize, Serialize};

/// Where a speed run is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpeedPhase {
    /// The quiet window before the baseline, so a poll in flight can finish.
    Preparation,
    /// Pings with no transfer running.
    IdleBaseline,
    Download,
    Upload,
    /// After the transfer. No probe runs here yet, so it is always reported
    /// as not measured.
    Recovery,
    Completed,
}

/// How well a phase was measured.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PhaseCoverage {
    /// Every planned attempt landed inside the phase and at least two replied.
    Complete,
    /// At least two replies, but fewer attempts than planned.
    Partial,
    /// Attempts ran, but fewer than two replies: no figure is drawn from it.
    Insufficient,
    Cancelled,
    NotMeasured,
}

impl PhaseCoverage {
    /// Coverage from the planned attempts, the attempts attributed to the
    /// phase, their replies, and whether the run was cancelled in it. A cancel
    /// that lands after every planned attempt ran leaves the phase whole.
    pub fn of(planned: u32, attempts: u32, replies: u32, cancelled: bool) -> PhaseCoverage {
        if cancelled && attempts < planned {
            PhaseCoverage::Cancelled
        } else if attempts == 0 {
            PhaseCoverage::NotMeasured
        } else if replies < 2 {
            PhaseCoverage::Insufficient
        } else if attempts >= planned {
            PhaseCoverage::Complete
        } else {
            PhaseCoverage::Partial
        }
    }

    /// Enough replies to compare against another phase.
    pub fn usable(self) -> bool {
        matches!(self, PhaseCoverage::Complete | PhaseCoverage::Partial)
    }
}

/// One phase on the run's monotonic clock, in milliseconds since the run
/// started. `end_ms` is never before `start_ms`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PhaseSpan {
    pub phase: SpeedPhase,
    pub run: ProbeRunId,
    pub start_ms: u64,
    pub end_ms: u64,
    pub outcome: ProbeState,
    pub coverage: PhaseCoverage,
    pub cancelled: bool,
    /// Attempts attributed to this span.
    pub samples: u32,
}

/// The spans of one run, in order.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PhaseTimeline {
    pub spans: Vec<PhaseSpan>,
}

impl PhaseTimeline {
    /// Add a span; an end before the start is clamped to the start.
    pub fn push(&mut self, run: ProbeRunId, phase: SpeedPhase, start_ms: u64, end_ms: u64) {
        self.spans.push(PhaseSpan {
            phase,
            run,
            start_ms,
            end_ms: end_ms.max(start_ms),
            outcome: ProbeState::Completed,
            coverage: PhaseCoverage::NotMeasured,
            cancelled: false,
            samples: 0,
        });
    }

    /// The phase whose span holds the whole window `[start_ms, end_ms]`.
    pub fn contains(&self, start_ms: u64, end_ms: u64) -> Option<SpeedPhase> {
        self.spans
            .iter()
            .find(|s| s.start_ms <= start_ms && end_ms <= s.end_ms && s.start_ms < s.end_ms)
            .map(|s| s.phase)
    }

    pub fn span(&self, phase: SpeedPhase) -> Option<&PhaseSpan> {
        self.spans.iter().find(|s| s.phase == phase)
    }

    fn span_mut(&mut self, phase: SpeedPhase) -> Option<&mut PhaseSpan> {
        self.spans.iter_mut().find(|s| s.phase == phase)
    }
}

/// The latency of one phase.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PhaseLatency {
    pub phase: SpeedPhase,
    pub coverage: PhaseCoverage,
    pub stats: LatencyStats,
}

/// A run's latency under load: the spans, the figures per phase and the
/// deltas against the idle baseline. Stored on a history row as an optional
/// field; a row without it is a run from before phases were measured.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LoadedLatency {
    pub run: ProbeRunId,
    pub host: String,
    pub timeline: PhaseTimeline,
    pub phases: Vec<PhaseLatency>,
    /// Download P50 minus idle P50, ICMP, same host; only when both phases
    /// have at least two replies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download_delta_ms: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upload_delta_ms: Option<f64>,
}

impl LoadedLatency {
    /// Attribute `samples` (each with `mono_ms` at send and `end_ms` at
    /// answer) to the spans of `timeline`, and compute coverage and deltas.
    /// `planned` gives the attempts each phase was meant to run; a phase the
    /// run was cancelled in is `Cancelled`.
    pub fn build(
        run: ProbeRunId,
        host: &str,
        mut timeline: PhaseTimeline,
        samples: &[(NetworkSample, u64)],
        planned: &[(SpeedPhase, u32)],
        cancelled_in: Option<SpeedPhase>,
    ) -> LoadedLatency {
        let mut phases = Vec::new();
        for &(phase, want) in planned {
            let mine: Vec<NetworkSample> = samples
                .iter()
                .filter(|(s, end)| {
                    s.run == run
                        && s.kind == ProbeKind::Icmp
                        && s.target.host == host
                        && timeline.contains(s.mono_ms, *end) == Some(phase)
                })
                .map(|(s, _)| s.clone())
                .collect();
            let stats = LatencyStats::of(ProbeKind::Icmp, &mine);
            let cancelled = cancelled_in == Some(phase);
            let coverage = PhaseCoverage::of(want, stats.attempts, stats.replies, cancelled);
            if let Some(span) = timeline.span_mut(phase) {
                span.samples = stats.attempts;
                span.coverage = coverage;
                span.cancelled = coverage == PhaseCoverage::Cancelled;
                if span.cancelled {
                    span.outcome = ProbeState::Cancelled;
                }
            }
            phases.push(PhaseLatency {
                phase,
                coverage,
                stats,
            });
        }
        if !planned.iter().any(|(p, _)| *p == SpeedPhase::Recovery) {
            phases.push(PhaseLatency {
                phase: SpeedPhase::Recovery,
                coverage: PhaseCoverage::NotMeasured,
                stats: LatencyStats::default(),
            });
        }
        let p50 = |phase: SpeedPhase| {
            phases
                .iter()
                .find(|p| p.phase == phase && p.coverage.usable())
                .and_then(|p| p.stats.p50_ms)
        };
        let delta = |phase| match (p50(SpeedPhase::IdleBaseline), p50(phase)) {
            (Some(i), Some(l)) => Some(l - i),
            _ => None,
        };
        LoadedLatency {
            run,
            host: host.to_string(),
            download_delta_ms: delta(SpeedPhase::Download),
            upload_delta_ms: delta(SpeedPhase::Upload),
            timeline,
            phases,
        }
    }

    pub fn phase(&self, phase: SpeedPhase) -> Option<&PhaseLatency> {
        self.phases.iter().find(|p| p.phase == phase)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{MeasurePhase, MeasureSource, ProbeOutcome, ProbeTarget, TargetKind};
    use super::*;

    fn at(send: u64, end: u64, o: ProbeOutcome, rtt: Option<f64>) -> (NetworkSample, u64) {
        (
            NetworkSample::new(
                ProbeRunId(9),
                0,
                ProbeTarget {
                    kind: TargetKind::User,
                    host: "192.0.2.1".into(),
                    port: None,
                },
                None,
                ProbeKind::Icmp,
                MeasureSource::SpeedTest,
                MeasurePhase::Standalone,
                0,
                send,
                o,
                rtt,
            ),
            end,
        )
    }

    fn timeline() -> PhaseTimeline {
        let mut t = PhaseTimeline::default();
        let r = ProbeRunId(9);
        t.push(r, SpeedPhase::Preparation, 0, 2_000);
        t.push(r, SpeedPhase::IdleBaseline, 2_000, 6_000);
        t.push(r, SpeedPhase::Download, 6_000, 10_000);
        t.push(r, SpeedPhase::Upload, 10_000, 14_000);
        t
    }

    #[test]
    fn an_attempt_counts_only_inside_one_span() {
        let t = timeline();
        assert_eq!(t.contains(2_100, 2_200), Some(SpeedPhase::IdleBaseline));
        assert_eq!(t.contains(9_900, 10_100), None, "it straddles the switch");
        assert_eq!(t.contains(13_900, 14_100), None, "it outlived the transfer");
        let mut bad = PhaseTimeline::default();
        bad.push(ProbeRunId(1), SpeedPhase::Download, 50, 10);
        assert_eq!(bad.spans[0].end_ms, 50, "an end never precedes the start");
    }

    #[test]
    fn coverage_needs_two_replies() {
        use PhaseCoverage::*;
        assert_eq!(PhaseCoverage::of(3, 3, 3, false), Complete);
        assert_eq!(PhaseCoverage::of(3, 2, 2, false), Partial);
        assert_eq!(PhaseCoverage::of(3, 3, 1, false), Insufficient);
        assert_eq!(PhaseCoverage::of(3, 0, 0, false), NotMeasured);
        assert_eq!(PhaseCoverage::of(3, 2, 2, true), Cancelled);
        assert_eq!(PhaseCoverage::of(3, 3, 3, true), Complete, "a late cancel");
        assert!(!Insufficient.usable() && !Cancelled.usable() && !NotMeasured.usable());
    }

    #[test]
    fn network_phase3() {
        use ProbeOutcome::*;
        let samples = vec![
            at(2_100, 2_120, Success, Some(10.0)),
            at(3_100, 3_130, Success, Some(12.0)),
            at(4_100, 4_120, Success, Some(14.0)),
            at(5_100, 5_120, Success, Some(16.0)),
            at(6_500, 6_560, Success, Some(60.0)),
            at(7_500, 7_580, Success, Some(80.0)),
            at(8_500, 8_570, Success, Some(70.0)),
            at(9_990, 10_050, Success, Some(999.0)),
            at(10_500, 10_600, Success, Some(100.0)),
            at(11_500, 13_500, NoReply, None),
        ];
        let planned = [
            (SpeedPhase::IdleBaseline, 4),
            (SpeedPhase::Download, 3),
            (SpeedPhase::Upload, 3),
        ];
        let l = LoadedLatency::build(
            ProbeRunId(9),
            "192.0.2.1",
            timeline(),
            &samples,
            &planned,
            None,
        );
        let idle = l.phase(SpeedPhase::IdleBaseline).unwrap();
        assert_eq!(idle.coverage, PhaseCoverage::Complete);
        // Idle 10, 12, 14, 16: nearest-rank P50 is rank 2 = 12.
        assert_eq!(idle.stats.p50_ms, Some(12.0));
        let down = l.phase(SpeedPhase::Download).unwrap();
        assert_eq!(
            down.stats.attempts, 3,
            "the straddling attempt is in neither"
        );
        assert_eq!(down.stats.max_ms, Some(80.0));
        assert_eq!(down.coverage, PhaseCoverage::Complete);
        assert_eq!(l.download_delta_ms, Some(70.0 - 12.0));
        let up = l.phase(SpeedPhase::Upload).unwrap();
        assert_eq!(up.stats.replies, 1);
        assert_eq!(up.coverage, PhaseCoverage::Insufficient);
        assert_eq!(l.upload_delta_ms, None, "one reply is not a figure");
        let rec = l.phase(SpeedPhase::Recovery).unwrap();
        assert_eq!(rec.coverage, PhaseCoverage::NotMeasured);
        for s in &l.timeline.spans {
            assert!(s.start_ms <= s.end_ms);
            assert_eq!(s.run, ProbeRunId(9));
        }
        assert_eq!(l.timeline.span(SpeedPhase::Download).unwrap().samples, 3);

        // Cancelled in the download before its third attempt: that span says
        // so and gives no delta.
        let cut: Vec<_> = samples[..6].to_vec();
        let c = LoadedLatency::build(
            ProbeRunId(9),
            "192.0.2.1",
            timeline(),
            &cut,
            &planned,
            Some(SpeedPhase::Download),
        );
        assert_eq!(
            c.phase(SpeedPhase::Download).unwrap().coverage,
            PhaseCoverage::Cancelled
        );
        let span = c.timeline.span(SpeedPhase::Download).unwrap();
        assert!(span.cancelled);
        assert_eq!(span.outcome, ProbeState::Cancelled);
        assert_eq!(c.download_delta_ms, None);

        let late = LoadedLatency::build(
            ProbeRunId(9),
            "192.0.2.1",
            timeline(),
            &samples,
            &planned,
            Some(SpeedPhase::Download),
        );
        let completed = late.timeline.span(SpeedPhase::Download).unwrap();
        assert_eq!(completed.outcome, ProbeState::Completed);
        assert!(!completed.cancelled);
        assert_eq!(rec.stats, LatencyStats::default());

        // The shape round-trips.
        let v = serde_json::to_string(&l).unwrap();
        let back: LoadedLatency = serde_json::from_str(&v).unwrap();
        assert_eq!(back, l);

        // A history row: the new field is optional both ways.
        let entry = crate::history::Entry::from_result(
            &crate::speedtest::SpeedResult::default(),
            &crate::config::Speedtest::default(),
            crate::history::Source::Tui,
            None,
            crate::history::Pings {
                latency: Some(l.clone()),
                ..Default::default()
            },
            1_000,
            1_700_000_000,
        );
        let line = serde_json::to_value(&entry).unwrap();
        assert!(line.get("latency").is_some());
        let mut stripped = line.clone();
        stripped.as_object_mut().unwrap().remove("latency");
        let older: crate::history::Entry = serde_json::from_value(stripped).unwrap();
        assert_eq!(older.latency, None, "an older row reads with no phases");
        let mut legacy = entry.clone();
        legacy.latency = None;
        let text = serde_json::to_value(&legacy).unwrap();
        assert!(
            text.get("latency").is_none(),
            "nothing is written when absent"
        );
    }
}
