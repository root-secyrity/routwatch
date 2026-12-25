//! Local usage ledger and budget baselines.
//!
//! The router exposes a month counter on some firmwares and nothing at all on
//! others. This module keeps the parts that must survive a restart (a per-day
//! byte ledger and the value the budget bar counts from) in one small JSON file
//! under `$XDG_DATA_HOME/routwatch/`. It never touches the network.

use crate::model::{Quota, Traffic};
use serde::{Deserialize, Serialize};
use std::io;
use std::path::{Path, PathBuf};

pub const VERSION: u32 = 1;
/// A sample gap longer than this is recorded as a gap, not spread over the
/// missing minutes: a closed laptop did not download anything.
pub const GAP_SECS: u64 = 300;
const KEEP_DAYS: usize = 200;
pub(crate) const KEEP_GAPS: usize = 20;

/// A local calendar day and its weekday. `num` counts days from 1970-01-01,
/// `wday` is 0 for Sunday, matching `tm_wday`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalDay {
    pub num: i64,
    pub wday: u32,
}

/// Howard Hinnant's days_from_civil: exact for the proleptic Gregorian
/// calendar, no libc, no timezone guess.
pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = y - i64::from(m <= 2);
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (i64::from(m) + 9) % 12;
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The inverse, for labels such as `2026-11-01`.
pub fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// The local calendar day for a unix timestamp, and its weekday.
pub fn local_day(now: u64) -> LocalDay {
    #[cfg(unix)]
    unsafe {
        let t = now as libc::time_t;
        let mut tm: libc::tm = std::mem::zeroed();
        if !libc::localtime_r(&t, &mut tm).is_null() {
            return LocalDay {
                num: days_from_civil(
                    i64::from(tm.tm_year) + 1900,
                    tm.tm_mon as u32 + 1,
                    tm.tm_mday as u32,
                ),
                wday: tm.tm_wday as u32,
            };
        }
    }
    let days = (now / 86_400) as i64;
    LocalDay {
        num: days,
        wday: (days + 4).rem_euclid(7) as u32,
    }
}

