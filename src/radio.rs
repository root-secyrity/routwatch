//! Radio judgement that is not a colour: the quality scales every panel,
//! the advisor and the antenna class read, kept apart from the theme so a
//! palette paints a class and never decides one.

/// The quality of one reading on a fixed scale. The order is the scale's:
/// `Poor < Fair < Good`, so the worst of several readings is their minimum.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum QualityClass {
    Poor,
    Fair,
    Good,
}

impl QualityClass {
    /// The step the theme paints: 2 good, 1 fair, 0 poor.
    pub fn step(self) -> u8 {
        match self {
            QualityClass::Good => 2,
            QualityClass::Fair => 1,
            QualityClass::Poor => 0,
        }
    }

    /// The word a column prints for the class.
    pub fn word(self) -> &'static str {
        match self {
            QualityClass::Good => "good",
            QualityClass::Fair => "fair",
            QualityClass::Poor => "poor",
        }
    }
}

/// The lower edge of good and of fair on each scale, in dBm or dB. These are
/// display bands of this tool, not 3GPP requirements: `docs/limits.md` lists
/// them beside the reporting ranges they sit inside.
pub const RSRP_GOOD_DBM: f32 = -80.0;
pub const RSRP_FAIR_DBM: f32 = -100.0;
pub const RSRQ_GOOD_DB: f32 = -10.0;
pub const RSRQ_FAIR_DB: f32 = -15.0;
pub const SINR_GOOD_DB: f32 = 20.0;
pub const SINR_FAIR_DB: f32 = 10.0;
/// RSSI sits roughly 20 dB above RSRP on the same link, so it has its own
/// scale: on the RSRP cuts a -78 dBm RSSI would read good and be fair.
pub const RSSI_GOOD_DBM: f32 = -75.0;
pub const RSSI_FAIR_DBM: f32 = -95.0;

fn class_of(v: f32, good: f32, fair: f32) -> QualityClass {
    if v >= good {
        QualityClass::Good
    } else if v >= fair {
        QualityClass::Fair
    } else {
        QualityClass::Poor
    }
}

pub fn classify_rsrp(v: f32) -> QualityClass {
    class_of(v, RSRP_GOOD_DBM, RSRP_FAIR_DBM)
}

pub fn classify_rsrq(v: f32) -> QualityClass {
    class_of(v, RSRQ_GOOD_DB, RSRQ_FAIR_DB)
}

pub fn classify_sinr(v: f32) -> QualityClass {
    class_of(v, SINR_GOOD_DB, SINR_FAIR_DB)
}

pub fn classify_rssi(v: f32) -> QualityClass {
    class_of(v, RSSI_GOOD_DBM, RSSI_FAIR_DBM)
}

/// The worst class over whatever readings exist, None when there are none.
/// Absolute quality only: whether a reading improved is the Align engine's
/// question, never this one's.
pub fn quality_of(rsrp: Option<f32>, rsrq: Option<f32>, sinr: Option<f32>) -> Option<QualityClass> {
    [
        rsrp.map(classify_rsrp),
        rsrq.map(classify_rsrq),
        sinr.map(classify_sinr),
    ]
    .into_iter()
    .flatten()
    .min()
}

/// What a radio event says happened. Each is one edge between two
/// consecutive radio samples, so replaying a recording yields the same list
/// however often it is drawn. Interference and load are not here: no reading
/// this firmware sends can tell them apart from a weak link.
#[derive(Debug, Clone, PartialEq)]
pub enum RadioEventKind {
    /// The serving cell changed inside one carrier and one band.
    CellChanged,
    /// The downlink ARFCN changed inside one band.
    CarrierChanged,
    /// The band changed.
    BandChanged,
    /// The reads stopped for longer than one and a half cadences; stamped at
    /// the read that resumed them, which is when the silence is known.
    MeasurementGap {
        silent_ms: u64,
    },
    /// A read carried a value outside the accept range after one that did not.
    InvalidReadings {
        count: u8,
    },
    /// The Align engine reached a confirmed direction.
    AlignImproving,
    AlignDegrading,
}

/// One radio event, with the cell identity on both sides of the edge so a
/// panel can name what changed without reading the ring again.
#[derive(Debug, Clone, PartialEq)]
pub struct RadioEvent {
    pub at_ms: u64,
    pub kind: RadioEventKind,
    pub from_pci: Option<u32>,
    pub to_pci: Option<u32>,
    pub from_earfcn: Option<u32>,
    pub to_earfcn: Option<u32>,
    pub from_band: Option<String>,
    pub to_band: Option<String>,
}

