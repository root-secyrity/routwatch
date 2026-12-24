//! A fake Huawei CPE that lives inside the test binary.
//!
//! `fixtures/` starts *after* the parser, so the whole transport half of the
//! tool - the session handshake, cookie and token juggling, HTTP status mapping,
//! firmware error codes - had no test at all. This module puts a real TCP
//! listener behind `127.0.0.1:0` and answers the endpoints a firmware exposes,
//! per profile, so the client and `headless::collect` are exercised end to end
//! without a router and without a new dependency.
//!
//! It also caught two defects nothing else could: `doctor` asking `GET /api//`
//! (a path no firmware promises) and a 404 on `wlan/host-list` being drawn as
//! "0 clients". Both are now held by tests in this file.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::sync::Mutex;
use std::thread::JoinHandle;

/// What a firmware answers. A profile is the difference between two models, and
/// the only place a new one has to be described.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Profile {
    /// The reference router: every section fills, host list included.
    H122373,
    /// A firmware without `wlan/host-list`: the panel must say so, not "0".
    NoHostList,
    /// A configurable wired response with a working Wi-Fi host endpoint.
    WiredReadError(u16, &'static str),
    /// A configurable `wlan/host-list` response with the reference cable list.
    HostListReadError(u16, &'static str),
    /// A firmware that answers both quota endpoints
    /// (`monitoring/month_statistics`, `monitoring/start_date`). Otherwise the
    /// H122-373 shape.
    Quota,
    /// `dhcp/settings` answers the values a DNS test writes, so a refused POST
    /// can still be read back as applied: the exact shape of the false success.
    DnsEcho,
    /// `POST dhcp/settings` is a whole-document write: a body without the other
    /// DHCP fields is refused with 100005 and nothing changes. The DNS bug's shape.
    DhcpStrict,
    /// The same short body is answered `OK` and dropped: the write claims success
    /// and the read-back disagrees.
    DhcpIgnoresShort,
    /// Every POST is answered `OK` and nothing is ever stored.
    DhcpIgnoresAll,
    /// The H122-373 as it really is: `dhcp/feature-switch` answers
    /// `dhcpsdns_display=0`, so the DHCP document is accepted, its range and lease
    /// land, and the DNS trio is dropped on the floor. The write that cannot work.
    DhcpNoDns,
    /// A firmware that does expose the page (`dhcpsdns_display=1`): the DNS fields
    /// are stored, which is the path the refusal must not block.
    DhcpWithDns,
    /// Typed servers are stored only when `DnsStatus` is `0`. Any other value is
    /// answered `OK` and leaves the router's own address in both slots. The rule
    /// is the H122-373 web UI's (`js/dhcp.js`, read 2026-12-24); no real device
    /// was measured doing it, so the behaviour is unverified.
    DhcpDnsStatusGate,
    /// The two addresses are stored and `DnsStatus` keeps the value it had.
    DhcpKeepsDnsStatus,
    /// The document has no `DnsStatus`, and a body that carries one is refused with
    /// 100005 like any other unknown field name.
    DhcpNoDnsStatus,
    /// The H122-373 band write: `POST net/net-mode` applies the payload and then
    /// answers `<code>100006</code>`. The device did what was asked; the code is
    /// noise. A tool that trusts the code calls this a failure.
    SwitchWarns,
    /// Same code, same body, but the new mask only shows up after `LATE_MS`:
    /// the radio is mid-restart when the first read-back lands.
    SwitchWarnsLate,
    /// A POST that is answered `OK` and stored, but the new mask is published
    /// only after `LATE_MS`. The shape a real modem has: accepted, then silent
    /// for a moment while the radio restarts.
    SwitchAppliesLateOk,
    /// The code without the change: a real refusal dressed as the same warning.
    SwitchRefuses,
    /// A firmware that answers the three codes this client names, each on its own
    /// path: `monitoring/status` answers 100003, `sms/sms-count` answers 100002,
    /// and `monitoring/month_statistics` answers 100004.
    CodesRefused,
    /// The data switch is stateful: dropping the link empties the WAN address and
    /// bringing it back yields a new lease, the way a renew is supposed to end.
    RenewChanges,
    /// The same switch, but the ISP keeps the lease: the address is identical
    /// before and after, which is a result about the ISP, not a failure.
    RenewKeeps,
    /// The link never comes back: every attempt to switch it on is refused.
    RenewRefuses,
    /// The link is already down when the renew starts: switching it off first
    /// would be a no-op, so the only correct POST is the one that brings it back.
    RenewStartsDown,
    /// An inbox with three messages, a working `sms-list`, and a delete path that
    /// removes the row: the reader and the guarded delete have a router to talk to.
    Sms,
    /// The same inbox, but `sms/delete-sms` answers 100003 and nothing is removed,
    /// which is how a firmware without the endpoint behaves.
    SmsRefusesDelete,
    /// `wlan/status-switch-settings` stores the document a POST sends and serves
    /// it back: a radio write has a router that keeps what it was told.
    WifiEcho,
    /// The same document, but a POST is answered `OK` and nothing is stored: the
    /// silent revert the read-back exists to catch.
    WifiReverts,
}

/// The radio document H122-373 (WEBUI 11.0.2.21) served on 2026-12-04, both on.
const RADIOS_INNER: &str = "<radios><radio><wifienable>1</wifienable><index>0</index><ID>InternetGatewayDevice.X_Config.Wifi.Radio.1.</ID></radio><radio><wifienable>1</wifienable><index>1</index><ID>InternetGatewayDevice.X_Config.Wifi.Radio.2.</ID></radio></radios>";
const RADIOS: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?><response><radios><radio><wifienable>1</wifienable><index>0</index><ID>InternetGatewayDevice.X_Config.Wifi.Radio.1.</ID></radio><radio><wifienable>1</wifienable><index>1</index><ID>InternetGatewayDevice.X_Config.Wifi.Radio.2.</ID></radio></radios></response>";
/// The `net/net-feature-switch` document with `lock_freq_switch` 0 (see `parse_cell_lock`).
const NET_FEATURES: &str = "<response><net_premode_switch>1</net_premode_switch><lteband_switch>0</lteband_switch><select_band_switch>1</select_band_switch><lock_freq_switch>0</lock_freq_switch><antenna_select_switch>0</antenna_select_switch><reconnect_switch>1</reconnect_switch><net_mode_enable>1</net_mode_enable></response>";

/// How long `SwitchWarnsLate` takes to publish the new mask. Shorter than the
/// tool's own grace period, so a correct tool sees the change on its second read.
const LATE_MS: u64 = 600;

impl Profile {
    fn routes(self) -> Vec<(&'static str, &'static str)> {
        let mut routes = vec![
            ("/", ROOT_HTML),
            ("/api/user/state-login", STATE_LOGIN),
            ("/api/webserver/SesTokInfo", SES_TOK),
            ("/api/device/signal", SIGNAL),
            ("/api/monitoring/status", STATUS),
            ("/api/monitoring/traffic-statistics", TRAFFIC),
            ("/api/net/current-plmn", PLMN),
            ("/api/device/information", DEVICE),
            ("/api/net/net-mode", NET_MODE),
            ("/api/net/net-mode-list", NET_MODE_LIST),
            ("/api/dhcp/settings", DHCP),
            ("/api/sms/sms-count", SMS_REFUSED),
        ];
        match self {
            Profile::H122373
            | Profile::DnsEcho
            | Profile::Quota
            | Profile::WiredReadError(..)
            | Profile::HostListReadError(..) => {
                routes.push(("/api/wlan/host-list", HOST_LIST));
                routes.push(("/api/lan/HostInfo", HOST_INFO));
            }
            Profile::DhcpStrict
            | Profile::DhcpIgnoresShort
            | Profile::DhcpIgnoresAll
            | Profile::DhcpNoDns
            | Profile::DhcpWithDns
            | Profile::DhcpDnsStatusGate
            | Profile::DhcpKeepsDnsStatus
            | Profile::DhcpNoDnsStatus => {
                routes.push(("/api/wlan/host-list", HOST_LIST));
                routes.push(("/api/lan/HostInfo", HOST_INFO));
            }
            // A 404 is what a firmware that does not implement the endpoint
            // actually returns; the tool must read it as "not exposed".
            Profile::NoHostList => {}
            Profile::SwitchWarns
            | Profile::SwitchWarnsLate
            | Profile::SwitchAppliesLateOk
            | Profile::SwitchRefuses => {}
            Profile::CodesRefused
            | Profile::RenewChanges
            | Profile::RenewKeeps
            | Profile::RenewRefuses
            | Profile::RenewStartsDown
            | Profile::Sms
            | Profile::SmsRefusesDelete
            | Profile::WifiEcho
            | Profile::WifiReverts => {}
        }
        if self == Profile::H122373 {
            routes.push(("/api/wlan/status-switch-settings", RADIOS));
            routes.push(("/api/net/net-feature-switch", NET_FEATURES));
        }
        match self {
            Profile::DhcpNoDns => routes.push(("/api/dhcp/feature-switch", FEATURE_DNS_HIDDEN)),
            Profile::DhcpWithDns => routes.push(("/api/dhcp/feature-switch", FEATURE_DNS_SHOWN)),
            _ => {}
        }
        if self == Profile::Quota {
            routes.push(("/api/monitoring/month_statistics", MONTH_STATS));
            routes.push(("/api/monitoring/start_date", START_DATE));
        }
        if self == Profile::DnsEcho {
            for (path, body) in routes.iter_mut() {
                if *path == "/api/dhcp/settings" {
                    *body = DHCP_ECHO;
                }
            }
        }
        if self == Profile::CodesRefused {
            // Rewritten in place: a second entry for a path already in the list
            // loses to the first one, so the answer would never be this code.
            for (path, body) in routes.iter_mut() {
                match *path {
                    "/api/monitoring/status" => *body = NO_RIGHT_100003,
                    "/api/sms/sms-count" => *body = NOT_SUPPORT_100002,
                    _ => {}
                }
            }
            routes.push(("/api/monitoring/month_statistics", BUSY_100004));
        }
        if matches!(self, Profile::Sms | Profile::SmsRefusesDelete) {
            for (path, body) in routes.iter_mut() {
                if *path == "/api/sms/sms-count" {
                    *body = SMS_COUNT;
                }
            }
        }
        routes
    }
}

/// The counters a device with three stored messages answers.
const SMS_COUNT: &str = r#"<response>
<LocalUnread>2</LocalUnread><LocalInbox>3</LocalInbox><LocalOutbox>1</LocalOutbox>
<LocalDraft>0</LocalDraft><LocalMax>500</LocalMax><NewMsg>0</NewMsg>
</response>"#;

const ROOT_HTML: &str =
    r#"<html><head><meta name="csrf_token" content="mocktoken"></head><body>login</body></html>"#;
const STATE_LOGIN: &str = "<response><State>0</State><password_type>4</password_type></response>";
const SES_TOK: &str =
    "<response><SesInfo>SessionID=mock</SesInfo><TokInfo>mocktoken</TokInfo></response>";
const SIGNAL: &str = r#"<response>
<pci>481</pci><cell_id>0000000-000</cell_id><rsrq>-6.0dB</rsrq><rsrp>-95dBm</rsrp>
<rssi>-67dBm</rssi><sinr>3dB</sinr><mode>7</mode><ulbandwidth>20MHz</ulbandwidth>
<dlbandwidth>20MHz</dlbandwidth><earfcn>DL:100 UL:18100</earfcn><band>1</band>
<plmn>00101</plmn><transmode>TM[4]</transmode><tdd></tdd>
<nrrsrp></nrrsrp><nrsinr></nrsinr><nrdlmcs></nrdlmcs>
</response>"#;
const STATUS: &str = r#"<response>
<ConnectionStatus>901</ConnectionStatus><SignalIcon>4</SignalIcon><SignalIconNr>0</SignalIconNr>
<CurrentNetworkType>19</CurrentNetworkType><RoamingStatus>0</RoamingStatus>
<TotalWifiClients>3</TotalWifiClients><CurrentWifiUser>3</CurrentWifiUser>
<WanIPAddress>203.0.113.77</WanIPAddress><PrimaryDns>203.0.113.1</PrimaryDns>
<SecondaryDns>203.0.113.2</SecondaryDns><CurrentPlmnName>Mock Net</CurrentPlmnName>
<CurrentPlmnCode>00101</CurrentPlmnCode><SimState>1</SimState><Uptime>96600</Uptime>
</response>"#;
const TRAFFIC: &str = r#"<response>
<CurrentConnectTime>4000</CurrentConnectTime><CurrentUpload>3800000</CurrentUpload>
<CurrentDownload>29000000</CurrentDownload><TotalUpload>1690000000000</TotalUpload>
<TotalDownload>49990000000000</TotalDownload>
</response>"#;
/// The month counters, in the shape captured in `DOCK/QUOTA-SHAPE.md`. The
/// numbers are synthetic on purpose: 10 GiB down, 1 GiB up, no plan limit.
const MONTH_STATS: &str = r#"<response>
<CurrentMonthDownload>10737418240</CurrentMonthDownload>
<CurrentMonthUpload>1073741824</CurrentMonthUpload>
<MonthDuration>86400</MonthDuration>
<MonthLastClearTime>2026-11-01</MonthLastClearTime>
<CurrentDayUsed>1048576</CurrentDayUsed>
<CurrentDayDuration>3600</CurrentDayDuration>
</response>"#;
const START_DATE: &str = r#"<response><StartDay>1</StartDay><DataLimit>0GB</DataLimit></response>"#;
const PLMN: &str = "<response><State>0</State><FullName>Mock Net</FullName><Numeric>00101</Numeric><ShortName>MOCK</ShortName><Rat>7</Rat></response>";
const DEVICE: &str = r#"<response>
<DeviceName>Mock-CPE</DeviceName><DeviceType>Mock-CPE</DeviceType>
<SoftwareVersion>11.0.2.21</SoftwareVersion><HardwareVersion>WL1MOCKM</HardwareVersion>
<MacAddress1>02:00:00:00:0A:01</MacAddress1><SerialNumber>MOCKSERIAL0001</SerialNumber>
<Imei>000000000000000</Imei>
</response>"#;
const NET_MODE: &str =
    "<response><NetworkMode>19</NetworkMode><NetworkBand>3FFFFFFF</NetworkBand><LTEBand>800C5</LTEBand></response>";
const NET_MODE_LIST: &str =
    "<response><BandList><Band>1</Band><Band>3</Band><Band>5</Band></BandList></response>";
const DHCP: &str = "<response><PrimaryDns>203.0.113.1</PrimaryDns><SecondaryDns>203.0.113.2</SecondaryDns><Domains>mock.lan</Domains></response>";
/// `dhcp/feature-switch` as the live H122-373 answers it: the DNS row and its two
/// fields are hidden, which is why a DNS write there is accepted and dropped.
const FEATURE_DNS_HIDDEN: &str = "<response><setmask_display>0</setmask_display><staticarp_display>0</staticarp_display><dhcpsdns_display>0</dhcpsdns_display><dhcps_ipallconfig_display>1</dhcps_ipallconfig_display></response>";
/// The same page on a firmware that does expose it.
const FEATURE_DNS_SHOWN: &str = "<response><setmask_display>0</setmask_display><staticarp_display>0</staticarp_display><dhcpsdns_display>1</dhcpsdns_display><dhcps_ipallconfig_display>1</dhcps_ipallconfig_display></response>";
/// What a router that already carries the test's servers answers.
const DHCP_ECHO: &str = "<response><DnsStatus>0</DnsStatus><PrimaryDns>9.9.9.9</PrimaryDns><SecondaryDns>8.8.8.8</SecondaryDns></response>";
const SMS_REFUSED: &str = "<error><code>100005</code><message>No support</message></error>";
const NO_RIGHT_100003: &str = "<error><code>100003</code><message>No right</message></error>";
const NOT_SUPPORT_100002: &str = "<error><code>100002</code><message>Not support</message></error>";
const BUSY_100004: &str = "<error><code>100004</code><message>Busy</message></error>";
const HOST_LIST: &str = r#"<response><Hosts>
<Host><HostName>living-room-tv</HostName><IpAddress>192.168.8.101</IpAddress><MacAddress>02:00:00:00:00:01</MacAddress><WifiFrequency>5</WifiFrequency></Host>
<Host><HostName>phone-1</HostName><IpAddress>192.168.8.102</IpAddress><MacAddress>02:00:00:00:00:02</MacAddress><WifiFrequency>5</WifiFrequency></Host>
</Hosts></response>"#;
/// Every host the router has seen, in the shape H122-373 serves at
/// `lan/HostInfo` (measured 2026-12-06): inactive and Wi-Fi rows sit beside the
/// cable ones, so a parser that skips the `Active` or `InterfaceType` filter
/// reports more than the two wired hosts.
const HOST_INFO: &str = r#"<response><Hosts>
<Host><Active>1</Active><InterfaceType>Ethernet</InterfaceType><HostName>nas-box</HostName><ActualName>nas-box</ActualName><IpAddress>192.168.8.10</IpAddress><MacAddress>02:00:00:00:00:10</MacAddress><EthernetSpeed>1000</EthernetSpeed><AddressSource>STATIC</AddressSource></Host>
<Host><Active>1</Active><InterfaceType>Ethernet</InterfaceType><HostName>desk-pc</HostName><ActualName>desk-pc</ActualName><IpAddress>192.168.8.11</IpAddress><MacAddress>02:00:00:00:00:11</MacAddress><EthernetSpeed>1000</EthernetSpeed><AddressSource>DHCP</AddressSource></Host>
<Host><Active>0</Active><InterfaceType>Ethernet</InterfaceType><HostName>old-laptop</HostName><IpAddress>192.168.8.12</IpAddress><MacAddress>02:00:00:00:00:12</MacAddress><EthernetSpeed>0</EthernetSpeed><AddressSource>DHCP</AddressSource></Host>
<Host><Active>1</Active><InterfaceType>Wireless</InterfaceType><HostName>living-room-tv</HostName><IpAddress>192.168.8.101</IpAddress><MacAddress>02:00:00:00:00:01</MacAddress><EthernetSpeed>0</EthernetSpeed><AddressSource>DHCP</AddressSource></Host>
</Hosts></response>"#;

/// The inbox a `Profile::Sms` mock keeps between requests. The bodies are
/// synthetic on purpose: no real message text or phone number lives in this
/// repository.
#[derive(Debug, Clone)]
struct SmsState {
    rows: Vec<(String, String, String, bool)>,
}

impl Default for SmsState {
    fn default() -> Self {
        SmsState {
            rows: vec![
                (
                    "4001".into(),
                    "+0000000001".into(),
                    "2026-01-02 03:04:05".into(),
                    true,
                ),
                (
                    "4002".into(),
                    "+0000000002".into(),
                    "2026-01-02 03:05:06".into(),
                    true,
                ),
                (
                    "4003".into(),
                    "+0000000003".into(),
                    "2026-01-02 03:06:07".into(),
                    false,
                ),
            ],
        }
    }
}

impl SmsState {
    fn list(&self, page: u32) -> String {
        let per = crate::router::client::SMS_PAGE as usize;
        let start = (page.max(1) as usize - 1) * per;
        let rows: Vec<String> = self
            .rows
            .iter()
            .skip(start)
            .take(per)
            .map(|(index, phone, date, unread)| {
                format!(
                    "<Message><Smstat>{}</Smstat><Index>{index}</Index><Phone>{phone}</Phone>\
<Content>synthetic message {index}</Content><Date>{date}</Date><Sca></Sca>\
<SaveType>0</SaveType><Priority>0</Priority><SmsType>2</SmsType></Message>",
                    if *unread { 0 } else { 1 }
                )
            })
            .collect();
        format!(
            "<response><Count>{}</Count><Messages>{}</Messages></response>",
            self.rows.len(),
            rows.join("")
        )
    }
}

/// The band state a switch profile keeps between requests. The real firmware is
/// stateful in exactly this way, which is why a POST's answer and a later GET
/// can tell different stories.
#[derive(Debug, Clone)]
struct SwitchState {
    mode: String,
    band: String,
    lte: String,
    option: Option<String>,
    applied_at: Option<std::time::Instant>,
}

impl Default for SwitchState {
    fn default() -> Self {
        SwitchState {
            mode: "00".into(),
            band: "3FFFFFFF".into(),
            lte: "800C5".into(),
            option: None,
            applied_at: None,
        }
    }
}

impl SwitchState {
    fn body(&self) -> String {
        let opt = self
            .option
            .as_ref()
            .map(|o| format!("<NetworkOption>{o}</NetworkOption>"))
            .unwrap_or_default();
        format!(
            "<response><NetworkMode>{}</NetworkMode><NetworkBand>{}</NetworkBand><LTEBand>{}</LTEBand>{opt}</response>",
            self.mode, self.band, self.lte
        )
    }

    /// Read the four fields out of a real payload. Deliberately dumb string
    /// work: the point is to echo what the client sent, not to validate it.
    fn apply(&mut self, body: &str) {
        let tag = |name: &str| -> Option<String> {
            let open = format!("<{name}>");
            let close = format!("</{name}>");
            let start = body.find(&open)? + open.len();
            let end = body[start..].find(&close)? + start;
            Some(body[start..end].trim().to_string())
        };
        if let Some(m) = tag("NetworkMode") {
            self.mode = m;
        }
        if let Some(b) = tag("NetworkBand") {
            self.band = b;
        }
        if let Some(l) = tag("LTEBand") {
            self.lte = l;
        }
        self.option = tag("NetworkOption");
        self.applied_at = Some(std::time::Instant::now());
    }
}

/// The `dhcp/settings` document a DHCP profile keeps. Field names and order copy
/// what a live H122-373 answers, because the firmware validates names, not values.
#[derive(Debug, Clone)]
struct DhcpState {
    /// `None` is a firmware whose document has no such element.
    dns_status: Option<String>,
    primary: String,
    secondary: String,
    /// The lease the document carries: the one field the live firmware stores even
    /// on a firmware with no DNS row, which makes it the witness that the document
    /// was accepted while the DNS trio was dropped.
    lease: String,
}

impl Default for DhcpState {
    fn default() -> Self {
        DhcpState {
            dns_status: Some("1".into()),
            primary: "192.168.8.1".into(),
            secondary: "192.168.8.1".into(),
            lease: "86400".into(),
        }
    }
}

impl DhcpState {
    fn body(&self) -> String {
        let status = self
            .dns_status
            .as_ref()
            .map(|v| format!("<DnsStatus>{v}</DnsStatus>"))
            .unwrap_or_default();
        format!(
            "<response>{status}<DhcpStartIPAddress>192.168.8.100</DhcpStartIPAddress>\
             <DhcpIPAddress>192.168.8.1</DhcpIPAddress><accessipaddress></accessipaddress>\
             <homeurl>homerouter.cpe</homeurl><DhcpStatus>1</DhcpStatus>\
             <DhcpLanNetmask>255.255.255.0</DhcpLanNetmask><SecondaryDns>{}</SecondaryDns>\
             <PrimaryDns>{}</PrimaryDns><DhcpEndIPAddress>192.168.8.200</DhcpEndIPAddress>\
             <DhcpLeaseTime>{}</DhcpLeaseTime></response>",
            self.secondary, self.primary, self.lease
        )
    }

    /// Every field the real firmware insists on. A body missing one is not a write, and
    /// neither is one that names a `DnsStatus` this document does not have.
    fn complete(&self, body: &str) -> bool {
        let status = body.contains("<DnsStatus");
        let fields = [
            "DhcpIPAddress",
            "DhcpLanNetmask",
            "DhcpStatus",
            "DhcpStartIPAddress",
            "DhcpEndIPAddress",
            "DhcpLeaseTime",
            "PrimaryDns",
            "SecondaryDns",
        ];
        status == self.dns_status.is_some()
            && fields.iter().all(|f| body.contains(&format!("<{f}>")))
    }

    /// Store what the firmware stores. `dns` is the `dhcpsdns_display` the profile
    /// answers: with `false` the live device keeps the range and the lease and drops
    /// the DNS trio, which is exactly the silent ignore the refusal exists for.
    fn apply(&mut self, body: &str, dns: bool) {
        let tag = |name: &str| -> Option<String> {
            let open = format!("<{name}>");
            let close = format!("</{name}>");
            let start = body.find(&open)? + open.len();
            let end = body[start..].find(&close)? + start;
            Some(body[start..end].trim().to_string())
        };
        if let Some(v) = tag("DhcpLeaseTime") {
            self.lease = v;
        }
        if !dns {
            return;
        }
        if let Some(v) = tag("DnsStatus") {
            self.dns_status = Some(v);
        }
        if let Some(v) = tag("PrimaryDns") {
            self.primary = v;
        }
        if let Some(v) = tag("SecondaryDns") {
            self.secondary = v;
        }
    }
}

/// The data-connection state the renew profiles keep. The same firmware answers
/// the switch, the address and the status document from this one state, which is
/// why a renew can be exercised without a router.
#[derive(Debug, Clone)]
struct LinkState {
    up: bool,
    wan: String,
    /// Set by a POST that asks for the link to come back with a new lease.
    fresh: bool,
}

impl Default for LinkState {
    fn default() -> Self {
        LinkState {
            up: true,
            wan: "203.0.113.77".into(),
            fresh: false,
        }
    }
}

impl LinkState {
    fn status_body(&self) -> String {
        format!(
            "<response><ConnectionStatus>{}</ConnectionStatus><WanIPAddress>{}</WanIPAddress>\
             <PrimaryDns>203.0.113.1</PrimaryDns><SignalIcon>4</SignalIcon></response>",
            if self.up { 901 } else { 902 },
            if self.up { self.wan.as_str() } else { "" }
        )
    }
}

/// A running fake router. Dropping it stops the listener.
pub struct MockCpe {
    addr: String,
    stop: Arc<AtomicBool>,
    logins: Arc<AtomicUsize>,
    logouts: Arc<AtomicUsize>,
    signals: Arc<AtomicUsize>,
    dhcp_posts: Arc<AtomicUsize>,
    /// Every POST the mock saw, whatever the path. A read-only audit must leave
    /// this at zero; `dhcp_posts` counts one endpoint and cannot answer that.
    posts: Arc<AtomicUsize>,
    /// POST `dialup/mobile-dataswitch` bodies that asked for the link to go down.
    link_downs: Arc<AtomicUsize>,
    sms: Arc<Mutex<SmsState>>,
    /// POST `sms/delete-sms` plus `sms/set-read`: the only two writes this round
    /// adds, counted apart from `posts` because listing is a POST too.
    sms_writes: Arc<AtomicUsize>,
    delays: Arc<Mutex<Vec<(String, u64)>>>,
    swaps: Arc<Mutex<Vec<(String, String)>>>,
    log: Arc<Mutex<Vec<Request>>>,
    thread: Option<JoinHandle<()>>,
}

impl MockCpe {
    /// Bind an ephemeral port and answer `profile` until dropped.
    pub fn start(profile: Profile) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock cpe");
        let addr = listener.local_addr().expect("mock addr").to_string();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        let logins = Arc::new(AtomicUsize::new(0));
        let logouts = Arc::new(AtomicUsize::new(0));
        let signals = Arc::new(AtomicUsize::new(0));
        let (li, lo) = (Arc::clone(&logins), Arc::clone(&logouts));
        let sig = Arc::clone(&signals);
        let state = Arc::new(Mutex::new(SwitchState::default()));
        let st = Arc::clone(&state);
        let dhcp_posts = Arc::new(AtomicUsize::new(0));
        let dp = Arc::clone(&dhcp_posts);
        let posts = Arc::new(AtomicUsize::new(0));
        let po = Arc::clone(&posts);
        let mut ds = DhcpState::default();
        if profile == Profile::DhcpNoDnsStatus {
            ds.dns_status = None;
        }
        let dhcp = Arc::new(Mutex::new(ds));
        let dh = Arc::clone(&dhcp);
        let mut ls = LinkState::default();
        if profile == Profile::RenewStartsDown {
            ls.up = false;
        }
        let link = Arc::new(Mutex::new(ls));
        let lk = Arc::clone(&link);
        let link_downs = Arc::new(AtomicUsize::new(0));
        let ld = Arc::clone(&link_downs);
        let sms = Arc::new(Mutex::new(SmsState::default()));
        let sm = Arc::clone(&sms);
        let sms_writes = Arc::new(AtomicUsize::new(0));
        let sw = Arc::clone(&sms_writes);
        let wifi = Arc::new(Mutex::new(RADIOS_INNER.to_string()));
        let wf = Arc::clone(&wifi);
        let delays = Arc::new(Mutex::new(Vec::new()));
        let de = Arc::clone(&delays);
        let swaps = Arc::new(Mutex::new(Vec::new()));
        let sp = Arc::clone(&swaps);
        let log = Arc::new(Mutex::new(Vec::new()));
        let lg = Arc::clone(&log);
        let thread = std::thread::spawn(move || {
            for stream in listener.incoming() {
                if flag.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(stream) = stream else { continue };
                let counters = Counters {
                    logins: &li,
                    logouts: &lo,
                    signals: &sig,
                    dhcp_posts: &dp,
                    posts: &po,
                    link_downs: &ld,
                    sms_writes: &sw,
                };
                let stores = Stores {
                    state: &st,
                    dhcp: &dh,
                    link: &lk,
                    sms: &sm,
                    wifi: &wf,
                    delays: &de,
                    swaps: &sp,
                    log: &lg,
                };
                let _ = serve(stream, profile, &counters, &stores);
                if let Some(last) = lg.lock().ok().as_mut().and_then(|l| l.last_mut()) {
                    last.end.get_or_insert_with(std::time::Instant::now);
                }
            }
        });
        MockCpe {
            addr,
            stop,
            logins,
            logouts,
            signals,
            dhcp_posts,
            posts,
            link_downs,
            sms,
            sms_writes,
            delays,
            swaps,
            log,
            thread: Some(thread),
        }
    }

    /// Answer every path that starts with `prefix` `ms` milliseconds late.
    pub fn delay(&self, prefix: &str, ms: u64) {
        if let Ok(mut d) = self.delays.lock() {
            d.retain(|(p, _)| p != prefix);
            d.push((prefix.to_string(), ms));
        }
    }

    /// Answer GET `path` with `body` from now on, ahead of the profile's own
    /// document: how a test changes what the router holds between two reads.
    pub fn set_route(&self, path: &str, body: &str) {
        if let Ok(mut s) = self.swaps.lock() {
            s.retain(|(p, _)| p != path);
            s.push((path.to_string(), body.to_string()));
        }
    }

    /// The requests answered so far, in arrival order.
    pub fn requests(&self) -> Vec<Request> {
        self.log.lock().map(|l| l.clone()).unwrap_or_default()
    }

    /// `host:port`, the exact string a config's `ip` would carry.
    pub fn addr(&self) -> &str {
        &self.addr
    }

    /// Successful `POST /api/user/login` calls seen so far.
    pub fn logins(&self) -> usize {
        self.logins.load(Ordering::SeqCst)
    }

    /// `POST /api/user/logout` calls seen so far.
    pub fn logouts(&self) -> usize {
        self.logouts.load(Ordering::SeqCst)
    }

    /// `GET /api/device/signal` calls seen so far: one per poll cycle, which is
    /// how a test sees the worker's actual interval.
    pub fn signals(&self) -> usize {
        self.signals.load(Ordering::SeqCst)
    }

    /// `POST /api/dhcp/settings` calls seen so far: how a test proves nothing was sent.
    pub fn dhcp_posts(&self) -> usize {
        self.dhcp_posts.load(Ordering::SeqCst)
    }

    /// POST requests of any path seen so far.
    pub fn posts(&self) -> usize {
        self.posts.load(Ordering::SeqCst)
    }

    /// POST `sms/delete-sms` and `sms/set-read` seen so far. A reader that only
    /// opens and lists must leave this at zero.
    pub fn sms_writes(&self) -> usize {
        self.sms_writes.load(Ordering::SeqCst)
    }

    /// Rows the fake inbox holds right now: the proof a delete really removed
    /// one instead of only answering OK.
    pub fn sms_rows(&self) -> usize {
        self.sms.lock().map(|s| s.rows.len()).unwrap_or(0)
    }

    /// Which rows the fake inbox still marks unread.
    pub fn sms_unread(&self) -> Vec<bool> {
        self.sms
            .lock()
            .map(|s| s.rows.iter().map(|r| r.3).collect())
            .unwrap_or_default()
    }

    /// POST `dialup/mobile-dataswitch` bodies that switched the link off. A renew
    /// on a link that is already down must leave this at zero.
    pub fn link_downs(&self) -> usize {
        self.link_downs.load(Ordering::SeqCst)
    }
}