pub fn date_label(ts: u64) -> String {
    // Zero means "no reset yet", not 1970: preview and the first frame pass 0.
    if ts == 0 {
        return "first sample".into();
    }
    let (y, m, d) = civil_from_days(local_day(ts).num);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Day the billing cycle started, clamped to 1..=28 so every month has the day.
pub fn cycle_start_day(day: LocalDay, start_day: u8) -> i64 {
    let (y, m, d) = civil_from_days(day.num);
    let sd = u32::from(start_day.clamp(1, 28));
    if d >= sd {
        days_from_civil(y, m, sd)
    } else if m == 1 {
        days_from_civil(y - 1, 12, sd)
    } else {
        days_from_civil(y, m - 1, sd)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct DayBucket {
    pub day: i64,
    pub dl: u64,
    pub ul: u64,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Gap {
    pub from: u64,
    pub to: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Usage {
    pub version: u32,
    /// The router this ledger belongs to. A change restarts the baseline and
    /// keeps the daily history; see `switch_router`.
    pub router: String,
    /// Source total at the last budget reset, in bytes.
    pub base_bytes: u64,
    pub reset_at: u64,
    /// 0 = lifetime counters from traffic-statistics, 1 = router month counter.
    pub source: u8,
    /// Day number the current billing cycle started.
    pub cycle_start: i64,
    pub last_at: u64,
    pub last_dl: u64,
    pub last_ul: u64,
    /// The source total the last sample read, in bytes. It is what the next
    /// sample compares against after a restart: the baselines alone say where a
    /// cycle started, not how far the counters had already moved.
    pub last_total: u64,
    /// When `last_total` was read. It moves only with `last_total`: a sample
    /// that could not read the month counter moves `last_at` alone, and the
    /// budget report must not stamp the held figure with that newer time.
    /// 0 on a ledger written before the field existed.
    pub total_at: u64,
    /// The 80% and 95% thresholds of the current cycle were reported to the
    /// observation log. They live in the file so a restart does not report the
    /// same crossing twice, and they are cleared wherever the baseline restarts.
    pub thr_80: bool,
    pub thr_95: bool,
    /// The baseline was set by hand (`b` in the TUI, `budget reset`): the user
    /// asked for a budget that counts from that moment, so the router's whole
    /// cycle is printed beside it but does not replace it. Every automatic
    /// baseline clears it. False on a ledger written before the field existed.
    pub manual: bool,
    pub days: Vec<DayBucket>,
    pub gaps: Vec<Gap>,
}

impl Default for Usage {
    fn default() -> Self {
        Self {
            version: VERSION,
            router: String::new(),
            base_bytes: 0,
            reset_at: 0,
            source: 0,
            cycle_start: 0,
            last_at: 0,
            last_dl: 0,
            last_ul: 0,
            last_total: 0,
            total_at: 0,
            thr_80: false,
            thr_95: false,
            manual: false,
            days: Vec::new(),
            gaps: Vec::new(),
        }
    }
}

/// The total the budget is measured against: the router's own month counter
/// when it exists, the lifetime counters otherwise.
pub fn source_total(tr: &Traffic, quota: Option<&Quota>) -> u64 {
    match quota {
        Some(q) => q.month_dl_bytes.saturating_add(q.month_ul_bytes),
        None => tr.total_dl_bytes.saturating_add(tr.total_ul_bytes),
    }
}

/// When the budget figure was read: the month counter carries its own read
/// time, which a failed read leaves where it was, and the lifetime counters
/// are read with the sample. A pace divides the figure by the window that ends
/// here, so a held figure is never spread over seconds it did not count.
pub fn counted_at(quota: Option<&Quota>, now: u64) -> u64 {
    quota
        .map(|q| q.read_at)
        .filter(|at| *at != 0)
        .map_or(now, |at| at.min(now))
}

/// Bytes counted against the budget. A read without the counter the ledger
/// counts holds the last sound total (`Quota::month_missing`,
/// `Traffic::totals_missing`).
pub fn used(tr: &Traffic, quota: Option<&Quota>, u: &Usage) -> u64 {
    let unread = match quota {
        Some(q) => q.month_missing,
        None => tr.totals_missing,
    };
    let total = if unread {
        u.last_total
    } else {
        source_total(tr, quota)
    };
    total.saturating_sub(u.base_bytes)
}

/// True when the budget is judged on the router's whole cycle rather than on
/// the bytes since the baseline: the month counter is the ledger's source, and
/// the baseline was taken automatically after the cycle had begun (a first
/// start, a router or source change, a counter the router cleared). The
/// router counted the whole cycle, including the hours routwatch was not
/// running, so that is the cycle's figure. False when the counter is not the
/// source, when the baseline sits at zero (the two figures are one), and after
/// a manual reset, which asked for a budget counted from that moment.
fn counts_the_cycle(u: &Usage) -> bool {
    u.source == 1 && u.base_bytes > 0 && !u.manual
}

/// The router's month counter as the cycle's figure, when
/// [`counts_the_cycle`] holds.
pub fn cycle_beyond_baseline(u: &Usage, quota: Option<&Quota>) -> Option<u64> {
    let q = quota?;
    counts_the_cycle(u).then(|| q.month_dl_bytes.saturating_add(q.month_ul_bytes))
}

/// The figure a budget is judged on and the verdict on it. The Traffic and
/// Dashboard tabs, `routwatch budget` in text and `--json`, and the 80% and
/// 95% observation log all build it the same way, so no two surfaces can give
/// one cycle two verdicts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BudgetVerdict {
    /// The router's whole cycle when [`cycle_beyond_baseline`] gives one, the
    /// bytes since the baseline otherwise.
    pub counted: u64,
    /// The budget in bytes; 0 means none is set.
    pub budget: u64,
    /// `counted` is the router's whole cycle.
    pub whole_cycle: bool,
}

impl BudgetVerdict {
    pub fn new(since_baseline: u64, cycle: Option<u64>, budget: u64) -> Self {
        Self {
            counted: cycle.unwrap_or(since_baseline),
            budget,
            whole_cycle: cycle.is_some(),
        }
    }

    /// `counted` over the budget, uncapped; None when no budget is set.
    pub fn fraction(&self) -> Option<f64> {
        (self.budget > 0).then_some(self.counted as f64 / self.budget as f64)
    }

    /// Spent: the whole budget is used, at exactly 100% too. A zero budget is
    /// "no budget set", not "every byte over".
    pub fn over(&self) -> bool {
        self.budget > 0 && self.counted >= self.budget
    }

    /// Bytes beyond the budget; 0 when none are.
    pub fn over_by(&self) -> u64 {
        if self.budget == 0 {
            0
        } else {
            self.counted.saturating_sub(self.budget)
        }
    }

    pub fn remaining(&self) -> u64 {
        self.budget.saturating_sub(self.counted)
    }

    /// Days what remains lasts at `per_day`, rounded up; None with no pace.
    pub fn days_left(&self, per_day: Option<u64>) -> Option<u32> {
        per_day
            .filter(|r| *r > 0)
            .map(|r| u32::try_from(self.remaining().div_ceil(r)).unwrap_or(u32::MAX))
    }
}

/// A fraction as the percent a surface prints with `places` decimals, rounded
/// down: 99.96% must not read as 100% beside a verdict that is not over.
pub fn floor_percent(fraction: f64, places: i32) -> f64 {
    let scale = 10f64.powi(places);
    (fraction * 100.0 * scale).floor() / scale
}

/// The first day of the billing cycle after the one starting on `cycle_start`
/// (a day number from [`cycle_start_day`], whose day of month is already
/// clamped to 1..=28).
fn next_cycle_start(cycle_start: i64) -> i64 {
    let (y, m, d) = civil_from_days(cycle_start);
    if m == 12 {
        days_from_civil(y + 1, 1, d)
    } else {
        days_from_civil(y, m + 1, d)
    }
}

/// Manual reset. The caller passes the source total it just sampled so this
/// function never needs the snapshot.
pub fn reset(u: &mut Usage, now: u64, total: u64, has_quota: bool) {
    u.base_bytes = total;
    u.reset_at = now;
    u.source = u8::from(has_quota);
    u.last_total = total;
    u.total_at = now;
    u.thr_80 = false;
    u.thr_95 = false;
    u.manual = true;
}

/// Record a hole. The cap keeps the file small, and a hole that falls off it
/// folds into the one after it rather than being dropped: the projection
/// subtracts the holes it holds, so folding can only overstate the hole.
fn push_gap(u: &mut Usage, from: u64, to: u64) {
    if u.gaps.len() >= KEEP_GAPS {
        let oldest = u.gaps.remove(0);
        if let Some(next) = u.gaps.first_mut() {
            next.from = next.from.min(oldest.from);
        }
    }
    u.gaps.push(Gap { from, to });
}

/// A different router means different counters, not a different user: keep the
/// daily table, restart the baseline, and record the change as a gap so the
/// panel can say why the bar went back to zero.
pub fn switch_router(u: &mut Usage, now: u64, tr: &Traffic, quota: Option<&Quota>) {
    if u.last_at != 0 {
        push_gap(u, u.last_at, now);
    }
    u.router.clear();
    u.base_bytes = source_total(tr, quota);
    u.reset_at = now;
    u.source = u8::from(quota.is_some());
    u.cycle_start = 0;
    u.last_at = now;
    u.last_dl = tr.total_dl_bytes;
    u.last_ul = tr.total_ul_bytes;
    u.last_total = u.base_bytes;
    u.total_at = now;
    u.thr_80 = false;
    u.thr_95 = false;
    u.manual = false;
    if quota.is_some_and(|q| q.month_missing) {
        // The new router's month counter was not read: no baseline yet, and
        // `cycle_start` 0 makes the next sound read set it.
        u.base_bytes = 0;
        u.last_total = 0;
    }
    if tr.totals_missing {
        // The new router's lifetime counters were not read, so there is no
        // pair to measure the next read against: the next sound read sets it.
        // Without a month counter the baseline is unknown as well.
        u.last_at = 0;
        u.last_dl = 0;
        u.last_ul = 0;
        if quota.is_none() {
            u.base_bytes = 0;
            u.last_total = 0;
        }
    }
}

fn add(days: &mut Vec<DayBucket>, day: i64, dl: u64, ul: u64) {
    match days.iter_mut().find(|b| b.day == day) {
        Some(b) => {
            b.dl = b.dl.saturating_add(dl);
            b.ul = b.ul.saturating_add(ul);
        }
        None => days.push(DayBucket { day, dl, ul }),
    }
}

/// Record one sample. Returns true when anything changed and the file should be
/// rewritten. The clock is injected so tests never depend on the timezone.
pub fn observe(
    u: &mut Usage,
    now: u64,
    tr: &Traffic,
    quota: Option<&Quota>,
    start_day: u8,
) -> bool {
    observe_day(u, now, local_day(now), tr, quota, start_day)
}

pub fn observe_day(
    u: &mut Usage,
    now: u64,
    day: LocalDay,
    tr: &Traffic,
    quota: Option<&Quota>,
    start_day: u8,
) -> bool {
    let mut dirty = false;
    let cycle = cycle_start_day(day, start_day);
    let src = source_total(tr, quota);
    let kind = u8::from(quota.is_some());

    // A total of zero on a ledger that already holds a sound value is the
    // firmware answering without its counters: an absent `TotalDownload` tag
    // and a zero one parse to the same number, so zero cannot be read as a
    // counter the router cleared. Nothing was measured, so the baseline, the
    // day buckets and the last sound pair all stay where they are, and the
    // next sample that does carry counters is a delta on that pair. A real
    // clearing still arrives: the sample after it is below the baseline.
    if src == 0 && u.last_at != 0 && u.last_total != 0 {
        return false;
    }
    // A lifetime total the read did not carry leaves the baseline nothing to
    // stand on when the ledger counts against those totals: skip the read.
    if tr.totals_missing && quota.is_none() {
        return false;
    }

    // Any branch that moves the baseline re-arms the cycle's thresholds: the bar
    // went back to zero, so the crossings are ahead of it again.
    let mut restarted = false;
    if u.cycle_start == 0 {
        u.cycle_start = cycle;
        u.base_bytes = src;
        u.reset_at = now;
        u.source = kind;
        dirty = true;
        restarted = true;
    } else if cycle != u.cycle_start {
        // Automatic reset, first sample of the new billing cycle.
        u.cycle_start = cycle;
        u.base_bytes = src;
        u.reset_at = now;
        u.source = kind;
        dirty = true;
        restarted = true;
    }

    if kind != u.source {
        // The firmware gained or lost its month counter; the old baseline was
        // measured on a different number, so start again from the new one.
        u.source = kind;
        u.base_bytes = src;
        u.reset_at = now;
        dirty = true;
        restarted = true;
    } else if src < u.base_bytes {
        // The router cleared its own counter, or the lifetime counters wrapped.
        u.base_bytes = src;
        u.reset_at = now;
        dirty = true;
        restarted = true;
    }
    if restarted {
        u.thr_80 = false;
        u.thr_95 = false;
        u.manual = false;
    }

    dirty |= credit_day(u, now, day, tr);
    u.last_total = src;
    // The month counter carries the time it was read; a counter held over a
    // failed read keeps that time, so the ledger never dates it as new.
    u.total_at = counted_at(quota, now);
    dirty
}

/// Record one sample whose month counter could not be read on a ledger that
/// counts against it. The read failed; the firmware did not withdraw the
/// counter, so the baseline, the source, the cycle, the thresholds and
/// `last_total` stay as the last sound sample left them. The day bucket still
/// moves: it is credited from the lifetime counters, which this sample did
/// read, and keeping `last_at` current means a long outage of the month read
/// alone is not recorded as unwatched time.
pub fn observe_held(u: &mut Usage, now: u64, tr: &Traffic) -> bool {
    credit_day(u, now, local_day(now), tr)
}

/// Credit the day bucket with the lifetime counters' delta since the last
/// sample and move the last pair to this one.
fn credit_day(u: &mut Usage, now: u64, day: LocalDay, tr: &Traffic) -> bool {
    // An unread total is no counter: crediting against it would book a false
    // delta, and keeping it as the last pair would book one on the next read.
    // The pair and its time stay, so a long run of such reads ends as a gap.
    if tr.totals_missing {
        return false;
    }
    let mut dirty = false;
    if u.last_at != 0 {
        let dt = now.saturating_sub(u.last_at);
        // A counter that went backwards inside the window is not a delta: the
        // interval was not measured, so it is a hole, and the projection does
        // not count it as watched.
        let went_back = tr.total_dl_bytes < u.last_dl || tr.total_ul_bytes < u.last_ul;
        if dt <= GAP_SECS && !went_back {
            let ddl = tr.total_dl_bytes - u.last_dl;
            let dul = tr.total_ul_bytes - u.last_ul;
            if ddl > 0 || dul > 0 {
                add(&mut u.days, day.num, ddl, dul);
                dirty = true;
            }
        } else {
            push_gap(u, u.last_at, now);
            dirty = true;
        }
    }

    u.last_at = now;
    u.last_dl = tr.total_dl_bytes;
    u.last_ul = tr.total_ul_bytes;

    u.days.sort_by_key(|b| b.day);
    while u.days.len() > KEEP_DAYS {
        u.days.remove(0);
    }
    dirty
}

/// How much of the window a projection could divide by. The words are the
/// contract: a rate is only called measured when nine tenths of the window was
/// watched, weak from half, and not printed below that.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Coverage {
    Measured,
    Weak,
    Poor,
}

/// What the ledger can honestly say about the pace of the current cycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Projection {
    /// Seconds since the baseline was taken.
    pub window_secs: u64,
    /// The part of that window no recorded gap covers.
    pub watched_secs: u64,
    pub coverage: Coverage,
    /// Bytes per day across the whole window: `used` is a counter difference
    /// the router kept through every gap. None when the watched part is too
    /// short or too thin to pace the window at all.
    pub per_day: Option<u64>,
    /// Days the remaining budget lasts at that rate; None when nothing is
    /// burning.
    pub days_left: Option<u32>,
    /// True when the budget is spent. A zero budget is "no budget set", not
    /// "every byte over".
    pub over: bool,
}

/// The shortest watched window a daily rate is computed from. Ten minutes of a
/// cycle say nothing about the month, and the division turns noise into a
/// confident-looking number.
pub const MIN_RATE_SECS: u64 = 600;

/// The pace of the cycle as the ledger saw it. Pure: the caller passes the
/// clock, the bytes used, and the budget, so tests need no timezone and no file.
pub fn projection(u: &Usage, now: u64, used: u64, budget: u64) -> Projection {
    let window_secs = now.saturating_sub(u.reset_at);
    let mut gap_secs = 0u64;
    for g in &u.gaps {
        let from = g.from.max(u.reset_at);
        let to = g.to.min(now);
        if to > from {
            gap_secs = gap_secs.saturating_add(to - from);
        }
    }
    let watched_secs = window_secs.saturating_sub(gap_secs);
    // Integer ratios, so a rounding error cannot move a boundary. A zero window
    // is not a perfect one: nothing was watched, so nothing can be said.
    let coverage = if window_secs == 0 {
        Coverage::Poor
    } else if watched_secs.saturating_mul(10) >= window_secs.saturating_mul(9) {
        Coverage::Measured
    } else if watched_secs.saturating_mul(2) >= window_secs {
        Coverage::Weak
    } else {
        Coverage::Poor
    };
    let rate = (coverage != Coverage::Poor && watched_secs >= MIN_RATE_SECS)
        .then(|| used.saturating_mul(86_400) / window_secs);
    let days_left = rate.filter(|p| *p > 0).map(|p| {
        let left = budget.saturating_sub(used);
        let days = left.saturating_add(p - 1) / p;
        u32::try_from(days).unwrap_or(u32::MAX)
    });
    Projection {
        window_secs,
        watched_secs,
        coverage,
        per_day: rate,
        days_left,
        over: budget > 0 && used >= budget,
    }
}

/// How a coverage level is named in the CLI and in the panel. One spelling, so a
/// reader of one surface recognises the other.
/// "2.0h watched of 2.0h", or the plain truth when the cycle has no window yet:
/// "0m watched of 0m" reads like a measurement and is not one.
pub fn watched_of(watched_secs: u64, window_secs: u64) -> String {
    if window_secs == 0 {
        "no window yet".to_string()
    } else {
        format!("{} watched of {}", span(watched_secs), span(window_secs))
    }
}

pub fn coverage_word(c: Coverage) -> &'static str {
    match c {
        Coverage::Measured => "measured",
        Coverage::Weak => "thin",
        Coverage::Poor => "insufficient",
    }
}

/// Bytes in units of 1024³, the unit `budget_gb` is multiplied by, labelled
/// `GiB` and rounded down to two decimals in integers. A 100 GiB budget makes
/// the amount and its share the same number, so both round the same way: a
/// rounded amount would read `100.00 GiB` beside a share of `99.99%`.
pub fn gib(bytes: u64) -> String {
    let hundredths = u128::from(bytes) * 100 / (1024 * 1024 * 1024);
    format!("{}.{:02} GiB", hundredths / 100, hundredths % 100)
}

/// A budget share as the `budget` text prints it: rounded down to two
/// decimals and never capped, so 99.996% cannot read as spent beside a
/// verdict that is not over, and an overrun reads at its size.
pub fn budget_share(percent: f64) -> String {
    format!("{:.2}%", floor_percent(percent / 100.0, 2))
}

/// A span of seconds in the shortest unit that keeps a digit.
pub fn span(secs: u64) -> String {
    if secs >= 86_400 {
        format!("{:.1}d", secs as f64 / 86_400.0)
    } else if secs >= 3_600 {
        format!("{:.1}h", secs as f64 / 3_600.0)
    } else {
        format!("{}m", secs / 60)
    }
}

/// The budget command's numbers, as one struct so the text and the `--json`
/// shape cannot disagree about the same cycle.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct BurnReport {
    /// Bytes above the baseline, as of the last sample the ledger kept.
    pub used_bytes: u64,
    pub budget_gb: u64,
    pub budget_bytes: u64,
    pub percent: f64,
    pub window_secs: u64,
    pub watched_secs: u64,
    /// measured, thin or insufficient, the same words the panel prints.
    pub coverage: String,
    /// None when the watched window was too short or too broken to divide.
    pub per_day_bytes: Option<u64>,
    pub days_left: Option<u32>,
    pub over: bool,
    /// The local stamp of the sample the numbers came from; empty before the
    /// first sample.
    pub as_of: String,
    /// True when no config file was readable and the built-in budget was used.
    pub budget_default: bool,
    /// The router month counter for the whole cycle, present only when the
    /// baseline was taken mid-cycle and the two figures differ
    /// (`cycle_beyond_baseline`). Absent keys keep the common shape unchanged.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cycle_bytes: Option<u64>,
    /// `cycle_bytes` against the budget, uncapped: above 100 is over.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cycle_percent: Option<f64>,
    /// The last sample belongs to a billing cycle that has ended since: every
    /// figure above is that cycle's, and the new one has no sample yet.
    /// Present only when true.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub cycle_ended: bool,
}

