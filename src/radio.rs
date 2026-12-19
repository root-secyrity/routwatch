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
    /// The reads stopped for a silence [`crate::network::radio::is_missed_read`]
    /// calls missed; stamped at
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

    /// The mark a list prints before the event: an identity edge, a silence,
    /// a refused value, or a direction the Align engine confirmed.
    pub fn glyph(&self) -> &'static str {
        match self.kind {
            RadioEventKind::CellChanged
            | RadioEventKind::CarrierChanged
            | RadioEventKind::BandChanged => "▼",
            RadioEventKind::MeasurementGap { .. } => "×",
            RadioEventKind::InvalidReadings { .. } => "!",
            RadioEventKind::AlignImproving => "↑",
            RadioEventKind::AlignDegrading => "↓",
        }
    }

    /// The same mark in one ASCII cell, for the ascii graph style.
    pub fn ascii_glyph(&self) -> char {
        match self.kind {
            RadioEventKind::CellChanged
            | RadioEventKind::CarrierChanged
            | RadioEventKind::BandChanged => 'v',
            RadioEventKind::MeasurementGap { .. } => 'x',
            RadioEventKind::InvalidReadings { .. } => '!',
            RadioEventKind::AlignImproving => '^',
            RadioEventKind::AlignDegrading => '_',
        }
    }

    /// One line naming what changed, with both sides of an identity edge. A
    /// side the reads did not carry prints as `?`, never as a guess.
    pub fn describe(&self) -> String {
        let pci = |p: Option<u32>| p.map_or_else(|| "?".to_string(), |p| p.to_string());
        let arfcn = |p: Option<u32>| p.map_or_else(|| "?".to_string(), |p| p.to_string());
        match &self.kind {
            RadioEventKind::CellChanged => {
                let mut s = format!("cell PCI {} → {}", pci(self.from_pci), pci(self.to_pci));
                if let Some(b) = &self.to_band {
                    s.push_str(&format!(" · same {b}"));
                }
                if let Some(e) = self.to_earfcn {
                    s.push_str(&format!(" EARFCN {e}"));
                }
                s
            }
            RadioEventKind::CarrierChanged => format!(
                "carrier EARFCN {} → {} · PCI {} → {}",
                arfcn(self.from_earfcn),
                arfcn(self.to_earfcn),
                pci(self.from_pci),
                pci(self.to_pci)
            ),
            RadioEventKind::BandChanged => format!(
                "band {} → {} · PCI {} → {}",
                self.from_band.as_deref().unwrap_or("?"),
                self.to_band.as_deref().unwrap_or("?"),
                pci(self.from_pci),
                pci(self.to_pci)
            ),
            RadioEventKind::MeasurementGap { silent_ms } => {
                format!("gap {} without a read", gap_duration(*silent_ms))
            }
            RadioEventKind::InvalidReadings { count } => {
                format!("{count} value(s) outside the accept range")
            }
            RadioEventKind::AlignImproving => "Align confirmed IMPROVING".to_string(),
            RadioEventKind::AlignDegrading => "Align confirmed DEGRADING".to_string(),
        }
    }
}

/// The heading over the quality counts. It counts reads, not time: a slow
/// poll or a gap would give a time share to readings nobody took.
pub const SAMPLES_BY_QUALITY: &str = "SAMPLES BY QUALITY";

/// Reads of one metric per class, and the samples that carried no reading
/// of it at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct QualityCounts {
    pub good: usize,
    pub fair: usize,
    pub poor: usize,
    pub missing: usize,
}

impl QualityCounts {
    /// The reads the classes count, without the missing ones.
    pub fn read(&self) -> usize {
        self.good + self.fair + self.poor
    }
}