impl RadioEvent {
    pub fn at(at_ms: u64, kind: RadioEventKind) -> RadioEvent {
        RadioEvent {
            at_ms,
            kind,
            from_pci: None,
            to_pci: None,
            from_earfcn: None,
            to_earfcn: None,
            from_band: None,
            to_band: None,
        }
    }
}

/// The events in a run of radio samples, oldest first. A sample with no cell
/// key moves no identity edge: a PCI alone never makes a new cell. Only
/// identity, silence and validity are read, never ENDC: a flag that the
/// anchor offers NR says nothing about an NR link.
pub fn radio_events<'a>(
    samples: impl IntoIterator<Item = &'a crate::network::radio::RadioSample>,
    cadence_ms: u64,
) -> Vec<RadioEvent> {
    use crate::cells::key_from_sample;
    use crate::network::radio::{is_missed_read, RadioSample};
    let mut out = Vec::new();
    let mut prev_at: Option<u64> = None;
    let mut prev_invalid = false;
    let mut keyed: Option<(&RadioSample, crate::cells::CellKey)> = None;
    for s in samples {
        if let Some(at) = prev_at {
            let gap = s.at_ms.saturating_sub(at);
            if is_missed_read(gap, cadence_ms) {
                out.push(RadioEvent::at(
                    s.at_ms,
                    RadioEventKind::MeasurementGap { silent_ms: gap },
                ));
            }
        }
        prev_at = Some(s.at_ms);
        let invalid = s.out_of_range > 0;
        if invalid && !prev_invalid {
            out.push(RadioEvent::at(
                s.at_ms,
                RadioEventKind::InvalidReadings {
                    count: s.out_of_range,
                },
            ));
        }
        prev_invalid = invalid;
        let Some(key) = key_from_sample(s) else {
            continue;
        };
        if let Some((old, old_key)) = &keyed {
            if *old_key != key {
                let band = |x: &RadioSample| x.band.clone().filter(|b| !b.is_empty() && b != "-");
                let (b0, b1) = (band(old), band(s));
                let kind = if b0.is_some() && b1.is_some() && b0 != b1 {
                    RadioEventKind::BandChanged
                } else if old.earfcn_dl.is_some()
                    && s.earfcn_dl.is_some()
                    && old.earfcn_dl != s.earfcn_dl
                {
                    RadioEventKind::CarrierChanged
                } else {
                    RadioEventKind::CellChanged
                };
                out.push(RadioEvent {
                    at_ms: s.at_ms,
                    kind,
                    from_pci: old.pci,
                    to_pci: s.pci,
                    from_earfcn: old.earfcn_dl,
                    to_earfcn: s.earfcn_dl,
                    from_band: b0,
                    to_band: b1,
                });
            }
        }
        keyed = Some((s, key));
    }
    out
}

/// The diagnostic reading of the ring at one generation: its events and the
/// counts a panel states beside them, each with the number of samples it
/// rests on. Built once per new sample, never per frame.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RadioDiagnostics {
    pub samples: usize,
    pub events: Vec<RadioEvent>,
    pub cell_changes: usize,
    pub gaps: usize,
    pub invalid_reads: usize,
}

