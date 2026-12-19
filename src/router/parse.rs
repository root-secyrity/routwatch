//! XML -> typed structs. Two kinds of field live here. A value the firmware may
//! simply not report (signal, status, identity, the WAN address) is Option, so a
//! missing field stays absent and never reads as 0. A display-only counter
//! (session bytes, month counters) reads 0 when it is absent. The traffic rates
//! and lifetime totals keep 0 in their field and carry a missing flag beside
//! it, because the rate history and the usage ledger must not count an
//! unanswered field as a measured zero.

use crate::error::ApiError;
use crate::model::*;
use crate::router::HuaweiClient;
use crate::xml::Node;

fn f32_of(n: &Node, key: &str) -> Option<f32> {
    let v = n.value(key)?;
    let cleaned: String = v
        .trim_start_matches(">=")
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '-' || *c == '.')
        .collect();
    // A run of digits too long for an f32 parses to infinity, and infinity is
    // not a reading: it would poison every average after it.
    cleaned.parse().ok().filter(|v: &f32| v.is_finite())
}

fn u32_of(n: &Node, key: &str) -> Option<u32> {
    n.value(key)?.trim().parse().ok()
}

fn u64_of(n: &Node, key: &str) -> Option<u64> {
    n.value(key)?.trim().parse().ok()
}

fn s_of(n: &Node, key: &str) -> Option<String> {
    n.value(key).map(|v| v.trim().to_string())
}

/// "1812500kHz" -> 1812500 ; a value without the kHz unit is no kHz reading.
fn freq_khz(n: &Node, key: &str) -> Option<u32> {
    let raw = n.value(key)?;
    if !raw.to_ascii_lowercase().contains("khz") {
        return None;
    }
    let digits: String = raw.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

/// "2120000kHz" -> 2120 ; "19300" -> 19300 (as-is when no unit)
fn freq_mhz(n: &Node, key: &str) -> Option<u32> {
    let raw = n.value(key)?;
    let digits: String = raw.chars().take_while(|c| c.is_ascii_digit()).collect();
    let v: u32 = digits.parse().ok()?;
    if raw.to_ascii_lowercase().contains("khz") {
        Some(v / 1000)
    } else {
        Some(v)
    }
}

/// MCS values arrive packed, one number per carrier:
/// "mcsDownCarrier1Code0:15 mcsDownCarrier1Code1:0" -> \[15, 0\]
/// "mcsUpCarrier1:17"                             -> \[17\]
/// Values are kept in carrier order: index 0 is the primary carrier, which is
/// what the router's own page shows as "DL MCS".
fn mcs_values(n: &Node, keys: &[&str]) -> Vec<u8> {
    for key in keys {
        let Some(raw) = n.value(key) else { continue };
        let mut out = Vec::new();
        let bytes = raw.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i].is_ascii_digit() {
                let start = i;
                while i < bytes.len() && bytes[i].is_ascii_digit() {
                    i += 1;
                }
                // A number right after ':' or '=' is a code value; keep the rest
                // of "Carrier1Code1" digits out by requiring the prefix.
                let prev = raw[..start].chars().last();
                if matches!(prev, Some(':') | Some('=')) {
                    if let Ok(v) = raw[start..i].parse::<u8>() {
                        out.push(v);
                    }
                }
            } else {
                i += 1;
            }
        }
        if !out.is_empty() {
            return out;
        }
    }
    Vec::new()
}

fn mcs_primary(values: &[u8]) -> Option<u8> {
    values.first().copied()
}

fn mcs_secondary(values: &[u8]) -> Option<u8> {
    values.get(1).copied()
}

/// One part of `<txpower>`, which the H122-373 on 11.0.2.21 sends as
/// `PPusch:2dBm PPucch:2dBm PSrs:0dBm PPrach:1dBm` (captures of 2026-10-21 and
/// 2026-11-22). `key` carries its colon; the signed integer after it is the dBm.
fn tx_part(text: &str, key: &str) -> Option<f32> {
    let idx = text.find(key)? + key.len();
    let digits: String = text[idx..]
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '-')
        .collect();
    digits.parse::<f32>().ok()
}

fn nr_value(n: &Node, keys: &[&str]) -> Option<f32> {
    for k in keys {
        if let Some(v) = f32_of(n, k) {
            return Some(v);
        }
    }
    None
}

pub fn parse_signal(n: &Node) -> Signal {
    let band = n.value("band").map(|b| {
        if b.starts_with('B') {
            b.to_string()
        } else {
            format!("B{b}")
        }
    });

    let pusch = n.value("txpower").and_then(|t| tx_part(t, "PPusch:"));
    let pucch = n.value("txpower").and_then(|t| tx_part(t, "PPucch:"));

    let nr_rsrp = nr_value(n, &["nrrsrp", "NRRSRP", "nr_rsrp"]);
    let nr_rsrq = nr_value(n, &["nrrsrq", "NRRSRQ", "nr_rsrq"]);
    let nr_sinr = nr_value(n, &["nrsinr", "NRSINR", "nr_sinr"]);
    let nr_dl = freq_mhz(n, "nrdlfreq").or_else(|| freq_mhz(n, "NRDLFREQ"));
    let nr_ul = freq_mhz(n, "nrulfreq").or_else(|| freq_mhz(n, "NRULFREQ"));
    let nr_dl_khz = freq_khz(n, "nrdlfreq").or_else(|| freq_khz(n, "NRDLFREQ"));
    let nr_ul_khz = freq_khz(n, "nrulfreq").or_else(|| freq_khz(n, "NRULFREQ"));
    let nr_dl_mcs = mcs_primary(&mcs_values(n, &["nrdlmcs", "NR_DL_MCS", "nr_dl_mcs"]));
    let nr_ul_mcs = mcs_primary(&mcs_values(n, &["nrulmcs", "NR_UL_MCS", "nr_ul_mcs"]));
    let nr_earfcn = s_of(n, "nrearfcn").filter(|v| !v.is_empty());
    let nr_dl_bw = s_of(n, "nrdlbandwidth").filter(|v| !v.is_empty());
    let nr_ul_bw = s_of(n, "nrulbandwidth").filter(|v| !v.is_empty());
    // Rank is the number of MIMO layers: 1..=8 or nothing.
    let nr_rank = u32_of(n, "nrrank")
        .filter(|v| (1..=8).contains(v))
        .map(|v| v as u8);
    // BLER arrives as a percentage; 0 is a real reading, so keep it.
    let nr_bler =
        nr_value(n, &["nrbler", "NRBLER", "nr_bler"]).filter(|v| (0.0..=100.0).contains(v));
    // CQI is 0..=15 for NR too; 127 is the padding of an unused carrier.
    let nr_cqi = ["nrcqi0", "nrcqi1"]
        .iter()
        .filter_map(|k| u32_of(n, k))
        .find(|v| *v <= 15)
        .map(|v| v as u8);
    // nrtxpower is a bare dBm number on the firmwares seen so far; the
    // "PPusch:" form belongs to the LTE tag and is not parsed here.
    let nr_txpower = nr_value(n, &["nrtxpower", "NRTXPOWER", "nr_txpower"]);
    let nr_band = nr_dl.map(|mhz| match mhz {
        2496..=2690 => "N41".to_string(),
        3300..=3800 => "N78/N77".to_string(),
        3801..=4200 => "N77".to_string(),
        other => format!("n?({other}MHz)"),
    });

    // Any one NR field is a partial NR reading worth keeping. Empty tags are no
    // reading: the H122-373 capture in `matches_reference_parser_on_real_capture`
    // sends them all empty and still gets None.
    let nr = if nr_rsrp.is_some()
        || nr_rsrq.is_some()
        || nr_sinr.is_some()
        || nr_dl.is_some()
        || nr_ul.is_some()
        || nr_band.is_some()
        || nr_earfcn.is_some()
        || nr_dl_bw.is_some()
        || nr_ul_bw.is_some()
        || nr_rank.is_some()
        || nr_dl_mcs.is_some()
        || nr_ul_mcs.is_some()
        || nr_bler.is_some()
        || nr_cqi.is_some()
        || nr_txpower.is_some()
    {
        Some(Nr {
            rsrp_dbm: nr_rsrp,
            rsrq_db: nr_rsrq,
            sinr_db: nr_sinr,
            band: nr_band,
            dl_mhz: nr_dl,
            ul_mhz: nr_ul,
            dl_khz: nr_dl_khz,
            ul_khz: nr_ul_khz,
            dl_mcs: nr_dl_mcs,
            ul_mcs: nr_ul_mcs,
            earfcn: nr_earfcn,
            dl_bw: nr_dl_bw,
            ul_bw: nr_ul_bw,
            rank: nr_rank,
            bler_pct: nr_bler,
            cqi: nr_cqi,
            txpower_dbm: nr_txpower,
        })
    } else {
        None
    };

    let dl_codes = mcs_values(n, &["dl_mcs", "DLMCS", "dlmcs", "nr_dl_mcs"]);
    let ul_codes = mcs_values(n, &["ul_mcs", "ULMCS", "ulmcs", "nr_ul_mcs"]);
    // CQI is 0..=15; the firmware pads the unused carrier with 127, which is not a
    // reading and must not be shown.
    let cqi = ["cqi0", "cqi1"]
        .iter()
        .filter_map(|k| u32_of(n, k))
        .find(|v| *v <= 15)
        .map(|v| v as u8);

    Signal {
        rsrp_dbm: f32_of(n, "rsrp"),
        rsrq_db: f32_of(n, "rsrq"),
        sinr_db: f32_of(n, "sinr"),
        rssi_dbm: f32_of(n, "rssi"),
        band,
        dl_mhz: freq_mhz(n, "dlfrequency"),
        ul_mhz: freq_mhz(n, "ulfrequency"),
        dl_khz: freq_khz(n, "dlfrequency"),
        ul_khz: freq_khz(n, "ulfrequency"),
        dl_bw: s_of(n, "dlbandwidth"),
        ul_bw: s_of(n, "ulbandwidth"),
        earfcn: s_of(n, "earfcn"),
        pci: u32_of(n, "pci"),
        cell_id: s_of(n, "cell_id"),
        enodeb: s_of(n, "enodeb_id"),
        tac: u32_of(n, "tac"),
        tm: s_of(n, "transmode"),
        dl_mcs: mcs_primary(&dl_codes),
        dl_mcs_secondary: mcs_secondary(&dl_codes),
        ul_mcs: mcs_primary(&ul_codes),
        cqi,
        pusch_dbm: pusch,
        pucch_dbm: pucch,
        nr,
    }
}

