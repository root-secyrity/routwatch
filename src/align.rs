//! The alignment tab's numbers: one 15 s SINR average, the direction it moved
//! and the best average held since the serving cell last changed.
//!
//! Everything here is a pure function of the samples handed in: no clock, no
//! config, no render state. The caller keeps one bounded ring of samples and
//! asks for a view; the same samples always give the same view, so the tab can
//! be replayed from a designed sweep (fixtures/align-sweep.csv) instead of a
//! live radio.

/// The averaging window. The radio tier is read about once a second (p50
/// 939 ms, p95 1748 ms, measured 2026-11-22), so 15 s holds ten to sixteen
/// reads: long enough that a single dip moves the number by a fraction of a dB.
pub const ALIGN_WINDOW_SECS: u64 = 15;

/// Movement smaller than this is not a direction. 3.6 dB is three times the
/// SINR spread measured on a stationary link (1.202 dB over 200 frames,
/// 2026-11-22), the same bar the comparison uses for a real change.
pub const SINR_DEADBAND_DB: f64 = 3.6;

const WINDOW_MS: u64 = ALIGN_WINDOW_SECS * 1000;

/// The least evidence a window needs before its average may set a direction or
/// a peak: `ALIGN_MIN_READS` reads spanning at least `ALIGN_MIN_COVER_MS`. One
/// read is a value, not an average, and reads on the same instant cover no
/// time. Both numbers are an operational floor, not a field calibration: they
/// keep a single read from deciding anything and leave every comparison the
/// 4 s designed sweeps already make.
pub const ALIGN_MIN_READS: usize = 2;
pub const ALIGN_MIN_COVER_MS: u64 = 1000;

/// The longest stretch between two consecutive reads that still counts as one
/// measured run. A longer stretch breaks a hold time and disqualifies any
/// window it sits in from being a peak; a stretch exactly this long does not.
/// 5000 ms holds three reads at the p95 radio interval (1748 ms, H122-373,
/// measured 2026-11-12, docs/limits.md). It answers when evidence stops being
/// continuous, which is a different question from how long the strip carries
/// a read before drawing a gap (`align_held_max_ms` in the tab), so neither is
/// derived from the other. At a refresh slower than this every stretch breaks:
/// the tab then shows a direction but no hold time and no peak.
pub const HELD_GAP_MAX_MS: u64 = 5000;

/// One radio read as the tab needs it: the value and when it was read. A ring
/// of values has no time axis, so its length is not seconds and a window
/// cannot be cut from it; the sample carries its own stamp.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AlignSample {
    pub at_ms: u64,
    pub sinr_db: f64,
    /// The serving cell this read came from. A change clears the peak.
    pub pci: Option<u32>,
    /// The downlink carrier of that cell. A PCI is unique only inside its
    /// carrier, so the same PCI on another carrier is another cell.
    pub earfcn_dl: Option<u32>,
    /// The LTE band number (the `3` of `B3`), the identity left when the
    /// firmware reports no carrier.
    pub band: Option<u16>,
}

/// Whether two reads can belong to one serving cell, judged the way
/// `crate::cells::CellKey` keys a cell: by carrier and PCI, with the band
/// standing in for a missing carrier. Only fields both reads carry are
/// compared, so a read that lost one field is not a new cell on every read.
pub fn same_cell(a: &AlignSample, b: &AlignSample) -> bool {
    fn agree<T: PartialEq>(x: Option<T>, y: Option<T>) -> bool {
        match (x, y) {
            (Some(x), Some(y)) => x == y,
            _ => true,
        }
    }
    agree(a.earfcn_dl, b.earfcn_dl) && agree(a.band, b.band) && agree(a.pci, b.pci)
}

/// The best 15 s average held on the current cell.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PeakHold {
    pub sinr_db: f64,
    pub at_ms: u64,
    pub pci: Option<u32>,
}

/// Which way the average moved. Four states, because a missing comparison
/// window is not a direction: the tab says so instead of printing a steady
/// mark it never measured.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Rising,
    Falling,
    Steady,
    /// A window that has no 15 s before it yet: no direction can be read.
    NotComparable,
}

impl Direction {
    pub fn as_str(self) -> &'static str {
        match self {
            Direction::Rising => "IMPROVING",
            Direction::Falling => "DEGRADING",
            Direction::Steady => "HOLD HERE",
            Direction::NotComparable => "NOT COMPARABLE YET",
        }
    }

    pub fn arrow(self) -> &'static str {
        match self {
            Direction::Rising => "▲",
            Direction::Falling => "▼",
            Direction::Steady => "-",
            Direction::NotComparable => "·",
        }
    }
}

/// One frame's worth of the tab, owned: the renderer gets a value, never a
/// borrow into the sample ring.
#[derive(Clone, Debug, PartialEq)]
pub struct AlignView {
    /// The 15 s average, None when the window holds no read.
    pub average: Option<f64>,
    /// The average of the 15 s before that, None when it holds no read.
    pub previous: Option<f64>,
    pub direction: Direction,
    /// The best average since the serving cell last changed.
    pub peak: Option<PeakHold>,
    /// When the peak was cleared because the serving cell changed, so the tab
    /// can say it instead of showing a number that quietly restarted.
    pub cleared_at: Option<u64>,
    /// The stamp the view was built at, so a renderer can say how far back a
    /// peak sits without reading a clock of its own.
    pub newest_ms: u64,
    /// How many reads the 15 s window holds, so the panel can say what the
    /// average rests on instead of implying a fixed cadence.
    pub window_reads: usize,
    /// How much time the reads in the window actually cover: `now_ms` minus
    /// the oldest read in it, 0 when it holds none. A window that covers less
    /// than 15 s is a partial comparison, not a steady reading.
    pub covered_ms: u64,
    /// How long the current direction has held: `now_ms` minus the stamp of
    /// the oldest read in the newest run whose own direction reads the same.
    /// 0 for a direction no window can compare, so a reader never sees a hold
    /// time for a state that was never measured twice.
    pub held_ms: u64,
    /// The cell this segment was entered from, so the tab can name what the
    /// link left rather than only when the peak restarted. None while the
    /// whole ring is one cell.
    pub prev_pci: Option<u32>,
}

