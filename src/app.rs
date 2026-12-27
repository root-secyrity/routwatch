//! Application state for the TUI. Pure data + transitions: no I/O here, so a
//! test can build an `App` from a fixture and render it.

use crate::align::{align_engine, same_cell, AlignSample, AlignView, Direction};
use crate::config::BandPreset;
use crate::headless::{Phase, PhaseState};
use crate::model::{Client, DeviceExtras, SmsMessage, Snapshot};
use crate::router::bands;
use crate::theme::{GraphStyle, Theme};
use crate::worker::{PingOutcome, SpeedRun};
use crate::write::{parse_dns_pair, WriteIntent, WriteState};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Samples kept per series. The dashboard and the signal graphs draw a fixed
/// 240-second window, and the poll interval can be as short as 500 ms, so the
/// store has to hold 480 samples to cover that window at the finest interval
/// instead of declaring a window it cannot fill: 5 series x 480 x 8 B = 19.2 KB.
pub const HISTORY: usize = 480;

/// The time window every plot on the dashboard draws, in seconds. One window
/// for the whole screen: the cell granularity adapts, the window never does.
pub const WINDOW_SECS: u64 = 240;
/// The confirmed Align edges a session keeps; older ones fall off the front.
const ALIGN_EVENTS: usize = 64;

/// The Bands write log keeps this many settled operations in memory. It is a
/// session record, not a file: nothing is written to disk and a restart forgets
/// it, which is why the panel says "session only".
pub const BAND_LOG_CAP: usize = 32;

/// How long the status bar keeps offering the revert after a band write lands.
/// A radio that restarts takes a while to show the damage, so the offer outlives
/// the banner: the countdown writes nothing when it ends.
pub const WATCH_SECS: u64 = 180;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Dashboard,
    Bands,
    Traffic,
    Network,
    Clients,
    Sms,
    Device,
    Dns,
    /// The signal-gauge dashboard, reachable as a tab (9) and as the `gauges` view.
    Signal,
    /// The alignment tab: a 15 s SINR average, its direction and the session peak.
    Align,
}

impl Tab {
    pub const ALL: [Tab; 10] = [
        Tab::Dashboard,
        Tab::Bands,
        Tab::Traffic,
        Tab::Network,
        Tab::Clients,
        Tab::Sms,
        Tab::Device,
        Tab::Dns,
        Tab::Signal,
        Tab::Align,
    ];

    pub fn title(&self) -> &'static str {
        match self {
            Tab::Dashboard => "Dashboard",
            Tab::Bands => "Bands",
            Tab::Traffic => "Traffic",
            Tab::Network => "Network",
            Tab::Clients => "Clients",
            Tab::Sms => "SMS",
            Tab::Device => "Device",
            Tab::Dns => "DNS",
            Tab::Signal => "Signal",
            Tab::Align => "Align",
        }
    }

    /// Short label for narrow terminals, where the full titles do not fit.
    pub fn short(&self) -> &'static str {
        match self {
            Tab::Dashboard => "Dash",
            Tab::Bands => "Bands",
            Tab::Traffic => "Traf",
            Tab::Network => "Net",
            Tab::Clients => "Cli",
            Tab::Sms => "SMS",
            Tab::Device => "Dev",
            Tab::Dns => "DNS",
            Tab::Signal => "Sig",
            Tab::Align => "Align",
        }
    }

    /// The keys that belong to this section, drawn in the status bar so every
    /// tab says what it accepts without a help overlay.
    pub fn hints(&self) -> &'static str {
        crate::keys::tab_hints(*self)
    }

    /// The keys the read-only radio details accept, drawn in place of the
    /// tab's own while the overlay holds the keys.
    pub const RADIO_DETAILS_HINTS: &'static str =
        "d or Esc close · j/k scroll · Tab or digit switch";

    /// The digit that reaches this tab: 1..9 for the first nine, 0 for the
    /// tenth. The bar prints it, so the label and the key never disagree.
    pub fn key(&self) -> char {
        match self.index() {
            0..=8 => (b'1' + self.index() as u8) as char,
            _ => '0',
        }
    }

    pub fn from_key(c: char) -> Option<Tab> {
        match c {
            '1'..='9' => Some(Tab::from_index((c as u8 - b'1') as usize)),
            '0' if Tab::ALL.len() > 9 => Some(Tab::from_index(9)),
            _ => None,
        }
    }

    pub fn index(&self) -> usize {
        Tab::ALL.iter().position(|t| t == self).unwrap_or(0)
    }

    pub fn from_index(i: usize) -> Tab {
        Tab::ALL[i.min(Tab::ALL.len() - 1)]
    }

    pub fn next(&self) -> Tab {
        Tab::from_index((self.index() + 1) % Tab::ALL.len())
    }

    pub fn prev(&self) -> Tab {
        Tab::from_index((self.index() + Tab::ALL.len() - 1) % Tab::ALL.len())
    }

    /// Parse the plan's `--tab` spellings.
    pub fn parse(s: &str) -> Option<Tab> {
        Tab::ALL.iter().copied().find(|t| {
            t.title().eq_ignore_ascii_case(s) || t.title().to_lowercase() == s.to_ascii_lowercase()
        })
    }
}

/// The sections of the help screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HelpPart {
    /// What the page in view answers and its keys.
    Page,
    /// What each figure and state means, with its value now.
    Metrics,
    /// Every key, grouped by where it answers.
    Keys,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    Full,
    /// Signal dashboard: radial gauges + speed + network strip + graphs.
    Gauges,
    Lite,
    Dense,
}

impl View {
    /// Every view `v` cycles through, in that order: what `--view` offers and
    /// what its usage error lists.
    pub const ALL: [View; 4] = [View::Full, View::Gauges, View::Lite, View::Dense];

    pub fn name(&self) -> &'static str {
        match self {
            View::Full => "full",
            View::Gauges => "gauges",
            View::Lite => "lite",
            View::Dense => "dense",
        }
    }

    pub fn next(&self) -> View {
        match self {
            View::Full => View::Gauges,
            View::Gauges => View::Lite,
            View::Lite => View::Dense,
            View::Dense => View::Full,
        }
    }

    pub fn parse(s: &str) -> Option<View> {
        match s.to_ascii_lowercase().as_str() {
            "full" => Some(View::Full),
            "gauges" | "gauge" => Some(View::Gauges),
            "lite" => Some(View::Lite),
            "dense" => Some(View::Dense),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionState {
    Connecting,
    Live,
    /// After a verified write: the link drop is expected, not an error.
    Restarting,
    Recovering {
        attempt: u8,
        wait_s: u64,
    },
    Disconnected(String),
}

impl SessionState {
    pub fn label(&self) -> String {
        match self {
            SessionState::Connecting => "connecting".into(),
            SessionState::Live => "live".into(),
            SessionState::Restarting => "restarting - waiting for the router to stabilize…".into(),
            SessionState::Recovering { attempt, wait_s } => {
                format!("waiting for router to stabilize… #{attempt} in {wait_s}s")
            }
            SessionState::Disconnected(e) => format!("disconnected: {e}"),
        }
    }

    /// The same state in a header slot: the full label is a sentence
    /// (`restarting - waiting for the router to stabilize…`, 49 columns) and
    /// would push the PLMN out of a normal terminal.
    pub fn short(&self) -> String {
        match self {
            SessionState::Connecting => "connecting".into(),
            SessionState::Live => "live".into(),
            SessionState::Restarting => "restarting".into(),
            SessionState::Recovering { attempt, wait_s } => {
                format!("recovering #{attempt} {wait_s}s")
            }
            SessionState::Disconnected(_) => "disconnected".into(),
        }
    }
}

/// What a preset row does when the user applies it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DnsPreset {
    /// Hand DNS back to the DHCP server (DnsStatus=1).
    Automatic,
    /// A fixed pair, applied after confirmation.
    Servers(&'static str, &'static str),
    /// Open the text prompt so the user can type any two IPv4 servers.
    Custom,
}

/// Ready-made rows so changing DNS does not require typing addresses - plus a
/// Custom row that opens the prompt, so nothing is unreachable from the tab.
pub const DNS_PRESETS: &[(&str, DnsPreset)] = &[
    ("Automatic (DHCP)", DnsPreset::Automatic),
    ("Cloudflare", DnsPreset::Servers("1.1.1.1", "1.0.0.1")),
    ("Google", DnsPreset::Servers("8.8.8.8", "8.8.4.4")),
    ("Quad9", DnsPreset::Servers("9.9.9.9", "149.112.112.112")),
    (
        "AdGuard",
        DnsPreset::Servers("94.140.14.14", "94.140.15.15"),
    ),
    ("Custom… (type your own)", DnsPreset::Custom),
];

/// Which signal panel the device's own data justifies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignalPanel {
    /// 4G readings present: four dBm gauges.
    LteGauges,
    /// NR per-field metrics present (not this firmware): full 5G gauges.
    NrGauges,
    /// ENDC/NR bars but no NR metrics: show bars, say dBm is unavailable.
    NrBars,
}

/// Pure rule, unit-tested: never invent 5G values the firmware did not send.
///
/// One real NR reading is enough for the gauge panel. A firmware that fills
/// only `nrearfcn` or the bandwidths keeps the bars panel, which now names the
/// fields it did get instead of dropping them.
pub fn resolve_signal_panel(snap: Option<&Snapshot>) -> SignalPanel {
    let Some(s) = snap else {
        return SignalPanel::LteGauges;
    };
    let has_nr_reading = s.signal.nr.as_ref().is_some_and(|n| n.has_reading());
    if has_nr_reading {
        return SignalPanel::NrGauges;
    }
    if s.connection.endc || s.connection.nr_bars > 0 {
        return SignalPanel::NrBars;
    }
    SignalPanel::LteGauges
}

/// What happened when the user pressed `s` in the Bands tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PresetSaved {
    Saved(BandPreset),
    Duplicate(usize),
    Empty,
}

/// One align read from a snapshot's signal block: its PCI, its downlink
/// carrier and its band number, so the engine keys a cell the way the catalog
/// does.
pub(crate) fn align_sample(signal: &crate::model::Signal, at_ms: u64, sinr_db: f64) -> AlignSample {
    let (earfcn_dl, _) = signal
        .earfcn
        .as_deref()
        .map(crate::signal_history::parse_earfcn)
        .unwrap_or((None, None));
    AlignSample {
        at_ms,
        sinr_db,
        pci: signal.pci,
        earfcn_dl,
        band: signal.band.as_deref().and_then(crate::align::band_number),
    }
}

/// The alignment view, kept between frames. The key counts the changes made to
/// the sample ring, not the frame time and not a tier stamp (a replay sets no
/// stamp): the loop redraws far more often than the radio is read, so a redraw
/// of the same ring reuses the view instead of averaging again.
#[derive(Debug, Default)]
pub struct AlignCache {
    key: Option<u64>,
    view: Option<AlignView>,
    /// Builds since boot, and the frames that reused one. Read by the tests.
    pub rebuilds: usize,
    pub hits: usize,
}

impl AlignCache {
    fn get_or_build(
        &mut self,
        key: u64,
        samples: &VecDeque<AlignSample>,
        now_ms: u64,
    ) -> &AlignView {
        if self.key != Some(key) || self.view.is_none() {
            // A ring is two slices; the engine takes one, and a build happens
            // once per radio read, not once per frame.
            let flat: Vec<AlignSample> = samples.iter().copied().collect();
            self.view = Some(align_engine(&flat, now_ms));
            self.key = Some(key);
            self.rebuilds += 1;
        } else {
            self.hits += 1;
        }
        self.view.as_ref().expect("built just above")
    }
}

/// The client rows in display order, kept between frames. A frame reuses the
/// order unless the snapshot or the sort key moved, so the same rows cost one
/// cheap pass instead of a sort per row drawn.
#[derive(Debug, Default)]
pub struct DerivedCache {
    key: Option<(u64, SortKey)>,
    order: Vec<usize>,
    /// Frames that found the order already computed. Read by the tests.
    pub hits: usize,
    /// Times the order had to be computed since boot. Read by the tests.
    pub rebuilds: usize,
}

impl DerivedCache {
    fn ensure(&mut self, clients: &[Client], sort: SortKey) -> &[usize] {
        let fp = client_fp(clients);
        if matches!(self.key, Some((k, s)) if k == fp && s == sort) {
            self.hits += 1;
            return &self.order;
        }
        let mut order: Vec<usize> = (0..clients.len()).collect();
        match sort {
            SortKey::Name => order.sort_by_cached_key(|&i| {
                let name = clients[i].name.clone().unwrap_or_default().to_lowercase();
                // unnamed hosts sort last: they are the least useful rows
                (name.is_empty(), name)
            }),
            SortKey::Ip => order.sort_by_key(|&i| ip_key(clients[i].ip.as_deref().unwrap_or(""))),
            SortKey::Band => order.sort_by_key(|&i| clients[i].freq.clone().unwrap_or_default()),
            SortKey::Time => order.sort_by_key(|&i| std::cmp::Reverse(clients[i].associated_secs)),
        }
        self.order = order;
        self.key = Some((fp, sort));
        self.rebuilds += 1;
        &self.order
    }
}

/// What the order depends on: the rows themselves, not just how many there are.
/// Every field the sort reads is in here, so a changed row cannot hide behind a
/// matching length.
fn client_fp(clients: &[Client]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    clients.len().hash(&mut h);
    for c in clients {
        c.name.hash(&mut h);
        c.ip.hash(&mut h);
        c.freq.hash(&mut h);
        c.associated_secs.hash(&mut h);
    }
    h.finish()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortKey {
    Name,
    Ip,
    Band,
    Time,
}

/// Which clients the dashboard table shows. The radio section draws one band at
/// a time, so the same filter narrows the client rows under it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DashFilter {
    All,
    Only5,
    Only24,
}

impl DashFilter {
    pub fn next(&self) -> DashFilter {
        match self {
            DashFilter::All => DashFilter::Only5,
            DashFilter::Only5 => DashFilter::Only24,
            DashFilter::Only24 => DashFilter::All,
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            DashFilter::All => "all",
            DashFilter::Only5 => "5G",
            DashFilter::Only24 => "2.4G",
        }
    }

    pub fn matches(&self, client: &Client) -> bool {
        match self {
            DashFilter::All => true,
            DashFilter::Only5 => wifi_band(client.freq.as_deref()) == WifiBand::Ghz5,
            DashFilter::Only24 => wifi_band(client.freq.as_deref()) == WifiBand::Ghz24,
        }
    }
}

/// The band a Wi-Fi client was reported on, the one classification the
/// header counts, the filters and the band column share, so a client the
/// summary counts as 2.4 GHz is one the 2.4 GHz filter finds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WifiBand {
    Ghz24,
    Ghz5,
    /// A frequency the firmware sent that is neither band, such as 6 GHz.
    Other,
    /// No frequency sent, or an empty one.
    Unknown,
}

/// `freq` as the firmware wrote it: `"5GHz"` and `"2.4GHz"` on some builds,
/// a bare MHz figure such as `"5180"` or `"2437"` on others, so a number
/// from 1000 up is read as MHz and a smaller one as GHz.
pub fn wifi_band(freq: Option<&str>) -> WifiBand {
    let text = freq.map(str::trim).unwrap_or_default();
    let number: String = text
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    let Ok(value) = number.parse::<f64>() else {
        return if text.is_empty() {
            WifiBand::Unknown
        } else {
            WifiBand::Other
        };
    };
    let ghz = if value >= 1000.0 {
        value / 1000.0
    } else {
        value
    };
    if (2.3..2.6).contains(&ghz) {
        WifiBand::Ghz24
    } else if (4.9..5.925).contains(&ghz) {
        WifiBand::Ghz5
    } else {
        WifiBand::Other
    }
}

/// Which rows the Clients list shows. `f` cycles it; the search narrows
/// whatever the filter leaves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClientFilter {
    All,
    Wifi,
    Cable,
    Only5,
    Only24,
}

impl ClientFilter {
    pub fn next(self) -> ClientFilter {
        match self {
            ClientFilter::All => ClientFilter::Wifi,
            ClientFilter::Wifi => ClientFilter::Cable,
            ClientFilter::Cable => ClientFilter::Only5,
            ClientFilter::Only5 => ClientFilter::Only24,
            ClientFilter::Only24 => ClientFilter::All,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            ClientFilter::All => "all",
            ClientFilter::Wifi => "Wi-Fi",
            ClientFilter::Cable => "LAN",
            ClientFilter::Only5 => "5G",
            ClientFilter::Only24 => "2.4G",
        }
    }
}

/// How many read times the Device tab keeps: four minutes of radio reads at
/// the one second refresh, and every slower read among them.
pub const READ_RING_CAP: usize = 240;

/// The time each answered read took, newest last, with the tier it read
/// (`None` for a full collect). Bounded: the oldest entry leaves first. A
/// failed read has no entry, because the worker does not say which tier a
/// failure belonged to.
#[derive(Debug, Clone, Default)]
pub struct ReadRing {
    entries: VecDeque<(Option<crate::worker::Tier>, u32)>,
    answered: u64,
}

impl ReadRing {
    pub fn push(&mut self, tier: Option<crate::worker::Tier>, ms: u128) {
        if self.entries.len() == READ_RING_CAP {
            self.entries.pop_front();
        }
        self.entries
            .push_back((tier, u32::try_from(ms).unwrap_or(u32::MAX)));
        self.answered = self.answered.saturating_add(1);
    }

    /// The kept read times of one tier, or of every read for `None`.
    pub fn read_durations(&self, tier: Option<crate::worker::Tier>) -> Vec<u32> {
        self.entries
            .iter()
            .filter(|(t, _)| tier.is_none() || *t == tier)
            .map(|(_, ms)| *ms)
            .collect()
    }

    /// Entries kept now; never above `READ_RING_CAP`.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Every answered read this run, including the ones the ring dropped.
    pub fn answered(&self) -> u64 {
        self.answered
    }
}

/// A device counts as gone after this many client reads in a row that did
/// not list it: one failed or empty read is not a disconnection.
pub const CLIENT_GONE_AFTER: u8 = 2;
/// Devices this run remembers; the oldest gone ones leave first.
pub const CLIENT_SEEN_CAP: usize = 256;
/// Presence and identity changes kept for the ACTIVITY panel.
pub const CLIENT_EVENTS_CAP: usize = 64;

/// What this run has seen of one device, keyed by its MAC. Memory only: the
/// router sends no history, so none outlives the app.
#[derive(Debug, Clone, Default)]
pub struct ClientSeen {
    pub name: Option<String>,
    pub ip: Option<String>,
    pub wired: bool,
    /// Snapshot time of the first and the latest read that listed it.
    pub first_at: u64,
    pub last_at: u64,
    /// One bit per client read since it was first listed, newest in bit 0:
    /// set when that read listed the device.
    pub marks: u128,
    /// Same layout as `marks`: set when that read of the device's list
    /// failed or was refused, so the read says nothing about the device.
    pub unknown: u128,
    /// Client reads since it was first listed, how many listed it, how many
    /// answered without it, and how many could not tell.
    pub reads: u32,
    pub listed: u32,
    pub absent: u32,
    pub unknown_reads: u32,
    /// Reads in a row that did not list it.
    pub missed: u8,
    pub gone: bool,
    /// IP changes this run saw.
    pub changes: u32,
}

/// One change the client reads showed, for the ACTIVITY panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientEvent {
    pub at: u64,
    pub kind: &'static str,
    pub key: Option<String>,
    pub text: String,
}

/// The identity a MAC gives across both host documents: trimmed and in
/// lower case, `None` when the firmware sent none.
pub fn mac_key(mac: Option<&str>) -> Option<String> {
    mac.map(str::trim)
        .filter(|m| !m.is_empty())
        .map(str::to_ascii_lowercase)
}

impl SortKey {
    pub fn next(&self) -> SortKey {
        match self {
            SortKey::Name => SortKey::Ip,
            SortKey::Ip => SortKey::Band,
            SortKey::Band => SortKey::Time,
            SortKey::Time => SortKey::Name,
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            SortKey::Name => "name",
            SortKey::Ip => "ip",
            SortKey::Band => "band",
            SortKey::Time => "time",
        }
    }
}

/// The hosts `App::ping_hosts` keeps.
pub const PING_HOSTS: usize = 4;

/// A one-line text prompt. A kind no key opens stays, because the published
/// crate exposes this enum.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputKind {
    /// A probe host typed alone. No key opens it: the run form on `u` asks
    /// for the host with its protocol and mode.
    Target,
    /// No key opens it: `p` opens the ping form.
    PingHost,
    Dns,
    /// The name the DNS measurement asks for. No key opens it: `n` opens the
    /// DNS form.
    DnsTestName,
    /// Type the word that unlocks the restart. Never a keystroke.
    RestartConfirm,
    /// Narrow the Clients list by name, IP or MAC.
    ClientSearch,
    /// Search the open help. The text lives in the field alone: it closes
    /// with the field and is never logged.
    HelpSearch,
    /// Search the open list; Enter keeps it while the list is open.
    ListSearch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogLevel {
    Info,
    Warn,
    Error,
}

#[derive(Debug, Clone)]
pub struct LogEntry {
    /// Seconds since the app started - no clock dependency, still ordered.
    pub at: u64,
    pub level: LogLevel,
    pub msg: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Input {
    pub kind: InputKind,
    pub label: &'static str,
    pub value: String,
}

/// What the last settled apply did, for the `last` row. Session only: a restart
/// loses it, which is honest because the router keeps the change, not the story.
#[derive(Debug, Clone)]
pub struct LastApply {
    pub bands: Vec<u8>,
    pub mode: String,
    /// Display text: `verified` or `verified · router 100006`. Derived once, at
    /// settle time, so the render does not parse English.
    pub verdict: String,
    pub at: Instant,
}

/// One settled band operation, kept for the Bands log panel. `verdict` is the
/// text the write layer produced, so the render shows the same words the header
/// banner used instead of parsing English.
#[derive(Debug, Clone)]
pub struct BandLog {
    pub at: Instant,
    pub what: String,
    pub verdict: String,
    pub ok: bool,
}

/// Rows a page holds. Re-exported so the reader and the request body cannot
/// drift: the number is the firmware's `ReadCount`, not a second opinion.
pub use crate::router::client::SMS_PAGE;

/// What the SMS tab holds between frames. Everything here is the reader's own
/// state; the messages themselves live in `extras.sms_inbox`.
#[derive(Debug, Clone, Default)]
pub struct SmsState {
    /// Row the reader is on, within the current page.
    pub cursor: usize,
    /// Message indices marked for a bulk operation.
    pub selected: std::collections::BTreeSet<String>,
    /// Index of the message whose body is open in the lower pane. Opening is a
    /// read: nothing is written and nothing is marked read.
    pub open: Option<String>,
    /// Rows scrolled inside the open body.
    pub scroll: u16,
    /// 1-based page requested from the firmware.
    pub page: u32,
    /// Inbox total as the device answered it (sms-count), so paging and the
    /// range label do not depend on the snapshot's counters being current.
    pub total: Option<u32>,
    /// Set when the firmware refused delete or set-read: the keys stay off and
    /// the bar says why, because a refusal is not a retry.
    pub blocked: Option<String>,
    /// Last outcome line for this tab, memory only.
    pub notice: Option<String>,
    /// The question on screen, waiting for `y`.
    pub confirm: Option<SmsPlan>,
    /// A delete or mark-read is in flight; the keys wait for its report.
    pub busy: bool,
}

impl SmsState {
    pub fn page_or_one(&self) -> u32 {
        if self.page == 0 {
            1
        } else {
            self.page
        }
    }
}

/// A committed operation, held only until the user confirms it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SmsPlan {
    pub op: crate::write::SmsOp,
    pub indices: Vec<String>,
}

impl SmsPlan {
    pub fn label(&self) -> String {
        let verb = match self.op {
            crate::write::SmsOp::Delete => "delete",
            crate::write::SmsOp::MarkRead => "mark read",
        };
        if self.indices.len() == 1 {
            format!("{verb} 1 message (index {})", self.indices[0])
        } else {
            format!("{verb} {} messages", self.indices.len())
        }
    }
}

/// What the device carried before a pending apply, whole. Captured at the
/// confirmation, because the snapshot that supplied it is replaced by the next
/// poll long before the verdict arrives.
#[derive(Debug, Clone, Default)]
pub struct UndoPoint {
    pub net_mode: String,
    pub bands: Vec<u8>,
    pub mask: String,
    pub option: Option<String>,
}

/// One direction of the speed test as every page reads it
/// ([`App::speed_figure`]). Rates are Mbit/s.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum SpeedFigure {
    /// Nothing measured for this direction.
    None,
    /// Its transfer is running: the last interval and the running average.
    Live { now: Option<f64>, avg: Option<f64> },
    /// Its transfer ended inside the running run: the sampled average.
    Run { avg: Option<f64> },
    /// The run is over: the transfer's own result (its bytes over its
    /// window), the sampled average beside it, partial when the run was cut.
    Result {
        mbps: f64,
        sampled: Option<f64>,
        partial: bool,
    },
    /// The run failed with no result: what was sampled before it stopped.
    Stopped { avg: Option<f64>, how: &'static str },
    /// No run in this session: the newest saved test.
    Saved { mbps: f64 },
}

