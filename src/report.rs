//! A Markdown report that can be attached to a forum post or a vendor ticket.
//!
//! Two explicit modes, no default: `redacted` (identity hidden) and `full`.
//! There is deliberately no `impl Default for Redaction` - a call site has to
//! say which one it wants, so identity can never be exported by omission.

use crate::model::{Device, DeviceExtras, SmsMessage, Snapshot};
use std::fs::{DirBuilder, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Redaction {
    pub identity: bool,
}

impl Redaction {
    /// The mode a keyboard shortcut produces without asking.
    pub fn redacted() -> Self {
        Self { identity: false }
    }

    /// Everything, for local archiving or a vendor ticket.
    pub fn full() -> Self {
        Self { identity: true }
    }
}

/// `~/.local/share/routwatch/reports/` (XDG data dir when it exists).
pub fn dir() -> Option<PathBuf> {
    dirs::data_dir().map(|d| d.join("routwatch").join("reports"))
}

fn clean(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() && c != '\n' { ' ' } else { c })
        .collect()
}

/// A table cell: control characters gone, `|` escaped so a value cannot open a
/// new column.
fn cell(text: &str) -> String {
    clean(text).replace('|', "\\|")
}

/// An identity field: shown only in `full`, hidden otherwise.
fn identity_field(red: Redaction, value: Option<&str>) -> String {
    if red.identity {
        opt(value)
    } else {
        "(hidden)".to_string()
    }
}

fn opt(value: Option<&str>) -> String {
    match value {
        Some(v) if !v.is_empty() => cell(v),
        _ => "(none reported)".to_string(),
    }
}

fn row(out: &mut String, key: &str, value: String) {
    use std::fmt::Write as _;
    let _ = writeln!(out, "| {key} | {} |", cell(&value));
}

/// A present identity field becomes `(hidden)`, an absent one stays absent:
/// "this firmware did not report a serial" is a fact worth keeping.
fn hidden(value: &Option<String>) -> Option<String> {
    match value {
        Some(v) if !v.is_empty() => Some("(hidden)".to_string()),
        _ => None,
    }
}

/// Same rule for the fields that are always present: blank them, keep the key.
fn hidden_str(value: &str) -> String {
    if value.is_empty() {
        value.to_string()
    } else {
        "(hidden)".to_string()
    }
}

/// Opaque stand-ins for an identifier: each distinct value gets `(<label> N)`,
/// numbered in the order this one document lists them. Equal values stay equal
/// and different ones stay apart, so a view that counts or pins devices by them
/// still sees as many as the router listed. The number comes from the position
/// alone, so it means nothing outside this document and cannot be matched
/// across two runs.
struct Tokens {
    label: &'static str,
    seen: Vec<String>,
}

impl Tokens {
    fn new(label: &'static str) -> Self {
        Self {
            label,
            seen: Vec::new(),
        }
    }

    /// An absent or blank value stays absent, as [`hidden`] keeps it.
    fn token(&mut self, value: &Option<String>) -> Option<String> {
        let key = value
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())?
            .to_ascii_lowercase();
        let n = match self.seen.iter().position(|v| *v == key) {
            Some(i) => i + 1,
            None => {
                self.seen.push(key);
                self.seen.len()
            }
        };
        Some(format!("({} {n})", self.label))
    }
}

/// An SMS list under `--redact`. Who wrote and what they wrote belong to the
/// person, so both go; the index, the date and the unread flag stay, because a
/// layout review needs the shape of the inbox and none of its words. Each
/// sender becomes its own `(sender N)`, so the messages of one sender still
/// group together.
pub fn redacted_sms(rows: &[SmsMessage]) -> Vec<SmsMessage> {
    let mut senders = Tokens::new("sender");
    rows.iter()
        .map(|m| SmsMessage {
            phone: senders.token(&m.phone),
            content: hidden(&m.content),
            ..m.clone()
        })
        .collect()
}

/// The SMS inbox under `--redact`, masked by [`redacted_sms`].
pub fn redacted_extras(extras: &DeviceExtras) -> DeviceExtras {
    let mut out = extras.clone();
    out.sms_inbox = redacted_sms(&extras.sms_inbox);
    out
}

/// The device block under `--redact`: the serial, the IMEI, both WAN
/// addresses and the router's own MAC go; model, firmware and uptime stay.
/// `routwatch device` reads this block on its own, so it masks it here too.
pub fn redacted_device(device: &Device) -> Device {
    Device {
        serial: hidden(&device.serial),
        imei: hidden(&device.imei),
        wan_ip: hidden(&device.wan_ip),
        wan_ipv6: hidden(&device.wan_ipv6),
        mac: hidden(&device.mac),
        ..device.clone()
    }
}

/// The shareable half of a snapshot.
///
/// Someone who owns a cellular router and wants it supported has nothing to
/// hide behind: they must paste what their firmware reported. This keeps every
/// field a maintainer needs to write a parser - model, firmware, signal shape,
/// band list, which endpoints answered - and replaces every field that
/// identifies the person, the SIM or their network. No screenshots, no raw XML,
/// no IMEI. The serving cell is not part of the signal shape it keeps: the
/// sector identity goes, the radio numbers stay.
pub fn redacted(snap: &Snapshot) -> Snapshot {
    Redactor::new().snapshot(snap)
}

