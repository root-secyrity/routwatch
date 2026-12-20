//! Radio context for measurements, the events a reader can line up against a
//! latency chart, the optional network appendix of a recorded frame, and the
//! data a chart draws from.
//!
//! Nothing here claims a cause. A radio change and a latency change that fall
//! together are two observations; an event built from a threshold says it is
//! inferred.

use std::collections::VecDeque;

use serde::{Deserialize, Deserializer, Serialize};

use super::speed::PhaseSpan;
use super::{NetworkSample, ProbeKind, ProbeOutcome, ProbeRunId, ProbeTarget};

/// The closed range one metric may take, both ends included.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MetricRange {
    pub lo: f32,
    pub hi: f32,
}

impl MetricRange {
    const fn union(&self, o: &MetricRange) -> MetricRange {
        MetricRange {
            lo: self.lo.min(o.lo),
            hi: self.hi.max(o.hi),
        }
    }

    pub fn holds(&self, v: f32) -> bool {
        v.is_finite() && v >= self.lo && v <= self.hi
    }
}

/// One range for each metric a radio sample averages.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RadioRange {
    pub rsrp_dbm: MetricRange,
    pub rsrq_db: MetricRange,
    pub sinr_db: MetricRange,
}

impl RadioRange {
    const fn union(&self, o: &RadioRange) -> RadioRange {
        RadioRange {
            rsrp_dbm: self.rsrp_dbm.union(&o.rsrp_dbm),
            rsrq_db: self.rsrq_db.union(&o.rsrq_db),
            sinr_db: self.sinr_db.union(&o.sinr_db),
        }
    }
}

/// The reporting ranges of the standards, LTE first, then NR, each the widest
/// range a UE may report (ETSI texts V19.6.0, 2026-10):
/// TS 36.133 9.1.4 RSRP, 9.1.7 RSRQ (extended range) and 9.1.17.1 RS-SINR;
/// TS 38.133 10.1.6 SS-RSRP (L3), 10.1.11.1 SS-RSRQ and 10.1.16.1 SS-SINR.
/// A reporting range is a signalling range, not a physical limit. RSSI has no
/// reporting range for a licensed carrier, so no range is applied to it.
pub const RADIO_REPORT_RANGE: [RadioRange; 2] = [
    RadioRange {
        rsrp_dbm: MetricRange {
            lo: -156.0,
            hi: -44.0,
        },
        rsrq_db: MetricRange { lo: -34.0, hi: 2.5 },
        sinr_db: MetricRange {
            lo: -23.0,
            hi: 40.0,
        },
    },
    RadioRange {
        rsrp_dbm: MetricRange {
            lo: -156.0,
            hi: -31.0,
        },
        rsrq_db: MetricRange {
            lo: -43.0,
            hi: 20.0,
        },
        sinr_db: MetricRange {
            lo: -23.0,
            hi: 40.0,
        },
    },
];

/// What routwatch accepts as a reading: the union of both reporting ranges,
/// so no value a UE may report is refused. A value outside is counted in the
/// sample and kept out of every average, peak and percentile; the snapshot
/// still shows what the firmware sent.
pub const RADIO_ACCEPT_RANGE: RadioRange = RADIO_REPORT_RANGE[0].union(&RADIO_REPORT_RANGE[1]);

/// Whether a SINR reading may enter a computation.
pub fn plausible_sinr(v: f64) -> bool {
    RADIO_ACCEPT_RANGE.sinr_db.holds(v as f32)
}

fn is_zero(n: &u8) -> bool {
    *n == 0
}

/// The radio state at one instant, from one snapshot. A field the snapshot
/// did not carry stays `None`; nothing is defaulted to zero.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RadioSample {
    /// Unix milliseconds of the read.
    pub at_ms: u64,
    pub net_type: Option<String>,
    pub band: Option<String>,
    pub nr_band: Option<String>,
    pub cell_id: Option<String>,
    pub pci: Option<u32>,
    /// The LTE downlink carrier. A PCI is unique only inside its carrier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub earfcn_dl: Option<u32>,
    pub rsrp_dbm: Option<f32>,
    pub rsrq_db: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rssi_dbm: Option<f32>,
    pub sinr_db: Option<f32>,
    pub nr_rsrp_dbm: Option<f32>,
    pub nr_sinr_db: Option<f32>,
    /// Unverified: the legacy status bool cannot distinguish an omitted
    /// field from false and does not establish an active NR link.
    pub endc: Option<bool>,
    /// Metrics the read carried outside `RADIO_ACCEPT_RANGE`, left `None` above.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub out_of_range: u8,
}

impl RadioSample {
    pub fn from_snapshot(s: &crate::model::Snapshot, at_ms: u64) -> RadioSample {
        let text = |v: &Option<String>| v.clone().filter(|t| !t.is_empty() && t != "-");
        let net_type = Some(s.connection.net_type.clone())
            .filter(|t| !matches!(t.as_str(), "" | "none" | "other"));
        let nr = s.signal.nr.as_ref();
        let mut out_of_range = 0u8;
        let mut accept = |v: Option<f32>, range: MetricRange| match v {
            Some(x) if !range.holds(x) => {
                out_of_range += 1;
                None
            }
            v => v,
        };
        let r = RADIO_ACCEPT_RANGE;
        let rsrp_dbm = accept(s.signal.rsrp_dbm, r.rsrp_dbm);
        let rsrq_db = accept(s.signal.rsrq_db, r.rsrq_db);
        let sinr_db = accept(s.signal.sinr_db, r.sinr_db);
        let nr_rsrp_dbm = accept(nr.and_then(|n| n.rsrp_dbm), r.rsrp_dbm);
        let nr_sinr_db = accept(nr.and_then(|n| n.sinr_db), r.sinr_db);
        let (earfcn_dl, _) = s
            .signal
            .earfcn
            .as_deref()
            .map(crate::signal_history::parse_earfcn)
            .unwrap_or((None, None));
        RadioSample {
            at_ms,
            endc: None,
            net_type,
            band: text(&s.signal.band),
            nr_band: nr.and_then(|n| text(&n.band)),
            cell_id: text(&s.signal.cell_id),
            pci: s.signal.pci,
            earfcn_dl,
            rsrp_dbm,
            rsrq_db,
            rssi_dbm: s.signal.rssi_dbm,
            sinr_db,
            nr_rsrp_dbm,
            nr_sinr_db,
            out_of_range,
        }
    }
}

/// The recent radio samples, oldest first, at most `cap`. A sample that
/// arrives out of order is put in its place; a second sample at the same
/// instant replaces the first.
///
/// The cached statistics are shared through `Rc`, so a ring belongs to the
/// thread that draws: the worker sends samples, it never holds a ring.
#[derive(Debug, Clone)]
pub struct RadioRing {
    cap: usize,
    samples: VecDeque<RadioSample>,
    pub generation: u64,
    stats: std::cell::RefCell<Option<(StatsStamp, std::rc::Rc<RadioStats>)>>,
    /// How many times the statistics were computed: a frame without a new
    /// sample must not add one.
    #[cfg(test)]
    pub stats_builds: std::cell::Cell<u64>,
    /// How many times the events and counts were computed, held by the same
    /// rule as `stats_builds`.
    #[cfg(test)]
    pub diagnostics_builds: std::cell::Cell<u64>,
    diagnostics:
        std::cell::RefCell<Option<(StatsStamp, std::rc::Rc<crate::radio::RadioDiagnostics>)>>,
}