pub struct App {
    pub tab: Tab,
    pub view: View,
    /// Where `l` returns to: Lite is a detour, not a destination.
    pub view_before_lite: View,
    pub theme: Theme,
    pub graph: GraphStyle,
    pub snap: Option<Snapshot>,
    pub history_dl: VecDeque<f64>,
    pub history_ul: VecDeque<f64>,
    pub history_rsrp: VecDeque<f64>,
    pub history_rsrq: VecDeque<f64>,
    pub history_sinr: VecDeque<f64>,
    /// When each sample of `history_dl` and `history_ul` was read, unix ms,
    /// one stamp per sample. The plots place a sample by its own read time,
    /// so a late read, a pause or a missed tier leaves a gap where the time
    /// went instead of sliding every older sample one interval to the right.
    pub history_at: VecDeque<u64>,
    /// The read times of `history_rsrp`, `history_rsrq` and `history_sinr`,
    /// kept apart because a radio ring skips a read whose value is out of
    /// range while the rate rings keep every read.
    pub history_rsrp_at: VecDeque<u64>,
    pub history_rsrq_at: VecDeque<u64>,
    pub history_sinr_at: VecDeque<u64>,
    pub last_ok: Option<Instant>,
    pub last_poll_ms: u128,
    /// When each tier last answered, from the worker's event. Empty on a
    /// replayed frame, which has no live read behind it.
    /// One entry per radio read, stamped by the same monotonic clock the tab
    /// averages over. Capped like the other rings.
    pub align_samples: VecDeque<AlignSample>,
    align_cache: std::cell::RefCell<AlignCache>,
    /// Bumped on every change to `align_samples` or `align_cell_gap`; the key
    /// the align view is cached under.
    align_seq: u64,
    /// The direction the Align engine read at the last sample, and the
    /// confirmed edges it crossed this session: the Align half of the radio
    /// events, since the ring cannot replay the engine's windows cheaply.
    align_dir: Direction,
    align_events: VecDeque<crate::radio::RadioEvent>,
    /// The serving cell moved and no read with a SINR has arrived from the new
    /// one yet. The old cell's verdict must not stand under the new cell's
    /// name, so the view says the cell changed and holds no direction or peak.
    pub align_cell_gap: bool,
    pub stamps: crate::worker::TierStamp,
    /// Set by anything that changes what a frame would draw, cleared when the
    /// frame is drawn. The loop repaints on this instead of on every iteration.
    pub needs_draw: bool,
    /// The radio stamp of the sample already in the history rings, so a clients
    /// or device tick does not push a second copy of the same signal.
    pub last_sample_at: Option<std::time::Instant>,
    /// The client rows in display order, kept between frames. Drawing reads it
    /// instead of sorting, so a frame costs the same for ten clients as for a
    /// hundred.
    pub derived: std::cell::RefCell<DerivedCache>,
    pub session: SessionState,
    pub paused: bool,
    pub quit: bool,
    pub help: bool,
    /// The radio details overlay: `d` on Align, Signal and Bands. It only
    /// reads, so no key it owns reaches the worker.
    pub radio_details: bool,
    /// First visible line of the radio details overlay.
    pub radio_details_off: u16,
    /// The largest first line the last frame could show, recorded by the
    /// renderer so the scroll keys stop at the end of the text.
    pub radio_details_max: std::cell::Cell<u16>,
    /// The selected row of the help section on screen, counted with each
    /// heading as one row (for All keys, a row of `ui::help::rows()`). It only
    /// rests on a row the selection can take.
    pub help_off: u16,
    /// Selectable rows the last help frame showed: what PgUp and PgDn move.
    /// The renderer measures it and records it here.
    pub help_cap: std::cell::Cell<u16>,
    /// The help section on screen.
    pub help_part: HelpPart,
    /// Where the last help frame started: a line in one column, a column in
    /// two. `ui::help::TOP_OF_SECTION` asks the next frame to start at the
    /// selected row's heading.
    pub help_top: std::cell::Cell<u16>,
    /// Metrics: lines of the selected explanation scrolled past. The move keys
    /// read on through an explanation before the selection moves.
    pub help_detail: u16,
    /// Lines of the selected explanation below the last frame's window, as
    /// the renderer measured them; 0 until a frame is drawn.
    pub help_detail_left: std::cell::Cell<u16>,
    /// Explanation lines the last frame's window held: what PgUp and PgDn
    /// read on by.
    pub help_detail_page: std::cell::Cell<u16>,
    /// The selected result of a help search.
    pub help_hit: u16,
    /// The section and row a help search began on, for Esc to return to.
    pub help_back: Option<(HelpPart, u16)>,
    pub client_sel: usize,
    pub error_log: VecDeque<String>,
    /// Incidents derived from the logs on disk. Read at start and on a slow
    /// timer, never per snapshot: they are a reading of history, not live state.
    pub incidents: Vec<crate::incidents::Incident>,
    /// The cells catalog newest first, kept by `load_cells` and `on_snapshot`.
    /// The Align ledger renders this field and never opens a file while drawing.
    pub cells_seen: Vec<crate::cells::CellRecord>,
    /// When `load_cells` seeded `cells_seen` from a catalog this session also
    /// writes. `None` keeps the ledger off disk: preview folds nothing in, and
    /// a replay folds in memory only, through `replay_cells`.
    pub cells_live: Option<Instant>,
    /// Set for a replay: `cells_seen` then lists only the cells the played
    /// frames have reached.
    pub replay_cells: bool,
    /// The drift guard's reading of the signal log. Like incidents, a reading of
    /// history: loaded at start and on a slow timer, never per snapshot.
    pub guard: crate::advisor::GuardAdvice,
    /// The cell-and-day an alert was already written to the observation log for,
    /// so the same alert is one event and not one per check.
    pub guard_alerted: Option<(u32, u32, String)>,
    pub budget_gb: f64,
    /// Local ledger plus the budget baseline. Filled by `on_snapshot` and
    /// flushed by the TUI loop; `preview` and `status` never write it.
    pub usage: crate::usage::Usage,
    /// Where the TUI flushes it. `None` outside the TUI.
    pub usage_path: Option<std::path::PathBuf>,
    pub usage_dirty: bool,
    pub usage_saved: Option<Instant>,
    /// The exclusive claim on the ledger; held for the whole TUI session.
    pub usage_lock: Option<std::fs::File>,
    /// `b` on the Traffic tab asks here first; a reset is not undoable.
    pub reset_confirm: bool,
    pub refresh_ms: u64,
    /// `true` writes serial/IMEI/WAN/client identities into `e` reports. Off by
    /// default: a report is meant to be pasted in public.
    pub report_identity: bool,
    /// Set by `--redact` on a preview: the status row names the router address
    /// as hidden. The live screen ignores `--redact` (docs/limits.md).
    pub hide_router: bool,
    /// What `headless::collect_traced` has read so far in the current scan.
    pub phases: [PhaseState; 10],
    // --- bands tab (M3 write path) ---
    pub bands_supported: Vec<u32>,
    pub bands_selected: Vec<u8>,
    pub band_cursor: usize,
    pub band_mode: String,
    pub band_option: String,
    /// Merge presets: ready-made combos plus whatever the user saved with `s`.
    pub band_presets: Vec<BandPreset>,
    /// `None` until `n` is pressed, so the first press lands on the first preset.
    pub preset_cursor: Option<usize>,
    pub write: WriteState,
    pub allow_write: bool,
    /// The device mask the pending write will replace, captured at confirm time.
    pending_undo: Option<Vec<u8>>,
    /// The same point with mode and option, taken at the confirmation.
    pending_undo_full: Option<UndoPoint>,
    /// True once the worker reported `Pending`: a no-op success never sets it,
    /// and that is what separates "sent and verified" from "already active"
    /// without reading the note's English.
    write_sent: bool,
    /// How long the link is watched after an apply lands. The user pressed a
    /// key that restarted the radio, so the tool keeps saying so, with the key
    /// that undoes it, for as long as a revert is still useful.
    pub watch_until: Option<Instant>,
    /// The mask `u` puts back in the tick list. None until an apply lands.
    pub undo_mask: Option<Vec<u8>>,
    /// The same point with its mode and option, which is what `u` writes back.
    pub undo_full: Option<UndoPoint>,
    /// The revert `u` staged for review: `y` sends exactly this payload, and
    /// `n` or `Esc` drops it while the undo point stays for another try.
    pub undo_staged: Option<crate::router::bands::BandPayload>,
    pub last_apply: Option<LastApply>,
    /// Newest first, capped at `BAND_LOG_CAP`, memory only.
    pub band_log: VecDeque<BandLog>,
    /// SMS reader: cursor, marks, the open message and the pending operation.
    pub sms: SmsState,
    bands_initialised: bool,
    // --- M4 ---
    pub input: Option<Input>,
    pub net: crate::network::view::NetworkView,
    pub dns: crate::network::dns::DnsSession,
    pub bars: crate::ui::kitty::SpacedBars,
    pub ping: Option<PingOutcome>,
    /// The hosts pinged in this session, newest first, at most `PING_HOSTS`:
    /// the ping form offers them. Never written to a file.
    pub ping_hosts: Vec<String>,
    /// Owner of the TUI ping run.
    pub ping_runs: crate::network::RunLedger,
    pub client_sort: SortKey,
    pub client_filter: ClientFilter,
    /// The Clients search over name, IP and MAC; empty means none.
    pub client_query: String,
    /// The device the Clients cursor is on, so a re-read, a sort, a filter or a
    /// resize keeps it selected. `client_sel` is the fallback index when the
    /// device is not in the list.
    pub client_key: Option<String>,
    pub client_seen: std::collections::BTreeMap<String, ClientSeen>,
    /// Client reads this run has seen.
    pub client_reads: u32,
    /// Newest first, at most `CLIENT_EVENTS_CAP`.
    pub client_events: VecDeque<ClientEvent>,
    /// Read times for the Device tab, filled by the event loop.
    pub reads: ReadRing,
    /// Row under the cursor in the dashboard table, which is filtered, so it
    /// cannot share `client_sel` with the Clients tab's unfiltered list.
    pub dash_sel: usize,
    pub dash_filter: DashFilter,
    pub notice: Option<(String, Instant)>,
    pub dns_preset: usize,
    // --- M5 ---
    pub extras: Option<DeviceExtras>,
    pub extras_requested: bool,
    /// When the last extras answer or inbox page arrived, in this process.
    pub extras_at: Option<Instant>,
    pub event_log: VecDeque<LogEntry>,
    /// The events feed: a window over `event_log` that can hold its place.
    pub events_open: bool,
    /// The detail box over the feed: one entry, its whole message, never cut.
    /// It is a state of the feed, so closing the feed closes it too.
    pub detail_open: bool,
    /// Whether the Align strip is drawn against the whole SINR range instead
    /// of the window's own two ends. The window's ends read a small move at
    /// full height, which is what aiming needs; the fixed range says where the
    /// reads sit in the band the modem can report at all.
    pub align_scale_absolute: bool,
    pub events_paused: bool,
    /// Index counted from the newest line, so appends never shift it.
    pub events_back: usize,
    pub settings_open: bool,
    /// The selected line of the settings: a setting, or Save.
    pub settings_sel: usize,
    /// The `:` menu of the tab in view, while it is open.
    pub menu: Option<crate::viewers::MenuState>,
    /// The list the menu opened, while it is open.
    pub list: Option<crate::viewers::ListState>,
    /// The form on top, while it is open.
    pub form: Option<crate::viewers::FormState>,
    /// The choice window on top, while it is open.
    pub choice: Option<crate::viewers::ChoiceState>,
    /// The rows each panel drew on the last frame, for the menu.
    pub panel_counts: crate::viewers::PanelCounts,
    /// The first row of the open list in view, and the rows it shows: set
    /// by the draw, read by the keys.
    pub list_top: std::cell::Cell<usize>,
    pub list_page: std::cell::Cell<usize>,
    /// Entries ever added to `event_log`: an entry's number never changes,
    /// so a list can hold on to it while newer ones arrive.
    pub event_seq: u64,
    /// The saved event log this session may read: set by the live screen
    /// only, so a replay, a preview and a test never read this machine's.
    pub events_file: Option<std::path::PathBuf>,
    /// The merge preset `x` asked about: `y` deletes it, `n` or Esc keeps it.
    pub preset_delete: Option<usize>,
    /// A replay waits on this frame until space is pressed again.
    pub replay_paused: bool,
    /// Where `w` writes the settings (set by the CLI, never guessed here).
    pub config_path: Option<std::path::PathBuf>,
    // --- speed test ---
    pub speed_cfg: crate::config::Speedtest,
    pub speed_running: bool,
    /// Set while the recovery pings run (see `worker::RECOVERING`): without it
    /// the panel keeps the upload's title for the whole recovery phase.
    pub speed_recovery: bool,
    /// The run whose transfer result `speed` holds, so a figure of the
    /// current run never comes from an earlier run.
    pub(crate) speed_result_run: Option<u64>,
    pub speed_confirm: bool,
    /// Incremented per run; every event carries the id it belongs to.
    pub speed_run: u64,
    /// Replaced on every run, so one run's cancellation cannot reach another.
    pub speed_cancel: std::sync::Arc<AtomicBool>,
    /// When the current test started, for the watchdog only.
    pub speed_started: Option<Instant>,
    pub speed: Option<crate::speedtest::SpeedResult>,
    pub speed_progress: Option<crate::speedtest::SpeedProgress>,
    /// Interval, average and peak rates of the running test's phase.
    pub speed_meter: crate::network::speed::SpeedMeter,
    /// Wall-clock milliseconds when the running test started; the live plot
    /// places each tick at this plus its monotonic offset.
    pub speed_wall_start: u64,
    /// The interactive recording `*` started, if any.
    pub recorder: Option<crate::record::Recorder>,
    pub speed_error: Option<String>,
    pub speed_context: Option<SpeedContext>,
    speed_band_at_start: Option<String>,
    speed_peak_dl: u64,
    speed_peak_ul: u64,
    // --- speed history ---
    /// Newest first, bounded by disk retention. Classic draws only its row budget.
    pub history: Vec<crate::history::Entry>,
    pub history_total: usize,
    pub history_warn: Option<String>,
    pub history_writable: bool,
    pub history_path: Option<std::path::PathBuf>,
    started: Instant,
}

/// The radio values around a test, so a number is never shown without the
/// signal that carried it, and a band change mid-test cannot hide.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SpeedContext {
    pub net_type: String,
    /// The band when the test started, and the band when it finished. They
    /// differ when the CPE moved during the window, and both are shown.
    pub band_at_start: Option<String>,
    pub band: String,
    pub rsrp_dbm: Option<f32>,
    pub rsrq_db: Option<f32>,
    pub sinr_db: Option<f32>,
    /// Peak rates the device itself reported while the test ran, in bytes per
    /// second (`src/model.rs:74`). A consistency check, not proof.
    pub router_peak_dl: u64,
    pub router_peak_ul: u64,
}

impl App {
    /// One place decides how every graph is drawn. A series is one flat
    /// colour: the plot never synthesises a shade, so nothing has to be
    /// measured against an assumed background.
    pub fn chart_opts(&self) -> crate::ui::chart::ChartOpts {
        crate::ui::chart::ChartOpts {
            ascii: self.graph.is_ascii(),
            baseline: true,
        }
    }

    /// Align, Signal and Bands: the tabs the radio details overlay serves.
    pub fn on_radio_tab(&self) -> bool {
        matches!(self.tab, Tab::Align | Tab::Signal | Tab::Bands)
    }

    /// Whether `d` opens the radio details overlay now: a radio tab in the
    /// full view, with no other overlay, prompt, staged SMS plan or write
    /// review on screen. The key handler and the status hint ask the same
    /// question, so the bar never offers a key that would do nothing.
    pub fn radio_details_ready(&self) -> bool {
        self.on_radio_tab()
            && self.view == View::Full
            && !self.help
            && !self.events_open
            && !self.settings_open
            && self.input.is_none()
            && self.sms.confirm.is_none()
            && matches!(self.write, WriteState::Idle)
    }

    /// Choosing a section leaves a stripped view: Lite, Dense and Gauges are
    /// single-screen summaries that ignore `tab`, so a digit there must still
    /// select one.
    pub fn select_tab(&mut self, tab: Tab) {
        self.tab = tab;
        // Lite, Dense and Gauges are whole-screen summaries that ignore `tab`;
        // picking a section must leave them or the digit appears to do nothing.
        if matches!(self.view, View::Lite | View::Dense | View::Gauges) {
            self.view = View::Full;
        }
    }

    /// `l` is a toggle: Lite is a detour, so the second press returns to the
    /// view the user was actually in (Full, Dense or Gauges).
    pub fn toggle_lite(&mut self) {
        if self.view == View::Lite {
            self.view = self.view_before_lite;
        } else {
            self.view_before_lite = self.view;
            self.view = View::Lite;
        }
    }

    /// Cycle views, remembering where `l` should come back to.
    pub fn cycle_view(&mut self) {
        self.view = self.view.next();
        if self.view != View::Lite {
            self.view_before_lite = self.view;
        }
    }

    pub fn new(
        theme: Theme,
        graph: GraphStyle,
        view: View,
        budget_gb: u64,
        refresh_ms: u64,
    ) -> App {
        App {
            tab: Tab::Dashboard,
            view,
            view_before_lite: if view == View::Lite { View::Full } else { view },
            theme,
            graph,
            snap: None,
            history_dl: VecDeque::with_capacity(HISTORY),
            history_ul: VecDeque::with_capacity(HISTORY),
            history_rsrp: VecDeque::with_capacity(HISTORY),
            history_rsrq: VecDeque::with_capacity(HISTORY),
            history_sinr: VecDeque::with_capacity(HISTORY),
            history_at: VecDeque::with_capacity(HISTORY),
            history_rsrp_at: VecDeque::with_capacity(HISTORY),
            history_rsrq_at: VecDeque::with_capacity(HISTORY),
            history_sinr_at: VecDeque::with_capacity(HISTORY),
            last_ok: None,
            last_poll_ms: 0,
            align_samples: VecDeque::new(),
            align_cache: std::cell::RefCell::new(AlignCache::default()),
            align_seq: 0,
            align_dir: Direction::NotComparable,
            align_events: VecDeque::new(),
            align_cell_gap: false,
            stamps: crate::worker::TierStamp::default(),
            needs_draw: true,
            last_sample_at: None,
            derived: std::cell::RefCell::new(DerivedCache::default()),
            session: SessionState::Connecting,
            paused: false,
            quit: false,
            help: false,
            radio_details: false,
            radio_details_off: 0,
            radio_details_max: std::cell::Cell::new(0),
            help_off: 0,
            help_cap: std::cell::Cell::new(1),
            help_part: HelpPart::Keys,
            help_top: std::cell::Cell::new(0),
            help_detail: 0,
            help_detail_left: std::cell::Cell::new(0),
            help_detail_page: std::cell::Cell::new(1),
            help_hit: 0,
            help_back: None,
            client_sel: 0,
            error_log: VecDeque::new(),
            incidents: Vec::new(),
            cells_seen: Vec::new(),
            cells_live: None,
            replay_cells: false,
            guard: crate::advisor::GuardAdvice::default(),
            guard_alerted: None,
            budget_gb: budget_gb as f64,
            usage: crate::usage::Usage::default(),
            usage_path: None,
            usage_dirty: false,
            usage_saved: None,
            usage_lock: None,
            reset_confirm: false,
            refresh_ms,
            report_identity: false,
            hide_router: false,
            phases: [PhaseState::Waiting; 10],
            bands_supported: Vec::new(),
            bands_selected: Vec::new(),
            band_cursor: 0,
            band_mode: "00".into(),
            band_option: "0".into(),
            band_presets: crate::config::default_presets(),
            preset_cursor: None,
            write: WriteState::Idle,
            allow_write: false,
            pending_undo: None,
            pending_undo_full: None,
            write_sent: false,
            undo_mask: None,
            last_apply: None,
            band_log: VecDeque::new(),
            sms: SmsState::default(),
            undo_full: None,
            undo_staged: None,
            watch_until: None,
            bands_initialised: false,
            input: None,
            ping: None,
            ping_hosts: Vec::new(),
            net: Default::default(),
            dns: Default::default(),
            bars: Default::default(),
            ping_runs: crate::network::RunLedger::default(),
            client_sort: SortKey::Name,
            client_filter: ClientFilter::All,
            client_query: String::new(),
            client_key: None,
            client_seen: Default::default(),
            client_reads: 0,
            client_events: VecDeque::new(),
            reads: ReadRing::default(),
            dash_sel: 0,
            dash_filter: DashFilter::All,
            notice: None,
            dns_preset: 0,
            extras: None,
            extras_requested: false,
            extras_at: None,
            event_log: VecDeque::new(),
            events_open: false,
            detail_open: false,
            align_scale_absolute: false,
            events_paused: false,
            events_back: 0,
            settings_open: false,
            settings_sel: 0,
            menu: None,
            list: None,
            form: None,
            choice: None,
            panel_counts: Default::default(),
            list_top: std::cell::Cell::new(0),
            list_page: std::cell::Cell::new(1),
            event_seq: 0,
            events_file: None,
            preset_delete: None,
            replay_paused: false,
            config_path: None,
            speed_cfg: crate::config::Speedtest::default(),
            speed_running: false,
            speed_recovery: false,
            speed_result_run: None,
            speed_confirm: false,
            speed_run: 0,
            speed_cancel: std::sync::Arc::new(AtomicBool::new(false)),
            speed_started: None,
            speed: None,
            speed_progress: None,
            speed_meter: Default::default(),
            speed_wall_start: 0,
            recorder: None,
            speed_error: None,
            speed_context: None,
            speed_band_at_start: None,
            speed_peak_dl: 0,
            speed_peak_ul: 0,
            history: Vec::new(),
            history_total: 0,
            history_warn: None,
            history_writable: false,
            history_path: crate::history::path(),
            started: Instant::now(),
        }
    }

    pub fn on_snapshot(&mut self, snap: Snapshot, poll_ms: u128) {
        self.needs_draw = true;
        if let Some(rec) = self.recorder.as_mut() {
            let out = rec.frame(
                crate::record::now_unix(),
                snap.clone(),
                self.net.all_samples(),
                self.net.phase_spans(),
            );
            if let Err(e) = out {
                let pending = rec.flush_pending(self.net.all_samples());
                self.recorder = None;
                self.note(if pending > 0 {
                    format!("{e}; {pending} samples not written")
                } else {
                    e
                });
            }
        }
        // A different router means different counters, not a different user:
        // keep the daily table, restart the baseline, and record the change as
        // a gap. Resetting the whole ledger here lost a month of history.
        if !self.usage.router.is_empty() && self.usage.router != snap.router {
            crate::usage::switch_router(
                &mut self.usage,
                snap.generated_at,
                &snap.traffic,
                snap.quota.as_ref(),
            );
        }
        self.usage.router = snap.router.clone();
        if self.quota_unknown(&snap) {
            // Nothing about the month was read, so neither the baseline nor a
            // budget alert may move on it.
            self.usage_dirty |=
                crate::usage::observe_held(&mut self.usage, snap.generated_at, &snap.traffic);
        } else {
            let start_day = snap.quota.as_ref().map_or(1, |q| q.start_day);
            self.usage_dirty |= crate::usage::observe(
                &mut self.usage,
                snap.generated_at,
                &snap.traffic,
                snap.quota.as_ref(),
                start_day,
            );
            self.note_budget(&snap, snap.generated_at);
        }
        // One sample per radio read, not one per snapshot: with tiers the client
        // and device ticks carry the same signal value again, and pushing them
        // would both duplicate the sample and break the spacing the plots assume.
        let radio_at = self.stamps.get(crate::worker::Tier::Radio);
        let new_sample = radio_at.is_none() || self.last_sample_at != radio_at;
        let mut sample_at = 0;
        if new_sample {
            self.last_sample_at = radio_at;
            let observed = self
                .net
                .replay
                .or_else(|| {
                    radio_at.map(|read| {
                        self.net
                            .now()
                            .saturating_sub(read.elapsed().as_millis() as u64)
                    })
                })
                .or_else(|| {
                    self.net
                        .preview
                        .then(|| snap.generated_at.saturating_mul(1000))
                });
            if let Some(at) = observed {
                self.net
                    .radio
                    .push(crate::network::radio::RadioSample::from_snapshot(&snap, at));
            }
            // Only a radio stamp later than the seed is folded in: the worker
            // starts before `load_cells`, and a read the seed already found on
            // disk would otherwise count twice. One read can still land between
            // `record_cell` and its stamp on the session's first tier, and that
            // read is counted twice until the next start.
            if let (Some(seeded), Some(read)) = (self.cells_live, radio_at) {
                if read > seeded {
                    self.cells_seen =
                        crate::cells::with_read(&self.cells_seen, &snap, snap.generated_at);
                }
            } else if self.replay_cells {
                // The frame's recorded second, so "last seen" reads against
                // the replay clock and not against today.
                let at = self.net.replay.map_or(snap.generated_at, |ms| ms / 1000);
                self.cells_seen = crate::cells::with_read(&self.cells_seen, &snap, at);
            }
            // The alignment tab averages on its own time base, so the sample
            // carries the read's stamp and the cell it came from; a read with
            // no SINR is not a sample the average can use. A replayed frame
            // carries its recorded time, so the windows measure the recording
            // and not how fast it is played back.
            let at_ms = self
                .net
                .replay
                .unwrap_or_else(|| self.started.elapsed().as_millis() as u64);
            match snap
                .signal
                .sinr_db
                .map(f64::from)
                .filter(|v| crate::network::radio::plausible_sinr(*v))
            {
                Some(sinr) => {
                    self.align_samples
                        .push_back(align_sample(&snap.signal, at_ms, sinr));
                    while self.align_samples.len() > HISTORY {
                        self.align_samples.pop_front();
                    }
                    self.align_cell_gap = false;
                    self.align_seq += 1;
                    self.note_align_edge(observed.unwrap_or_else(|| self.net.now()));
                }
                None => {
                    let read = align_sample(&snap.signal, at_ms, 0.0);
                    let gap = self
                        .align_samples
                        .back()
                        .is_some_and(|newest| !same_cell(newest, &read));
                    if gap != self.align_cell_gap {
                        self.align_cell_gap = gap;
                        self.align_seq += 1;
                        self.note_align_edge(observed.unwrap_or_else(|| self.net.now()));
                    }
                }
            }
            // The read's own time: the replayed instant, the moment the radio
            // tier answered, or the preview's snapshot time; a frame with none
            // of them is stamped when it arrives.
            sample_at = observed.unwrap_or_else(|| self.net.now());
            let tr = &snap.traffic;
            self.history_dl
                .push_back(rate_sample(tr.dl_rate_bytes, tr.dl_rate_missing));
            self.history_ul
                .push_back(rate_sample(tr.ul_rate_bytes, tr.ul_rate_missing));
            self.history_at.push_back(sample_at);
            for q in [&mut self.history_dl, &mut self.history_ul] {
                while q.len() > HISTORY {
                    q.pop_front();
                }
            }
            while self.history_at.len() > HISTORY {
                self.history_at.pop_front();
            }
        }
        // What the device itself reported while a test ran: a consistency check
        // on the number the test measured, not proof of it.
        if self.speed_running {
            if !snap.traffic.dl_rate_missing {
                self.speed_peak_dl = self.speed_peak_dl.max(snap.traffic.dl_rate_bytes);
            }
            if !snap.traffic.ul_rate_missing {
                self.speed_peak_ul = self.speed_peak_ul.max(snap.traffic.ul_rate_bytes);
            }
        }
        // A value outside the accept range is not a reading a chart may draw.
        let push = |q: &mut VecDeque<f64>,
                    at: &mut VecDeque<u64>,
                    v: Option<f32>,
                    range: crate::network::radio::MetricRange| {
            if let Some(x) = v.filter(|x| range.holds(*x)) {
                q.push_back(x as f64);
                at.push_back(sample_at);
                while q.len() > HISTORY {
                    q.pop_front();
                }
                while at.len() > HISTORY {
                    at.pop_front();
                }
            }
        };
        if new_sample {
            let accept = crate::network::radio::RADIO_ACCEPT_RANGE;
            push(
                &mut self.history_rsrp,
                &mut self.history_rsrp_at,
                snap.signal.rsrp_dbm,
                accept.rsrp_dbm,
            );
            push(
                &mut self.history_rsrq,
                &mut self.history_rsrq_at,
                snap.signal.rsrq_db,
                accept.rsrq_db,
            );
            push(
                &mut self.history_sinr,
                &mut self.history_sinr_at,
                snap.signal.sinr_db,
                accept.sinr_db,
            );
        }

        if let Some(c) = snap.clients.len().checked_sub(1) {
            if self.client_sel > c {
                self.client_sel = c;
            }
        } else {
            self.client_sel = 0;
        }
        let supported = snap.supported_bands.clone();
        let current_mask = snap
            .net_mode
            .lte_band
            .as_deref()
            .and_then(bands::from_hex)
            .map(bands::bands_from_mask)
            .unwrap_or_default();
        let current_mode = snap
            .net_mode
            .network_mode
            .clone()
            .unwrap_or_else(|| "00".into());
        if !self.bands_initialised && !supported.is_empty() {
            self.bands_supported = supported;
            self.bands_selected = current_mask;
            self.band_mode = current_mode;
            self.bands_initialised = true;
        }
        let first_or_recovered = self.session != SessionState::Live;
        if first_or_recovered {
            let plmn = snap.plmn.name.clone();
            let net = snap.connection.net_type.clone();
            self.log(LogLevel::Info, format!("session live · {plmn} · {net}"));
        }
        self.snap = Some(snap);
        self.last_ok = Some(Instant::now());
        self.last_poll_ms = poll_ms;
        self.session = SessionState::Live;
    }

