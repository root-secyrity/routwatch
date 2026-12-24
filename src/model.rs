use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Nr {
    pub rsrp_dbm: Option<f32>,
    pub rsrq_db: Option<f32>,
    pub sinr_db: Option<f32>,
    pub band: Option<String>,
    pub dl_mhz: Option<u32>,
    pub ul_mhz: Option<u32>,
    /// The kHz form, as on `Signal::dl_khz`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dl_khz: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ul_khz: Option<u32>,
    pub dl_mcs: Option<u8>,
    pub ul_mcs: Option<u8>,
    /// `nrearfcn`, kept as the firmware writes it: `DL:528980 UL:528980`.
    pub earfcn: Option<String>,
    /// `nrdlbandwidth` / `nrulbandwidth`, kept as text: `100MHz`.
    pub dl_bw: Option<String>,
    pub ul_bw: Option<String>,
    /// `nrrank`: MIMO layers, 1..=8. Anything else is not a reading.
    pub rank: Option<u8>,
    /// `nrbler` as a percentage, 0..=100.
    pub bler_pct: Option<f32>,
    /// `nrcqi0`/`nrcqi1`, 0..=15; 127 is the firmware's padding, not a reading.
    pub cqi: Option<u8>,
    /// `nrtxpower` in dBm when the firmware sends a bare number.
    pub txpower_dbm: Option<f32>,
}

impl Nr {
    /// An NR RSRP, RSRQ or SINR. The other NR fields describe the carrier and
    /// are kept, but they are no measurement of the NR leg.
    pub fn has_reading(&self) -> bool {
        self.rsrp_dbm.is_some() || self.rsrq_db.is_some() || self.sinr_db.is_some()
    }