/// A rate or a lifetime total that is absent, empty, negative, malformed or
/// beyond u64 is flagged missing rather than read as zero: a zero here is a
/// measurement (an idle link), a missing value is none. The session counters
/// follow the same rule under `Traffic::session_missing`.
pub fn parse_traffic(n: &Node) -> Traffic {
    let dl_rate = u64_of(n, "CurrentDownloadRate");
    let ul_rate = u64_of(n, "CurrentUploadRate");
    let total_dl = u64_of(n, "TotalDownload");
    let total_ul = u64_of(n, "TotalUpload");
    let session_dl = u64_of(n, "CurrentDownload");
    let session_ul = u64_of(n, "CurrentUpload");
    Traffic {
        dl_rate_bytes: dl_rate.unwrap_or(0),
        ul_rate_bytes: ul_rate.unwrap_or(0),
        session_dl_bytes: session_dl.unwrap_or(0),
        session_ul_bytes: session_ul.unwrap_or(0),
        total_dl_bytes: total_dl.unwrap_or(0),
        total_ul_bytes: total_ul.unwrap_or(0),
        session_secs: u64_of(n, "CurrentConnectTime").unwrap_or(0),
        total_secs: u64_of(n, "TotalConnectTime").unwrap_or(0),
        dl_rate_missing: dl_rate.is_none(),
        ul_rate_missing: ul_rate.is_none(),
        totals_missing: total_dl.is_none() || total_ul.is_none(),
        session_missing: session_dl.is_none() || session_ul.is_none(),
    }
}

/// `monitoring/month_statistics` plus `monitoring/start_date`.
///
/// Both endpoints as captured in `DOCK/QUOTA-SHAPE.md`. No aliases: nothing
/// else has been observed on a device, and a guessed spelling only buys a wrong
/// number in the UI.
pub fn parse_quota(month: &Node, start: Option<&Node>) -> Quota {
    let dl = u64_of(month, "CurrentMonthDownload");
    let ul = u64_of(month, "CurrentMonthUpload");
    let start_day = start
        .and_then(|n| u32_of(n, "StartDay"))
        // The ledger clamps a cycle day to 1..=28, so the parser clamps the same
        // way: a StartDay of 31 must read as the last valid day, not as day 1,
        // or the panel and the ledger name two cycles three weeks apart.
        .map(|d| d.clamp(1, 28) as u8)
        .unwrap_or(1);
    // The device puts the unit inside the value: `<DataLimit>0GB</DataLimit>`.
    // Zero means "no limit set", which is not the same as a limit of zero.
    let data_limit = start
        .and_then(|n| s_of(n, "DataLimit"))
        .and_then(|raw| limit_bytes(&raw))
        .filter(|b| *b > 0);
    Quota {
        month_dl_bytes: dl.unwrap_or(0),
        month_ul_bytes: ul.unwrap_or(0),
        month_missing: dl.is_none() || ul.is_none(),
        start_day,
        data_limit_bytes: data_limit,
        last_clear: month.value("MonthLastClearTime").map(str::to_string),
        read_at: 0,
    }
}

/// `"100GB"` -> `Some(107374182400)`. A bare number is bytes; an unknown
/// suffix, an empty string or an overflow returns `None`.
fn limit_bytes(raw: &str) -> Option<u64> {
    let raw = raw.trim();
    let split = raw.find(|c: char| !c.is_ascii_digit()).unwrap_or(raw.len());
    let (digits, suffix) = raw.split_at(split);
    if digits.is_empty() {
        return None;
    }
    let value: u64 = digits.parse().ok()?;
    let scale = match suffix.trim().to_ascii_uppercase().as_str() {
        "" | "B" => 1,
        "KB" => 1024,
        "MB" => 1024 * 1024,
        "GB" => 1024 * 1024 * 1024,
        "TB" => 1024 * 1024 * 1024 * 1024,
        _ => return None,
    };
    value.checked_mul(scale)
}

pub fn parse_connection(n: &Node) -> Connection {
    // The firmware sends a small code. It is range-checked before it is
    // narrowed into the struct, so a code that does not fit lands on the unknown
    // word instead of wrapping into a code that does.
    let raw = u32_of(n, "ConnectionStatus").unwrap_or(0);
    let status_code = u16::try_from(raw).unwrap_or(0);
    let status = match raw {
        // 900 is connected and 901 is connected with the WAN up, the same rule
        // the status doc below states and the event feed counts as up.
        900 | 901 => "connected",
        902 => "disconnected",
        905 => "no_connection",
        906 => "error",
        _ => "unknown",
    };
    let net_type = match n.value("CurrentNetworkType").unwrap_or("") {
        "19" | "101" => "LTE",
        "20" => "LTE_NR",
        "1011" => "LTE_CA",
        "111" => "NR",
        "0" | "" => "none",
        _ => "other",
    };
    Connection {
        status_code,
        status: status.to_string(),
        net_type: net_type.to_string(),
        net_type_ex: s_of(n, "CurrentNetworkTypeEx").unwrap_or_default(),
        endc: n.value("EndcStatus") == Some("1"),
        endc_restricted: n.value("endcRestrictedStatus") == Some("1"),
        signal_bars: u32_of(n, "SignalIcon").unwrap_or(0) as u8,
        nr_bars: u32_of(n, "SignalIconNr").unwrap_or(0) as u8,
        roaming: n.value("RoamingStatus") == Some("1"),
    }
}