/// The masking of [`redacted`] for a stream of snapshots: a recording, a
/// replay. MAC and address stand-ins are numbered once for the whole stream,
/// so a device keeps its `(mac N)` from one refresh to the next and a view
/// that pins its selection by MAC stays on the same device. The numbering
/// lives in this value only: a new stream starts again at 1, so nothing ties
/// two runs together.
pub struct Redactor {
    macs: Tokens,
    ips: Tokens,
    addrs: Tokens,
}

impl Default for Redactor {
    fn default() -> Self {
        Self::new()
    }
}

impl Redactor {
    pub fn new() -> Self {
        Self {
            macs: Tokens::new("mac"),
            ips: Tokens::new("ip"),
            addrs: Tokens::new("address"),
        }
    }

    pub fn snapshot(&mut self, snap: &Snapshot) -> Snapshot {
        let (macs, ips, addrs) = (&mut self.macs, &mut self.ips, &mut self.addrs);
        let mut out = snap.clone();
        out.plmn.name = hidden_str(&out.plmn.name);
        out.plmn.short = hidden_str(&out.plmn.short);
        out.plmn.numeric = hidden_str(&out.plmn.numeric);
        out.device = redacted_device(&out.device);
        // A cell id with a tower id and a TAC names one sector, and a public tower
        // database turns that into a street, so it is location data rather than
        // radio shape. `pci`, `earfcn`, `band` and the bandwidths stay: they are the
        // shape a parser author reads, and they do not resolve to a tower on their
        // own.
        out.signal.cell_id = hidden(&out.signal.cell_id);
        out.signal.enodeb = hidden(&out.signal.enodeb);
        // `tac` is numeric, so it cannot carry the hidden word. Dropping the value
        // keeps the key with null, which still says the firmware reported one.
        out.signal.tac = None;
        // The router's LAN address names the network and the resolvers name a
        // provider, so all of them go. They share one numbering because
        // `DnsInfo::is_manual` compares the resolvers with the LAN address: equal
        // addresses stay equal, and the redacted snapshot reads manual or
        // automatic exactly as the plain one does.
        out.router = addrs.token(&Some(out.router.clone())).unwrap_or_default();
        if let Some(dns) = out.dns.as_mut() {
            dns.lan_ip = addrs.token(&dns.lan_ip);
            dns.primary = addrs.token(&dns.primary);
            dns.secondary = addrs.token(&dns.secondary);
        }
        // The host lists share one numbering for MACs and one for addresses: the
        // views pin, count and match devices by them (a MAC both lists carry is one
        // device, a known host whose MAC is connected is not listed as away), so a
        // single `(hidden)` for all of them would merge every device into one.
        for (i, client) in out.clients.iter_mut().enumerate() {
            client.name = if client.name.is_some() {
                Some(format!("(client {})", i + 1))
            } else {
                None
            };
            client.ip = ips.token(&client.ip);
            client.mac = macs.token(&client.mac);
            client.ssid = hidden(&client.ssid);
        }
        // Link speed and address source stay: they describe the cable, not the host.
        for (i, host) in out.wired_hosts.iter_mut().flatten().enumerate() {
            host.name = if host.name.is_some() {
                Some(format!("(wired {})", i + 1))
            } else {
                None
            };
            host.ip = ips.token(&host.ip);
            host.mac = macs.token(&host.mac);
        }
        for (i, host) in out.known_hosts.iter_mut().flatten().enumerate() {
            host.name = if host.name.is_some() {
                Some(format!("(known {})", i + 1))
            } else {
                None
            };
            host.ip = ips.token(&host.ip);
            host.mac = macs.token(&host.mac);
        }
        out
    }
}