    pub fn on_error(&mut self, msg: String) {
        self.log(LogLevel::Error, msg.clone());
        self.error_log.push_front(msg);
        while self.error_log.len() > 200 {
            self.error_log.pop_back();
        }
    }

    /// Append to the session event log (shown on the Device tab).
    pub fn log(&mut self, level: LogLevel, msg: impl Into<String>) {
        self.event_log.push_front(LogEntry {
            at: self.started.elapsed().as_secs(),
            level,
            msg: msg.into(),
        });
        self.event_seq += 1;
        while self.event_log.len() > 200 {
            self.event_log.pop_back();
        }
        // An unpaused feed follows the newest line; a paused one holds still,
        // otherwise `space` would be a button with no effect.
        if !self.events_paused {
            self.events_back = 0;
        }
    }

    /// Where the reader is in the log, counted from the newest line.
    pub fn event_cursor(&self) -> Option<usize> {
        if self.event_log.is_empty() {
            None
        } else {
            Some(self.events_back.min(self.event_log.len() - 1))
        }
    }

    pub fn event_select(&mut self, back: usize) {
        self.events_back = back.min(self.event_log.len().saturating_sub(1));
    }

    /// `j`/`k` in the feed. Moving is a decision to stop following: otherwise
    /// the next event would yank the reader back to the top.
    pub fn event_move(&mut self, delta: isize) {
        let max = self.event_log.len().saturating_sub(1) as isize;
        let next = (self.events_back as isize + delta).clamp(0, max.max(0));
        self.events_back = next as usize;
        self.events_paused = true;
    }

    pub fn on_extras(&mut self, extras: DeviceExtras) {
        match &extras.sms_error {
            Some(err) => self.log(LogLevel::Warn, format!("inbox blocked: {err}")),
            None => self.log(
                LogLevel::Info,
                format!("inbox: {} messages", extras.sms_inbox.len()),
            ),
        }
        if let Some(pin) = &extras.pin {
            if pin.locked() {
                self.log(LogLevel::Warn, "SIM is waiting for a PIN");
            }
        }
        self.extras_requested = false;
        self.extras_at = Some(Instant::now());
        self.extras = Some(extras);
    }

    /// One inbox page arrived: the rows replace what the tab shows, and the
    /// cursor is clamped into the new list so it never points past the end.
    pub fn on_sms_page(
        &mut self,
        page: u32,
        messages: Vec<SmsMessage>,
        total: Option<u32>,
        error: Option<String>,
    ) {
        self.sms.page = page.max(1);
        if total.is_some() {
            self.sms.total = total;
        }
        self.extras_at = Some(Instant::now());
        let extras = self.extras.get_or_insert_with(DeviceExtras::default);
        extras.sms_inbox = messages;
        extras.sms_error = error;
        self.sms.selected.clear();
        self.sms.open = None;
        self.sms.scroll = 0;
        let len = self.sms_rows().len();
        if len == 0 {
            self.sms.cursor = 0;
        } else {
            self.sms.cursor = self.sms.cursor.min(len - 1);
        }
    }

    /// The SMS/Device tabs ask for extras once; `R` forces a refetch.
    pub fn needs_extras(&self) -> bool {
        self.extras.is_none() && !self.extras_requested
    }

    pub fn mark_extras_requested(&mut self) {
        self.extras_requested = true;
    }

    // --- SMS reader ---

    /// The rows on the current page, from the last extras read.
    pub fn sms_rows(&self) -> &[crate::model::SmsMessage] {
        match &self.extras {
            Some(e) => &e.sms_inbox,
            None => &[],
        }
    }

    /// `j`/`k`: a reader at the last row wraps to the first, so one key held
    /// down never parks on a dead end.
    pub fn sms_move(&mut self, delta: isize) {
        let len = self.sms_rows().len();
        if len == 0 {
            self.sms.cursor = 0;
            return;
        }
        let next = (self.sms.cursor as isize + delta).rem_euclid(len as isize);
        self.sms.cursor = next as usize;
    }

    fn sms_current_index(&self) -> Option<String> {
        self.sms_rows()
            .get(self.sms.cursor)
            .and_then(|m| m.index.clone())
    }

    /// `space`: mark or unmark the row under the cursor.
    pub fn sms_toggle(&mut self) -> bool {
        let Some(index) = self.sms_current_index() else {
            return false;
        };
        if !self.sms.selected.remove(&index) {
            self.sms.selected.insert(index);
        }
        true
    }

    /// `V`: mark every row on the page, or clear when they are all marked.
    pub fn sms_select_all(&mut self) -> bool {
        let indexes: Vec<String> = self
            .sms_rows()
            .iter()
            .filter_map(|m| m.index.clone())
            .collect();
        if indexes.is_empty() {
            return false;
        }
        let all_marked = indexes.iter().all(|i| self.sms.selected.contains(i));
        if all_marked {
            self.sms.selected.clear();
        } else {
            for index in indexes {
                self.sms.selected.insert(index);
            }
        }
        true
    }

    /// `Enter`/`o`: show the body. This is a pure read of state already in
    /// memory: no request, and nothing is marked read.
    pub fn sms_open(&mut self) -> bool {
        match self.sms_current_index() {
            Some(index) => {
                self.sms.open = Some(index);
                self.sms.scroll = 0;
                true
            }
            None => false,
        }
    }

    pub fn sms_close(&mut self) -> bool {
        let had = self.sms.open.is_some();
        self.sms.open = None;
        self.sms.scroll = 0;
        had
    }

    pub fn sms_scroll(&mut self, delta: i16) {
        if self.sms.open.is_none() {
            return;
        }
        let next = self.sms.scroll as i32 + delta as i32;
        self.sms.scroll = next.max(0).min(u16::MAX as i32) as u16;
    }

    /// `n`/`p`: ask for another page. The total comes from the counters, which
    /// are the only place this firmware states how many messages exist.
    pub fn sms_total(&self) -> Option<u32> {
        self.sms.total.or_else(|| {
            self.snap
                .as_ref()
                .and_then(|s| s.sms.as_ref())
                .map(|c| c.inbox)
        })
    }

    pub fn sms_page_next(&mut self) -> bool {
        let page = self.sms.page_or_one();
        let len = self.sms_rows().len();
        let more = len as u32 >= crate::router::client::SMS_PAGE;
        match self.sms_total() {
            Some(total) => {
                if page * crate::router::client::SMS_PAGE >= total {
                    return false;
                }
            }
            None if !more => return false,
            None => {}
        }
        self.sms.page = page + 1;
        self.sms.selected.clear();
        self.sms.cursor = 0;
        self.sms.open = None;
        true
    }

    pub fn sms_page_prev(&mut self) -> bool {
        let page = self.sms.page_or_one();
        if page <= 1 {
            return false;
        }
        self.sms.page = page - 1;
        self.sms.selected.clear();
        self.sms.cursor = 0;
        self.sms.open = None;
        true
    }

    /// `1-40 of 45` for the footer, or `-` when nothing is known yet.
    pub fn sms_range(&self) -> String {
        let len = self.sms_rows().len() as u32;
        if len == 0 {
            return String::new();
        }
        let start = (self.sms.page_or_one() - 1) * crate::router::client::SMS_PAGE + 1;
        let end = start + len - 1;
        match self.sms_total() {
            Some(total) => format!("{start}-{end} of {total}"),
            None => format!("{start}-{end}"),
        }
    }

    /// The indices a bulk operation would touch: the marks, or the cursor row
    /// when nothing is marked.
    fn sms_targets(&self) -> Vec<String> {
        if !self.sms.selected.is_empty() {
            return self.sms.selected.iter().cloned().collect();
        }
        self.sms_current_index().into_iter().collect()
    }

    /// Why a write is refused right now, or `None` when it may proceed. The key
    /// handler prints this, so a refused `d` says why instead of doing nothing.
    pub fn sms_plan_refusal(&self) -> Option<String> {
        if let Some(why) = &self.sms.blocked {
            return Some(why.clone());
        }
        if !self.allow_write {
            return Some(crate::worker::WRITES_OFF.to_string());
        }
        if self.sms.busy {
            return Some("an operation is still running".to_string());
        }
        None
    }

    /// `d`: ask before deleting. Builds the plan, never sends it.
    pub fn sms_plan_delete(&mut self, all: bool) -> Option<SmsPlan> {
        if self.sms_plan_refusal().is_some() {
            return None;
        }
        let indexes = if all {
            self.sms_rows()
                .iter()
                .filter_map(|m| m.index.clone())
                .collect::<Vec<_>>()
        } else {
            self.sms_targets()
        };
        if indexes.is_empty() {
            return None;
        }
        let plan = SmsPlan {
            op: crate::write::SmsOp::Delete,
            indices: indexes,
        };
        self.sms.confirm = Some(plan.clone());
        Some(plan)
    }

    /// `m`: mark the open (or cursor) message read. Its own key, its own gate.
    pub fn sms_plan_mark_read(&mut self) -> Option<SmsPlan> {
        if self.sms_plan_refusal().is_some() {
            return None;
        }
        let index = self.sms.open.clone().or_else(|| self.sms_current_index());
        let index = index?;
        let plan = SmsPlan {
            op: crate::write::SmsOp::MarkRead,
            indices: vec![index],
        };
        self.sms.confirm = Some(plan.clone());
        Some(plan)
    }

    /// `n` or `Esc` in the dialogue: drop the plan, send nothing.
    pub fn sms_cancel(&mut self) -> bool {
        self.sms.confirm.take().is_some()
    }

    /// `y` in the dialogue: hand the plan out, once.
    pub fn sms_take_plan(&mut self) -> Option<SmsPlan> {
        self.sms.confirm.take()
    }

    /// Take one outcome into the tab: counts in the bar, failed rows kept, and a
    /// refusal disables the keys instead of inviting a retry.
    pub fn on_sms_report(&mut self, report: &crate::write::SmsReport) {
        self.sms.busy = false;
        self.sms.notice = Some(report.summary());
        if let Some((_, code)) = &report.unsupported {
            self.sms.blocked = Some(format!(
                "this firmware refused {} ({code}); the keys stay off",
                report.op.verb()
            ));
        }
        let failed: std::collections::BTreeSet<String> =
            report.failed.iter().map(|(i, _)| i.clone()).collect();
        self.sms.selected.retain(|i| failed.contains(i));
        if report.op == crate::write::SmsOp::Delete {
            if let Some(open) = &self.sms.open {
                if !failed.contains(open) && report.deleted > 0 {
                    self.sms.open = None;
                }
            }
            self.sms.scroll = 0;
        }
        let len = self.sms_rows().len();
        if len > 0 && self.sms.cursor >= len {
            self.sms.cursor = len - 1;
        }
    }

    pub fn adjust_refresh(&mut self, delta: i64) {
        let next = (self.refresh_ms as i64 + delta).clamp(500, 10_000) as u64;
        self.refresh_ms = (next / 100) * 100;
    }

    pub fn adjust_budget(&mut self, delta: f64) {
        self.budget_gb = (self.budget_gb + delta).clamp(1.0, 10_000.0);
    }

