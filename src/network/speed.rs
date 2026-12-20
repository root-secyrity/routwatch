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
    /// After the transfer: a few attempts that show whether the latency came
    /// back to the baseline. The end of the window proves nothing by itself.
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

/// What the live speed panel shows, from cumulative byte counts.
///
/// The transfer reports the bytes of the current phase and the average rate
/// since the phase began; an average hides a drop from 120 to 20 Mbps for
/// most of a test. The interval rate here is the byte delta over the
/// monotonic time between two ticks. A tick closer than `MIN_STEP_MS` to the
/// last one is folded into the next interval, a phase change starts over,
/// and bytes that went backwards start a new baseline without a rate, so
/// no interval is invented.
/// One interval of the running speed test as the Speed & Quality charts
/// draw it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RatePoint {
    /// Wall-clock milliseconds of the tick, at the producer's time.
    pub at: u64,
    /// The interval rate, Mbit/s.
    pub mbps: f64,
    pub phase: crate::speedtest::Phase,
    /// The meter's time-weighted average of the phase at this tick (bytes
    /// over elapsed time), carried so no chart recomputes it from rates.
    pub avg: f64,
    /// The meter segment: a phase change or a counter or clock that went
    /// back starts a new one, and a chart never joins two segments.
    pub segment: u32,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SpeedMeter {
    pub phase: Option<crate::speedtest::Phase>,
    /// Bytes of the current phase.
    pub bytes: u64,
    /// Milliseconds since the phase's first tick.
    pub elapsed_ms: u64,
    /// The last interval rate, Mbit/s.
    pub current: Option<f64>,
    /// Bytes over elapsed time since the phase's first tick, Mbit/s.
    pub average: Option<f64>,
    /// The highest interval rate of the phase, Mbit/s.
    pub peak: Option<f64>,
    /// The phase this run finished before the current one, with its
    /// average and peak, so the download still has its figures while the
    /// upload runs.
    pub last_phase: Option<(crate::speedtest::Phase, Option<f64>, Option<f64>)>,
    /// How the run ended (`Completed`, `Partial`, `Cancelled`, `Failed`),
    /// `None` while it runs or before any run.
    pub ended: Option<&'static str>,
    /// Counts the baselines this meter started: a phase change or a counter
    /// or clock regression begins a new segment.
    pub segment: u32,
    first: Option<(u64, u64)>,
    last: Option<(u64, u64)>,
}

impl SpeedMeter {
    pub const MIN_STEP_MS: u64 = 100;