pub fn markdown(snap: &Snapshot, when: u64, red: Redaction) -> String {
    use std::fmt::Write as _;
    // The redacted report is built from the redacted snapshot, so every field
    // `snapshot --json --redact` hides is hidden here too, the raw section
    // included.
    let masked;
    let snap = if red.identity {
        snap
    } else {
        masked = redacted(snap);
        &masked
    };
    let mut out = String::from("# routwatch report\n\n");
    let _ = writeln!(
        out,
        "{} · {} · firmware {}",
        cell(&snap.plmn.name),
        cell(&snap.connection.net_type),
        opt(snap.device.software.as_deref())
    );
    let _ = writeln!(out, "\n- generated: {when} (unix seconds)");
    let _ = writeln!(
        out,
        "- router: {}",
        identity_field(red, Some(snap.router.as_str()))
    );
    let _ = writeln!(
        out,
        "- identity fields: {}",
        if red.identity { "included" } else { "hidden" }
    );

    out.push_str("\n## Signal\n\n| field | value |\n|---|---|\n");
    row(
        &mut out,
        "RSRP",
        snap.signal
            .rsrp_dbm
            .map(|v| format!("{v:.0} dBm"))
            .unwrap_or_else(|| "not reported".into()),
    );
    row(
        &mut out,
        "RSRQ",
        snap.signal
            .rsrq_db
            .map(|v| format!("{v:.1} dB"))
            .unwrap_or_else(|| "not reported".into()),
    );
    row(
        &mut out,
        "SINR",
        snap.signal
            .sinr_db
            .map(|v| format!("{v:.1} dB"))
            .unwrap_or_else(|| "not reported".into()),
    );
    row(&mut out, "band", opt(snap.signal.band.as_deref()));
    row(
        &mut out,
        "network",
        format!(
            "{} · ENDC {}",
            snap.connection.net_type,
            if snap.connection.endc { "on" } else { "off" }
        ),
    );
    if let Some(nr) = &snap.signal.nr {
        row(&mut out, "NR bars", snap.connection.nr_bars.to_string());
        row(&mut out, "NR band", opt(nr.band.as_deref()));
        // Secondary NR fields: on a firmware that blanks RSRP these are the
        // only NR evidence, so a support report must carry them.
        row(&mut out, "NR ARFCN", opt(nr.earfcn.as_deref()));
        row(&mut out, "NR DL bandwidth", opt(nr.dl_bw.as_deref()));
        row(&mut out, "NR UL bandwidth", opt(nr.ul_bw.as_deref()));
        row(
            &mut out,
            "NR rank",
            nr.rank.map(|v| v.to_string()).unwrap_or_else(|| "-".into()),
        );
        row(
            &mut out,
            "NR BLER",
            nr.bler_pct
                .map(|v| format!("{v:.1}%"))
                .unwrap_or_else(|| "-".into()),
        );
        row(
            &mut out,
            "NR CQI",
            nr.cqi.map(|v| v.to_string()).unwrap_or_else(|| "-".into()),
        );
        row(
            &mut out,
            "NR TX power",
            nr.txpower_dbm
                .map(|v| format!("{v:.0} dBm"))
                .unwrap_or_else(|| "-".into()),
        );
    }

    out.push_str("\n## Device\n\n| field | value |\n|---|---|\n");
    row(&mut out, "model", opt(snap.device.name.as_deref()));
    row(&mut out, "hardware", opt(snap.device.hardware.as_deref()));
    row(&mut out, "firmware", opt(snap.device.software.as_deref()));
    row(
        &mut out,
        "serial",
        identity_field(red, snap.device.serial.as_deref()),
    );
    row(
        &mut out,
        "IMEI",
        identity_field(red, snap.device.imei.as_deref()),
    );
    row(
        &mut out,
        "WAN IP",
        identity_field(red, snap.device.wan_ip.as_deref()),
    );

    out.push_str("\n## Traffic and clients\n\n");
    if snap.traffic.session_missing {
        out.push_str("- session: n/a (the router did not send the counter)\n");
    } else {
        let _ = writeln!(
            out,
            "- session: {} B down / {} B up",
            snap.traffic.session_dl_bytes, snap.traffic.session_ul_bytes
        );
    }
    let _ = writeln!(out, "- clients: {}", snap.wifi_count_text());
    if red.identity && !snap.clients.is_empty() {
        out.push_str("\n| name | ip | band |\n|---|---|---|\n");
        for c in &snap.clients {
            let _ = writeln!(
                out,
                "| {} | {} | {} |",
                opt(c.name.as_deref()),
                opt(c.ip.as_deref()),
                opt(c.freq.as_deref())
            );
        }
    }
    match (snap.wired_hosts.as_ref(), snap.client_source("wired")) {
        (_, crate::model::ClientSource::Unsupported) => {}
        (None, _) => out.push_str("- wired: n/a (the cable list was not read)\n"),
        (Some(w), crate::model::ClientSource::Missing) => {
            let _ = writeln!(out, "- wired: {} held (the latest read failed)", w.len());
        }
        (Some(_), _) => {}
    }
    if let Some(wired) = snap
        .wired_hosts
        .as_ref()
        .filter(|_| snap.client_source("wired") == crate::model::ClientSource::Read)
    {
        let _ = writeln!(out, "- wired: {}", wired.len());
        if red.identity && !wired.is_empty() {
            out.push_str("\n| name | ip | link |\n|---|---|---|\n");
            for w in wired {
                let link = w.speed_mbps.map(|m| format!("{m} Mb/s"));
                let _ = writeln!(
                    out,
                    "| {} | {} | {} |",
                    opt(w.name.as_deref()),
                    opt(w.ip.as_deref()),
                    opt(link.as_deref())
                );
            }
        }
    }

    out.push_str("\n## Raw snapshot\n\n```json\n");
    let mut value = serde_json::to_value(snap).unwrap_or(serde_json::Value::Null);
    if !red.identity {
        for path in [
            "device.serial",
            "device.imei",
            "device.mac",
            "device.wan_ip",
            "device.wan_ipv6",
        ] {
            scrub(&mut value, path);
        }
        if let Some(list) = value.get_mut("clients").and_then(|c| c.as_array_mut()) {
            for client in list {
                for key in ["name", "mac", "ssid", "ip"] {
                    scrub(client, key);
                }
            }
        }
        if let Some(list) = value.get_mut("wired_hosts").and_then(|c| c.as_array_mut()) {
            for host in list {
                for key in ["name", "mac", "ip"] {
                    scrub(host, key);
                }
            }
        }
    }
    let _ = writeln!(
        out,
        "{}",
        clean(&serde_json::to_string_pretty(&value).unwrap_or_default())
    );
    out.push_str("```\n");
    out
}