    /// The literal the user must type to unlock the restart.
    pub fn restart_word() -> &'static str {
        "REBOOT"
    }

    pub fn band_mask_hex(&self) -> String {
        bands::to_hex(bands::mask_from_bands(&self.bands_selected))
    }

    /// Both sides of the pending write, for the confirm modal. `None` when no
    /// write is awaiting confirmation.
    pub fn preflight(&self) -> Option<crate::preflight::Preflight> {
        let intent = self.write.intent()?;
        Some(crate::preflight::for_intent(intent, self.snap.as_ref()))
    }

    /// The order the grid draws: low, mid, high, other, ascending inside each
    /// class. `band_cursor` indexes this, so `j`/`k` walk the picture the user
    /// is looking at, not the firmware's list order.
    /// Every band the panel can show: what the device advertises plus what the
    /// tick list holds. A ticked band the device never listed must still be
    /// drawn, because dropping it would hide the one row that says so.
    pub fn bands_in_draw_order(&self) -> Vec<u32> {
        let mut v = self.bands_supported.clone();
        for b in &self.bands_selected {
            if !v.contains(&(*b as u32)) {
                v.push(*b as u32);
            }
        }
        v.sort_by_key(|b| (bands::class_of(*b as u8), *b));
        v
    }

    /// What the device runs right now, read from its own mask. Never from the
    /// tick list: after a preset loads the two differ, and that is the point.
    pub fn bands_on_device(&self) -> Vec<u8> {
        crate::preflight::current_bands(self.snap.as_ref())
    }

    /// (added, dropped) between the device's mask and the tick list.
    pub fn bands_diff(&self) -> (Vec<u8>, Vec<u8>) {
        let now = self.bands_on_device();
        let added = self
            .bands_selected
            .iter()
            .copied()
            .filter(|b| !now.contains(b))
            .collect();
        let dropped = now
            .iter()
            .copied()
            .filter(|b| !self.bands_selected.contains(b))
            .collect();
        (added, dropped)
    }

    /// True when the tick list is exactly what the device already has.
    pub fn bands_unchanged(&self) -> bool {
        let (added, dropped) = self.bands_diff();
        added.is_empty() && dropped.is_empty()
    }

    /// The device's own bands grouped for the grid, empty classes omitted.
    pub fn bands_by_class(&self) -> Vec<(bands::BandClass, Vec<u32>)> {
        let order = self.bands_in_draw_order();
        bands::BandClass::ALL
            .iter()
            .map(|cls| {
                let members = order
                    .iter()
                    .copied()
                    .filter(|b| bands::class_of(*b as u8) == *cls)
                    .collect::<Vec<u32>>();
                (*cls, members)
            })
            .filter(|(_, members)| !members.is_empty())
            .collect()
    }

    pub fn band_toggle(&mut self) {
        if self.write.is_busy() || matches!(self.write, WriteState::Confirming(_)) {
            return;
        }
        let order = self.bands_in_draw_order();
        let Some(band) = order.get(self.band_cursor).copied() else {
            return;
        };
        if let Some(pos) = self.bands_selected.iter().position(|b| *b as u32 == band) {
            self.bands_selected.remove(pos);
        } else {
            self.bands_selected.push(band as u8);
            self.bands_selected.sort_unstable();
            self.bands_selected.dedup();
        }
    }

    pub fn band_cursor_move(&mut self, delta: isize) {
        let len = self.bands_in_draw_order().len();
        if len == 0 {
            return;
        }
        let max = len as isize - 1;
        let next = (self.band_cursor as isize + delta).clamp(0, max);
        self.band_cursor = next as usize;
    }

    pub fn cycle_mode(&mut self) {
        self.band_mode = match self.band_mode.as_str() {
            "00" => "03".into(),
            "03" => "08".into(),
            _ => "00".into(),
        };
    }

    pub fn cycle_option(&mut self) {
        self.band_option = match self.band_option.as_str() {
            "0" => "1".into(),
            "1" => "2".into(),
            _ => "0".into(),
        };
    }

    /// The merge the user is building right now: `B1 + B3 + B5`.
    pub fn band_merge_label(&self) -> String {
        if self.bands_selected.is_empty() {
            return "-".into();
        }
        self.bands_selected
            .iter()
            .map(|b| format!("B{b}"))
            .collect::<Vec<_>>()
            .join(" + ")
    }

    /// Bands a preset asks for that this device's own list does not contain.
    pub fn preset_missing(&self, idx: usize) -> Vec<u8> {
        let Some(p) = self.band_presets.get(idx) else {
            return Vec::new();
        };
        if self.bands_supported.is_empty() {
            return Vec::new();
        }
        p.bands
            .iter()
            .copied()
            .filter(|b| !self.bands_supported.contains(&(*b as u32)))
            .collect()
    }

    /// Cycle to the next preset and load it into the tick list. Loading is not
    /// applying: `a` still goes through the confirmation.
    pub fn band_preset_next(&mut self) -> Option<String> {
        if self.band_presets.is_empty() {
            return None;
        }
        let next = match self.preset_cursor {
            None => 0,
            Some(i) => (i + 1) % self.band_presets.len(),
        };
        self.preset_cursor = Some(next);
        let bands: Vec<u8> = self.band_presets[next]
            .bands
            .iter()
            .copied()
            .filter(|b| {
                self.bands_supported.is_empty() || self.bands_supported.contains(&(*b as u32))
            })
            .collect();
        if bands.is_empty() {
            return None;
        }
        self.bands_selected = bands;
        Some(self.band_presets[next].name.clone())
    }

    /// Save the ticked bands as a merge preset. An identical merge is not
    /// duplicated: the cursor just moves to it.
    pub fn band_preset_save(&mut self) -> PresetSaved {
        if self.bands_selected.is_empty() {
            return PresetSaved::Empty;
        }
        let preset = BandPreset::new(&self.bands_selected);
        if let Some(i) = self
            .band_presets
            .iter()
            .position(|p| p.bands == preset.bands)
        {
            self.preset_cursor = Some(i);
            return PresetSaved::Duplicate(i);
        }
        self.band_presets.push(preset.clone());
        self.preset_cursor = Some(self.band_presets.len() - 1);
        PresetSaved::Saved(preset)
    }

    pub fn band_preset_delete(&mut self) -> Option<BandPreset> {
        let i = self.preset_cursor?;
        if i >= self.band_presets.len() {
            self.preset_cursor = None;
            return None;
        }
        let removed = self.band_presets.remove(i);
        self.preset_cursor = if self.band_presets.is_empty() {
            None
        } else {
            Some(i.min(self.band_presets.len() - 1))
        };
        Some(removed)
    }

    pub fn band_intent(&self) -> WriteIntent {
        WriteIntent::ApplyBands {
            mode: self.band_mode.clone(),
            bands: self.bands_selected.clone(),
            mask: self.band_mask_hex(),
            option: if self.band_mode == "08" {
                Some(self.band_option.clone())
            } else {
                None
            },
        }
    }

    /// Fill the five series the charts read with `samples` synthetic points
    /// around the current reading, so `preview --demo-history` can show a full
    /// window without a router. Deterministic: the same arguments render the
    /// same frame, and the cap is the one `on_snapshot` applies.
    pub fn demo_history(&mut self, samples: usize) {
        if samples == 0 {
            return;
        }
        let mut seed = 0x2026_1118u64;
        // xorshift64: a wobble that depends on the counter, not on the clock.
        let mut noise = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % 1000) as f64 / 1000.0
        };
        let finite = |q: &VecDeque<f64>| q.iter().rev().copied().find(|v| v.is_finite());
        let dl = finite(&self.history_dl).unwrap_or(1.0e6).max(1.0);
        let ul = finite(&self.history_ul).unwrap_or(1.0e5).max(1.0);
        let rsrp = self.history_rsrp.back().copied().unwrap_or(-90.0);
        let rsrq = self.history_rsrq.back().copied().unwrap_or(-8.0);
        let sinr = self.history_sinr.back().copied().unwrap_or(12.0);
        // The radio ring gets the same readings, one cadence apart and ending
        // one cadence before the read already on file, so that read stays the
        // newest sample every tab reports.
        let cadence = self.radio_cadence_ms();
        let template = match self.snap.as_ref() {
            Some(snap) => crate::network::radio::RadioSample::from_snapshot(snap, 0),
            None => crate::network::radio::RadioSample::default(),
        };
        let end = self
            .net
            .radio
            .samples()
            .next_back()
            .map_or_else(|| self.net.now().saturating_add(cadence), |s| s.at_ms);
        // A ring whose stamps do not pair one to one with its values (a test
        // filled the values by hand) stays unstamped, so the plots fall back
        // to the cadence instead of pairing a value with another one's time.
        let rates_stamped = self.history_at.len() == self.history_dl.len();
        let radio_stamped = [
            self.history_rsrp_at.len() == self.history_rsrp.len(),
            self.history_rsrq_at.len() == self.history_rsrq.len(),
            self.history_sinr_at.len() == self.history_sinr.len(),
        ];
        if !rates_stamped {
            self.history_at.clear();
        }
        for (ok, at) in radio_stamped.into_iter().zip([
            &mut self.history_rsrp_at,
            &mut self.history_rsrq_at,
            &mut self.history_sinr_at,
        ]) {
            if !ok {
                at.clear();
            }
        }
        for i in 0..samples {
            let stamp = end.saturating_sub(((samples - i) as u64).saturating_mul(cadence));
            let phase = i as f64 * 0.17;
            let swing = 0.25 + 0.6 * phase.sin().abs() + 0.15 * noise();
            self.history_dl.push_back(dl * swing);
            self.history_ul
                .push_back(ul * (0.5 + 0.5 * (phase * 1.7).sin().abs()));
            if rates_stamped {
                self.history_at.push_back(stamp);
            }
            // Clamped to the fixed domains the signal charts draw with, so a
            // sample never falls outside the scale and leaves a hole in the row.
            let p = (rsrp + 14.0 * (phase * 0.6).sin() + 3.0 * noise()).clamp(-139.0, -45.0);
            let q = (rsrq + 6.0 * (phase * 0.45).cos() + 2.0 * noise()).clamp(-19.5, -3.5);
            let n = (sinr + 10.0 * (phase * 0.8).sin() + 3.0 * noise()).clamp(-9.0, 29.0);
            self.history_rsrp.push_back(p);
            self.history_rsrq.push_back(q);
            self.history_sinr.push_back(n);
            for (ok, at) in radio_stamped.into_iter().zip([
                &mut self.history_rsrp_at,
                &mut self.history_rsrq_at,
                &mut self.history_sinr_at,
            ]) {
                if ok {
                    at.push_back(stamp);
                }
            }
            let back = (samples - i) as u64 * cadence;
            if let Some(at_ms) = end.checked_sub(back) {
                self.net.radio.push(crate::network::radio::RadioSample {
                    at_ms,
                    rsrp_dbm: Some(p as f32),
                    rsrq_db: Some(q as f32),
                    sinr_db: Some(n as f32),
                    ..template.clone()
                });
            }
        }
        for q in [
            &mut self.history_dl,
            &mut self.history_ul,
            &mut self.history_rsrp,
            &mut self.history_rsrq,
            &mut self.history_sinr,
        ] {
            while q.len() > HISTORY {
                q.pop_front();
            }
        }
        for at in [
            &mut self.history_at,
            &mut self.history_rsrp_at,
            &mut self.history_rsrq_at,
            &mut self.history_sinr_at,
        ] {
            while at.len() > HISTORY {
                at.pop_front();
            }
        }
        // The alignment tab reads the same synthetic session, one sample a
        // second, stamped backwards from now so the 15 s window has a shape.
        self.align_samples.clear();
        // The synthetic clock has to reach back far enough to hold the samples
        // it is about to place: a preview starts its stopwatch at zero, and
        // subtracting from zero would stamp every sample at the same instant.
        let now = (self.started.elapsed().as_millis() as u64).max(samples as u64 * 1000);
        let pci = self.snap.as_ref().and_then(|s| s.signal.pci);
        for i in 0..samples.min(HISTORY) {
            let phase = i as f64 * 0.17;
            let at = now.saturating_sub((samples as u64 - 1 - i as u64) * 1000);
            let mut sample = match self.snap.as_ref() {
                Some(snap) => align_sample(&snap.signal, at, 0.0),
                None => AlignSample {
                    at_ms: at,
                    sinr_db: 0.0,
                    pci,
                    earfcn_dl: None,
                    band: None,
                },
            };
            sample.sinr_db = (sinr + 10.0 * (phase * 0.8).sin()).clamp(-9.0, 29.0);
            self.align_samples.push_back(sample);
        }
        self.align_cell_gap = false;
        self.align_seq += 1;
        // A synthetic session, not this one: none of its edges were seen.
        self.align_events.clear();
        self.align_dir = Direction::NotComparable;
    }

    /// Replace the radio ring with RSRP reads `step_ms` apart and pin the
    /// chart clock to the newest one, as a preview does.
    #[cfg(test)]
    pub(crate) fn radio_rsrp_series(&mut self, step_ms: u64, rsrp: &[f64]) {
        self.net.radio = crate::network::radio::RadioRing::new(4320);
        self.net.preview = true;
        let end = 1_000_000_000u64;
        for (i, v) in rsrp.iter().enumerate() {
            self.net.radio.push(crate::network::radio::RadioSample {
                at_ms: end - (rsrp.len() - 1 - i) as u64 * step_ms,
                rsrp_dbm: Some(*v as f32),
                ..Default::default()
            });
        }
    }

    /// The right edge of the radio charts: the newest radio read in a preview,
    /// whose stamp is the fixture's own, and otherwise the session clock (the
    /// replayed frame, or now), so a stalled link shows as an empty right
    /// edge. `None` before the first read.
    pub fn radio_clock(&self) -> Option<u64> {
        let newest = self.net.radio.samples().next_back()?.at_ms;
        if self.net.preview {
            return Some(newest);
        }
        Some(self.net.now().max(newest))
    }

    /// How often the radio tier reads, from the worker's own schedule.
    pub fn radio_cadence_ms(&self) -> u64 {
        crate::worker::tier_cadence(crate::worker::Tier::Radio, self.refresh_ms).as_millis() as u64
    }

    /// The alignment tab's numbers for the latest radio read, owned: the
    /// renderer never holds a borrow into the sample ring or the cache.
    pub fn align_view(&self) -> AlignView {
        let key = self.align_seq;
        // The tab's clock is the newest radio read, not the frame clock: the
        // average is over reads, and a slow poll must not turn a full window
        // into an empty one. SIGNAL MAP's right edge means the same thing.
        let now_ms = self
            .align_samples
            .back()
            .map(|s| s.at_ms)
            .unwrap_or_else(|| self.started.elapsed().as_millis() as u64);
        let mut view = self
            .align_cache
            .borrow_mut()
            .get_or_build(key, &self.align_samples, now_ms)
            .clone();
        if self.align_cell_gap {
            // The numbers in the cache belong to the cell the link left: the
            // new cell has no read of its own yet, so it has no average, no
            // window and no peak either.
            view.direction = Direction::NotComparable;
            view.peak = None;
            view.held_ms = 0;
            view.average = None;
            view.previous = None;
            view.window_reads = 0;
            view.covered_ms = 0;
            view.cleared_at = Some(view.newest_ms);
        }
        view
    }

    /// Replaces the sample ring with rows read from a file, so a frame can be
    /// rendered from a designed sweep instead of a live radio. The ring is
    /// emptied first: a read the preview took before the file belongs to a
    /// different cell and would date a peak the sweep never held. The rows
    /// are the whole story, so no cell change seen before them stands.
    pub fn set_align_samples(&mut self, samples: Vec<AlignSample>) {
        self.align_samples.clear();
        for sample in samples {
            self.align_samples.push_back(sample);
        }
        while self.align_samples.len() > HISTORY {
            self.align_samples.pop_front();
        }
        self.align_cell_gap = false;
        self.align_seq += 1;
        // A file of rows is a designed sweep, not this session: none of its
        // edges were seen happen.
        self.align_events.clear();
        self.align_dir = Direction::NotComparable;
    }

    /// Records an edge into a confirmed Align direction, stamped `at` on the
    /// ring's clock: the time the radio ring gives the same read, so the
    /// merged event list sorts in one unit. Called once per change to the
    /// align samples, so the view it builds is the one the next frame reuses.
    fn note_align_edge(&mut self, at: u64) {
        // A new cell with no read yet hides the verdict; the cell change is
        // already its own event, and the direction from before it is kept so
        // the same move is not reported twice when reads resume.
        if self.align_cell_gap {
            return;
        }
        let view = self.align_view();
        let kind = match view.direction {
            Direction::Rising => Some(crate::radio::RadioEventKind::AlignImproving),
            Direction::Falling => Some(crate::radio::RadioEventKind::AlignDegrading),
            _ => None,
        };
        if view.direction != self.align_dir {
            if let Some(kind) = kind {
                if self.align_events.len() >= ALIGN_EVENTS {
                    self.align_events.pop_front();
                }
                self.align_events
                    .push_back(crate::radio::RadioEvent::at(at, kind));
            }
        }
        self.align_dir = view.direction;
    }

    /// The radio events of this session or of the loaded recording, oldest
    /// first: the ring's identity, gap and validity edges and the Align
    /// engine's confirmed directions, in one list. Held in memory only.
    pub fn radio_events(&self) -> Vec<crate::radio::RadioEvent> {
        let d = self.net.radio.diagnostics(self.radio_cadence_ms());
        let mut all: Vec<_> = d
            .events
            .iter()
            .cloned()
            .chain(self.align_events.iter().cloned())
            .collect();
        all.sort_by_key(|e| e.at_ms);
        all
    }

    /// Builds and reuses of the align view since boot, in that order: the two
    /// numbers the once-per-read rule is held by.
    pub fn align_counters(&self) -> (usize, usize) {
        let c = self.align_cache.borrow();
        (c.rebuilds, c.hits)
    }

    /// `a` in the Bands tab: needs a non-empty selection and nothing in flight.
    pub fn begin_confirm(&mut self) -> bool {
        if self.bands_selected.is_empty() || self.write.is_busy() {
            return false;
        }
        self.pending_undo = Some(self.bands_on_device());
        // Captured from the same snapshot the tick list came from: the mode and
        // option the device carries now are half of what a revert needs.
        let nm = self
            .snap
            .as_ref()
            .map(|s| s.net_mode.clone())
            .unwrap_or_default();
        let bands = self.bands_on_device();
        self.pending_undo_full = Some(UndoPoint {
            net_mode: nm.network_mode.clone().unwrap_or_default(),
            mask: nm
                .lte_band
                .clone()
                .unwrap_or_else(|| bands::to_hex(bands::mask_from_bands(&bands))),
            option: nm.network_option.clone(),
            bands,
        });
        self.write_sent = false;
        self.undo_staged = None;
        self.write = WriteState::Confirming(self.band_intent());
        true
    }

    pub fn cancel_confirm(&mut self) {
        if matches!(self.write, WriteState::Confirming(_)) {
            self.write = WriteState::Idle;
        }
        // A cancelled confirmation never wrote anything, so there is nothing to
        // remember and nothing to put back.
        self.pending_undo = None;
        self.pending_undo_full = None;
        self.undo_staged = None;
        self.write_sent = false;
    }

    /// Stage a revert for review: the payload goes to the same confirmation
    /// every other write passes, and nothing leaves until `y`.
    pub fn stage_undo_write(
        &mut self,
        payload: crate::router::bands::BandPayload,
        intent: WriteIntent,
    ) {
        self.undo_staged = Some(payload);
        self.write_sent = false;
        self.write = WriteState::Confirming(intent);
    }

    /// Record one settled band write for the session log. Ring, not file: the
    /// oldest entry goes when the cap is reached.
    pub fn note_band_op(&mut self, what: String, verdict: String, ok: bool) {
        self.band_log.push_front(BandLog {
            at: Instant::now(),
            what,
            verdict,
            ok,
        });
        while self.band_log.len() > BAND_LOG_CAP {
            self.band_log.pop_back();
        }
    }

    pub fn settle_write(&mut self, state: WriteState) {
        match &state {
            WriteState::Pending { .. } | WriteState::Verifying { .. } => {
                // The write is on the wire. Nothing is decided, so nothing is
                // cleared: clearing here would erase the undo point before the
                // verdict that needs it.
                self.write_sent = true;
            }
            WriteState::Success { intent, note } => {
                self.log(
                    LogLevel::Info,
                    format!("write ok · {} · {note}", intent.label()),
                );
                if let WriteIntent::ApplyBands { mode, bands, .. } = intent {
                    if self.write_sent {
                        self.watch_until = Some(Instant::now() + Duration::from_secs(WATCH_SECS));
                        self.undo_mask = self.pending_undo.take();
                        // The point `u` writes back is the one saved before the
                        // apply; `last_apply` describes what was applied.
                        self.undo_full = self.pending_undo_full.take();
                        self.last_apply = Some(LastApply {
                            bands: bands.clone(),
                            mode: mode.clone(),
                            verdict: if note.contains("100006") {
                                "verified · router 100006".into()
                            } else {
                                "verified".into()
                            },
                            at: Instant::now(),
                        });
                        self.note_band_op(
                            format!("apply {} bands", bands.len()),
                            note.clone(),
                            true,
                        );
                    }
                }
                // The row must agree with the verdict without waiting for the
                // next extras read.
                if let WriteIntent::SetWifi { index, on, .. } = intent {
                    if let Some(x) = self.extras.as_mut() {
                        for r in x.wifi_radios.iter_mut().filter(|r| &r.index == index) {
                            r.enabled = Some(*on);
                        }
                    }
                }
                self.pending_undo = None;
                self.pending_undo_full = None;
                self.write_sent = false;
            }
            WriteState::Failed { intent, err } => {
                self.log(
                    LogLevel::Error,
                    format!("write failed · {} · {err}", intent.label()),
                );
                if matches!(intent, WriteIntent::ApplyBands { .. }) {
                    self.note_band_op(intent.label().to_string(), err.clone(), false);
                }
                self.pending_undo = None;
                self.pending_undo_full = None;
                self.write_sent = false;
            }
            _ => {}
        }
        self.write = state;
    }

    /// Put the mask the device carried before the last apply back into the tick
    /// list. This edits the draft only; the key handler decides whether a
    /// revert is staged for review on top of it.
    pub fn band_undo(&mut self) -> Option<String> {
        if self.write.is_busy() || matches!(self.write, WriteState::Confirming(_)) {
            return None;
        }
        let mask = self.undo_mask.clone()?;
        let keep: Vec<u8> = mask
            .into_iter()
            .filter(|b| self.bands_supported.contains(&(*b as u32)))
            .collect();
        if keep.is_empty() {
            return None;
        }
        self.bands_selected = keep;
        // The highlighted preset no longer describes the tick list.
        self.preset_cursor = None;
        Some(format!(
            "undo → 0x{} ({} bands)",
            self.band_mask_hex(),
            self.bands_selected.len()
        ))
    }

    /// The payload that puts the device back where it was before the last
    /// apply, built from the four values saved at the confirmation. The mode
    /// decides whether `NetworkBand` goes out as the band mask (auto) or as the
    /// firmware's own all-bands mask: sending the mask under mode `00` narrows
    /// the network instead of restoring it.
    pub fn undo_payload(&self) -> Option<crate::router::bands::BandPayload> {
        let last = self.undo_full.as_ref()?;
        let all = self.snap.as_ref().and_then(|s| {
            s.network_bands_mask
                .clone()
                .or_else(|| s.all_bands_mask.clone())
        });
        let network_band = if last.net_mode == "00" {
            all.unwrap_or_else(|| last.mask.clone())
        } else {
            last.mask.clone()
        };
        Some(crate::router::bands::BandPayload {
            network_mode: last.net_mode.clone(),
            network_band,
            lte_band: last.mask.clone(),
            network_option: last.option.clone(),
        })
    }

    /// The same four values as an intent, so the confirmation dialog, the log
    /// line and the revert all speak about one write.
    pub fn undo_intent(&self) -> Option<WriteIntent> {
        let last = self.undo_full.as_ref()?;
        Some(WriteIntent::ApplyBands {
            mode: last.net_mode.clone(),
            bands: last.bands.clone(),
            mask: last.mask.clone(),
            option: last.option.clone(),
        })
    }

    /// Seconds left in the watch window, measured against `now` so a test can
    /// stand at any point in it. `None` once the window is over or was never
    /// opened: an expired window writes nothing at all.
    pub fn watch_secs_left(&self, now: Instant) -> Option<u64> {
        let until = self.watch_until?;
        let left = until.saturating_duration_since(now);
        (!left.is_zero()).then(|| left.as_secs() + 1)
    }

    /// The status-bar sentence, or nothing when no window is open.
    pub fn watch_line(&self) -> Option<String> {
        self.watch_line_at(Instant::now())
    }

    /// The same sentence measured against an injected clock, so the expired
    /// state is testable without waiting three minutes.
    pub fn watch_line_at(&self, now: Instant) -> Option<String> {
        let left = self.watch_secs_left(now)?;
        Some(format!("watching {left}s, u reverts"))
    }

    /// How old the displayed data is - the header turns this into `live`/`stale`.
    pub fn age(&self) -> Option<Duration> {
        self.last_ok.map(|t| t.elapsed())
    }

    /// How old the data of one tier is. `None` until that tier has answered, so
    /// the header can say nothing instead of saying zero.
    pub fn age_for(&self, tier: crate::worker::Tier) -> Option<Duration> {
        self.stamps.get(tier).map(|t| t.elapsed())
    }

    /// The frame that was just drawn is the frame the terminal holds.
    pub fn mark_drawn(&mut self) {
        self.needs_draw = false;
    }

    /// A key changed what the screen shows. The loop draws once per pass of the
    /// input queue, so a burst of keys still costs one frame, and no frame
    /// waits for the one second pulse that exists for the age text.
    pub fn mark_dirty(&mut self) {
        self.needs_draw = true;
    }

    /// The radio read has gone unanswered past [`late`] at this period.
    pub fn stale(&self) -> bool {
        self.age().is_some_and(|a| late(a, self.refresh_ms))
    }

    pub fn signal_quality(&self) -> &'static str {
        match &self.snap {
            Some(s) => match s.signal.rsrp_dbm {
                Some(v) => self.theme.rsrp_quality(v),
                None => "n/a",
            },
            None => "n/a",
        }
    }

    /// Clients in display order. Sorting never touches the snapshot itself, and
    /// the order is kept between frames: see `DerivedCache`.
    pub fn sorted_clients(&self) -> Vec<&Client> {
        let Some(s) = &self.snap else {
            return Vec::new();
        };
        let mut cache = self.derived.borrow_mut();
        let order = cache.ensure(&s.clients, self.client_sort);
        order.iter().filter_map(|&i| s.clients.get(i)).collect()
    }

    /// How many rows the display order holds, without building the list.
    pub fn sorted_len(&self) -> usize {
        let Some(s) = &self.snap else {
            return 0;
        };
        let mut cache = self.derived.borrow_mut();
        cache.ensure(&s.clients, self.client_sort).len()
    }

    pub fn selected_client(&self) -> Option<usize> {
        let len = self.sorted_len();
        if len == 0 {
            None
        } else {
            Some(self.client_sel.min(len - 1))
        }
    }

    /// Move the Clients cursor over the unified list the tab draws, and pin
    /// the device it lands on.
    pub fn client_cursor(&mut self, delta: isize) {
        let (sel, key) = {
            let rows = crate::ui::hosts_view::host_rows(self);
            if rows.is_empty() {
                return;
            }
            let at = self.selected_host(&rows).unwrap_or(0) as isize;
            let sel = (at + delta).clamp(0, rows.len() as isize - 1) as usize;
            (sel, rows[sel].key())
        };
        self.client_sel = sel;
        self.client_key = key;
    }

    /// The row of `rows` under the Clients cursor: the pinned device when the
    /// list holds it, else the fallback index.
    pub fn selected_host(&self, rows: &[crate::ui::hosts_view::HostRow]) -> Option<usize> {
        if rows.is_empty() {
            return None;
        }
        self.client_key
            .as_ref()
            .and_then(|key| rows.iter().position(|r| r.key().as_ref() == Some(key)))
            .or(Some(self.client_sel.min(rows.len() - 1)))
    }

    pub fn sort_next(&mut self) {
        self.client_sort = self.client_sort.next();
        self.client_sel = 0;
    }

    pub fn client_filter_next(&mut self) {
        self.client_filter = self.client_filter.next();
    }

    /// Whether a search or a filter narrows the Clients list.
    pub fn client_narrowed(&self) -> bool {
        self.client_filter != ClientFilter::All || !self.client_query.is_empty()
    }

    /// Esc on Clients: drop the search and the filter. `false` when neither
    /// was set, so the key can fall through.
    pub fn client_clear(&mut self) -> bool {
        let set = self.client_filter != ClientFilter::All || !self.client_query.is_empty();
        self.client_filter = ClientFilter::All;
        self.client_query.clear();
        set
    }

    /// Fold one client read into what this run has seen: who is listed, who
    /// has been missing for `CLIENT_GONE_AFTER` reads, whose IP moved. A list
    /// the firmware refused this time is not read as everyone leaving.
    pub fn note_clients_read(&mut self) {
        let Some(snap) = self.snap.as_ref() else {
            return;
        };
        // Each device is dated by its own list's read (`Snapshot::wifi_read_at`).
        let stamp = |read_at: u64| {
            if read_at > 0 {
                read_at
            } else {
                snap.generated_at
            }
        };
        let (wifi_at, wired_at) = (stamp(snap.wifi_read_at), stamp(snap.wired_read_at));
        let answered = |id: &str| !snap.unread.iter().any(|u| u == id);
        let wifi_read = !snap.unsupported.iter().any(|id| id == "clients") && answered("clients");
        let wired_read = snap.wired_hosts.is_some() && answered("wired");
        let mut now: std::collections::BTreeMap<String, (Option<String>, Option<String>, bool)> =
            Default::default();
        if wifi_read {
            for c in &snap.clients {
                if let Some(key) = mac_key(c.mac.as_deref()) {
                    now.entry(key)
                        .or_insert((c.name.clone(), c.ip.clone(), false));
                }
            }
        }
        for h in snap.wired_hosts.iter().flatten().filter(|_| wired_read) {
            if let Some(key) = mac_key(h.mac.as_deref()) {
                now.entry(key)
                    .or_insert((h.name.clone(), h.ip.clone(), true));
            }
        }
        let first = self.client_reads == 0;
        self.client_reads = self.client_reads.saturating_add(1);
        let mut events = Vec::new();
        let label = |name: &Option<String>| name.clone().unwrap_or_else(|| "(unnamed)".into());
        for (key, seen) in self.client_seen.iter_mut() {
            if now.contains_key(key) {
                continue;
            }
            let read = if seen.wired { wired_read } else { wifi_read };
            let at = if seen.wired { wired_at } else { wifi_at };
            seen.marks <<= 1;
            seen.unknown <<= 1;
            seen.reads = seen.reads.saturating_add(1);
            if !read {
                // A list the firmware did not send this time says nothing
                // about its devices: an unknown mark, never a miss.
                seen.unknown |= 1;
                seen.unknown_reads = seen.unknown_reads.saturating_add(1);
                continue;
            }
            seen.absent = seen.absent.saturating_add(1);
            seen.missed = seen.missed.saturating_add(1);
            if seen.missed == CLIENT_GONE_AFTER && !seen.gone {
                seen.gone = true;
                events.push(ClientEvent {
                    at,
                    kind: "left",
                    key: Some(key.clone()),
                    text: format!(
                        "{} · not listed for {} client reads",
                        label(&seen.name),
                        seen.missed
                    ),
                });
            }
        }
        let (mut n_wifi, mut n_wired) = (0, 0);
        for (key, (name, ip, wired)) in now {
            if wired {
                n_wired += 1;
            } else {
                n_wifi += 1;
            }
            let via = if wired { "LAN" } else { "Wi-Fi" };
            let at = if wired { wired_at } else { wifi_at };
            match self.client_seen.get_mut(&key) {
                Some(seen) => {
                    seen.marks = (seen.marks << 1) | 1;
                    seen.unknown <<= 1;
                    seen.reads = seen.reads.saturating_add(1);
                    seen.listed = seen.listed.saturating_add(1);
                    if seen.gone {
                        events.push(ClientEvent {
                            at,
                            kind: "back",
                            key: Some(key.clone()),
                            text: format!("{} · {via}", label(&name)),
                        });
                    }
                    if let (Some(old), Some(new)) = (&seen.ip, &ip) {
                        if old != new {
                            seen.changes = seen.changes.saturating_add(1);
                            events.push(ClientEvent {
                                at,
                                kind: "ip",
                                key: Some(key.clone()),
                                text: format!("{} · {old} → {new}", label(&name)),
                            });
                        }
                    }
                    seen.name = name;
                    seen.ip = ip.or(seen.ip.take());
                    seen.wired = wired;
                    seen.last_at = at;
                    seen.missed = 0;
                    seen.gone = false;
                }
                None => {
                    if !first {
                        events.push(ClientEvent {
                            at,
                            kind: "joined",
                            key: Some(key.clone()),
                            text: format!(
                                "{} · {via} · {}",
                                label(&name),
                                ip.as_deref().unwrap_or("no IP")
                            ),
                        });
                    }
                    self.client_seen.insert(
                        key,
                        ClientSeen {
                            name,
                            ip,
                            wired,
                            first_at: at,
                            last_at: at,
                            marks: 1,
                            reads: 1,
                            listed: 1,
                            ..Default::default()
                        },
                    );
                }
            }
        }
        if first {
            events.push(ClientEvent {
                // The later of the reads that answered; the frame time only
                // when neither did.
                at: [snap.wifi_read_at, snap.wired_read_at]
                    .into_iter()
                    .filter(|&t| t > 0)
                    .max()
                    .unwrap_or(snap.generated_at),
                kind: "start",
                key: None,
                text: format!(
                    "{} with a MAC · {n_wifi} Wi-Fi + {n_wired} LAN",
                    n_wifi + n_wired
                ),
            });
        }
        while self.client_seen.len() > CLIENT_SEEN_CAP {
            // The device listed longest ago leaves first, gone ones before
            // any that is still listed.
            let Some(oldest) = self
                .client_seen
                .iter()
                .min_by_key(|(_, s)| (!s.gone, s.last_at))
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            self.client_seen.remove(&oldest);
        }
        for event in events {
            self.client_events.push_front(event);
        }
        self.client_events.truncate(CLIENT_EVENTS_CAP);
    }

    /// Seconds this run has been watching the router.
    pub fn watching_secs(&self) -> u64 {
        self.started.elapsed().as_secs()
    }

    pub fn dash_cursor(&mut self, delta: isize) {
        let len = crate::ui::hosts_view::dash_rows(self).len() as isize;
        if len == 0 {
            self.dash_sel = 0;
            return;
        }
        self.dash_sel = (self.dash_sel as isize + delta).clamp(0, len - 1) as usize;
    }

    pub fn dash_filter_next(&mut self) {
        self.dash_filter = self.dash_filter.next();
        self.dash_sel = 0;
    }

    /// Open the row under the dashboard cursor in the Clients section, with
    /// that device still selected there. `false` when the table is empty.
    pub fn dash_open_client(&mut self) -> bool {
        let (key, ip) = {
            let rows = crate::ui::hosts_view::dash_rows(self);
            let Some(row) = rows.get(self.dash_sel) else {
                return false;
            };
            (row.key(), row.ip().map(str::to_string))
        };
        if let Some(i) = self
            .sorted_clients()
            .iter()
            .position(|c| ip.is_some() && c.ip == ip)
        {
            self.client_sel = i;
        }
        // The Clients list must show the row the dashboard opened.
        self.client_filter = ClientFilter::All;
        self.client_query.clear();
        self.client_key = key;
        self.tab = Tab::Clients;
        true
    }

    /// One endpoint read finished (or started). A new scan is announced by the
    /// first phase starting again, which clears the previous scan's `Done`s.
    pub fn on_phase(&mut self, phase: Phase, state: PhaseState) {
        if state == PhaseState::Running && phase == Phase::ALL[0] {
            self.phases = [PhaseState::Waiting; 10];
        }
        self.phases[phase.index()] = state;
    }

    /// `(done, total)` for the current scan.
    pub fn phase_progress(&self) -> (usize, usize) {
        let done = self
            .phases
            .iter()
            .filter(|state| **state == PhaseState::Done)
            .count();
        (done, Phase::ALL.len())
    }

    /// The phase being read right now, if any.
    pub fn current_phase(&self) -> Option<Phase> {
        Phase::ALL
            .iter()
            .copied()
            .find(|phase| self.phases[phase.index()] == PhaseState::Running)
    }

    pub fn is_scanning(&self) -> bool {
        self.current_phase().is_some()
    }

    /// Which report mode `e` will write. Never defaults to `full`.
    pub fn report_redaction(&self) -> crate::report::Redaction {
        crate::report::Redaction {
            identity: self.report_identity,
        }
    }

    pub fn note(&mut self, msg: impl Into<String>) {
        self.notice = Some((msg.into(), Instant::now()));
    }

    /// The UI never holds an unbounded limit: the confirmation modal and the
    /// run itself read the same clamped values.
    pub fn set_speed_cfg(&mut self, cfg: crate::config::Speedtest) {
        self.speed_cfg = cfg.sanitised();
    }

    /// `T` asks once: the test spends the user's data.
    pub fn begin_speed_test(&mut self) -> bool {
        if self.speed_running {
            self.note("a speed test is already running");
            return false;
        }
        if self.dns.busy() {
            self.note("a DNS measurement is running: x on the DNS tab stops it");
            return false;
        }
        // Monitoring jobs pause for the test (`monitor_pause`); a manual run
        // or the router ping has to finish first.
        if self.net.used() > self.net.monitoring() {
            self.note("finish host probes before starting the speed test");
            return false;
        }
        self.speed_confirm = true;
        true
    }

    /// Starts a run and hands back what the worker needs: the id to tag its
    /// events with, the clamped config, and a flag no earlier run can touch.
    pub fn start_speed_test(
        &mut self,
    ) -> (u64, crate::config::Speedtest, std::sync::Arc<AtomicBool>) {
        self.speed_confirm = false;
        self.speed_run += 1;
        self.speed_cancel = std::sync::Arc::new(AtomicBool::new(false));
        self.speed_running = true;
        self.net.rates.clear();
        self.net.rate_avg.clear();
        // The inspector indexes the rates it was opened on; a new run empties
        // them, so an index into the old series points at nothing.
        self.net.speed_inspect = None;
        self.speed_recovery = false;
        self.net.log(
            self.net.now(),
            format!("Host speed #{} started", self.speed_run),
        );
        self.speed_started = Some(Instant::now());
        self.speed_error = None;
        self.speed_peak_dl = 0;
        self.speed_peak_ul = 0;
        self.speed_band_at_start = self.snap.as_ref().and_then(|s| s.signal.band.clone());
        self.speed_progress = Some(crate::speedtest::SpeedProgress {
            phase: crate::speedtest::Phase::Download,
            bytes: 0,
            rate_bps: 0.0,
        });
        self.speed_meter = Default::default();
        self.net.monitor_pause();
        self.speed_wall_start = self.net.now();
        (
            self.speed_run,
            self.speed_cfg.clone(),
            std::sync::Arc::clone(&self.speed_cancel),
        )
    }

    /// `Esc` during a run: both readers stop at their next chunk, and the
    /// thread still reports what it already measured.
    pub fn cancel_speed_test(&mut self) {
        if self.speed_running {
            self.speed_cancel.store(true, Ordering::Relaxed);
            self.note("stopping the speed test");
        }
    }

    /// A thread that dies without answering must not leave the panel spinning.
    /// The budget is `speedtest::worst_case_secs`, the same sum the agent's
    /// timeouts are built from: a shorter one would call a live thread dead.
    pub fn speed_watchdog(&mut self) {
        let Some(started) = self.speed_started else {
            return;
        };
        if self.speed_running && crate::worker::recovering(self.speed_run, &self.speed_cancel) {
            self.speed_recovery = true;
        }
        let limit = Duration::from_secs(crate::speedtest::worst_case_secs(&self.speed_cfg));
        if self.speed_running && started.elapsed() > limit {
            // Stop the thread it gave up on and retire its id, so a late
            // answer under the same id is refused by `on_speed_done`.
            self.speed_cancel.store(true, Ordering::Relaxed);
            self.speed_run = self.speed_run.wrapping_add(1);
            self.speed_running = false;
            self.speed_recovery = false;
            self.speed_started = None;
            self.speed_progress = None;
            self.net.monitor_resume();
            self.speed_meter.ended = Some("Failed");
            let msg = "the test stopped answering; try again".to_string();
            self.speed_error = Some(msg.clone());
            self.note(msg);
        }
    }

    /// A zero-byte tick only marks a phase boundary for the latency timeline;
    /// the gauge keeps the last tick that carried data.
    /// The rate is placed at the time the speed thread measured the tick;
    /// the drain clock is the fallback for a tick it did not stamp.
    pub fn on_speed_progress(&mut self, run: u64, p: crate::speedtest::SpeedProgress) {
        let mono = crate::worker::produced_at(run, &p).unwrap_or_else(|| {
            self.speed_started
                .map_or(0, |t| t.elapsed().as_millis() as u64)
        });
        self.on_speed_progress_at(run, p, mono)
    }

    /// `on_speed_progress` with the tick's monotonic time since the run began.
    pub fn on_speed_progress_at(
        &mut self,
        run: u64,
        p: crate::speedtest::SpeedProgress,
        mono: u64,
    ) {
        if self.speed_running && run == self.speed_run {
            // The plot shows the interval rate from byte deltas: the reported
            // rate is the phase average, which hides a drop. A zero-byte tick
            // reaches the meter too: it opens a phase or resets a counter,
            // and the meter takes it as a baseline, never as a rate.
            if let Some(mbps) = self.speed_meter.tick(p.phase, p.bytes, mono) {
                if self.net.rates.len() >= 256 {
                    self.net.rates.pop_front();
                    self.net.rate_avg.pop_front();
                }
                self.net
                    .rates
                    .push_back((self.speed_wall_start + mono, mbps, p.phase));
                self.net.rate_avg.push_back((
                    self.speed_meter.average.unwrap_or(mbps),
                    self.speed_meter.segment,
                ));
            }
            // The gauge keeps the last tick that carried data.
            if p.bytes > 0 {
                self.speed_progress = Some(p);
            }
        }
    }

    /// What one direction of the speed test shows, the same on every page:
    /// live only while its own transfer runs, the transfer's own result once
    /// the run is over, the sampled figures of a run that failed, and the
    /// newest saved test when no run happened in this session.
    pub(crate) fn speed_figure(&self, dir: crate::speedtest::Phase) -> SpeedFigure {
        use crate::speedtest::Phase;
        let m = &self.speed_meter;
        let sampled = if m.phase == Some(dir) {
            Some((m.average, m.peak))
        } else {
            m.last_phase.filter(|l| l.0 == dir).map(|l| (l.1, l.2))
        };
        if self.speed_running {
            if !self.speed_recovery && m.phase == Some(dir) {
                return SpeedFigure::Live {
                    now: m.current,
                    avg: m.average,
                };
            }
            return match sampled {
                Some((avg, _)) => SpeedFigure::Run { avg },
                None => SpeedFigure::None,
            };
        }
        let saved = || match crate::history::latest_saved(&self.history) {
            Some(e) if dir == Phase::Download => SpeedFigure::Saved {
                mbps: e.download_bps / 1e6,
            },
            Some(e) if !e.cfg_download_only && (e.upload_bps > 0. || e.bytes_up > 0) => {
                SpeedFigure::Saved {
                    mbps: e.upload_bps / 1e6,
                }
            }
            _ => SpeedFigure::None,
        };
        let Some(ended) = m.ended else {
            return saved();
        };
        let result = self
            .speed
            .as_ref()
            .filter(|_| self.speed_result_run == Some(self.speed_run));
        match result {
            Some(r) => {
                let (bps, bytes) = match dir {
                    Phase::Download => (r.download_bps, r.down_bytes),
                    Phase::Upload => (r.upload_bps, r.up_bytes),
                };
                if bytes == 0 {
                    return SpeedFigure::None;
                }
                SpeedFigure::Result {
                    mbps: bps / 1e6,
                    sampled: sampled.and_then(|s| s.0),
                    partial: ended != "Completed" || r.partial,
                }
            }
            // Nothing of this run to show: the newest saved test, named so.
            None => match sampled {
                Some((avg, _)) => SpeedFigure::Stopped { avg, how: ended },
                None => saved(),
            },
        }
    }

    /// The transfers ended and the run moved on to the recovery pings.
    pub fn on_speed_recovery(&mut self, run: u64) {
        if self.speed_running && run == self.speed_run {
            self.speed_recovery = true;
        }
    }

    /// The footer keys of the Network tab: each sub-page names the keys its
    /// handler accepts, as the approved designs list them. Classic keeps the
    /// tab's own line.
    pub fn network_hints(&self) -> &'static str {
        match self.net.page_kind() {
            Some(page) if !self.net.classic => crate::keys::page_hints(page, self.net.topo.view),
            _ => Tab::Network.hints(),
        }
    }

    /// Close the interactive recording: write the samples no frame had room
    /// for, then say what the file holds. `*` calls it, and so does the end
    /// of the session, so a quit with REC on the bar never drops samples
    /// without a word. Nothing happens when no recording runs.
    pub fn stop_recording(&mut self) {
        let Some(mut r) = self.recorder.take() else {
            return;
        };
        // Samples ride on a frame. A stop before the first router frame
        // anchors one on the last genuine reading, dated when it was read;
        // with no reading there is nothing to carry them, and nothing is
        // invented.
        let mut anchor = None;
        if r.frames == 0 {
            if let Some(snap) = self.snap.clone() {
                let now = crate::record::now_unix();
                let at = self
                    .last_ok
                    .map_or(now, |t| now.saturating_sub(t.elapsed().as_secs()));
                anchor = r
                    .frame(at, snap, self.net.all_samples(), self.net.phase_spans())
                    .err();
            }
        }
        let left = {
            let held: Vec<_> = self.net.all_samples().collect();
            let spans: Vec<_> = self.net.phase_spans().collect();
            r.drain_pending(held.iter().copied(), spans.iter().copied())
        };
        if r.discard_empty() {
            self.note(match anchor {
                Some(e) => format!("recording discarded: {e}; {left} samples not written"),
                None => {
                    format!("recording discarded: no router reading to attach {left} samples to")
                }
            });
            return;
        }
        self.note(format!(
            "recording stopped: {} frames, {} bytes in {}{}",
            r.frames,
            r.bytes,
            r.path.display(),
            match (left, r.truncated) {
                (0, 0) => String::new(),
                (0, lost) => format!("; {lost} samples lost before their turn"),
                (left, lost) if lost > left => {
                    format!("; {left} samples not written, {lost} lost in all")
                }
                (left, _) => format!("; {left} samples not written"),
            }
        ));
    }

    /// `*` on the Network tab: start or stop the interactive recording.
    /// Never in a replay or a preview, which have nothing live to record.
    pub fn toggle_recording(&mut self) {
        if self.recorder.is_some() {
            self.stop_recording();
            return;
        }
        if self.net.replay.is_some() || self.net.preview {
            self.note("nothing live to record here");
            return;
        }
        match crate::record::Recorder::start(
            &crate::record::default_dir(),
            crate::record::now_unix(),
        ) {
            Ok(r) => {
                let held = self.net.all_samples().count();
                self.note(format!(
                    "recording to {}{}",
                    r.path.display(),
                    if held > 0 {
                        format!("; the {held} samples measured before stay out")
                    } else {
                        String::new()
                    }
                ));
                self.recorder = Some(r);
            }
            Err(e) => self.note(format!("recording not started: {e}")),
        }
    }

    pub fn on_speed_done(&mut self, run: u64, out: Result<SpeedRun, String>) {
        if run != self.speed_run {
            // A run that was replaced by the watchdog still reports; its
            // numbers are stale by definition.
            return;
        }
        let attempts = crate::worker::take_speed_samples(run);
        self.net.monitor_resume();
        self.speed_running = false;
        self.speed_recovery = false;
        self.speed_started = None;
        self.speed_progress = None;
        let result = if self.speed_cancel.load(Ordering::Relaxed) {
            "Cancelled"
        } else if out.is_err() {
            "Failed"
        } else if out.as_ref().is_ok_and(|r| r.result.partial) {
            "Partial"
        } else {
            "Completed"
        };
        self.speed_meter.ended = Some(result);
        self.net
            .log(self.net.now(), format!("Host speed #{run} {result}"));
        match out {
            Ok(SpeedRun {
                result: mut r,
                elapsed,
                pings,
            }) => {
                if self.speed_peak_dl > 0 {
                    let seen =
                        crate::speedtest::rate_bps(self.speed_peak_dl, Duration::from_secs(1));
                    if r.download_bps > 20.0 * seen {
                        // Formatted here, not through the UI helper: `app` must
                        // not depend on a render module to build a note.
                        r.note = Some(format!(
                            "the device counter did not see this rate: {:.1} Mbps against {:.1} Mbps it reported",
                            r.download_bps / 1e6,
                            seen / 1e6
                        ));
                    }
                }
                let label = if r.partial {
                    "speed test, partial"
                } else {
                    "speed test"
                };
                // `*_bps` is bits per second, so this division is the Mbps one.
                self.note(format!(
                    "{label}: down {:.1} Mbps · up {:.1} Mbps",
                    r.download_bps / 1e6,
                    r.upload_bps / 1e6
                ));
                self.log(LogLevel::Info, "speed test finished");
                // The context first: the row records the radio this run saw,
                // and `record_speed` reads it from the same place the UI does.
                self.speed_context = self.radio_now();
                if let Some(l) = &pings.latency {
                    let base = self.net.now().saturating_sub(elapsed.as_millis() as u64);
                    for span in &l.timeline.spans {
                        self.net.phase(base, span)
                    }
                }
                // The attempts behind the phase marks. Their run ids start
                // at `SPEED_RUN_BASE`, so they never join a manual run's line.
                for s in attempts {
                    self.net.ingest(s);
                }
                self.record_speed(&r, elapsed, &pings);
                self.speed = Some(r);
                self.speed_result_run = Some(run);
            }
            Err(e) => {
                self.speed_error = Some(e.clone());
                self.log(LogLevel::Warn, format!("speed test failed: {e}"));
                self.note(format!("speed test failed: {e}"));
            }
        }
    }

    /// Re-derive the incident list from the logs on disk. Pure derivation: this
    /// reads files and writes nothing, so calling it while the TUI runs is safe.
    pub fn load_incidents(&mut self) {
        self.incidents = crate::incidents::detect(&crate::incidents::Source::load());
    }

    /// Read the cells catalog from disk, once, to seed the Align ledger. It is
    /// loaded at start and never on a timer and never while a frame is drawn: a
    /// tab that reads a file to render would pay for that read on every
    /// keystroke. From the seed on, `on_snapshot` folds each radio read in.
    ///
    /// A platform with no data dir and a damaged document both leave the ledger
    /// empty, and the reason is noted rather than drawn as "no cell was ever
    /// seen".
    pub fn load_cells(&mut self) {
        let Some(path) = crate::cells::cells_path() else {
            return;
        };
        let (records, warning) = crate::cells::read_records(&path);
        self.cells_seen = records;
        // The same switch that keeps `record_cell` off the disk keeps the ledger
        // as loaded: with no catalog written, a folded read would be a cell the
        // store never kept.
        if std::env::var_os("ROUTWATCH_DISABLE_SIGNAL_LOG").is_none() {
            self.cells_live = Some(Instant::now());
        }
        if let Some(warning) = warning {
            self.note(warning);
        }
    }

    /// Re-derive the drift guard from the signal log. A read of history: the one
    /// file this writes is an alert event, and only when the alert is new for
    /// this cell and this local day.
    pub fn load_guard(&mut self) {
        let now = unix_now();
        self.load_guard_at(now);
    }

    /// The same read with the clock named instead of read. The guard groups rows
    /// by local day and asks for six hours of the current one, so a test that
    /// writes a day of its own cannot go through the wall clock: before 06:00
    /// local no day yet holds the six hours a verdict needs.
    pub(crate) fn load_guard_at(&mut self, now: u64) {
        let Some(log) = crate::signal_history::path() else {
            return;
        };
        let rows = crate::signal_history::load(&log).rows;
        self.guard = crate::advisor::drift_guard(&rows, now);
        let c = &self.guard.cell;
        let (Some(earfcn), Some(pci)) = (c.earfcn_dl, c.pci) else {
            return;
        };
        if !c.alert {
            self.guard_alerted = None;
            return;
        }
        let day = crate::signal_history::local_stamp(now)
            .get(0..10)
            .unwrap_or_default()
            .to_string();
        let key = (earfcn, pci, day);
        if self.guard_alerted.as_ref() == Some(&key) {
            return;
        }
        self.guard_alerted = Some(key);
        let detail = format!(
            "cell {earfcn}/{pci}: today's best {:.1} dB is {:.1} dB under the {:.1} dB baseline of {} complete day(s)",
            c.today_best_db.unwrap_or(0.0),
            c.drift_db.unwrap_or(0.0),
            c.baseline_db.unwrap_or(0.0),
            c.days
        );
        if let Some(events) = crate::events::path() {
            let e = crate::events::ObsEvent::new(
                crate::events::EventKind::Signal,
                "guard",
                now,
                "drift",
                Some(detail),
            );
            let _ = crate::events::append(&events, &e);
        }
    }

    /// True while a recording plays. A recording keeps snapshots and Network
    /// data only: read timings, client reads and writes do not exist in it, so
    /// a panel built on them says "not recorded" instead of "not yet".
    pub fn replaying(&self) -> bool {
        self.net.replay.is_some()
    }

    /// The figure a manual budget reset stands on, and which counter it is
    /// (`true` for the month counter). A read that did not carry the counter
    /// the ledger counts has no figure: a reset on its placeholder 0 would book
    /// the whole counter as used on the next sound read, so it is refused. A
    /// month counter held after its latest read failed is shown, not reset on.
    pub fn reset_sample(&self) -> Result<(u64, bool), &'static str> {
        let Some(s) = self.snap.as_ref() else {
            return Err("no sample yet: nothing to reset against");
        };
        if self.quota_unknown(s)
            || (s.quota.is_none() && s.traffic.totals_missing)
            || s.unread.iter().any(|id| id == "quota")
        {
            return Err("counter not read: nothing to reset against");
        }
        Ok((
            crate::usage::source_total(&s.traffic, s.quota.as_ref()),
            s.quota.is_some(),
        ))
    }

    /// A snapshot without the month counter on a ledger that counts against it,
    /// while the firmware never refused the counter: the read failed, the
    /// counter was not withdrawn. A refusal names `quota` in `unsupported`
    /// (`headless::note_unsupported`), and only a refusal may switch the
    /// ledger to the lifetime counters.
    pub fn quota_unknown(&self, snap: &Snapshot) -> bool {
        // A month counter the read did not carry counts as unknown here
        // (`Quota::month_missing`).
        snap.quota.as_ref().is_some_and(|q| q.month_missing)
            || (snap.quota.is_none()
                && self.usage.source == 1
                && !snap.unsupported.iter().any(|id| id == "quota"))
    }

    /// The two budget thresholds, each written to the observation log once per
    /// cycle. The flags live in the ledger, so a restart does not report the same
    /// crossing again, and the write needs `usage_path`: `preview` and `status`
    /// run without one, and a preview frame never touches the disk.
    pub fn note_budget(&mut self, snap: &Snapshot, now: u64) {
        if self.usage_path.is_none() || self.budget_gb <= 0.0 {
            return;
        }
        let used = crate::usage::used(&snap.traffic, snap.quota.as_ref(), &self.usage);
        let budget_bytes = (self.budget_gb * 1024.0 * 1024.0 * 1024.0) as u64;
        // The crossings are judged on the figure every surface prints, so the
        // log cannot stay silent while the Traffic tab says over.
        let verdict = crate::usage::BudgetVerdict::new(
            used,
            crate::usage::cycle_beyond_baseline(&self.usage, snap.quota.as_ref()),
            budget_bytes,
        );
        // A budget below one byte is no budget: its fraction would be infinite.
        let Some(frac) = verdict.fraction() else {
            return;
        };
        let outcome = if frac >= 0.95 && !self.usage.thr_95 {
            "95"
        } else if frac >= 0.80 && !self.usage.thr_80 {
            "80"
        } else {
            return;
        };
        self.usage.thr_80 = true;
        if outcome == "95" {
            self.usage.thr_95 = true;
        }
        self.usage_dirty = true;
        let counted = crate::usage::counted_at(snap.quota.as_ref(), now);
        let p = crate::usage::projection(&self.usage, counted, used, budget_bytes);
        let detail = Some(budget_detail(
            verdict.counted,
            budget_bytes,
            &p,
            verdict.whole_cycle,
        ));
        if let Some(events) = crate::events::path() {
            let e = crate::events::ObsEvent::new(
                crate::events::EventKind::Budget,
                "app",
                now,
                outcome,
                detail,
            );
            let _ = crate::events::append(&events, &e);
        }
    }

    /// Read the ledger and trim it. Called by the TUI only, never by `App::new`,
    /// so unit tests touch no disk.
    pub fn load_history(&mut self) {
        let Some(path) = self.history_path.clone() else {
            self.history_warn = Some("no data dir; speed history is off".into());
            return;
        };
        let loaded = crate::history::load(&path);
        if loaded.total > crate::history::KEEP {
            if let Err(e) = crate::history::compact_if_needed(&path, crate::history::KEEP) {
                self.log(LogLevel::Warn, format!("speed history not trimmed: {e}"));
            }
        }
        self.history_total = loaded.total;
        self.history = loaded.rows;
        if let Some(w) = &loaded.warn {
            self.log(LogLevel::Warn, w.clone());
        }
        self.history_warn = loaded.warn;
        self.history_writable = loaded.writable;
    }

    /// One row per finished run. A run that failed spent no bytes of its own,
    /// so it is not a measurement and is not stored.
    fn record_speed(
        &mut self,
        result: &crate::speedtest::SpeedResult,
        elapsed: Duration,
        pings: &crate::history::Pings,
    ) {
        let (Some(path), true) = (self.history_path.clone(), self.history_writable) else {
            return;
        };
        let ctx = self.speed_context.clone().unwrap_or_default();
        let radio = crate::history::Radio {
            net_type: Some(ctx.net_type.clone()).filter(|s| !s.is_empty()),
            band: Some(ctx.band.clone()).filter(|s| !s.is_empty() && s != "-"),
            band_at_start: ctx.band_at_start.clone(),
            rsrp_dbm: ctx.rsrp_dbm,
            rsrq_db: ctx.rsrq_db,
            sinr_db: ctx.sinr_db,
        };
        let entry = crate::history::Entry::from_result(
            result,
            &self.speed_cfg,
            crate::history::Source::Tui,
            Some(&radio),
            pings.clone(),
            elapsed.as_millis() as u64,
            unix_now(),
        );
        match crate::history::append(&path, &entry) {
            Ok(()) => {
                self.history_total += 1;
                self.history.insert(0, entry);
                self.history.truncate(crate::history::KEEP);
                self.net.history_index = 0;
                self.history_warn = None;
            }
            Err(e) => {
                let msg = format!("speed history not saved: {e}");
                self.log(LogLevel::Warn, msg.clone());
                self.history_warn = Some(msg);
            }
        }
    }

    fn radio_now(&self) -> Option<SpeedContext> {
        let s = self.snap.as_ref()?;
        let accept = crate::network::radio::RADIO_ACCEPT_RANGE;
        Some(SpeedContext {
            net_type: s.connection.net_type.clone(),
            // `band` is the label ("LTE B3"); `earfcn` is the channel number and
            // would print a bare integer where a band belongs (`src/model.rs:35`).
            band_at_start: self.speed_band_at_start.clone(),
            band: s.signal.band.clone().unwrap_or_else(|| "-".into()),
            // The context a speed row keeps for later comparison: a value no
            // UE can report is left out like everywhere else.
            rsrp_dbm: s.signal.rsrp_dbm.filter(|v| accept.rsrp_dbm.holds(*v)),
            rsrq_db: s.signal.rsrq_db.filter(|v| accept.rsrq_db.holds(*v)),
            sinr_db: s.signal.sinr_db.filter(|v| accept.sinr_db.holds(*v)),
            router_peak_dl: self.speed_peak_dl,
            router_peak_ul: self.speed_peak_ul,
        })
    }

    /// The answer for TUI ping `run`; one for a replaced run is dropped.
    pub fn set_ping(&mut self, run: crate::network::ProbeRunId, outcome: PingOutcome) {
        if !self.ping_runs.finish(run) {
            return;
        }
        let level = if outcome.ok {
            LogLevel::Info
        } else {
            LogLevel::Warn
        };
        self.log(level, format!("ping {} · {}", outcome.host, outcome.detail));
        self.note(format!("ping {} · {}", outcome.host, outcome.detail));
        self.ping = Some(outcome);
    }

    /// Transient message shown in the status bar for a few seconds.
    pub fn live_notice(&self) -> Option<&str> {
        self.notice
            .as_ref()
            .filter(|(_, at)| at.elapsed().as_secs() < 8)
            .map(|(m, _)| m.as_str())
    }

    /// Enter on a list in the menu: the menu closes and the list opens.
    pub fn open_list(&mut self, kind: crate::viewers::ListKind) {
        self.menu = None;
        let mut l = crate::viewers::ListState::new(kind);
        // TARGETS opens on the stream the page reads.
        if kind == crate::viewers::ListKind::ProbeTargets {
            l.pin = self
                .net
                .key()
                .map(|k| crate::viewers::RowKey::Id(crate::viewers::target_id(k)));
        }
        self.list = Some(l);
        self.list_top.set(0);
        crate::viewers::repin(self);
    }

    /// Open the form of `kind` over the screen, its fields filled from the
    /// session; the menu and a list close, as one window is open at a time.
    pub fn open_form(&mut self, kind: crate::viewers::FormKind) {
        self.menu = None;
        self.list = None;
        self.form = Some(crate::viewers::new_form(self, kind));
    }

    /// Open the choice window of `kind` on the value in force.
    pub fn open_choice(&mut self, kind: crate::viewers::ChoiceKind) {
        self.menu = None;
        self.list = None;
        self.form = None;
        let (_, sel) = crate::viewers::choice_values(self, kind);
        self.choice = Some(crate::viewers::ChoiceState { kind, sel });
    }

    /// `:` on the screen: the menu of this tab's lists and commands, on its
    /// first row.
    pub fn open_menu(&mut self) {
        let rows = crate::keys::menu_rows(self);
        self.menu = Some(crate::viewers::MenuState { sel: 0, rows });
    }

    pub fn open_input(&mut self, kind: InputKind) {
        let (label, value) = match kind {
            InputKind::Target => ("probe target", String::new()),
            InputKind::PingHost => (
                "ping host",
                self.ping
                    .as_ref()
                    .map(|p| p.host.clone())
                    .unwrap_or_else(|| "1.1.1.1".to_string()),
            ),
            InputKind::Dns => {
                let (p, s) = self
                    .snap
                    .as_ref()
                    .and_then(|s| s.dns.as_ref())
                    .map(|d| {
                        (
                            d.primary.clone().unwrap_or_default(),
                            d.secondary.clone().unwrap_or_default(),
                        )
                    })
                    .unwrap_or_default();
                ("dns primary,secondary", format!("{p},{s}"))
            }
            InputKind::DnsTestName => ("dns test name", self.dns.name.clone()),
            InputKind::RestartConfirm => ("type REBOOT to restart the router", String::new()),
            InputKind::ClientSearch => ("search name, IP or MAC", self.client_query.clone()),
            InputKind::HelpSearch => ("search the help", String::new()),
            InputKind::ListSearch => (
                "search the list",
                self.list
                    .as_ref()
                    .map(|l| l.query.clone())
                    .unwrap_or_default(),
            ),
        };
        self.input = Some(Input { kind, label, value });
    }

    pub fn input_push(&mut self, c: char) {
        if let Some(input) = &mut self.input {
            if input.value.chars().count() < 64 {
                input.value.push(c);
            }
        }
    }

    pub fn input_backspace(&mut self) {
        if let Some(input) = &mut self.input {
            input.value.pop();
        }
    }

    /// Close the input and return what was typed, so the caller can dispatch.
    pub fn input_take(&mut self) -> Option<(InputKind, String)> {
        let input = self.input.take()?;
        Some((input.kind, input.value.trim().to_string()))
    }

    /// Turn a typed "primary,secondary" into a confirmable intent.
    pub fn begin_dns_confirm(&mut self, raw: &str) -> Result<(), String> {
        let (primary, secondary) = parse_dns_pair(raw)?;
        self.write = WriteState::Confirming(WriteIntent::SetDns { primary, secondary });
        Ok(())
    }

    /// Why no DNS measurement may start now, for `m` and the DNS form alike.
    pub fn dns_refusal(&self) -> Option<&'static str> {
        if self.net.preview || self.net.replay.is_some() {
            Some("a preview or replay never measures DNS")
        } else if self.speed_running || self.speed_confirm {
            Some("a speed test is running: measure DNS after it")
        } else {
            None
        }
    }

    /// `m` on the DNS tab. Every refusal is a note, and nothing was sent then.
    pub fn begin_dns_measure(&mut self) {
        let started = match self.dns_refusal() {
            Some(why) => Err(why.to_string()),
            None => self.dns.start(),
        };
        match started {
            Ok(()) => self.note("measuring DNS · x stops"),
            Err(why) => self.note(why),
        }
    }

    /// Take the result of a DNS run that ended; true when the screen changed.
    pub fn drain_dns(&mut self) -> bool {
        match self.dns.drain(crate::network::unix_ms_now()) {
            None => return false,
            Some(Ok(())) => self.note("DNS measured"),
            Some(Err(why)) => self.note(why),
        }
        true
    }

    /// Folds the preset list ([`DnsInfo::editable`](crate::model::DnsInfo)).
    pub fn dns_setting_hidden(&self) -> bool {
        let dns = self.snap.as_ref().and_then(|s| s.dns.as_ref());
        dns.and_then(|d| d.editable) == Some(false)
    }

    pub fn dns_preset_move(&mut self, delta: isize) {
        let len = DNS_PRESETS.len() as isize;
        if len == 0 {
            return;
        }
        self.dns_preset = (self.dns_preset as isize + delta).clamp(0, len - 1) as usize;
    }

    pub fn dns_preset_is_custom(&self) -> bool {
        matches!(
            DNS_PRESETS.get(self.dns_preset).map(|(_, p)| p),
            Some(DnsPreset::Custom)
        )
    }

    /// Turn the highlighted preset into a confirmable intent (writes need `y`).
    /// Returns false for the Custom row: the caller opens the text prompt.
    pub fn begin_dns_preset(&mut self) -> bool {
        if self.write.is_busy() {
            return false;
        }
        match DNS_PRESETS.get(self.dns_preset).map(|(_, p)| p) {
            Some(DnsPreset::Automatic) => {
                self.write = WriteState::Confirming(WriteIntent::ResetDns);
                true
            }
            Some(DnsPreset::Servers(primary, secondary)) => {
                self.write = WriteState::Confirming(WriteIntent::SetDns {
                    primary: (*primary).to_string(),
                    secondary: (*secondary).to_string(),
                });
                true
            }
            _ => false,
        }
    }

    pub fn begin_dns_reset(&mut self) {
        if self.write.is_busy() {
            return;
        }
        self.write = WriteState::Confirming(WriteIntent::ResetDns);
    }

    /// The renew is a real write that drops the link, so it opens the same confirm
    /// the band and DNS writes use: the key handler decides whether writing is
    /// allowed at all, and this one only refuses a second write at once.
    pub fn begin_renew_confirm(&mut self) {
        if self.write.is_busy() {
            return;
        }
        self.write = WriteState::Confirming(WriteIntent::RenewIp);
    }
}