/// The mean SINR of the reads no more than `window_ms` old as of `now_ms`, or
/// None when the window holds none. Ages, not stamps, so a window that starts
/// before the clock did is not a special case.
pub fn sinr_average(samples: &[AlignSample], now_ms: u64, window_ms: u64) -> Option<f64> {
    mean_of(
        samples
            .iter()
            .filter(|s| in_window(s.at_ms, now_ms, window_ms)),
    )
}

/// A read belongs to a window when it is not from the future and its age is
/// under the window. The edges are exclusive on the old side, so neighbouring
/// windows never count the same read twice.
fn in_window(at_ms: u64, now_ms: u64, window_ms: u64) -> bool {
    at_ms <= now_ms && now_ms - at_ms < window_ms
}

fn mean_of<'a>(reads: impl Iterator<Item = &'a AlignSample>) -> Option<f64> {
    let mut sum = 0.0;
    let mut n = 0u32;
    for s in reads {
        sum += s.sinr_db;
        n += 1;
    }
    (n > 0).then(|| sum / f64::from(n))
}

/// The view of the samples as of `now_ms`.
///
/// The peak only covers the current serving cell: a cell change starts a new
/// segment, and the best average of the old cell is not this cell's peak.
pub fn align_engine(samples: &[AlignSample], now_ms: u64) -> AlignView {
    // A value outside the accept range is not a reading, and neither is one
    // that is not finite: one `inf` would make every average after it `inf`.
    let mut sorted: Vec<AlignSample> = Vec::with_capacity(samples.len());
    sorted.extend(
        samples
            .iter()
            .filter(|s| crate::network::radio::plausible_sinr(s.sinr_db))
            .copied(),
    );
    sorted.sort_by_key(|s| s.at_ms);

    let seg_start = last_cell_change(&sorted);
    let segment = &sorted[seg_start..];

    let window: Vec<&AlignSample> = segment
        .iter()
        .filter(|s| in_window(s.at_ms, now_ms, WINDOW_MS))
        .collect();
    let average = mean_of(window.iter().copied());
    let previous = mean_of(segment.iter().filter(|s| {
        in_window(s.at_ms, now_ms, 2 * WINDOW_MS) && !in_window(s.at_ms, now_ms, WINDOW_MS)
    }));
    // Sorted ascending, so the first read of the window is the oldest one.
    let covered_ms = window
        .first()
        .map_or(0, |first| now_ms.saturating_sub(first.at_ms));
    let direction = direction_at(segment, now_ms);

    // The peak is a rolling average, not a single reading: one spike is not a
    // best window, and the tab's own number is an average. A window counts
    // only with the evidence a direction needs and no break in it. Equal
    // averages tie to the earliest stamp, which is when the level was reached.
    let mut peak: Option<PeakHold> = None;
    for s in segment {
        let Some(avg) = evidenced(segment, s.at_ms, 0) else {
            continue;
        };
        if has_break(segment, s.at_ms) {
            continue;
        }
        let held = PeakHold {
            sinr_db: avg,
            at_ms: s.at_ms,
            pci: s.pci,
        };
        if peak.is_none_or(|best| held.sinr_db > best.sinr_db) {
            peak = Some(held);
        }
    }

    AlignView {
        average,
        previous,
        direction,
        peak,
        cleared_at: (seg_start > 0).then(|| sorted[seg_start].at_ms),
        newest_ms: now_ms,
        window_reads: window.len(),
        covered_ms,
        held_ms: held_ms(segment, now_ms, direction),
        prev_pci: (seg_start > 0).then(|| sorted[seg_start - 1].pci).flatten(),
    }
}

/// The direction the segment reads at `now_ms`: the same comparison the view
/// prints, as a function of a stamp, so a hold time can be measured by asking
/// it again at older stamps instead of guessing from the sample values.
fn direction_at(segment: &[AlignSample], now_ms: u64) -> Direction {
    let average = evidenced(segment, now_ms, 0);
    let previous = evidenced(segment, now_ms, WINDOW_MS);
    match (average, previous) {
        (Some(now), Some(was)) if now - was > SINR_DEADBAND_DB => Direction::Rising,
        (Some(now), Some(was)) if was - now > SINR_DEADBAND_DB => Direction::Falling,
        (Some(_), Some(_)) => Direction::Steady,
        _ => Direction::NotComparable,
    }
}

/// The reads of one window, `skip_ms` back from `now_ms`: how many there are,
/// their mean, and the time between the oldest and the newest of them. The
/// current window is `skip_ms = 0`, the one before it `skip_ms = WINDOW_MS`.
fn reads_in(segment: &[AlignSample], now_ms: u64, skip_ms: u64) -> (usize, Option<f64>, u64) {
    let Some(end) = now_ms.checked_sub(skip_ms) else {
        return (0, None, 0);
    };
    let window = window_of(segment, end);
    let n = window.len();
    let sum: f64 = window.iter().fold(0.0, |sum, s| sum + s.sinr_db);
    let cover = match (window.first(), window.last()) {
        (Some(first), Some(last)) => last.at_ms.saturating_sub(first.at_ms),
        _ => 0,
    };
    (n, (n > 0).then_some(sum / n as f64), cover)
}