impl Drop for MockCpe {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // Unblock the accept loop: one more connection is cheaper than a
        // non-blocking dance, and the flag makes the loop exit after it.
        let _ = TcpStream::connect(&self.addr);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Every counter the fake router keeps. One handle keeps `serve` under
/// `clippy::too_many_arguments`, which is a hard error here.
struct Counters<'a> {
    logins: &'a AtomicUsize,
    logouts: &'a AtomicUsize,
    signals: &'a AtomicUsize,
    dhcp_posts: &'a AtomicUsize,
    posts: &'a AtomicUsize,
    link_downs: &'a AtomicUsize,
    sms_writes: &'a AtomicUsize,
}

/// The state a stateful profile keeps between requests, in one handle for the
/// same reason as `Counters`.
struct Stores<'a> {
    state: &'a Mutex<SwitchState>,
    dhcp: &'a Mutex<DhcpState>,
    link: &'a Mutex<LinkState>,
    sms: &'a Mutex<SmsState>,
    /// The inner text of `wlan/status-switch-settings` for the Wi-Fi profiles.
    wifi: &'a Mutex<String>,
    /// Path prefixes answered late, in milliseconds: how a test makes one
    /// endpoint slow without touching the others.
    delays: &'a Mutex<Vec<(String, u64)>>,
    /// GET bodies a test swapped in at run time, by exact path.
    swaps: &'a Mutex<Vec<(String, String)>>,
    /// Every request in arrival order: path, the moment it was accepted, and
    /// the moment its answer was written.
    log: &'a Mutex<Vec<Request>>,
}