/// Typed-confirmation guard: only the exact word unlocks a restart.
pub fn restart_allowed(typed: &str) -> bool {
    typed == App::restart_word()
}

/// Sort addresses numerically, not lexically (192.168.8.104 < 192.168.8.20 is wrong).
pub(crate) fn ip_key(ip: &str) -> (u32, u32, u32, u32) {
    let mut parts = ip.split('.').map(|p| p.parse::<u32>().unwrap_or(0));
    (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    )
}

/// One rate-ring sample: the measured bytes per second, or NaN when the read
/// carried no rate. NaN keeps the slot, so the ring's timing stays aligned
/// with `history_at`, and every view treats it as a gap: no zero mark, no
/// part in an average, a peak or a percentile.
pub fn rate_sample(bytes: u64, missing: bool) -> f64 {
    if missing {
        f64::NAN
    } else {
        bytes as f64
    }
}

/// Seconds since the epoch, for a result's age. Clock jumps are not an error.
pub fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// An answer is late after three periods, the period counted as no less than
/// two seconds: the signal read is bimodal on H122-373 (WEBUI 11.0.2.21,
/// measured 2026-11-19: p95 1575 ms, max 1640 ms), so a 600 ms period with a bare 1.8 s
/// rule would flag the firmware's own tail as a dead session. The header and
/// every FRESHNESS row use this one rule.
pub(crate) fn late(age: Duration, period_ms: u64) -> bool {
    age.as_millis() > u128::from(period_ms.max(2_000)) * 3
}