/// [`budget_report_at`] as of the ledger's own last sample.
pub fn budget_report(u: &Usage, budget_gb: u64, budget_default: bool) -> BurnReport {
    budget_report_at(u, budget_gb, budget_default, u.last_at)
}

/// What this machine's ledger alone can say about the month: no router is read,
/// so the bytes are the last sample's and the window is the one it watched.
/// `now` only decides whether that sample's cycle has ended since.
pub fn budget_report_at(u: &Usage, budget_gb: u64, budget_default: bool, now: u64) -> BurnReport {
    let budget_bytes = budget_gb.saturating_mul(1024 * 1024 * 1024);
    let used_bytes = u.last_total.saturating_sub(u.base_bytes);
    // `last_total` was read at `total_at`; samples that could not read the
    // month counter moved `last_at` alone.
    let counted = if u.total_at != 0 {
        u.total_at
    } else {
        u.last_at
    };
    let p = projection(u, counted, used_bytes, budget_bytes);
    let cycle_ended = u.cycle_start != 0
        && u.last_at != 0
        && local_day(now.max(u.last_at)).num >= next_cycle_start(u.cycle_start);
    // The ledger keeps the month counter's last reading as `last_total`; a
    // finished cycle's total is not this cycle's figure.
    let cycle_bytes =
        (counts_the_cycle(u) && u.total_at != 0 && !cycle_ended).then_some(u.last_total);
    let verdict = BudgetVerdict::new(used_bytes, cycle_bytes, budget_bytes);
    BurnReport {
        used_bytes,
        budget_gb,
        budget_bytes,
        percent: if budget_bytes == 0 {
            0.0
        } else {
            used_bytes as f64 * 100.0 / budget_bytes as f64
        },
        window_secs: p.window_secs,
        watched_secs: p.watched_secs,
        coverage: coverage_word(p.coverage).to_string(),
        per_day_bytes: p.per_day,
        // The pace is measured since the baseline (bytes and seconds of the
        // same window); what it is divided into is what the verdict left.
        days_left: verdict.days_left(p.per_day),
        over: verdict.over(),
        // The figure is `last_total`'s, so the stamp is the time it was read.
        as_of: match (u.total_at, u.last_at) {
            (0, 0) => String::new(),
            (0, at) | (at, _) => crate::signal_history::local_stamp(at),
        },
        budget_default,
        cycle_bytes,
        cycle_percent: cycle_bytes
            .filter(|_| budget_bytes > 0)
            .map(|c| c as f64 * 100.0 / budget_bytes as f64),
        cycle_ended,
    }
}