pub fn parse_plmn(n: &Node) -> Plmn {
    Plmn {
        name: s_of(n, "FullName").unwrap_or_default(),
        short: s_of(n, "ShortName").unwrap_or_default(),
        numeric: s_of(n, "Numeric").unwrap_or_default(),
    }
}

pub fn parse_device(n: &Node) -> Device {
    Device {
        name: s_of(n, "DeviceName"),
        serial: s_of(n, "SerialNumber"),
        imei: s_of(n, "Imei"),
        hardware: s_of(n, "HardwareVersion"),
        software: s_of(n, "SoftwareVersion"),
        webui: s_of(n, "WebUIVersion"),
        wan_ip: s_of(n, "WanIPAddress"),
        wan_ipv6: s_of(n, "WanIPv6Address"),
        mac: s_of(n, "MacAddress1"),
        uptime_secs: u64_of(n, "uptime"),
        workmode: s_of(n, "workmode"),
    }
}

/// `device/temperature` answers `<temperature>41</temperature>` on firmwares that
/// have the sensor; a missing or absurd value is `None`, never zero.
pub fn parse_temperature(n: &Node) -> Option<f32> {
    f32_of(n, "temperature").filter(|t| *t > -40.0 && *t < 120.0)
}

pub fn parse_net_mode(n: &Node) -> NetMode {
    NetMode {
        network_mode: s_of(n, "NetworkMode"),
        network_band: s_of(n, "NetworkBand"),
        lte_band: s_of(n, "LTEBand"),
        network_option: s_of(n, "networkOption").or_else(|| s_of(n, "NetworkOption")),
    }
}

pub fn parse_clients(n: &Node) -> Vec<Client> {
    let Some(hosts) = n.find("Hosts") else {
        return Vec::new();
    };
    hosts
        .children_named("Host")
        .map(|h| Client {
            name: s_of(h, "HostName")
                .filter(|s| !s.is_empty())
                .or_else(|| s_of(h, "ActualName").filter(|s| !s.is_empty())),
            ip: s_of(h, "IpAddress")
                .map(|v| v.split(';').next().unwrap_or("").to_string())
                .filter(|s| !s.is_empty()),
            mac: s_of(h, "MacAddress"),
            freq: s_of(h, "Frequency"),
            ssid: s_of(h, "AssociatedSsid"),
            associated_secs: u64_of(h, "AssociatedTime").unwrap_or(0),
        })
        .collect()
}

/// The active cable hosts of `lan/HostInfo`. The document lists every host
/// the CPE ever leased (65 rows, 7 active on H122-373, 2026-12-06), so a row
/// counts only when `Active` is 1 and `InterfaceType` is `Ethernet`; the
/// active Wi-Fi rows are the ones `wlan/host-list` already carries.
pub fn parse_wired_hosts(n: &Node) -> Vec<WiredHost> {
    let Some(hosts) = n.find("Hosts") else {
        return Vec::new();
    };
    hosts
        .children_named("Host")
        .filter(|h| s_of(h, "Active").as_deref() == Some("1"))
        .filter(|h| s_of(h, "InterfaceType").as_deref() == Some("Ethernet"))
        .map(|h| WiredHost {
            name: s_of(h, "HostName")
                .filter(|s| !s.is_empty())
                .or_else(|| s_of(h, "ActualName").filter(|s| !s.is_empty())),
            ip: s_of(h, "IpAddress")
                .map(|v| v.split(';').next().unwrap_or("").to_string())
                .filter(|s| !s.is_empty()),
            mac: s_of(h, "MacAddress").filter(|s| !s.is_empty()),
            speed_mbps: u32_of(h, "EthernetSpeed").filter(|v| *v > 0),
            address_source: s_of(h, "AddressSource").filter(|s| !s.is_empty()),
        })
        .collect()
}

/// The rows of `lan/HostInfo` whose `Active` is not 1, on every interface:
/// devices the router knows and that are not connected now.
pub fn inactive_hosts(n: &Node) -> Vec<KnownHost> {
    let Some(hosts) = n.find("Hosts") else {
        return Vec::new();
    };
    hosts
        .children_named("Host")
        .filter(|h| s_of(h, "Active").as_deref() != Some("1"))
        .map(|h| KnownHost {
            name: s_of(h, "HostName")
                .filter(|s| !s.is_empty())
                .or_else(|| s_of(h, "ActualName").filter(|s| !s.is_empty())),
            ip: s_of(h, "IpAddress")
                .map(|v| v.split(';').next().unwrap_or("").to_string())
                .filter(|s| !s.is_empty()),
            mac: s_of(h, "MacAddress").filter(|s| !s.is_empty()),
        })
        .collect()
}

pub fn parse_sms_list(n: &Node) -> Vec<SmsMessage> {
    match n.find("Messages") {
        Some(container) => container
            .children_named("Message")
            .map(parse_message)
            .collect(),
        // some firmwares put Message directly under <response>
        None => n.children_named("Message").map(parse_message).collect(),
    }
}

fn parse_message(m: &Node) -> SmsMessage {
    SmsMessage {
        index: s_of(m, "Index"),
        phone: s_of(m, "Phone"),
        content: s_of(m, "Content"),
        date: s_of(m, "Date"),
        // Smstat 0 = unread, 1 = read
        unread: m.value("Smstat") == Some("0"),
    }
}

pub fn parse_pin(n: &Node) -> PinStatus {
    PinStatus {
        sim_state: s_of(n, "SimState"),
        pin_state: s_of(n, "PinOptState"),
        pin_retries: s_of(n, "SimPinTimes"),
        puk_retries: s_of(n, "SimPukTimes"),
    }
}

pub fn parse_mobile_data(n: &Node) -> bool {
    n.value("dataswitch") == Some("1")
}

/// The radios of `wlan/status-switch-settings`, in the order the firmware lists
/// them. A radio without an `index` cannot be addressed by a write, so it is left
/// out rather than given one.
pub fn parse_wifi_switch(n: &Node) -> Vec<WifiSwitch> {
    let Some(radios) = n.find("radios") else {
        return Vec::new();
    };
    radios
        .children_named("radio")
        .filter_map(|r| {
            let index = r.value("index")?.to_string();
            Some(WifiSwitch {
                index,
                id: r.value("ID").unwrap_or_default().to_string(),
                enabled: match r.value("wifienable") {
                    Some("1") => Some(true),
                    Some("0") => Some(false),
                    _ => None,
                },
            })
        })
        .collect()
}

/// `lock_freq_switch` from `net/net-feature-switch`: the flag the web UI reads
/// before it offers a cell or frequency lock. H122-373 (WEBUI 11.0.2.21,
/// 2026-12-04) reports `0`. Unverified: that it refuses every lock path with
/// 100003 has no test.
pub fn parse_cell_lock(n: &Node) -> Option<bool> {
    match n.value("lock_freq_switch") {
        Some("1") => Some(true),
        Some("0") => Some(false),
        _ => None,
    }
}

pub fn parse_dns(n: &Node) -> DnsInfo {
    DnsInfo {
        status: s_of(n, "DnsStatus"),
        primary: s_of(n, "PrimaryDns"),
        secondary: s_of(n, "SecondaryDns"),
        lan_ip: s_of(n, "DhcpIPAddress"),
        editable: None,
    }
}