/// The frozen snapshot every render and state test starts from. Public so the
/// UI tests draw the same app the state tests build.
#[cfg(test)]
pub(crate) fn fixture_snap() -> crate::model::Snapshot {
    serde_json::from_str(include_str!("../fixtures/sample-snapshot.json")).expect("fixture")
}

/// The detail of a budget event: coverage uses the words `routwatch budget` and
/// the Traffic panel print, so the log and the screen name one state alike; the
/// rate and the cycle basis pass through unchanged.
fn budget_detail(
    counted: u64,
    budget_bytes: u64,
    p: &crate::usage::Projection,
    whole_cycle: bool,
) -> String {
    let coverage = crate::usage::coverage_word(p.coverage);
    let rate = p
        .per_day
        .map(|r| format!("{r} B/day"))
        .unwrap_or_else(|| "no rate".into());
    let basis = if whole_cycle {
        "; router month, whole cycle"
    } else {
        ""
    };
    format!("used {counted} of {budget_bytes} bytes; {coverage}; {rate}{basis}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recording_fixture(n: u32, snapshot: bool) -> (App, std::path::PathBuf) {
        let mut app = fixture_app();
        if snapshot {
            app.on_snapshot(fixture_snap(), 0);
            app.last_ok = Some(Instant::now());
        }
        app.net.target("192.0.2.10").unwrap();
        let target = app.net.key().unwrap().target.clone();
        for i in 1..=n {
            app.net.ingest(crate::network::NetworkSample::new(
                crate::network::ProbeRunId(1),
                i,
                target.clone(),
                None,
                crate::network::ProbeKind::Icmp,
                crate::network::MeasureSource::Tui,
                crate::network::MeasurePhase::Standalone,
                1_000_000 + u64::from(i) * 1000,
                0,
                crate::network::ProbeOutcome::Success,
                Some(f64::from(i)),
            ));
        }
        let dir = std::env::temp_dir().join(format!(
            "routwatch-test-first-frame-{}-{n}-{snapshot}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let mut r = crate::record::Recorder::start(&dir, 1).unwrap();
        r.since_ms = 0;
        let path = r.path.clone();
        app.recorder = Some(r);
        (app, path)
    }

    fn last_note(app: &App) -> String {
        app.notice.as_ref().map(|n| n.0.clone()).unwrap_or_default()
    }

    /// A stop before the first router frame anchors one frame on
    /// the last genuine reading, and every sample comes back from the file.
    #[test]
    fn a_stop_before_the_first_frame_keeps_every_sample() {
        for n in [0u32, 1, 255, 256, 257, 300, 1000] {
            let (mut app, path) = recording_fixture(n, true);
            let held = app.net.all_samples().count();
            assert!(held > 0 || n == 0, "n={n}");
            assert_eq!(app.recorder.as_ref().unwrap().frames, 0);
            app.stop_recording();
            let frames = crate::record::load(&path).unwrap();
            assert_eq!(
                frames.len(),
                1,
                "n={n}: one anchored frame, one radio reading"
            );
            let back: usize = frames
                .iter()
                .map(|f| f.network.as_ref().map_or(0, |a| a.samples.len()))
                .sum();
            assert_eq!(back, held, "n={n}: {back} of {held} samples came back");
            let note = last_note(&app);
            assert!(
                note.starts_with("recording stopped: 1 frames"),
                "n={n}: {note}"
            );
            assert!(
                !note.contains("not written") && !note.contains("lost"),
                "n={n}: {note}"
            );
            assert!(
                frames[0].at <= crate::record::now_unix(),
                "the frame is dated when the reading was taken"
            );
            let _ = std::fs::remove_dir_all(path.parent().unwrap());
        }
    }

    /// With no router reading there is nothing to carry the samples: the
    /// empty file goes and the note says what was not recorded.
    #[test]
    fn a_stop_with_no_reading_removes_the_empty_file() {
        for n in [0u32, 3] {
            let (mut app, path) = recording_fixture(n, false);
            assert!(app.snap.is_none());
            app.stop_recording();
            assert!(!path.exists(), "n={n}: the empty recording is removed");
            let note = last_note(&app);
            assert_eq!(
                note,
                format!("recording discarded: no router reading to attach {n} samples to")
            );
            assert!(!note.contains("0 lost in all"));
            let _ = std::fs::remove_dir_all(path.parent().unwrap());
        }
    }

    /// The order is built once and reused: a frame that draws the same rows must
    /// not sort them again.
    #[test]
    fn derived_rows_are_cached_and_reused_between_draws() {
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        app.on_snapshot(fixture_snap(), 0);
        let rows = app.sorted_clients().len();
        for _ in 0..5 {
            assert_eq!(app.sorted_clients().len(), rows);
        }
        let cache = app.derived.borrow();
        assert_eq!(
            cache.rebuilds, 1,
            "the order is built once, not once a frame"
        );
        assert!(
            cache.hits >= 5,
            "later frames reuse it: {} hits",
            cache.hits
        );
    }

    /// A replay rebuilds the cells ledger in memory from the frames it has
    /// played, and a preview folds nothing in.
    #[test]
    fn a_replay_rebuilds_cells_seen_up_to_its_frame() {
        let mut snap = fixture_snap();
        // Without a catalog and outside a replay nothing folds in: a preview
        // keeps the ledger it was given.
        let mut app = fixture_app();
        app.net.replay_frame(1_000, None);
        app.on_snapshot(snap.clone(), 0);
        assert!(app.cells_seen.is_empty(), "{:?}", app.cells_seen);

        let mut app = fixture_app();
        app.replay_cells = true;
        app.net.replay_frame(1_000, None);
        app.on_snapshot(snap.clone(), 0);
        assert_eq!(app.cells_seen.len(), 1, "the first frame's cell only");
        assert_eq!(app.cells_seen[0].last_seen, 1_000, "the recorded second");

        app.net.replay_frame(1_005, None);
        app.on_snapshot(snap.clone(), 0);
        assert_eq!(app.cells_seen.len(), 1, "the same cell again");
        assert_eq!(
            (app.cells_seen[0].rows, app.cells_seen[0].last_seen),
            (2, 1_005),
            "one read adds one row"
        );

        snap.signal.pci = Some(112);
        snap.signal.earfcn = Some("DL:1300 UL:19300".into());
        snap.signal.band = Some("B3".into());
        app.net.replay_frame(1_010, None);
        app.on_snapshot(snap, 0);
        let seen: Vec<_> = app
            .cells_seen
            .iter()
            .map(|c| (c.pci, c.first_seen))
            .collect();
        assert_eq!(seen, vec![(112, 1_010), (481, 1_000)], "newest first");
    }

    /// A replayed frame is a radio read: the tab must follow its SINR, and the
    /// sample must be stamped with the frame's own time. The player has no
    /// tier stamp, so a view keyed on one never notices the next frame, and a
    /// stopwatch stamp dates a 20 s recording as 50 ms of reads.
    #[test]
    fn a_replayed_frame_moves_the_align_view_and_carries_the_frame_time() {
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        let mut snap = fixture_snap();
        snap.signal.sinr_db = Some(1.0);
        app.net.replay_frame(1_000, None);
        app.on_snapshot(snap.clone(), 0);
        assert_eq!(
            app.align_view().average,
            Some(1.0),
            "the first frame is the only read there is"
        );

        snap.signal.sinr_db = Some(9.0);
        app.net.replay_frame(1_005, None);
        app.on_snapshot(snap.clone(), 0);
        let view = app.align_view();
        assert_eq!(
            view.window_reads, 2,
            "both frames are five seconds apart, inside one window: {view:?}"
        );
        assert_eq!(
            view.average,
            Some(5.0),
            "the second frame's 9 dB is averaged in: {view:?}"
        );
        assert_eq!(
            app.align_samples.back().map(|s| s.at_ms),
            Some(1_005_000),
            "the sample carries the frame's time, not the player's stopwatch"
        );
        assert_eq!(
            app.align_counters().0,
            2,
            "a new read rebuilds the view: {:?}",
            app.align_counters()
        );
    }

    /// A read without a SINR pushes no align sample, so a cell change that
    /// arrives on such a read must still retire the old cell's verdict: the
    /// title names the new cell, and the direction and peak under it belonged
    /// to the one that was left.
    #[test]
    fn a_reading_outside_the_accept_range_reaches_no_chart() {
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        let mut s = fixture_snap();
        s.signal.sinr_db = Some(55.0);
        s.signal.rsrp_dbm = Some(-20.0);
        s.signal.rsrq_db = Some(-9.0);
        app.net.replay_frame(1_000, None);
        app.on_snapshot(s, 10);
        assert!(app.align_samples.is_empty(), "{:?}", app.align_samples);
        assert!(app.history_sinr.is_empty() && app.history_rsrp.is_empty());
        assert_eq!(app.history_rsrq.len(), 1, "an in-range metric still counts");
        assert_eq!(
            app.net.radio.samples().last().map(|r| r.out_of_range),
            Some(2)
        );
    }

    #[test]
    fn an_align_edge_is_one_radio_event() {
        let play = || {
            let mut app = App::new(
                Theme::get("terminal"),
                GraphStyle::Braille,
                View::Full,
                100,
                1000,
            );
            let sinr = |k: u64| match k {
                0..20 => 5.0,
                20..60 => 15.0,
                _ => 2.0,
            };
            for k in 0..100u64 {
                app.net.replay_frame(2_000_000 + k, None);
                let mut s = fixture_snap();
                s.signal.sinr_db = Some(sinr(k));
                app.on_snapshot(s, 0);
            }
            app.radio_events()
                .into_iter()
                .filter(|e| {
                    matches!(
                        e.kind,
                        crate::radio::RadioEventKind::AlignImproving
                            | crate::radio::RadioEventKind::AlignDegrading
                    )
                })
                .map(|e| e.kind)
                .collect::<Vec<_>>()
        };
        let first = play();
        assert_eq!(
            first,
            vec![
                crate::radio::RadioEventKind::AlignImproving,
                crate::radio::RadioEventKind::AlignDegrading
            ]
        );
        assert_eq!(play(), first, "the same recording is the same events");
    }

    #[test]
    fn a_live_align_edge_carries_the_ring_clock() {
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            1000,
        );
        for k in 0..60u64 {
            // The session clock runs one second per read, as a live poll's
            // would, while the ring stamps each read on the wall clock.
            app.started = Instant::now()
                .checked_sub(std::time::Duration::from_secs(k))
                .expect("the machine has been up for a minute");
            app.stamps.set(crate::worker::Tier::Radio, Instant::now());
            let mut s = fixture_snap();
            s.signal.sinr_db = Some(if k < 20 { 5.0 } else { 15.0 });
            app.on_snapshot(s, 0);
        }
        let events = app.radio_events();
        let edge = events
            .iter()
            .find(|e| e.kind == crate::radio::RadioEventKind::AlignImproving)
            .expect("the rise is an edge");
        let oldest = app.net.radio.samples().next().expect("a ring read").at_ms;
        assert!(
            edge.at_ms >= oldest && edge.at_ms <= app.net.now(),
            "the edge at {} sits outside the ring's clock {oldest}..{}",
            edge.at_ms,
            app.net.now()
        );
    }

    #[test]
    fn a_demo_session_drops_the_edges_of_the_one_before() {
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            1000,
        );
        for k in 0..60u64 {
            app.net.replay_frame(2_000_000 + k, None);
            let mut s = fixture_snap();
            s.signal.sinr_db = Some(if k < 20 { 5.0 } else { 15.0 });
            app.on_snapshot(s, 0);
        }
        assert!(!app.align_events.is_empty(), "the replay had an edge");
        app.demo_history(120);
        assert!(app.align_events.is_empty());
        assert_eq!(app.align_dir, Direction::NotComparable);
    }

    #[test]
    fn a_new_cell_without_a_reading_hides_the_old_verdict() {
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        let on_old = |at_ms: u64, sinr_db: f64| AlignSample {
            at_ms,
            sinr_db,
            pci: Some(42),
            earfcn_dl: Some(100),
            band: Some(1),
        };
        // Stamped on the replay clock, so the reads the snapshots add below
        // land after the ring and not on the app's own stopwatch.
        let mut ring: Vec<AlignSample> =
            (0..3).map(|k| on_old(1_000_000 + k * 1000, 5.0)).collect();
        ring.extend((20..23).map(|k| on_old(1_000_000 + k * 1000, 12.0)));
        app.set_align_samples(ring);
        let before = app.align_view();
        assert_eq!(before.direction, Direction::Rising, "{before:?}");
        assert!(before.peak.is_some(), "{before:?}");

        app.net.replay_frame(1_030, None);
        let mut moved = fixture_snap();
        moved.signal.sinr_db = None;
        moved.signal.band = Some("B3".into());
        moved.signal.earfcn = Some("DL:1650 UL:19650".into());
        moved.signal.pci = Some(11);
        app.on_snapshot(moved.clone(), 0);
        let gap = app.align_view();
        assert!(app.align_cell_gap);
        assert_eq!(gap.direction, Direction::NotComparable, "{gap:?}");
        assert_eq!(
            gap.peak, None,
            "the old cell's peak is not this cell's: {gap:?}"
        );
        assert_eq!(gap.held_ms, 0, "{gap:?}");
        assert_eq!(
            (gap.average, gap.previous, gap.window_reads, gap.covered_ms),
            (None, None, 0, 0),
            "the old cell's average and reads are not this cell's: {gap:?}"
        );
        assert_eq!(gap.cleared_at, Some(gap.newest_ms), "{gap:?}");

        // A read without a SINR from the cell the ring is on retires nothing.
        let mut back = moved.clone();
        back.signal.band = Some("B1".into());
        back.signal.earfcn = Some("DL:100 UL:18100".into());
        back.signal.pci = Some(42);
        app.on_snapshot(back, 0);
        assert!(!app.align_cell_gap);
        assert_eq!(app.align_view().direction, Direction::Rising);

        // The first read with a SINR on the new cell is a sample of its own.
        app.on_snapshot(moved.clone(), 0);
        moved.signal.sinr_db = Some(3.0);
        app.on_snapshot(moved, 0);
        assert!(!app.align_cell_gap, "a pushed read ends the gap");
        let fresh = app.align_view();
        assert_eq!(
            app.align_samples
                .back()
                .map(|s| (s.earfcn_dl, s.band, s.pci)),
            Some((Some(1650), Some(3), Some(11)))
        );
        assert_eq!(fresh.direction, Direction::NotComparable, "{fresh:?}");
        assert_eq!(fresh.cleared_at, Some(1_030_000), "{fresh:?}");
    }

    /// One radio read as the TUI receives it: the worker records the read, then
    /// stamps the radio tier, then hands the snapshot over. The stamp sits
    /// `ms` after now, so it is later than any seed taken before the call.
    fn ledger_read(app: &mut App, snap: &mut Snapshot, at: u64, ms: u64) {
        snap.generated_at = at;
        crate::cells::record_cell(snap, at);
        app.stamps.set(
            crate::worker::Tier::Radio,
            Instant::now() + Duration::from_millis(ms),
        );
        app.on_snapshot(snap.clone(), 0);
    }

    /// A snapshot whose serving cell no other test observes. The catalog is
    /// one per process and other lib tests record into it, so every assertion
    /// below looks up this key alone.
    fn ledger_snap(pci: u32) -> Snapshot {
        let mut snap = fixture_snap();
        snap.signal.earfcn = Some("DL:1850 UL:19850".into());
        snap.signal.pci = Some(pci);
        snap
    }

    fn ledger_rows(rows: &[crate::cells::CellRecord], pci: u16) -> Option<u64> {
        rows.iter()
            .find(|r| r.pci == pci && r.earfcn_dl == Some(1850))
            .map(|r| r.rows)
    }

    /// Covers a second read of one cell and a handover to a new serving cell.
    #[test]
    fn the_ledger_counts_a_read_without_a_restart() {
        let _home = crate::test_env::isolate_data_home("ledger-live");
        let path = crate::cells::cells_path().expect("a data dir under the scratch home");
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        app.load_cells();
        assert_eq!(
            ledger_rows(&app.cells_seen, 601),
            None,
            "nothing on file yet"
        );

        let at = 4_000_000_000;
        let mut snap = ledger_snap(601);
        ledger_read(&mut app, &mut snap, at, 1);
        assert_eq!(
            ledger_rows(&app.cells_seen, 601),
            Some(1),
            "the first read is on screen"
        );

        ledger_read(&mut app, &mut snap, at + 60, 2);
        assert_eq!(
            ledger_rows(&crate::cells::read_records(&path).0, 601),
            Some(2),
            "the catalog on disk counted the second read"
        );
        assert_eq!(
            ledger_rows(&app.cells_seen, 601),
            Some(2),
            "the ledger counts the read this session made"
        );

        // A handover reaches the ledger the same way.
        let mut other = ledger_snap(602);
        ledger_read(&mut app, &mut other, at + 120, 3);
        assert_eq!(
            ledger_rows(&app.cells_seen, 602),
            Some(1),
            "a new serving cell reaches the ledger without a restart"
        );
    }

    #[test]
    fn a_replayed_read_adds_no_cell() {
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        let mut snap = ledger_snap(603);
        snap.generated_at = 4_000_000_000;
        app.stamps.set(
            crate::worker::Tier::Radio,
            Instant::now() + Duration::from_millis(1),
        );
        app.on_snapshot(snap, 0);
        assert!(
            app.cells_seen.is_empty(),
            "a replayed read is not a cell on file"
        );
    }

    /// A new sort key, or a row whose content moved with the count unchanged,
    /// must rebuild the order and draw the new one.
    #[test]
    fn a_cache_is_invalidated_when_its_inputs_change() {
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        app.on_snapshot(fixture_snap(), 0);
        app.sorted_clients();
        app.client_sort = SortKey::Time;
        app.sorted_clients();
        assert_eq!(app.derived.borrow().rebuilds, 2, "a new sort key rebuilds");
        if let Some(s) = app.snap.as_mut() {
            s.clients[0].name = Some("Aaa first".into());
        }
        app.client_sort = SortKey::Name;
        let first = app.sorted_clients().first().and_then(|c| c.name.clone());
        assert_eq!(first.as_deref(), Some("Aaa first"));
        assert_eq!(
            app.derived.borrow().rebuilds,
            3,
            "a changed row with an unchanged count rebuilds"
        );
    }

    #[test]
    fn a_successful_apply_remembers_the_mask_it_replaced() {
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        app.on_snapshot(fixture_snap(), 0);
        let before = app.bands_on_device();
        let intent = app.band_intent();
        assert!(app.begin_confirm());
        app.settle_write(WriteState::Pending {
            intent: intent.clone(),
            since: Instant::now(),
        });
        app.settle_write(WriteState::Success {
            intent,
            note: "verified, device mode 03 mask 0x800C5".into(),
        });
        assert_eq!(
            app.undo_mask.as_deref(),
            Some(&before[..]),
            "undo must hold the old mask"
        );
        let last = app.last_apply.as_ref().expect("last apply");
        assert_eq!(last.verdict, "verified");
        assert!(last.bands.contains(&1));
    }

    #[test]
    fn the_pending_states_do_not_erase_the_undo_point() {
        // The worker sends Pending and Verifying before the verdict, so the
        // real sequence is what this test replays, not a bare Success.
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        app.on_snapshot(fixture_snap(), 0);
        let intent = app.band_intent();
        assert!(app.begin_confirm());
        app.settle_write(WriteState::Pending {
            intent: intent.clone(),
            since: Instant::now(),
        });
        app.settle_write(WriteState::Verifying {
            intent: intent.clone(),
            since: Instant::now(),
        });
        assert!(app.undo_mask.is_none(), "nothing settled yet");
        app.settle_write(WriteState::Success {
            intent,
            note: "verified".into(),
        });
        assert!(
            app.undo_mask.is_some(),
            "Pending and Verifying must not clear the point they precede"
        );
    }

    #[test]
    fn a_noop_apply_offers_no_undo() {
        // "already active, nothing sent": there is no earlier mask to go back to.
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        app.on_snapshot(fixture_snap(), 0);
        let intent = app.band_intent();
        assert!(app.begin_confirm());
        app.settle_write(WriteState::Success {
            intent,
            note: "already active (mode + mask 0x88080095) - nothing sent".into(),
        });
        assert!(app.undo_mask.is_none());
        assert!(app.last_apply.is_none(), "nothing was applied");
    }

    #[test]
    fn a_failed_apply_leaves_the_undo_point_alone() {
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        app.on_snapshot(fixture_snap(), 0);
        app.undo_mask = Some(vec![1, 3]);
        let intent = app.band_intent();
        assert!(app.begin_confirm());
        app.settle_write(WriteState::Failed {
            intent,
            err: "router refused".into(),
        });
        assert_eq!(app.undo_mask.as_deref(), Some(&[1u8, 3][..]));
        assert!(app.last_apply.is_none(), "a failure is not an apply");
    }

    #[test]
    fn the_countdown_opens_when_an_apply_lands() {
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        app.on_snapshot(fixture_snap(), 0);
        app.bands_selected = vec![1, 3];
        assert!(app.begin_confirm());
        let intent = app.write.intent().cloned().expect("confirming intent");
        app.settle_write(WriteState::Pending {
            intent: intent.clone(),
            since: Instant::now(),
        });
        app.settle_write(WriteState::Success {
            intent,
            note: "verified".into(),
        });
        let left = app.watch_secs_left(Instant::now()).expect("a window");
        assert!(
            (WATCH_SECS - 2..=WATCH_SECS).contains(&left),
            "the window is {WATCH_SECS} seconds, got {left}"
        );
        let line = app.watch_line().expect("the status bar says so");
        assert!(line.contains("watching "), "{line}");
        assert!(line.contains("u reverts"), "{line}");
    }

    #[test]
    fn the_countdown_ending_writes_nothing() {
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        app.on_snapshot(fixture_snap(), 0);
        app.bands_selected = vec![1, 3];
        assert!(app.begin_confirm());
        let intent = app.write.intent().cloned().expect("confirming intent");
        app.settle_write(WriteState::Pending {
            intent: intent.clone(),
            since: Instant::now(),
        });
        app.settle_write(WriteState::Success {
            intent,
            note: "verified".into(),
        });
        let until = app.watch_until.expect("a window");
        let selected = app.bands_selected.clone();
        assert_eq!(
            app.watch_secs_left(until + Duration::from_secs(1)),
            None,
            "the window is over"
        );
        assert_eq!(
            app.watch_line_at(until + Duration::from_secs(1)),
            None,
            "and the line is gone with it"
        );
        assert_eq!(
            app.bands_selected, selected,
            "an expired window moves no tick"
        );
        assert!(
            matches!(app.write, WriteState::Success { .. }),
            "it writes nothing, so the verdict stands"
        );
        assert!(app.undo_mask.is_some(), "the point is still there to use");
    }

    #[test]
    fn undo_restores_the_mask_without_writing() {
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        app.on_snapshot(fixture_snap(), 0);
        app.undo_mask = Some(vec![1, 3, 5]);
        app.preset_cursor = Some(2);
        let label = app.band_undo().expect("undo applies");
        assert_eq!(app.bands_selected, vec![1, 3, 5]);
        assert!(matches!(app.write, WriteState::Idle), "undo never writes");
        assert!(
            app.preset_cursor.is_none(),
            "the preset highlight is stale now"
        );
        assert!(label.contains("0x15"), "{label}");
    }

    #[test]
    fn undo_is_refused_while_a_write_is_in_flight() {
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        app.on_snapshot(fixture_snap(), 0);
        app.undo_mask = Some(vec![1, 3]);
        app.bands_selected = vec![1];
        app.write = WriteState::Verifying {
            intent: app.band_intent(),
            since: Instant::now(),
        };
        assert!(
            app.band_undo().is_none(),
            "ticking while a write is in flight would lie about what is applied"
        );
        assert_eq!(app.bands_selected, vec![1]);
    }

    #[test]
    fn undo_drops_bands_the_device_no_longer_lists() {
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        app.on_snapshot(fixture_snap(), 0);
        app.bands_supported = vec![1, 3];
        app.undo_mask = Some(vec![1, 3, 66]);
        app.band_undo().expect("undo applies");
        assert_eq!(
            app.bands_selected,
            vec![1, 3],
            "66 is not in this device's list"
        );
    }

    #[test]
    fn bands_draw_order_groups_by_class_and_keeps_every_band() {
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        app.bands_supported = vec![1, 3, 5, 7, 8, 20, 28, 32, 34, 38, 39, 40, 41, 42, 43];
        let order = app.bands_in_draw_order();
        assert_eq!(
            order.len(),
            app.bands_supported.len(),
            "no band may be dropped"
        );
        assert_eq!(
            &order[..4],
            &[5, 8, 20, 28],
            "low first, ascending inside the class"
        );
        let last_low = order.iter().position(|b| *b == 28).unwrap();
        let first_mid = order.iter().position(|b| *b == 1).unwrap();
        let first_high = order.iter().position(|b| *b == 7).unwrap();
        assert!(last_low < first_mid && first_mid < first_high, "{order:?}");
    }

    #[test]
    fn an_unknown_band_is_ordered_last_not_hidden() {
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        app.bands_supported = vec![99, 1];
        assert_eq!(app.bands_in_draw_order(), vec![1, 99]);
    }

    #[test]
    fn the_cursor_ticks_the_band_it_is_drawn_on() {
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        app.bands_supported = vec![1, 5];
        app.band_cursor = 0;
        app.band_toggle();
        assert_eq!(
            app.bands_selected,
            vec![5],
            "cursor 0 is the first drawn band, B5"
        );
    }

    #[test]
    fn bands_diff_names_the_change_in_both_directions() {
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        app.on_snapshot(fixture_snap(), 0);
        assert!(app.bands_unchanged(), "the tick starts equal to the device");
        app.bands_selected.retain(|b| *b != 5);
        let (added, dropped) = app.bands_diff();
        assert!(added.is_empty());
        assert_eq!(dropped, vec![5]);
        app.bands_selected.push(34);
        app.bands_selected.sort_unstable();
        let (added, dropped) = app.bands_diff();
        assert_eq!(added, vec![34]);
        assert_eq!(dropped, vec![5]);
    }

    #[test]
    fn tabs_cycle_both_ways() {
        assert_eq!(Tab::Dashboard.next(), Tab::Bands);
        // The tenth tab closes the ring: Dashboard's previous is now Align.
        assert_eq!(Tab::Dashboard.prev(), Tab::Align);
        assert_eq!(Tab::Align.next(), Tab::Dashboard);
        assert_eq!(Tab::parse("traffic"), Some(Tab::Traffic));
        assert_eq!(Tab::parse("Bands"), Some(Tab::Bands));
        assert_eq!(Tab::parse("nope"), None);
    }

    #[test]
    fn dns_presets_produce_intents() {
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        app.dns_preset = 0;
        assert!(app.begin_dns_preset());
        assert!(matches!(
            app.write,
            WriteState::Confirming(WriteIntent::ResetDns)
        ));

        app.settle_write(WriteState::Idle);
        app.dns_preset = 5; // Custom… -> no intent, the prompt opens instead
        assert!(app.dns_preset_is_custom());
        assert!(!app.begin_dns_preset());
        assert!(matches!(app.write, WriteState::Idle));

        app.dns_preset = 1; // Cloudflare
        assert!(app.begin_dns_preset());
        match &app.write {
            WriteState::Confirming(WriteIntent::SetDns { primary, secondary }) => {
                assert_eq!(
                    (primary.as_str(), secondary.as_str()),
                    ("1.1.1.1", "1.0.0.1")
                );
            }
            other => panic!("expected SetDns, got {other:?}"),
        }

        // no preset can be applied twice while one is in flight
        app.settle_write(WriteState::Pending {
            intent: app.write.intent().cloned().unwrap(),
            since: std::time::Instant::now(),
        });
        assert!(!app.begin_dns_preset());
    }

    #[test]
    fn presets_save_dedupe_cycle_and_delete() {
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        app.bands_supported = vec![1, 3, 5, 8, 20, 28, 32];
        let builtins = app.band_presets.len();
        assert!(builtins >= 5, "the ready-made merges must ship");

        app.bands_selected = vec![1, 3, 20];
        match app.band_preset_save() {
            PresetSaved::Saved(p) => assert_eq!(p.name, "B1+B3+B20"),
            other => panic!("expected Saved, got {other:?}"),
        }
        assert_eq!(app.band_presets.len(), builtins + 1);
        assert_eq!(
            app.preset_cursor,
            Some(builtins),
            "cursor follows the new preset"
        );

        // same set in a different order is the same merge: no duplicate
        app.bands_selected = vec![20, 3, 1];
        assert!(matches!(app.band_preset_save(), PresetSaved::Duplicate(i) if i == builtins));
        assert_eq!(app.band_presets.len(), builtins + 1);

        app.bands_selected.clear();
        assert!(matches!(app.band_preset_save(), PresetSaved::Empty));

        // the first `n` lands on the first preset, not the second
        app.preset_cursor = None;
        assert_eq!(app.band_preset_next().as_deref(), Some("B1+B3"));
        assert_eq!(app.bands_selected, vec![1, 3]);
        assert_eq!(app.band_merge_label(), "B1 + B3");
        assert_eq!(app.band_mask_hex(), "5");
        // loading a preset must never arm a write by itself
        assert!(matches!(app.write, WriteState::Idle));

        assert_eq!(
            app.band_preset_delete().map(|p| p.name),
            Some("B1+B3".into())
        );
        assert_eq!(app.preset_cursor, Some(0));
    }

    #[test]
    fn preset_load_filters_to_bands_this_device_lists() {
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        app.bands_supported = vec![1, 3];
        app.band_presets = vec![BandPreset::new(&[1, 3, 20])];
        app.preset_cursor = None;

        assert_eq!(app.band_preset_next().as_deref(), Some("B1+B3+B20"));
        assert_eq!(
            app.bands_selected,
            vec![1, 3],
            "B20 is not offered by this device"
        );
        assert_eq!(app.preset_missing(0), vec![20]);

        // a preset with nothing supported leaves the tick untouched
        app.band_presets = vec![BandPreset::new(&[20])];
        app.preset_cursor = None;
        app.bands_selected = vec![1];
        assert_eq!(app.band_preset_next(), None);
        assert_eq!(app.bands_selected, vec![1]);

        // deleting with no cursor is a no-op, not a panic
        app.preset_cursor = None;
        assert!(app.band_preset_delete().is_none());
    }

    #[test]
    fn a_redraw_happens_only_when_something_changed() {
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        app.mark_drawn();
        assert!(
            !app.needs_draw,
            "marking a frame drawn left the request open, so the loop repaints at the poll rate"
        );
        app.on_snapshot(fixture_snap(), 0);
        assert!(app.needs_draw, "a new snapshot must ask for a frame");
    }

    #[test]
    fn history_is_bounded() {
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        for i in 0..(HISTORY + 40) {
            let mut s = Snapshot::default();
            s.traffic.dl_rate_bytes = i as u64;
            app.on_snapshot(s, 400);
        }
        assert_eq!(app.history_dl.len(), HISTORY);
        assert_eq!(*app.history_dl.back().unwrap(), (HISTORY + 39) as f64);
        assert_eq!(app.history_at.len(), HISTORY, "one stamp per sample");
    }

    /// A replayed frame stamps its samples with the recorded instant, so the
    /// plots measure the recording and not how fast it is played back, and a
    /// radio ring that skips an out-of-range read skips its stamp with it.
    #[test]
    fn every_sample_carries_the_time_it_was_read() {
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            600,
        );
        let start = 1_765_000_000u64;
        for i in 0..(HISTORY as u64 + 10) {
            // Recorded 5 s apart with one late read: the gap stays in the stamps.
            let at = start + i * 5 + if i >= 100 { 40 } else { 0 };
            app.net.replay_frame(at, None);
            let mut s = Snapshot::default();
            s.signal.rsrp_dbm = Some(if i % 4 == 0 { 20.0 } else { -95.0 });
            s.signal.sinr_db = Some(8.0);
            app.on_snapshot(s, 0);
        }
        for (values, stamps) in [
            (&app.history_dl, &app.history_at),
            (&app.history_sinr, &app.history_sinr_at),
            (&app.history_rsrp, &app.history_rsrp_at),
        ] {
            assert_eq!(values.len(), stamps.len(), "one stamp per value");
            assert!(stamps.len() <= HISTORY, "bounded like the values");
        }
        let newest = start + (HISTORY as u64 + 9) * 5 + 40;
        assert_eq!(app.history_at.back(), Some(&(newest * 1000)));
        let steps: Vec<u64> = app
            .history_at
            .iter()
            .zip(app.history_at.iter().skip(1))
            .map(|(a, b)| b - a)
            .collect();
        assert_eq!(
            steps.iter().filter(|d| **d == 45_000).count(),
            1,
            "the late read keeps its 45 s step"
        );
        assert!(steps.iter().all(|d| *d == 5_000 || *d == 45_000));
        assert!(
            app.history_rsrp_at
                .iter()
                .all(|at| !(at / 1000 - start).is_multiple_of(20)),
            "an out-of-range RSRP read leaves no stamp"
        );
        assert!(app.history_rsrp.len() < app.history_dl.len());
    }

    /// A pause and a new interval stay in the stamps: the pause is one long
    /// step, and the reads after it are spaced by the interval they were taken
    /// at, so the charts place them by time whatever the setting was.
    #[test]
    fn a_pause_and_a_new_interval_stay_in_the_stamps() {
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            600,
        );
        let read = |app: &mut App, at: u64| {
            app.net.replay_frame(at, None);
            let mut s = Snapshot::default();
            s.signal.sinr_db = Some(8.0);
            app.on_snapshot(s, 0);
        };
        let mut at = 1_765_000_000u64;
        for _ in 0..20 {
            at += 1;
            read(&mut app, at);
        }
        at += 30;
        app.adjust_refresh(1_400);
        assert_eq!(app.refresh_ms, 2_000);
        for _ in 0..10 {
            at += 2;
            read(&mut app, at);
        }
        let steps: Vec<u64> = app
            .history_at
            .iter()
            .zip(app.history_at.iter().skip(1))
            .map(|(a, b)| b - a)
            .collect();
        assert_eq!(steps.len(), 29);
        assert_eq!(steps.iter().filter(|d| **d == 1_000).count(), 19);
        assert_eq!(
            steps.iter().filter(|d| **d == 32_000).count(),
            1,
            "the pause"
        );
        assert_eq!(steps.iter().filter(|d| **d == 2_000).count(), 9);
        assert_eq!(
            app.history_sinr_at, app.history_at,
            "one clock for both rings"
        );
    }

    #[test]
    fn stale_after_three_intervals() {
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            0,
        );
        assert!(!app.stale());
        app.last_ok = Some(Instant::now() - Duration::from_millis(5));
        assert!(!app.stale(), "five ms is not three periods at any period");
        app.last_ok = Some(Instant::now() - Duration::from_secs(7));
        assert!(
            app.stale(),
            "seven seconds is past three periods and the floor"
        );
    }

    /// A 600 ms period would put the stale line at 1.8 s, under the firmware's
    /// own tail, so the header would blink "stale" on a healthy link.
    #[test]
    fn a_fast_period_does_not_call_the_firmware_tail_stale() {
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            600,
        );
        app.last_ok = Some(Instant::now() - Duration::from_millis(1_900));
        assert!(!app.stale(), "1.9 s is not stale at a 600 ms period");
        app.last_ok = Some(Instant::now() - Duration::from_secs(7));
        assert!(app.stale(), "seven seconds is past three periods");
    }

    /// The header and the FRESHNESS row of the radio read call the same age
    /// stale: one rule, not one per panel.
    #[test]
    fn the_header_and_the_freshness_rows_share_one_stale_rule() {
        use crate::worker::Tier;
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            600,
        );
        for (secs, stale) in [(4u64, false), (7, true)] {
            let at = Instant::now() - Duration::from_secs(secs);
            app.last_ok = Some(at);
            app.stamps.set(Tier::Radio, at);
            let rows = crate::ui::device_view::freshness_rows(&app);
            let radio = &rows[Tier::ALL.iter().position(|t| *t == Tier::Radio).unwrap()];
            assert_eq!(app.stale(), stale, "{secs} s header");
            assert_eq!(radio.3, Some(!stale), "{secs} s FRESHNESS {radio:?}");
        }
    }

    /// The history rings are the signal series: a clients tick carries the same
    /// radio reading again and must not push a second point.
    #[test]
    fn a_clients_tick_adds_no_signal_sample() {
        use crate::worker::Tier;
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            600,
        );
        let radio = Instant::now() - Duration::from_millis(900);
        app.stamps.set(Tier::Radio, radio);
        app.on_snapshot(fixture_snap(), 0);
        let points = app.history_rsrp.len();
        app.stamps.set(Tier::Clients, Instant::now());
        app.on_snapshot(fixture_snap(), 0);
        assert_eq!(
            app.history_rsrp.len(),
            points,
            "a clients tick pushed a second signal sample"
        );
        app.stamps.set(Tier::Radio, Instant::now());
        app.on_snapshot(fixture_snap(), 0);
        assert_eq!(
            app.history_rsrp.len(),
            points + 1,
            "a radio read must sample"
        );
    }

    /// One computation per radio read: the loop redraws far more often than the
    /// radio is read, so averaging per frame would be work nobody asked for.
    #[test]
    fn the_align_view_is_built_once_per_radio_read() {
        use crate::worker::Tier;
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            600,
        );
        app.stamps
            .set(Tier::Radio, Instant::now() - Duration::from_millis(900));
        app.on_snapshot(fixture_snap(), 0);
        let first = app.align_view();
        assert!(first.average.is_some(), "the fixture carries a SINR");
        for _ in 0..100 {
            let view = app.align_view();
            assert_eq!(view.average, first.average, "a redraw changed the view");
        }
        // The read itself builds the view (it checks for a confirmed edge),
        // so every frame after it, the first included, is a reuse.
        assert_eq!(
            app.align_counters(),
            (1, 101),
            "one build, every frame a reuse"
        );

        app.stamps.set(Tier::Radio, Instant::now());
        app.on_snapshot(fixture_snap(), 0);
        let _ = app.align_view();
        assert_eq!(app.align_counters(), (2, 102), "a new read is a new view");
    }

    #[test]
    fn clients_sort_numerically_and_by_time() {
        use crate::model::Client;
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        let snap = Snapshot {
            clients: vec![
                Client {
                    name: Some("b".into()),
                    ip: Some("192.168.8.20".into()),
                    associated_secs: 10,
                    ..Default::default()
                },
                Client {
                    name: Some("a".into()),
                    ip: Some("192.168.8.104".into()),
                    associated_secs: 99,
                    ..Default::default()
                },
                Client {
                    name: Some("c".into()),
                    ip: Some("192.168.8.9".into()),
                    associated_secs: 50,
                    ..Default::default()
                },
            ],
            quota: None,
            ..Default::default()
        };
        app.on_snapshot(snap, 1);

        app.client_sort = SortKey::Ip;
        let ips: Vec<&str> = app
            .sorted_clients()
            .iter()
            .map(|c| c.ip.as_deref().unwrap())
            .collect();
        assert_eq!(
            ips,
            vec!["192.168.8.9", "192.168.8.20", "192.168.8.104"],
            "numeric, not lexical"
        );

        app.client_sort = SortKey::Time;
        let names: Vec<&str> = app
            .sorted_clients()
            .iter()
            .map(|c| c.name.as_deref().unwrap())
            .collect();
        assert_eq!(names, vec!["a", "c", "b"], "newest association first");

        app.client_sort = SortKey::Name;
        let names: Vec<&str> = app
            .sorted_clients()
            .iter()
            .map(|c| c.name.as_deref().unwrap())
            .collect();
        assert_eq!(names, vec!["a", "b", "c"]);
    }

    #[test]
    fn client_cursor_is_bounded_in_display_order() {
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        let snap = Snapshot {
            clients: (0..3)
                .map(|i| crate::model::Client {
                    name: Some(format!("c{i}")),
                    ..Default::default()
                })
                .collect(),
            quota: None,
            ..Default::default()
        };
        app.on_snapshot(snap, 1);
        app.client_cursor(5);
        assert_eq!(app.client_sel, 2);
        app.client_cursor(-9);
        assert_eq!(app.client_sel, 0);
    }

    #[test]
    fn dns_input_becomes_a_confirmable_intent() {
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        assert!(app.begin_dns_confirm("1.1.1.1, 1.0.0.1").is_ok());
        match &app.write {
            WriteState::Confirming(WriteIntent::SetDns { primary, secondary }) => {
                assert_eq!(primary, "1.1.1.1");
                assert_eq!(secondary, "1.0.0.1");
            }
            other => panic!("expected a confirming DNS intent, got {other:?}"),
        }
        // invalid input must not open a modal
        app.settle_write(WriteState::Idle);
        assert!(app.begin_dns_confirm("1.1.1.1").is_err());
        assert!(matches!(app.write, WriteState::Idle));
    }

    #[test]
    fn input_editing_and_take() {
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        app.open_input(InputKind::PingHost);
        // the prompt is prefilled with the last host; start typing from empty
        if let Some(i) = app.input.as_mut() {
            i.value.clear();
        }
        app.input_push('8');
        app.input_push('8');
        app.input_backspace();
        app.input_push('1');
        let (kind, value) = app.input_take().unwrap();
        assert_eq!(kind, InputKind::PingHost);
        assert_eq!(value, "81");
        assert!(app.input.is_none());
    }

    #[test]
    fn lite_is_a_toggle_and_sections_leave_it() {
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        app.toggle_lite();
        assert_eq!(app.view, View::Lite);
        app.toggle_lite();
        assert_eq!(
            app.view,
            View::Full,
            "second `l` returns to where we came from"
        );

        // coming from Dense must return to Dense, not Full
        app.view = View::Dense;
        app.toggle_lite();
        app.toggle_lite();
        assert_eq!(app.view, View::Dense);

        // a digit always wins over a stripped view
        app.view = View::Lite;
        app.select_tab(Tab::Bands);
        assert_eq!(app.view, View::Full);
        assert_eq!(app.tab, Tab::Bands);

        app.view = View::Dense;
        app.select_tab(Tab::Signal);
        assert_eq!(app.view, View::Full);
    }

    #[test]
    fn demo_history_fills_the_charts_and_stops_at_the_cap() {
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        app.demo_history(120);
        assert_eq!(app.history_at.len(), 120, "the synthetic reads are stamped");
        assert!(
            app.history_at
                .iter()
                .zip(app.history_at.iter().skip(1))
                .all(|(a, b)| b - a == 2_000),
            "one radio cadence apart"
        );
        assert_eq!(app.history_rsrp.len(), 120);
        assert_eq!(app.history_sinr.len(), 120);
        assert_eq!(app.history_dl.len(), 120);
        assert!(
            app.history_dl.iter().all(|v| *v >= 0.0),
            "a synthetic rate is never negative"
        );
        app.demo_history(HISTORY * 2);
        assert_eq!(app.history_rsrp.len(), HISTORY, "capped like on_snapshot");
        assert_eq!(app.history_dl.len(), HISTORY);
        app.demo_history(0);
        assert_eq!(app.history_dl.len(), HISTORY, "0 leaves the series alone");
    }

    #[test]
    fn cycling_views_remembers_the_return_point() {
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        app.cycle_view();
        assert_eq!(app.view, View::Gauges);
        app.toggle_lite();
        assert_eq!(app.view, View::Lite);
        app.toggle_lite();
        assert_eq!(app.view, View::Gauges, "returns to the view before Lite");
    }

    #[test]
    fn signal_panel_resolver_never_invents_5g() {
        let mut snap = Snapshot::default();
        assert_eq!(resolve_signal_panel(Some(&snap)), SignalPanel::LteGauges);

        snap.connection.endc = true;
        assert_eq!(resolve_signal_panel(Some(&snap)), SignalPanel::NrBars);

        snap.connection.endc = false;
        snap.connection.nr_bars = 3;
        assert_eq!(resolve_signal_panel(Some(&snap)), SignalPanel::NrBars);

        // Any one NR metric promotes the panel, not RSRP alone.
        snap.signal.nr = Some(crate::model::Nr {
            rsrp_dbm: Some(-88.0),
            ..Default::default()
        });
        assert_eq!(resolve_signal_panel(Some(&snap)), SignalPanel::NrGauges);

        snap.signal.nr = Some(crate::model::Nr {
            sinr_db: Some(12.0),
            ..Default::default()
        });
        assert_eq!(resolve_signal_panel(Some(&snap)), SignalPanel::NrGauges);

        // Secondary fields alone are not a level: bars stay, with their names.
        snap.signal.nr = Some(crate::model::Nr {
            earfcn: Some("DL:528980 UL:528980".into()),
            dl_bw: Some("100MHz".into()),
            ..Default::default()
        });
        assert_eq!(resolve_signal_panel(Some(&snap)), SignalPanel::NrBars);

        assert_eq!(resolve_signal_panel(None), SignalPanel::LteGauges);
    }

    #[test]
    fn signal_history_caps_at_120() {
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        for i in 0..(HISTORY + 25) {
            let mut s = Snapshot::default();
            s.signal.rsrp_dbm = Some(-100.0 + i as f32 * 0.1);
            app.on_snapshot(s, 1);
        }
        assert_eq!(app.history_rsrp.len(), HISTORY);
        assert!(app.history_rsrq.is_empty(), "missing fields are not pushed");
    }

    #[test]
    fn restart_needs_the_exact_word() {
        assert!(restart_allowed("REBOOT"));
        assert!(!restart_allowed("reboot"));
        assert!(!restart_allowed("REBOOT "));
        assert!(!restart_allowed("yes"));
        assert!(!restart_allowed(""));
    }

    #[test]
    fn the_feed_keeps_the_selected_line_when_new_events_arrive() {
        let mut app = App::new(
            crate::theme::by_name("dark"),
            crate::theme::GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        app.events_open = true;
        app.events_paused = true;
        for i in 0..5 {
            app.log(LogLevel::Info, format!("event {i}"));
        }
        app.event_select(2);
        let before = app.event_cursor().expect("cursor");
        app.log(LogLevel::Warn, "newer event".to_string());
        assert_eq!(
            app.event_cursor(),
            Some(before),
            "the selection moved under the reader"
        );
    }

    #[test]
    fn a_running_feed_stays_on_the_newest_line() {
        let mut app = App::new(
            crate::theme::by_name("dark"),
            crate::theme::GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        app.events_open = true;
        for i in 0..4 {
            app.log(LogLevel::Info, format!("event {i}"));
        }
        assert_eq!(app.event_cursor(), Some(0), "an unpaused feed must follow");
        app.event_move(2);
        assert!(app.events_paused, "moving pauses");
        app.log(LogLevel::Info, "newer".to_string());
        assert_eq!(app.event_cursor(), Some(2), "a paused feed holds its place");
    }

    #[test]
    fn the_feed_cursor_never_leaves_the_log() {
        let mut app = App::new(
            crate::theme::by_name("dark"),
            crate::theme::GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        assert_eq!(app.event_cursor(), None, "an empty log has no cursor");
        for i in 0..3 {
            app.log(LogLevel::Info, format!("event {i}"));
        }
        app.event_move(-5);
        assert_eq!(app.event_cursor(), Some(0));
        app.event_move(99);
        assert_eq!(
            app.event_cursor(),
            Some(2),
            "the cursor stops at the oldest"
        );
    }

    #[test]
    fn event_log_is_bounded_and_ordered() {
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        for i in 0..250 {
            app.log(LogLevel::Info, format!("event {i}"));
        }
        assert_eq!(app.event_log.len(), 200);
        assert_eq!(app.event_log.front().unwrap().msg, "event 249");
    }

    #[test]
    fn extras_mark_blocked_inbox_as_warning() {
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        app.mark_extras_requested();
        assert!(!app.needs_extras());
        let extras = crate::model::DeviceExtras {
            sms_error: Some("request rejected by the firmware (100005)".into()),
            ..Default::default()
        };
        app.on_extras(extras);
        assert!(app.extras.is_some());
        assert!(!app.extras_requested, "a reply clears the in-flight flag");
        assert!(matches!(
            app.event_log.front().unwrap().level,
            LogLevel::Warn
        ));
        assert!(app.event_log.front().unwrap().msg.contains("100005"));
    }

    #[test]
    fn settings_adjustments_are_clamped() {
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        app.adjust_refresh(-5000);
        assert_eq!(app.refresh_ms, 500);
        app.adjust_refresh(50_000);
        assert_eq!(app.refresh_ms, 10_000);
        app.adjust_budget(-500.0);
        assert_eq!(app.budget_gb, 1.0);
    }

    #[test]
    fn a_new_scan_resets_and_reports_its_progress() {
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        app.on_phase(Phase::Signal, PhaseState::Running);
        app.on_phase(Phase::Signal, PhaseState::Done);
        app.on_phase(Phase::Status, PhaseState::Done);
        app.on_phase(Phase::Traffic, PhaseState::Running);
        assert_eq!(app.phase_progress(), (2, 10));
        assert_eq!(app.current_phase(), Some(Phase::Traffic));
        assert!(app.is_scanning());

        // The next poll starts at the first phase again: yesterday's ticks go.
        app.on_phase(Phase::Signal, PhaseState::Running);
        assert_eq!(app.phase_progress(), (0, 10));

        for phase in Phase::ALL {
            app.on_phase(phase, PhaseState::Done);
        }
        assert!(!app.is_scanning());
        assert_eq!(app.current_phase(), None);
        assert_eq!(app.phase_progress(), (10, 10));
    }

    #[test]
    fn session_short_labels_fit_a_header() {
        let cases = [
            (SessionState::Connecting, "connecting"),
            (SessionState::Live, "live"),
            (SessionState::Restarting, "restarting"),
            (
                SessionState::Recovering {
                    attempt: 3,
                    wait_s: 8,
                },
                "recovering #3 8s",
            ),
            (
                SessionState::Disconnected("auth denied".into()),
                "disconnected",
            ),
        ];
        for (state, want) in cases {
            let short = state.short();
            assert_eq!(short, want, "short label for {state:?}");
            assert!(
                short.chars().count() <= 18,
                "{short} is too wide for a header"
            );
        }
    }

    #[test]
    fn session_labels_are_human() {
        assert_eq!(SessionState::Live.label(), "live");
        assert!(SessionState::Recovering {
            attempt: 2,
            wait_s: 5
        }
        .label()
        .contains("stabilize"));
    }

    #[test]
    fn a_report_is_redacted_until_the_user_opts_in() {
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        assert!(
            !app.report_redaction().identity,
            "a fresh app must redact reports"
        );
        app.report_identity = true;
        assert!(app.report_redaction().identity);
    }

    #[test]
    fn a_confirmed_band_write_carries_its_preflight() {
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        app.snap = Some(crate::model::Snapshot::default());
        app.bands_selected = vec![1, 3];
        assert!(app.begin_confirm());
        let p = app.preflight().expect("preflight for a confirming write");
        assert!(p
            .rows
            .iter()
            .any(|(k, v)| k == "bands after" && v == "B1,B3"));
        assert!(p.warning.unwrap_or_default().contains("offline"));
    }

    /// Every poll feeds the ledger: one snapshot is the baseline, the next one
    /// is the delta. Two hundred seconds apart, so the gap guard (300 s) does
    /// not fire and the sample lands in today's bucket.
    #[test]
    fn a_snapshot_feeds_the_usage_ledger() {
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        let mut snap = crate::model::Snapshot {
            router: "10.0.0.1".into(),
            generated_at: 1_000,
            ..Default::default()
        };
        snap.traffic.total_dl_bytes = 1_000;
        app.on_snapshot(snap.clone(), 2_000);
        snap.generated_at = 1_200;
        snap.traffic.total_dl_bytes = 1_200;
        app.on_snapshot(snap, 2_000);
        assert_eq!(app.usage.days.len(), 1);
        assert_eq!(app.usage.days[0].dl, 200);
        assert!(app.usage_dirty, "a new sample must be marked for flushing");
    }

    /// A new address is a new counter, not a new month: the table survives and
    /// only the baseline restarts.
    #[test]
    fn a_router_switch_does_not_wipe_the_days() {
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        let mut snap = crate::model::Snapshot {
            router: "10.0.0.1".into(),
            generated_at: 1_000,
            ..Default::default()
        };
        snap.traffic.total_dl_bytes = 1_000;
        app.on_snapshot(snap.clone(), 2_000);
        snap.generated_at = 1_200;
        snap.traffic.total_dl_bytes = 1_500;
        app.on_snapshot(snap.clone(), 2_000);
        snap.router = "10.0.0.2".into();
        snap.generated_at = 1_400;
        snap.traffic.total_dl_bytes = 9_000;
        app.on_snapshot(snap, 2_000);
        assert_eq!(app.usage.days.len(), 1, "the history survives a new router");
        assert_eq!(app.usage.router, "10.0.0.2");
    }

    fn fixture_app() -> App {
        // `Theme::get` is the public door (src/theme.rs:208); there is no by_id.
        App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            2000,
        )
    }

    /// `on_speed_done` takes the whole run, so a test builds one from the
    /// numbers it cares about.
    fn done(r: crate::speedtest::SpeedResult) -> SpeedRun {
        SpeedRun {
            result: r,
            elapsed: Duration::from_secs(1),
            pings: crate::history::Pings::default(),
        }
    }

    #[test]
    fn monitoring_pauses_for_a_speed_test_and_a_manual_run_blocks_it() {
        let mut a = fixture_app();
        let (_dir, history) = scratch_history("monitor");
        a.history_path = Some(history);
        a.net.target("127.0.0.1").unwrap();
        a.net.cycle(true);
        // A closed loopback port: refused at once, nothing leaves the host.
        a.net.set_port(1);
        a.net.cycle_mode();
        a.net.start();
        assert_eq!(a.net.monitoring(), 1);
        assert!(a.begin_speed_test(), "monitoring does not block the test");
        a.speed_confirm = false;
        let (id, _, _) = a.start_speed_test();
        assert_eq!(a.net.paused_count(), 1);
        assert_eq!(
            a.net.lifecycle(),
            crate::network::view::MeasureLifecycle::Paused
        );
        let t = Instant::now();
        while a.net.jobs() > 0 && t.elapsed() < Duration::from_secs(5) {
            a.net.drain();
            std::thread::sleep(Duration::from_millis(5));
        }
        a.on_speed_done(id, Err("cancelled".into()));
        assert_eq!(a.net.paused_count(), 0, "resumed after a failed test");
        assert_eq!(a.net.monitoring(), 1);
        a.net.cancel();
        while a.net.jobs() > 0 && t.elapsed() < Duration::from_secs(10) {
            a.net.drain();
            std::thread::sleep(Duration::from_millis(5));
        }
        a.net.cycle_mode();
        a.net.cycle_mode();
        a.net.start();
        assert!(!a.begin_speed_test(), "a manual run blocks the test");
        a.net.cancel();
    }

    #[test]
    fn a_batch_of_progress_events_keeps_producer_time() {
        use crate::speedtest::{Phase, SpeedProgress};
        let mut a = fixture_app();
        let (_dir, history) = scratch_history("producer");
        a.history_path = Some(history);
        a.speed_run = 7_100_000;
        let (id, _, _) = a.start_speed_test();
        // 120, then 20, then 120 Mbit/s, ticks every 250 ms, all drained in
        // one burst long after they were measured.
        let mut bytes = 0u64;
        let mut ticks = Vec::new();
        for k in 0..=12u64 {
            let mbps = match k {
                5..=8 => 20.0,
                _ => 120.0,
            };
            if k > 0 {
                bytes += (mbps * 1e6 / 8.0 * 0.25) as u64;
            }
            let p = SpeedProgress {
                phase: Phase::Download,
                bytes: bytes.max(1),
                rate_bps: 0.0,
            };
            crate::worker::stamp_progress(id, &p, 250 * k);
            ticks.push(p);
        }
        std::thread::sleep(Duration::from_millis(30));
        for p in ticks {
            a.on_speed_progress(id, p);
        }
        let rates: Vec<(u64, f64)> = a
            .net
            .rates
            .iter()
            .map(|r| (r.0 - a.speed_wall_start, r.1))
            .collect();
        assert_eq!(rates.len(), 12, "every tick after the first: {rates:?}");
        assert_eq!(rates[0].0, 250, "placed at the producer's time");
        assert_eq!(rates[11].0, 3000);
        assert!((rates[5].1 - 20.0).abs() < 0.1, "the drop shows: {rates:?}");
        assert!((rates[11].1 - 120.0).abs() < 0.1, "and the return");
        crate::worker::take_speed_samples(id);
    }

    #[test]
    fn speed_attempts_reach_the_network_page_in_their_own_runs() {
        use crate::network::{
            speed::SpeedPhase, MeasurePhase, MeasureSource, NetworkSample, ProbeKind, ProbeOutcome,
            ProbeRunId, ProbeTarget, TargetKind, SPEED_RUN_BASE,
        };
        let mut a = fixture_app();
        let (_dir, history) = scratch_history("samples");
        a.history_path = Some(history);
        a.net.target("192.0.2.1").unwrap();
        let target = ProbeTarget {
            kind: TargetKind::User,
            host: "192.0.2.1".into(),
            port: None,
        };
        let s = |seq: u32, phase| {
            NetworkSample::new(
                ProbeRunId(SPEED_RUN_BASE + 1),
                seq,
                target.clone(),
                None,
                ProbeKind::Icmp,
                MeasureSource::SpeedTest,
                MeasurePhase::SpeedTest(phase),
                1_000_000 + u64::from(seq) * 1000,
                0,
                ProbeOutcome::Success,
                Some(10.0 + f64::from(seq)),
            )
        };
        a.speed_run = 7_000_000;
        let (id, _, _) = a.start_speed_test();
        let run = done(crate::speedtest::SpeedResult {
            download_bps: 1.0,
            ..Default::default()
        });
        crate::worker::file_speed_samples(
            id,
            vec![
                s(1, SpeedPhase::IdleBaseline),
                s(5, SpeedPhase::Download),
                s(9, SpeedPhase::Recovery),
            ],
        );
        a.on_speed_done(id, Ok(run));
        let rows = a.net.rows();
        assert_eq!(rows.len(), 3);
        assert!(rows.iter().all(|r| r.run.0 == SPEED_RUN_BASE + 1));
        assert!(rows
            .iter()
            .any(|r| r.phase == MeasurePhase::SpeedTest(SpeedPhase::Recovery)));
        assert_eq!(
            a.net.stats().attempts,
            0,
            "loaded attempts stay out of the stats"
        );
    }

    /// A speed history file inside a [`crate::test_env::Scratch`] directory.
    fn scratch_history(name: &str) -> (crate::test_env::Scratch, std::path::PathBuf) {
        let d = crate::test_env::Scratch::new(&format!("app-hist-{name}"));
        let file = d.path().join("speed-history.jsonl");
        (d, file)
    }

    #[test]
    fn speed_guard() {
        let mut a = fixture_app();
        let (run, _, _) = a.start_speed_test();
        let mut tick = crate::speedtest::SpeedProgress {
            bytes: 90,
            rate_bps: 800.0,
            phase: crate::speedtest::Phase::Download,
        };
        a.on_speed_progress(run, tick.clone());
        let keep = tick.clone();
        tick.phase = crate::speedtest::Phase::Upload;
        a.on_speed_progress(run + 1, tick.clone());
        tick.bytes = 0;
        a.on_speed_progress(run, tick);
        assert_eq!(a.speed_progress, Some(keep));
        assert!(!a.begin_speed_test());
    }

    #[test]
    fn a_finished_run_is_saved_once_and_scrollable_beyond_classic() {
        let mut a = fixture_app();
        a.history_writable = true;
        let (_dir, history) = scratch_history("once");
        a.history_path = Some(history);
        a.speed_context = Some(crate::app::SpeedContext::default());
        for _ in 0..12 {
            let r = crate::speedtest::SpeedResult {
                download_bps: 1.0,
                at_unix: unix_now(),
                ..crate::speedtest::SpeedResult::default()
            };
            a.speed_run += 1;
            a.on_speed_done(a.speed_run, Ok(done(r)));
        }
        assert_eq!(a.history.len(), 12);
        assert!(a.history.len() > crate::history::SHOWN);
        assert_eq!(a.history_total, 12);
        let p = a.history_path.clone().unwrap();
        assert_eq!(std::fs::read_to_string(&p).unwrap().lines().count(), 12);
        let _ = std::fs::remove_dir_all(p.parent().unwrap());
    }

    #[test]
    fn a_failed_run_is_not_saved() {
        let mut a = fixture_app();
        a.history_writable = true;
        let (_dir, history) = scratch_history("failed");
        a.history_path = Some(history);
        a.speed_run += 1;
        a.on_speed_done(a.speed_run, Err("offline".into()));
        assert!(a.history.is_empty());
        assert!(!a.history_path.clone().unwrap().exists());
        let _ = std::fs::remove_dir_all(a.history_path.unwrap().parent().unwrap());
    }

    #[test]
    fn a_write_failure_is_logged_and_shown() {
        let mut a = fixture_app();
        a.history_writable = true;
        let dir = std::env::temp_dir().join(format!("rw-app-ro-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let blocker = dir.join("blocker");
        std::fs::write(&blocker, b"x").unwrap();
        // Parent is a regular file: create_dir_all fails for every user, root too.
        a.history_path = Some(blocker.join("speed-history.jsonl"));
        let r = crate::speedtest::SpeedResult {
            at_unix: unix_now(),
            ..crate::speedtest::SpeedResult::default()
        };
        a.speed_run += 1;
        a.on_speed_done(a.speed_run, Ok(done(r)));
        assert!(a
            .history_warn
            .clone()
            .unwrap_or_default()
            .contains("not saved"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_finished_test_keeps_the_radio_it_ran_on() {
        let mut app = fixture_app();
        app.on_snapshot(fixture_snap(), 2000);
        let (run, _, _) = app.start_speed_test();
        assert!(app.speed_running);
        app.on_speed_done(
            run,
            Ok(done(crate::speedtest::SpeedResult {
                download_bps: 94_000_000.0,
                upload_bps: 12_000_000.0,
                ttfb_ms: 18.0,
                down_bytes: 50_000_000,
                up_bytes: 10_000_000,
                down_secs: 4.2,
                up_secs: 6.6,
                download_url: "http://x/".into(),
                upload_url: "http://y/".into(),
                partial: false,
                short_window: false,
                note: None,
                at_unix: 1_700_000_000,
            })),
        );
        assert!(!app.speed_running);
        assert_eq!(app.speed.as_ref().unwrap().download_bps, 94_000_000.0);
        let ctx = app.speed_context.as_ref().expect("radio snapshot");
        assert!(!ctx.net_type.is_empty());
        let band = app
            .snap
            .as_ref()
            .unwrap()
            .signal
            .band
            .clone()
            .unwrap_or_else(|| "-".into());
        assert_eq!(ctx.band, band);
    }

    #[test]
    fn a_second_t_is_refused_while_a_test_runs() {
        let mut app = fixture_app();
        app.start_speed_test();
        assert!(!app.begin_speed_test());
        assert!(!app.speed_confirm, "no second confirmation appears");
    }

    #[test]
    fn the_app_clamps_the_limits_it_holds() {
        // The clamp is the config crate's, and the app stores its result: 5_000
        // becomes 500, not the default 60. One rule, one place.
        let mut app = fixture_app();
        app.set_speed_cfg(crate::config::Speedtest {
            max_mb: 5_000,
            upload_mb: 0,
            ..crate::config::Speedtest::default()
        });
        assert_eq!(app.speed_cfg.max_mb, 500);
        assert_eq!(app.speed_cfg.upload_mb, 1);
    }

    #[test]
    fn a_result_from_an_older_run_is_ignored() {
        let mut app = fixture_app();
        let (old, _, _) = app.start_speed_test();
        app.on_speed_done(old, Err("cancelled".into()));
        let (current, _, _) = app.start_speed_test();
        // A late answer from the abandoned run must not clear the live one.
        app.on_speed_done(old, Err("late".into()));
        assert!(app.speed_running, "run {current} is still measuring");
        assert_eq!(app.speed_run, current);
    }

    #[test]
    fn every_run_gets_its_own_cancel_flag() {
        let mut app = fixture_app();
        let (first, _, flag) = app.start_speed_test();
        app.cancel_speed_test();
        assert!(flag.load(Ordering::Relaxed));
        let (second, _, fresh) = app.start_speed_test();
        assert_ne!(first, second);
        assert!(
            !fresh.load(Ordering::Relaxed),
            "the new run is not cancelled by the old flag"
        );
        assert!(flag.load(Ordering::Relaxed), "the old flag stays set");
    }

    #[test]
    fn a_test_that_outlives_its_budget_is_cleared() {
        let mut app = fixture_app();
        app.start_speed_test();
        let past = crate::speedtest::worst_case_secs(&app.speed_cfg) + 1;
        app.speed_started = Instant::now().checked_sub(Duration::from_secs(past));
        app.speed_watchdog();
        assert!(!app.speed_running);
        assert!(app.speed_error.is_some());
    }

    #[test]
    fn a_rate_the_device_never_saw_is_flagged() {
        let mut app = fixture_app();
        app.on_snapshot(fixture_snap(), 2000);
        let (run, _, _) = app.start_speed_test();
        // The device reports bytes per second; 100 kB/s is 0.8 Mbps. A measured
        // 94 Mbps cannot have crossed a link the counter never saw.
        app.speed_peak_dl = 100_000;
        app.on_speed_done(
            run,
            Ok(done(crate::speedtest::SpeedResult {
                download_bps: 94_000_000.0,
                down_secs: 4.2,
                ..crate::speedtest::SpeedResult::default()
            })),
        );
        let note = app.speed.as_ref().unwrap().note.clone().unwrap_or_default();
        assert!(note.contains("did not see"), "{note}");
    }

    /// The last minute of the local day `back` days ago (1 = yesterday), found
    /// by watching the stamp change so the test does not assume a timezone.
    fn day_end_before(now: u64, back: u32) -> u64 {
        let mut t = now;
        let mut seen = 0;
        let mut day = crate::signal_history::local_stamp(now)[..10].to_string();
        loop {
            t -= 60;
            let d = crate::signal_history::local_stamp(t)[..10].to_string();
            if d != day {
                seen += 1;
                if seen == back {
                    return t;
                }
                day = d;
            }
            assert!(now - t < 6 * 86_400, "no day boundary found");
        }
    }

    /// The last minute of the local day `now` falls in, found by walking forward
    /// for the same reason: no timezone and no day length is assumed.
    fn day_end_now(now: u64) -> u64 {
        let mut t = now;
        let day = crate::signal_history::local_stamp(now)[..10].to_string();
        loop {
            let next = t + 60;
            if crate::signal_history::local_stamp(next)[..10] != day {
                return t;
            }
            t = next;
            assert!(t - now < 2 * 86_400, "no day boundary found");
        }
    }

    fn keyed_line(at: u64, sinr: f32) -> String {
        let r = crate::signal_history::Row {
            v: crate::signal_history::VERSION,
            at_unix: at,
            net_type: Some("LTE".into()),
            band: Some("B1".into()),
            nr_band: None,
            rsrp_dbm: Some(-96.0),
            rsrq_db: Some(-10.0),
            sinr_db: Some(sinr),
            pci: Some(481),
            endc: Some(false),
            earfcn_dl: Some(1650),
            earfcn_ul: Some(18100),
            tm: Some("TM[4]".into()),
        };
        let mut s = serde_json::to_string(&r).unwrap();
        s.push('\n');
        s
    }

    #[test]
    fn one_alert_is_one_event_and_a_second_check_writes_nothing() {
        let _home = crate::test_env::isolate_data_home("guard-event");
        let log = crate::signal_history::path().expect("a data dir is set");
        std::fs::create_dir_all(log.parent().unwrap()).unwrap();
        // The guard asks for six hours of the day it is handed, so the last
        // minute of today is named here instead of being read: the test must hold
        // at any hour of the real day.
        let now = day_end_now(unix_now());
        let mut body = String::new();
        // Two complete previous days at 9.2 dB, then today at 4.5 dB: a 4.7 dB drop.
        for back in 1..=2 {
            let end = day_end_before(now, back);
            for k in (0..60u64).rev() {
                body.push_str(&keyed_line(end - k * 60, 9.2));
            }
        }
        // Oldest first: the guard reads coverage from the ends of the file.
        for i in (0..360u64).rev() {
            body.push_str(&keyed_line(now - i * 60, 4.5));
        }
        std::fs::write(&log, body).unwrap();

        let mut app = fixture_app();
        app.load_guard_at(now);
        assert!(app.guard.cell.alert, "{:?}", app.guard);
        let events = crate::events::path().unwrap();
        let first = std::fs::read_to_string(&events).unwrap();
        assert_eq!(
            first.lines().filter(|l| l.contains("\"guard\"")).count(),
            1,
            "{first}"
        );
        app.load_guard_at(now);
        let second = std::fs::read_to_string(&events).unwrap();
        assert_eq!(
            second, first,
            "a second check on the same day appends nothing"
        );
    }

    /// `W` on the Device tab opens the confirm; a write already in flight keeps
    /// its own confirm rather than being replaced.
    #[test]
    fn a_renew_confirm_is_refused_while_a_write_is_in_flight() {
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        app.begin_renew_confirm();
        assert!(
            matches!(app.write, WriteState::Confirming(WriteIntent::RenewIp)),
            "{:?}",
            app.write
        );

        app.write = WriteState::Pending {
            intent: WriteIntent::ResetDns,
            since: Instant::now(),
        };
        app.begin_renew_confirm();
        assert!(
            matches!(&app.write, WriteState::Pending { intent, .. } if *intent == WriteIntent::ResetDns),
            "a second write must not replace the one in flight: {:?}",
            app.write
        );
    }

    // ------------------------------------------------------------ budget events

    /// A first read whose month counter was not carried sets no baseline, so
    /// the first sound read is not booked as the whole month used; a month
    /// counter that reads 0 is a measurement and does set one.
    #[test]
    fn a_month_counter_the_read_did_not_carry_books_nothing() {
        let gib = 1024 * 1024 * 1024;
        // A real date: day 0 of the epoch would read as an unset cycle.
        let t0 = 1_796_000_000;
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            1000,
        );
        let mut s = fixture_snap();
        s.generated_at = t0;
        s.quota = Some(crate::model::Quota {
            month_missing: true,
            ..Default::default()
        });
        app.on_snapshot(s.clone(), 0);
        assert_eq!((app.usage.cycle_start, app.usage.base_bytes), (0, 0));
        s.generated_at = t0 + 60;
        s.quota = Some(crate::model::Quota {
            month_dl_bytes: 5 * gib,
            start_day: 1,
            ..Default::default()
        });
        app.on_snapshot(s.clone(), 0);
        assert_eq!(app.usage.base_bytes, 5 * gib);
        assert_eq!(
            crate::usage::used(&s.traffic, s.quota.as_ref(), &app.usage),
            0
        );

        // A later read without the counter holds the last sound figure.
        let mut held = s.clone();
        held.generated_at = t0 + 120;
        held.quota = Some(crate::model::Quota {
            month_missing: true,
            start_day: 1,
            ..Default::default()
        });
        app.on_snapshot(held.clone(), 0);
        assert_eq!(app.usage.base_bytes, 5 * gib, "no reset from a placeholder");
        assert_eq!(
            crate::usage::used(&held.traffic, held.quota.as_ref(), &app.usage),
            0
        );

        let mut zero = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            1000,
        );
        let mut m = fixture_snap();
        m.generated_at = t0;
        m.quota = Some(crate::model::Quota {
            start_day: 1,
            ..Default::default()
        });
        zero.on_snapshot(m, 0);
        assert_ne!(
            zero.usage.cycle_start, 0,
            "a measured zero sets the baseline"
        );
    }

    /// A manual reset needs a figure: a read without the counter the ledger
    /// counts refuses it, so the next sound read is not booked as used.
    #[test]
    fn a_reset_on_a_counter_the_read_did_not_carry_is_refused() {
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            1000,
        );
        assert!(app.reset_sample().is_err(), "no sample yet");
        let mut s = fixture_snap();
        s.generated_at = 1_796_000_000;
        s.quota = Some(crate::model::Quota {
            month_missing: true,
            ..Default::default()
        });
        app.on_snapshot(s.clone(), 0);
        assert_eq!(
            app.reset_sample(),
            Err("counter not read: nothing to reset against")
        );
        s.quota = None;
        s.traffic.totals_missing = true;
        app.on_snapshot(s.clone(), 0);
        assert!(app.reset_sample().is_err());
        s.traffic.totals_missing = false;
        s.traffic.total_dl_bytes = 7;
        s.traffic.total_ul_bytes = 0;
        app.on_snapshot(s, 0);
        assert_eq!(app.reset_sample(), Ok((7, false)));
    }

    /// One snapshot whose lifetime counters sit at `total` bytes, on a named
    /// clock, with no month counter to measure instead.
    fn budget_snap(total: u64, at: u64) -> Snapshot {
        let mut s = fixture_snap();
        s.generated_at = at;
        s.quota = None;
        s.traffic.total_dl_bytes = total;
        s.traffic.total_ul_bytes = 0;
        s
    }

    fn budget_rows() -> Vec<(String, String)> {
        let Some(path) = crate::events::path() else {
            return Vec::new();
        };
        crate::events::load(&path)
            .rows
            .into_iter()
            .filter(|r| r.kind == "budget")
            .map(|r| (r.outcome, r.detail.unwrap_or_default()))
            .collect()
    }

    /// Guards the words `budget_detail` documents for every `Coverage` value, and
    /// that a missing rate or a whole-cycle basis still reaches the detail.
    #[test]
    fn the_budget_event_uses_the_documented_coverage_words() {
        use crate::usage::{Coverage, Projection};
        let base = Projection {
            window_secs: 86_400,
            watched_secs: 86_400,
            coverage: Coverage::Measured,
            per_day: Some(5),
            days_left: None,
            over: false,
        };
        for (c, word) in [
            (Coverage::Measured, "measured"),
            (Coverage::Weak, "thin"),
            (Coverage::Poor, "insufficient"),
        ] {
            assert_eq!(crate::usage::coverage_word(c), word);
            let p = Projection {
                coverage: c,
                ..base
            };
            assert_eq!(
                budget_detail(9, 10, &p, false),
                format!("used 9 of 10 bytes; {word}; 5 B/day")
            );
        }
        let p = Projection {
            per_day: None,
            ..base
        };
        assert_eq!(
            budget_detail(9, 10, &p, true),
            "used 9 of 10 bytes; measured; no rate; router month, whole cycle"
        );
    }

    /// A 1 GiB budget and a counter that walks past 80%, back under it (a read
    /// that does not add), then past 95%. Each crossing is one row, the rotation
    /// arms them again, and nothing under 80 writes at all.
    #[test]
    fn a_budget_threshold_writes_one_event_per_cycle() {
        let _home = crate::test_env::isolate_data_home("budget-thresholds");
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            1,
            2000,
        );
        app.usage_path = Some(
            crate::events::path()
                .expect("a data dir")
                .with_file_name("usage.json"),
        );
        // A 1 GiB budget and a clock of its own; the steps are 70%, 85%, 90% and
        // 97% of it above the starting counter.
        // The reads are 200 s apart so none of them is a gap (GAP_SECS is 300),
        // and the first crossing lands on a 600 s window wide enough to divide.
        let base = 1_790_000_000u64;
        for (total, at) in [
            (base, base),
            (base + 751_619_276, base + 200),
            (base + 751_619_276, base + 400),
            (base + 912_680_550, base + 600),
            (base + 966_367_632, base + 800),
            (base + 1_041_529_568, base + 1_000),
        ] {
            app.on_snapshot(budget_snap(total, at), 0);
        }
        let rows = budget_rows();
        let outcomes: Vec<&str> = rows.iter().map(|(o, _)| o.as_str()).collect();
        assert_eq!(
            outcomes,
            ["80", "95"],
            "one row per threshold, none under 80: {rows:?}"
        );
        assert!(
            rows[0].1.contains("used 912680550 of 1073741824 bytes"),
            "the row carries the number it was measured on: {}",
            rows[0].1
        );
        assert!(
            rows[0].1.contains("B/day"),
            "a watched window gives a rate: {}",
            rows[0].1
        );

        // A new billing cycle restarts the baseline: the bar is empty again, so
        // the same fraction has to be crossed a second time to write a third row.
        let at = base + 1_000 + 40 * 86_400;
        let fresh = 1_800_000_000u64;
        app.on_snapshot(budget_snap(fresh, at), 0);
        assert!(!app.usage.thr_80, "the rotation re-armed the threshold");
        assert_eq!(budget_rows().len(), 2, "a rotation alone writes nothing");
        app.on_snapshot(budget_snap(fresh + 912_680_550, at + 600), 0);
        let outcomes: Vec<String> = budget_rows().into_iter().map(|(o, _)| o).collect();
        assert_eq!(
            outcomes,
            ["80", "95", "80"],
            "the next cycle reports its own crossing"
        );
    }

    /// A start in the middle of a cycle the router already counted past 95%:
    /// the baseline is fresh, but the crossing is judged on the cycle every
    /// surface prints, so the log writes it at once and names the source.
    #[test]
    fn a_budget_crossing_reads_the_router_cycle() {
        let _home = crate::test_env::isolate_data_home("budget-cycle");
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        app.usage_path = Some(
            crate::events::path()
                .expect("a data dir")
                .with_file_name("usage.json"),
        );
        let gib = 1024 * 1024 * 1024u64;
        let mut s = budget_snap(5, 1_790_000_000);
        s.quota = Some(crate::model::Quota {
            month_dl_bytes: 119 * gib,
            start_day: 1,
            ..Default::default()
        });
        app.on_snapshot(s, 0);
        assert_eq!(app.usage.base_bytes, 119 * gib, "a fresh baseline");
        let rows = budget_rows();
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(rows[0].0, "95");
        assert!(
            rows[0].1.contains(&format!("used {} of", 119 * gib))
                && rows[0].1.contains("router month, whole cycle"),
            "{}",
            rows[0].1
        );
    }

    /// `preview` and `status` build the app with no ledger path: the same
    /// snapshot that crosses the threshold above must leave the log empty.
    #[test]
    fn a_preview_never_writes_a_budget_event() {
        let _home = crate::test_env::isolate_data_home("budget-preview");
        let mut app = App::new(
            Theme::get("terminal"),
            GraphStyle::Braille,
            View::Full,
            1,
            2000,
        );
        assert!(app.usage_path.is_none(), "a preview owns no ledger file");
        app.on_snapshot(budget_snap(1_100_000_000, 2_400), 0);
        assert!(budget_rows().is_empty(), "a preview frame wrote a row");
        assert!(!app.usage.thr_80 && !app.usage.thr_95);
    }

    /// A ledger saved against the router's month counter meets a first
    /// snapshot whose month read failed: the baseline, the source and the
    /// used figure stay, and only a refusal switches to the lifetime counters.
    #[test]
    fn an_unknown_quota_at_startup_keeps_the_router_month_ledger() {
        let mut app = fixture_app();
        app.usage = crate::usage::Usage {
            router: "192.168.8.1".into(),
            base_bytes: 3_000_000_000,
            source: 1,
            cycle_start: 20_000,
            last_at: 1_000,
            last_dl: 40_000_000_000,
            last_ul: 2_000_000_000,
            last_total: 5_000_000_000,
            total_at: 1_000,
            ..Default::default()
        };
        let mut snap = fixture_snap();
        snap.router = "192.168.8.1".into();
        snap.generated_at = 1_060;
        snap.quota = None;
        snap.unsupported.clear();
        snap.traffic.total_dl_bytes = 40_100_000_000;
        snap.traffic.total_ul_bytes = 2_000_000_000;
        assert!(app.quota_unknown(&snap));
        app.on_snapshot(snap.clone(), 0);
        assert_eq!(app.usage.source, 1, "a failed read is not a lost counter");
        assert_eq!(app.usage.base_bytes, 3_000_000_000);
        assert_eq!(app.usage.last_total, 5_000_000_000);
        assert_eq!(app.usage.total_at, 1_000);
        assert_eq!(app.usage.last_at, 1_060, "the lifetime pair still moves");
        assert!(app.usage.gaps.is_empty(), "{:?}", app.usage.gaps);

        // The firmware refusing the counter is the one signal that it is gone.
        snap.generated_at = 1_120;
        snap.unsupported = vec!["quota".into()];
        assert!(!app.quota_unknown(&snap));
        app.on_snapshot(snap, 0);
        assert_eq!(app.usage.source, 0, "a refusal switches the source");
        assert_eq!(app.usage.base_bytes, 42_100_000_000);
    }
}