impl RadioDiagnostics {
    pub fn build<'a>(
        samples: impl IntoIterator<Item = &'a crate::network::radio::RadioSample> + Clone,
        cadence_ms: u64,
    ) -> RadioDiagnostics {
        let events = radio_events(samples.clone(), cadence_ms);
        let mut d = RadioDiagnostics {
            samples: 0,
            cell_changes: 0,
            gaps: 0,
            invalid_reads: 0,
            events: Vec::new(),
        };
        for s in samples {
            d.samples += 1;
            if s.out_of_range > 0 {
                d.invalid_reads += 1;
            }
        }
        for e in &events {
            match e.kind {
                RadioEventKind::CellChanged
                | RadioEventKind::CarrierChanged
                | RadioEventKind::BandChanged => d.cell_changes += 1,
                RadioEventKind::MeasurementGap { .. } => d.gaps += 1,
                _ => {}
            }
        }
        d.events = events;
        d
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::network::radio::{RadioRing, RadioSample};

    fn read(at_ms: u64, pci: Option<u32>, earfcn: Option<u32>, band: &str) -> RadioSample {
        RadioSample {
            at_ms,
            pci,
            earfcn_dl: earfcn,
            band: Some(band.to_string()),
            sinr_db: Some(8.0),
            ..Default::default()
        }
    }

    /// The recording every assertion below reads: one cell, a 10 s silence,
    /// then one change of each kind, a read with no PCI, two out-of-range
    /// reads in a row and an ENDC flag that flips on every read.
    fn recording() -> Vec<RadioSample> {
        let mut rows = Vec::new();
        for i in 0..5 {
            rows.push(read(i * 1000, Some(117), Some(100), "B1"));
        }
        rows.push(read(14_000, Some(117), Some(100), "B1"));
        rows.push(read(15_000, Some(481), Some(100), "B1"));
        rows.push(read(16_000, Some(481), Some(275), "B1"));
        rows.push(read(17_000, Some(12), Some(1650), "B3"));
        rows.push(read(18_000, None, Some(1650), "B3"));
        rows.push(read(19_000, Some(12), Some(1650), "B3"));
        let mut bad = read(20_000, Some(12), Some(1650), "B3");
        bad.out_of_range = 1;
        bad.sinr_db = None;
        rows.push(bad.clone());
        bad.at_ms = 21_000;
        rows.push(bad);
        rows.push(read(22_000, Some(12), Some(1650), "B3"));
        for (i, r) in rows.iter_mut().enumerate() {
            r.endc = Some(i % 2 == 0);
        }
        rows
    }

    #[test]
    fn radio_events_fire_once_per_edge() {
        let rows = recording();
        let events = radio_events(rows.iter(), 1000);
        let kinds: Vec<_> = events.iter().map(|e| (e.at_ms, e.kind.clone())).collect();
        assert_eq!(
            kinds,
            vec![
                (14_000, RadioEventKind::MeasurementGap { silent_ms: 10_000 }),
                (15_000, RadioEventKind::CellChanged),
                (16_000, RadioEventKind::CarrierChanged),
                (17_000, RadioEventKind::BandChanged),
                (20_000, RadioEventKind::InvalidReadings { count: 1 }),
            ]
        );
        let cell = &events[1];
        assert_eq!((cell.from_pci, cell.to_pci), (Some(117), Some(481)));
        assert_eq!((cell.from_earfcn, cell.to_earfcn), (Some(100), Some(100)));
        assert_eq!(events[3].to_band.as_deref(), Some("B3"));

        // The same recording played twice, or played over itself, is the
        // same list: an event belongs to an edge, not to a pass.
        let mut ring = RadioRing::new(4320);
        for r in rows.iter().chain(rows.iter()) {
            ring.push(r.clone());
        }
        let d = ring.diagnostics(1000);
        assert_eq!(d.events, events);
        assert_eq!(
            (d.samples, d.cell_changes, d.gaps, d.invalid_reads),
            (rows.len(), 3, 1, 2)
        );

        // A frame without a sample reuses the reading; a new sample rebuilds it.
        let builds = ring.diagnostics_builds.get();
        assert!(std::rc::Rc::ptr_eq(&d, &ring.diagnostics(1000)));
        assert_eq!(ring.diagnostics_builds.get(), builds, "no sample, no build");
        ring.push(read(23_000, Some(12), Some(1650), "B3"));
        assert!(!std::rc::Rc::ptr_eq(&d, &ring.diagnostics(1000)));
        assert_eq!(ring.diagnostics(1000).events, events);
        assert_eq!(
            ring.diagnostics_builds.get(),
            builds + 1,
            "one build per read"
        );

        // ENDC alone moves nothing: the same cell with only the flag flipping.
        let flat: Vec<_> = (0..10)
            .map(|i| {
                let mut r = read(i * 1000, Some(117), Some(100), "B1");
                r.endc = Some(i % 2 == 1);
                r
            })
            .collect();
        assert!(radio_events(flat.iter(), 1000).is_empty());
    }

    #[test]
    fn the_quality_class_is_the_worst_reading() {
        assert_eq!(quality_of(None, None, None), None);
        assert_eq!(
            quality_of(Some(-70.0), None, None),
            Some(QualityClass::Good)
        );
        assert_eq!(
            quality_of(Some(-70.0), Some(-12.0), Some(25.0)),
            Some(QualityClass::Fair)
        );
        assert_eq!(
            quality_of(Some(-70.0), Some(-5.0), Some(9.9)),
            Some(QualityClass::Poor)
        );
        assert_eq!(classify_sinr(20.0), QualityClass::Good);
        assert_eq!(classify_sinr(10.0), QualityClass::Fair);
    }
}
