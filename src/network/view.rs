//! A single bounded history per endpoint. The cursor points into original samples.
use super::host::{rate, Hop, HostFacts, Rate};
use super::{
    engine::{JobEnd, MeasureEngine, MeasureMode},
    probe::*,
    radio::*,
    stats::*,
    store::{MeasureStore, Placed, StoreCounters, HISTORY},
    *,
};
use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap, VecDeque},
    sync::LazyLock,
};

pub(crate) fn slots() -> ProbeSupervisor {
    static POOL: LazyLock<ProbeSupervisor> = LazyLock::new(|| ProbeSupervisor::new(PROBE_SLOTS));
    POOL.clone()
}

pub const PAGES: [&str; 6] = [
    "Overview",
    "Latency",
    "Speed & Quality",
    "Topology",
    "Correlation",
    "Diagnostics",
];
pub const WINDOWS: [u64; 4] = [60, 300, 900, 3600];

/// The Network sub-pages, in the order of [`PAGES`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NetworkPage {
    Overview,
    Latency,
    Speed,
    Topology,
    Correlation,
    Diagnostics,
}

impl NetworkPage {
    pub const ALL: [NetworkPage; 6] = [
        NetworkPage::Overview,
        NetworkPage::Latency,
        NetworkPage::Speed,
        NetworkPage::Topology,
        NetworkPage::Correlation,
        NetworkPage::Diagnostics,
    ];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn title(self) -> &'static str {
        PAGES[self.index()]
    }

    /// The page at `i`; `None` past the last page.
    pub fn page_at(i: usize) -> Option<NetworkPage> {
        Self::ALL.get(i).copied()
    }
}

/// Where the selected measurement stands. Only `Measuring` and `Monitoring`
/// are live: a finished, pinned or replayed series is never shown as LIVE.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MeasureLifecycle {
    Ready,
    Measuring,
    Completed,
    Monitoring,
    Paused,
    Cancelled,
    Failed,
    Historical,
    Replay,
}

impl MeasureLifecycle {
    pub fn label(self) -> &'static str {
        match self {
            MeasureLifecycle::Ready => "READY",
            MeasureLifecycle::Measuring => "LIVE",
            MeasureLifecycle::Completed => "COMPLETED",
            MeasureLifecycle::Monitoring => "MONITOR",
            MeasureLifecycle::Paused => "PAUSED",
            MeasureLifecycle::Cancelled => "CANCELLED",
            MeasureLifecycle::Failed => "FAILED",
            MeasureLifecycle::Historical => "PINNED",
            MeasureLifecycle::Replay => "REPLAY",
        }
    }

    pub fn is_live(self) -> bool {
        matches!(
            self,
            MeasureLifecycle::Measuring | MeasureLifecycle::Monitoring
        )
    }
}

/// Which events the Correlation list shows. Every category starts shown;
/// `f` steps through one category at a time and back to all, so the filter
/// is never a hidden state the list does not name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EventFilter {
    #[default]
    All,
    Radio,
    Measurement,
    SpeedTest,
    InferredOnly,
}

impl EventFilter {
    pub const ALL: [EventFilter; 5] = [
        EventFilter::All,
        EventFilter::Radio,
        EventFilter::Measurement,
        EventFilter::SpeedTest,
        EventFilter::InferredOnly,
    ];

    pub fn next(self) -> Self {
        let i = Self::ALL.iter().position(|f| *f == self).unwrap_or(0);
        Self::ALL[(i + 1) % Self::ALL.len()]
    }

    /// The category an event belongs to: radio readings, host measurement
    /// outcomes, or speed-test phases.
    pub fn category(kind: CorrKind) -> EventFilter {
        match kind {
            CorrKind::CellChange
            | CorrKind::BandChange
            | CorrKind::NetTypeChange
            | CorrKind::EndcChange
            | CorrKind::StaleRadio => EventFilter::Radio,
            CorrKind::PhaseChange => EventFilter::SpeedTest,
            CorrKind::NoReplyBurst
            | CorrKind::LatencySpike
            | CorrKind::MeasurementGap
            | CorrKind::ProbeFailure
            | CorrKind::ProbeCancelled => EventFilter::Measurement,
        }
    }

    pub fn admits(self, e: &CorrelationEvent) -> bool {
        match self {
            EventFilter::All => true,
            EventFilter::InferredOnly => e.evidence == crate::network::radio::Evidence::Inferred,
            f => Self::category(e.kind) == f,
        }
    }

    /// Whether a category's box is ticked in the FILTER row.
    pub fn shows(self, category: EventFilter) -> bool {
        matches!(self, EventFilter::All) || self == category
    }
}

/// Data revision, selection, window, range mode and window bounds.
type RangeKey = (u64, usize, usize, bool, u64, u64);
/// A memoised RTT range: its key, then floor, top, step and peak.
type RangeMemo = (RangeKey, (f64, f64, f64, f64));

struct Marks {
    stamp: (u64, u64, u64),
    entries: Vec<CorrelationEvent>,
}
/// The bound on [`NetworkView::pending`]; the oldest span goes first past it.
const PENDING_SPANS: usize = 2 * super::radio::APPENDIX_SPANS;

pub struct NetworkView {
    pub page: usize,
    pub classic: bool,
    pub opt_in: bool,
    pub replay: Option<u64>,
    pub radio: RadioRing,
    pub preview: bool,
    pub gateway: Option<std::net::Ipv4Addr>,
    pub interface: String,
    pub mtu: Option<u32>,
    pub history_index: usize,
    pub metric: usize,
    /// The selected Correlation event, by index into `marks`.
    pub event: Option<usize>,
    /// Diagnostics lists every attempt instead of the event log.
    pub attempts_view: bool,
    /// The interval of the last speed run under the `<`/`>` cursor.
    pub speed_inspect: Option<usize>,
    /// The mode the next Enter starts on Latency.
    pub mode: MeasureMode,
    /// Monitoring stopped for a speed test, to restart when it ends.
    paused: Vec<(WindowKey, MeasureMode, Option<u32>)>,
    /// The speed test ended and some paused jobs still wind down.
    resuming: bool,
    phases: Vec<(u64, super::speed::PhaseSpan)>,
    /// The probe permits this page's runs draw on: the process-wide pool the
    /// worker's router ping shares in a build, one pool per page under test so
    /// tests running in parallel never take each other's permits.
    probes: ProbeSupervisor,
    /// Replayed spans whose anchor sample has not arrived yet: a recorder
    /// writes at most one appendix of samples per frame, so the anchor of a
    /// span can follow it by a frame or more. Bounded by [`PENDING_SPANS`].
    pending: Vec<super::speed::PhaseSpan>,
    marks: RefCell<Option<Marks>>,
    /// The running test's intervals: wall ms, interval Mbit/s and phase.
    pub rates: std::collections::VecDeque<(u64, f64, crate::speedtest::Phase)>,
    /// Beside each entry of `rates`, the meter's time-weighted average at
    /// that tick and its segment; kept apart so `rates` keeps its released
    /// shape. Read both through [`NetworkView::rate_points`].
    pub rate_avg: std::collections::VecDeque<(f64, u32)>,
    /// The Correlation list's category filter.
    pub filter: EventFilter,
    pub events: std::collections::VecDeque<String>,
    store: MeasureStore,
    engine: MeasureEngine,
    /// How the last run of each target ended, and the samples its runs could
    /// not deliver.
    ends: HashMap<WindowKey, JobEnd>,
    drops: HashMap<WindowKey, u64>,
    index: usize,
    window: usize,
    pin: Option<(SampleRef, u64)>,
    end: Option<u64>,
    pub status: String,
    /// The target `status` describes; `None` is a message about the whole view.
    status_key: Option<WindowKey>,
    /// What the replay's frames carried (`replay_data`).
    recorded: Option<bool>,
    pub revision: u64,
    cache: RefCell<Option<(u64, LatencyStats)>>,
    pub pixels: std::cell::Cell<Option<(u16, u16)>>,
    pub plot: std::cell::Cell<Option<ratatui::layout::Rect>>,
    /// Latency scales to the largest reply instead of the robust range.
    pub full_range: bool,
    pub glyphs: crate::ui::plot::Glyphs,
    /// The Latency scale hysteresis and the view it belongs to: target,
    /// window and range mode.
    scale: std::cell::Cell<((usize, usize, bool), crate::ui::plot::Hysteresis)>,
    /// The RTT range of the selected stream with its peak, for one data
    /// revision and window: a frame asks for it from several charts.
    range_memo: std::cell::Cell<Option<RangeMemo>>,
    /// The last read of this host's tables; `None` before the first read.
    pub host: Option<HostFacts>,
    /// Receive and transmit rates per interface, oldest first.
    pub if_rates: BTreeMap<String, VecDeque<(u64, Rate)>>,
    pub topo: TopoUi,
    trace_rx: Option<std::sync::mpsc::Receiver<Result<Vec<Hop>, String>>>,
    trace_stop: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
}