/// One request the mock answered, timed on the monotonic clock.
#[derive(Debug, Clone)]
pub struct Request {
    pub path: String,
    pub start: std::time::Instant,
    pub end: Option<std::time::Instant>,
}

/// The text between `<tag>` and `</tag>` in a POST body, when it is there.
fn first_tag(body: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = body.find(&open)? + open.len();
    let end = body[start..].find(&close)? + start;
    Some(body[start..end].to_string())
}

fn serve(
    stream: TcpStream,
    profile: Profile,
    counters: &Counters,
    stores: &Stores,
) -> std::io::Result<()> {
    let Stores {
        state,
        dhcp,
        link,
        sms,
        wifi,
        delays,
        swaps,
        log,
    } = stores;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request_line = String::new();
    reader.read_line(&mut request_line)?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("/").to_string();
    if let Ok(mut l) = log.lock() {
        l.push(Request {
            path: path.clone(),
            start: std::time::Instant::now(),
            end: None,
        });
    }
    let late = delays.lock().ok().and_then(|d| {
        d.iter()
            .find(|(prefix, _)| path.starts_with(prefix.as_str()))
            .map(|(_, ms)| *ms)
    });
    if let Some(ms) = late {
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }

    if path.starts_with("/api/device/signal") {
        counters.signals.fetch_add(1, Ordering::SeqCst);
    }
    if method == "POST" {
        counters.posts.fetch_add(1, Ordering::SeqCst);
    }

    // Drain headers so the client is not left writing into a closed socket.
    let mut content_length = 0usize;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            break;
        }
        if line == "\r\n" || line == "\n" {
            break;
        }
        let lower = line.to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix("content-length:") {
            content_length = rest.trim().parse().unwrap_or(0);
        }
    }
    let mut payload = String::new();
    if content_length > 0 {
        let mut body = vec![0u8; content_length];
        reader.read_exact(&mut body)?;
        payload = String::from_utf8_lossy(&body).to_string();
    }

    // The speed test needs a peer that answers with a known number of bytes and
    // accepts an upload; without it run() has no coverage that costs no data.
    if path.starts_with("/__down") {
        let bytes: u64 = path
            .split_once("bytes=")
            .and_then(|(_, v)| v.split('&').next())
            .and_then(|v| v.parse().ok())
            .unwrap_or(1024);
        let mut out = stream.try_clone()?;
        write!(
            out,
            "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\n\
             Content-Length: {bytes}\r\nConnection: close\r\n\r\n"
        )?;
        let chunk = [0u8; 64 * 1024];
        let mut left = bytes;
        while left > 0 {
            let n = left.min(chunk.len() as u64) as usize;
            out.write_all(&chunk[..n])?;
            left -= n as u64;
        }
        return Ok(());
    }

    if path.starts_with("/__up") {
        // ureq streams a reader body chunked, so the peer reads chunk framing
        // and counts what arrived. Nothing is stored.
        let mut total: u64 = 0;
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line)? == 0 {
                break;
            }
            let size =
                u64::from_str_radix(line.trim().split(';').next().unwrap_or("0"), 16).unwrap_or(0);
            if size == 0 {
                let mut trailer = String::new();
                reader.read_line(&mut trailer)?;
                break;
            }
            total += std::io::copy(&mut (&mut reader).take(size), &mut std::io::sink())?;
            let mut crlf = String::new();
            reader.read_line(&mut crlf)?;
        }
        let mut out = stream.try_clone()?;
        write!(
            out,
            "HTTP/1.1 200 OK\r\nContent-Length: {total}\r\nConnection: close\r\n\r\n{total}"
        )?;
        return Ok(());
    }

    // The three switch profiles keep their band state across requests: the POST
    // answer and the later GET have to be able to disagree, which is the whole
    // point of the case.
    let is_switch = matches!(
        profile,
        Profile::SwitchWarns
            | Profile::SwitchWarnsLate
            | Profile::SwitchAppliesLateOk
            | Profile::SwitchRefuses
    );
    let is_dhcp = matches!(
        profile,
        Profile::DhcpStrict
            | Profile::DhcpIgnoresShort
            | Profile::DhcpIgnoresAll
            | Profile::DhcpNoDns
            | Profile::DhcpWithDns
            | Profile::DhcpDnsStatusGate
            | Profile::DhcpKeepsDnsStatus
            | Profile::DhcpNoDnsStatus
    );

    let is_sms = matches!(profile, Profile::Sms | Profile::SmsRefusesDelete);
    let is_wifi = matches!(profile, Profile::WifiEcho | Profile::WifiReverts);

    let is_renew = matches!(
        profile,
        Profile::RenewChanges
            | Profile::RenewKeeps
            | Profile::RenewRefuses
            | Profile::RenewStartsDown
    );

    let (status, body) = match (method, path.as_str()) {
        ("GET", "/api/dialup/mobile-dataswitch") if is_renew => {
            let up = link.lock().map(|l| l.up).unwrap_or(true);
            (
                200,
                format!(
                    "<response><dataswitch>{}</dataswitch></response>",
                    u8::from(up)
                ),
            )
        }
        ("POST", "/api/dialup/mobile-dataswitch") if is_renew => {
            let want_up = payload.contains("<dataswitch>1</dataswitch>");
            if want_up && profile == Profile::RenewRefuses {
                // The link does not come back: the caller has to say so out loud.
                (
                    200,
                    "<error><code>100006</code><message>busy</message></error>".to_string(),
                )
            } else if let Ok(mut l) = link.lock() {
                if !want_up {
                    l.up = false;
                    l.fresh = false;
                    counters.link_downs.fetch_add(1, Ordering::SeqCst);
                } else {
                    l.up = true;
                    l.fresh = true;
                }
                (200, "<response>OK</response>".to_string())
            } else {
                (200, "<response>OK</response>".to_string())
            }
        }
        ("GET", "/api/monitoring/status") if is_renew => {
            let body = link
                .lock()
                .map(|mut l| {
                    // A fresh lease is handed out on the first read after the
                    // switch came back, not at the POST: the address a renew
                    // reports has to come from the read, like the real one.
                    if l.fresh {
                        if profile == Profile::RenewChanges {
                            l.wan = "203.0.113.99".to_string();
                        }
                        l.fresh = false;
                    }
                    l.status_body()
                })
                .unwrap_or_default();
            (200, body)
        }
        ("GET", "/api/dhcp/settings") if is_dhcp => {
            (200, dhcp.lock().map(|d| d.body()).unwrap_or_default())
        }
        ("POST", "/api/dhcp/settings") if is_dhcp => {
            counters.dhcp_posts.fetch_add(1, Ordering::SeqCst);
            if Profile::DhcpIgnoresAll == profile {
                (200, "<response>OK</response>".to_string())
            } else if !dhcp.lock().is_ok_and(|d| d.complete(&payload)) {
                match profile {
                    // The real firmware's format error: the write did not happen.
                    Profile::DhcpStrict | Profile::DhcpNoDnsStatus => (
                        200,
                        "<error><code>100005</code><message>format error</message></error>"
                            .to_string(),
                    ),
                    _ => (200, "<response>OK</response>".to_string()),
                }
            } else {
                // DhcpNoDns is the live H122-373: the document is accepted and its
                // range and lease land, but a firmware with no DNS row stores neither
                // DnsStatus nor the two addresses.
                let store_dns = profile != Profile::DhcpNoDns;
                if let Ok(mut d) = dhcp.lock() {
                    let had = d.dns_status.clone();
                    d.apply(&payload, store_dns);
                    if profile == Profile::DhcpKeepsDnsStatus {
                        d.dns_status = had;
                    }
                    if profile == Profile::DhcpDnsStatusGate && d.dns_status.as_deref() != Some("0")
                    {
                        let own = DhcpState::default();
                        d.primary = own.primary;
                        d.secondary = own.secondary;
                    }
                }
                (200, "<response>OK</response>".to_string())
            }
        }
        ("POST", "/api/sms/sms-list") if is_sms => {
            let page = first_tag(&payload, "PageIndex")
                .and_then(|v| v.parse::<u32>().ok())
                .unwrap_or(1);
            (200, sms.lock().map(|s| s.list(page)).unwrap_or_default())
        }
        ("POST", "/api/sms/delete-sms") if is_sms => {
            counters.sms_writes.fetch_add(1, Ordering::SeqCst);
            if profile == Profile::SmsRefusesDelete {
                (200, NO_RIGHT_100003.to_string())
            } else {
                let index = first_tag(&payload, "Index").unwrap_or_default();
                if let Ok(mut s) = sms.lock() {
                    s.rows.retain(|(i, ..)| *i != index);
                }
                (200, "<response>OK</response>".to_string())
            }
        }
        ("POST", "/api/sms/set-read") if is_sms => {
            counters.sms_writes.fetch_add(1, Ordering::SeqCst);
            let index = first_tag(&payload, "Index").unwrap_or_default();
            if let Ok(mut s) = sms.lock() {
                for row in s.rows.iter_mut() {
                    if row.0 == index {
                        row.3 = false;
                    }
                }
            }
            (200, "<response>OK</response>".to_string())
        }
        ("GET", "/api/wlan/status-switch-settings") if is_wifi => {
            let inner = wifi.lock().map(|w| w.clone()).unwrap_or_default();
            (
                200,
                format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><response>{inner}</response>"),
            )
        }
        ("POST", "/api/wlan/status-switch-settings") if is_wifi => {
            if profile == Profile::WifiEcho {
                if let Ok(mut w) = wifi.lock() {
                    *w = crate::xml::inner_of_document(&payload);
                }
            }
            (200, "<response>OK</response>".to_string())
        }
        ("POST", "/api/user/login") => {
            counters.logins.fetch_add(1, Ordering::SeqCst);
            (200, "<response>OK</response>".to_string())
        }
        ("POST", "/api/user/logout") => {
            counters.logouts.fetch_add(1, Ordering::SeqCst);
            (200, "<response>OK</response>".to_string())
        }
        ("POST", "/api/net/net-mode") if is_switch => {
            // SwitchRefuses answers the same code and changes nothing.
            if profile != Profile::SwitchRefuses {
                if let Ok(mut s) = state.lock() {
                    s.apply(&payload);
                }
            }
            let body = if profile == Profile::SwitchAppliesLateOk {
                "<response>OK</response>"
            } else {
                "<error><code>100006</code><message>Unknown error</message></error>"
            };
            (200, body.to_string())
        }
        ("GET", "/api/net/net-mode") if is_switch => {
            let late_pending = matches!(
                profile,
                Profile::SwitchWarnsLate | Profile::SwitchAppliesLateOk
            ) && state
                .lock()
                .ok()
                .and_then(|s| s.applied_at)
                .is_some_and(|t| t.elapsed().as_millis() < LATE_MS as u128);
            let body = if late_pending {
                NET_MODE.to_string()
            } else {
                state
                    .lock()
                    .map(|s| s.body())
                    .unwrap_or_else(|_| NET_MODE.to_string())
            };
            (200, body)
        }
        ("GET", "/api/wlan/host-list") if matches!(profile, Profile::HostListReadError(..)) => {
            let Profile::HostListReadError(status, body) = profile else {
                unreachable!()
            };
            if status == 0 {
                return Ok(());
            }
            (status, body.to_string())
        }
        ("GET", "/api/lan/HostInfo") if matches!(profile, Profile::WiredReadError(..)) => {
            let Profile::WiredReadError(status, body) = profile else {
                unreachable!()
            };
            if status == 0 {
                return Ok(());
            }
            (status, body.to_string())
        }
        ("GET", p) if swaps.lock().is_ok_and(|s| s.iter().any(|(r, _)| r == p)) => {
            let body = swaps
                .lock()
                .ok()
                .and_then(|s| s.iter().find(|(r, _)| r == p).map(|(_, b)| b.clone()))
                .unwrap_or_default();
            (200, body)
        }
        ("GET", p) => match profile.routes().into_iter().find(|(route, _)| *route == p) {
            Some((_, body)) => (200, body.to_string()),
            None => (
                404,
                "<error><code>125002</code><message>not found</message></error>".to_string(),
            ),
        },
        _ => (
            404,
            "<error><code>125002</code><message>not found</message></error>".to_string(),
        ),
    };

    let mut stream = stream;
    let response = format!(
        "HTTP/1.1 {status} {}\r\nContent-Type: text/xml; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        if status == 200 { "OK" } else { "Not Found" },
        body.len()
    );
    stream.write_all(response.as_bytes())?;
    stream.flush()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::headless;
    use crate::router::HuaweiClient;
    use crate::write::VerifyLimits;
    use std::time::Duration;

    fn signed_in(profile: Profile) -> (MockCpe, HuaweiClient) {
        let mock = MockCpe::start(profile);
        let mut client = HuaweiClient::new(mock.addr(), 2000);
        client.login("admin", "demo").expect("mock login");
        (mock, client)
    }

    /// The tier the TUI schedules reads the cable list too, not only the
    /// one-shot collect: a field only `collect` filled would freeze in the TUI.
    #[test]
    fn the_client_tier_reads_wired_hosts() {
        let _home = crate::test_env::isolate_data_home("mock-client-tier-wired");
        let (_mock, mut client) = signed_in(Profile::H122373);
        let mut snap = crate::model::Snapshot::default();
        headless::collect_tier(
            &mut client,
            &mut snap,
            crate::worker::Tier::Clients,
            &|| 1_000,
            &mut |_, _| {},
        )
        .expect("client tier");
        let wired = snap.wired_hosts.expect("lan/HostInfo was read");
        let names: Vec<_> = wired.iter().filter_map(|w| w.name.as_deref()).collect();
        assert_eq!(names, vec!["nas-box", "desk-pc"]);
        assert!(snap.unsupported.is_empty(), "{:?}", snap.unsupported);
    }

    #[test]
    fn a_failed_cable_read_keeps_the_last_list() {
        let _home = crate::test_env::isolate_data_home("mock-wired-failure");
        let read = |client: &mut HuaweiClient, snap: &mut crate::model::Snapshot| {
            headless::collect_tier(
                client,
                snap,
                crate::worker::Tier::Clients,
                &|| 1_000,
                &mut |_, _| {},
            )
            .expect("client tier");
        };
        let (_good, mut good) = signed_in(Profile::H122373);
        let mut baseline = crate::model::Snapshot::default();
        read(&mut good, &mut baseline);
        let expected = serde_json::to_value(&baseline.wired_hosts).unwrap();
        for (status, body, kind) in [
            (200, "<error><code>125002</code></error>", "invalid"),
            (200, BUSY_100004, "busy"),
            (500, "<response/>", "http"),
            (200, "<response><broken></response>", "parse"),
            (0, "", "network"),
        ] {
            let (_mock, mut client) = signed_in(Profile::WiredReadError(status, body));
            let error = client.get("lan/HostInfo").expect_err(kind);
            assert!(
                match kind {
                    "invalid" => matches!(error, crate::error::ApiError::Invalid(125002)),
                    "busy" => matches!(error, crate::error::ApiError::Busy(100004)),
                    "http" => matches!(error, crate::error::ApiError::Http(500)),
                    "parse" => matches!(error, crate::error::ApiError::Parse(_)),
                    "network" => matches!(error, crate::error::ApiError::Network(_)),
                    _ => false,
                },
                "{kind}: {error:?}"
            );
            let mut snap = baseline.clone();
            read(&mut client, &mut snap);
            assert_eq!(
                serde_json::to_value(&snap.wired_hosts).unwrap(),
                expected,
                "{kind}"
            );
            assert_eq!(snap.clients.len(), 2);
            assert!(!snap.unsupported.iter().any(|id| id == "wired"), "{kind}");
            let mut unread = crate::model::Snapshot::default();
            read(&mut client, &mut unread);
            assert!(unread.wired_hosts.is_none());
            assert!(!unread.unsupported.iter().any(|id| id == "wired"));
        }
    }

    #[test]
    fn wired_refusal_and_recovery() {
        let _home = crate::test_env::isolate_data_home("mock-wired-recovery");
        let read = |client: &mut HuaweiClient, snap: &mut crate::model::Snapshot| {
            headless::collect_tier(
                client,
                snap,
                crate::worker::Tier::Clients,
                &|| 1_000,
                &mut |_, _| {},
            )
            .expect("client tier");
        };
        let (_good, mut good) = signed_in(Profile::H122373);
        let mut baseline = crate::model::Snapshot::default();
        read(&mut good, &mut baseline);
        for (status, body) in [(200, NOT_SUPPORT_100002), (200, NO_RIGHT_100003), (404, "")] {
            let (_mock, mut client) = signed_in(Profile::WiredReadError(status, body));
            let mut snap = baseline.clone();
            for _ in 0..2 {
                read(&mut client, &mut snap);
                assert!(snap.wired_hosts.is_none());
                assert_eq!(
                    snap.unsupported.iter().filter(|id| *id == "wired").count(),
                    1
                );
                assert_eq!(snap.clients.len(), 2);
            }
            read(&mut good, &mut snap);
            assert_eq!(
                serde_json::to_value(&snap.wired_hosts).unwrap(),
                serde_json::to_value(&baseline.wired_hosts).unwrap()
            );
            assert!(!snap.unsupported.iter().any(|id| id == "wired"));
        }
        let (_empty, mut empty) = signed_in(Profile::WiredReadError(
            200,
            "<response><Hosts/></response>",
        ));
        read(&mut empty, &mut baseline);
        assert!(baseline.wired_hosts.is_some_and(|hosts| hosts.is_empty()));
    }

    /// A busy, failed or dropped `wlan/host-list` read says nothing about who is
    /// connected, so the measured Wi-Fi list survives it; only a refusal empties
    /// it, and that refusal is recorded. The known-host rows come from the cable
    /// document and follow its own rule.
    #[test]
    fn a_busy_host_list_keeps_the_last_clients() {
        let _home = crate::test_env::isolate_data_home("mock-host-list-busy");
        let read = |client: &mut HuaweiClient, snap: &mut crate::model::Snapshot| {
            headless::collect_tier(
                client,
                snap,
                crate::worker::Tier::Clients,
                &|| 1_000,
                &mut |_, _| {},
            )
            .expect("client tier");
        };
        let (_good, mut good) = signed_in(Profile::H122373);
        let mut baseline = crate::model::Snapshot::default();
        read(&mut good, &mut baseline);
        assert_eq!(baseline.clients.len(), 2);
        let known = baseline.known_hosts.clone().expect("lan/HostInfo was read");
        assert_eq!(known.len(), 1, "{known:?}");
        assert_eq!(known[0].name.as_deref(), Some("old-laptop"));
        for (status, body) in [(200, BUSY_100004), (500, "<response/>"), (0, "")] {
            let (_mock, mut client) = signed_in(Profile::HostListReadError(status, body));
            let mut snap = baseline.clone();
            read(&mut client, &mut snap);
            assert_eq!(snap.clients.len(), 2, "{status}");
            assert!(!snap.unsupported.iter().any(|id| id == "clients"));
        }
        let (_refused, mut refused) = signed_in(Profile::HostListReadError(404, ""));
        let mut snap = baseline.clone();
        read(&mut refused, &mut snap);
        assert!(snap.clients.is_empty());
        assert!(snap.unsupported.iter().any(|id| id == "clients"));
        // A busy cable read keeps the known rows beside the wired ones.
        let (_busy, mut busy) = signed_in(Profile::WiredReadError(200, BUSY_100004));
        let mut snap = baseline.clone();
        read(&mut busy, &mut snap);
        assert_eq!(snap.known_hosts.as_deref(), Some(known.as_slice()));
    }

    /// The quota profile answers both month endpoints: the snapshot carries the
    /// router's own counters, not a guess.
    #[test]
    fn collect_reads_the_month_counters() {
        let _home = crate::test_env::isolate_data_home("mock-quota");
        let (mock, mut client) = signed_in(Profile::Quota);
        let snap = headless::collect(&mut client, mock.addr()).expect("collect");
        let q = snap.quota.expect("the mock answers month_statistics");
        assert_eq!(q.month_dl_bytes, 10_737_418_240);
        assert_eq!(q.month_ul_bytes, 1_073_741_824);
        assert_eq!(q.start_day, 1);
    }

    /// And the reference profile keeps refusing them: no quota, no zero drawn
    /// as a real counter.
    #[test]
    fn the_default_profile_reports_no_quota() {
        let _home = crate::test_env::isolate_data_home("mock-no-quota");
        let (mock, mut client) = signed_in(Profile::H122373);
        let snap = headless::collect(&mut client, mock.addr()).expect("collect");
        assert!(snap.quota.is_none());
        assert!(
            snap.unsupported.iter().any(|s| s.contains("quota")),
            "the refusal must be recorded, got {:?}",
            snap.unsupported
        );
    }

    /// A transient failure of the month read is not news about the firmware:
    /// emptying `quota` makes the budget ledger believe the counter vanished
    /// and rebase its baseline, so the measured counter has to survive it.
    #[test]
    fn a_busy_month_read_keeps_the_last_quota() {
        let _home = crate::test_env::isolate_data_home("mock-quota-busy");
        let read = |client: &mut HuaweiClient, snap: &mut crate::model::Snapshot, at: u64| {
            headless::collect_tier(
                client,
                snap,
                crate::worker::Tier::Static,
                &|| at,
                &mut |_, _| {},
            )
            .expect("static tier");
        };
        let (_good, mut good) = signed_in(Profile::Quota);
        let mut snap = crate::model::Snapshot::default();
        read(&mut good, &mut snap, 1_000);
        let measured = serde_json::to_value(&snap.quota).expect("quota json");
        assert_eq!(
            snap.quota.as_ref().map(|q| q.month_dl_bytes),
            Some(10_737_418_240)
        );

        let (_busy, mut busy) = signed_in(Profile::CodesRefused);
        assert!(matches!(
            busy.get("monitoring/month_statistics").expect_err("busy"),
            crate::error::ApiError::Busy(100004)
        ));
        read(&mut busy, &mut snap, 2_000);
        // The held counter keeps the time it was read: the ledger must not
        // date it as a reading of the second tick.
        assert_eq!(snap.quota.as_ref().map(|q| q.read_at), Some(1_000));
        assert_eq!(
            serde_json::to_value(&snap.quota).expect("quota json"),
            measured,
            "a busy month read must not erase the measured counter"
        );
        assert!(
            !snap.unsupported.iter().any(|id| id == "quota"),
            "busy is not a refusal: {:?}",
            snap.unsupported
        );

        // The counter comes back unchanged on the next good read, newly dated.
        read(&mut good, &mut snap, 3_000);
        assert_eq!(snap.quota.as_ref().map(|q| q.read_at), Some(3_000));
        assert_eq!(
            serde_json::to_value(&snap.quota).expect("quota json"),
            measured
        );

        // Nothing is invented: a run that never saw the counter still has none,
        // and a firmware that refuses the endpoint is still recorded.
        let mut unread = crate::model::Snapshot::default();
        read(&mut busy, &mut unread, 4_000);
        assert!(unread.quota.is_none());
        let (_absent, mut absent) = signed_in(Profile::H122373);
        let mut refused = crate::model::Snapshot::default();
        read(&mut absent, &mut refused, 4_000);
        assert!(refused.quota.is_none());
        assert_eq!(
            refused
                .unsupported
                .iter()
                .filter(|id| *id == "quota")
                .count(),
            1
        );
    }

    /// A model that answers every section: the whole snapshot fills. The one
    /// recorded gap is the month counter, which this firmware does not have.
    #[test]
    fn a_full_profile_produces_a_complete_snapshot() {
        let _home = crate::test_env::isolate_data_home("mock-full");
        let (mock, mut client) = signed_in(Profile::H122373);
        let snap = headless::collect(&mut client, mock.addr()).expect("collect");

        assert_eq!(snap.signal.rsrp_dbm, Some(-95.0));
        assert_eq!(snap.connection.net_type, "LTE");
        assert_eq!(snap.clients.len(), 2, "host list was not parsed");
        let wired = snap.wired_hosts.as_ref().expect("lan/HostInfo was read");
        assert_eq!(wired.len(), 2, "only the active cable rows count");
        assert_eq!(snap.device.software.as_deref(), Some("11.0.2.21"));
        assert_eq!(snap.unsupported, vec!["quota".to_string()]);
    }

    /// A firmware without `wlan/host-list` must record the gap: `clients: []`
    /// with no explanation is drawn as "0 clients".
    #[test]
    fn a_hidden_client_list_is_recorded_not_zeroed() {
        let _home = crate::test_env::isolate_data_home("mock-no-host-list");
        let (mock, mut client) = signed_in(Profile::NoHostList);
        let snap = headless::collect(&mut client, mock.addr()).expect("collect");

        assert!(snap.clients.is_empty());
        assert!(snap.wired_hosts.is_none());
        // Read order: the month counter, then the Wi-Fi list, then the cable list.
        assert_eq!(
            snap.unsupported,
            vec![
                "quota".to_string(),
                "clients".to_string(),
                "wired".to_string()
            ]
        );
        // Every other read still worked: one gap is not a broken scan.
        assert_eq!(snap.signal.rsrp_dbm, Some(-95.0));
    }

    /// The other bug: reachability asked `GET /api//`, which a strict server
    /// answers 404, and `doctor` then stopped before probing anything.
    #[test]
    fn doctor_reaches_the_mock_and_keeps_probing() {
        let mock = MockCpe::start(Profile::NoHostList);
        let mut cfg = crate::config::Config::default();
        cfg.router.ip = mock.addr().to_string();

        let report = headless::doctor(&cfg, "/tmp/mock/config.toml", true, Some("demo"));

        let reach = report
            .capabilities
            .iter()
            .find(|c| c.id == "reachability")
            .expect("reachability capability");
        assert_eq!(reach.state, "ready", "{:?}", reach.detail);
        assert_eq!(reach.reason, "http_answered");

        // Probe results exist only after auth succeeded, so their presence is
        // proof that the doubled slash no longer stops the walk.
        assert!(
            report.capabilities.len() > 10,
            "doctor stopped early: {} capabilities",
            report.capabilities.len()
        );
        assert!(
            report
                .capabilities
                .iter()
                .any(|c| c.id == "auth" && c.state == "ready"),
            "auth never ran"
        );
    }

    /// The live H122-373 drop, reproduced: the document is accepted, the lease is
    /// stored, and the three DNS fields are thrown away. Without this the refusal
    /// test would be measuring a fiction.
    #[test]
    fn a_dhcp_no_dns_profile_keeps_the_lease_and_drops_the_dns() {
        let mock = MockCpe::start(Profile::DhcpNoDns);
        let mut c = HuaweiClient::new(mock.addr(), 2000);
        c.login("admin", "demo").expect("mock login");
        let doc = "<request><DnsStatus>1</DnsStatus><DhcpStartIPAddress>192.168.8.100</DhcpStartIPAddress>\
                   <DhcpIPAddress>192.168.8.1</DhcpIPAddress><accessipaddress></accessipaddress>\
                   <homeurl>homerouter.cpe</homeurl><DhcpStatus>1</DhcpStatus>\
                   <DhcpLanNetmask>255.255.255.0</DhcpLanNetmask><SecondaryDns>1.0.0.1</SecondaryDns>\
                   <PrimaryDns>1.1.1.1</PrimaryDns><DhcpEndIPAddress>192.168.8.200</DhcpEndIPAddress>\
                   <DhcpLeaseTime>86401</DhcpLeaseTime></request>";
        c.post("dhcp/settings", doc)
            .expect("the document must be accepted");
        let after = c.get("dhcp/settings").expect("read back");
        assert_eq!(
            after.value("DhcpLeaseTime"),
            Some("86401"),
            "the lease is stored, which is the proof the POST was accepted"
        );
        let dns = crate::router::parse::parse_dns(&after);
        assert_eq!(
            dns.primary.as_deref(),
            Some("192.168.8.1"),
            "a firmware with no DNS row drops the address it was sent"
        );
        assert_eq!(dns.secondary.as_deref(), Some("192.168.8.1"));
    }

    /// The fake firmware has to be as strict as the real one, or the DNS tests
    /// below prove nothing: a three-field body is a format error, not a write.
    #[test]
    fn a_strict_dhcp_profile_refuses_a_three_field_document() {
        let mock = MockCpe::start(Profile::DhcpStrict);
        let mut c = HuaweiClient::new(mock.addr(), 2000);
        c.login("admin", "demo").expect("mock login");
        let short = "<?xml version=\"1.0\" encoding=\"UTF-8\"?><request><DnsStatus>1</DnsStatus><PrimaryDns>1.1.1.1</PrimaryDns><SecondaryDns>1.0.0.1</SecondaryDns></request>";
        let err = c.post("dhcp/settings", short).expect_err("must refuse");
        assert_eq!(err, crate::error::ApiError::Invalid(100005));
        assert_eq!(mock.dhcp_posts(), 1);
        let doc = c.get("dhcp/settings").expect("read back");
        assert_eq!(
            doc.value("PrimaryDns"),
            Some("192.168.8.1"),
            "nothing may change"
        );
    }

    /// The three codes the firmware actually uses to say no, each on its own path,
    /// so the wording of every refusal can be checked without a router.
    #[test]
    fn a_profile_that_answers_the_real_refusal_codes() {
        let (mock, mut c) = signed_in(Profile::CodesRefused);
        let status = c.raw("monitoring/status").expect("raw read");
        assert!(
            status.contains("<code>100003</code>"),
            "the status body must carry the refusal, got {status}"
        );
        let count = c.raw("sms/sms-count").expect("raw read");
        assert!(
            count.contains("<code>100002</code>"),
            "the sms count must carry NOT_SUPPORT, got {count}"
        );
        let month = c.raw("monitoring/month_statistics").expect("raw read");
        assert!(
            month.contains("<code>100004</code>"),
            "the month read must carry BUSY, got {month}"
        );
        drop(mock);
    }

    /// And the probe reads those codes as the states the report promises: a
    /// missing path is unsupported, a busy one is a failed call.
    #[test]
    fn the_probe_names_each_refusal() {
        let (mock, mut c) = signed_in(Profile::CodesRefused);
        let caps = crate::router::endpoints::probe_all(&mut c);
        let cap = |path: &str| {
            caps.iter()
                .find(|r| r.path == path)
                .unwrap_or_else(|| panic!("{path} was not probed"))
                .cap
                .clone()
        };

        let status = cap("monitoring/status");
        assert_eq!(status.state(), "unsupported");
        assert_eq!(status.reason(), "firmware_error_100003");
        assert_eq!(
            status.detail().as_deref(),
            Some("the firmware refused this request (100003 ERROR_NO_RIGHT)")
        );

        let sms = cap("sms/sms-count");
        assert_eq!(sms.state(), "unsupported");
        assert_eq!(sms.reason(), "firmware_error_100002");
        assert_eq!(
            sms.detail().as_deref(),
            Some("the firmware does not serve this request (100002 ERROR_NOT_SUPPORT)")
        );

        let month = cap("monitoring/month_statistics");
        assert_eq!(month.state(), "failed");
        assert_eq!(
            month.detail().as_deref(),
            Some("router busy (100004 ERROR_BUSY)")
        );
        drop(mock);
    }

    /// The report itself, not only the probe: doctor must publish the same two
    /// states and the same wording.
    #[test]
    fn doctor_publishes_the_refusals_with_their_codes() {
        let mock = MockCpe::start(Profile::CodesRefused);
        let mut cfg = crate::config::Config::default();
        cfg.router.ip = mock.addr().to_string();

        let report = headless::doctor(&cfg, "/tmp/mock/config.toml", true, Some("demo"));
        let cap = |id: &str| {
            report
                .capabilities
                .iter()
                .find(|c| c.id == id)
                .unwrap_or_else(|| panic!("{id} missing from the report"))
        };

        let status = cap("monitoring/status");
        assert_eq!(status.state, "unsupported");
        assert_eq!(status.reason, "firmware_error_100003");
        assert!(
            status.detail.contains("100003 ERROR_NO_RIGHT"),
            "{status:?}"
        );

        let sms = cap("sms/sms-count");
        assert_eq!(sms.state, "unsupported");
        assert_eq!(sms.reason, "firmware_error_100002");
        assert!(sms.detail.contains("100002 ERROR_NOT_SUPPORT"), "{sms:?}");

        let month = cap("monitoring/month_statistics");
        assert_eq!(month.state, "failed");
        assert!(month.detail.contains("100004 ERROR_BUSY"), "{month:?}");
    }

    /// Raw HTTP against the two speed-test routes: the byte count is the
    /// contract, so a partial body fails here rather than in a rate assertion.
    #[test]
    fn the_mock_serves_a_sized_download_and_counts_a_chunked_upload() {
        use std::io::{Read as _, Write as _};

        let mock = MockCpe::start(Profile::H122373);

        let mut down = TcpStream::connect(mock.addr()).expect("connect");
        write!(
            down,
            "GET /__down?bytes=4096 HTTP/1.1\r\nHost: mock\r\nConnection: close\r\n\r\n"
        )
        .expect("request");
        let mut raw = Vec::new();
        down.read_to_end(&mut raw).expect("read");
        let text = String::from_utf8_lossy(&raw).to_string();
        let (head, body) = text.split_once("\r\n\r\n").expect("a response head");
        assert!(head.contains("Content-Length: 4096"), "{head}");
        assert_eq!(body.len(), 4096, "the body is the size the URL asked for");

        let mut up = TcpStream::connect(mock.addr()).expect("connect");
        write!(
            up,
            "POST /__up HTTP/1.1\r\nHost: mock\r\nTransfer-Encoding: chunked\r\n\
             Connection: close\r\n\r\n400\r\n"
        )
        .expect("head");
        up.write_all(&[0u8; 1024]).expect("body");
        up.write_all(b"\r\n0\r\n\r\n").expect("last chunk");
        let mut raw = Vec::new();
        up.read_to_end(&mut raw).expect("read");
        let text = String::from_utf8_lossy(&raw).to_string();
        let (head, body) = text.split_once("\r\n\r\n").expect("a response head");
        assert!(head.contains("200 OK"), "{head}");
        assert_eq!(body, "1024", "the peer reports exactly what it consumed");
    }

    #[test]
    fn a_late_but_successful_write_is_seen_by_the_poll() {
        use crate::write::{apply_bands_with, VerifyLimits, WriteIntent, WriteState};
        use std::time::Duration;

        let mock = MockCpe::start(Profile::SwitchAppliesLateOk);
        let mut c = crate::router::client::HuaweiClient::new(mock.addr(), 2000);
        c.login("admin", "demo").expect("mock login");
        // A mask the mock does not carry, so the write is real and not a no-op.
        let payload =
            crate::router::bands::resolve("08", &[1, 28], None, Some("80000005"), Some("0"));
        let limits = VerifyLimits {
            reread: Duration::from_millis(700),
            window: Duration::from_secs(3),
        };
        let intent = WriteIntent::ApplyBands {
            mode: payload.network_mode.clone(),
            bands: vec![1, 28],
            mask: payload.lte_band.clone(),
            option: payload.network_option.clone(),
        };
        let settled = apply_bands_with(&mut c, &payload, intent, false, &mut |_| {}, limits);
        assert!(matches!(settled, WriteState::Success { .. }), "{settled:?}");
    }

    #[test]
    fn a_forced_write_goes_out_even_when_the_mask_already_matches() {
        use crate::write::{
            apply_bands_with, read_mode, same_band_target, VerifyLimits, WriteIntent, WriteState,
        };
        use std::time::Duration;

        let mock = MockCpe::start(Profile::SwitchWarns);
        let mut c = crate::router::client::HuaweiClient::new(mock.addr(), 2000);
        c.login("admin", "demo").expect("mock login");
        let before = read_mode(&mut c).expect("read");
        let mask = before.lte_band.clone().expect("the mock reports a mask");
        let payload = crate::router::bands::BandPayload {
            network_mode: before.network_mode.clone().unwrap_or_else(|| "00".into()),
            network_band: mask.clone(),
            lte_band: mask.clone(),
            network_option: before.network_option.clone(),
        };
        assert!(
            same_band_target(&before, &payload),
            "the payload must already be the device's target, or this test proves nothing"
        );
        let limits = VerifyLimits {
            reread: Duration::from_millis(50),
            window: Duration::from_secs(2),
        };
        let intent = WriteIntent::ApplyBands {
            mode: payload.network_mode.clone(),
            bands: vec![],
            mask: payload.lte_band.clone(),
            option: payload.network_option.clone(),
        };
        let after_login = mock.posts();
        let settled = apply_bands_with(&mut c, &payload, intent, true, &mut |_| {}, limits);
        match &settled {
            WriteState::Success { note, .. } => {
                assert!(
                    !note.contains("nothing sent"),
                    "a forced write is a write: {note}"
                )
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(
            mock.posts() - after_login,
            1,
            "exactly one POST even though the device already matched"
        );
    }

    /// The reader's whole point: opening and listing cost reads, never a write.
    #[test]
    fn reading_the_inbox_posts_nothing() {
        let mock = MockCpe::start(Profile::Sms);
        let mut c = HuaweiClient::new(mock.addr(), 2000);
        c.login("admin", "demo").expect("mock login");
        let after_login = mock.posts();

        let extras = headless::fetch_extras(&mut c);
        assert_eq!(extras.sms_inbox.len(), 3, "{:?}", extras.sms_error);
        // This firmware takes the list as a POST (the heart of the old bug), so
        // `posts` must grow by exactly that one request and no write may run.
        assert_eq!(
            mock.posts() - after_login,
            1,
            "listing costs one POST on this firmware and nothing else"
        );
        assert_eq!(
            mock.sms_writes(),
            0,
            "opening and listing must never delete or mark read"
        );

        assert_eq!(mock.sms_rows(), 3);
        assert_eq!(mock.sms_unread(), vec![true, true, false]);
    }

    /// A delete is only a delete after the read-back says the row is gone.
    #[test]
    fn a_delete_is_removed_and_a_reread_confirms_it() {
        let mock = MockCpe::start(Profile::Sms);
        let mut c = HuaweiClient::new(mock.addr(), 2000);
        c.login("admin", "demo").expect("mock login");

        let cell = std::cell::RefCell::new(&mut c);
        let limits = VerifyLimits {
            reread: Duration::from_millis(10),
            window: Duration::from_millis(400),
        };
        let reread = || -> Result<Vec<String>, crate::error::ApiError> {
            let node = std::cell::RefCell::borrow_mut(&cell).sms_list(1)?;
            Ok(crate::router::parse::parse_sms_list(&node)
                .into_iter()
                .filter_map(|m| m.index)
                .collect())
        };
        let report = crate::write::run_delete(
            &["4002".to_string()],
            |i| {
                std::cell::RefCell::borrow_mut(&cell)
                    .sms_delete(i)
                    .map(|_| ())
            },
            reread,
            limits,
            std::thread::sleep,
        );
        assert_eq!(report.deleted, 1, "{:?}", report.failed);
        assert_eq!(mock.sms_rows(), 2, "the row must be gone from the device");
    }

    /// A firmware that refuses the path is reported as unsupported with its code,
    /// and nothing is removed: a refusal is not a quiet success.
    #[test]
    fn a_firmware_without_the_delete_path_reports_100003() {
        let mock = MockCpe::start(Profile::SmsRefusesDelete);
        let mut c = HuaweiClient::new(mock.addr(), 2000);
        c.login("admin", "demo").expect("mock login");

        let cell = std::cell::RefCell::new(&mut c);
        let limits = VerifyLimits {
            reread: Duration::from_millis(10),
            window: Duration::from_millis(200),
        };
        let reread = || -> Result<Vec<String>, crate::error::ApiError> {
            let node = std::cell::RefCell::borrow_mut(&cell).sms_list(1)?;
            Ok(crate::router::parse::parse_sms_list(&node)
                .into_iter()
                .filter_map(|m| m.index)
                .collect())
        };
        let report = crate::write::run_delete(
            &["4001".to_string()],
            |i| {
                std::cell::RefCell::borrow_mut(&cell)
                    .sms_delete(i)
                    .map(|_| ())
            },
            reread,
            limits,
            std::thread::sleep,
        );
        assert_eq!(report.deleted, 0);
        let (index, why) = report.unsupported.clone().expect("the code must be named");
        assert_eq!(index, "4001");
        assert!(why.contains("100003"), "{why}");
        assert_eq!(mock.sms_rows(), 3, "nothing may be removed");
    }

    /// Marking read is its own write, and the read-back is what proves it.
    #[test]
    fn mark_read_clears_the_flag_after_a_reread() {
        let mock = MockCpe::start(Profile::Sms);
        let mut c = HuaweiClient::new(mock.addr(), 2000);
        c.login("admin", "demo").expect("mock login");

        let cell = std::cell::RefCell::new(&mut c);
        let limits = VerifyLimits {
            reread: Duration::from_millis(10),
            window: Duration::from_millis(400),
        };
        let reread = || -> Result<bool, crate::error::ApiError> {
            let node = std::cell::RefCell::borrow_mut(&cell).sms_list(1)?;
            Ok(crate::router::parse::parse_sms_list(&node)
                .iter()
                .find(|m| m.index.as_deref() == Some("4001"))
                .is_some_and(|m| m.unread))
        };
        let report = crate::write::run_mark_read(
            "4001",
            |i| {
                std::cell::RefCell::borrow_mut(&cell)
                    .sms_set_read(i)
                    .map(|_| ())
            },
            reread,
            limits,
            std::thread::sleep,
        );
        assert_eq!(report.deleted, 1, "{:?}", report.failed);
        assert_eq!(mock.sms_unread(), vec![false, true, false]);
    }
}