/// The reads of a segment sorted by stamp that `in_window` places in the
/// window ending at `end_ms`, found by bisection: the peak and the hold time
/// ask this for every read, so it must not cost the square of the ring.
fn window_of(segment: &[AlignSample], end_ms: u64) -> &[AlignSample] {
    let hi = segment.partition_point(|s| s.at_ms <= end_ms);
    let lo = segment[..hi].partition_point(|s| {
        end_ms
            .checked_sub(WINDOW_MS)
            .is_some_and(|start| s.at_ms <= start)
    });
    &segment[lo..hi]
}

/// The window's mean when it carries enough evidence to compare, else None.
fn evidenced(segment: &[AlignSample], now_ms: u64, skip_ms: u64) -> Option<f64> {
    let (n, mean, cover) = reads_in(segment, now_ms, skip_ms);
    (n >= ALIGN_MIN_READS && cover >= ALIGN_MIN_COVER_MS)
        .then_some(mean)
        .flatten()
}

/// Whether the window ending at `now_ms` holds a stretch between consecutive
/// reads longer than `HELD_GAP_MAX_MS`.
fn has_break(segment: &[AlignSample], now_ms: u64) -> bool {
    window_of(segment, now_ms)
        .windows(2)
        .any(|pair| pair[1].at_ms - pair[0].at_ms > HELD_GAP_MAX_MS)
}

/// How long `direction` has held as of `now_ms`: walk the segment from the
/// newest read backwards while each read's own direction reads the same and
/// no stretch between two reads is longer than `HELD_GAP_MAX_MS`, and return
/// the age of the oldest read of that run.
///
/// The walk cannot leave the segment, so a cell change resets the number by
/// construction and no separate reset site can be forgotten. A direction no
/// window can compare has no hold time: it was never measured twice. Time with
/// no reads in it was not measured, so it is never held time.
fn held_ms(segment: &[AlignSample], now_ms: u64, direction: Direction) -> u64 {
    if direction == Direction::NotComparable {
        return 0;
    }
    let mut oldest: Option<u64> = None;
    for s in segment.iter().rev() {
        if s.at_ms > now_ms || direction_at(segment, s.at_ms) != direction {
            break;
        }
        if oldest.is_some_and(|newer| newer - s.at_ms > HELD_GAP_MAX_MS) {
            break;
        }
        oldest = Some(s.at_ms);
    }
    oldest.map_or(0, |at| now_ms.saturating_sub(at))
}

/// The index where the current serving cell begins: the first read that
/// `same_cell` cannot place on the cell before it, or 0 when the whole slice
/// is one cell. Each field is compared with the last value a read carried, so
/// a read that lost its PCI is neither a new cell nor a bridge that hides a
/// change on either side of it.
fn last_cell_change(samples: &[AlignSample]) -> usize {
    let mut start = 0;
    let Some(first) = samples.first() else {
        return 0;
    };
    let mut known = *first;
    for (i, s) in samples.iter().enumerate().skip(1) {
        if !same_cell(&known, s) {
            start = i;
            known = *s;
        } else {
            known.pci = s.pci.or(known.pci);
            known.earfcn_dl = s.earfcn_dl.or(known.earfcn_dl);
            known.band = s.band.or(known.band);
        }
    }
    start
}

/// The rows of a sweep CSV: `at_ms,sinr_db,pci,rsrp_dbm,band,earfcn`.
///
/// The first three columns are required. `band` (`B3` or `3`) and `earfcn`
/// (the downlink carrier) are read when present and feed the cell identity;
/// `rsrp_dbm` keeps a row readable by hand and is ignored. A `sinr_db` that is
/// not a finite number, or that lies outside the accept range, is a broken row. A first line whose first field is `at_ms` is a
/// header, blank lines are skipped, and every field is trimmed, so a file with
/// CRLF endings parses. An empty `pci` is a read that carried no cell. Errors
/// name the 1-based physical line, so a hand-edited sweep points at the row
/// that broke instead of at the file.
pub fn sweep_from_csv(text: &str) -> Result<Vec<AlignSample>, String> {
    let mut rows = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let n = i + 1;
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let cells: Vec<&str> = line.split(',').map(str::trim).collect();
        if n == 1 && cells[0].eq_ignore_ascii_case("at_ms") {
            continue;
        }
        if cells.len() < 3 {
            return Err(format!(
                "line {n}: a sweep row needs at least 3 columns, found {}",
                cells.len()
            ));
        }
        let at_ms: u64 = cells[0]
            .parse()
            .map_err(|_| format!("line {n}: at_ms is not a whole number: {:?}", cells[0]))?;
        let sinr_db: f64 = cells[1]
            .parse()
            .ok()
            .filter(|v: &f64| v.is_finite())
            .ok_or_else(|| format!("line {n}: sinr_db is not a number: {:?}", cells[1]))?;
        if !crate::network::radio::plausible_sinr(sinr_db) {
            let r = crate::network::radio::RADIO_ACCEPT_RANGE.sinr_db;
            return Err(format!(
                "line {n}: sinr_db {sinr_db} is outside the accept range {} to {} dB",
                r.lo, r.hi
            ));
        }
        let pci = if cells[2].is_empty() {
            None
        } else {
            Some(
                cells[2]
                    .parse::<u32>()
                    .map_err(|_| format!("line {n}: pci is not a whole number: {:?}", cells[2]))?,
            )
        };
        let band = cells.get(4).and_then(|b| band_number(b));
        let earfcn_dl = match cells.get(5).copied().filter(|c| !c.is_empty()) {
            None => None,
            Some(c) => Some(
                c.parse::<u32>()
                    .map_err(|_| format!("line {n}: earfcn is not a whole number: {c:?}"))?,
            ),
        };
        rows.push(AlignSample {
            at_ms,
            sinr_db,
            pci,
            earfcn_dl,
            band,
        });
    }
    Ok(rows)
}