/// The internal views of the Topology page.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TopoView {
    #[default]
    Map,
    Host,
    Path,
}

impl TopoView {
    /// Every view, in the order `z` steps through them.
    pub const ALL: [TopoView; 3] = [TopoView::Map, TopoView::Host, TopoView::Path];

    pub fn label(self) -> &'static str {
        match self {
            TopoView::Map => "MAP",
            TopoView::Host => "HOST",
            TopoView::Path => "PATH",
        }
    }
    pub fn next(self) -> TopoView {
        match self {
            TopoView::Map => TopoView::Host,
            TopoView::Host => TopoView::Path,
            TopoView::Path => TopoView::Map,
        }
    }
}

/// Selection and choices on the Topology page. A group the owner opened or
/// closed keeps that state across refreshes, by node id.
#[derive(Debug, Clone, Default)]
pub struct TopoUi {
    pub view: TopoView,
    /// The selected node id on the map.
    pub selected: Option<String>,
    pub open: BTreeMap<String, bool>,
    pub legend: bool,
    /// The selected interface row on the host view.
    pub iface: usize,
    /// The selected segment on the path view.
    pub segment: usize,
    /// Enter on MAP or HOST: the inspector of the selected node, or the
    /// exact counters of the selected interface.
    pub detail: bool,
    /// `r` on HOST asks the loop to read the host tables now.
    pub reread: bool,
    /// The last explicit path measurement: target and hops or the error.
    pub trace: Option<(String, Result<Vec<Hop>, String>)>,
    pub tracing: Option<String>,
    /// Map rows the last frame had room for.
    pub room: std::cell::Cell<usize>,
}

/// What one bounded `tracepath` run says. Hops already printed survive a
/// timeout (a partial path); a run that printed nothing names its failure.
pub fn trace_result(failure: Option<ProbeOutcome>, text: &str) -> Result<Vec<Hop>, String> {
    let hops = super::host::parse_tracepath(text);
    match failure {
        Some(ProbeOutcome::ToolUnavailable) => Err("tracepath is not installed".into()),
        Some(ProbeOutcome::Cancelled) => Err("Cancelled".into()),
        Some(ProbeOutcome::Timeout) if hops.is_empty() => Err("Timed out after 30 s".into()),
        Some(o) if hops.is_empty() => Err(format!("Failed: {}", o.label())),
        _ => Ok(hops),
    }
}

impl NetworkView {
    /// One step of the Correlation event walk (`<`/PgUp back, `>`/PgDn on).
    /// `event` names an index into the whole stream; the walk moves through
    /// the events the filter admits, and the window follows the selection so
    /// the selected event is always inside the drawn list. With nothing
    /// selected the first step lands on the newest event.
    pub fn step_event(&mut self, back: bool, stale: u64) {
        let list = self.event_list(stale);
        if list.is_empty() {
            return;
        }
        let pos = self
            .event
            .and_then(|k| list.iter().position(|(i, _)| *i >= k));
        let p = match pos {
            None => list.len() - 1,
            Some(p) if back => p.saturating_sub(1),
            Some(p) if list[p].0 == self.event.unwrap_or(usize::MAX) => (p + 1).min(list.len() - 1),
            Some(p) => p,
        };
        self.event = Some(list[p].0);
        self.pin_near(list[p].1.at_ms);
    }

    /// Pin the cursor on the sample nearest `t` (the earlier one on a tie).
    pub fn pin_near(&mut self, t: u64) {
        let rows = self.rows();
        if rows.is_empty() {
            return;
        }
        let i = rows.partition_point(|s| s.at_unix_ms < t);
        let j = match (i.checked_sub(1), rows.get(i)) {
            (Some(a), Some(b)) if t - rows[a].at_unix_ms <= b.at_unix_ms - t => a,
            (Some(a), None) => a,
            _ => i.min(rows.len() - 1),
        };
        let s = &rows[j];
        self.pin = Some((SampleRef::of(s), s.at_unix_ms));
        self.end = None;
        self.step(0);
        self.revision += 1;
    }
}

/// Rate samples kept per interface.
pub const IF_RATE_KEEP: usize = 120;