pub fn parse_dhcp(n: &Node) -> DhcpSettings {
    DhcpSettings {
        dhcp_ip: s_of(n, "DhcpIPAddress"),
        netmask: s_of(n, "DhcpLanNetmask"),
        dhcp_status: s_of(n, "DhcpStatus"),
        start_ip: s_of(n, "DhcpStartIPAddress"),
        end_ip: s_of(n, "DhcpEndIPAddress"),
        lease_time: s_of(n, "DhcpLeaseTime"),
        dns_status: s_of(n, "DnsStatus"),
        primary: s_of(n, "PrimaryDns"),
        secondary: s_of(n, "SecondaryDns"),
        homeurl: s_of(n, "homeurl"),
        access_ip: s_of(n, "accessipaddress"),
        raw_inner: String::new(),
    }
}

pub fn parse_sms_count(n: &Node) -> SmsCount {
    SmsCount {
        unread: u32_of(n, "LocalUnread").unwrap_or(0),
        inbox: u32_of(n, "LocalInbox").unwrap_or(0),
        outbox: u32_of(n, "LocalOutbox").unwrap_or(0),
        draft: u32_of(n, "LocalDraft").unwrap_or(0),
        max: u32_of(n, "LocalMax").unwrap_or(0),
    }
}

/// The WAN address the link carries right now, `None` when it has none yet.
/// `WanIPAddress` is not in one fixed document: measured on the lab CPE it sits
/// in `monitoring/status`, and `parse_device` reads the same tag from
/// `device/information`. Both are asked, the first non-empty answer wins, so
/// neither firmware is a special case.
/// The connect state the firmware reports: 900 is connected, 901 is connected
/// and the WAN is up. Any other number is a state the caller must not read as up.
pub fn connection_status(n: &Node) -> Option<u32> {
    n.value("ConnectionStatus")
        .and_then(|v| v.trim().parse().ok())
}