type StatsStamp = (u64, u64, usize, Option<u64>);

impl RadioRing {
    pub fn new(cap: usize) -> RadioRing {
        RadioRing {
            cap: cap.max(1),
            samples: VecDeque::new(),
            generation: 0,
            stats: std::cell::RefCell::new(None),
            #[cfg(test)]
            stats_builds: std::cell::Cell::new(0),
            #[cfg(test)]
            diagnostics_builds: std::cell::Cell::new(0),
            diagnostics: std::cell::RefCell::new(None),
        }
    }

    pub fn push(&mut self, s: RadioSample) {
        self.generation = self.generation.wrapping_add(1);
        match self.samples.binary_search_by_key(&s.at_ms, |x| x.at_ms) {
            Ok(i) => self.samples[i] = s,
            Err(i) => self.samples.insert(i, s),
        }
        while self.samples.len() > self.cap {
            self.samples.pop_front();
        }
    }

    pub fn len(&self) -> usize {
        self.samples.len()
    }

    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }

    pub fn samples(&self) -> impl DoubleEndedIterator<Item = &RadioSample> {
        self.samples.iter()
    }

    /// The statistics of the ring for a radio tier reading every
    /// `cadence_ms`, computed once per new sample and shared by every caller
    /// until the next one. Ages are not part of them: a caller derives the
    /// age of `RadioStats::anchor_ms` from its own clock at draw time.
    pub fn stats(&self, cadence_ms: u64) -> std::rc::Rc<RadioStats> {
        let stamp = (
            self.generation,
            cadence_ms,
            self.samples.len(),
            self.samples.back().map(|s| s.at_ms),
        );
        if let Some((have, stats)) = self.stats.borrow().as_ref() {
            if *have == stamp {
                return stats.clone();
            }
        }
        let stats = std::rc::Rc::new(RadioStats::build(&self.samples, cadence_ms));
        #[cfg(test)]
        self.stats_builds.set(self.stats_builds.get() + 1);
        *self.stats.borrow_mut() = Some((stamp, stats.clone()));
        stats
    }

    /// The events and counts of the ring, cached on the same stamp as the
    /// statistics: a frame without a new sample reuses them.
    pub fn diagnostics(&self, cadence_ms: u64) -> std::rc::Rc<crate::radio::RadioDiagnostics> {
        let stamp = (
            self.generation,
            cadence_ms,
            self.samples.len(),
            self.samples.back().map(|s| s.at_ms),
        );
        if let Some((have, d)) = self.diagnostics.borrow().as_ref() {
            if *have == stamp {
                return d.clone();
            }
        }
        let d = std::rc::Rc::new(crate::radio::RadioDiagnostics::build(
            self.samples.iter(),
            cadence_ms,
        ));
        #[cfg(test)]
        self.diagnostics_builds
            .set(self.diagnostics_builds.get() + 1);
        *self.diagnostics.borrow_mut() = Some((stamp, d.clone()));
        d
    }
}

/// Whether the silence between two radio reads is a missed read: longer than
/// one and a half cadences. A shorter one is the poll's own jitter.
pub fn is_missed_read(gap_ms: u64, cadence_ms: u64) -> bool {
    gap_ms.saturating_mul(2) > cadence_ms.max(1).saturating_mul(3)
}

/// The windows the radio statistics are kept for, in seconds. The longest is
/// reported only once the history reaches back over all of it.
pub const RADIO_STATS_WINDOWS: [u64; 5] = [30, 120, 300, 900, 3600];

/// A radio figure the statistics are kept for. LTE and NR stay apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RadioMetric {
    Rsrp,
    Rsrq,
    Sinr,
    Rssi,
    NrRsrp,
    NrSinr,
}

impl RadioMetric {
    pub const ALL: [RadioMetric; 6] = [
        RadioMetric::Rsrp,
        RadioMetric::Rsrq,
        RadioMetric::Sinr,
        RadioMetric::Rssi,
        RadioMetric::NrRsrp,
        RadioMetric::NrSinr,
    ];

    pub fn of(self, s: &RadioSample) -> Option<f32> {
        match self {
            RadioMetric::Rsrp => s.rsrp_dbm,
            RadioMetric::Rsrq => s.rsrq_db,
            RadioMetric::Sinr => s.sinr_db,
            RadioMetric::Rssi => s.rssi_dbm,
            RadioMetric::NrRsrp => s.nr_rsrp_dbm,
            RadioMetric::NrSinr => s.nr_sinr_db,
        }
    }

    /// The name a column prints and the unit of the figure.
    pub fn label(self) -> (&'static str, &'static str) {
        match self {
            RadioMetric::Rsrp => ("RSRP", "dBm"),
            RadioMetric::Rsrq => ("RSRQ", "dB"),
            RadioMetric::Sinr => ("SINR", "dB"),
            RadioMetric::Rssi => ("RSSI", "dBm"),
            RadioMetric::NrRsrp => ("NR RSRP", "dBm"),
            RadioMetric::NrSinr => ("NR SINR", "dB"),
        }
    }

    fn index(self) -> usize {
        self as usize
    }
}

/// One figure over one window. Percentiles follow the nearest-rank rule of
/// `stats::nearest_rank`, so `p50` is the lower middle of an even count.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MetricStats {
    /// The newest value in the window.
    pub current: Option<f64>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub p10: Option<f64>,
    pub p50: Option<f64>,
    pub p90: Option<f64>,
    /// Reads in the window that carried this figure.
    pub count: usize,
}

/// Every figure over one window that ends at the newest read.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WindowStats {
    pub secs: u64,
    /// The history reaches back over the whole window.
    pub full: bool,
    /// Radio reads in the window.
    pub reads: usize,
    /// The reads the cadence promises over the part of the window the
    /// history covers.
    pub expected: usize,
    /// Silences between two reads in the window that are missed reads.
    pub gaps: usize,
    pub longest_gap_ms: u64,
    /// The read that ended the longest silence.
    pub longest_gap_at: Option<u64>,
    /// Values the accept range refused in the window's reads.
    pub out_of_range: usize,
    metrics: [MetricStats; 6],
}

impl WindowStats {
    pub fn metric(&self, m: RadioMetric) -> &MetricStats {
        &self.metrics[m.index()]
    }
}

/// The statistics of a radio ring, anchored at its newest read.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RadioStats {
    /// The newest read, the end of every window.
    pub anchor_ms: Option<u64>,
    pub cadence_ms: u64,
    pub windows: Vec<WindowStats>,
}