/// The band number of `B3` or `3`; anything else is no band.
pub fn band_number(text: &str) -> Option<u16> {
    let text = text.trim();
    text.strip_prefix(['B', 'b']).unwrap_or(text).parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A burst of reads one second apart, all on one value and one cell.
    fn burst(at_ms: u64, n: u64, sinr_db: f64, pci: Option<u32>) -> Vec<AlignSample> {
        (0..n)
            .map(|i| AlignSample {
                at_ms: at_ms + i * 1000,
                sinr_db,
                pci,
                earfcn_dl: None,
                band: None,
            })
            .collect()
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn the_average_is_the_mean_of_its_window() {
        let samples = vec![
            // Older than both windows: it must not be averaged in either.
            AlignSample {
                at_ms: 0,
                sinr_db: 3.0,
                pci: Some(100),
                earfcn_dl: None,
                band: None,
            },
            AlignSample {
                at_ms: 40_000,
                sinr_db: 2.0,
                pci: Some(100),
                earfcn_dl: None,
                band: None,
            },
            AlignSample {
                at_ms: 41_000,
                sinr_db: 4.0,
                pci: Some(100),
                earfcn_dl: None,
                band: None,
            },
            AlignSample {
                at_ms: 42_000,
                sinr_db: 6.0,
                pci: Some(100),
                earfcn_dl: None,
                band: None,
            },
        ];
        let view = align_engine(&samples, 42_000);
        assert!(close(view.average.unwrap(), 4.0), "{view:?}");
        assert!(
            view.previous.is_none(),
            "the older window is empty: {view:?}"
        );
        assert_eq!(
            view.direction,
            Direction::NotComparable,
            "no 15 s before this one means no direction yet: {view:?}"
        );
    }

    #[test]
    fn a_move_inside_the_deadband_is_steady_and_four_db_is_a_direction() {
        let mut samples = burst(0, 3, 5.0, Some(100));
        samples.extend(burst(20_000, 3, 8.0, Some(100)));
        let view = align_engine(&samples, 22_000);
        assert!(close(view.previous.unwrap(), 5.0), "{view:?}");
        assert!(close(view.average.unwrap(), 8.0), "{view:?}");
        assert_eq!(
            view.direction,
            Direction::Steady,
            "3 dB is inside the 3.6 dB deadband: {view:?}"
        );

        let mut up = burst(0, 3, 5.0, Some(100));
        up.extend(burst(20_000, 3, 9.0, Some(100)));
        assert_eq!(align_engine(&up, 22_000).direction, Direction::Rising);

        let mut down = burst(0, 3, 5.0, Some(100));
        down.extend(burst(20_000, 3, 1.0, Some(100)));
        assert_eq!(align_engine(&down, 22_000).direction, Direction::Falling);
    }

    #[test]
    fn the_peak_clears_when_the_cell_changes() {
        let mut samples = burst(0, 3, 10.0, Some(100));
        samples.extend(burst(20_000, 3, 3.0, Some(200)));
        let view = align_engine(&samples, 22_000);
        let peak = view.peak.unwrap();
        assert!(
            close(peak.sinr_db, 3.0),
            "the old cell's 10 dB is gone: {view:?}"
        );
        assert_eq!(peak.pci, Some(200));
        assert_eq!(
            peak.at_ms, 21_000,
            "the first window on the new cell that holds two reads"
        );
        assert_eq!(
            view.cleared_at,
            Some(20_000),
            "the tab must be able to say the peak restarted: {view:?}"
        );
    }

    #[test]
    fn a_held_direction_names_how_long_it_held() {
        let mut rising = burst(0, 3, 5.0, Some(100));
        rising.extend(burst(20_000, 3, 9.0, Some(100)));
        let view = align_engine(&rising, 22_000);
        assert_eq!(view.direction, Direction::Rising, "{view:?}");
        assert_eq!(
            view.held_ms, 1_000,
            "the run of reads that each read rising starts at 21 s, the first read \
             whose window holds two reads: {view:?}"
        );

        let thin = burst(0, 3, 5.0, Some(100));
        let view = align_engine(&thin, 2_000);
        assert_eq!(view.direction, Direction::NotComparable);
        assert_eq!(
            view.held_ms, 0,
            "a state no window can compare was never measured twice: {view:?}"
        );

        // The walk cannot leave the segment, so the hold time of a direction
        // read after a cell change counts from the new cell, not from the old
        // one's reads.
        let mut crossed = burst(20_000, 3, 3.0, Some(200));
        crossed.extend(burst(40_000, 3, 9.0, Some(200)));
        let mut after_change = burst(0, 3, 10.0, Some(100));
        after_change.extend(crossed);
        let view = align_engine(&after_change, 42_000);
        assert_eq!(view.direction, Direction::Rising, "{view:?}");
        assert_eq!(
            view.held_ms, 1_000,
            "counted inside the new cell's segment: {view:?}"
        );
    }

    #[test]
    fn the_view_names_the_cell_it_left() {
        let mut samples = burst(0, 3, 10.0, Some(100));
        samples.extend(burst(20_000, 3, 3.0, Some(200)));
        let view = align_engine(&samples, 22_000);
        assert_eq!(
            view.prev_pci,
            Some(100),
            "the read before the segment started, not the one it started on: {view:?}"
        );
        assert_eq!(view.peak.unwrap().pci, Some(200), "{view:?}");
        assert_eq!(view.cleared_at, Some(20_000), "{view:?}");

        let one_cell = burst(0, 6, 7.0, Some(100));
        assert!(
            align_engine(&one_cell, 5_000).prev_pci.is_none(),
            "one cell all along has no cell to name"
        );

        let mut from_unknown = burst(0, 3, 10.0, None);
        from_unknown.extend(burst(20_000, 3, 3.0, Some(200)));
        assert!(
            align_engine(&from_unknown, 22_000).prev_pci.is_none(),
            "a read that carried no cell names none"
        );
    }

    #[test]
    fn the_peak_is_the_best_average_not_the_last() {
        let mut samples = burst(0, 3, 5.0, Some(100));
        samples.extend(burst(20_000, 3, 9.0, Some(100)));
        samples.extend(burst(40_000, 3, 7.0, Some(100)));
        let view = align_engine(&samples, 42_000);
        let peak = view.peak.unwrap();
        assert!(close(peak.sinr_db, 9.0), "{view:?}");
        assert_eq!(
            peak.at_ms, 21_000,
            "when 9 dB was first held by a window of two reads"
        );
        assert!(close(view.average.unwrap(), 7.0), "{view:?}");
        assert!(view.cleared_at.is_none(), "one cell all along: {view:?}");
    }

    #[test]
    fn a_window_without_reads_has_no_average_and_no_peak() {
        let empty = align_engine(&[], 10_000);
        assert_eq!(empty.average, None);
        assert_eq!(empty.peak, None);
        assert_eq!(empty.direction, Direction::NotComparable);
        assert_eq!(empty.window_reads, 0);
        assert_eq!(empty.covered_ms, 0);

        let old = burst(0, 3, 9.0, Some(100));
        let view = align_engine(&old, 100_000);
        assert_eq!(view.average, None, "the reads are 100 s old: {view:?}");
        assert_eq!(view.previous, None);
        assert!(
            view.peak.is_some(),
            "the session peak outlives the window: {view:?}"
        );
    }

    /// The designed sweep in fixtures/align-sweep.csv: 15 flat reads on 2.0 dB,
    /// a 1 dB per 4 s ramp to 12.0, a plateau, a fall, then the serving cell
    /// changes at row 51 and the signal drops back to 2.0. Only the SINR moves.
    const SWEEP: &str = include_str!("../fixtures/align-sweep.csv");

    fn sweep() -> Vec<AlignSample> {
        sweep_from_csv(SWEEP).expect("the committed fixture parses")
    }

    #[test]
    fn the_sweep_fixture_turns_the_arrow_at_the_measured_rows() {
        let rows = sweep();
        assert_eq!(rows.len(), 60, "60 designed reads");
        let mut rising = Vec::new();
        let mut falling = Vec::new();
        for i in 1..=rows.len() {
            match align_engine(&rows[..i], rows[i - 1].at_ms).direction {
                Direction::Rising => rising.push(i),
                Direction::Falling => falling.push(i),
                Direction::Steady | Direction::NotComparable => {}
            }
        }
        assert_eq!(
            rising,
            (21..=26).collect::<Vec<_>>(),
            "the ramp clears the 3.6 dB deadband at row 21 and stops clearing it at row 27"
        );
        assert_eq!(
            falling,
            (45..=50).collect::<Vec<_>>(),
            "the fall clears it at row 45, and row 51 starts a new cell"
        );
    }

    #[test]
    fn the_sweep_fixture_clears_the_peak_at_the_cell_change() {
        let rows = sweep();

        let held = align_engine(&rows[..50], rows[49].at_ms);
        let peak = held.peak.expect("a peak on the first cell");
        assert!(close(peak.sinr_db, 12.0), "{held:?}");
        assert_eq!(peak.at_ms, 108_000, "the first window that averaged 12.0");
        assert_eq!(peak.pci, Some(100));
        assert!(held.cleared_at.is_none(), "one cell so far: {held:?}");

        // Two reads on the new cell: one read is a value, not a window.
        let cleared = align_engine(&rows[..52], rows[51].at_ms);
        let peak = cleared.peak.expect("a peak on the second cell");
        assert!(
            close(peak.sinr_db, 2.0),
            "the old cell's 12 dB must not follow the read onto the new one: {cleared:?}"
        );
        assert_eq!(peak.pci, Some(200));
        assert_eq!(
            cleared.cleared_at,
            Some(200_000),
            "the tab must be able to date the restart: {cleared:?}"
        );
    }

    #[test]
    fn a_flat_sweep_never_leaves_steady() {
        let rows = sweep();
        for i in 1..=15 {
            let view = align_engine(&rows[..i], rows[i - 1].at_ms);
            let expected = if i <= 5 {
                // The window a row is compared against needs two reads, and
                // on 4 s spacing it first holds two at the sixth row.
                Direction::NotComparable
            } else {
                Direction::Steady
            };
            assert_eq!(view.direction, expected, "prefix {i}: {view:?}");
        }

        // A longer flat run at a different spacing: a window sliding over a
        // constant series can never clear the deadband.
        let flat = burst(0, 40, 2.0, Some(100));
        for i in 1..=flat.len() {
            let view = align_engine(&flat[..i], flat[i - 1].at_ms);
            let expected = if i <= 16 {
                // 1 s spacing needs 17 reads before the previous window holds
                // two reads a second apart.
                Direction::NotComparable
            } else {
                Direction::Steady
            };
            assert_eq!(view.direction, expected, "prefix {i}: {view:?}");
        }
    }

    #[test]
    fn a_thin_window_is_not_comparable_not_steady() {
        // Three designed reads on 4 s: the window has an average but the 15 s
        // before it holds nothing, so the tab must not claim a direction.
        let rows: Vec<AlignSample> = (0..3)
            .map(|k| AlignSample {
                at_ms: k * 4000,
                sinr_db: 2.0,
                pci: Some(100),
                earfcn_dl: None,
                band: None,
            })
            .collect();
        let view = align_engine(&rows, 8000);
        assert_eq!(view.average, Some(2.0), "{view:?}");
        assert_eq!(view.direction, Direction::NotComparable, "{view:?}");
        assert_eq!(view.window_reads, 3, "{view:?}");
        assert_eq!(view.covered_ms, 8000, "{view:?}");
    }

    /// The bisection finds exactly the reads the window rule admits, in the
    /// same order, so every mean, count, cover and break computed from it is
    /// the one a scan of the whole segment gives, bit for bit.
    #[test]
    fn the_bisected_window_is_the_scanned_window() {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = |m: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % m
        };
        for round in 0..200 {
            let mut at = next(3) * next(20_000);
            let mut segment = Vec::new();
            for _ in 0..next(80) {
                // Same instant, a normal read, a jitter, a stall past the gap.
                at += [0, 1000, 1700, 6000, 16_000][next(5) as usize];
                segment.push(AlignSample {
                    at_ms: at,
                    sinr_db: next(400) as f64 / 10.0 - 20.0,
                    pci: Some(1),
                    earfcn_dl: None,
                    band: None,
                });
            }
            let mut ends: Vec<u64> = vec![0, 1, WINDOW_MS - 1, WINDOW_MS, WINDOW_MS + 1];
            for s in &segment {
                for d in [0, 1, WINDOW_MS - 1, WINDOW_MS, WINDOW_MS + 1] {
                    ends.extend([s.at_ms.saturating_sub(d), s.at_ms + d]);
                }
            }
            for end in ends {
                let scanned: Vec<AlignSample> = segment
                    .iter()
                    .filter(|s| in_window(s.at_ms, end, WINDOW_MS))
                    .copied()
                    .collect();
                assert_eq!(
                    window_of(&segment, end),
                    &scanned[..],
                    "round {round} end {end}"
                );
            }
        }
    }

    #[test]
    fn the_view_names_the_reads_inside_its_window() {
        // Six reads on 4 s, read at the sixth stamp: the window holds the
        // four that are under 15 s old and covers the 12 s between them, and
        // the two older reads give it a window to be compared against.
        let rows: Vec<AlignSample> = (0..6)
            .map(|k| AlignSample {
                at_ms: k * 4000,
                sinr_db: 2.0,
                pci: Some(100),
                earfcn_dl: None,
                band: None,
            })
            .collect();
        let view = align_engine(&rows, 20_000);
        assert_eq!(view.window_reads, 4, "{view:?}");
        assert_eq!(view.covered_ms, 12_000, "{view:?}");
        assert_eq!(
            view.average,
            Some(2.0),
            "the average is those four: {view:?}"
        );
        assert_eq!(view.direction, Direction::Steady, "{view:?}");
    }

    /// A designed flat capture: 200 reads on 4 s in one cell, with a 1.2 dB
    /// ripple that sits well inside the deadband. It is the guard that a
    /// station-keeping session never prints a direction it did not measure.
    const STATIONARY: &str = include_str!("../fixtures/stationary.csv");

    #[test]
    fn a_stationary_capture_never_turns_the_arrow() {
        let rows = sweep_from_csv(STATIONARY).expect("the committed stationary fixture parses");
        assert_eq!(rows.len(), 200, "200 designed reads");
        assert!(
            rows.iter().all(|r| r.pci == Some(100)),
            "the fixture must stay on one cell"
        );

        let mut steady = 0;
        for i in 1..=rows.len() {
            let view = align_engine(&rows[..i], rows[i - 1].at_ms);
            match view.direction {
                Direction::Steady => steady += 1,
                Direction::NotComparable => {
                    assert!(
                        i <= 5,
                        "only the rows before a two-read comparison window are partial: {i}"
                    );
                }
                other => panic!("a flat capture turned the arrow at row {i}: {other:?}"),
            }
        }
        assert_eq!(steady, 195, "every row with a comparison holds");
    }

    #[test]
    fn sweep_from_csv_rejects_a_bad_row() {
        let short = sweep_from_csv("at_ms,sinr_db,pci\n0,2.0\n").unwrap_err();
        assert!(short.contains("line 2"), "{short}");

        let bad = sweep_from_csv("at_ms,sinr_db,pci\n0,not-a-number,100\n").unwrap_err();
        assert!(bad.contains("line 2"), "{bad}");
        assert!(bad.contains("sinr_db"), "{bad}");

        let no_cell = sweep_from_csv("at_ms,sinr_db,pci\r\n0,2.0,\r\n").expect("a CRLF row");
        assert_eq!(
            no_cell,
            vec![AlignSample {
                at_ms: 0,
                sinr_db: 2.0,
                pci: None,
                earfcn_dl: None,
                band: None,
            }],
            "an empty pci is a read with no cell"
        );

        assert!(sweep_from_csv("").expect("empty input").is_empty());
        assert!(sweep_from_csv("at_ms,sinr_db,pci\n")
            .expect("a header alone")
            .is_empty());
    }

    /// The peak is an average of a window, so a window holding one read is not
    /// a peak: the mean has nothing to smooth and the number is a single
    /// reading wearing the word "best".
    #[test]
    fn a_peak_needs_a_window_with_more_than_one_read() {
        let one = vec![AlignSample {
            at_ms: 0,
            sinr_db: 20.0,
            pci: Some(100),
            earfcn_dl: None,
            band: None,
        }];
        let view = align_engine(&one, 0);
        assert_eq!(
            view.covered_ms, 0,
            "one read covers no time at all: {view:?}"
        );
        assert_eq!(
            view.peak, None,
            "a window that covers 0 ms is not a 15 s best: {view:?}"
        );

        let pair = burst(0, 2, 20.0, Some(100));
        let view = align_engine(&pair, 1_000);
        let peak = view.peak.expect("two reads are a window");
        assert!(close(peak.sinr_db, 20.0), "{view:?}");
        assert_eq!(
            peak.at_ms, 1_000,
            "the first stamp whose window holds two reads: {view:?}"
        );
    }

    /// A direction compares two averages, and the average of one read is that
    /// read: a 3.6 dB deadband cannot reject noise it never measured.
    #[test]
    fn a_direction_needs_more_than_one_read_in_each_window() {
        let two = vec![
            AlignSample {
                at_ms: 0,
                sinr_db: 1.0,
                pci: Some(1),
                earfcn_dl: None,
                band: None,
            },
            AlignSample {
                at_ms: 20_000,
                sinr_db: 9.0,
                pci: Some(1),
                earfcn_dl: None,
                band: None,
            },
        ];
        let view = align_engine(&two, 20_000);
        assert_eq!(view.window_reads, 1, "one read in the window: {view:?}");
        assert_eq!(
            view.direction,
            Direction::NotComparable,
            "one read against one read is not a measured move: {view:?}"
        );
        assert_eq!(
            view.held_ms, 0,
            "a state no window can compare has no hold time: {view:?}"
        );
    }

    /// A PCI is unique only inside its carrier, which is why the catalog keys a
    /// cell by `(earfcn_dl, pci)` and keeps a band key for a read whose
    /// firmware gave no ARFCN (`crate::cells::CellKey`). The engine must use
    /// the same identity: a read that moved carrier is a new cell even when the
    /// PCI repeats.
    #[test]
    fn the_same_pci_on_another_carrier_is_another_cell() {
        let moved = sweep_from_csv(concat!(
            "at_ms,sinr_db,pci,rsrp_dbm,band,earfcn\n",
            "0,1,1,-90,B1,100\n1000,1,1,-90,B1,100\n2000,1,1,-90,B1,100\n",
            "20000,9,1,-90,B3,1650\n21000,9,1,-90,B3,1650\n22000,9,1,-90,B3,1650\n",
        ))
        .expect("the rows parse");
        let view = align_engine(&moved, 22_000);
        assert_eq!(
            view.cleared_at,
            Some(20_000),
            "the carrier changed, so the peak restarts there: {view:?}"
        );
        assert_eq!(
            view.direction,
            Direction::NotComparable,
            "the old carrier's reads are not this cell's previous window: {view:?}"
        );
        assert!(
            close(view.peak.expect("a peak on the new carrier").sinr_db, 9.0),
            "the old carrier's level must not follow the read across: {view:?}"
        );

        // No ARFCN and no PCI: the band is then the only identity there is, and
        // a band change is still a cell change.
        let banded = sweep_from_csv(concat!(
            "at_ms,sinr_db,pci,rsrp_dbm,band\n",
            "0,1,,-90,B1\n1000,1,,-90,B1\n2000,1,,-90,B1\n",
            "20000,9,,-90,B3\n21000,9,,-90,B3\n22000,9,,-90,B3\n",
        ))
        .expect("the rows parse");
        let view = align_engine(&banded, 22_000);
        assert_eq!(
            view.cleared_at,
            Some(20_000),
            "a band change with no PCI is still a change of cell: {view:?}"
        );
        assert_eq!(view.direction, Direction::NotComparable, "{view:?}");
    }

    /// A sweep row is a reading. A value that is not a finite number is a
    /// broken row, and the engine must never average it: one `inf` makes every
    /// later average `inf`. A finite value outside the accept range is broken
    /// the same way; the range edges are readings.
    #[test]
    fn sweep_from_csv_rejects_a_reading_no_radio_reports() {
        for bad in ["NaN", "inf", "-inf", "infinity", "1e999"] {
            let err = sweep_from_csv(&format!("at_ms,sinr_db,pci\n0,{bad},1\n"))
                .expect_err(bad)
                .to_string();
            assert!(err.contains("line 2"), "{bad}: {err}");
            assert!(err.contains("sinr_db"), "{bad}: {err}");
        }
        for far in ["55", "-30"] {
            let err = sweep_from_csv(&format!("at_ms,sinr_db,pci\n0,1,1\n1000,{far},1\n"))
                .expect_err(far);
            assert!(
                err.contains("line 3") && err.contains("accept range"),
                "{far}: {err}"
            );
        }
        // The band the tab itself draws is a reading, and so are the range edges.
        let ok = sweep_from_csv("at_ms,sinr_db,pci\n0,30,1\n1000,-10,1\n2000,40,1\n3000,-23,1\n")
            .expect("the band itself");
        assert_eq!(ok.len(), 4);
    }

    /// A hold time is time the direction was being measured. A stretch with no
    /// reads in it was not measured, so it is not held time: two agreeing
    /// readings fourteen seconds apart are two points, not a held state.
    #[test]
    fn a_stretch_with_no_reads_is_not_held_time() {
        let mut gapped = burst(0, 3, 1.0, Some(1));
        gapped.extend(burst(14_000, 3, 9.0, Some(1)));
        gapped.push(AlignSample {
            at_ms: 30_000,
            sinr_db: 9.0,
            pci: Some(1),
            earfcn_dl: None,
            band: None,
        });
        let view = align_engine(&gapped, 30_000);
        assert_eq!(view.window_reads, 2, "{view:?}");
        assert_eq!(
            view.direction,
            Direction::Rising,
            "both windows hold several reads: {view:?}"
        );
        assert_eq!(
            view.held_ms, 0,
            "nothing was read between 16 s and 30 s: {view:?}"
        );
    }

    fn read(at_ms: u64, sinr_db: f64) -> AlignSample {
        AlignSample {
            at_ms,
            sinr_db,
            pci: Some(1),
            earfcn_dl: None,
            band: None,
        }
    }

    /// Each window needs `ALIGN_MIN_READS` reads at least `ALIGN_MIN_COVER_MS`
    /// apart before it may set a direction, in the current window and in the
    /// one it is compared against, and a value that is not finite is not a
    /// read at all.
    #[test]
    fn a_window_needs_both_reads_and_cover() {
        let before = || burst(0, 3, 5.0, Some(1));
        let judge = |now: Vec<AlignSample>| {
            let mut all = before();
            all.extend(now);
            align_engine(&all, 20_000)
        };

        let one = judge(vec![read(20_000, 5.0)]);
        assert_eq!(one.direction, Direction::NotComparable, "{one:?}");

        let short = judge(vec![read(19_001, 5.0), read(20_000, 5.0)]);
        assert_eq!(
            short.direction,
            Direction::NotComparable,
            "999 ms: {short:?}"
        );

        let enough = judge(vec![read(19_000, 5.0), read(20_000, 5.0)]);
        assert_eq!(enough.direction, Direction::Steady, "1000 ms: {enough:?}");
        assert!(enough.peak.is_some(), "{enough:?}");

        // The window it is compared against is held to the same rule, however
        // long ago the comparison is made.
        let thin_before = |gap: u64| {
            let mut all = vec![read(0, 5.0), read(gap, 5.0)];
            all.extend(burst(18_000, 3, 5.0, Some(1)));
            align_engine(&all, 20_000).direction
        };
        assert_eq!(thin_before(999), Direction::NotComparable);
        assert_eq!(thin_before(1000), Direction::Steady);

        let poisoned = judge(vec![read(19_000, f64::NAN), read(20_000, 5.0)]);
        assert_eq!(poisoned.window_reads, 1, "NaN is not a read: {poisoned:?}");
        assert_eq!(poisoned.average, Some(5.0), "{poisoned:?}");
        assert_eq!(poisoned.direction, Direction::NotComparable, "{poisoned:?}");
        let infinite = judge(vec![read(19_000, f64::INFINITY), read(20_000, 5.0)]);
        assert_eq!(infinite.average, Some(5.0), "{infinite:?}");
    }

    /// A rising run with one stretch of `gap` ms between two reads, read two
    /// seconds after the reads resume. The low reads at 0..14 s give every
    /// later window a lower window to be compared against.
    fn rising_with_gap(gap: u64) -> AlignView {
        let mut all = burst(0, 15, 1.0, Some(1));
        all.extend(burst(15_000, 6, 20.0, Some(1)));
        let resume = 20_000 + gap;
        all.extend(burst(resume, 3, 20.0, Some(1)));
        align_engine(&all, resume + 2_000)
    }

    /// `HELD_GAP_MAX_MS` is the longest stretch that still joins two reads: a
    /// stretch exactly that long keeps the run, one millisecond more breaks
    /// it, for the hold time and for the windows a peak may come from.
    #[test]
    fn the_held_gap_limit_breaks_only_above_its_value() {
        assert_eq!(HELD_GAP_MAX_MS, 5_000);
        for gap in [4_999, 5_000] {
            let view = rising_with_gap(gap);
            assert_eq!(view.direction, Direction::Rising, "{gap}: {view:?}");
            assert_eq!(
                view.held_ms,
                5_000 + gap,
                "{gap} ms joins the run, which reads rising from 17 s: {view:?}"
            );
            assert_eq!(
                view.peak.map(|p| p.at_ms),
                Some(22_000 + gap),
                "{gap} ms leaves every window eligible: {view:?}"
            );
        }
        let view = rising_with_gap(5_001);
        assert_eq!(view.direction, Direction::Rising, "{view:?}");
        assert_eq!(
            view.held_ms, 2_000,
            "5001 ms breaks the run at the resumed reads: {view:?}"
        );
        assert_eq!(
            view.peak.map(|p| p.at_ms),
            Some(20_000),
            "a window holding the 5001 ms stretch is no peak: {view:?}"
        );
    }

    /// The refresh can be set from 500 ms to 10 s. A flat link read at any
    /// interval up to `HELD_GAP_MAX_MS` builds a hold time and a peak; slower
    /// than that every stretch breaks, so the tab can still show a direction
    /// but no hold time and no peak. At 10 s a 15 s window holds one read or
    /// two depending on where it falls, so a direction needs a window that
    /// happens to hold two in both halves.
    #[test]
    fn held_time_follows_each_refresh_setting() {
        for every in [500u64, 1_000, 2_000, 5_000, 6_000, 10_000] {
            let reads: Vec<AlignSample> = (0..=120_000 / every)
                .map(|k| read(k * every, 2.0))
                .collect();
            let now = reads.last().expect("reads").at_ms;
            let view = align_engine(&reads, now);
            let direction = if every == 10_000 {
                // (90 s, 105 s] holds the read at 100 s alone.
                Direction::NotComparable
            } else {
                Direction::Steady
            };
            assert_eq!(view.direction, direction, "{every} ms: {view:?}");
            if every <= HELD_GAP_MAX_MS {
                assert!(view.held_ms >= 90_000, "{every} ms: {view:?}");
                assert!(view.peak.is_some(), "{every} ms: {view:?}");
            } else {
                assert_eq!(view.held_ms, 0, "{every} ms: {view:?}");
                assert_eq!(view.peak, None, "{every} ms: {view:?}");
            }
        }
    }
}