/// The `budget` command's text: facts, no verdict, and no number where the
/// window cannot carry one.
pub fn burn_text(r: &BurnReport) -> String {
    let mut out = format!(
        "Budget · {} GiB{}\n",
        r.budget_gb,
        if r.budget_default {
            " (default: no config file)"
        } else {
            ""
        }
    );
    if r.as_of.is_empty() {
        out.push_str("the ledger has no sample yet\n");
        return out;
    }
    out.push_str(&format!("as of {}\n", r.as_of));
    if r.cycle_ended {
        out.push_str("that sample's billing cycle has ended; the next run starts the new one\n");
    }
    // Over by, on the line that carries the verdict: the cycle line when there
    // is one, this one otherwise.
    let used_over =
        if r.cycle_bytes.is_none() && r.budget_bytes > 0 && r.used_bytes > r.budget_bytes {
            format!(" · over by {}", gib(r.used_bytes - r.budget_bytes))
        } else {
            String::new()
        };
    out.push_str(&format!(
        "used {} of {} GiB ({}){used_over}\n",
        gib(r.used_bytes),
        r.budget_gb,
        budget_share(r.percent)
    ));
    if let Some(c) = r.cycle_bytes {
        let pct = r
            .cycle_percent
            .map(|p| format!(" ({})", budget_share(p)))
            .unwrap_or_default();
        let over = if r.budget_bytes > 0 && c > r.budget_bytes {
            format!(" · over by {}", gib(c - r.budget_bytes))
        } else {
            String::new()
        };
        out.push_str(&format!(
            "router month {}{pct}{over} · the whole cycle; the line above counts from a baseline taken mid-cycle\n",
            gib(c)
        ));
    }
    match r.per_day_bytes {
        Some(p) => {
            let left = match r.days_left {
                Some(d) => format!(" · {d} days left"),
                None => String::new(),
            };
            // Beside a cycle figure the pace's window has to be named: it is
            // the baseline's, not the cycle's.
            let window = if r.cycle_bytes.is_some() {
                " since the baseline"
            } else {
                ""
            };
            out.push_str(&format!("rate {} /day{window}{left}\n", gib(p)));
        }
        None => out.push_str("rate - · too little of the window was watched\n"),
    }
    out.push_str(&format!(
        "coverage {} · {}\n",
        r.coverage,
        watched_of(r.watched_secs, r.window_secs)
    ));
    out
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Totals {
    pub today: (u64, u64),
    pub week: (u64, u64),
    pub month: (u64, u64),
    /// First day the ledger covers, so the panel can say how much of the month
    /// it actually watched.
    pub first_day: Option<i64>,
}

/// Sums for the three rows. Week starts Sunday, month starts at the billing
/// cycle, both by local day number.
pub fn totals(u: &Usage, today: LocalDay) -> Totals {
    let week_start = today.num - i64::from(today.wday);
    let month_start = if u.cycle_start == 0 {
        today.num
    } else {
        u.cycle_start
    };
    let mut out = Totals::default();
    for b in &u.days {
        // A day after "today" means the clock moved back (a fixture replayed, a
        // timezone flip). Counting it would put tomorrow's bytes in this week.
        if b.day > today.num {
            continue;
        }
        if b.day == today.num {
            out.today.0 = out.today.0.saturating_add(b.dl);
            out.today.1 = out.today.1.saturating_add(b.ul);
        }
        if b.day >= week_start {
            out.week.0 = out.week.0.saturating_add(b.dl);
            out.week.1 = out.week.1.saturating_add(b.ul);
        }
        if b.day >= month_start {
            out.month.0 = out.month.0.saturating_add(b.dl);
            out.month.1 = out.month.1.saturating_add(b.ul);
        }
        out.first_day = Some(out.first_day.map_or(b.day, |f| f.min(b.day)));
    }
    out
}

/// `$XDG_DATA_HOME/routwatch/usage.json`, the same base `record::default_dir`
/// uses.
pub fn path() -> PathBuf {
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("routwatch/usage.json")
}

fn lock_path(path: &Path) -> PathBuf {
    path.with_extension("lock")
}

/// One writer per machine. The first TUI takes an exclusive lock on
/// `usage.lock`; a second one gets `None` and runs read-only instead of
/// overwriting the first one's day. The kernel drops the lock when the process
/// exits, so a crash never leaves a stale claim.
pub fn claim(path: &Path) -> io::Result<Option<std::fs::File>> {
    // The crate is already unix-only (`src/output.rs:10` imports `os::unix`
    // unconditionally), so a `cfg(unix)` guard here would be noise.
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let lock = lock_path(path);
    if let Some(dir) = lock.parent() {
        std::fs::create_dir_all(dir)?;
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }
    let file = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        // The lock file has no content worth keeping or cutting: the claim is
        // the flock on its inode, not the bytes.
        .truncate(false)
        .mode(0o600)
        .open(&lock)?;
    crate::signal_history::tighten_mode(&file)?;
    let fd = std::os::unix::io::AsRawFd::as_raw_fd(&file);
    // SAFETY: `fd` is owned by `file` for the length of this call.
    let rc = unsafe { libc::flock(fd, libc::LOCK_EX | libc::LOCK_NB) };
    Ok((rc == 0).then_some(file))
}

/// A missing or unreadable file is an empty ledger, never an error: the TUI must
/// start on a fresh machine. A file from another version is not read either;
/// `save` refuses to overwrite it, so the user sees "usage not saved" instead of
/// silently losing a ledger this build does not understand.
pub fn load(path: &Path) -> Usage {
    let raw = match std::fs::read(path) {
        Ok(r) => r,
        Err(_) => return Usage::default(),
    };
    match serde_json::from_slice::<Usage>(&raw) {
        Ok(u) if u.version == VERSION => u,
        _ => Usage::default(),
    }
}

/// A ledger named on the command line for review. Unlike `load`, a missing,
/// malformed or other-version file is an error: the reader asked for this file,
/// and an empty ledger in its place would read as a month with no traffic.
pub fn load_fixture(path: &Path) -> Result<Usage, String> {
    let raw = std::fs::read(path).map_err(|e| e.to_string())?;
    let u: Usage = serde_json::from_slice(&raw).map_err(|e| e.to_string())?;
    if u.version != VERSION {
        return Err(format!(
            "usage file is version {}, this build reads {VERSION}",
            u.version
        ));
    }
    Ok(u)
}

/// Write via a sibling temp file and a rename, with 0600 on the file and 0700
/// on the directory. A half-written ledger is worse than a stale one.
pub fn save(path: &Path, u: &Usage) -> io::Result<()> {
    // Never destroy a ledger written by another build: the shape may differ.
    let found = std::fs::read(path)
        .ok()
        .and_then(|raw| serde_json::from_slice::<serde_json::Value>(&raw).ok())
        .and_then(|v| v.get("version").and_then(|n| n.as_u64()));
    if let Some(found) = found {
        if found != u64::from(VERSION) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "usage file is version {found}, this build writes {VERSION}; left untouched"
                ),
            ));
        }
    }
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::create_dir_all(dir)?;
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }
    let tmp = path.with_extension("json.tmp");
    let body = serde_json::to_vec_pretty(u).map_err(io::Error::other)?;
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)?;
        f.write_all(&body)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_round_trips() {
        for z in [0_i64, 19_000, 20_700, 29_000] {
            let (y, m, d) = civil_from_days(z);
            assert_eq!(days_from_civil(y, m, d), z);
        }
        assert_eq!(days_from_civil(1970, 1, 1), 0);
    }

    #[test]
    fn a_cycle_that_starts_today_starts_today() {
        let day = LocalDay {
            num: days_from_civil(2026, 11, 12),
            wday: 4,
        };
        assert_eq!(cycle_start_day(day, 12), days_from_civil(2026, 11, 12));
    }

    #[test]
    fn a_cycle_that_starts_later_falls_back_to_last_month() {
        let day = LocalDay {
            num: days_from_civil(2026, 11, 3),
            wday: 2,
        };
        assert_eq!(cycle_start_day(day, 15), days_from_civil(2026, 10, 15));
    }

    #[test]
    fn january_falls_back_to_december() {
        let day = LocalDay {
            num: days_from_civil(2027, 1, 4),
            wday: 1,
        };
        assert_eq!(cycle_start_day(day, 20), days_from_civil(2026, 12, 20));
    }

    #[test]
    fn a_start_day_above_28_is_clamped() {
        let day = LocalDay {
            num: days_from_civil(2026, 11, 30),
            wday: 1,
        };
        assert_eq!(cycle_start_day(day, 31), days_from_civil(2026, 11, 28));
    }

    #[test]
    fn epoch_was_a_thursday() {
        let d = local_day(0);
        assert_eq!(d.num, 0);
        assert_eq!(d.wday, 4);
    }

    #[test]
    fn a_zero_timestamp_is_not_1970() {
        assert_eq!(date_label(0), "first sample");
        let real = date_label(1_700_000_000);
        assert_eq!(
            real.len(),
            10,
            "a real timestamp keeps the date shape: {real}"
        );
        assert_eq!(real.as_bytes()[4], b'-');
    }

    fn tr(dl: u64, ul: u64) -> Traffic {
        Traffic {
            total_dl_bytes: dl,
            total_ul_bytes: ul,
            ..Default::default()
        }
    }

    fn day(num: i64, wday: u32) -> LocalDay {
        LocalDay { num, wday }
    }

    #[test]
    fn the_first_sample_sets_the_baseline_and_counts_nothing() {
        let mut u = Usage::default();
        assert!(observe_day(
            &mut u,
            1_000,
            day(20_700, 4),
            &tr(1_000, 500),
            None,
            1
        ));
        assert_eq!(u.base_bytes, 1_500);
        assert_eq!(used(&tr(1_000, 500), None, &u), 0);
        assert_eq!(u.last_dl, 1_000);
    }

    #[test]
    fn a_delta_lands_in_todays_bucket() {
        let mut u = Usage::default();
        observe_day(&mut u, 1_000, day(20_700, 4), &tr(1_000, 500), None, 1);
        observe_day(&mut u, 1_200, day(20_700, 4), &tr(1_500, 700), None, 1);
        assert_eq!(u.days.len(), 1);
        assert_eq!(u.days[0].dl, 500);
        assert_eq!(u.days[0].ul, 200);
        assert_eq!(used(&tr(1_500, 700), None, &u), 700);
    }

    #[test]
    fn a_gap_contributes_nothing_and_is_remembered() {
        let mut u = Usage::default();
        observe_day(&mut u, 1_000, day(20_700, 4), &tr(1_000, 0), None, 1);
        observe_day(
            &mut u,
            1_000 + GAP_SECS + 1,
            day(20_700, 4),
            &tr(9_000, 0),
            None,
            1,
        );
        assert!(u.days.is_empty());
        assert_eq!(u.gaps.len(), 1);
    }

    fn missing_totals(dl: u64, ul: u64) -> Traffic {
        Traffic {
            totals_missing: true,
            ..tr(dl, ul)
        }
    }

    /// One lifetime total unread, no month counter: the placeholder zero must
    /// not read as a cleared counter, and the next sound read credits only
    /// the real delta since the last sound pair.
    #[test]
    fn missing_totals_move_no_baseline_and_book_no_delta() {
        let mut u = Usage::default();
        let d = day(20_700, 4);
        observe_day(&mut u, 1_000, d, &tr(10_000, 2_000), None, 1);
        let base = u.base_bytes;
        assert!(!observe_day(
            &mut u,
            1_060,
            d,
            &missing_totals(10_500, 0),
            None,
            1
        ));
        assert_eq!(u.base_bytes, base, "no false reset");
        assert_eq!(
            (u.last_dl, u.last_ul),
            (10_000, 2_000),
            "the sound pair stays"
        );
        assert_eq!(used(&missing_totals(10_500, 0), None, &u), 0, "used holds");
        assert!(observe_day(&mut u, 1_120, d, &tr(11_000, 2_100), None, 1));
        assert_eq!(u.base_bytes, base);
        assert_eq!((u.days[0].dl, u.days[0].ul), (1_000, 100));
        assert!(u.gaps.is_empty());
    }

    /// With a month counter the baseline follows that counter, so it still
    /// moves; only the day buckets wait for sound lifetime totals.
    #[test]
    fn missing_totals_with_a_quota_book_no_false_delta() {
        let mut u = Usage::default();
        let d = day(20_700, 4);
        observe_day(&mut u, 1_000, d, &tr(10_000, 0), Some(&month(GIB, 0)), 1);
        observe_day(
            &mut u,
            1_060,
            d,
            &missing_totals(0, 0),
            Some(&month(GIB + 5, 0)),
            1,
        );
        assert!(u.days.is_empty(), "nothing credited from a placeholder");
        assert_eq!(u.last_dl, 10_000);
        observe_day(
            &mut u,
            1_120,
            d,
            &tr(10_400, 0),
            Some(&month(GIB + 9, 0)),
            1,
        );
        assert_eq!(u.days[0].dl, 400);
    }

    /// A first read without totals sets no baseline; the first sound read does.
    #[test]
    fn missing_totals_on_the_first_read_set_no_baseline() {
        let mut u = Usage::default();
        let d = day(20_700, 4);
        assert!(!observe_day(
            &mut u,
            1_000,
            d,
            &missing_totals(0, 0),
            None,
            1
        ));
        assert_eq!((u.cycle_start, u.last_at), (0, 0));
        observe_day(&mut u, 1_060, d, &tr(5_000, 0), None, 1);
        assert_eq!(u.base_bytes, 5_000);
        assert!(u.days.is_empty());
    }

    /// A router change read without totals keeps no placeholder pair, so the
    /// first sound read of the new router is not booked as traffic.
    #[test]
    fn missing_totals_at_a_router_switch_leave_no_baseline() {
        let mut u = Usage::default();
        let d = day(20_700, 4);
        observe_day(&mut u, 1_000, d, &tr(50_000, 0), None, 1);
        switch_router(&mut u, 1_060, &missing_totals(0, 0), None);
        assert_eq!((u.last_at, u.base_bytes), (0, 0));
        observe_day(&mut u, 1_120, d, &tr(7_000, 0), None, 1);
        assert_eq!(u.base_bytes, 7_000);
        assert!(u.days.is_empty());
    }

    #[test]
    fn a_counter_that_goes_backwards_adds_nothing() {
        let mut u = Usage::default();
        observe_day(&mut u, 1_000, day(20_700, 4), &tr(1_000, 0), None, 1);
        observe_day(&mut u, 1_200, day(20_700, 4), &tr(10, 0), None, 1);
        assert!(u.days.is_empty());
        assert_eq!(u.last_dl, 10);
        assert_eq!(
            u.gaps,
            vec![Gap {
                from: 1_000,
                to: 1_200
            }]
        );
    }

    /// A registered counter that restarts inside the window (the month counters
    /// keep the cycle alive, so this is not a baseline restart) leaves a hole.
    #[test]
    fn a_backwards_counter_inside_the_window_is_a_gap() {
        let mut u = Usage::default();
        let quota = Quota {
            month_dl_bytes: 9_000,
            month_ul_bytes: 1_000,
            start_day: 1,
            ..Default::default()
        };
        observe_day(
            &mut u,
            1_000,
            day(20_700, 4),
            &tr(5_000, 1_000),
            Some(&quota),
            1,
        );
        observe_day(&mut u, 1_200, day(20_700, 4), &tr(10, 0), Some(&quota), 1);

        assert_eq!(u.reset_at, 1_000, "the baseline must not restart");
        assert!(u.days.is_empty());
        assert_eq!(
            u.gaps,
            vec![Gap {
                from: 1_000,
                to: 1_200
            }]
        );
        let p = projection(&u, 1_300, 0, 10_000);
        assert_eq!(p.window_secs, 300);
        assert_eq!(p.watched_secs, 100, "the 200 s hole is not watched: {p:?}");
    }

    #[test]
    fn dropped_gaps_stay_unwatched() {
        let mut u = Usage::default();
        observe_day(&mut u, 1_000, day(20_700, 4), &tr(0, 0), None, 1);
        let mut now = 1_000u64;
        for _ in 0..(KEEP_GAPS + 5) {
            // Every sample arrives two windows late, so every interval is a hole.
            now += GAP_SECS * 2;
            observe_day(&mut u, now, day(20_700, 4), &tr(0, 0), None, 1);
        }
        assert_eq!(u.gaps.len(), KEEP_GAPS, "the cap still holds");
        let p = projection(&u, now, 0, 10_000);
        assert_eq!(
            p.watched_secs, 0,
            "every second of the window was a hole: {p:?}"
        );
        assert_eq!(p.coverage, Coverage::Poor, "{p:?}");
    }

    #[test]
    fn the_cycle_boundary_resets_the_budget_once() {
        let mut u = Usage::default();
        let start = days_from_civil(2026, 11, 1);
        observe_day(&mut u, 1_000, day(start, 0), &tr(1_000, 0), None, 1);
        observe_day(&mut u, 2_000, day(start + 1, 1), &tr(2_000, 0), None, 1);
        assert_eq!(used(&tr(2_000, 0), None, &u), 1_000);
        observe_day(&mut u, 2_200, day(start + 30, 1), &tr(9_000, 0), None, 1);
        assert_eq!(used(&tr(9_000, 0), None, &u), 0);
        assert_eq!(u.reset_at, 2_200);
    }

    #[test]
    fn a_sample_older_than_the_ledger_counts_no_future_days() {
        let mut u = Usage::default();
        let today = days_from_civil(2026, 2, 2);
        u.cycle_start = days_from_civil(2026, 2, 1);
        u.days = vec![
            DayBucket {
                day: today,
                dl: 10,
                ul: 1,
            },
            DayBucket {
                day: days_from_civil(2026, 11, 12),
                dl: 9_999,
                ul: 0,
            },
        ];
        let t = totals(&u, day(today, 1));
        assert_eq!(t.today, (10, 1));
        assert_eq!(t.week, (10, 1));
        assert_eq!(t.month, (10, 1));
        assert_eq!(t.first_day, Some(today));
    }

    #[test]
    fn the_week_starts_on_sunday() {
        let mut u = Usage::default();
        let sunday = days_from_civil(2026, 11, 8);
        observe_day(&mut u, 1_000, day(sunday - 1, 6), &tr(0, 0), None, 1);
        observe_day(&mut u, 1_100, day(sunday, 0), &tr(100, 0), None, 1);
        observe_day(&mut u, 1_200, day(sunday + 1, 1), &tr(300, 0), None, 1);
        let t = totals(&u, day(sunday + 1, 1));
        assert_eq!(t.week, (300, 0));
        assert_eq!(t.today, (200, 0));
    }

    #[test]
    fn a_delta_across_midnight_lands_in_the_new_day() {
        let mut u = Usage::default();
        observe_day(&mut u, 86_100, day(20_700, 3), &tr(0, 0), None, 1);
        observe_day(&mut u, 86_400, day(20_701, 4), &tr(200, 0), None, 1);
        assert_eq!(totals(&u, day(20_701, 4)).today, (200, 0));
        assert_eq!(totals(&u, day(20_700, 3)).today, (0, 0));
    }

    #[test]
    fn a_router_switch_keeps_the_days_and_restarts_the_baseline() {
        let mut u = Usage::default();
        observe_day(&mut u, 1_000, day(20_700, 4), &tr(1_000, 0), None, 1);
        observe_day(&mut u, 1_200, day(20_700, 4), &tr(1_200, 0), None, 1);
        switch_router(&mut u, 1_300, &tr(50_000, 0), None);
        assert_eq!(u.days.len(), 1);
        assert_eq!(used(&tr(50_000, 0), None, &u), 0);
        assert_eq!(u.gaps.len(), 1);
        assert_eq!(u.router, "");
    }

    #[test]
    fn the_month_row_follows_the_cycle_not_the_calendar() {
        let mut u = Usage::default();
        let cycle = days_from_civil(2026, 10, 15);
        u.cycle_start = cycle;
        u.days = vec![
            DayBucket {
                day: days_from_civil(2026, 10, 14),
                dl: 999,
                ul: 0,
            },
            DayBucket {
                day: cycle,
                dl: 10,
                ul: 1,
            },
        ];
        let t = totals(&u, day(days_from_civil(2026, 11, 2), 1));
        assert_eq!(t.month, (10, 1));
    }

    #[test]
    fn a_router_month_counter_becomes_the_source() {
        let mut u = Usage::default();
        let q = Quota {
            month_dl_bytes: 4_000,
            month_ul_bytes: 1_000,
            start_day: 1,
            ..Default::default()
        };
        observe_day(
            &mut u,
            1_000,
            day(20_700, 4),
            &tr(50_000, 9_000),
            Some(&q),
            1,
        );
        assert_eq!(u.source, 1);
        assert_eq!(used(&tr(50_000, 9_000), Some(&q), &u), 0);
        let q2 = Quota {
            month_dl_bytes: 5_000,
            month_ul_bytes: 1_000,
            start_day: 1,
            ..Default::default()
        };
        observe_day(
            &mut u,
            1_200,
            day(20_700, 4),
            &tr(50_000, 9_000),
            Some(&q2),
            1,
        );
        assert_eq!(used(&tr(50_000, 9_000), Some(&q2), &u), 1_000);
    }

    #[test]
    fn losing_the_router_counter_starts_a_new_baseline() {
        let mut u = Usage::default();
        let q = Quota {
            month_dl_bytes: 4_000,
            month_ul_bytes: 0,
            start_day: 1,
            ..Default::default()
        };
        observe_day(&mut u, 1_000, day(20_700, 4), &tr(90_000, 0), Some(&q), 1);
        observe_day(&mut u, 1_200, day(20_700, 4), &tr(90_000, 0), None, 1);
        assert_eq!(u.source, 0);
        assert_eq!(used(&tr(90_000, 0), None, &u), 0);
    }

    #[test]
    fn a_manual_reset_zeros_the_bar() {
        let mut u = Usage::default();
        observe_day(&mut u, 1_000, day(20_700, 4), &tr(1_000, 0), None, 1);
        reset(&mut u, 5_000, 4_000, false);
        assert_eq!(used(&tr(4_000, 0), None, &u), 0);
        assert_eq!(u.reset_at, 5_000);
    }

    #[test]
    fn save_and_load_round_trip_at_0600() {
        let dir = std::env::temp_dir().join(format!("routwatch-usage-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("usage.json");
        let mut u = Usage::default();
        u.days.push(DayBucket {
            day: 20_700,
            dl: 10,
            ul: 2,
        });
        save(&path, &u).unwrap();
        assert_eq!(load(&path), u);
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_broken_file_loads_as_empty() {
        let dir = std::env::temp_dir().join(format!("routwatch-usage-bad-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("usage.json");
        std::fs::write(&path, b"not json").unwrap();
        assert_eq!(load(&path), Usage::default());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_usage_fixture_is_read_strictly() {
        let good = Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/fixtures/sample-usage.json"
        ));
        let u = load_fixture(good).expect("the shipped fixture loads");
        assert_eq!(u.version, VERSION);
        assert!(!u.days.is_empty(), "the fixture carries days");

        let dir = std::env::temp_dir().join(format!("routwatch-usage-fx-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let bad = dir.join("bad.json");
        std::fs::write(&bad, b"not json").unwrap();
        assert!(load_fixture(&bad).is_err(), "a parse error is reported");
        let foreign = dir.join("foreign.json");
        std::fs::write(&foreign, br#"{"version":999,"days":[]}"#).unwrap();
        let err = load_fixture(&foreign).unwrap_err();
        assert!(err.contains("version 999"), "{err}");
        assert!(load_fixture(&dir.join("missing.json")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_foreign_version_is_never_overwritten() {
        let dir = std::env::temp_dir().join(format!("routwatch-usage-v-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("usage.json");
        let foreign = br#"{"version":999,"days":[{"day":1,"dl":7,"ul":0}]}"#;
        std::fs::write(&path, foreign).unwrap();
        let err = save(&path, &Usage::default()).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
        assert_eq!(std::fs::read(&path).unwrap(), foreign);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_second_writer_is_refused_the_lock() {
        let dir = std::env::temp_dir().join(format!("routwatch-usage-lock-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("usage.json");
        let first = claim(&path).unwrap();
        assert!(first.is_some(), "the first claim must win");
        assert!(
            claim(&path).unwrap().is_none(),
            "the second claim must be refused"
        );
        drop(first);
        assert!(
            claim(&path).unwrap().is_some(),
            "the lock must die with the handle"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ---------------------------------------------------------- projection

    #[test]
    fn a_cycle_with_no_window_says_so() {
        // The first sample of a cycle sets the baseline, so the window is still
        // zero and there is nothing to divide by: the line says that instead of
        // printing "0m watched of 0m" as if it were measured.
        let u = Usage {
            reset_at: 1_790_000_000,
            last_at: 1_790_000_000,
            last_total: 1_790_000_000,
            ..Usage::default()
        };
        let text = burn_text(&budget_report(&u, 100, true));
        assert!(
            text.contains("coverage insufficient · no window yet"),
            "{text}"
        );
        assert!(!text.contains("0m watched"), "{text}");
        assert!(text.contains("rate - "), "{text}");

        // A ledger with no sample at all claims nothing about coverage.
        let none = burn_text(&budget_report(&Usage::default(), 100, true));
        assert!(none.contains("no sample yet"), "{none}");
        assert!(!none.contains("coverage"), "{none}");
    }

    #[test]
    fn a_projection_refuses_without_a_window() {
        let u = Usage {
            reset_at: 5_000,
            ..Default::default()
        };
        let p = projection(&u, 5_000, 1_000, 10_000);
        assert_eq!(p.window_secs, 0);
        assert_eq!(p.coverage, Coverage::Poor);
        assert_eq!(p.per_day, None);
        assert_eq!(p.days_left, None);
        assert!(!p.over);
    }

    #[test]
    fn a_projection_reads_burn_and_days_left() {
        // One hour since the baseline, half of it covered by one recorded gap.
        let u = Usage {
            reset_at: 1_000_000,
            gaps: vec![Gap {
                from: 1_000_600,
                to: 1_002_400,
            }],
            ..Default::default()
        };
        let used = 1_000_000_000u64;
        let p = projection(&u, 1_003_600, used, 100_000_000_000);
        assert_eq!(p.window_secs, 3_600);
        assert_eq!(p.watched_secs, 1_800);
        assert_eq!(p.coverage, Coverage::Weak, "half the window was watched");
        assert_eq!(p.per_day, Some(24_000_000_000), "1 GB over 3600 s");
        assert_eq!(p.days_left, Some(5), "99 GB left at 24 GB a day");
        assert!(!p.over);

        // The same rate with the budget spent is over, and no days are left.
        let spent = projection(&u, 1_003_600, 100_000_000_000, 100_000_000_000);
        assert!(spent.over);
        assert_eq!(spent.days_left, Some(0));
    }

    #[test]
    fn a_projection_below_half_the_window_prints_no_rate() {
        let u = Usage {
            reset_at: 0,
            gaps: vec![Gap {
                from: 1_000,
                to: 4_000,
            }],
            ..Default::default()
        };
        let p = projection(&u, 4_000, 10_000_000, 10_000_000_000);
        assert_eq!(p.watched_secs, 1_000);
        assert_eq!(p.coverage, Coverage::Poor);
        assert_eq!(p.per_day, None);
        assert_eq!(p.days_left, None);
    }

    #[test]
    fn a_projection_paces_the_whole_window_not_the_watched_part() {
        // `used` is a router counter difference over the whole cycle, and the
        // router keeps counting while this machine is asleep, so a gap hides
        // watching, not traffic: the pace is the window's pace.
        // One day at 1000 B/s with the second half unwatched.
        let u = Usage {
            reset_at: 0,
            gaps: vec![Gap {
                from: 43_200,
                to: 86_400,
            }],
            ..Default::default()
        };
        let p = projection(&u, 86_400, 86_400_000, 10_000_000_000);
        assert_eq!(p.window_secs, 86_400);
        assert_eq!(p.watched_secs, 43_200);
        assert_eq!(p.coverage, Coverage::Weak);
        assert_eq!(
            p.per_day,
            Some(86_400_000),
            "1000 B/s for a day is 86.4 MB a day, whoever was watching"
        );
        assert_eq!(p.days_left, Some(115), "9.91 GB left at 86.4 MB a day");

        // The neighbouring case: the same day fully watched reads the same pace.
        let whole = Usage {
            reset_at: 0,
            ..Default::default()
        };
        let q = projection(&whole, 86_400, 86_400_000, 10_000_000_000);
        assert_eq!(q.coverage, Coverage::Measured);
        assert_eq!(q.per_day, p.per_day);
    }

    #[test]
    fn a_round_trip_keeps_last_total() {
        let dir = std::env::temp_dir().join(format!("routwatch-total-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("usage.json");
        let u = Usage {
            last_total: 7_654_321,
            ..Default::default()
        };
        save(&path, &u).unwrap();
        assert_eq!(load(&path).last_total, 7_654_321);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_old_file_without_last_total_loads() {
        // A 0.9.3 ledger has no last_total: it must load as zero, keep version
        // 1, and not be refused on the next save.
        let dir = std::env::temp_dir().join(format!("routwatch-old-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("usage.json");
        let old = br#"{"version":1,"base_bytes":1000,"reset_at":900,"last_at":950,"last_dl":10,"last_ul":2}"#;
        std::fs::write(&path, old).unwrap();
        let u = load(&path);
        assert_eq!(u.version, VERSION);
        assert_eq!(u.base_bytes, 1_000);
        assert_eq!(u.last_total, 0);
        save(&path, &u).expect("an old file is ours to rewrite");
        assert_eq!(load(&path).last_total, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_zero_total_is_not_a_counter_reset() {
        let day = day(20_700, 4);
        let mut u = Usage::default();
        observe_day(&mut u, 1_000, day, &tr(50_000_000_000_000, 1_000), None, 1);
        let base = u.base_bytes;
        assert_eq!(base, 50_000_000_001_000);

        // The firmware answered without its counters, which parses as zero.
        // A ledger in use cannot read that as a counter the router cleared:
        // nothing is measured, so nothing moves.
        let dirty = observe_day(&mut u, 1_100, day, &tr(0, 0), None, 1);
        assert!(!dirty, "an unreported sample changes nothing");
        assert_eq!(u.base_bytes, base, "the baseline must not fall to zero");
        assert_eq!(u.last_dl, 50_000_000_000_000, "the last sound value stays");
        assert_eq!(u.last_ul, 1_000);
        assert_eq!(u.last_at, 1_000, "the moment of the last sound sample");
        assert!(
            u.days.is_empty(),
            "no day gained a full counter: {:?}",
            u.days
        );

        // The next sample that does carry counters is a delta on the last
        // sound value, not on zero.
        observe_day(&mut u, 1_200, day, &tr(50_000_000_002_000, 1_000), None, 1);
        assert_eq!(u.base_bytes, base, "still the same baseline");
        assert_eq!(u.days.len(), 1, "{:?}", u.days);
        assert_eq!(u.days[0].dl, 2_000, "{:?}", u.days);
        assert_eq!(
            used(&tr(50_000_000_002_000, 1_000), None, &u),
            2_000,
            "the ledger reads the real delta, not the whole counter"
        );
    }

    #[test]
    fn a_counter_reset_rearms_the_threshold() {
        let day = day(20_700, 4);
        let mut u = Usage::default();
        observe_day(&mut u, 1_000, day, &tr(1_000, 0), None, 1);
        u.thr_80 = true;
        u.thr_95 = true;
        // The router cleared its own counter: the baseline restarts from the
        // small number, so the crossings are ahead of the bar again.
        assert!(observe_day(&mut u, 1_100, day, &tr(10, 0), None, 1));
        assert_eq!(u.base_bytes, 10);
        assert!(!u.thr_80 && !u.thr_95, "a cleared counter re-arms both");

        // The same rule at the other two restart points a sample can reach.
        u.thr_80 = true;
        u.thr_95 = true;
        reset(&mut u, 1_200, 5_000, false);
        assert!(!u.thr_80 && !u.thr_95, "a manual reset re-arms both");
        u.thr_80 = true;
        u.thr_95 = true;
        switch_router(&mut u, 1_300, &tr(70_000, 0), None);
        assert!(!u.thr_80 && !u.thr_95, "a router switch re-arms both");
    }

    #[test]
    fn every_restart_refreshes_last_total() {
        let day = day(20_700, 4);
        let mut u = Usage::default();
        observe_day(&mut u, 1_000, day, &tr(1_000, 0), None, 1);
        assert_eq!(u.last_total, 1_000, "the first sample is a restart");
        observe_day(&mut u, 1_100, day, &tr(1_500, 0), None, 1);
        assert_eq!(u.last_total, 1_500, "a plain sample still tracks the total");
        reset(&mut u, 1_200, 4_000, false);
        assert_eq!(u.last_total, 4_000, "a manual reset moves the total");
        switch_router(&mut u, 1_300, &tr(50_000, 0), None);
        assert_eq!(u.last_total, 50_000, "a router switch moves the total");
        // The router cleared its own counter: the baseline restarts, and the
        // newest total is the small one.
        observe_day(&mut u, 1_400, day, &tr(10, 0), None, 1);
        assert_eq!(u.base_bytes, 10);
        assert_eq!(u.last_total, 10);
    }

    /// A sample that could not read the month counter keeps everything the
    /// counter decides and still credits the day from the lifetime counters.
    #[test]
    fn observe_held_keeps_the_baseline_and_credits_the_day() {
        let q = |dl: u64| Quota {
            month_dl_bytes: dl,
            month_ul_bytes: 0,
            start_day: 1,
            data_limit_bytes: None,
            last_clear: None,
            read_at: 0,
            month_missing: false,
        };
        let mut u = Usage::default();
        observe_day(
            &mut u,
            1_000,
            day(20_700, 4),
            &tr(5_000, 0),
            Some(&q(900)),
            1,
        );
        let (base, source, cycle, total) = (u.base_bytes, u.source, u.cycle_start, u.last_total);
        assert_eq!(source, 1);
        // Held samples every minute for ten minutes: longer than GAP_SECS in
        // all, never longer than it between two samples.
        let mut dl = 5_000;
        for i in 1..=10 {
            dl += 100;
            observe_held(&mut u, 1_000 + 60 * i, &tr(dl, 0));
        }
        assert_eq!(
            (u.base_bytes, u.source, u.cycle_start, u.last_total),
            (base, source, cycle, total)
        );
        assert_eq!(u.total_at, 1_000);
        assert_eq!(u.last_at, 1_600);
        assert!(u.gaps.is_empty(), "{:?}", u.gaps);
        let credited: u64 = u.days.iter().map(|b| b.dl).sum();
        assert_eq!(credited, 1_000, "ten deltas of 100 bytes");
        // The next sound sample is a plain delta on the held baseline.
        observe_day(
            &mut u,
            1_660,
            day(20_700, 4),
            &tr(6_100, 0),
            Some(&q(1_400)),
            1,
        );
        assert_eq!(u.base_bytes, base, "no restart after the hold");
        assert_eq!(u.last_total, 1_400);
        assert_eq!(u.total_at, 1_660);
    }

    /// The report's figure is `last_total`'s, so its stamp is the time that
    /// total was read, not the time of a later held sample.
    #[test]
    fn a_held_sample_keeps_the_report_stamp() {
        let u = Usage {
            base_bytes: 100,
            last_total: 600,
            total_at: 1_700_000_000,
            last_at: 1_700_003_600,
            ..Default::default()
        };
        let r = budget_report(&u, 100, false);
        assert_eq!(r.used_bytes, 500);
        assert_eq!(r.as_of, crate::signal_history::local_stamp(1_700_000_000));
        // A ledger whose total_at is unset (0) reports last_at as its stamp.
        let old = Usage {
            total_at: 0,
            ..u.clone()
        };
        let r = budget_report(&old, 100, false);
        assert_eq!(r.as_of, crate::signal_history::local_stamp(1_700_003_600));
    }

    /// The month counter is the figure as of its own read. Samples that could
    /// not read it move `last_at` alone, so the pace divides the held figure by
    /// the window that ends at that read: a stretched window would slow the
    /// pace and lengthen the days left while no new byte was counted.
    #[test]
    fn a_held_month_counter_keeps_the_pace_of_its_own_read() {
        let q = |dl: u64, at: u64| Quota {
            month_dl_bytes: dl,
            month_ul_bytes: 0,
            start_day: 1,
            data_limit_bytes: None,
            last_clear: None,
            read_at: at,
            month_missing: false,
        };
        let t0 = 1_000_000;
        let t1 = t0 + 3_600;
        let mut u = Usage::default();
        // An hour of sound samples, one a minute, the last one at one GiB.
        for i in 0..=60 {
            let (at, bytes) = (t0 + 60 * i, GIB / 60 * i);
            observe_day(
                &mut u,
                at,
                day(20_700, 4),
                &tr(bytes, 0),
                Some(&q(bytes, at)),
                1,
            );
        }
        observe_day(
            &mut u,
            t1,
            day(20_700, 4),
            &tr(GIB, 0),
            Some(&q(GIB, t1)),
            1,
        );
        assert!(u.gaps.is_empty(), "{:?}", u.gaps);
        let fresh = budget_report(&u, 100, false);
        assert_eq!(fresh.per_day_bytes, Some(24 * GIB));
        assert_eq!(fresh.days_left, Some(5));
        // Three hours of samples whose month read failed, one a minute.
        let mut dl = GIB;
        for i in 1..=180 {
            dl += 1_000;
            observe_held(&mut u, t1 + 60 * i, &tr(dl, 0));
        }
        assert_eq!((u.total_at, u.last_at), (t1, t1 + 10_800));
        let held = budget_report(&u, 100, false);
        assert_eq!(
            (held.per_day_bytes, held.days_left, held.window_secs),
            (fresh.per_day_bytes, fresh.days_left, fresh.window_secs)
        );
        assert_eq!(held.coverage, fresh.coverage);
        // The window still starts at the baseline: a later counter read
        // paces the cycle from there again.
        let t2 = t1 + 10_800 + 60;
        observe_day(
            &mut u,
            t2,
            day(20_700, 4),
            &tr(dl, 0),
            Some(&q(2 * GIB, t2)),
            1,
        );
        let next = budget_report(&u, 100, false);
        assert_eq!(next.window_secs, t2 - t0);
        assert_eq!(next.per_day_bytes, Some(2 * GIB * 86_400 / (t2 - t0)));
        // A ledger written before `total_at` existed keeps the sample's time.
        let old = Usage {
            total_at: 0,
            ..u.clone()
        };
        assert_eq!(budget_report(&old, 100, false).window_secs, t2 - t0);
    }

    /// The read time a projection ends at: the month counter's own, never
    /// later than the sample, and the sample's for the lifetime counters.
    #[test]
    fn counted_at_is_the_read_time_of_the_figure() {
        let q = |at: u64| Quota {
            read_at: at,
            ..Default::default()
        };
        assert_eq!(counted_at(Some(&q(500)), 900), 500);
        assert_eq!(counted_at(Some(&q(0)), 900), 900);
        assert_eq!(counted_at(Some(&q(1_200)), 900), 900);
        assert_eq!(counted_at(None, 900), 900);
    }

    const GIB: u64 = 1024 * 1024 * 1024;

    fn month(dl: u64, ul: u64) -> Quota {
        Quota {
            month_dl_bytes: dl,
            month_ul_bytes: ul,
            start_day: 1,
            ..Default::default()
        }
    }

    /// A first start in the middle of a cycle takes its baseline from the
    /// router month counter. The bar then counts from zero while the router
    /// already counted 119 GiB of a 100 GiB budget: the report carries the
    /// cycle figure beside the baseline one, uncapped, and no day is left.
    #[test]
    fn budget_cycle_figure_survives_a_mid_cycle_baseline() {
        let mut u = Usage::default();
        let q = month(110 * GIB, 9 * GIB);
        observe_day(&mut u, 1_000, day(20_700, 4), &tr(5, 5), Some(&q), 1);
        assert_eq!(used(&tr(5, 5), Some(&q), &u), 0, "the baseline is fresh");
        assert_eq!(cycle_beyond_baseline(&u, Some(&q)), Some(119 * GIB));
        let q2 = month(110 * GIB + GIB, 9 * GIB);
        observe_day(
            &mut u,
            1_000 + 86_400 * 3,
            day(20_703, 0),
            &tr(5, 5),
            Some(&q2),
            1,
        );
        let r = budget_report(&u, 100, false);
        assert_eq!(r.used_bytes, GIB);
        assert_eq!(r.cycle_bytes, Some(120 * GIB));
        assert_eq!(r.cycle_percent, Some(120.0));
        assert_eq!(r.days_left, None, "no pace from a window that was a gap");
        let text = burn_text(&r);
        assert!(
            text.contains("router month 120.00 GiB (120.00%) · over by 20.00 GiB"),
            "{text}"
        );
        let json = serde_json::to_value(&r).expect("json");
        assert_eq!(json["cycle_bytes"], 120 * GIB);
        // The verdict is the cycle's, in the text and in `--json` alike.
        assert!(r.over, "120 of 100 GiB is over");
        assert_eq!(json["over"], true);
        assert!(json.get("cycle_ended").is_none(), "absent while false");
    }

    /// The `budget` text names the binary unit its figures are computed in,
    /// keeps two decimals, rounds an amount and its share down alike, and
    /// prints an overrun uncapped.
    #[test]
    fn the_budget_text_names_binary_units() {
        assert_eq!(gib(2_000_000_000), "1.86 GiB");
        assert_eq!(gib(119 * GIB), "119.00 GiB");
        assert_eq!(gib(GIB / 100 * 9_999 + GIB / 200), "99.99 GiB");
        assert_eq!(gib(u64::MAX), "17179869183.99 GiB");
        assert_eq!(budget_share(99.996), "99.99%");
        assert_eq!(budget_share(1.8626), "1.86%");
        assert_eq!(budget_share(100.0), "100.00%");
        assert_eq!(budget_share(492.976), "492.97%");
        let near = BurnReport {
            used_bytes: GIB / 100 * 9_999 + GIB / 200,
            percent: 99.995,
            budget_gb: 100,
            budget_bytes: 100 * GIB,
            window_secs: 7_200,
            watched_secs: 7_200,
            coverage: "measured".into(),
            per_day_bytes: None,
            days_left: None,
            over: false,
            as_of: "2026-12-17 20:00".into(),
            budget_default: false,
            cycle_bytes: None,
            cycle_percent: None,
            cycle_ended: false,
        };
        assert!(
            burn_text(&near).contains("used 99.99 GiB of 100 GiB (99.99%)\n"),
            "{}",
            burn_text(&near)
        );
        let r = BurnReport {
            used_bytes: 2_000_000_000,
            budget_gb: 100,
            budget_bytes: 100 * GIB,
            percent: 2_000_000_000.0 * 100.0 / (100 * GIB) as f64,
            window_secs: 7_200,
            watched_secs: 7_200,
            coverage: "measured".into(),
            per_day_bytes: Some(24 * GIB),
            days_left: Some(4),
            over: false,
            as_of: "2026-12-17 20:00".into(),
            budget_default: false,
            cycle_bytes: None,
            cycle_percent: None,
            cycle_ended: false,
        };
        let text = burn_text(&r);
        assert!(text.starts_with("Budget · 100 GiB\n"), "{text}");
        assert!(
            text.contains("used 1.86 GiB of 100 GiB (1.86%)\n"),
            "{text}"
        );
        assert!(text.contains("rate 24.00 GiB /day · 4 days left"), "{text}");
        assert!(!text.contains(" GB"), "{text}");
    }

    /// One verdict for every surface, at each edge the panels colour and the
    /// log writes: 80%, 95% and a spent budget at exactly 100%.
    #[test]
    fn budget_verdict_judges_every_threshold_alike() {
        let b = 100 * GIB;
        let at = |pct: u64| BudgetVerdict::new(0, Some(b / 100 * pct), b);
        assert!(at(79).fraction().unwrap() < 0.80);
        assert_eq!(at(80).fraction(), Some(0.80));
        assert!((0.80..0.95).contains(&at(90).fraction().unwrap()));
        assert_eq!(at(95).fraction(), Some(0.95));
        assert!(!at(99).over() && at(99).remaining() == GIB);
        assert!(at(100).over(), "a spent budget is over at 100%");
        assert_eq!((at(100).over_by(), at(100).remaining()), (0, 0));
        let v = at(119);
        assert!(v.over() && v.whole_cycle);
        assert_eq!((v.over_by(), v.remaining()), (19 * GIB, 0));
        assert_eq!(v.days_left(Some(GIB)), Some(0), "nothing left to last");
        assert_eq!(floor_percent(v.fraction().unwrap(), 0), 119.0);
        // The baseline figure is judged when the router gives no cycle.
        let since = BudgetVerdict::new(30 * GIB, None, b);
        assert!(!since.over() && !since.whole_cycle);
        assert_eq!(since.days_left(Some(7 * GIB)), Some(10));
        // No budget is no verdict, not an infinite share.
        let none = BudgetVerdict::new(5, None, 0);
        assert_eq!(
            (none.fraction(), none.over(), none.over_by()),
            (None, false, 0)
        );
        // A share just under a whole number never prints as that number.
        assert_eq!(floor_percent(0.9996, 0), 99.0);
        assert_eq!(floor_percent(0.9996, 1), 99.9);
    }

    /// A ledger whose last sample is from a cycle that has ended since says
    /// so, and gives no cycle figure for a cycle it has not seen.
    #[test]
    fn budget_report_names_a_cycle_that_has_ended() {
        let mut u = Usage::default();
        let q = month(119 * GIB, 0);
        observe_day(&mut u, 1_000, day(20_700, 4), &tr(5, 5), Some(&q), 1);
        let live = budget_report_at(&u, 100, false, 1_000);
        assert!(!live.cycle_ended);
        assert_eq!(live.cycle_bytes, Some(119 * GIB));
        let later = (20_700 + 40) * 86_400 + 43_200;
        let r = budget_report_at(&u, 100, false, later);
        assert!(r.cycle_ended);
        assert_eq!(r.cycle_bytes, None, "a finished cycle is not this one");
        assert!(!r.over, "the baseline figure of the old cycle is 0");
        assert!(burn_text(&r).contains("billing cycle has ended"));
        let json = serde_json::to_value(&r).expect("json");
        assert_eq!(json["cycle_ended"], true);
    }

    /// A failed month read keeps the last counter on screen; the ledger dates
    /// the figure by the read that produced it, not by the held sample.
    #[test]
    fn a_held_month_counter_keeps_its_read_time() {
        let mut u = Usage::default();
        let mut q = month(10 * GIB, 0);
        q.read_at = 1_000;
        observe_day(&mut u, 1_000, day(20_700, 4), &tr(5, 5), Some(&q), 1);
        q.month_dl_bytes = 11 * GIB;
        q.read_at = 1_600;
        observe_day(&mut u, 1_600, day(20_700, 4), &tr(5, 5), Some(&q), 1);
        assert_eq!(u.total_at, 1_600);
        // The next read failed: the snapshot carries the same counter and stamp.
        observe_day(&mut u, 2_200, day(20_700, 4), &tr(5, 5), Some(&q), 1);
        assert_eq!(u.total_at, 1_600, "no new reading, no new stamp");
        assert_eq!(u.last_at, 2_200, "the sample itself is still logged");
        // A counter of unknown read time (a fixture) is dated by its sample.
        q.read_at = 0;
        observe_day(&mut u, 2_800, day(20_700, 4), &tr(5, 5), Some(&q), 1);
        assert_eq!(u.total_at, 2_800);
    }

    /// The cycle figure appears only where it differs from the baseline one:
    /// a baseline at a zero month counter, the lifetime counters and an empty
    /// ledger keep the report's shape exactly as it was.
    #[test]
    fn budget_cycle_figure_is_absent_where_the_two_agree() {
        let mut u = Usage::default();
        observe_day(
            &mut u,
            1_000,
            day(20_700, 4),
            &tr(1_000, 0),
            Some(&month(0, 0)),
            1,
        );
        observe_day(
            &mut u,
            1_200,
            day(20_700, 4),
            &tr(2_000, 0),
            Some(&month(1_000, 0)),
            1,
        );
        assert_eq!(cycle_beyond_baseline(&u, Some(&month(1_000, 0))), None);
        assert_eq!(budget_report(&u, 100, false).cycle_bytes, None);

        let mut life = Usage::default();
        observe_day(&mut life, 1_000, day(20_700, 4), &tr(9_000, 0), None, 1);
        assert_eq!(cycle_beyond_baseline(&life, None), None);
        let json = serde_json::to_value(budget_report(&life, 100, false)).expect("json");
        assert!(json.get("cycle_bytes").is_none(), "{json}");
        assert!(json.get("cycle_percent").is_none(), "{json}");
        assert!(!burn_text(&budget_report(&Usage::default(), 100, false)).contains("router month"));
    }

    /// Source transitions and resets, each against the figure it must leave.
    #[test]
    fn budget_cycle_figure_follows_resets_and_source_changes() {
        // Local to router: the counter appears mid-cycle.
        let mut u = Usage::default();
        observe_day(&mut u, 1_000, day(20_700, 4), &tr(9_000, 0), None, 1);
        observe_day(
            &mut u,
            1_200,
            day(20_700, 4),
            &tr(9_100, 0),
            Some(&month(70 * GIB, 0)),
            1,
        );
        assert_eq!(u.source, 1);
        assert_eq!(
            cycle_beyond_baseline(&u, Some(&month(70 * GIB, 0))),
            Some(70 * GIB)
        );

        // Router to local: the firmware refuses the counter, no cycle figure.
        observe_day(&mut u, 1_400, day(20_700, 4), &tr(9_200, 0), None, 1);
        assert_eq!(u.source, 0);
        assert_eq!(cycle_beyond_baseline(&u, None), None);
        assert_eq!(budget_report(&u, 100, false).cycle_bytes, None);

        // A manual reset is the user's own budget window: the verdict counts
        // from it and no cycle figure replaces it.
        let mut m = Usage::default();
        observe_day(
            &mut m,
            1_000,
            day(20_700, 4),
            &tr(1, 0),
            Some(&month(0, 0)),
            1,
        );
        reset(&mut m, 2_000, 30 * GIB, true);
        assert!(m.manual);
        assert_eq!(cycle_beyond_baseline(&m, Some(&month(30 * GIB, 0))), None);

        // A new router: its own month counter, mid-cycle.
        switch_router(&mut m, 3_000, &tr(1, 0), Some(&month(5 * GIB, 0)));
        assert_eq!(
            cycle_beyond_baseline(&m, Some(&month(5 * GIB, 0))),
            Some(5 * GIB)
        );

        // The router cleared its counter: the baseline drops to the first
        // reading below it, and the cycle figure is what the router reports.
        observe_day(
            &mut m,
            3_200,
            day(20_700, 4),
            &tr(2, 0),
            Some(&month(GIB, 0)),
            1,
        );
        assert_eq!(m.base_bytes, GIB);
        assert_eq!(cycle_beyond_baseline(&m, Some(&month(GIB, 0))), Some(GIB));

        // A new billing cycle: the first sample in it is the baseline, and the
        // router month already holds what the cycle spent before that sample.
        let mut c = Usage::default();
        observe_day(
            &mut c,
            1_000,
            day(20_700, 4),
            &tr(1, 0),
            Some(&month(50 * GIB, 0)),
            1,
        );
        observe_day(
            &mut c,
            1_000 + 40 * 86_400,
            day(20_740, 2),
            &tr(2, 0),
            Some(&month(GIB, 0)),
            1,
        );
        assert_eq!(c.base_bytes, GIB, "the new cycle restarted the baseline");
        assert_eq!(
            cycle_beyond_baseline(&c, Some(&month(2 * GIB, 0))),
            Some(2 * GIB)
        );
    }

    /// A failed month read holds the cycle figure; the recovery moves it; a
    /// restart reads it back from the file.
    #[test]
    fn budget_cycle_figure_holds_through_a_failed_read_and_a_restart() {
        let mut u = Usage::default();
        observe_day(
            &mut u,
            1_000,
            day(20_700, 4),
            &tr(1_000, 0),
            Some(&month(80 * GIB, 0)),
            1,
        );
        observe_held(&mut u, 1_100, &tr(2_000, 0));
        let r = budget_report(&u, 100, false);
        assert_eq!(
            r.cycle_bytes,
            Some(80 * GIB),
            "a failed read is not a reset"
        );
        observe_day(
            &mut u,
            1_200,
            day(20_700, 4),
            &tr(3_000, 0),
            Some(&month(81 * GIB, 0)),
            1,
        );
        assert_eq!(budget_report(&u, 100, false).cycle_bytes, Some(81 * GIB));
        let back: Usage =
            serde_json::from_str(&serde_json::to_string(&u).expect("save")).expect("load");
        assert_eq!(
            budget_report(&back, 100, false),
            budget_report(&u, 100, false)
        );
    }
}