impl Default for NetworkView {
    fn default() -> Self {
        Self {
            page: 0,
            classic: false,
            opt_in: false,
            replay: None,
            radio: RadioRing::new(HISTORY),
            preview: false,
            gateway: None,
            interface: String::new(),
            mtu: None,
            history_index: 0,
            metric: 0,
            event: None,
            attempts_view: false,
            speed_inspect: None,
            mode: MeasureMode::Manual,
            paused: Vec::new(),
            resuming: false,
            phases: vec![],
            #[cfg(not(test))]
            probes: slots(),
            #[cfg(test)]
            probes: ProbeSupervisor::new(PROBE_SLOTS),
            pending: vec![],
            marks: Default::default(),
            rates: Default::default(),
            rate_avg: Default::default(),
            filter: EventFilter::All,
            events: Default::default(),
            store: MeasureStore::default(),
            engine: MeasureEngine::default(),
            ends: HashMap::new(),
            drops: HashMap::new(),
            index: 0,
            window: 0,
            pin: None,
            end: None,
            status: "No target".into(),
            status_key: None,
            recorded: None,
            revision: 0,
            cache: RefCell::new(None),
            pixels: Default::default(),
            plot: Default::default(),
            full_range: false,
            glyphs: Default::default(),
            scale: Default::default(),
            range_memo: Default::default(),
            host: None,
            if_rates: BTreeMap::new(),
            topo: TopoUi::default(),
            trace_rx: None,
            trace_stop: None,
        }
    }
}
impl NetworkView {
    /// The selected sub-page; `None` when `page` is past the last one.
    pub fn page_kind(&self) -> Option<NetworkPage> {
        NetworkPage::page_at(self.page)
    }
    pub fn key(&self) -> Option<&WindowKey> {
        self.store.key(self.index)
    }
    fn note(&mut self, key: Option<WindowKey>, msg: impl Into<String>) {
        self.status_key = key;
        self.status = msg.into();
    }
    /// The state of the selected target. A job's last message belongs to the
    /// target that ran it, so another target reports its own state.
    /// A note without a target (no selection yet) shows only while nothing
    /// is selected; otherwise the selection reports its own rows, so the
    /// header never says there is nothing beside samples it draws.
    pub fn status_of_selection(&self) -> String {
        let Some(sel) = self.key() else {
            return self.status.clone();
        };
        match &self.status_key {
            Some(k) if k == sel => self.status.clone(),
            _ => match self.engine.running(sel) {
                Some(id) => format!("Running #{}", id.0),
                None => match self.rows().len() {
                    0 => "No samples".into(),
                    1 => "1 sample".into(),
                    n => format!("{n} samples"),
                },
            },
        }
    }
    /// What this replay's frames carried: `not recorded` until a frame has a
    /// network appendix, then `recorded`, or `recorded truncated` once one
    /// was truncated. A later frame without an appendix is a delta with
    /// nothing new, never a step back.
    pub fn replay_data(&self) -> &'static str {
        match self.recorded {
            None => "not recorded",
            Some(false) => "recorded",
            Some(true) => "recorded truncated",
        }
    }
    /// The lifecycle of the selected target.
    pub fn lifecycle(&self) -> MeasureLifecycle {
        // A pinned cursor is named first: in a replay the header names the
        // replay beside it, and the label says what the cursor shows.
        if self.pinned() {
            return MeasureLifecycle::Historical;
        }
        if self.replay.is_some() {
            return MeasureLifecycle::Replay;
        }
        let Some(sel) = self.key() else {
            return MeasureLifecycle::Ready;
        };
        if self.paused.iter().any(|(k, _, _)| k == sel) {
            return MeasureLifecycle::Paused;
        }
        match self.engine.mode_of(sel) {
            Some(m) if m.monitors() => return MeasureLifecycle::Monitoring,
            Some(_) => return MeasureLifecycle::Measuring,
            None => {}
        }
        match self.ends.get(sel) {
            Some(JobEnd::Completed) => MeasureLifecycle::Completed,
            Some(JobEnd::Cancelled) => MeasureLifecycle::Cancelled,
            Some(JobEnd::Failed) => MeasureLifecycle::Failed,
            None => MeasureLifecycle::Ready,
        }
    }
    /// Samples the selected target's runs measured but could not deliver.
    pub fn local_drops(&self) -> u64 {
        self.key().map_or(0, |k| {
            self.drops.get(k).copied().unwrap_or(0) + self.engine.dropped(k)
        })
    }
    /// Why samples did not stay in a history (storage, not the network).
    pub fn store_counters(&self) -> StoreCounters {
        self.store.counters
    }
    /// The Latency scale top when the range wants `want` and the data reaches
    /// `peak`: it grows at once and shrinks only after the hold, and starts
    /// again when the target, the window or the range mode changes.
    /// `compute` once per data revision, selection, window and range mode.
    pub fn range_memo(
        &self,
        compute: impl FnOnce() -> (f64, f64, f64, f64),
    ) -> (f64, f64, f64, f64) {
        let (a, b) = self.bounds();
        let key = (
            self.revision,
            self.index,
            self.window,
            self.full_range,
            a,
            b,
        );
        if let Some((k, v)) = self.range_memo.get() {
            if k == key {
                return v;
            }
        }
        let v = compute();
        self.range_memo.set(Some((key, v)));
        v
    }
    pub fn scale_state(&self, want: f64, peak: f64) -> f64 {
        let id = (self.index, self.window, self.full_range);
        let (k, mut h) = self.scale.get();
        if k != id {
            h = Default::default()
        }
        let top = h.hold(want, peak, self.bounds().1);
        self.scale.set((id, h));
        top
    }
    /// The running test's intervals with the engine average of each tick.
    pub fn rate_points(&self) -> Vec<super::speed::RatePoint> {
        self.rates
            .iter()
            .zip(self.rate_avg.iter())
            .map(
                |(&(at, mbps, phase), &(avg, segment))| super::speed::RatePoint {
                    at,
                    mbps,
                    phase,
                    avg,
                    segment,
                },
            )
            .collect()
    }
    pub fn now(&self) -> u64 {
        self.replay.unwrap_or_else(unix_ms_now)
    }
    pub fn seconds(&self) -> u64 {
        WINDOWS[self.window]
    }
    pub fn pinned(&self) -> bool {
        self.pin.is_some()
    }
    pub fn rows(&self) -> &[NetworkSample] {
        self.store.rows(self.index)
    }
    pub fn selected(&self) -> Option<&NetworkSample> {
        match self.pin {
            None => self.rows().last(),
            Some((id, t)) => self
                .rows()
                .iter()
                .find(|s| s.at_unix_ms == t && SampleRef::of(s) == id),
        }
    }
    pub fn bounds(&self) -> (u64, u64) {
        let end = self
            .end
            .or_else(|| self.rows().last().map(|s| s.at_unix_ms))
            .unwrap_or_else(|| self.now());
        (end.saturating_sub(self.seconds() * 1000), end)
    }
    pub fn visible(&self) -> &[NetworkSample] {
        let rows = self.rows();
        let (lo, hi) = self.bounds();
        &rows[rows.partition_point(|s| s.at_unix_ms < lo)
            ..rows.partition_point(|s| s.at_unix_ms <= hi)]
    }
    pub fn stats(&self) -> LatencyStats {
        let mut cache = self.cache.borrow_mut();
        if let Some((r, ref s)) = *cache {
            if r == self.revision {
                return s.clone();
            }
        }
        let (lo, hi) = self.bounds();
        let stats = self.stats_in(lo, hi, None);
        *cache = Some((self.revision, stats.clone()));
        stats
    }
    /// The selected stream's statistics over `lo..=hi`, leaving out the
    /// sample at `skip` (an event's own attempt). Every page that prints a
    /// percentile, a loss or a reply count reads it here, so two pages can
    /// never print two figures for one window.
    pub fn stats_in(&self, lo: u64, hi: u64, skip: Option<u64>) -> LatencyStats {
        let Some(k) = self.key() else {
            return LatencyStats::default();
        };
        let rows = self.rows();
        // Speed-test attempts are drawn beside the probe runs but measured
        // under load, so they stay out of the target's statistics.
        let own: Vec<NetworkSample> = rows[rows.partition_point(|s| s.at_unix_ms < lo)
            ..rows.partition_point(|s| s.at_unix_ms <= hi)]
            .iter()
            .filter(|s| !matches!(s.phase, MeasurePhase::SpeedTest(_)))
            .filter(|s| Some(s.at_unix_ms) != skip)
            .cloned()
            .collect();
        LatencyStats::of(k.kind, &own)
    }
    pub fn live(&mut self) {
        self.pin = None;
        if self.end.take().is_some() {
            self.revision += 1
        }
    }
    pub fn step(&mut self, by: isize) {
        let Some(sel) = self.selected() else { return };
        let i = self
            .rows()
            .partition_point(|s| (s.at_unix_ms, s.run, s.seq) < (sel.at_unix_ms, sel.run, sel.seq));
        let s = &self.rows()[i.saturating_add_signed(by).min(self.rows().len() - 1)];
        let t = s.at_unix_ms;
        let (lo, hi) = self.bounds();
        self.pin = Some((SampleRef::of(s), t));
        self.end = Some(if t < lo {
            t.saturating_add(self.seconds() * 1000)
        } else if t > hi {
            t
        } else {
            hi
        });
        if self.end != Some(hi) {
            self.revision += 1
        }
    }
    pub fn window(&mut self) {
        self.window = (self.window + 1) % WINDOWS.len();
        self.revision += 1;
        self.step_if_pinned()
    }
    fn step_if_pinned(&mut self) {
        if self.pinned() {
            self.step(0)
        }
    }
    fn choose(&mut self, i: usize) {
        if self.index != i {
            self.live();
            self.index = i;
            self.revision += 1
        }
    }
    /// Keep `index` on the same stream after the store removed `removed`.
    fn shift(&mut self, removed: Option<usize>) {
        if let Some(r) = removed {
            if r < self.index {
                self.index -= 1
            }
        }
    }
    fn ensure(&mut self, key: WindowKey) -> Option<usize> {
        let protected = self.engine.keys();
        let (i, removed) = self.store.ensure(key, &protected, self.index)?;
        self.shift(removed);
        Some(i)
    }
    pub fn target(&mut self, host: &str) -> Result<(), String> {
        validate_target(host)?;
        let kind = self.key().map_or(ProbeKind::Icmp, |k| k.kind);
        self.select_host(host.to_owned(), kind);
        Ok(())
    }
    fn select_host(&mut self, host: String, kind: ProbeKind) {
        let key = Self::host_key(host, kind);
        if let Some(i) = self.ensure(key) {
            self.choose(i)
        }
    }
    /// The key a typed host is stored under for `kind`: TCP probes port 443.
    pub fn host_key(host: String, kind: ProbeKind) -> WindowKey {
        let tcp = kind == ProbeKind::Tcp;
        WindowKey {
            target: ProbeTarget {
                kind: if tcp {
                    TargetKind::TcpEndpoint
                } else {
                    TargetKind::User
                },
                host,
                port: tcp.then_some(443),
            },
            kind,
        }
    }
    /// The stream storing `host` with `kind` removes, if any. An error says
    /// no stream can make room.
    pub fn replaced_by(&self, host: &str, kind: ProbeKind) -> Result<Option<WindowKey>, String> {
        let key = Self::host_key(host.to_owned(), kind);
        let keys: Vec<&WindowKey> = (0..self.store.len())
            .filter_map(|i| self.store.key(i))
            .collect();
        let removed = MeasureStore::makes_room(&keys, &key, &self.engine.keys(), self.index)
            .ok_or("every stored target is running or selected; cancel a run with x first")?;
        Ok(removed.and_then(|i| keys.get(i).map(|k| (*k).clone())))
    }
    /// Store `host` with `kind` and select it: the run form knows both, so
    /// only the stream asked for is stored.
    pub fn target_as(&mut self, host: &str, kind: ProbeKind) -> Result<(), String> {
        validate_target(host)?;
        let key = Self::host_key(host.to_owned(), kind);
        let i = self
            .ensure(key)
            .ok_or("every stored target is running or selected; cancel a run with x first")?;
        self.choose(i);
        Ok(())
    }
    /// Why starting `key` in `mode` would be refused now; `None` when it
    /// runs already or would start. [`start`](Self::start) applies the same
    /// checks, so a caller can refuse before it changes anything.
    pub fn start_refusal(&self, key: &WindowKey, mode: MeasureMode) -> Option<String> {
        if self.preview || self.replay.is_some() {
            return Some("a preview or a replay never starts a measurement".into());
        }
        if self.engine.running(key).is_some() {
            return None;
        }
        self.engine.refusal(&self.probes, mode)
    }
    /// Select the stored stream `key`; false when it is not stored.
    pub fn select_key(&mut self, key: &WindowKey) -> bool {
        match (0..self.store.len()).find(|&i| self.store.key(i) == Some(key)) {
            Some(i) => {
                self.choose(i);
                true
            }
            None => false,
        }
    }
    pub fn cycle(&mut self, protocol: bool) {
        let Some(k) = self.key().cloned() else { return };
        let n = self.store.len();
        for step in 1..n {
            let i = (self.index + step) % n;
            let Some(q) = self.store.key(i) else { continue };
            if if protocol {
                q.kind != k.kind && q.target.host == k.target.host
            } else {
                q.target != k.target && q.kind == k.kind
            } {
                self.choose(i);
                return;
            }
        }
        if protocol && self.replay.is_none() {
            self.select_host(
                k.target.host,
                if k.kind == ProbeKind::Tcp {
                    ProbeKind::Icmp
                } else {
                    ProbeKind::Tcp
                },
            )
        } else if self.replay.is_some() && n > 1 {
            self.choose((self.index + 1) % n)
        }
    }
    pub fn ingest(&mut self, mut s: NetworkSample) {
        if s.outcome != ProbeOutcome::Success {
            s.rtt_ms = None
        } else if !s.rtt_ms.is_some_and(|v| v.is_finite() && v >= 0.) {
            s.rtt_ms = None;
            s.outcome = ProbeOutcome::InternalError
        }
        s.detail.clear();
        if s.addr.as_ref().is_some_and(|a| a.len() > 253) {
            s.addr = None
        }
        let note = format!(
            "Host #{} {} {} {}{}",
            s.run.0,
            match s.kind {
                ProbeKind::Icmp => "ICMP",
                ProbeKind::Tcp => "TCP",
            },
            s.outcome.label(),
            s.target.host,
            s.target.port.map_or(String::new(), |p| format!(":{p}"))
        );
        let at = s.at_unix_ms;
        let ok = s.outcome == ProbeOutcome::Success;
        let protected = self.engine.keys();
        let (placed, removed) = self.store.insert(s, &protected, self.index);
        self.shift(removed);
        let Placed::Stored(index) = placed else {
            return;
        };
        // A routine reply stays out of the log; Diagnostics lists it with
        // every other attempt (`a`).
        if !ok {
            self.log(at, note);
        }
        if index == self.index {
            self.revision += 1;
            if self.pinned() && self.selected().is_none() {
                self.live();
                let key = self.key().cloned();
                self.note(key, "Pin expired")
            }
        }
    }
    pub fn phase(&mut self, base: u64, span: &super::speed::PhaseSpan) {
        if span.end_ms < span.start_ms {
            return;
        }
        let key = |(t, s): &(u64, super::speed::PhaseSpan)| (*t, s.run, s.start_ms);
        match self
            .phases
            .binary_search_by_key(&(base, span.run, span.start_ms), key)
        {
            Ok(i) => self.phases[i] = (base, span.clone()),
            Err(i) => self.phases.insert(i, (base, span.clone())),
        }
        if self.phases.len() > 256 {
            self.phases.remove(0);
        }
        self.marks.get_mut().take();
    }
    pub fn marks(&self, stale: u64) -> std::cell::Ref<'_, [CorrelationEvent]> {
        let stamp = (self.revision, self.radio.generation, stale);
        if !self
            .marks
            .borrow()
            .as_ref()
            .is_some_and(|m| m.stamp == stamp)
        {
            let entries = correlation_events(self.rows(), &self.radio, &self.phases, stale);
            *self.marks.borrow_mut() = Some(Marks { stamp, entries });
        }
        std::cell::Ref::map(self.marks.borrow(), |m| {
            m.as_ref().unwrap().entries.as_slice()
        })
    }
    /// Every event the filter admits, each with its index into
    /// [`marks`](Self::marks). The event keys walk this list, and the window
    /// follows the selection.
    pub fn event_list(&self, stale: u64) -> Vec<(usize, CorrelationEvent)> {
        let f = self.filter;
        self.marks(stale)
            .iter()
            .enumerate()
            .filter(|(_, e)| f.admits(e))
            .map(|(i, e)| (i, e.clone()))
            .collect()
    }
    /// [`event_list`](Self::event_list) inside the visible window. The Correlation
    /// list, its count and the note under the lanes all read this one list,
    /// so the count and the empty-window note cannot disagree.
    pub fn marks_in_window(&self, stale: u64) -> Vec<(usize, CorrelationEvent)> {
        let (lo, hi) = self.bounds();
        self.event_list(stale)
            .into_iter()
            .filter(|(_, e)| (lo..=hi).contains(&e.at_ms))
            .collect()
    }
    pub fn replay_frame(&mut self, at: u64, data: Option<&NetworkAppendix>) {
        self.replay = Some(at.saturating_mul(1000));
        let Some(data) = data else {
            return;
        };
        self.recorded = Some(self.recorded == Some(true) || data.truncated);
        for sample in &data.samples {
            self.ingest(sample.clone())
        }
        let anchors = |run: super::ProbeRunId| {
            move |s: &&NetworkSample| s.run == run && matches!(s.phase, MeasurePhase::SpeedTest(_))
        };
        let base = |s: &NetworkSample| s.at_unix_ms.checked_sub(s.mono_ms);
        // A span already waiting was looked up in the store when it came, so
        // only this frame's samples can anchor it now.
        let mut placed = Vec::new();
        self.pending.retain(|span| {
            match data.samples.iter().find(anchors(span.run)).and_then(base) {
                Some(b) => {
                    placed.push((b, span.clone()));
                    false
                }
                None => true,
            }
        });
        // See `pending`: a new span's anchor may sit in an earlier frame.
        for span in &data.spans {
            let key = (span.run, span.start_ms);
            self.pending.retain(|p| (p.run, p.start_ms) != key);
            match self.store.all().find(anchors(span.run)).and_then(base) {
                Some(b) => placed.push((b, span.clone())),
                None => self.pending.push(span.clone()),
            }
        }
        if self.pending.len() > PENDING_SPANS {
            let extra = self.pending.len() - PENDING_SPANS;
            self.pending.drain(..extra);
        }
        for (b, span) in placed {
            self.phase(b, &span)
        }
    }
    /// Add one line to the activity log. The same message right after
    /// itself (one run, one target and port, one outcome) folds into the
    /// line before as `first-last  message x N`; any other line between
    /// them, a lifecycle line among them, keeps them apart. Every attempt
    /// stays in the store and in Diagnostics' attempt list.
    pub fn log(&mut self, at: u64, msg: String) {
        let clock = crate::signal_history::local_clock_ms(at);
        if let Some(last) = self.events.back_mut() {
            if let Some((times, text)) = last.split_once("  ") {
                let (base, count) = match text.rsplit_once(" x ") {
                    Some((b, c)) if c.parse::<u32>().is_ok() => (b, c.parse::<u32>().unwrap()),
                    _ => (text, 1),
                };
                if base == msg {
                    let first = times.split('-').next().unwrap_or(times).to_string();
                    *last = format!("{first}-{clock}  {msg} x {}", count + 1);
                    return;
                }
            }
        }
        if self.events.len() >= 128 {
            self.events.pop_front();
        }
        self.events.push_back(format!("{clock}  {msg}"));
    }
    /// Every sample the page holds, for a recorder.
    /// Every stored stream in store order, with its samples and whether it
    /// is the selected one. Latency draws one plot per stream from this.
    pub fn streams(&self) -> Vec<(&WindowKey, &[NetworkSample], bool)> {
        (0..self.store.len())
            .filter_map(|i| Some((self.store.key(i)?, self.store.rows(i), i == self.index)))
            .collect()
    }
    pub fn all_samples(&self) -> impl Iterator<Item = &NetworkSample> {
        self.store.all()
    }
    /// The speed-test phase spans the page holds.
    pub fn phase_spans(&self) -> impl Iterator<Item = &super::speed::PhaseSpan> {
        self.phases.iter().map(|(_, s)| s)
    }
    pub fn latest(&self) -> impl Iterator<Item = &NetworkSample> {
        self.store.latest()
    }
    pub fn used(&self) -> usize {
        self.probes.in_use()
    }
    /// Draws the permits of a pool no other page shares. The binary's test
    /// crate links this library built without `cfg(test)`, so every session it
    /// builds otherwise counts the probes of every other session running
    /// beside it, and a probe of one refuses the speed test of another.
    #[doc(hidden)]
    pub fn isolate_probes(&mut self) {
        self.probes = ProbeSupervisor::new(PROBE_SLOTS);
    }
    /// Running periodic and continuous jobs.
    pub fn monitoring(&self) -> usize {
        self.engine.monitoring()
    }
    pub fn active(&self) -> impl Iterator<Item = (u64, &WindowKey, u64, bool)> {
        self.engine.active()
    }
    pub fn start(&mut self) {
        let Some(key) = self.key().cloned() else {
            self.note(None, "Select a target first");
            return;
        };
        if self.preview || self.replay.is_some() {
            self.note(
                Some(key),
                "a preview or a replay never starts a measurement",
            );
            return;
        }
        if self.engine.running(&key).is_some() {
            return;
        }
        match self.engine.start_mode(key.clone(), &self.probes, self.mode) {
            Ok(id) => {
                self.ends.remove(&key);
                self.note(Some(key), format!("Running #{}", id.0))
            }
            Err(msg) => self.note(Some(key), msg),
        }
    }
    /// Stop the monitoring jobs for a speed test and remember them. Their
    /// samples stop; the gap is a pause, never loss, and the restart takes a
    /// new run id, so no line crosses it.
    pub fn monitor_pause(&mut self) {
        let keys: Vec<(WindowKey, MeasureMode, Option<u32>)> = self
            .engine
            .keys()
            .into_iter()
            .filter_map(|k| {
                let m = self.engine.mode_of(&k)?;
                m.monitors().then_some((k, m, None))
            })
            .collect();
        if keys.is_empty() {
            return;
        }
        for (k, _, _) in &keys {
            self.engine.stop(k);
        }
        self.log(
            self.now(),
            format!("Monitoring paused for the speed test ({})", keys.len()),
        );
        self.paused.extend(keys);
        self.revision += 1;
    }
    /// Restart what the pause stopped and is still wanted, with the
    /// attempts its first part left. A job still winding down (its budget
    /// not known yet) is retried by `drain`; a spent budget ends the run.
    pub fn monitor_resume(&mut self) {
        let mut left = Vec::new();
        for (k, m, budget) in std::mem::take(&mut self.paused) {
            let Some(budget) = budget.filter(|_| self.engine.running(&k).is_none()) else {
                left.push((k, m, budget));
                continue;
            };
            if budget == 0 {
                self.log(
                    self.now(),
                    format!("{} run ended during the pause", m.label()),
                );
                continue;
            }
            match self.engine.start_budget(k.clone(), &self.probes, m, budget) {
                Ok(id) => self.log(
                    self.now(),
                    format!(
                        "Host #{} {} resumed, {budget} attempts left",
                        id.0,
                        m.label()
                    ),
                ),
                Err(e) => self.log(self.now(), format!("Monitoring not resumed: {e}")),
            }
        }
        self.paused = left;
        self.resuming = !self.paused.is_empty();
        self.revision += 1;
    }
    pub fn paused_count(&self) -> usize {
        self.paused.len()
    }
    pub fn cycle_mode(&mut self) {
        self.mode = self.mode.next();
    }
    pub fn cancel(&mut self) {
        // Stopping during a pause forgets what was paused.
        self.paused.clear();
        self.resuming = false;
        self.engine.cancel();
        if !self.engine.is_empty() {
            let key = self.key().cloned();
            self.note(key, "Cancelling")
        }
    }
    pub fn drain(&mut self) -> bool {
        let mut got = Vec::new();
        // A probe thread sends only while its stop flag is clear, so a queued
        // sample was measured before the cancel and is kept.
        let finished = self.engine.drain(|s| got.push(s));
        let traced = self.drain_trace();
        let changed = traced || !got.is_empty() || !finished.is_empty();
        for s in got {
            self.ingest(s);
        }
        for f in finished {
            if let Some(p) = self.paused.iter_mut().find(|(k, _, _)| k == &f.key) {
                // Stopped by the pause, not by the user: its budget is now
                // final.
                p.2 = Some(f.left);
                self.revision += 1;
                continue;
            }
            let word = match f.end {
                JobEnd::Completed => "Finished",
                JobEnd::Cancelled => "Cancelled",
                JobEnd::Failed => "Probe failed",
            };
            if f.dropped > 0 {
                *self.drops.entry(f.key.clone()).or_default() += f.dropped;
            }
            self.ends.insert(f.key.clone(), f.end);
            self.note(Some(f.key), word);
            self.log(self.now(), format!("Host #{} {}", f.id.0, self.status));
            self.revision += 1;
        }
        if self.resuming {
            self.monitor_resume();
        }
        changed
    }
    /// Take a new read of the host tables and extend each interface's rate
    /// history. An interface that disappeared keeps its history until it
    /// leaves the window; a reset adds a `Reset` entry, never a spike.
    pub fn set_host(&mut self, h: HostFacts) {
        if let Some(old) = &self.host {
            for i in &h.interfaces {
                if let Some(prev) = old.interface(&i.name) {
                    let r = rate((prev, old.at_ms), (i, h.at_ms));
                    let q = self.if_rates.entry(i.name.clone()).or_default();
                    if q.len() >= IF_RATE_KEEP {
                        q.pop_front();
                    }
                    q.push_back((h.at_ms, r));
                }
            }
        }
        let horizon = h.at_ms.saturating_sub(IF_RATE_KEEP as u64 * 10_000);
        self.if_rates
            .retain(|_, q| q.back().is_some_and(|&(t, _)| t >= horizon));
        self.host = Some(h);
        self.revision += 1;
    }
    /// Start the explicit path measurement to `host` with `tracepath`, one
    /// at a time. Never started by itself, never in a replay or preview.
    pub fn trace(&mut self, host: &str) -> Result<(), String> {
        if self.replay.is_some() || self.preview {
            return Err("Path measurement is off in replay and preview".into());
        }
        if self.topo.tracing.is_some() {
            return Err("A path measurement is running".into());
        }
        let args = super::host::tracepath_args(host).ok_or("Invalid target")?;
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (tx, rx) = std::sync::mpsc::channel();
        let flag = stop.clone();
        std::thread::Builder::new()
            .name("network-trace".into())
            .spawn(move || {
                let mut cmd = std::process::Command::new("tracepath");
                cmd.args(&args).env("LC_ALL", "C");
                let out = run_bounded(cmd, std::time::Duration::from_secs(30), &flag);
                let _ = tx.send(trace_result(out.failure_outcome(), &out.text()));
            })
            .map_err(|_| "Cannot start path measurement".to_string())?;
        self.topo.tracing = Some(host.into());
        self.trace_rx = Some(rx);
        self.trace_stop = Some(stop);
        Ok(())
    }
    pub fn cancel_trace(&mut self) {
        if let Some(s) = &self.trace_stop {
            s.store(true, std::sync::atomic::Ordering::Release)
        }
    }
    fn drain_trace(&mut self) -> bool {
        let Some(rx) = &self.trace_rx else {
            return false;
        };
        match rx.try_recv() {
            Ok(r) => {
                let host = self.topo.tracing.take().unwrap_or_default();
                self.topo.trace = Some((host, r));
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => return false,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                let host = self.topo.tracing.take().unwrap_or_default();
                self.topo.trace = Some((host, Err("Path measurement failed".into())));
            }
        }
        self.trace_rx = None;
        self.trace_stop = None;
        self.revision += 1;
        true
    }
    #[cfg(test)]
    pub(crate) fn set_port(&mut self, port: u16) {
        self.store.set_port(self.index, port)
    }
    #[cfg(test)]
    pub(crate) fn jobs(&self) -> usize {
        self.engine.len()
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    /// A span whose anchor never arrives waits in a bounded list, and the
    /// same span sent again replaces its entry instead of adding one.
    #[test]
    fn unanchored_replay_spans_stay_bounded() {
        use crate::network::radio::NetworkAppendix;
        use crate::network::speed::{PhaseCoverage, PhaseSpan, SpeedPhase};
        let span = |i: u64| PhaseSpan {
            phase: SpeedPhase::Download,
            run: crate::network::ProbeRunId(crate::network::SPEED_RUN_BASE + i),
            start_ms: 0,
            end_ms: 10,
            outcome: crate::network::ProbeState::Completed,
            coverage: PhaseCoverage::Complete,
            cancelled: false,
            samples: 1,
        };
        let mut v = NetworkView::default();
        let twice = NetworkAppendix::new(vec![], vec![span(1)]);
        v.replay_frame(1, Some(&twice));
        v.replay_frame(2, Some(&twice));
        assert_eq!(v.pending.len(), 1, "no duplicate");
        for i in 0..200 {
            v.replay_frame(
                3 + i,
                Some(&NetworkAppendix::new(vec![], vec![span(10 + i)])),
            );
        }
        assert_eq!(v.pending.len(), PENDING_SPANS);
        assert_eq!(v.phase_spans().count(), 0);
    }

    /// Samples a run could not deliver show on the Diagnostics inspector as
    /// a local figure, apart from the loss line.
    #[test]
    fn undelivered_samples_reach_diagnostics() {
        let mut a = crate::app::App::new(
            crate::theme::by_name("dark"),
            crate::theme::GraphStyle::Braille,
            crate::app::View::Full,
            100,
            2000,
        );
        a.select_tab(crate::app::Tab::Network);
        a.net.classic = false;
        a.net.target("192.0.2.10").unwrap();
        let k = a.net.key().unwrap().clone();
        a.net.drops.insert(k, 3);
        assert_eq!(a.net.local_drops(), 3);
        a.net.page = 5;
        let f = crate::ui::render_to_string(&a, 160, 45);
        assert!(
            f.contains("not delivered 3 (local queue, not the network)"),
            "{f}"
        );
    }
    use std::time::{Duration, Instant};
    #[test]
    fn net_ui_pin_and_history() {
        let mut n = NetworkView::default();
        n.target("test.local").unwrap();
        let target = n.key().unwrap().target.clone();
        let sample = |seq: u32| {
            NetworkSample::new(
                ProbeRunId(1),
                seq,
                target.clone(),
                None,
                ProbeKind::Icmp,
                MeasureSource::Replay,
                MeasurePhase::Standalone,
                seq as u64 * 1000,
                0,
                ProbeOutcome::Success,
                Some(seq as f64),
            )
        };
        for i in [1, 3, 2, 3] {
            n.ingest(sample(i));
        }
        assert_eq!(n.rows().len(), 3);
        n.step(-1);
        n.ingest(sample(4));
        assert_eq!(n.selected().unwrap().seq, 2);
        assert_eq!(n.stats().max_ms, Some(3.));
        n.live();
        assert_eq!(n.stats().max_ms, Some(4.));
        for i in 5..=10000 {
            n.ingest(sample(i));
        }
        assert_eq!(n.rows().len(), HISTORY);
        n.replay_frame(10000, None);
        n.start();
        assert_eq!(n.active().count(), 0);
    }
    #[test]
    fn net_ui_manual_tcp_cancel() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let mut n = NetworkView::default();
        n.target("127.0.0.1").unwrap();
        n.cycle(true);
        n.set_port(listener.local_addr().unwrap().port());
        n.start();
        n.start();
        assert_eq!(n.active().count(), 1);
        let t = Instant::now();
        while n.rows().is_empty() && t.elapsed() < Duration::from_secs(3) {
            n.drain();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(n.selected().unwrap().outcome, ProbeOutcome::Success);
        n.cancel();
        while n.jobs() > 0 && t.elapsed() < Duration::from_secs(4) {
            n.drain();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(n.status, "Cancelled");
        assert_eq!(n.rows().len(), 1);
    }

    #[test]
    fn net_ui_cancel_keeps_a_sample_sent_before_it() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let mut n = NetworkView::default();
        n.target("127.0.0.1").unwrap();
        n.cycle(true);
        n.set_port(listener.local_addr().unwrap().port());
        n.start();
        std::thread::sleep(Duration::from_millis(500));
        n.cancel();
        let t = Instant::now();
        while n.jobs() > 0 && t.elapsed() < Duration::from_secs(4) {
            n.drain();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(n.status, "Cancelled");
        assert_eq!(n.rows().len(), 1);
    }
    #[test]
    fn network_page_maps_every_index() {
        for (i, p) in NetworkPage::ALL.iter().enumerate() {
            assert_eq!(p.index(), i);
            assert_eq!(NetworkPage::page_at(i), Some(*p));
            assert_eq!(p.title(), PAGES[i]);
        }
        assert_eq!(NetworkPage::page_at(PAGES.len()), None);
        let n = NetworkView {
            page: PAGES.len(),
            ..Default::default()
        };
        assert_eq!(n.page_kind(), None);
    }

    #[test]
    fn a_speed_test_pause_is_not_loss_and_resumes_in_a_new_run() {
        let mut n = NetworkView::default();
        n.target("127.0.0.1").unwrap();
        n.cycle(true);
        // A closed loopback port: refused at once, nothing leaves the host.
        n.set_port(1);
        n.cycle_mode();
        n.cycle_mode();
        assert_eq!(n.mode, MeasureMode::Continuous);
        n.start();
        assert_eq!(n.lifecycle(), MeasureLifecycle::Monitoring);
        let t = Instant::now();
        while n.rows().is_empty() && t.elapsed() < Duration::from_secs(3) {
            n.drain();
            std::thread::sleep(Duration::from_millis(5));
        }
        let first = n.rows()[0].run;
        n.monitor_pause();
        while n.jobs() > 0 && t.elapsed() < Duration::from_secs(6) {
            n.drain();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(n.lifecycle(), MeasureLifecycle::Paused);
        let stats = n.stats();
        assert_eq!(stats.no_reply, 0, "a pause adds no lost attempt");
        n.monitor_resume();
        assert_eq!(n.lifecycle(), MeasureLifecycle::Monitoring);
        while n.rows().last().map(|s| s.run) == Some(first) && t.elapsed() < Duration::from_secs(9)
        {
            n.drain();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_ne!(
            n.rows().last().unwrap().run,
            first,
            "a new run: no line crosses the pause"
        );
        // Stopping during a pause forgets the paused job.
        n.monitor_pause();
        n.cancel();
        while n.jobs() > 0 && t.elapsed() < Duration::from_secs(12) {
            n.drain();
            std::thread::sleep(Duration::from_millis(5));
        }
        n.monitor_resume();
        assert_eq!(n.jobs(), 0);
        assert_eq!(n.paused_count(), 0);
    }

    fn appendix_of(host: &str, seqs: std::ops::RangeInclusive<u32>) -> NetworkAppendix {
        let target = ProbeTarget {
            kind: TargetKind::User,
            host: host.into(),
            port: None,
        };
        NetworkAppendix::new(
            seqs.map(|i| {
                NetworkSample::new(
                    ProbeRunId(1),
                    i,
                    target.clone(),
                    None,
                    ProbeKind::Icmp,
                    MeasureSource::Replay,
                    MeasurePhase::Standalone,
                    1_000_000 + u64::from(i) * 1000,
                    0,
                    ProbeOutcome::Success,
                    Some(10.0),
                )
            })
            .collect(),
            Vec::new(),
        )
    }

    #[test]
    fn empty_delta_frames_keep_the_recorded_state() {
        let mut v = NetworkView::default();
        v.replay_frame(1, Some(&appendix_of("192.0.2.1", 1..=3)));
        v.replay_frame(2, None);
        v.replay_frame(3, None);
        assert_eq!(v.replay_data(), "recorded");
        assert_eq!(v.all_samples().count(), 3);
        // A legacy file never carried an appendix.
        let mut legacy = NetworkView::default();
        legacy.replay_frame(1, None);
        legacy.replay_frame(2, None);
        assert_eq!(legacy.replay_data(), "not recorded");
        // Data arriving after empty frames.
        legacy.replay_frame(3, Some(&appendix_of("192.0.2.1", 1..=1)));
        assert_eq!(legacy.replay_data(), "recorded");
        // Truncation sticks.
        let mut cut = appendix_of("192.0.2.1", 4..=5);
        cut.truncated = true;
        v.replay_frame(4, Some(&cut));
        v.replay_frame(5, Some(&appendix_of("192.0.2.1", 6..=6)));
        assert_eq!(v.replay_data(), "recorded truncated");
    }

    #[test]
    fn header_status_never_contradicts_the_rows() {
        let mut v = NetworkView::default();
        v.target("192.0.2.1").unwrap();
        assert_eq!(v.status_of_selection(), "No samples");
        v.replay_frame(1, Some(&appendix_of("192.0.2.1", 1..=60)));
        v.target("192.0.2.1").unwrap();
        assert_eq!(v.status_of_selection(), "60 samples");
        v.target("192.0.2.2").unwrap();
        assert_eq!(
            v.status_of_selection(),
            "No samples",
            "another target has none"
        );
    }

    /// Repeated equal outcomes fold into one activity line with the first
    /// and last time and the count; a lifecycle line keeps the runs apart;
    /// every attempt stays in the store.
    #[test]
    fn repeated_timeouts_fold_into_one_line() {
        let mut v = NetworkView::default();
        v.target("192.0.2.1").unwrap();
        let mut samples = appendix_of("192.0.2.1", 1..=18).samples;
        for s in samples.iter_mut() {
            s.kind = ProbeKind::Tcp;
            s.target.port = Some(443);
            s.outcome = ProbeOutcome::Timeout;
            s.rtt_ms = None;
        }
        let last = samples.pop().unwrap();
        for s in samples {
            v.ingest(s);
        }
        v.log(v.now(), "Host #1 Cancelled".into());
        v.ingest(last);
        let log: Vec<&String> = v.events.iter().collect();
        assert_eq!(log.len(), 3, "{log:#?}");
        assert!(log[0].ends_with(":443 x 17"), "{}", log[0]);
        assert!(log[0].contains("TCP timeout 192.0.2.1:443"), "{}", log[0]);
        assert!(
            log[0].split("  ").next().unwrap().contains('-'),
            "first-last: {}",
            log[0]
        );
        assert!(log[1].ends_with("Host #1 Cancelled"), "{}", log[1]);
        assert!(!log[2].contains(" x "), "{}", log[2]);
        assert_eq!(v.all_samples().count(), 18, "every attempt is kept");
    }

    #[test]
    fn network_text_has_no_debug_names() {
        for o in ProbeOutcome::ALL {
            for kind in [ProbeKind::Icmp, ProbeKind::Tcp] {
                let mut v = NetworkView::default();
                v.target("192.0.2.1").unwrap();
                let mut s = appendix_of("192.0.2.1", 1..=1).samples.remove(0);
                s.kind = kind;
                s.outcome = o;
                s.rtt_ms = (o == ProbeOutcome::Success).then_some(1.0);
                v.ingest(s);
                let log = v.events.iter().cloned().collect::<Vec<_>>().join("\n");
                for word in [format!("{o:?}"), format!("{kind:?}")] {
                    // A Debug name is only a problem where it differs from
                    // the words a person reads.
                    if word.chars().any(|c| c.is_ascii_uppercase())
                        && word.chars().skip(1).any(|c| c.is_ascii_uppercase())
                        || word == "Icmp"
                        || word == "Tcp"
                    {
                        assert!(!log.contains(&word), "{word} in {log}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_periodic_pause_resumes_with_what_was_left() {
        let mut n = NetworkView::default();
        n.target("127.0.0.1").unwrap();
        n.cycle(true);
        // A closed loopback port: refused at once, nothing leaves the host.
        n.set_port(1);
        n.cycle_mode();
        assert_eq!(n.mode, MeasureMode::Periodic);
        n.start();
        let t = Instant::now();
        while n.rows().is_empty() && t.elapsed() < Duration::from_secs(3) {
            n.drain();
            std::thread::sleep(Duration::from_millis(5));
        }
        // The first attempt is in; the next waits out the 300 s interval.
        n.monitor_pause();
        while n.jobs() > 0 && t.elapsed() < Duration::from_secs(6) {
            n.drain();
            std::thread::sleep(Duration::from_millis(5));
        }
        n.monitor_resume();
        let log = n.events.iter().cloned().collect::<Vec<_>>().join("\n");
        assert!(
            log.contains(&format!(
                "periodic resumed, {} attempts left",
                crate::network::engine::PERIODIC_ATTEMPTS - 1
            )),
            "{log}"
        );
        n.cancel();
        while n.jobs() > 0 && t.elapsed() < Duration::from_secs(10) {
            n.drain();
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn lifecycle_follows_the_selected_target() {
        let mut n = NetworkView::default();
        assert_eq!(n.lifecycle(), MeasureLifecycle::Ready);
        n.target("127.0.0.1").unwrap();
        assert_eq!(n.lifecycle(), MeasureLifecycle::Ready);
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        n.cycle(true);
        n.set_port(listener.local_addr().unwrap().port());
        n.start();
        assert_eq!(n.lifecycle(), MeasureLifecycle::Measuring);
        assert!(n.lifecycle().is_live());
        let t = Instant::now();
        while n.rows().is_empty() && t.elapsed() < Duration::from_secs(3) {
            n.drain();
            std::thread::sleep(Duration::from_millis(5));
        }
        n.step(0);
        assert_eq!(n.lifecycle(), MeasureLifecycle::Historical);
        assert!(!n.lifecycle().is_live());
        n.live();
        n.cancel();
        while n.jobs() > 0 && t.elapsed() < Duration::from_secs(6) {
            n.drain();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(n.lifecycle(), MeasureLifecycle::Cancelled);
        // A finished run and a failed one, recorded as the engine reports them.
        let key = n.key().cloned().unwrap();
        n.ends.insert(key.clone(), JobEnd::Completed);
        assert_eq!(n.lifecycle(), MeasureLifecycle::Completed);
        n.ends.insert(key, JobEnd::Failed);
        assert_eq!(n.lifecycle(), MeasureLifecycle::Failed);
        n.replay_frame(1, None);
        assert_eq!(n.lifecycle(), MeasureLifecycle::Replay);
        assert!(!n.lifecycle().is_live());
    }
}