impl RadioStats {
    fn build(samples: &VecDeque<RadioSample>, cadence_ms: u64) -> RadioStats {
        let cadence_ms = cadence_ms.max(1);
        let (Some(oldest), Some(anchor)) = (samples.front(), samples.back()) else {
            return RadioStats {
                anchor_ms: None,
                cadence_ms,
                windows: Vec::new(),
            };
        };
        let (oldest, anchor) = (oldest.at_ms, anchor.at_ms);
        let held_ms = (anchor - oldest).saturating_add(cadence_ms);
        let mut windows = Vec::new();
        for secs in RADIO_STATS_WINDOWS {
            let window_ms = secs * 1000;
            let full = held_ms >= window_ms;
            if secs == RADIO_STATS_WINDOWS[RADIO_STATS_WINDOWS.len() - 1] && !full {
                continue;
            }
            let start = anchor.saturating_sub(window_ms);
            let from = samples.partition_point(|s| s.at_ms <= start && anchor >= window_ms);
            let reads: Vec<&RadioSample> = samples.range(from..).collect();
            let mut w = WindowStats {
                secs,
                full,
                reads: reads.len(),
                // Reads at the cadence that fit in the span: a window of 30 s
                // at 8 s holds four, not three.
                expected: held_ms.min(window_ms).div_ceil(cadence_ms) as usize,
                ..WindowStats::default()
            };
            for pair in reads.windows(2) {
                let gap = pair[1].at_ms - pair[0].at_ms;
                if is_missed_read(gap, cadence_ms) {
                    w.gaps += 1;
                    if gap > w.longest_gap_ms {
                        w.longest_gap_ms = gap;
                        w.longest_gap_at = Some(pair[1].at_ms);
                    }
                }
            }
            w.out_of_range = reads.iter().map(|s| usize::from(s.out_of_range)).sum();
            for m in RadioMetric::ALL {
                let mut values: Vec<f64> = reads
                    .iter()
                    .filter_map(|s| m.of(s))
                    .map(f64::from)
                    .filter(|v| v.is_finite())
                    .collect();
                let current = reads
                    .iter()
                    .rev()
                    .find_map(|s| m.of(s).filter(|v| v.is_finite()))
                    .map(f64::from);
                values.sort_by(|a, b| a.total_cmp(b));
                let rank = |p| crate::network::stats::nearest_rank_sorted(&values, p);
                w.metrics[m.index()] = MetricStats {
                    current,
                    min: values.first().copied(),
                    max: values.last().copied(),
                    p10: rank(10),
                    p50: rank(50),
                    p90: rank(90),
                    count: values.len(),
                };
            }
            windows.push(w);
        }
        RadioStats {
            anchor_ms: Some(anchor),
            cadence_ms,
            windows,
        }
    }

    pub fn window(&self, secs: u64) -> Option<&WindowStats> {
        self.windows.iter().find(|w| w.secs == secs)
    }

    /// How old the newest read is at `now_ms`: the one figure that moves
    /// with the clock, so it is derived here at draw time and never stored.
    pub fn age_ms(&self, now_ms: u64) -> Option<u64> {
        self.anchor_ms.map(|at| now_ms.saturating_sub(at))
    }
}

/// How a measurement relates to the radio sample it was given.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "state")]
pub enum RadioAssoc {
    /// A sample at or before the measurement, no older than the stale limit.
    Live {
        age_ms: u64,
    },
    /// The newest sample at or before the measurement is older than the limit.
    Stale {
        age_ms: u64,
    },
    /// Only a later sample exists. Historical views only; a live view never
    /// pairs a measurement with a radio state it had not seen yet.
    After {
        lead_ms: u64,
    },
    Missing,
}

/// The newest sample at or before `t_ms`. A later sample is never used.
pub fn associate_radio(
    ring: &RadioRing,
    t_ms: u64,
    stale_ms: u64,
) -> (RadioAssoc, Option<&RadioSample>) {
    let after = ring.samples.partition_point(|s| s.at_ms <= t_ms);
    match after.checked_sub(1).and_then(|i| ring.samples.get(i)) {
        Some(s) => {
            let age_ms = t_ms - s.at_ms;
            let assoc = if age_ms <= stale_ms {
                RadioAssoc::Live { age_ms }
            } else {
                RadioAssoc::Stale { age_ms }
            };
            (assoc, Some(s))
        }
        None => (RadioAssoc::Missing, None),
    }
}

/// `associate_radio`, then, for a measurement older than every sample, the
/// first later sample labelled `After`.
pub fn associate_historical(
    ring: &RadioRing,
    t_ms: u64,
    stale_ms: u64,
) -> (RadioAssoc, Option<&RadioSample>) {
    match associate_radio(ring, t_ms, stale_ms) {
        (RadioAssoc::Missing, _) => match ring.samples.iter().find(|s| s.at_ms > t_ms) {
            Some(s) => (
                RadioAssoc::After {
                    lead_ms: s.at_ms - t_ms,
                },
                Some(s),
            ),
            None => (RadioAssoc::Missing, None),
        },
        found => found,
    }
}

/// What an event marks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CorrKind {
    CellChange,
    BandChange,
    NetTypeChange,
    /// Reserved for verified EN-DC readings; no snapshot currently qualifies.
    EndcChange,
    NoReplyBurst,
    LatencySpike,
    MeasurementGap,
    StaleRadio,
    ProbeFailure,
    ProbeCancelled,
    PhaseChange,
}

impl CorrKind {
    /// The name shown to a reader.
    pub fn label(self) -> &'static str {
        match self {
            CorrKind::CellChange => "Cell change",
            CorrKind::BandChange => "Band change",
            CorrKind::NetTypeChange => "Network type change",
            CorrKind::EndcChange => "EN-DC change",
            CorrKind::NoReplyBurst => "No-reply burst",
            CorrKind::LatencySpike => "Latency spike",
            CorrKind::MeasurementGap => "Measurement gap",
            CorrKind::StaleRadio => "Stale radio",
            CorrKind::ProbeFailure => "Probe failure",
            CorrKind::ProbeCancelled => "Probe cancelled",
            CorrKind::PhaseChange => "Speed test phase",
        }
    }
}

/// Whether an event was read directly or derived from a threshold.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Evidence {
    Observed,
    Inferred,
}

/// A pointer from a chart point or an event back to its sample.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SampleRef {
    pub run: ProbeRunId,
    pub seq: u32,
}

impl SampleRef {
    pub fn of(s: &NetworkSample) -> SampleRef {
        SampleRef {
            run: s.run,
            seq: s.seq,
        }
    }

    pub fn resolve<'a>(&self, samples: &'a [NetworkSample]) -> Option<&'a NetworkSample> {
        samples
            .iter()
            .find(|s| s.run == self.run && s.seq == self.seq)
    }
}