/// Set one dotted path to null; a missing path is not an error.
fn scrub(value: &mut serde_json::Value, path: &str) {
    let mut cur = value;
    let mut parts = path.split('.').peekable();
    while let Some(key) = parts.next() {
        let Some(next) = cur.get_mut(key) else { return };
        if parts.peek().is_none() {
            *next = serde_json::Value::Null;
            return;
        }
        cur = next;
    }
}

pub fn write(snap: &Snapshot, dir: &Path, when: u64, red: Redaction) -> io::Result<PathBuf> {
    DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    let body = markdown(snap, when, red);
    for attempt in 0..100u32 {
        let name = if attempt == 0 {
            format!("routwatch-{when}.md")
        } else {
            format!("routwatch-{when}-{attempt}.md")
        };
        let path = dir.join(name);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
        {
            Ok(mut file) => {
                file.write_all(body.as_bytes())?;
                return Ok(path);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "too many reports in one second",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Client, Device, DnsInfo, Signal, Snapshot, WiredHost};

    /// A session counter the router did not send is named, not printed as
    /// 0 B used.
    #[test]
    fn a_missing_session_counter_reads_as_missing_in_the_report() {
        let mut s = sample();
        s.traffic.session_missing = true;
        let text = markdown(&s, 0, Redaction::redacted());
        assert!(text.contains("- session: n/a"), "{text}");
        assert!(!text.contains("- session: 0 B"), "{text}");
    }

    fn sample() -> Snapshot {
        let mut s = Snapshot {
            router: "192.168.8.1".into(),
            signal: Signal {
                rsrp_dbm: Some(-96.0),
                sinr_db: Some(12.0),
                band: Some("B3".into()),
                ..Default::default()
            },
            device: Device {
                serial: Some("SER123".into()),
                imei: Some("867530912345678".into()),
                wan_ip: Some("203.0.113.9".into()),
                ..Default::default()
            },
            clients: vec![Client {
                name: Some("laptop".into()),
                mac: Some("AA:BB:CC:DD:EE:FF".into()),
                ssid: Some("HomeNet".into()),
                ..Default::default()
            }],
            quota: None,
            ..Default::default()
        };
        s.dns = Some(DnsInfo {
            status: Some("1".into()),
            primary: None,
            secondary: None,
            editable: None,
            lan_ip: None,
        });
        s
    }

    /// The point of `snapshot --json --redact`: a person who owns a router nobody
    /// has ever tested can paste the whole thing in a public issue. Every field a
    /// maintainer needs to write a parser survives; no field that identifies the
    /// person, the SIM or the network does.
    #[test]
    fn the_shareable_snapshot_keeps_the_shape_and_drops_the_identity() {
        let shared = redacted(&sample());
        let json = serde_json::to_string(&shared).expect("serialize");

        for secret in [
            "SER123",
            "867530912345678",
            "203.0.113.9",
            "AA:BB:CC:DD:EE:FF",
            "HomeNet",
            "laptop",
        ] {
            assert!(
                !json.contains(secret),
                "{secret} leaked into the shareable JSON"
            );
        }
        assert!(
            json.contains("(hidden)"),
            "nothing was hidden at all: {json}"
        );
        assert!(
            json.contains("\"rsrp_dbm\":-96.0") && json.contains("\"band\":\"B3\""),
            "the signal shape was lost: {json}"
        );
        assert_eq!(
            shared.clients.len(),
            1,
            "the client count is a capability, not an identity"
        );
        assert_eq!(shared.clients[0].name.as_deref(), Some("(client 1)"));
        assert!(
            shared.device.serial.is_some(),
            "a present field stays present"
        );
    }

    /// A client's LAN address and the operator name say where a person lives
    /// and who they pay; both belong to the hidden half of a shareable snapshot.
    #[test]
    fn a_shareable_snapshot_hides_client_ips_and_the_operator() {
        let mut s = sample();
        s.plmn.name = "OperatorNet".into();
        s.plmn.short = "OPN".into();
        s.plmn.numeric = "00101".into();
        s.clients[0].ip = Some("192.168.8.101".into());

        let r = redacted(&s);
        assert_eq!(r.plmn.name, "(hidden)");
        assert_eq!(r.plmn.short, "(hidden)");
        assert_eq!(r.plmn.numeric, "(hidden)");
        assert_eq!(r.clients[0].ip.as_deref(), Some("(ip 1)"));
        assert_eq!(r.clients[0].name.as_deref(), Some("(client 1)"));
        assert_eq!(s.plmn.name, "OperatorNet", "the input must not be mutated");
    }

    /// Traffic totals are not identity: a redacted report keeps the month
    /// counters so a helper can still see what the plan is used for.
    #[test]
    fn redaction_keeps_the_month_counters() {
        let s = Snapshot {
            quota: Some(crate::model::Quota {
                month_dl_bytes: 4_000,
                month_ul_bytes: 1_000,
                start_day: 1,
                ..Default::default()
            }),
            ..Default::default()
        };
        let q = redacted(&s).quota.expect("quota survives redaction");
        assert_eq!((q.month_dl_bytes, q.month_ul_bytes), (4_000, 1_000));
        assert_eq!(q.start_day, 1);
    }

    /// Absent identity stays absent: "this firmware reports no serial" is a fact.
    #[test]
    fn redaction_does_not_invent_fields_the_router_never_sent() {
        let bare = redacted(&Snapshot::default());
        assert!(bare.device.serial.is_none());
        assert!(bare.device.imei.is_none());
        assert!(bare.clients.is_empty());
    }

    /// `routwatch device --redact` prints this block on its own, and the
    /// snapshot mask is the same value.
    #[test]
    fn a_redacted_device_hides_identity_and_keeps_the_model() {
        let device = Device {
            name: Some("Synthetic CPE".into()),
            serial: Some("SYNTHSERIAL01".into()),
            imei: Some("000000000000009".into()),
            hardware: Some("HW-1".into()),
            software: Some("11.0.2.21".into()),
            wan_ip: Some("203.0.113.88".into()),
            wan_ipv6: Some("2001:db8::88".into()),
            mac: Some("02:00:00:00:0A:09".into()),
            uptime_secs: Some(96_600),
            ..Device::default()
        };
        let out = redacted_device(&device);
        let json = serde_json::to_string(&out).expect("serialize");
        for secret in [
            "SYNTHSERIAL01",
            "000000000000009",
            "203.0.113.88",
            "2001:db8::88",
            "02:00:00:00:0A:09",
        ] {
            assert!(
                !json.contains(secret),
                "redacted device output contains an unmasked identifier"
            );
        }
        assert_eq!(out.serial.as_deref(), Some("(hidden)"));
        assert_eq!(
            (out.name, out.hardware, out.software, out.uptime_secs),
            (
                device.name.clone(),
                device.hardware.clone(),
                device.software.clone(),
                Some(96_600)
            )
        );
        let snap = Snapshot {
            device: device.clone(),
            ..Default::default()
        };
        let from_snap = redacted(&snap).device;
        assert_eq!(
            serde_json::to_string(&from_snap).unwrap(),
            serde_json::to_string(&redacted_device(&device)).unwrap()
        );
        assert!(redacted_device(&Device::default()).serial.is_none());
    }

    #[test]
    fn a_redacted_snapshot_hides_the_dns_servers() {
        let mut s = sample();
        s.dns = Some(DnsInfo {
            status: Some("0".into()),
            primary: Some("203.0.113.53".into()),
            secondary: Some("203.0.113.54".into()),
            lan_ip: Some("192.168.8.1".into()),
            editable: Some(true),
        });
        let json = serde_json::to_string(&redacted(&s)).expect("serialize");
        for addr in ["203.0.113.53", "203.0.113.54", "192.168.8.1"] {
            assert!(!json.contains(addr), "an address survived redaction");
        }
        // A field the router never sent stays absent, never invented.
        let mut bare = sample();
        bare.dns = Some(DnsInfo::default());
        let json = serde_json::to_string(&redacted(&bare)).expect("serialize");
        assert!(json.contains("\"primary\":null"), "{json}");
    }

    /// The router's own address and the resolvers leave a redacted snapshot
    /// in every DNS shape the firmware can report, and the manual or automatic
    /// reading of the redacted snapshot is the plain one's: a stand-in must not
    /// turn the router's own pair into two strangers.
    #[test]
    fn a_redacted_snapshot_hides_the_router_address_and_keeps_the_dns_reading() {
        const LAN: &str = "10.250.77.31";
        const DNS1: &str = "198.51.100.53";
        const DNS2: &str = "198.51.100.54";
        let dns =
            |status: Option<&str>, p: Option<&str>, s: Option<&str>, lan: Option<&str>| DnsInfo {
                status: status.map(Into::into),
                primary: p.map(Into::into),
                secondary: s.map(Into::into),
                lan_ip: lan.map(Into::into),
                editable: Some(true),
            };
        let mut cases = Vec::new();
        for status in [None, Some("0"), Some("1"), Some("2")] {
            cases.extend([
                // The router is both servers.
                dns(status, Some(LAN), Some(LAN), Some(LAN)),
                // Two typed servers beside the router.
                dns(status, Some(DNS1), Some(DNS2), Some(LAN)),
                // One typed server and the router.
                dns(status, Some(LAN), Some(DNS1), Some(LAN)),
                // Both servers missing.
                dns(status, None, None, Some(LAN)),
                // One server missing.
                dns(status, Some(LAN), None, Some(LAN)),
                dns(status, None, Some(DNS1), Some(LAN)),
                // No LAN address reported.
                dns(status, Some(DNS1), Some(DNS1), None),
                dns(status, Some(DNS1), Some(DNS2), None),
                dns(status, None, None, None),
            ]);
        }
        let mut readings = std::collections::BTreeSet::new();
        for (i, plain) in cases.iter().enumerate() {
            let mut s = sample();
            s.router = LAN.into();
            s.dns = Some(plain.clone());
            let out = redacted(&s);
            let json = serde_json::to_string(&out).expect("serialize");
            for addr in [LAN, DNS1, DNS2] {
                assert!(!json.contains(addr), "case {i}: an address survived");
            }
            let masked = out.dns.expect("the DNS block stays");
            assert_eq!(masked.is_manual(), plain.is_manual(), "case {i}: reading");
            readings.insert(plain.is_manual());
            assert_eq!(masked.status, plain.status, "case {i}: status");
            assert_eq!(masked.editable, plain.editable, "case {i}: editable");
            for (field, m, p) in [
                ("primary", &masked.primary, &plain.primary),
                ("secondary", &masked.secondary, &plain.secondary),
                ("lan_ip", &masked.lan_ip, &plain.lan_ip),
            ] {
                assert_eq!(m.is_some(), p.is_some(), "case {i}: {field} presence");
            }
            assert!(
                !out.router.is_empty(),
                "case {i}: the router key keeps a value"
            );
        }
        assert_eq!(readings.len(), 2, "both readings are exercised");
    }

    /// A redacted Markdown report names the router address hidden; the full
    /// one, for local archiving, keeps it.
    #[test]
    fn a_redacted_report_hides_the_router_address() {
        const LAN: &str = "10.250.77.31";
        let mut s = sample();
        s.router = LAN.into();
        let masked = markdown(&s, 0, Redaction::redacted());
        assert!(
            !masked.contains(LAN),
            "the redacted report names the router"
        );
        assert!(masked.contains("- router: (hidden)"), "the key stays");
        assert!(markdown(&s, 0, Redaction::full()).contains(LAN));
    }

    /// Guards the mask in `redacted`: the serving cell leaves, the radio shape
    /// stays.
    #[test]
    fn a_redacted_snapshot_hides_the_serving_cell() {
        let mut s = Snapshot::default();
        s.signal.cell_id = Some("SYNTHCELL-7A3".into());
        s.signal.enodeb = Some("SYNTHENB4821".into());
        s.signal.tac = Some(49173);
        s.signal.pci = Some(481);
        s.signal.earfcn = Some("1650".into());
        s.signal.band = Some("3".into());
        let out = redacted(&s);
        assert_eq!(out.signal.cell_id.as_deref(), Some("(hidden)"));
        assert_eq!(out.signal.enodeb.as_deref(), Some("(hidden)"));
        assert_eq!(out.signal.tac, None);
        // The negative half: the shape a parser author needs stays untouched.
        assert_eq!(out.signal.pci, Some(481));
        assert_eq!(out.signal.earfcn.as_deref(), Some("1650"));
        assert_eq!(out.signal.band.as_deref(), Some("3"));
        // Guards the TAC rule stated above the mask itself.
        let json = serde_json::to_string(&out).expect("serialize");
        assert!(json.contains("\"tac\":null"), "{json}");
        // The caller's snapshot is untouched: the function masks a clone.
        assert_eq!(s.signal.cell_id.as_deref(), Some("SYNTHCELL-7A3"));
    }

    fn wired_sample() -> Snapshot {
        Snapshot {
            wired_hosts: Some(vec![WiredHost {
                name: Some("synth-nas".into()),
                ip: Some("192.0.2.77".into()),
                mac: Some("02:00:5E:00:00:77".into()),
                speed_mbps: Some(1000),
                address_source: Some("STATIC".into()),
            }]),
            ..Default::default()
        }
    }

    /// The cable hosts are identity like the Wi-Fi ones; the link speed and the
    /// address source are the shape a helper reads, so they stay.
    #[test]
    fn redaction_hides_wired_hosts() {
        let out = redacted(&wired_sample());
        let json = serde_json::to_string(&out).expect("serialize");
        for secret in ["synth-nas", "192.0.2.77", "02:00:5E:00:00:77"] {
            assert!(!json.contains(secret), "{secret} leaked: {json}");
        }
        let host = &out.wired_hosts.as_ref().expect("list kept")[0];
        assert_eq!(host.name.as_deref(), Some("(wired 1)"));
        assert_eq!(host.speed_mbps, Some(1000));
        assert_eq!(host.address_source.as_deref(), Some("STATIC"));
    }

    /// The known hosts are drawn by a redacted preview, so they are masked like
    /// the cable hosts and share their numbering; `--json` never carries them.
    #[test]
    fn redaction_hides_known_hosts() {
        let mut snap = wired_sample();
        snap.known_hosts = Some(vec![crate::model::KnownHost {
            name: Some("synth-old".into()),
            ip: Some("192.0.2.78".into()),
            mac: Some("02:00:5E:00:00:78".into()),
        }]);
        let open = serde_json::to_string(&snap).expect("serialize");
        assert!(!open.contains("known_hosts"), "{open}");
        assert!(!open.contains("synth-old"), "{open}");
        let out = redacted(&snap);
        let host = &out.known_hosts.as_ref().expect("list kept")[0];
        assert_eq!(host.name.as_deref(), Some("(known 1)"));
        assert_eq!(host.ip.as_deref(), Some("(ip 2)"));
        assert_eq!(host.mac.as_deref(), Some("(mac 2)"));
    }

    /// A redacted inbox keeps its shape and drops its words: the sender and
    /// the body go, the index, the date and the unread flag stay, and a field
    /// the router never sent stays absent.
    #[test]
    fn redaction_hides_sms_senders_and_bodies() {
        let extras = crate::model::DeviceExtras {
            sms_inbox: vec![
                crate::model::SmsMessage {
                    index: Some("40001".into()),
                    phone: Some("+99900011122".into()),
                    content: Some("synthetic body ما يخص المرسل".into()),
                    date: Some("2026-01-02 03:04:05".into()),
                    unread: true,
                },
                crate::model::SmsMessage {
                    index: Some("40002".into()),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let out = redacted_extras(&extras);
        let text = serde_json::to_string(&out).expect("serialize");
        assert!(!text.contains("+99900011122"), "{text}");
        assert!(!text.contains("synthetic body"), "{text}");
        let first = &out.sms_inbox[0];
        assert_eq!(first.phone.as_deref(), Some("(sender 1)"));
        assert_eq!(first.content.as_deref(), Some("(hidden)"));
        assert_eq!(first.index.as_deref(), Some("40001"));
        assert_eq!(first.date.as_deref(), Some("2026-01-02 03:04:05"));
        assert!(first.unread);
        assert_eq!(out.sms_inbox[1].phone, None);
        assert_eq!(out.sms_inbox[1].content, None);
    }

    /// Guards the numbering in `redacted`: five devices stay five, one MAC on
    /// both lists stays one device, a MAC of any case or padding is the same
    /// device, and an absent or blank MAC is never given one.
    #[test]
    fn a_stream_keeps_each_stand_in_and_a_new_one_starts_over() {
        let client = |mac: &str, ip: &str| Client {
            mac: Some(mac.into()),
            ip: Some(ip.into()),
            ..Default::default()
        };
        let first = Snapshot {
            clients: vec![
                client("02:7a:00:00:00:01", "192.0.2.11"),
                client("02:7a:00:00:00:02", "192.0.2.12"),
            ],
            ..Default::default()
        };
        let mut second = first.clone();
        second.clients.reverse();
        let mut mask = Redactor::new();
        mask.snapshot(&first);
        let next = mask.snapshot(&second);
        assert_eq!(next.clients[0].mac.as_deref(), Some("(mac 2)"));
        assert_eq!(next.clients[0].ip.as_deref(), Some("(ip 2)"));
        // A fresh stream knows nothing of the last one.
        let again = Redactor::new().snapshot(&second);
        assert_eq!(again.clients[0].mac.as_deref(), Some("(mac 1)"));
    }

    #[test]
    fn redaction_keeps_devices_apart_without_their_macs() {
        let client = |mac: Option<&str>, ip: &str| Client {
            name: Some("same-name".into()),
            mac: mac.map(Into::into),
            ip: Some(ip.into()),
            ..Default::default()
        };
        let mut s = Snapshot {
            clients: vec![
                client(Some("02:7A:00:00:00:01"), "192.0.2.11"),
                client(Some("02:7a:00:00:00:02"), "192.0.2.12"),
                client(Some(" 02:7a:00:00:00:03 "), "192.0.2.13"),
                client(None, "192.0.2.14"),
                client(Some("  "), "192.0.2.15"),
            ],
            wired_hosts: Some(vec![
                WiredHost {
                    mac: Some("02:7a:00:00:00:01".into()),
                    ip: Some("192.0.2.11".into()),
                    ..Default::default()
                },
                WiredHost {
                    mac: Some("02:7a:00:00:00:04".into()),
                    ip: Some("192.0.2.16".into()),
                    ..Default::default()
                },
                WiredHost {
                    mac: Some("02:7a:00:00:00:05".into()),
                    ip: Some("192.0.2.17".into()),
                    ..Default::default()
                },
            ]),
            ..Default::default()
        };
        s.known_hosts = Some(vec![crate::model::KnownHost {
            mac: Some("02:7A:00:00:00:02".into()),
            ..Default::default()
        }]);
        let out = redacted(&s);
        let macs: Vec<Option<&str>> = out
            .clients
            .iter()
            .map(|c| c.mac.as_deref())
            .chain(out.wired_hosts.iter().flatten().map(|h| h.mac.as_deref()))
            .collect();
        assert_eq!(
            macs,
            [
                Some("(mac 1)"),
                Some("(mac 2)"),
                Some("(mac 3)"),
                None,
                None,
                Some("(mac 1)"),
                Some("(mac 4)"),
                Some("(mac 5)"),
            ]
        );
        let known = out.known_hosts.as_ref().expect("list kept");
        assert_eq!(known[0].mac.as_deref(), Some("(mac 2)"));
        assert_eq!(
            out.wired_hosts.as_ref().unwrap()[0].ip.as_deref(),
            Some("(ip 1)")
        );
        assert_eq!(out.clients[3].ip.as_deref(), Some("(ip 4)"));
        assert_eq!(
            crate::ui::tabs::host_total(&out),
            crate::ui::tabs::host_total(&s),
            "masking changed the device count"
        );
        let json = serde_json::to_string(&out).expect("serialize");
        for raw in ["02:7a", "02:7A", "192.0.2.", "same-name"] {
            assert!(!json.contains(raw), "{raw} leaked: {json}");
        }
    }

    /// Two messages of one sender keep one stand-in, a second sender gets its
    /// own, and no number survives.
    #[test]
    fn redaction_keeps_one_sender_per_number() {
        let sms = |phone: Option<&str>| crate::model::SmsMessage {
            phone: phone.map(Into::into),
            content: Some("synthetic body".into()),
            ..Default::default()
        };
        let out = redacted_sms(&[
            sms(Some("+99977755511")),
            sms(Some("+99900011122")),
            sms(Some(" +99977755511")),
            sms(None),
        ]);
        let phones: Vec<Option<&str>> = out.iter().map(|m| m.phone.as_deref()).collect();
        assert_eq!(
            phones,
            [
                Some("(sender 1)"),
                Some("(sender 2)"),
                Some("(sender 1)"),
                None
            ]
        );
        assert!(out.iter().all(|m| m.content.as_deref() == Some("(hidden)")));
    }

    /// The markdown path takes the unredacted snapshot, so both its table and
    /// its raw JSON block must scrub the cable hosts on their own.
    #[test]
    fn the_report_scrubs_wired_identities() {
        let text = markdown(&wired_sample(), 1_700_000_000, Redaction::redacted());
        for secret in ["synth-nas", "192.0.2.77", "02:00:5E:00:00:77"] {
            assert!(!text.contains(secret), "{secret} leaked:\n{text}");
        }
        assert!(text.contains("- wired: 1"), "{text}");
        let open = markdown(&wired_sample(), 1_700_000_000, Redaction::full());
        assert!(
            open.contains("| synth-nas | 192.0.2.77 | 1000 Mb/s |"),
            "{open}"
        );
    }

    /// Without the flag nothing changes - the local view still shows what the
    /// router said, otherwise the two paths would drift.
    #[test]
    fn an_unredacted_snapshot_still_carries_what_the_router_said() {
        let json = serde_json::to_string(&sample()).expect("serialize");
        assert!(json.contains("SER123"));
        assert!(json.contains("867530912345678"));
    }

    #[test]
    fn the_report_hides_identity_but_keeps_what_a_helper_needs() {
        let text = markdown(&sample(), 1_700_000_000, Redaction::redacted());
        for secret in [
            "SER123",
            "867530912345678",
            "203.0.113.9",
            "AA:BB:CC:DD:EE:FF",
            "HomeNet",
            "laptop",
            "192.168.8.1",
        ] {
            assert!(
                !text.contains(secret),
                "the redacted report carries an unmasked identifier"
            );
        }
        for useful in ["-96", "B3", "12"] {
            assert!(text.contains(useful), "missing {useful}");
        }
    }

    #[test]
    fn the_report_keeps_identity_when_asked() {
        let text = markdown(&sample(), 1_700_000_000, Redaction::full());
        assert!(text.contains("867530912345678"));
    }

    #[test]
    fn the_report_survives_pipes_and_control_characters() {
        let mut s = sample();
        s.plmn.name = "A|B\u{7}C".into();
        // The full report: the redacted one hides the operator name.
        let text = markdown(&s, 1, Redaction::full());
        assert!(
            text.contains("A\\|B"),
            "the data pipe was not escaped in a table cell: {text}"
        );
        assert!(
            text.contains("| field | value |"),
            "the table structure was damaged: {text}"
        );
        assert!(
            !text.chars().any(|c| c.is_control() && c != '\n'),
            "control character survived"
        );
    }

    #[cfg(unix)]
    #[test]
    fn the_report_file_is_private_and_never_overwrites() {
        use std::os::unix::fs::PermissionsExt;
        let base = std::env::temp_dir().join(format!("routwatch-report-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let first = write(&sample(), &base, 42, Redaction::redacted()).expect("first write");
        let second = write(&sample(), &base, 42, Redaction::redacted()).expect("second write");
        assert_ne!(first, second, "the second report overwrote the first");
        let mode = std::fs::metadata(&first).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "report file is not private");
        let dir_mode = std::fs::metadata(&base).unwrap().permissions().mode() & 0o777;
        assert_eq!(dir_mode, 0o700, "report directory is not private");
        let _ = std::fs::remove_dir_all(&base);
    }
}