    /// Enough to print an NR line: a reading, or the band the frequency names.
    pub fn has_figure(&self) -> bool {
        self.has_reading() || self.band.is_some()
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Signal {
    pub rsrp_dbm: Option<f32>,
    pub rsrq_db: Option<f32>,
    pub sinr_db: Option<f32>,
    pub rssi_dbm: Option<f32>,
    pub band: Option<String>,
    pub dl_mhz: Option<u32>,
    pub ul_mhz: Option<u32>,
    /// The same frequency in kHz when the firmware sends kHz, so a 100 kHz
    /// raster step such as 1812.5 MHz is not cut to 1812.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dl_khz: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ul_khz: Option<u32>,
    pub dl_bw: Option<String>,
    pub ul_bw: Option<String>,
    pub earfcn: Option<String>,
    pub pci: Option<u32>,
    pub cell_id: Option<String>,
    pub enodeb: Option<String>,
    pub tac: Option<u32>,
    pub tm: Option<String>,
    pub dl_mcs: Option<u8>,
    /// Second DL carrier when carrier aggregation is active (mcsDownCarrier1Code1).
    pub dl_mcs_secondary: Option<u8>,
    pub ul_mcs: Option<u8>,
    pub cqi: Option<u8>,
    pub pusch_dbm: Option<f32>,
    /// Uplink control channel power, the `PPucch` part of `<txpower>`.
    pub pucch_dbm: Option<f32>,
    /// None means this firmware exposes no NR fields - never render zeros instead.
    pub nr: Option<Nr>,
}

/// The router's own monthly accounting, when the firmware exposes it.
/// `month_dl_bytes` and `month_ul_bytes` are the counters behind
/// `monitoring/month_statistics`; `start_day` comes from
/// `monitoring/start_date` and defaults to 1 when that endpoint is refused.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Quota {
    pub month_dl_bytes: u64,
    pub month_ul_bytes: u64,
    /// Billing cycle start day of month, 1..=28.
    pub start_day: u8,
    pub data_limit_bytes: Option<u64>,
    /// `MonthLastClearTime` exactly as the firmware writes it.
    pub last_clear: Option<String>,
    /// Unix time this counter was read; 0 when unknown (a recording, a
    /// fixture). A read that fails keeps the last counter on screen, and this
    /// stamp is what stops the budget ledger from dating that held figure as
    /// a fresh one. Never serialized, so `--json` and recordings keep their shape.
    #[serde(skip_serializing)]
    pub read_at: u64,
    /// A month counter was absent or not a number. The figures then hold 0
    /// only as a placeholder: the budget ledger takes the read as one that
    /// did not count the month, so no baseline, reset or consumption comes
    /// from it. Written only when set.
    #[serde(default, skip_serializing_if = "is_false")]
    pub month_missing: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Traffic {
    pub dl_rate_bytes: u64,
    pub ul_rate_bytes: u64,
    pub session_dl_bytes: u64,
    pub session_ul_bytes: u64,
    pub total_dl_bytes: u64,
    pub total_ul_bytes: u64,
    pub session_secs: u64,
    pub total_secs: u64,
    /// The download rate was absent or not a number in this read. The rate
    /// field then holds 0 only as a placeholder: the read measured nothing,
    /// so the history keeps a gap, not a zero. Written only when set, so a
    /// recording without the key reads as a valid observation.
    #[serde(default, skip_serializing_if = "is_false")]
    pub dl_rate_missing: bool,
    /// The upload rate, independently of the download rate.
    #[serde(default, skip_serializing_if = "is_false")]
    pub ul_rate_missing: bool,
    /// At least one lifetime total was absent or not a number. The usage
    /// ledger skips such a read: a placeholder 0 would look like a counter
    /// reset and a later real total like traffic nobody watched.
    #[serde(default, skip_serializing_if = "is_false")]
    pub totals_missing: bool,
    /// A session counter was absent or not a number: the session figures
    /// are display-only, and a missing one prints `n/a`, not 0.
    #[serde(default, skip_serializing_if = "is_false")]
    pub session_missing: bool,
}

fn is_false(v: &bool) -> bool {
    !*v
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Connection {
    pub status_code: u16,
    pub status: String,
    pub net_type: String,
    pub net_type_ex: String,
    pub endc: bool,
    pub endc_restricted: bool,
    pub signal_bars: u8,
    pub nr_bars: u8,
    pub roaming: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Plmn {
    pub name: String,
    pub short: String,
    pub numeric: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Device {
    pub name: Option<String>,
    pub serial: Option<String>,
    pub imei: Option<String>,
    pub hardware: Option<String>,
    pub software: Option<String>,
    pub webui: Option<String>,
    pub wan_ip: Option<String>,
    pub wan_ipv6: Option<String>,
    pub mac: Option<String>,
    pub uptime_secs: Option<u64>,
    pub workmode: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Client {
    pub name: Option<String>,
    pub ip: Option<String>,
    pub mac: Option<String>,
    pub freq: Option<String>,
    pub ssid: Option<String>,
    pub associated_secs: u64,
}

/// A host on one of the CPE's LAN ports, read from `lan/HostInfo`.
///
/// H122-373, measured 2026-12-06, unverified by any test: active Ethernet
/// hosts did not overlap the Wi-Fi list. Combined totals still deduplicate
/// MACs across both documents (`unique_mac_host_totals`); that measurement
/// does not establish disjoint lists on other firmware.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WiredHost {
    pub name: Option<String>,
    pub ip: Option<String>,
    pub mac: Option<String>,
    /// Link speed as the firmware reports it. The unit is inferred as Mb/s
    /// from a gigabit port reading 1000; Huawei documents none.
    pub speed_mbps: Option<u32>,
    /// The firmware's own spelling (`STATIC`, `DHCP`), mapped only when drawn.
    pub address_source: Option<String>,
}

/// A host `lan/HostInfo` lists as not active: a device the router leased an
/// address to before, on any interface. The document sends no time for these
/// rows, so none is kept.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct KnownHost {
    pub name: Option<String>,
    pub ip: Option<String>,
    pub mac: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NetMode {
    pub network_mode: Option<String>,
    pub network_band: Option<String>,
    pub lte_band: Option<String>,
    pub network_option: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SmsMessage {
    pub index: Option<String>,
    pub phone: Option<String>,
    pub content: Option<String>,
    pub date: Option<String>,
    pub unread: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PinStatus {
    pub sim_state: Option<String>,
    pub pin_state: Option<String>,
    pub pin_retries: Option<String>,
    pub puk_retries: Option<String>,
}

impl PinStatus {
    /// 258, 259 and 260 are read as a SIM waiting for a PIN or a PUK. That is
    /// the Huawei convention, unverified: no locked SIM has been measured here.
    pub fn locked(&self) -> bool {
        matches!(
            self.sim_state.as_deref(),
            Some("258") | Some("259") | Some("260")
        )
    }

    /// The SIM state as a person reads it. 257 is the ready state: measured on
    /// an H122-373 at 11.0.2.21(H329SP1C7002), 2026-11-22, beside a connected
    /// link. Every other code is printed as the router sent it, because none
    /// has been measured.
    pub fn sim_state_label(&self) -> String {
        match self.sim_state.as_deref() {
            Some("257") => "ready (257)".to_string(),
            Some(code) => code.to_string(),
            None => "-".to_string(),
        }
    }
}

/// One Wi-Fi radio as `wlan/status-switch-settings` lists it. The firmware names
/// a radio by `index` and a TR-098 path in `ID`, never by band, so the band is not
/// guessed here (H122-373, WEBUI 11.0.2.21, 2026-12-04: indexes 0 and 1).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WifiSwitch {
    pub index: String,
    pub id: String,
    /// `wifienable`; `None` when the element is missing or carries another value.
    pub enabled: Option<bool>,
}

impl WifiSwitch {
    pub fn label(&self) -> String {
        format!("radio {}", self.index)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DeviceExtras {
    pub pin: Option<PinStatus>,
    pub mobile_data: Option<bool>,
    pub sms_inbox: Vec<SmsMessage>,
    /// Why the inbox could not be read (e.g. "invalid request or session (100005)").
    pub sms_error: Option<String>,
    /// Empty when the firmware refused the read: an empty list never means "off".
    #[serde(default)]
    pub wifi_radios: Vec<WifiSwitch>,
    /// Whether the firmware offers a cell or frequency lock (`lock_freq_switch` in
    /// `net/net-feature-switch`); `None` when it did not say.
    #[serde(default)]
    pub cell_lock: Option<bool>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DnsInfo {
    /// `DnsStatus` exactly as the device reports it. The DHCP page uses `0` for two
    /// typed servers and `1` when the router answers itself (`js/dhcp.js`), but it is
    /// not trustworthy across firmwares, so `is_manual()` decides from the addresses.
    pub status: Option<String>,
    pub primary: Option<String>,
    pub secondary: Option<String>,
    /// The router's own LAN address (`DhcpIPAddress`). Advertising it for both
    /// servers is what the DHCP panel calls automatic: the router resolves.
    pub lan_ip: Option<String>,
    /// Whether this firmware exposes the LAN DHCP DNS setting at all, read from
    /// `dhcp/feature-switch`. `None` means the device did not say (no such endpoint),
    /// which is an older firmware and is treated as writable, as before.
    pub editable: Option<bool>,
}

impl DnsInfo {
    /// True when the advertised servers are not the router itself.
    ///
    /// Decided by the addresses because `DnsStatus` is a flag, not a mode: the live box
    /// reports `1` while serving `192.168.8.1 / 192.168.8.1`. A firmware that hides its
    /// LAN IP falls back to the old reading *or* "the two servers differ" - custom servers
    /// almost never share an address, while the router's own pair always does. That
    /// covers `fixtures/sample-snapshot-5g.json` (status `1`, two custom servers, no
    /// `DhcpIPAddress`).
    pub fn is_manual(&self) -> bool {
        match (self.primary.as_deref(), self.secondary.as_deref()) {
            (Some(p), Some(s)) => match self.lan_ip.as_deref() {
                Some(lan) => !(p == lan && s == lan),
                None => self.status.as_deref() == Some("0") || p != s,
            },
            _ => self.status.as_deref() == Some("0"),
        }
    }
}

/// The `dhcp/settings` document as the firmware holds it.
///
/// `POST dhcp/settings` is a whole-document write: the firmware validates field
/// names, so a body carrying only the DNS trio is refused (100005) or ignored.
/// Reading it first and echoing it back is the only safe way to change one part.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DhcpSettings {
    pub dhcp_ip: Option<String>,
    pub netmask: Option<String>,
    pub dhcp_status: Option<String>,
    pub start_ip: Option<String>,
    pub end_ip: Option<String>,
    pub lease_time: Option<String>,
    pub dns_status: Option<String>,
    pub primary: Option<String>,
    pub secondary: Option<String>,
    pub homeurl: Option<String>,
    pub access_ip: Option<String>,
    /// The exact XML between `<response>` and `</response>`, as received. Empty when the
    /// document was built by hand (tests, mocks).
    pub raw_inner: String,
}

/// `DnsStatus` for two typed servers, and for the router answering DNS itself. The
/// H122-373 web UI sends this pair (`js/dhcp.js`, read 2026-12-24). That firmware hides
/// the setting, so the effect of a write is unverified on a real device.
pub(crate) const DNS_STATUS_MANUAL: &str = "0";
pub(crate) const DNS_STATUS_ROUTER: &str = "1";

impl DhcpSettings {
    /// Attach the source text so the write can echo it byte for byte.
    pub fn with_raw(mut self, inner: &str) -> Self {
        self.raw_inner = inner.to_string();
        self
    }

    /// The `DnsStatus` a write of these two servers sends, or `None` when the device's
    /// document has no such element: a firmware validates names, so it is never invented.
    ///
    /// The router's own address in both slots is the router answering DNS itself, however
    /// it was typed. Any other pair is a typed one.
    pub(crate) fn dns_status_for(&self, primary: &str, secondary: &str) -> Option<&'static str> {
        let present = if self.raw_inner.trim().is_empty() {
            self.dns_status.is_some()
        } else {
            whole_element(&self.raw_inner, "DnsStatus").is_some()
        };
        let own = self.dhcp_ip.as_deref().map(str::trim);
        let router = own == Some(primary.trim()) && own == Some(secondary.trim());
        present.then_some(if router {
            DNS_STATUS_ROUTER
        } else {
            DNS_STATUS_MANUAL
        })
    }

    /// The whole document with the two DNS servers replaced.
    ///
    /// The raw text is echoed and only the two addresses and `DnsStatus` change, so an
    /// element this code does not model (the mock's `Domains`, or a field another firmware
    /// adds) survives. `DnsStatus` follows the addresses (see `dns_status_for`). When no
    /// raw text is available the known fields are serialised instead.
    pub fn body_with_dns(&self, primary: &str, secondary: &str) -> String {
        let inner = if self.raw_inner.trim().is_empty() {
            self.known_fields_inner()
        } else {
            self.raw_inner.clone()
        };
        let inner = set_element(&inner, "PrimaryDns", primary);
        let inner = set_element(&inner, "SecondaryDns", secondary);
        let inner = match self.dns_status_for(primary, secondary) {
            Some(status) => set_element(&inner, "DnsStatus", status),
            None => inner,
        };
        format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><request>{inner}</request>")
    }

    /// Fallback body for a document with no source text: the fields this code models, in
    /// the order the firmware reports them, without `DnsStatus` when none was read.
    fn known_fields_inner(&self) -> String {
        fn el(name: &str, value: Option<&String>) -> String {
            format!(
                "<{name}>{}</{name}>",
                crate::xml::esc(value.map(String::as_str).unwrap_or(""))
            )
        }
        let mut inner = String::new();
        inner.push_str(&el("DhcpIPAddress", self.dhcp_ip.as_ref()));
        inner.push_str(&el("DhcpLanNetmask", self.netmask.as_ref()));
        inner.push_str(&el("DhcpStatus", self.dhcp_status.as_ref()));
        inner.push_str(&el("DhcpStartIPAddress", self.start_ip.as_ref()));
        inner.push_str(&el("DhcpEndIPAddress", self.end_ip.as_ref()));
        inner.push_str(&el("DhcpLeaseTime", self.lease_time.as_ref()));
        if self.dns_status.is_some() {
            inner.push_str(&el("DnsStatus", self.dns_status.as_ref()));
        }
        inner.push_str(&el("PrimaryDns", self.primary.as_ref()));
        inner.push_str(&el("SecondaryDns", self.secondary.as_ref()));
        inner.push_str(&el("homeurl", self.homeurl.as_ref()));
        inner.push_str(&el("accessipaddress", self.access_ip.as_ref()));
        inner
    }
}

/// The byte range of one element in a flat document, tags included. The self-closing
/// spelling is the same element with an empty body.
fn whole_element(inner: &str, name: &str) -> Option<(usize, usize)> {
    let close = format!("</{name}>");
    if let Some(start) = inner.find(&format!("<{name}>")) {
        let len = inner[start..].find(&close)? + close.len();
        return Some((start, start + len));
    }
    [format!("<{name}/>"), format!("<{name} />")]
        .iter()
        .find_map(|tag| inner.find(tag).map(|start| (start, start + tag.len())))
}

/// Replace one element's body in place, or append the element when the document lacks it.
///
/// Flat documents only, which is what this endpoint returns.
fn set_element(inner: &str, name: &str, value: &str) -> String {
    let element = format!("<{name}>{}</{name}>", crate::xml::esc(value));
    match whole_element(inner, name) {
        Some((start, end)) => format!("{}{element}{}", &inner[..start], &inner[end..]),
        None => format!("{inner}{element}"),
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SmsCount {
    pub unread: u32,
    pub inbox: u32,
    pub outbox: u32,
    pub draft: u32,
    pub max: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Snapshot {
    pub generated_at: u64,
    pub router: String,
    pub signal: Signal,
    pub traffic: Traffic,
    pub connection: Connection,
    pub plmn: Plmn,
    pub device: Device,
    pub net_mode: NetMode,
    pub clients: Vec<Client>,
    pub sms: Option<SmsCount>,
    #[serde(default)]
    pub dns: Option<DnsInfo>,
    /// Router-reported temperature in °C. `None` means this firmware has no
    /// `device/temperature` endpoint - never render it as 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f32>,
    /// LTE bands this firmware reports as supported (read from net-mode-list).
    #[serde(default)]
    pub supported_bands: Vec<u32>,
    /// The device's own "all bands" mask - never a hardcoded constant.
    #[serde(default)]
    pub all_bands_mask: Option<String>,
    /// The network-level all-bands mask from `BandList`. On H122-373 this is the
    /// 32-bit `3FFFFFFF` the firmware itself echoes in `NetworkBand`, while
    /// `all_bands_mask` holds the 64-bit value from `LTEBandList`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network_bands_mask: Option<String>,
    /// Ids of reads this firmware refused (`unsupported`, `denied`, or a plain
    /// 404). A panel that reads one says so; an empty list is omitted from
    /// `--json`, so nothing changes for a firmware that answers everything.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unsupported: Vec<String>,
    /// The router's own month counters. `None` when the firmware refuses
    /// `monitoring/month_statistics`; the UI then says "local ledger".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quota: Option<Quota>,
    /// Active hosts on the LAN ports. `None` means the read did not happen
    /// (an older recording, a refusal recorded in `unsupported` as `wired`),
    /// which the UI never draws as zero.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wired_hosts: Option<Vec<WiredHost>>,
    /// Hosts the router lists as not active, for the Clients tab only. Never
    /// serialised: the `--json` contract does not carry them, so a recording
    /// replays without these rows.
    #[serde(default, skip_serializing)]
    pub known_hosts: Option<Vec<KnownHost>>,
    /// Ids of the client lists (`clients`, `wired`) whose latest read failed
    /// without a refusal. The previous list stays on screen, but presence must
    /// read it as unknown: a stale list is not an observation. Never
    /// serialised, so the `--json` contract is unchanged.
    #[serde(default, skip_serializing)]
    pub unread: Vec<String>,
    /// Unix second the Wi-Fi list on this frame was read, and the same for the
    /// cable list; 0 when no read of it answered. The worker reads the two lists
    /// in separate stages and publishes the frame later still, so the client
    /// ledger dates each device from its own list, never from `generated_at`.
    /// Never serialised, like `unread`.
    #[serde(default, skip_serializing)]
    pub wifi_read_at: u64,
    #[serde(default, skip_serializing)]
    pub wired_read_at: u64,
}

/// How one client list (`clients` for Wi-Fi, `wired` for the cable ports)
/// stands on a frame. A read that answered with no rows is `Read`: an empty
/// list is a measured zero.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClientSource {
    /// The latest read answered.
    Read,
    /// The latest read failed without a refusal; any rows shown are the last
    /// ones read, not an observation.
    Missing,
    /// The firmware refused the endpoint.
    Unsupported,
}

impl Snapshot {
    /// Where one client list stands: `id` is `clients` or `wired`. A cable
    /// list that is absent without a refusal was not read.
    pub fn client_source(&self, id: &str) -> ClientSource {
        if self.unsupported.iter().any(|u| u == id) {
            ClientSource::Unsupported
        } else if self.unread.iter().any(|u| u == id)
            || (id == "wired" && self.wired_hosts.is_none())
        {
            ClientSource::Missing
        } else {
            ClientSource::Read
        }
    }

    /// Both lists together: `complete` when none is missing and one was read,
    /// `partial` when one was read and the other is missing, `missing` when
    /// none was read and one is missing, `unsupported` when both were refused.
    pub fn clients_source(&self) -> &'static str {
        let both = [self.client_source("clients"), self.client_source("wired")];
        let read = both.contains(&ClientSource::Read);
        let missing = both.contains(&ClientSource::Missing);
        match (read, missing) {
            (true, false) => "complete",
            (true, true) => "partial",
            (false, true) => "missing",
            (false, false) => "unsupported",
        }
    }

    /// The Wi-Fi client count as words for a person: `n/a` when the list was
    /// not read on this frame and is empty, `N held` when it shows the last
    /// list read, and the count otherwise (0 included: an empty read list).
    pub fn wifi_count_text(&self) -> String {
        match self.client_source("clients") {
            ClientSource::Read => self.clients.len().to_string(),
            ClientSource::Missing if self.clients.is_empty() => "n/a".to_string(),
            ClientSource::Missing => format!("{} held", self.clients.len()),
            ClientSource::Unsupported => "n/a".to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sim_state_label_keeps_the_raw_code() {
        let pin = |code: Option<&str>| PinStatus {
            sim_state: code.map(str::to_string),
            ..PinStatus::default()
        };
        assert_eq!(pin(Some("257")).sim_state_label(), "ready (257)");
        assert_eq!(pin(Some("258")).sim_state_label(), "258");
        assert_eq!(pin(Some("1")).sim_state_label(), "1");
        assert_eq!(pin(None).sim_state_label(), "-");
    }

    /// An extras document saved before the Wi-Fi fields existed still loads.
    #[test]
    fn extras_written_before_wifi_still_load() {
        let old = r#"{"pin":null,"mobile_data":true,"sms_inbox":[],"sms_error":null}"#;
        let x: DeviceExtras = serde_json::from_str(old).expect("old extras");
        assert!(x.wifi_radios.is_empty());
        assert_eq!(x.cell_lock, None);
    }

    const LIVE: &str = "<response><DnsStatus>1</DnsStatus><DhcpStartIPAddress>192.168.8.100</DhcpStartIPAddress><DhcpIPAddress>192.168.8.1</DhcpIPAddress><accessipaddress></accessipaddress><homeurl>homerouter.cpe</homeurl><DhcpStatus>1</DhcpStatus><DhcpLanNetmask>255.255.255.0</DhcpLanNetmask><SecondaryDns>192.168.8.1</SecondaryDns><PrimaryDns>192.168.8.1</PrimaryDns><DhcpEndIPAddress>192.168.8.200</DhcpEndIPAddress><DhcpLeaseTime>86400</DhcpLeaseTime></response>";

    #[test]
    fn a_dns_document_is_read_whole_and_written_whole() {
        let node = crate::xml::parse(LIVE).unwrap();
        let doc =
            crate::router::parse::parse_dhcp(&node).with_raw(&crate::xml::inner_of_document(LIVE));
        assert_eq!(doc.dhcp_ip.as_deref(), Some("192.168.8.1"));
        assert_eq!(doc.lease_time.as_deref(), Some("86400"));
        let body = doc.body_with_dns("1.1.1.1", "1.0.0.1");
        for field in [
            "DhcpIPAddress",
            "DhcpLanNetmask",
            "DhcpStatus",
            "DhcpStartIPAddress",
            "DhcpEndIPAddress",
            "DhcpLeaseTime",
            "DnsStatus",
            "PrimaryDns",
            "SecondaryDns",
            "homeurl",
            "accessipaddress",
        ] {
            assert!(
                body.contains(&format!("<{field}>")),
                "{field} missing: {body}"
            );
        }
        assert!(body.contains("<PrimaryDns>1.1.1.1</PrimaryDns>"), "{body}");
        assert!(
            body.contains("<DnsStatus>0</DnsStatus>"),
            "typed servers send DnsStatus 0: {body}"
        );
        let expected = crate::xml::inner_of_document(LIVE)
            .replace("<DnsStatus>1<", "<DnsStatus>0<")
            .replace("<PrimaryDns>192.168.8.1<", "<PrimaryDns>1.1.1.1<")
            .replace("<SecondaryDns>192.168.8.1<", "<SecondaryDns>1.0.0.1<");
        assert_eq!(
            crate::xml::inner_of_document(&body),
            expected,
            "every other element keeps the device's own bytes"
        );
    }

    /// The router's own address in both slots is the state a reset writes, so it carries
    /// the reset's `DnsStatus`; one slot alone is still a typed pair.
    #[test]
    fn the_router_address_twice_is_not_a_typed_dns_pair() {
        let node = crate::xml::parse(LIVE).unwrap();
        let doc =
            crate::router::parse::parse_dhcp(&node).with_raw(&crate::xml::inner_of_document(LIVE));
        let status = |p, s| doc.dns_status_for(p, s);
        assert_eq!(status("192.168.8.1", "192.168.8.1"), Some("1"));
        assert_eq!(status(" 192.168.8.1", "192.168.8.1 "), Some("1"));
        assert_eq!(status("192.168.8.1", "1.0.0.1"), Some("0"));
        assert_eq!(status("1.1.1.1", "1.1.1.1"), Some("0"));
        let no_lan = DhcpSettings {
            dhcp_ip: None,
            ..doc.clone()
        };
        assert_eq!(no_lan.dns_status_for("1.1.1.1", "1.0.0.1"), Some("0"));
    }

    /// `<Name/>` is a present element with an empty body: it takes the value where it
    /// stands, and the body never names a field twice.
    #[test]
    fn a_self_closing_dns_status_is_replaced_not_duplicated() {
        for empty in [
            "<DnsStatus/><PrimaryDns/><SecondaryDns/>",
            "<DnsStatus /><PrimaryDns /><SecondaryDns />",
            "<DnsStatus></DnsStatus><PrimaryDns></PrimaryDns><SecondaryDns></SecondaryDns>",
        ] {
            let doc = DhcpSettings::default().with_raw(&format!("{empty}<Domains>x</Domains>"));
            assert_eq!(
                crate::xml::inner_of_document(&doc.body_with_dns("1.1.1.1", "1.0.0.1")),
                "<DnsStatus>0</DnsStatus><PrimaryDns>1.1.1.1</PrimaryDns>\
                 <SecondaryDns>1.0.0.1</SecondaryDns><Domains>x</Domains>"
            );
        }
    }

    /// An element this code does not model must survive the write, not be dropped by
    /// re-serialisation: that is the class of bug the whole-document fix exists for.
    #[test]
    fn an_unknown_element_survives_the_write() {
        let text = "<response><DnsStatus>1</DnsStatus><DhcpIPAddress>192.168.8.1</DhcpIPAddress><Domains>homerouter.cpe</Domains><PrimaryDns>192.168.8.1</PrimaryDns><SecondaryDns>192.168.8.1</SecondaryDns></response>";
        let node = crate::xml::parse(text).unwrap();
        let doc =
            crate::router::parse::parse_dhcp(&node).with_raw(&crate::xml::inner_of_document(text));
        let body = doc.body_with_dns("1.1.1.1", "1.0.0.1");
        assert!(body.contains("<Domains>homerouter.cpe</Domains>"), "{body}");
        assert!(body.contains("<PrimaryDns>1.1.1.1</PrimaryDns>"), "{body}");
        assert!(
            !body.contains("<PrimaryDns>192.168.8.1</PrimaryDns>"),
            "{body}"
        );
    }

    /// The live box answers DnsStatus=1 while serving the router itself: status is
    /// a flag, not a mode. Manual means "not the router's own address".
    #[test]
    fn manual_is_decided_by_the_addresses_not_by_dns_status() {
        let router_itself = DnsInfo {
            status: Some("1".into()),
            primary: Some("192.168.8.1".into()),
            secondary: Some("192.168.8.1".into()),
            lan_ip: Some("192.168.8.1".into()),
            editable: None,
        };
        assert!(!router_itself.is_manual());
        let custom = DnsInfo {
            primary: Some("1.1.1.1".into()),
            secondary: Some("1.0.0.1".into()),
            ..router_itself.clone()
        };
        assert!(custom.is_manual());
        let unknown_lan = DnsInfo {
            lan_ip: None,
            status: Some("0".into()),
            primary: Some("1.1.1.1".into()),
            secondary: Some("1.0.0.1".into()),
            editable: None,
        };
        assert!(
            unknown_lan.is_manual(),
            "old firmware keeps the old reading"
        );
    }
}