/// The quality counts of SINR, RSRP, RSRQ and RSSI over a run of samples, in
/// that order, on the scales above. A value that is not finite counts as
/// missing: it is no reading.
pub fn quality_distribution<'a>(
    samples: impl IntoIterator<Item = &'a crate::network::radio::RadioSample>,
) -> [QualityCounts; 4] {
    let mut out = [QualityCounts::default(); 4];
    let add = |slot: &mut QualityCounts, v: Option<f32>, class: fn(f32) -> QualityClass| match v
        .filter(|v| v.is_finite())
        .map(class)
    {
        Some(QualityClass::Good) => slot.good += 1,
        Some(QualityClass::Fair) => slot.fair += 1,
        Some(QualityClass::Poor) => slot.poor += 1,
        None => slot.missing += 1,
    };
    for s in samples {
        let [sinr, rsrp, rsrq, rssi] = &mut out;
        add(sinr, s.sinr_db, classify_sinr);
        add(rsrp, s.rsrp_dbm, classify_rsrp);
        add(rsrq, s.rsrq_db, classify_rsrq);
        add(rssi, s.rssi_dbm, classify_rssi);
    }
    out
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
        // Only fields both reads carry are compared, the rule
        // `crate::align::same_cell` follows: a read that lost its ARFCN or
        // its band is not a new cell.
        // The reference read is kept until a read names at least as much of
        // the cell, so an edge across a poorer read still shows, and `from_*`
        // quotes that reference.
        let band = |x: &RadioSample| x.band.clone().filter(|b| !b.is_empty() && b != "-");
        let moved = |a: Option<u32>, b: Option<u32>| a.is_some() && b.is_some() && a != b;
        let mut edge = false;
        if let Some((old, _)) = &keyed {
            let (b0, b1) = (band(old), band(s));
            let kind = if b0.is_some() && b1.is_some() && b0 != b1 {
                Some(RadioEventKind::BandChanged)
            } else if moved(old.earfcn_dl, s.earfcn_dl) {
                Some(RadioEventKind::CarrierChanged)
            } else if moved(old.pci, s.pci) {
                Some(RadioEventKind::CellChanged)
            } else {
                None
            };
            if let Some(kind) = kind {
                edge = true;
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
        let richer = match &keyed {
            None => true,
            Some((old, _)) => {
                (band(old).is_none() || band(s).is_some())
                    && (old.earfcn_dl.is_none() || s.earfcn_dl.is_some())
                    && (old.pci.is_none() || s.pci.is_some())
            }
        };
        if edge || richer {
            keyed = Some((s, key));
        }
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

/// A gap length as every view prints it: whole milliseconds below one
/// second, otherwise seconds with one decimal, so the same gap reads the same
/// on Align, Signal and the event list.
pub fn gap_duration(ms: u64) -> String {
    if ms < 1000 {
        format!("{ms} ms")
    } else {
        format!("{:.1} s", ms as f64 / 1000.0)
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

    /// The counts are reads per class on the classifiers the theme colours
    /// with, and a sample without the figure is counted apart, never as poor.
    #[test]
    fn the_quality_counts_are_reads_per_class() {
        use crate::network::radio::RadioSample;
        let s = |sinr: Option<f32>, rsrp: Option<f32>| RadioSample {
            sinr_db: sinr,
            rsrp_dbm: rsrp,
            ..Default::default()
        };
        let run = [
            s(Some(25.0), Some(-70.0)),
            s(Some(20.0), Some(-80.0)),
            s(Some(15.0), Some(-90.0)),
            s(Some(9.5), None),
            s(Some(f32::NAN), Some(-120.0)),
        ];
        let [sinr, rsrp, rsrq, rssi] = quality_distribution(run.iter());
        assert_eq!(
            sinr,
            QualityCounts {
                good: 2,
                fair: 1,
                poor: 1,
                missing: 1
            }
        );
        assert_eq!(
            rsrp,
            QualityCounts {
                good: 2,
                fair: 1,
                poor: 1,
                missing: 1
            }
        );
        assert_eq!(rsrq.read(), 0);
        assert_eq!(rssi.missing, 5);
        // A good count is a green cell on screen: the theme's step agrees
        // with the class each read was counted under.
        let theme = crate::theme::dark();
        let good_sinr = run
            .iter()
            .filter_map(|r| r.sinr_db.filter(|v| v.is_finite()))
            .filter(|v| theme.sinr_step(*v) == QualityClass::Good.step())
            .count();
        assert_eq!(good_sinr, sinr.good);
        let poor_rsrp = run
            .iter()
            .filter_map(|r| r.rsrp_dbm)
            .filter(|v| theme.rsrp_step(*v) == QualityClass::Poor.step())
            .count();
        assert_eq!(poor_rsrp, rsrp.poor);
    }

    #[test]
    fn gap_duration_has_one_form() {
        for (ms, want) in [
            (4_700, "4.7 s"),
            (4_000, "4.0 s"),
            (3_999, "4.0 s"),
            (1_500, "1.5 s"),
            (1_000, "1.0 s"),
            (999, "999 ms"),
            (500, "500 ms"),
            (0, "0 ms"),
            (25_000, "25.0 s"),
        ] {
            assert_eq!(gap_duration(ms), want, "{ms} ms");
        }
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
    fn a_read_that_drops_the_arfcn_moves_no_identity_edge() {
        // H122-373 11.0.2.21, measured 2026-11-21 to 2026-12-15: some reads
        // carry the PCI without the EARFCN; such a read is not a new cell.
        let dropped = [
            read(0, Some(12), Some(1650), "B3"),
            read(1000, Some(12), None, "B3"),
            read(2000, Some(12), Some(1650), "B3"),
        ];
        assert!(radio_events(dropped.iter(), 1000).is_empty());

        // An ARFCN that moves across the poorer read still shows, once, and
        // quotes the last read that named the carrier.
        let moved = [
            read(0, Some(12), Some(1650), "B3"),
            read(1000, Some(12), None, "B3"),
            read(2000, Some(12), Some(1300), "B3"),
        ];
        let events = radio_events(moved.iter(), 1000);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].kind, RadioEventKind::CarrierChanged);
        assert_eq!(
            (events[0].from_earfcn, events[0].to_earfcn),
            (Some(1650), Some(1300))
        );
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