    /// Take a tick: `bytes` of `phase` at `mono_ms`. Returns the new interval
    /// rate when one could be measured.
    pub fn tick(
        &mut self,
        phase: crate::speedtest::Phase,
        bytes: u64,
        mono_ms: u64,
    ) -> Option<f64> {
        if self.phase != Some(phase) {
            let finished = self
                .phase
                .map(|p| (p, self.average, self.peak))
                .or(self.last_phase);
            *self = SpeedMeter {
                phase: Some(phase),
                last_phase: finished,
                segment: self.segment + 1,
                ..Default::default()
            };
        }
        let Some((t0, b0)) = self.first else {
            self.first = Some((mono_ms, bytes));
            self.last = Some((mono_ms, bytes));
            self.bytes = bytes;
            return None;
        };
        let (lt, lb) = self.last.unwrap_or((t0, b0));
        if bytes == 0 && lb == 0 {
            // Still before the first byte: the baseline moves with the clock
            // so the wait is not counted as a measured zero rate.
            if mono_ms >= lt {
                self.first = Some((mono_ms, 0));
                self.last = Some((mono_ms, 0));
                return None;
            }
        }
        if bytes < lb || mono_ms < lt {
            // A counter or a clock that went back: a new baseline, no rate.
            // The window the figures were measured over is gone, so the
            // average, the peak and the elapsed time go with it: keeping them
            // would print a figure from bytes the new baseline no longer holds.
            self.first = Some((mono_ms, bytes));
            self.last = Some((mono_ms, bytes));
            self.bytes = bytes;
            self.elapsed_ms = 0;
            self.current = None;
            self.average = None;
            self.peak = None;
            self.segment += 1;
            return None;
        }
        self.bytes = bytes;
        self.elapsed_ms = mono_ms - self.first.map_or(mono_ms, |f| f.0);
        let dt = mono_ms - lt;
        if dt < Self::MIN_STEP_MS {
            return None;
        }
        let rate = (bytes - lb) as f64 * 8.0 / dt as f64 / 1000.0;
        self.last = Some((mono_ms, bytes));
        let (ft, fb) = self.first.unwrap_or((t0, b0));
        if mono_ms > ft {
            self.average = Some((bytes - fb) as f64 * 8.0 / (mono_ms - ft) as f64 / 1000.0);
        }
        self.current = Some(rate);
        self.peak = Some(self.peak.map_or(rate, |p| p.max(rate)));
        Some(rate)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{MeasurePhase, MeasureSource, ProbeOutcome, ProbeTarget, TargetKind};
    use super::*;

    #[test]
    fn the_meter_shows_a_drop_the_average_hides() {
        use crate::speedtest::Phase;
        let mut m = SpeedMeter::default();
        let (mut t, mut b) = (0u64, 0u64);
        let mut cumulative = 0.0;
        assert_eq!(
            m.tick(Phase::Download, 0, 0),
            None,
            "the first tick has no interval"
        );
        // 5 s at 120 Mbit/s, then 5 s at 20 Mbit/s, ticks every 250 ms.
        for k in 1..=40u64 {
            let mbps = if k <= 20 { 120.0 } else { 20.0 };
            t += 250;
            b += (mbps * 1e6 / 8.0 * 0.25) as u64;
            m.tick(Phase::Download, b, t);
            cumulative = crate::speedtest::rate_bps(b, std::time::Duration::from_millis(t)) / 1e6;
        }
        assert!((m.current.unwrap() - 20.0).abs() < 0.01, "{:?}", m.current);
        assert!((m.peak.unwrap() - 120.0).abs() < 0.01);
        assert!((m.average.unwrap() - 70.0).abs() < 0.01);
        assert!(
            cumulative > 60.0,
            "the cumulative gauge still read {cumulative}"
        );
        assert_eq!(m.elapsed_ms, 10_000);
    }

    #[test]
    fn the_meter_keeps_the_finished_phase() {
        use crate::speedtest::Phase;
        let mut m = SpeedMeter::default();
        m.tick(Phase::Download, 0, 0);
        m.tick(Phase::Download, 5_000_000, 1000);
        m.tick(Phase::Download, 10_000_000, 2000);
        assert_eq!(m.last_phase, None, "nothing finished yet");
        // The first upload tick has no interval of its own yet.
        assert_eq!(m.tick(Phase::Upload, 0, 2100), None);
        assert_eq!(m.phase, Some(Phase::Upload));
        assert_eq!(m.current, None, "the download rate is not an upload rate");
        let (p, avg, peak) = m.last_phase.expect("the download is kept");
        assert_eq!(p, Phase::Download);
        assert!((avg.unwrap() - 40.0).abs() < 1e-9, "{avg:?}");
        assert!((peak.unwrap() - 40.0).abs() < 1e-9, "{peak:?}");
        m.tick(Phase::Upload, 2_500_000, 3100);
        assert!((m.current.unwrap() - 20.0).abs() < 1e-9);
        assert_eq!(m.last_phase.map(|l| l.0), Some(Phase::Download));
    }

    #[test]
    fn irregular_ticks_resets_and_phases_never_invent_a_rate() {
        use crate::speedtest::Phase;
        let mut m = SpeedMeter::default();
        m.tick(Phase::Download, 0, 1000);
        assert_eq!(
            m.tick(Phase::Download, 50_000, 1040),
            None,
            "too close: folded"
        );
        let r = m.tick(Phase::Download, 125_000, 2000).unwrap();
        assert!(
            (r - 1.0).abs() < 1e-9,
            "125 kB over 1 s is 1 Mbit/s, got {r}"
        );
        // A missing tick: the next interval is simply longer.
        let r = m.tick(Phase::Download, 625_000, 6000).unwrap();
        assert!((r - 1.0).abs() < 1e-9);
        assert_eq!(m.tick(Phase::Download, 10, 6500), None, "bytes went back");
        assert_eq!(m.current, None);
        assert_eq!(
            m.tick(Phase::Upload, 999, 7000),
            None,
            "a new phase starts over"
        );
        assert_eq!((m.peak, m.average, m.bytes), (None, None, 999));
        // Zero bytes over an interval is a measured zero, not a gap.
        assert_eq!(m.tick(Phase::Upload, 999, 8000), Some(0.0));
    }

    #[test]
    fn a_regression_starts_a_clean_segment() {
        use crate::speedtest::Phase;
        let mut m = SpeedMeter::default();
        m.tick(Phase::Download, 0, 0);
        m.tick(Phase::Download, 1_500_000, 100);
        m.tick(Phase::Download, 3_750_000, 1000);
        assert_eq!(m.current, Some(20.0));
        assert!((m.average.unwrap() - 30.0).abs() < 0.01);
        assert!((m.peak.unwrap() - 120.0).abs() < 0.01);
        // The byte counter goes back: a new baseline, no rate.
        let before = m.segment;
        assert_eq!(m.tick(Phase::Download, 10, 1100), None);
        assert_eq!(m.segment, before + 1, "the regression opens a new segment");
        assert_eq!(m.current, None, "no interval survives the regression");
        assert_eq!(
            (m.average, m.peak, m.elapsed_ms),
            (None, None, 0),
            "the new baseline keeps nothing: average {:?}, peak {:?}, elapsed {}",
            m.average,
            m.peak,
            m.elapsed_ms
        );
    }

    /// Zero-byte ticks reach the meter through the App: a
    /// zero before the first byte moves the baseline without a rate, a
    /// counter that falls to zero opens a new segment, and the chart never
    /// joins the two segments.
    #[test]
    fn a_zero_counter_reset_through_the_app_path() {
        use crate::speedtest::Phase;
        let mut a = crate::app::App::new(
            crate::theme::by_name("dark"),
            crate::theme::GraphStyle::Braille,
            crate::app::View::Full,
            100,
            2000,
        );
        let (id, _, _) = a.start_speed_test();
        let p = |phase, bytes| crate::speedtest::SpeedProgress {
            phase,
            bytes,
            rate_bps: 0.0,
        };
        // Two zeros before the first byte: no rate, no zero measured.
        a.on_speed_progress_at(id, p(Phase::Download, 0), 0);
        a.on_speed_progress_at(id, p(Phase::Download, 0), 400);
        assert!(a.net.rates.is_empty(), "a wait is not a zero rate");
        a.on_speed_progress_at(id, p(Phase::Download, 1_000_000), 1400);
        assert_eq!(
            a.speed_meter.current,
            Some(8.0),
            "measured from the last zero"
        );
        let seg = a.speed_meter.segment;
        // The counter falls to zero, then climbs.
        a.on_speed_progress_at(id, p(Phase::Download, 0), 1500);
        assert_eq!(a.speed_meter.current, None, "the reset clears the interval");
        assert_eq!(a.speed_meter.segment, seg + 1, "the reset opens a segment");
        a.on_speed_progress_at(id, p(Phase::Download, 2_000_000), 1900);
        assert_eq!(a.speed_meter.current, Some(40.0));
        let segs: Vec<u32> = a.net.rate_avg.iter().map(|r| r.1).collect();
        assert_eq!(segs, vec![seg, seg + 1], "two segments, never one line");
        // A smaller positive counter is a reset too.
        a.on_speed_progress_at(id, p(Phase::Download, 500_000), 2300);
        assert_eq!(a.speed_meter.segment, seg + 2);
        // A phase that opens with zero bytes starts its own baseline.
        a.on_speed_progress_at(id, p(Phase::Upload, 0), 2400);
        a.on_speed_progress_at(id, p(Phase::Upload, 250_000), 2900);
        assert_eq!(a.speed_meter.current, Some(4.0));
        assert_eq!(a.speed_meter.last_phase.map(|l| l.0), Some(Phase::Download));
        // A restart after cancel starts clean.
        a.cancel_speed_test();
        a.on_speed_done(id, Err("cancelled".into()));
        let (id2, _, _) = a.start_speed_test();
        a.on_speed_progress_at(id2, p(Phase::Download, 0), 0);
        assert!(a.net.rates.is_empty() && a.speed_meter.current.is_none());
    }

    #[test]
    fn a_clock_regression_through_the_app_path() {
        use crate::speedtest::Phase;
        let mut a = crate::app::App::new(
            crate::theme::by_name("dark"),
            crate::theme::GraphStyle::Braille,
            crate::app::View::Full,
            100,
            2000,
        );
        let (id, _, _) = a.start_speed_test();
        let p = |bytes| crate::speedtest::SpeedProgress {
            phase: Phase::Download,
            bytes,
            rate_bps: 0.0,
        };
        // A stamped tick after an unstamped one: `produced_at` returns the
        // producer clock, the fallback returns the later drain clock.
        a.on_speed_progress_at(id, p(1), 0);
        a.on_speed_progress_at(id, p(1_500_000), 100);
        a.on_speed_progress_at(id, p(3_750_000), 1000);
        assert!((a.speed_meter.average.unwrap() - 30.0).abs() < 0.01);
        a.on_speed_progress_at(id, p(3_750_001), 900);
        let m = &a.speed_meter;
        assert_eq!(m.current, None);
        assert_eq!(
            (m.average, m.peak, m.elapsed_ms),
            (None, None, 0),
            "average {:?}, peak {:?}, elapsed {}",
            m.average,
            m.peak,
            m.elapsed_ms
        );
    }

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
    fn recovery_is_measured_when_planned_and_never_assumed() {
        use ProbeOutcome::*;
        let mut t = timeline();
        t.push(ProbeRunId(9), SpeedPhase::Recovery, 14_000, 18_000);
        let full = [
            at(14_100, 14_130, Success, Some(30.0)),
            at(15_100, 15_120, Success, Some(18.0)),
            at(16_100, 16_115, Success, Some(13.0)),
            at(17_100, 17_112, Success, Some(12.0)),
        ];
        let planned = [(SpeedPhase::IdleBaseline, 4), (SpeedPhase::Recovery, 4)];
        let l = LoadedLatency::build(ProbeRunId(9), "192.0.2.1", t.clone(), &full, &planned, None);
        let rec = l.phase(SpeedPhase::Recovery).unwrap();
        assert_eq!(rec.coverage, PhaseCoverage::Complete);
        assert_eq!(rec.stats.replies, 4);
        assert_eq!(l.timeline.span(SpeedPhase::Recovery).unwrap().samples, 4);
        // One reply in the window: the phase says so instead of a figure.
        let one = [
            at(14_100, 14_130, Success, Some(30.0)),
            at(15_100, 17_100, NoReply, None),
        ];
        let l = LoadedLatency::build(ProbeRunId(9), "192.0.2.1", t.clone(), &one, &planned, None);
        assert_eq!(
            l.phase(SpeedPhase::Recovery).unwrap().coverage,
            PhaseCoverage::Insufficient
        );
        // A cancel inside the window marks Recovery, not the transfer.
        let l = LoadedLatency::build(
            ProbeRunId(9),
            "192.0.2.1",
            t,
            &full[..2],
            &planned,
            Some(SpeedPhase::Recovery),
        );
        assert_eq!(
            l.phase(SpeedPhase::Recovery).unwrap().coverage,
            PhaseCoverage::Cancelled
        );
    }

    #[test]
    fn the_meter_follows_a_drop_and_the_return() {
        use crate::speedtest::Phase;
        let mut m = SpeedMeter::default();
        m.tick(Phase::Download, 0, 0);
        let (mut t, mut b) = (0u64, 0u64);
        let mut seen = Vec::new();
        // 120, then 20, then 120 Mbit/s, 4 s each, ticks every 250 ms.
        for k in 1..=48u64 {
            let mbps = match k {
                1..=16 => 120.0,
                17..=32 => 20.0,
                _ => 120.0,
            };
            t += 250;
            b += (mbps * 1e6 / 8.0 * 0.25) as u64;
            seen.push(m.tick(Phase::Download, b, t).unwrap());
        }
        assert!(
            (seen[20] - 20.0).abs() < 0.01,
            "the drop shows: {}",
            seen[20]
        );
        assert!((seen[47] - 120.0).abs() < 0.01, "and the return");
        // The phase average over the whole run, (120 + 20 + 120) / 3.
        let avg = m.average.unwrap();
        assert!((avg - 260.0 / 3.0).abs() < 0.01, "{avg}");
        assert!(
            seen[20] < avg - 50.0,
            "the interval rate is not the average"
        );
        assert!((m.peak.unwrap() - 120.0).abs() < 0.01);
        // The saved result is computed elsewhere from total bytes and time;
        // the meter's bytes and elapsed agree with it.
        let saved = crate::speedtest::rate_bps(b, std::time::Duration::from_millis(t)) / 1e6;
        assert!((saved - avg).abs() < 0.01);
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