/// One mark on a timeline, in unix milliseconds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CorrelationEvent {
    pub at_ms: u64,
    pub kind: CorrKind,
    pub evidence: Evidence,
    pub detail: String,
    pub refs: Vec<SampleRef>,
}

/// Consecutive unanswered ICMP attempts in the same run and target.
pub const NO_REPLY_BURST: usize = 3;
/// Spike rule, provisional and labelled `Inferred`: an RTT above both
/// `SPIKE_FACTOR` times the upper median of the last `SPIKE_HISTORY` replies
/// in the same stream and that median plus `SPIKE_FLOOR_MS`. Not
/// calibrated against a capture.
pub const SPIKE_HISTORY: usize = 10;
pub const SPIKE_FACTOR: f64 = 2.0;
pub const SPIKE_FLOOR_MS: f64 = 20.0;
/// Within one run, a silence longer than this between two samples is a gap.
pub const RUN_GAP_MS: u64 = 5_000;

/// Events from samples, radio samples and phase spans. `spans` pairs each
/// span with the unix milliseconds of its run's start, because a span counts
/// from that start. A radio change is emitted only when both sides carry the
/// field. The result is ordered by time.
///
/// A cell change here is a change of the reported cell identity (the cell id
/// string), the marker the Network correlation lines up with its own samples.
/// The radio tabs key a cell by its carrier and PCI (`crate::radio::radio_events`
/// over `crate::cells::key_from_sample`), so a handover that keeps the cell id
/// and a PCI change on one carrier can show on one timeline and not the other.
pub fn correlation_events(
    samples: &[NetworkSample],
    radio: &RadioRing,
    spans: &[(u64, PhaseSpan)],
    stale_ms: u64,
) -> Vec<CorrelationEvent> {
    let mut out = Vec::new();
    let ev = |at_ms, kind, evidence, detail: String, refs| CorrelationEvent {
        at_ms,
        kind,
        evidence,
        detail,
        refs,
    };

    let rs: Vec<&RadioSample> = radio.samples().collect();
    for pair in rs.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let mut changed = |kind, before: Option<String>, after: Option<String>, what: &str| {
            if let (Some(x), Some(y)) = (before, after) {
                if x != y {
                    out.push(ev(
                        b.at_ms,
                        kind,
                        Evidence::Observed,
                        format!("{what} {x} -> {y}"),
                        vec![],
                    ));
                }
            }
        };
        changed(
            CorrKind::CellChange,
            a.cell_id.clone(),
            b.cell_id.clone(),
            "cell",
        );
        changed(
            CorrKind::BandChange,
            a.nr_band.clone(),
            b.nr_band.clone(),
            "NR band",
        );
        changed(CorrKind::BandChange, a.band.clone(), b.band.clone(), "band");
        changed(
            CorrKind::NetTypeChange,
            a.net_type.clone(),
            b.net_type.clone(),
            "network type",
        );
    }

    let mut sorted: Vec<&NetworkSample> = samples.iter().collect();
    sorted.sort_by_key(|s| (s.at_unix_ms, s.run, s.seq));

    #[derive(Default)]
    struct Stream<'a> {
        last: Option<&'a NetworkSample>,
        streak: Vec<SampleRef>,
        history: VecDeque<f64>,
    }
    let mut streams = std::collections::HashMap::new();
    let mut last_stale = false;
    for s in sorted {
        let stream = streams
            .entry((s.run, &s.target, s.kind))
            .or_insert_with(Stream::default);
        if let Some(prev) = stream.last.replace(s) {
            let gap = s.at_unix_ms.saturating_sub(prev.at_unix_ms);
            if gap > RUN_GAP_MS {
                stream.history.clear();
                stream.streak.clear();
                out.push(ev(
                    s.at_unix_ms,
                    CorrKind::MeasurementGap,
                    Evidence::Observed,
                    format!("{} without a sample", crate::radio::gap_duration(gap)),
                    vec![SampleRef::of(prev), SampleRef::of(s)],
                ));
            }
        }
        let streak = &mut stream.streak;
        if s.kind == ProbeKind::Icmp
            && matches!(s.outcome, ProbeOutcome::Timeout | ProbeOutcome::NoReply)
        {
            if streak.len() < NO_REPLY_BURST {
                streak.push(SampleRef::of(s));
                if streak.len() == NO_REPLY_BURST {
                    out.push(ev(
                        s.at_unix_ms,
                        CorrKind::NoReplyBurst,
                        Evidence::Observed,
                        format!("{NO_REPLY_BURST} attempts in a row without a reply"),
                        streak.clone(),
                    ));
                }
            }
        } else {
            streak.clear();
        }
        if let (ProbeOutcome::Success, Some(rtt)) =
            (s.outcome, s.rtt_ms.filter(|r| r.is_finite() && *r >= 0.0))
        {
            let h = &mut stream.history;
            if h.len() == SPIKE_HISTORY {
                let mut prior = [0.0; SPIKE_HISTORY];
                prior.copy_from_slice(h.make_contiguous());
                prior.sort_unstable_by(f64::total_cmp);
                let median = prior[SPIKE_HISTORY / 2];
                if rtt > median * SPIKE_FACTOR && rtt > median + SPIKE_FLOOR_MS {
                    out.push(ev(
                        s.at_unix_ms,
                        CorrKind::LatencySpike,
                        Evidence::Inferred,
                        format!("{rtt:.1} ms against an upper median of {median:.1} ms"),
                        vec![SampleRef::of(s)],
                    ));
                }
                h.pop_front();
            }
            h.push_back(rtt);
        }

        if s.outcome.is_local_failure() {
            out.push(ev(
                s.at_unix_ms,
                CorrKind::ProbeFailure,
                Evidence::Observed,
                s.outcome.label().to_string(),
                vec![SampleRef::of(s)],
            ));
        }
        if s.outcome == ProbeOutcome::Cancelled {
            out.push(ev(
                s.at_unix_ms,
                CorrKind::ProbeCancelled,
                Evidence::Observed,
                String::new(),
                vec![SampleRef::of(s)],
            ));
        }

        if !radio.is_empty() {
            let stale = matches!(
                associate_radio(radio, s.at_unix_ms, stale_ms).0,
                RadioAssoc::Stale { .. }
            );
            if stale && !last_stale {
                out.push(ev(
                    s.at_unix_ms,
                    CorrKind::StaleRadio,
                    Evidence::Observed,
                    format!("radio older than {stale_ms} ms"),
                    vec![SampleRef::of(s)],
                ));
            }
            last_stale = stale;
        }
    }

    for (base, span) in spans {
        out.push(ev(
            base.saturating_add(span.start_ms),
            CorrKind::PhaseChange,
            Evidence::Observed,
            match span.phase {
                super::speed::SpeedPhase::Preparation => "preparation",
                super::speed::SpeedPhase::IdleBaseline => "idle baseline",
                super::speed::SpeedPhase::Download => "download",
                super::speed::SpeedPhase::Upload => "upload",
                super::speed::SpeedPhase::Recovery => "recovery",
                super::speed::SpeedPhase::Completed => "completed",
            }
            .to_string(),
            vec![],
        ));
    }

    out.sort_by_key(|e| e.at_ms);
    out
}