pub fn wan_addr(client: &mut HuaweiClient) -> Result<Option<String>, ApiError> {
    let mut last: Option<ApiError> = None;
    for path in ["monitoring/status", "device/information"] {
        match client.get(path) {
            Ok(doc) => {
                if let Some(v) = doc.value("WanIPAddress").filter(|v| !v.trim().is_empty()) {
                    return Ok(Some(v.to_string()));
                }
            }
            Err(e) => last = Some(e),
        }
    }
    match last {
        // The router answered with an error or without the tag: there is no
        // address to report yet, which is what the wait is waiting for.
        Some(ApiError::Unsupported(_) | ApiError::Http(_) | ApiError::Parse(_)) | None => Ok(None),
        // Anything else (network, auth) says the read itself failed. That is not
        // "no address yet" and must not turn into `Settle::NoService`.
        Some(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xml::parse;

    /// A month or session counter the firmware left out is flagged, not
    /// read as 0; a counter that says 0 is a measurement.
    #[test]
    fn a_missing_month_or_session_counter_is_flagged() {
        let month = parse("<response><CurrentMonthDownload>0</CurrentMonthDownload><CurrentMonthUpload>0</CurrentMonthUpload></response>").unwrap();
        assert!(!parse_quota(&month, None).month_missing, "a measured zero");
        let month =
            parse("<response><CurrentMonthUpload>7</CurrentMonthUpload></response>").unwrap();
        let q = parse_quota(&month, None);
        assert!(q.month_missing);
        assert_eq!(q.month_dl_bytes, 0, "placeholder only");
        let tr = parse("<response><CurrentDownload>5</CurrentDownload><TotalDownload>1</TotalDownload><TotalUpload>1</TotalUpload></response>").unwrap();
        assert!(parse_traffic(&tr).session_missing);
        let tr = parse("<response><CurrentDownload>0</CurrentDownload><CurrentUpload>0</CurrentUpload></response>").unwrap();
        assert!(!parse_traffic(&tr).session_missing);
    }

    /// The radio document of `mock_cpe::RADIOS`, with the second radio off.
    const RADIOS_XML: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?><response><radios><radio><wifienable>1</wifienable><index>0</index><ID>InternetGatewayDevice.X_Config.Wifi.Radio.1.</ID></radio><radio><wifienable>0</wifienable><index>1</index><ID>InternetGatewayDevice.X_Config.Wifi.Radio.2.</ID></radio></radios></response>";

    /// A signal figure is a finite measurement. A digit run too long for an
    /// f32 parses to infinity, and a spelled-out `nan` or `inf` is not a
    /// figure at all: none may reach the rings. A lower bound such as `>=30dB`
    /// is still a reading and keeps its value. Range checks on finite values
    /// are a separate rule and are not made here.
    #[test]
    fn a_signal_figure_no_radio_reports_is_not_a_reading() {
        let huge = "9".repeat(60);
        let negative = format!("-{huge}");
        for bad in [huge.as_str(), negative.as_str(), "nan", "inf", "-inf"] {
            let n = parse(&format!("<response><sinr>{bad}</sinr></response>")).expect("xml");
            assert_eq!(parse_signal(&n).sinr_db, None, "sinr {bad}");
            let n = parse(&format!("<response><rsrp>{bad}</rsrp></response>")).expect("xml");
            assert_eq!(parse_signal(&n).rsrp_dbm, None, "rsrp {bad}");
        }
        let floor = parse("<response><sinr>&gt;=30dB</sinr></response>").expect("xml");
        assert_eq!(
            parse_signal(&floor).sinr_db,
            Some(30.0),
            "a lower bound is a reading"
        );
        let real =
            parse("<response><sinr>-10dB</sinr><rsrp>-95dBm</rsrp></response>").expect("xml");
        let sig = parse_signal(&real);
        assert_eq!(sig.sinr_db, Some(-10.0));
        assert_eq!(sig.rsrp_dbm, Some(-95.0));
    }

    #[test]
    fn parse_wifi_switch_reads_both_radios() {
        let radios = parse_wifi_switch(&parse(RADIOS_XML).expect("xml"));
        assert_eq!(radios.len(), 2);
        assert_eq!(radios[0].index, "0");
        assert_eq!(radios[0].enabled, Some(true));
        assert_eq!(radios[1].index, "1");
        assert_eq!(radios[1].enabled, Some(false));
        assert!(radios[1].id.ends_with("Radio.2."));
    }

    #[test]
    fn parse_wifi_switch_on_an_empty_document_is_empty() {
        assert!(parse_wifi_switch(&parse("<response></response>").expect("xml")).is_empty());
        let no_index = parse(
            "<response><radios><radio><wifienable>1</wifienable></radio></radios></response>",
        )
        .expect("xml");
        assert!(
            parse_wifi_switch(&no_index).is_empty(),
            "no index, no radio"
        );
    }

    #[test]
    fn parse_cell_lock_reads_the_flag() {
        let off =
            parse("<response><lock_freq_switch>0</lock_freq_switch></response>").expect("xml");
        assert_eq!(parse_cell_lock(&off), Some(false));
        let on = parse("<response><lock_freq_switch>1</lock_freq_switch></response>").expect("xml");
        assert_eq!(parse_cell_lock(&on), Some(true));
    }

    #[test]
    fn parse_cell_lock_absent_is_none() {
        let absent =
            parse("<response><select_band_switch>1</select_band_switch></response>").expect("xml");
        assert_eq!(parse_cell_lock(&absent), None);
    }

    #[test]
    fn a_temperature_outside_the_sane_range_is_not_trusted() {
        let ok = parse("<response><temperature>41</temperature></response>").expect("xml");
        assert_eq!(parse_temperature(&ok), Some(41.0));

        let bogus = parse("<response><temperature>999</temperature></response>").expect("xml");
        assert_eq!(parse_temperature(&bogus), None);

        let absent = parse("<response></response>").expect("xml");
        assert_eq!(parse_temperature(&absent), None);
    }

    /// Scrubbed capture: identifiers replaced, inline so no private data ships.
    const SIGNAL_XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<response>
<pci>481</pci>
<sc></sc>
<cell_id>0000000-000</cell_id>
<rsrq>-6.0dB</rsrq>
<rsrp>-95dBm</rsrp>
<rssi>-67dBm</rssi>
<sinr>3dB</sinr>
<rscp></rscp>
<ecio></ecio>
<mode>7</mode>
<ulbandwidth>20MHz</ulbandwidth>
<dlbandwidth>20MHz</dlbandwidth>
<txpower>PPusch:2dBm PPucch:2dBm PSrs:0dBm PPrach:1dBm</txpower>
<tdd></tdd>
<ul_mcs>mcsUpCarrier1:17</ul_mcs>
<dl_mcs>mcsDownCarrier1Code0:15 mcsDownCarrier1Code1:21</dl_mcs>
<earfcn>DL:100 UL:18100</earfcn>
<rrc_status>1</rrc_status>
<rac></rac>
<lac></lac>
<tac>516</tac>
<band>1</band>
<nei_cellid>No1:480No2:482No3:481No4:481</nei_cellid>
<plmn>00101</plmn>
<ims>0</ims>
<wdlfreq></wdlfreq>
<lteulfreq>19300</lteulfreq>
<ltedlfreq>21200</ltedlfreq>
<transmode>TM[4]</transmode>
<enodeb_id>0000000</enodeb_id>
<cqi0>11</cqi0>
<cqi1>127</cqi1>
<ulfrequency>1930000kHz</ulfrequency>
<dlfrequency>2120000kHz</dlfrequency>
<nrulbandwidth></nrulbandwidth>
<nrdlbandwidth></nrdlbandwidth>
<nrulmcs></nrulmcs>
<nrdlmcs></nrdlmcs>
<nrtxpower></nrtxpower>
<nrearfcn></nrearfcn>
<nrulfreq></nrulfreq>
<nrdlfreq></nrdlfreq>
<nrsinr></nrsinr>
<nrrsrp></nrrsrp>
<nrrsrq></nrrsrq>
<nrbler></nrbler>
<nrrank></nrrank>
<nrcqi0></nrcqi0>
<nrcqi1></nrcqi1>
<scc_pci></scc_pci>
<arfcn></arfcn>
<bsic></bsic>
<rxlev></rxlev>
</response>"#;
    /// Scrubbed capture: identifiers replaced, inline so no private data ships.
    const HOSTS_XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?><response><Hosts><Host><AssociatedTime>388587</AssociatedTime><HostName>living-room-tv</HostName><AssociatedSsid>TestNet</AssociatedSsid><ID>InternetGatewayDevice.LANDevice.1.Hosts.Host.6.</ID><Frequency>5GHz</Frequency><ActualName>living-room-tv</ActualName><MacAddress>02:00:00:00:00:01</MacAddress><IpAddress>192.168.8.101;fe80::1</IpAddress></Host><Host><AssociatedTime>0</AssociatedTime><HostName>phone-1</HostName><AssociatedSsid>TestNet</AssociatedSsid><ID>InternetGatewayDevice.LANDevice.1.Hosts.Host.30.</ID><Frequency>5GHz</Frequency><ActualName>phone-1</ActualName><MacAddress>02:00:00:00:00:02</MacAddress><IpAddress>192.168.8.102;fe80::2</IpAddress></Host><Host><AssociatedTime>41972</AssociatedTime><HostName></HostName><AssociatedSsid>TestNet</AssociatedSsid><ID>InternetGatewayDevice.LANDevice.1.Hosts.Host.47.</ID><Frequency>2.4GHz</Frequency><ActualName></ActualName><MacAddress>02:00:00:00:00:03</MacAddress><IpAddress>192.168.8.103;fe80::3</IpAddress></Host></Hosts></response>"#;
    /// Scrubbed capture: identifiers replaced, inline so no private data ships.
    const TRAFFIC_XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<response>
<CurrentConnectTime>165315</CurrentConnectTime>
<CurrentUpload>7140630901</CurrentUpload>
<CurrentDownload>105453440768</CurrentDownload>
<CurrentDownloadRate>2525182</CurrentDownloadRate>
<CurrentUploadRate>20672</CurrentUploadRate>
<TotalUpload>1861346477605</TotalUpload>
<TotalDownload>55019061003290</TotalDownload>
<TotalConnectTime>87575369</TotalConnectTime>
<showtraffic>1</showtraffic>
</response>"#;

    fn doc() -> Node {
        parse(
            "<response>\
             <pci>481</pci><cell_id>0000000-000</cell_id><rsrq>-5.0dB</rsrq>\
             <rsrp>-96dBm</rsrp><rssi>>=-51dBm</rssi><sinr>3dB</sinr>\
             <mode>7</mode><ulbandwidth>20MHz</ulbandwidth><dlbandwidth>20MHz</dlbandwidth>\
             <txpower>PPusch:2dBm PPucch:1dBm</txpower>\
             <ul_mcs>mcsUpCarrier1:25</ul_mcs>\
             <dl_mcs>mcsDownCarrier1Code0:15 mcsDownCarrier1Code1:0</dl_mcs>\
             <earfcn>DL:100 UL:18100</earfcn><tac>516</tac><band>1</band>\
             <transmode>TM[4]</transmode><enodeb_id>0000000</enodeb_id>\
             <cqi0>11</cqi0><cqi1>127</cqi1>\
             <ulfrequency>1930000kHz</ulfrequency><dlfrequency>2120000kHz</dlfrequency>\
             <nrrsrp></nrrsrp><nrsinr> </nrsinr>\
             </response>",
        )
        .unwrap()
    }

    /// Parity lock: tests/fixtures/signal_h122.xml is a real capture from the
    /// H122-373, and the expected values below were produced by the ORIGINAL
    /// Electron app's parser on that same file (independent implementation).
    /// If this test fails, routwatch disagrees with the reference client.
    #[test]
    fn matches_reference_parser_on_real_capture() {
        let n = parse(SIGNAL_XML).unwrap();
        let s = parse_signal(&n);
        assert_eq!(s.rsrp_dbm, Some(-95.0));
        assert_eq!(s.rsrq_db, Some(-6.0));
        assert_eq!(s.sinr_db, Some(3.0));
        assert_eq!(s.rssi_dbm, Some(-67.0));
        assert_eq!(s.band.as_deref(), Some("B1"));
        assert_eq!(s.dl_mhz, Some(2120));
        assert_eq!(s.ul_mhz, Some(1930));
        assert_eq!(s.pci, Some(481));
        assert_eq!(s.tac, Some(516));
        assert_eq!(s.earfcn.as_deref(), Some("DL:100 UL:18100"));
        assert_eq!(s.dl_mcs, Some(15));
        assert_eq!(s.ul_mcs, Some(17));
        assert_eq!(s.cqi, Some(11));
        assert_eq!(s.tm.as_deref(), Some("TM[4]"));
        assert_eq!(s.cell_id.as_deref(), Some("0000000-000"));
        assert_eq!(s.enodeb.as_deref(), Some("0000000"));
        assert_eq!(s.dl_bw.as_deref(), Some("20MHz"));
        assert_eq!(s.ul_bw.as_deref(), Some("20MHz"));
        assert!(s.nr.is_none(), "this firmware exposes no NR fields");
    }

    /// Real NR strings captured on 2026-10-21 with ENDC active (mode=auto).
    /// This is why the gauges panel can show 5G when the link is genuinely 5G.
    #[test]
    fn parses_real_nr_fields() {
        let doc = parse(
            "<response><band>1</band><nrsinr>4dB</nrsinr><nrrsrp>-115dBm</nrrsrp><nrrsrq>-12.0dB</nrrsrq>\
             <nrdlmcs>NRmcsDownCarrier1Code0:28 NRmcsDownCarrier1Code1:0</nrdlmcs>\
             <nrulmcs>NRmcsUpCarrier1:12</nrulmcs><nrearfcn>DL:528980 UL:528980</nrearfcn>\
             <nrdlfreq>2644900kHz</nrdlfreq><nrulfreq>2644900kHz</nrulfreq>\
             <nrdlbandwidth>90MHz</nrdlbandwidth></response>",
        )
        .unwrap();
        let s = parse_signal(&doc);
        let nr = s.nr.expect("NR block must be present");
        assert_eq!(nr.rsrp_dbm, Some(-115.0));
        assert_eq!(nr.rsrq_db, Some(-12.0));
        assert_eq!(nr.sinr_db, Some(4.0));
        assert_eq!(nr.dl_mhz, Some(2644));
        assert_eq!(nr.ul_mhz, Some(2644));
        assert_eq!(
            nr.band.as_deref(),
            Some("N41"),
            "2644 MHz lands in band n41"
        );
        assert_eq!(nr.dl_mcs, Some(28), "Code0 is the primary NR carrier");
        assert_eq!(nr.ul_mcs, Some(12));
        assert_eq!(nr.earfcn.as_deref(), Some("DL:528980 UL:528980"));
        assert_eq!(nr.dl_bw.as_deref(), Some("90MHz"));
        assert_eq!(nr.ul_bw, None, "capture carries no nrulbandwidth");
        assert_eq!(nr.rank, None);
    }

    /// A firmware can fill only the secondary NR fields: no RSRP, but a real
    /// ARFCN and bandwidth. Those must survive, and they are what promotes the
    /// signal block from "no NR" to "NR present".
    #[test]
    fn parses_nr_secondary_fields_alone() {
        let doc = parse(
            "<response><nrearfcn>DL:528980 UL:528980</nrearfcn>\
             <nrdlbandwidth>100MHz</nrdlbandwidth><nrulbandwidth>20MHz</nrulbandwidth>\
             <nrrank>4</nrrank><nrbler>0</nrbler><nrcqi0>127</nrcqi0>\
             <nrcqi1>9</nrcqi1><nrtxpower>-25</nrtxpower></response>",
        )
        .unwrap();
        let s = parse_signal(&doc);
        let nr =
            s.nr.expect("secondary NR fields alone must create the block");
        assert_eq!(nr.rsrp_dbm, None);
        assert_eq!(nr.earfcn.as_deref(), Some("DL:528980 UL:528980"));
        assert_eq!(nr.dl_bw.as_deref(), Some("100MHz"));
        assert_eq!(nr.ul_bw.as_deref(), Some("20MHz"));
        assert_eq!(nr.rank, Some(4));
        assert_eq!(nr.bler_pct, Some(0.0), "zero BLER is a real reading");
        assert_eq!(nr.cqi, Some(9), "127 is padding, the second carrier wins");
        assert_eq!(nr.txpower_dbm, Some(-25.0));
    }

    /// An NR uplink MCS or uplink frequency alone is a partial NR reading: it is
    /// kept, and the fields the firmware did not send stay `None`.
    #[test]
    fn a_partial_nr_reading_keeps_the_nr_block() {
        for xml in [
            "<response><nrulmcs>NRmcsUpCarrier1:12</nrulmcs></response>",
            "<response><nrulfreq>3500010kHz</nrulfreq></response>",
        ] {
            let s = parse_signal(&parse(xml).unwrap());
            let nr = s.nr.expect("one NR field keeps the block");
            assert_eq!(nr.rsrp_dbm, None);
            assert_eq!(nr.sinr_db, None);
            assert_eq!(nr.band, None, "no downlink frequency, no band");
            assert!(!nr.has_figure(), "kept, but no NR line to print");
        }
        let s =
            parse_signal(&parse("<response><nrulfreq>3500010kHz</nrulfreq></response>").unwrap());
        assert_eq!(s.nr.as_ref().and_then(|n| n.ul_khz), Some(3_500_010));
        let s = parse_signal(
            &parse("<response><nrrsrp></nrrsrp><nrulmcs></nrulmcs></response>").unwrap(),
        );
        assert!(s.nr.is_none(), "empty NR tags are no reading");
    }

    /// A kHz frequency keeps its 100 kHz step in `dl_khz`; `dl_mhz` stays the
    /// whole MHz it always was. A value without the unit is no kHz reading.
    #[test]
    fn a_khz_frequency_keeps_its_fraction() {
        let doc = parse(
            "<response><dlfrequency>1812500kHz</dlfrequency>\
             <ulfrequency>1717500kHz</ulfrequency></response>",
        )
        .unwrap();
        let s = parse_signal(&doc);
        assert_eq!((s.dl_mhz, s.dl_khz), (Some(1812), Some(1_812_500)));
        assert_eq!((s.ul_mhz, s.ul_khz), (Some(1717), Some(1_717_500)));
        let s =
            parse_signal(&parse("<response><dlfrequency>19300</dlfrequency></response>").unwrap());
        assert_eq!((s.dl_mhz, s.dl_khz), (Some(19300), None));
    }

    /// Out-of-range values are rejected rather than shown: a rank of 0 or a
    /// BLER of 250 is firmware padding, not a measurement.
    #[test]
    fn rejects_out_of_range_nr_aux_values() {
        let doc = parse(
            "<response><nrrsrp>-100dBm</nrrsrp><nrrank>0</nrrank>\
             <nrbler>250</nrbler><nrcqi0>127</nrcqi0></response>",
        )
        .unwrap();
        let s = parse_signal(&doc);
        let nr = s.nr.expect("rsrp keeps the block present");
        assert_eq!(nr.rank, None);
        assert_eq!(nr.bler_pct, None);
        assert_eq!(nr.cqi, None);
    }

    #[test]
    fn real_capture_yields_clients() {
        let n = parse(HOSTS_XML).unwrap();
        let clients = parse_clients(&n);
        assert!(!clients.is_empty(), "capture has associated hosts");
        assert!(clients.iter().all(|c| c.mac.is_some()));
        assert!(clients.iter().all(|c| c
            .ip
            .as_deref()
            .map(|ip| !ip.contains(';'))
            .unwrap_or(true)));
    }

    #[test]
    fn wired_hosts_keep_only_active_ethernet_rows() {
        let doc = parse(
            "<response><Hosts>\
             <Host><Active>1</Active><InterfaceType>Ethernet</InterfaceType>\
             <HostName>nas-box</HostName><IpAddress>192.168.8.20;fe80::1</IpAddress>\
             <MacAddress>02:00:00:00:00:20</MacAddress><EthernetSpeed>1000</EthernetSpeed>\
             <AddressSource>STATIC</AddressSource></Host>\
             <Host><Active>0</Active><InterfaceType>Ethernet</InterfaceType>\
             <HostName>old-pc</HostName><IpAddress>192.168.8.21</IpAddress>\
             <MacAddress>02:00:00:00:00:21</MacAddress><EthernetSpeed>100</EthernetSpeed></Host>\
             <Host><Active>1</Active><InterfaceType>Wireless</InterfaceType>\
             <HostName>phone</HostName><IpAddress>192.168.8.22</IpAddress>\
             <MacAddress>02:00:00:00:00:22</MacAddress></Host>\
             </Hosts></response>",
        )
        .unwrap();
        let wired = parse_wired_hosts(&doc);
        assert_eq!(wired.len(), 1, "{wired:?}");
        assert_eq!(wired[0].name.as_deref(), Some("nas-box"));
        assert_eq!(wired[0].ip.as_deref(), Some("192.168.8.20"));
        assert_eq!(wired[0].speed_mbps, Some(1000));
        assert_eq!(wired[0].address_source.as_deref(), Some("STATIC"));
    }

    /// The other half of the same document: every row that is not active,
    /// whatever its interface, and nothing the active lists already carry.
    #[test]
    fn inactive_hosts_keep_every_interface() {
        let doc = parse(
            "<response><Hosts>\
             <Host><Active>1</Active><InterfaceType>Ethernet</InterfaceType>\
             <HostName>nas-box</HostName><IpAddress>192.168.8.20</IpAddress>\
             <MacAddress>02:00:00:00:00:20</MacAddress></Host>\
             <Host><Active>0</Active><InterfaceType>Ethernet</InterfaceType>\
             <HostName>old-pc</HostName><IpAddress>192.168.8.21;fe80::2</IpAddress>\
             <MacAddress>02:00:00:00:00:21</MacAddress></Host>\
             <Host><Active>0</Active><InterfaceType>Wireless</InterfaceType>\
             <HostName></HostName><ActualName>tablet</ActualName>\
             <IpAddress>192.168.8.23</IpAddress><MacAddress>02:00:00:00:00:23</MacAddress></Host>\
             <Host><Active>1</Active><InterfaceType>Wireless</InterfaceType>\
             <HostName>phone</HostName><MacAddress>02:00:00:00:00:22</MacAddress></Host>\
             </Hosts></response>",
        )
        .unwrap();
        let known = inactive_hosts(&doc);
        assert_eq!(
            known,
            vec![
                KnownHost {
                    name: Some("old-pc".into()),
                    ip: Some("192.168.8.21".into()),
                    mac: Some("02:00:00:00:00:21".into()),
                },
                KnownHost {
                    name: Some("tablet".into()),
                    ip: Some("192.168.8.23".into()),
                    mac: Some("02:00:00:00:00:23".into()),
                },
            ]
        );
        assert!(inactive_hosts(&parse("<response/>").unwrap()).is_empty());
    }

    #[test]
    fn sms_list_and_pin_parse() {
        let doc = parse(
            "<response><Count>2</Count><Messages>\
             <Message><Smstat>0</Smstat><Index>40001</Index><Phone>+966500000000</Phone>\
             <Content>hello there</Content><Date>2026-10-20 10:00:00</Date></Message>\
             <Message><Smstat>1</Smstat><Index>40002</Index><Phone>+966511111111</Phone>\
             <Content>read one</Content><Date>2026-10-19 09:00:00</Date></Message>\
             </Messages></response>",
        )
        .unwrap();
        let msgs = parse_sms_list(&doc);
        assert_eq!(msgs.len(), 2);
        assert!(msgs[0].unread && !msgs[1].unread);
        assert_eq!(msgs[0].phone.as_deref(), Some("+966500000000"));
        assert_eq!(msgs[0].content.as_deref(), Some("hello there"));

        let pin = parse(
            "<response><SimState>257</SimState><PinOptState>258</PinOptState>\
             <SimPinTimes>3</SimPinTimes><SimPukTimes>10</SimPukTimes></response>",
        )
        .unwrap();
        let p = parse_pin(&pin);
        assert_eq!(p.sim_state.as_deref(), Some("257"));
        assert!(!p.locked(), "257 = ready");
        let locked = parse("<response><SimState>258</SimState></response>").unwrap();
        assert!(parse_pin(&locked).locked());
    }

    #[test]
    fn real_capture_traffic_is_numeric() {
        let n = parse(TRAFFIC_XML).unwrap();
        let t = parse_traffic(&n);
        assert!(t.total_dl_bytes > 0);
        assert!(t.session_secs > 0);
        assert!(!t.dl_rate_missing && !t.ul_rate_missing && !t.totals_missing);
    }

    fn traffic_of(fields: &str) -> Traffic {
        parse_traffic(&parse(&format!("<response>{fields}</response>")).expect("xml"))
    }

    const TOTALS: &str = "<TotalDownload>10</TotalDownload><TotalUpload>20</TotalUpload>";

    /// Each rate is judged on its own: a zero is an idle link, while an absent,
    /// empty, negative, malformed or overflowing value is no measurement.
    #[test]
    fn traffic_validity_flags_each_rate_on_its_own() {
        let both = traffic_of(&format!(
            "<CurrentDownloadRate>1250</CurrentDownloadRate><CurrentUploadRate>0</CurrentUploadRate>{TOTALS}"
        ));
        assert_eq!((both.dl_rate_bytes, both.ul_rate_bytes), (1250, 0));
        assert!(!both.dl_rate_missing && !both.ul_rate_missing);
        assert!(!both.totals_missing);

        let overflow = "99999999999999999999999";
        for bad in ["", "-5", "abc", "1.5", overflow] {
            let dl_bad = traffic_of(&format!(
                "<CurrentDownloadRate>{bad}</CurrentDownloadRate><CurrentUploadRate>7</CurrentUploadRate>{TOTALS}"
            ));
            assert!(dl_bad.dl_rate_missing, "dl {bad:?}");
            assert_eq!(dl_bad.dl_rate_bytes, 0);
            assert!(!dl_bad.ul_rate_missing, "ul stays valid beside dl {bad:?}");
            assert_eq!(dl_bad.ul_rate_bytes, 7);

            let ul_bad = traffic_of(&format!(
                "<CurrentDownloadRate>7</CurrentDownloadRate><CurrentUploadRate>{bad}</CurrentUploadRate>{TOTALS}"
            ));
            assert!(
                ul_bad.ul_rate_missing && !ul_bad.dl_rate_missing,
                "ul {bad:?}"
            );
        }

        let absent = traffic_of("<CurrentUploadRate>3</CurrentUploadRate>");
        assert!(absent.dl_rate_missing && !absent.ul_rate_missing);
        let none = traffic_of("");
        assert!(none.dl_rate_missing && none.ul_rate_missing && none.totals_missing);
    }

    /// One unreadable lifetime total is enough to keep the read out of the
    /// usage ledger: the ledger compares both totals against the last pair.
    #[test]
    fn missing_totals_flag_either_lifetime_counter() {
        assert!(!traffic_of(TOTALS).totals_missing);
        assert!(
            !traffic_of("<TotalDownload>0</TotalDownload><TotalUpload>0</TotalUpload>")
                .totals_missing
        );
        assert!(traffic_of("<TotalDownload>10</TotalDownload>").totals_missing);
        assert!(traffic_of("<TotalUpload>10</TotalUpload>").totals_missing);
        assert!(
            traffic_of("<TotalDownload>x</TotalDownload><TotalUpload>1</TotalUpload>")
                .totals_missing
        );
    }

    /// A recording written before the flags existed reads as valid, and a
    /// valid read writes no flag key, so recordings keep their shape.
    #[test]
    fn traffic_validity_is_backward_compatible_in_json() {
        let legacy = r#"{"dl_rate_bytes":5,"ul_rate_bytes":0,"session_dl_bytes":0,"session_ul_bytes":0,"total_dl_bytes":1,"total_ul_bytes":2,"session_secs":0,"total_secs":0}"#;
        let t: Traffic = serde_json::from_str(legacy).expect("legacy traffic");
        assert!(!t.dl_rate_missing && !t.ul_rate_missing && !t.totals_missing);
        let out = serde_json::to_string(&t).unwrap();
        assert!(!out.contains("missing"), "{out}");

        let flagged = Traffic {
            dl_rate_missing: true,
            ..Traffic::default()
        };
        let out = serde_json::to_string(&flagged).unwrap();
        let back: Traffic = serde_json::from_str(&out).unwrap();
        assert!(back.dl_rate_missing && !back.ul_rate_missing);
    }

    #[test]
    fn signal_fields_parse_like_the_router() {
        let s = parse_signal(&doc());
        assert_eq!(s.rsrp_dbm, Some(-96.0));
        assert_eq!(s.rsrq_db, Some(-5.0));
        assert_eq!(s.sinr_db, Some(3.0));
        assert_eq!(s.rssi_dbm, Some(-51.0));
        assert_eq!(s.band.as_deref(), Some("B1"));
        assert_eq!(s.dl_mhz, Some(2120));
        assert_eq!(s.ul_mhz, Some(1930));
        assert_eq!(
            s.dl_mcs,
            Some(15),
            "primary carrier = Code0, like the router page"
        );
        assert_eq!(s.dl_mcs_secondary, Some(0));
        assert_eq!(s.ul_mcs, Some(25));
        assert_eq!(s.cqi, Some(11));
        assert_eq!(s.pusch_dbm, Some(2.0));
        assert_eq!(s.tac, Some(516));
        assert!(s.nr.is_none(), "empty NR fields must stay absent");
    }

    #[test]
    fn the_pucch_power_is_read_beside_pusch() {
        let s = parse_signal(&doc());
        assert_eq!(s.pusch_dbm, Some(2.0));
        assert_eq!(s.pucch_dbm, Some(1.0));
        let n = parse("<response><txpower>PPusch:-3dBm</txpower></response>").unwrap();
        let s = parse_signal(&n);
        assert_eq!(s.pusch_dbm, Some(-3.0));
        assert_eq!(s.pucch_dbm, None, "a missing part stays absent");
    }

    #[test]
    fn a_padded_cqi0_does_not_hide_cqi1() {
        let n = parse("<response><cqi0>127</cqi0><cqi1>11</cqi1></response>").unwrap();
        assert_eq!(parse_signal(&n).cqi, Some(11));
        let n = parse("<response><cqi0>127</cqi0><cqi1>127</cqi1></response>").unwrap();
        assert_eq!(parse_signal(&n).cqi, None);
    }

    #[test]
    fn quota_reads_the_month_counters_and_the_cycle_day() {
        let month = parse(
            "<response><CurrentMonthDownload>4096</CurrentMonthDownload>\
             <CurrentMonthUpload>1024</CurrentMonthUpload>\
             <MonthLastClearTime>2026-11-01</MonthLastClearTime></response>",
        )
        .unwrap();
        let start = parse("<response><StartDay>15</StartDay></response>").unwrap();
        let q = parse_quota(&month, Some(&start));
        assert_eq!(q.month_dl_bytes, 4096);
        assert_eq!(q.month_ul_bytes, 1024);
        assert_eq!(q.start_day, 15);
        assert_eq!(q.last_clear.as_deref(), Some("2026-11-01"));
    }

    #[test]
    fn quota_without_start_date_uses_day_one() {
        let month =
            parse("<response><CurrentMonthDownload>1</CurrentMonthDownload></response>").unwrap();
        assert_eq!(parse_quota(&month, None).start_day, 1);
    }

    #[test]
    fn a_start_day_above_28_is_the_last_valid_day() {
        let month =
            parse("<response><CurrentMonthDownload>1</CurrentMonthDownload></response>").unwrap();
        // The ledger clamps to 28; a parser that answered 1 would put the panel
        // and the ledger three weeks apart on the same device answer.
        for day in ["29", "30", "31"] {
            let start =
                parse(&format!("<response><StartDay>{day}</StartDay></response>")).expect("xml");
            assert_eq!(
                parse_quota(&month, Some(&start)).start_day,
                28,
                "StartDay {day} must read as the last valid day"
            );
        }
        let zero = parse("<response><StartDay>0</StartDay></response>").unwrap();
        assert_eq!(parse_quota(&month, Some(&zero)).start_day, 1);
        let fifteen = parse("<response><StartDay>15</StartDay></response>").unwrap();
        assert_eq!(parse_quota(&month, Some(&fifteen)).start_day, 15);
    }

    #[test]
    fn the_data_limit_is_scaled_from_its_unit() {
        let month =
            parse("<response><CurrentMonthDownload>1</CurrentMonthDownload></response>").unwrap();
        let start =
            parse("<response><StartDay>1</StartDay><DataLimit>100GB</DataLimit></response>")
                .unwrap();
        assert_eq!(
            parse_quota(&month, Some(&start)).data_limit_bytes,
            Some(100 * 1024 * 1024 * 1024)
        );
    }

    #[test]
    fn a_zero_limit_means_no_limit() {
        // The device ships `<DataLimit>0GB</DataLimit>` when no plan limit is set.
        let month =
            parse("<response><CurrentMonthDownload>1</CurrentMonthDownload></response>").unwrap();
        let start =
            parse("<response><StartDay>1</StartDay><DataLimit>0GB</DataLimit></response>").unwrap();
        assert_eq!(parse_quota(&month, Some(&start)).data_limit_bytes, None);
    }

    #[test]
    fn an_unreadable_limit_is_not_a_guess() {
        let month =
            parse("<response><CurrentMonthDownload>1</CurrentMonthDownload></response>").unwrap();
        let start =
            parse("<response><StartDay>1</StartDay><DataLimit>unlimited</DataLimit></response>")
                .unwrap();
        assert_eq!(parse_quota(&month, Some(&start)).data_limit_bytes, None);
    }

    #[test]
    fn the_connect_state_is_read_from_the_status_document() {
        // The field name is measured, not guessed: `monitoring/status` answers
        // `<ConnectionStatus>901</ConnectionStatus>` on H122-373 (WEBUI
        // 11.0.2.21, 2026-11-17), and `dialup/connection` carries no state at all.
        // The document is inline, not a capture from tests/: that directory is
        // untracked, so a clone would fail to compile with a file include.
        let raw = concat!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>",
            "<response><ConnectionStatus>901</ConnectionStatus>",
            "<SignalIcon>5</SignalIcon></response>"
        );
        let n = parse(raw).expect("xml");
        assert_eq!(connection_status(&n), Some(901));
    }

    /// 900 is connected, not connecting: the event feed counts a link as up on
    /// that word, and the doc above the status reader states the same rule.
    #[test]
    fn nine_hundred_is_connected() {
        let raw = concat!(
            "<response><ConnectionStatus>900</ConnectionStatus>",
            "<SignalIcon>5</SignalIcon><SignalIconNr>3</SignalIconNr></response>"
        );
        let c = parse_connection(&parse(raw).expect("xml"));
        assert_eq!(c.status_code, 900);
        assert_eq!(c.status, "connected");
        let up = parse("<response><ConnectionStatus>901</ConnectionStatus></response>").unwrap();
        assert_eq!(parse_connection(&up).status, "connected");
    }

    /// A code that does not fit the field must not wrap into a code that does:
    /// 66436 narrowed to 16 bits is 900, a connected link the router never said.
    #[test]
    fn the_status_code_is_range_checked() {
        let n =
            parse("<response><ConnectionStatus>66436</ConnectionStatus></response>").expect("xml");
        let c = parse_connection(&n);
        assert_eq!(c.status_code, 0);
        assert_eq!(c.status, "unknown");
        let n = parse("<response><ConnectionStatus>65537</ConnectionStatus></response>").unwrap();
        assert_eq!(parse_connection(&n).status_code, 0);
        let down = parse("<response><ConnectionStatus>902</ConnectionStatus></response>").unwrap();
        assert_eq!(parse_connection(&down).status, "disconnected");
    }

    #[test]
    fn a_status_document_without_the_field_reports_nothing() {
        let n =
            parse("<response><WanIPAddress>203.0.113.7</WanIPAddress></response>").expect("xml");
        assert_eq!(connection_status(&n), None);
    }
}