/// The appendix format version (see `RecordFrame::network` for a mismatch).
pub const APPENDIX_VERSION: u32 = 1;
/// Caps on one frame's appendix.
pub const APPENDIX_SAMPLES: usize = 256;
pub const APPENDIX_SPANS: usize = 64;

/// What a recorded frame adds about network measurements. Optional on the
/// frame: the interactive recorder (`*`) writes one, `routwatch record`
/// does not.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NetworkAppendix {
    pub v: u32,
    pub samples: Vec<NetworkSample>,
    pub spans: Vec<PhaseSpan>,
    /// True when the caps dropped older entries.
    #[serde(default)]
    pub truncated: bool,
}

impl NetworkAppendix {
    /// Keep the newest entries within the caps.
    pub fn new(mut samples: Vec<NetworkSample>, mut spans: Vec<PhaseSpan>) -> NetworkAppendix {
        let truncated = samples.len() > APPENDIX_SAMPLES || spans.len() > APPENDIX_SPANS;
        if samples.len() > APPENDIX_SAMPLES {
            samples.drain(..samples.len() - APPENDIX_SAMPLES);
        }
        if spans.len() > APPENDIX_SPANS {
            spans.drain(..spans.len() - APPENDIX_SPANS);
        }
        NetworkAppendix {
            v: APPENDIX_VERSION,
            samples,
            spans,
            truncated,
        }
    }

    /// Every target host, every resolved address and every free-text detail
    /// are hidden, numbered within this appendix. A stream of appendixes
    /// shares one [`TargetMask`] through [`NetworkAppendix::redacted_with`].
    pub fn redacted(&self) -> NetworkAppendix {
        self.redacted_with(&mut TargetMask::default())
    }

    /// [`NetworkAppendix::redacted`] with numbering shared by a whole stream,
    /// so one target keeps its stand-in from frame to frame and two targets
    /// never share one.
    pub fn redacted_with(&self, mask: &mut TargetMask) -> NetworkAppendix {
        let mut out = self.clone();
        for s in &mut out.samples {
            s.target = mask.target(&s.target);
            if !s.detail.is_empty() {
                s.detail = "(hidden)".into();
            }
            if s.addr.is_some() {
                s.addr = Some("(hidden)".into());
            }
        }
        out
    }

    /// The label a replay prints for a frame's appendix.
    pub fn label(appendix: Option<&NetworkAppendix>) -> &'static str {
        match appendix {
            Some(_) => "recorded",
            None => "not recorded",
        }
    }
}

/// Stand-ins for probe targets in a redacted stream. A target is its kind,
/// host and port, as `WindowKey` sees it, so two targets stay two streams
/// after redaction. The port stays visible: it names a service, not a
/// person. A host that is already a stand-in passes through, so redacting
/// twice keeps the numbers. The map lives in this value only.
#[derive(Debug, Default)]
pub struct TargetMask {
    seen: Vec<ProbeTarget>,
}

impl TargetMask {
    pub fn target(&mut self, t: &ProbeTarget) -> ProbeTarget {
        if is_stand_in(&t.host) {
            return t.clone();
        }
        let n = match self.seen.iter().position(|s| s == t) {
            Some(i) => i + 1,
            None => {
                self.seen.push(t.clone());
                self.seen.len()
            }
        };
        ProbeTarget {
            kind: t.kind,
            host: format!("(target {n})"),
            port: t.port,
        }
    }
}

fn is_stand_in(host: &str) -> bool {
    host.strip_prefix("(target ")
        .and_then(|r| r.strip_suffix(')'))
        .is_some_and(|n| n.parse::<u32>().is_ok())
}

/// Reads an appendix, treating a parse failure or a version mismatch as
/// `None`.
pub fn lenient_appendix<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<NetworkAppendix>, D::Error> {
    let raw = Option::<serde_json::Value>::deserialize(d)?;
    Ok(raw
        .and_then(|v| serde_json::from_value::<NetworkAppendix>(v).ok())
        .filter(|a| a.v == APPENDIX_VERSION)
        .map(|a| {
            let mut capped = NetworkAppendix::new(a.samples, a.spans);
            capped.truncated |= a.truncated;
            capped
        }))
}

/// One point of a chart: x in unix milliseconds, y the RTT.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct ChartPoint {
    pub at_ms: u64,
    pub rtt_ms: f64,
    pub sample: SampleRef,
}

/// One target and kind. Each segment is a contiguous run of replies; a sample
/// without a reply, or a new run, starts a new segment, so a line is never
/// drawn across a gap.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ChartSeries {
    pub target: ProbeTarget,
    pub kind: ProbeKind,
    pub segments: Vec<Vec<ChartPoint>>,
}

impl ChartSeries {
    /// The series of `target` and `kind` from `samples`, in time order.
    pub fn of(target: &ProbeTarget, kind: ProbeKind, samples: &[NetworkSample]) -> ChartSeries {
        let mut mine: Vec<&NetworkSample> = samples
            .iter()
            .filter(|s| &s.target == target && s.kind == kind)
            .collect();
        mine.sort_by_key(|s| (s.at_unix_ms, s.run, s.seq));
        let mut segments: Vec<Vec<ChartPoint>> = Vec::new();
        let mut open = false;
        let mut last_run = None;
        let mut last_at = 0;
        for s in mine {
            let point = match (s.outcome, s.rtt_ms) {
                (ProbeOutcome::Success, Some(rtt)) => Some(ChartPoint {
                    at_ms: s.at_unix_ms,
                    rtt_ms: rtt,
                    sample: SampleRef::of(s),
                }),
                _ => None,
            };
            match point {
                Some(p) => {
                    if !open
                        || last_run != Some(s.run)
                        || s.at_unix_ms.saturating_sub(last_at) > RUN_GAP_MS
                    {
                        segments.push(Vec::new());
                        open = true;
                    }
                    segments.last_mut().expect("opened").push(p);
                }
                None => open = false,
            }
            last_run = Some(s.run);
            last_at = s.at_unix_ms;
        }
        ChartSeries {
            target: target.clone(),
            kind,
            segments,
        }
    }
}

/// Every series in a set of samples, with their common time range.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ChartFrame {
    pub series: Vec<ChartSeries>,
    pub start_ms: Option<u64>,
    pub end_ms: Option<u64>,
}

impl ChartFrame {
    pub fn build(samples: &[NetworkSample]) -> ChartFrame {
        let mut keys: Vec<(ProbeTarget, ProbeKind)> = Vec::new();
        for s in samples {
            if !keys.iter().any(|(t, k)| *t == s.target && *k == s.kind) {
                keys.push((s.target.clone(), s.kind));
            }
        }
        ChartFrame {
            series: keys
                .iter()
                .map(|(t, k)| ChartSeries::of(t, *k, samples))
                .collect(),
            start_ms: samples.iter().map(|s| s.at_unix_ms).min(),
            end_ms: samples.iter().map(|s| s.at_unix_ms).max(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::speed::{PhaseTimeline, SpeedPhase};
    use super::super::{MeasurePhase, MeasureSource, TargetKind};
    use super::*;

    fn timed(at_ms: u64, sinr: Option<f32>, rsrp: Option<f32>) -> RadioSample {
        RadioSample {
            at_ms,
            sinr_db: sinr,
            rsrp_dbm: rsrp,
            ..Default::default()
        }
    }

    /// An independent reference: sort, then index by the nearest-rank rule
    /// written out longhand.
    /// Returns min, max, P10, P50 and P90.
    fn reference(values: &[f64]) -> [Option<f64>; 5] {
        let mut v = values.to_vec();
        v.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let at = |p: f64| {
            if v.is_empty() {
                return None;
            }
            let rank = ((p / 100.0) * v.len() as f64).ceil().max(1.0) as usize;
            Some(v[rank - 1])
        };
        [
            v.first().copied(),
            v.last().copied(),
            at(10.0),
            at(50.0),
            at(90.0),
        ]
    }

    #[test]
    fn the_radio_stats_follow_the_ring_generation() {
        let cadence = 1000;
        for values in [
            vec![],
            vec![4.0],
            vec![3.0, -2.0, 7.5, 1.0],
            vec![3.0, -2.0, 7.5, 1.0, 9.0],
            vec![5.0, 5.0, 5.0, -1.0, 5.0, -1.0],
        ] {
            let mut ring = RadioRing::new(4320);
            for (i, v) in values.iter().enumerate() {
                ring.push(timed(i as u64 * cadence, Some(*v as f32), None));
            }
            let stats = ring.stats(cadence);
            let builds = ring.stats_builds.get();
            assert!(
                std::rc::Rc::ptr_eq(&stats, &ring.stats(cadence)),
                "{values:?}"
            );
            assert_eq!(
                ring.stats_builds.get(),
                builds,
                "a second call reuses the build"
            );
            if values.is_empty() {
                assert_eq!(stats.anchor_ms, None);
                assert!(stats.windows.is_empty());
                continue;
            }
            let w = stats.window(30).expect("the 30 s window");
            let m = w.metric(RadioMetric::Sinr);
            let [min, max, p10, p50, p90] = reference(&values);
            assert_eq!(
                (m.min, m.max, m.p10, m.p50, m.p90),
                (min, max, p10, p50, p90),
                "{values:?}"
            );
            assert_eq!(m.count, values.len());
            assert_eq!(m.current, values.last().copied());
            assert_eq!(w.metric(RadioMetric::Rsrp).count, 0, "no RSRP, no figure");
            assert_eq!(w.metric(RadioMetric::Rsrp).p50, None);
            // A new sample is a new generation and a new build.
            ring.push(timed(values.len() as u64 * cadence, Some(20.0), None));
            let next = ring.stats(cadence);
            assert_eq!(ring.stats_builds.get(), builds + 1);
            assert_eq!(
                next.window(30).unwrap().metric(RadioMetric::Sinr).max,
                Some(20.0)
            );
        }

        // A window holds only its own reads, the hour waits until it is
        // covered, and a silence `is_missed_read` calls missed is a gap.
        let mut ring = RadioRing::new(4320);
        for i in 0..100u64 {
            let at = if i < 50 {
                i * cadence
            } else {
                i * cadence + 10_000
            };
            ring.push(timed(at, Some(i as f32 / 10.0), Some(-90.0)));
        }
        let stats = ring.stats(cadence);
        let w = stats.window(30).unwrap();
        assert_eq!(w.reads, 30);
        assert_eq!(w.expected, 30);
        assert!(w.full);
        assert_eq!(w.gaps, 0);
        let w = stats.window(120).unwrap();
        assert_eq!(w.reads, 100);
        assert!(!w.full, "109 s of history do not cover two minutes");
        assert_eq!(w.expected, 110);
        assert_eq!(
            (w.gaps, w.longest_gap_ms, w.longest_gap_at),
            (1, 11_000, Some(60_000))
        );
        assert!(
            stats.window(3600).is_none(),
            "an hour is reported once it is held"
        );
        assert!(
            stats.window(900).is_some(),
            "shorter windows say they are partial"
        );
        // Different cadence, different statistics.
        let slow = ring.stats(2000);
        assert_eq!(slow.window(120).unwrap().gaps, 1);
        // 111 s held at 2 s is 55 and a half reads; the part-read counts.
        assert_eq!(slow.window(120).unwrap().expected, 56);
        assert_eq!(stats.window(120).unwrap().expected, 110);
        assert_eq!(slow.cadence_ms, 2000);
    }

    /// A frame with no new sample reads the statistics it already has; only
    /// the age of the newest read follows the clock.
    #[test]
    fn the_radio_stats_skip_a_frame_without_a_sample() {
        let mut ring = RadioRing::new(4320);
        for i in 0..10u64 {
            ring.push(timed(i * 1000, Some(5.0), None));
        }
        let frame = |ring: &RadioRing, now: u64| {
            let stats = ring.stats(1000);
            (
                stats.window(30).unwrap().metric(RadioMetric::Sinr).p50,
                stats.age_ms(now),
            )
        };
        let first = frame(&ring, 9_400);
        let builds = ring.stats_builds.get();
        let second = frame(&ring, 12_400);
        assert_eq!(ring.stats_builds.get(), builds, "no sample, no rebuild");
        assert_eq!(first.0, second.0);
        assert_eq!(
            (first.1, second.1),
            (Some(400), Some(3_400)),
            "the age follows the clock"
        );
    }

    fn target(host: &str) -> ProbeTarget {
        ProbeTarget {
            kind: TargetKind::User,
            host: host.into(),
            port: None,
        }
    }

    fn sample(run: u64, seq: u32, at: u64, o: ProbeOutcome, rtt: Option<f64>) -> NetworkSample {
        NetworkSample::new(
            ProbeRunId(run),
            seq,
            target("192.0.2.7"),
            Some("192.0.2.7".into()),
            ProbeKind::Icmp,
            MeasureSource::Tui,
            MeasurePhase::Standalone,
            at,
            0,
            o,
            rtt,
        )
    }

    fn radio(at_ms: u64, band: Option<&str>, cell: Option<&str>) -> RadioSample {
        RadioSample {
            at_ms,
            band: band.map(Into::into),
            cell_id: cell.map(Into::into),
            ..Default::default()
        }
    }

    #[test]
    fn endc_flip_alone_is_no_radio_event() {
        let mut on = crate::model::Snapshot::default();
        on.connection.net_type = "LTE".into();
        on.connection.endc = true;
        let mut off = on.clone();
        off.connection.endc = false;
        let mut ring = RadioRing::new(4);
        for (i, s) in [&on, &off, &on].into_iter().enumerate() {
            ring.push(RadioSample::from_snapshot(s, i as u64 + 1));
        }
        assert!(correlation_events(&[], &ring, &[], 10_000).is_empty());
    }

    #[test]
    fn stable_radio() {
        use ProbeOutcome::*;
        let mut snap = crate::model::Snapshot::default();
        snap.connection.net_type = "LTE".into();
        snap.connection.endc = true;
        let first = RadioSample::from_snapshot(&snap, 1);
        assert_eq!(first.endc, None);
        let mut ring = RadioRing::new(4);
        ring.push(RadioSample {
            endc: Some(true),
            nr_band: Some("n1".into()),
            pci: Some(1),
            ..first
        });
        ring.push(RadioSample {
            at_ms: 2,
            endc: Some(false),
            nr_band: Some("n2".into()),
            cell_id: Some("A".into()),
            ..Default::default()
        });
        let mut s = vec![
            sample(1, 1, 1, NoReply, None),
            sample(2, 1, 2, Success, Some(1.0)),
            sample(1, 2, 3, Timeout, None),
            sample(1, 3, 4, NoReply, None),
            sample(2, 2, 5000, Success, Some(2.0)),
            sample(1, 4, 6000, NoReply, None),
        ];
        let kinds = |s: &[NetworkSample]| {
            correlation_events(s, &ring, &[], 10000)
                .into_iter()
                .map(|e| (e.kind, e.at_ms))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            kinds(&s),
            [
                (CorrKind::BandChange, 2),
                (CorrKind::NoReplyBurst, 4),
                (CorrKind::MeasurementGap, 6000)
            ]
        );
        for o in [Unreachable, NotMeasured, Cancelled, InternalError] {
            s[2].outcome = o;
            assert!(!kinds(&s).iter().any(|(k, _)| *k == CorrKind::NoReplyBurst));
        }
        s[2].outcome = Timeout;
        s[2].kind = ProbeKind::Tcp;
        assert!(!kinds(&s).iter().any(|(k, _)| *k == CorrKind::NoReplyBurst));
        let mut v: Vec<_> = (0..10)
            .map(|i| sample(1, i, i.into(), Success, Some(20.0)))
            .collect();
        let spike =
            |v: &[NetworkSample]| kinds(v).iter().any(|(k, _)| *k == CorrKind::LatencySpike);
        let mut high = sample(1, 10, 10, Success, Some(41.0));
        v.push(high.clone());
        assert!(spike(&v));
        assert!(!spike(&v[1..]));
        for i in 0..5 {
            let mut last = high.clone();
            match i {
                0 => last.kind = ProbeKind::Tcp,
                1 => last.target = target("192.0.2.8"),
                2 => last.run = ProbeRunId(3),
                3 => last.at_unix_ms = 6000,
                _ => last.rtt_ms = Some(40.0),
            }
            v[10] = last;
            assert!(!spike(&v));
        }
        high.at_unix_ms = 6000;
        assert_eq!(
            ChartFrame::build(&[v[0].clone(), high]).series[0]
                .segments
                .len(),
            2
        );
    }

    #[test]
    fn a_burst_does_not_span_two_runs() {
        use ProbeOutcome::NoReply;
        let s = vec![
            sample(1, 1, 1_000, NoReply, None),
            sample(1, 2, 2_000, NoReply, None),
            sample(2, 1, 3_000, NoReply, None),
        ];
        let events = correlation_events(&s, &RadioRing::new(4), &[], 300);
        assert!(events.iter().all(|e| e.kind != CorrKind::NoReplyBurst));
    }

    #[test]
    fn redaction_hides_every_detail() {
        let mut s = sample(1, 1, 1_000, ProbeOutcome::PermissionDenied, None);
        s.target.kind = TargetKind::TcpEndpoint;
        s.target.port = Some(443);
        let tcp = NetworkAppendix::new(vec![s.clone()], Vec::new()).redacted();
        assert_eq!(tcp.samples[0].target.port, Some(443), "a port is a service");
        assert_eq!(tcp.samples[0].target.host, "(target 1)");
        s.target.kind = TargetKind::Router;
        s.target.host = "192.168.8.1".into();
        s.detail = "cannot run ping: denied for 192.168.8.1".into();
        let r = NetworkAppendix::new(vec![s], Vec::new()).redacted();
        assert_eq!(r.samples[0].target.host, "(target 1)", "the router too");
        assert_eq!(r.samples[0].detail, "(hidden)");
        assert_eq!(r.samples[0].addr.as_deref(), Some("(hidden)"));
    }

    /// A sample names its downlink carrier, and a value outside the accept
    /// range is counted, not kept.
    #[test]
    fn radio_sample_keys_the_carrier() {
        let mut s = crate::model::Snapshot::default();
        s.connection.net_type = "LTE".into();
        s.signal.earfcn = Some("DL:1650 UL:19650".into());
        s.signal.pci = Some(7);
        s.signal.rsrp_dbm = Some(-101.0);
        s.signal.rsrq_db = Some(-11.5);
        s.signal.sinr_db = Some(55.0);
        let r = RadioSample::from_snapshot(&s, 1);
        assert_eq!((r.earfcn_dl, r.pci), (Some(1650), Some(7)));
        assert_eq!((r.rsrp_dbm, r.rsrq_db), (Some(-101.0), Some(-11.5)));
        assert_eq!(r.sinr_db, None, "55 dB is outside every reporting range");
        assert_eq!(r.out_of_range, 1);
        assert!(!plausible_sinr(55.0) && !plausible_sinr(f64::NAN));
        assert!(plausible_sinr(-23.0) && plausible_sinr(40.0));

        // The accept range holds both reporting ranges end to end.
        let a = RADIO_ACCEPT_RANGE;
        for r in RADIO_REPORT_RANGE {
            for (m, acc) in [
                (r.rsrp_dbm, a.rsrp_dbm),
                (r.rsrq_db, a.rsrq_db),
                (r.sinr_db, a.sinr_db),
            ] {
                assert!(acc.holds(m.lo) && acc.holds(m.hi), "{m:?} inside {acc:?}");
            }
        }

        // A sample written before the carrier field existed still reads.
        let old: RadioSample = serde_json::from_str(
            r#"{"at_ms":1,"net_type":"LTE","band":null,"nr_band":null,"cell_id":null,"pci":7,"rsrp_dbm":null,"rsrq_db":null,"sinr_db":null,"nr_rsrp_dbm":null,"nr_sinr_db":null,"endc":null}"#,
        )
        .unwrap();
        assert_eq!((old.earfcn_dl, old.out_of_range), (None, 0));
        let line = serde_json::to_string(&old).unwrap();
        assert!(!line.contains("earfcn_dl") && !line.contains("out_of_range"));
    }

    #[test]
    fn a_snapshot_without_fields_leaves_them_none() {
        let s = crate::model::Snapshot::default();
        let r = RadioSample::from_snapshot(&s, 5);
        assert_eq!(r.net_type, None);
        assert_eq!(r.endc, None, "no network type, no EN-DC claim");
        assert_eq!(r.band, None);
        assert_eq!(r.rsrp_dbm, None);
        assert_eq!(r.nr_band, None);
    }

    #[test]
    fn the_ring_orders_dedups_and_caps() {
        let mut ring = RadioRing::new(3);
        for at in [30, 10, 20, 20, 40] {
            ring.push(radio(at, Some("B3"), None));
        }
        let ats: Vec<u64> = ring.samples().map(|s| s.at_ms).collect();
        assert_eq!(ats, vec![20, 30, 40]);
    }

    #[test]
    fn network_phase4() {
        use ProbeOutcome::*;
        // Association: only earlier samples, age labelled, stale and missing.
        let mut ring = RadioRing::new(16);
        ring.push(radio(2_000, Some("B3"), Some("cell-a")));
        ring.push(radio(1_000, Some("B3"), Some("cell-a")));
        ring.push(radio(9_000, Some("B7"), None));
        ring.push(radio(12_000, Some("B7"), Some("cell-b")));
        assert_eq!(
            associate_radio(&ring, 2_500, 3_000).0,
            RadioAssoc::Live { age_ms: 500 }
        );
        assert_eq!(
            associate_radio(&ring, 8_000, 3_000).0,
            RadioAssoc::Stale { age_ms: 6_000 }
        );
        assert_eq!(associate_radio(&ring, 500, 3_000).0, RadioAssoc::Missing);
        assert_eq!(
            associate_historical(&ring, 500, 3_000).0,
            RadioAssoc::After { lead_ms: 500 },
            "a later sample is used only by the historical view, and says so"
        );
        assert_eq!(associate_radio(&ring, 500, 3_000).1, None);

        // Events: band change observed; no cell change across the sample that
        // carried no cell; a burst of three; an inferred spike; a gap; a
        // local failure; a cancel; phase marks.
        let mut s = Vec::new();
        let mut seq = 0;
        let mut push = |s: &mut Vec<NetworkSample>, at, o, rtt| {
            s.push(sample(1, seq, at, o, rtt));
            seq += 1;
        };
        for i in 0..10 {
            push(&mut s, 1_000 + i * 100, Success, Some(20.0));
        }
        push(&mut s, 2_100, Success, Some(90.0));
        push(&mut s, 2_200, NoReply, None);
        push(&mut s, 2_300, Timeout, None);
        push(&mut s, 2_400, NoReply, None);
        push(&mut s, 9_500, Success, Some(21.0));
        push(&mut s, 9_600, ToolUnavailable, None);
        push(&mut s, 9_700, Cancelled, None);
        let mut timeline = PhaseTimeline::default();
        timeline.push(ProbeRunId(1), SpeedPhase::Download, 0, 100);
        let spans: Vec<(u64, PhaseSpan)> = timeline
            .spans
            .iter()
            .map(|sp| (1_000, sp.clone()))
            .collect();
        let events = correlation_events(&s, &ring, &spans, 300);
        let kinds: Vec<CorrKind> = events.iter().map(|e| e.kind).collect();
        let count = |k| kinds.iter().filter(|x| **x == k).count();
        assert_eq!(count(CorrKind::BandChange), 1);
        assert_eq!(count(CorrKind::CellChange), 0, "one side had no cell");
        assert_eq!(count(CorrKind::NoReplyBurst), 1);
        assert_eq!(count(CorrKind::LatencySpike), 1);
        assert_eq!(count(CorrKind::MeasurementGap), 1);
        assert_eq!(count(CorrKind::ProbeFailure), 1);
        assert_eq!(count(CorrKind::ProbeCancelled), 1);
        assert_eq!(count(CorrKind::PhaseChange), 1);
        assert!(count(CorrKind::StaleRadio) >= 1);
        let spike = events
            .iter()
            .find(|e| e.kind == CorrKind::LatencySpike)
            .unwrap();
        assert_eq!(spike.evidence, Evidence::Inferred);
        assert!(events
            .iter()
            .filter(|e| e.kind != CorrKind::LatencySpike)
            .all(|e| e.evidence == Evidence::Observed));
        for word in ["because", "caused", "due to"] {
            assert!(
                events.iter().all(|e| !e.detail.contains(word)),
                "no causal wording"
            );
        }
        assert!(events.windows(2).all(|w| w[0].at_ms <= w[1].at_ms));

        // Chart data: a gap starts a new segment; points resolve back.
        let chart = ChartFrame::build(&s);
        assert_eq!(chart.series.len(), 1);
        let segs = &chart.series[0].segments;
        assert_eq!(segs.len(), 2, "the losses split the line, never bridged");
        assert_eq!(segs[0].len(), 11);
        assert_eq!(segs[1].len(), 1);
        let p = segs[1][0];
        assert_eq!(p.sample.resolve(&s).unwrap().rtt_ms, Some(21.0));
        assert_eq!(chart.start_ms, Some(1_000));
        assert_eq!(chart.end_ms, Some(9_700));

        // The appendix: capped, redacted, lenient, versioned.
        let many: Vec<NetworkSample> = (0..APPENDIX_SAMPLES as u32 + 10)
            .map(|i| sample(2, i, i as u64, Success, Some(1.0)))
            .collect();
        let a = NetworkAppendix::new(many, timeline.spans.clone());
        assert_eq!(a.samples.len(), APPENDIX_SAMPLES);
        assert!(a.truncated);
        assert_eq!(a.samples[0].seq, 10, "the newest are kept");
        let r = a.redacted();
        assert!(r.samples.iter().all(|x| x.target.host == "(target 1)"));
        assert!(r
            .samples
            .iter()
            .all(|x| x.addr.as_deref() == Some("(hidden)")));
        assert_eq!(NetworkAppendix::label(None), "not recorded");

        let snap = crate::model::Snapshot::default();
        let mut frame = crate::record::RecordFrame::new(7, snap);
        assert!(
            frame.network.is_none(),
            "new() keeps two arguments, no appendix"
        );
        frame.network = Some(r.clone());
        let line = serde_json::to_string(&frame).unwrap();
        let back: crate::record::RecordFrame = serde_json::from_str(&line).unwrap();
        assert_eq!(back.network.as_ref(), Some(&r));
        let old =
            serde_json::to_value(crate::record::RecordFrame::new(7, Default::default())).unwrap();
        assert!(
            old.get("network").is_none(),
            "an absent appendix writes nothing"
        );
        let mut v: serde_json::Value = serde_json::from_str(&line).unwrap();
        v["network"]["v"] = 99.into();
        let other: crate::record::RecordFrame = serde_json::from_value(v.clone()).unwrap();
        assert!(
            other.network.is_none(),
            "another version reads as not recorded"
        );
        v["network"] = serde_json::json!({"v": 1, "samples": "garbage"});
        let bad: crate::record::RecordFrame = serde_json::from_value(v).unwrap();
        assert!(
            bad.network.is_none(),
            "a broken appendix never loses the frame"
        );
    }
}
