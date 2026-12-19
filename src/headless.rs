//! Headless output: `snapshot`, `doctor`. Everything the TUI will draw comes
//! from here, so M2 cannot invent a second data path.

use crate::config::Config;
use crate::error::ApiError;
use crate::model::Snapshot;
use crate::router::{bands, endpoints, parse, HuaweiClient};
use crate::signal_history;
use serde::Serialize;
use std::time::{SystemTime, UNIX_EPOCH};

/// One endpoint read inside `collect_traced`. The order is the wire order: a
/// phase only starts after the previous one answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Signal,
    Status,
    Traffic,
    Plmn,
    Device,
    NetMode,
    Clients,
    Sms,
    Dns,
    Bands,
}

impl Phase {
    pub const ALL: [Phase; 10] = [
        Phase::Signal,
        Phase::Status,
        Phase::Traffic,
        Phase::Plmn,
        Phase::Device,
        Phase::NetMode,
        Phase::Clients,
        Phase::Sms,
        Phase::Dns,
        Phase::Bands,
    ];

    pub fn index(self) -> usize {
        Phase::ALL.iter().position(|p| *p == self).unwrap_or(0)
    }

    pub fn label(self) -> &'static str {
        match self {
            Phase::Signal => "signal",
            Phase::Status => "status",
            Phase::Traffic => "traffic",
            Phase::Plmn => "plmn",
            Phase::Device => "device",
            Phase::NetMode => "net-mode",
            Phase::Clients => "clients",
            Phase::Sms => "sms",
            Phase::Dns => "dns",
            Phase::Bands => "bands",
        }
    }
}

/// What the header needs to know about each phase. `Waiting` exists so a new
/// scan can be shown as "not read yet" instead of the previous scan's `Done`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhaseState {
    Waiting,
    Running,
    Done,
}

/// Announce a phase around the work that belongs to it. `Done` is reported even
/// when the read failed - the phase is finished either way.
pub fn step<T>(
    trace: &mut impl FnMut(Phase, PhaseState),
    phase: Phase,
    work: impl FnOnce() -> T,
) -> T {
    trace(phase, PhaseState::Running);
    let value = work();
    trace(phase, PhaseState::Done);
    value
}

/// Whether the firmware refused this read outright rather than failing transiently.
fn is_endpoint_refusal(e: &ApiError) -> bool {
    matches!(
        e,
        ApiError::Unsupported(_) | ApiError::Denied(_) | ApiError::Http(404)
    )
}

/// Record a missing capability so the panel names the gap instead of an unmeasured zero.
fn note_unsupported(seen: &mut Vec<String>, id: &str, e: &ApiError) {
    if is_endpoint_refusal(e) && !seen.iter().any(|s| s == id) {
        seen.push(id.to_string());
    }
}

/// Record whether the latest read of a kept document (a client list, the band
/// catalog, the month counter) answered. A refusal is already in
/// `unsupported`; any other failure marks it unread, so the kept copy is shown
/// as held and never read as a fresh observation.
fn note_unread(unread: &mut Vec<String>, id: &str, answered: bool) {
    unread.retain(|u| u != id);
    if !answered {
        unread.push(id.to_string());
    }
}

/// `collect` with no observer: the CLI and every existing call site.
pub fn collect(c: &mut HuaweiClient, ip: &str) -> Result<Snapshot, ApiError> {
    collect_traced(c, ip, &mut |_, _| {})
}

pub fn collect_traced(
    c: &mut HuaweiClient,
    ip: &str,
    trace: &mut impl FnMut(Phase, PhaseState),
) -> Result<Snapshot, ApiError> {
    let signal = parse::parse_signal(&step(trace, Phase::Signal, || c.get("device/signal"))?);
    let status =
        parse::parse_connection(&step(trace, Phase::Status, || c.get("monitoring/status"))?);
    let traffic = parse::parse_traffic(&step(trace, Phase::Traffic, || {
        c.get("monitoring/traffic-statistics")
    })?);
    let plmn = parse::parse_plmn(&step(trace, Phase::Plmn, || c.get("net/current-plmn"))?);
    let device = parse::parse_device(&step(trace, Phase::Device, || c.get("device/information"))?);
    let net_mode = parse::parse_net_mode(&step(trace, Phase::NetMode, || c.get("net/net-mode"))?);
    // Optional sensor: a firmware without it answers an error, which is not a
    // failed scan - the TEMP tile simply does not exist.
    let temperature = step(trace, Phase::Device, || c.get("device/temperature").ok())
        .and_then(|node| parse::parse_temperature(&node));
    // Optional extras: their absence must not fail the snapshot, but a refusal
    // is a fact about the firmware and is recorded so the panel can name the
    // gap instead of drawing an empty table that reads as "0 clients".
    let mut unsupported: Vec<String> = Vec::new();
    // The router's own month counter. Not every firmware has it: a refusal is
    // recorded like any other gap, and the UI then says "local ledger" instead
    // of drawing a zero. The cycle day is a second read, only worth making when
    // the counter answered at all.
    let quota = match step(trace, Phase::Traffic, || {
        c.get("monitoring/month_statistics")
    }) {
        Ok(node) => {
            let start = step(trace, Phase::Traffic, || {
                c.get("monitoring/start_date").ok()
            });
            let mut quota = parse::parse_quota(&node, start.as_ref());
            quota.read_at = crate::record::now_unix();
            Some(quota)
        }
        Err(e) => {
            note_unsupported(&mut unsupported, "quota", &e);
            None
        }
    };
    let mut unread = Vec::new();
    let (mut wifi_read_at, mut wired_read_at) = (0, 0);
    let clients = match step(trace, Phase::Clients, || c.get("wlan/host-list")) {
        Ok(node) => {
            wifi_read_at = crate::record::now_unix();
            parse::parse_clients(&node)
        }
        Err(e) => {
            note_unsupported(&mut unsupported, "clients", &e);
            note_unread(&mut unread, "clients", is_endpoint_refusal(&e));
            Vec::new()
        }
    };
    let (wired_hosts, known_hosts) = match step(trace, Phase::Clients, || c.get("lan/HostInfo")) {
        Ok(node) => {
            wired_read_at = crate::record::now_unix();
            (
                Some(parse::parse_wired_hosts(&node)),
                Some(parse::inactive_hosts(&node)),
            )
        }
        Err(e) => {
            note_unsupported(&mut unsupported, "wired", &e);
            note_unread(&mut unread, "wired", is_endpoint_refusal(&e));
            (None, None)
        }
    };
    let sms =
        step(trace, Phase::Sms, || c.get("sms/sms-count").ok()).map(|n| parse::parse_sms_count(&n));
    let dns = step(trace, Phase::Dns, || c.get("dhcp/settings").ok()).map(|n| parse::parse_dns(&n));
    // The same flag the web UI checks before drawing the DNS fields: without it the
    // panel must say the router has no such setting instead of showing a writable one.
    let dns = dns.map(|mut d| {
        d.editable = c.dhcp_dns_editable();
        d
    });

    let (supported_bands, all_bands_mask, network_bands_mask) =
        match step(trace, Phase::Bands, || c.get("net/net-mode-list")) {
            Ok(node) => {
                let catalog = bands::from_net_mode_list(&node);
                (
                    catalog
                        .defs
                        .iter()
                        .filter_map(|d| d.band.map(u32::from))
                        .collect(),
                    catalog.lte_all.map(bands::to_hex),
                    catalog.network_all.map(bands::to_hex),
                )
            }
            // One read has no previous catalog to keep, so the catalog is empty,
            // and a failure that is not a refusal names the gap as the staged
            // path does.
            Err(e) => {
                note_unread(&mut unread, "bands", is_endpoint_refusal(&e));
                (Vec::new(), None, None)
            }
        };

    let snap = Snapshot {
        generated_at: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
        router: ip.to_string(),
        signal,
        traffic,
        connection: status,
        plmn,
        device,
        net_mode,
        clients,
        sms,
        dns,
        temperature,
        supported_bands,
        all_bands_mask,
        network_bands_mask,
        unsupported,
        quota,
        wired_hosts,
        known_hosts,
        unread,
        wifi_read_at,
        wired_read_at,
    };
    // Best effort, and silent on purpose: a log that cannot be written must not
    // fail a `status` the user asked for. `ROUTWATCH_DISABLE_SIGNAL_LOG` is the
    // switch a script that reads every second needs.
    let at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    if std::env::var_os("ROUTWATCH_DISABLE_SIGNAL_LOG").is_none() {
        if let Some(path) = signal_history::path() {
            let _ = signal_history::record_if_due(&snap, at, &path);
        }
        // Inside the switch on purpose: a script that reads every second asked
        // for no background record of its reads, and the catalog is one.
        crate::cells::record_cell(&snap, at);
    }
    Ok(snap)
}

/// Read one tier into an existing snapshot.
///
/// The tier owns its endpoints and nothing else: the radio tier never writes a
/// client name, and the static tier never writes a signal value, so a run cannot
/// publish a half-updated group. The CLI keeps `collect_traced`, which reads
/// every endpoint in one pass; this is the path the TUI worker schedules.
///
/// `now` is the wall clock in unix seconds, passed in because the signal row must
/// carry the moment of the radio read, not the moment the frame was assembled:
/// a test asserts exactly that with a fixed value.
pub fn collect_tier(
    c: &mut HuaweiClient,
    snap: &mut Snapshot,
    tier: crate::worker::Tier,
    now: &dyn Fn() -> u64,
    trace: &mut impl FnMut(Phase, PhaseState),
) -> Result<(), ApiError> {
    use crate::worker::Tier;
    match tier {
        Tier::Radio => {
            let signal =
                parse::parse_signal(&step(trace, Phase::Signal, || c.get("device/signal"))?);
            // Stamped here, at the read that produced it. Taking it after the
            // whole frame is what made the logged minute drift behind the data.
            let at = now();
            let status = parse::parse_connection(&step(trace, Phase::Status, || {
                c.get("monitoring/status")
            })?);
            let traffic = parse::parse_traffic(&step(trace, Phase::Traffic, || {
                c.get("monitoring/traffic-statistics")
            })?);
            snap.signal = signal;
            snap.connection = status;
            snap.traffic = traffic;
            // One row a minute, written when the radio tier completes. A write
            // that only happened at the end of a full collect would stop the log
            // the moment the TUI took the tiered path.
            if std::env::var_os("ROUTWATCH_DISABLE_SIGNAL_LOG").is_none() {
                if let Some(path) = signal_history::path() {
                    let _ = signal_history::record_if_due(snap, at, &path);
                }
                // The switch covers both records: the minute row and the cell
                // catalog that same read would leave behind.
                crate::cells::record_cell(snap, at);
            }
        }
        tier => {
            for stage in 0..stage_count(tier) {
                collect_stage(c, snap, tier, stage, now, trace)?;
            }
        }
    }
    Ok(())
}

/// The stages a tier is read in. The radio tier is one read; a slow tier is
/// split so that each stage fits the slack a radio period leaves, and the
/// worker runs one stage per radio period instead of the whole tier at once.
pub fn stage_count(tier: crate::worker::Tier) -> usize {
    use crate::worker::Tier;
    match tier {
        Tier::Radio => 1,
        Tier::Clients => CLIENT_STAGES.len(),
        Tier::Static => DEVICE_STAGES.len(),
    }
}

/// The endpoints of each client stage, in the order they are read.
pub const CLIENT_STAGES: [&str; 2] = ["wlan/host-list", "lan/HostInfo"];

/// The endpoints of each device stage, in the order they are read.
pub const DEVICE_STAGES: [&str; 4] = [
    "net/current-plmn+device/information+net/net-mode",
    "device/temperature+monitoring/month_statistics+monitoring/start_date",
    "sms/sms-count+dhcp/settings+dhcp/feature-switch",
    "net/net-mode-list",
];

/// The endpoints `stage` of `tier` reads, as the timing log names them.
pub fn stage_name(tier: crate::worker::Tier, stage: usize) -> &'static str {
    use crate::worker::Tier;
    match tier {
        Tier::Radio => "device/signal+monitoring/status+monitoring/traffic-statistics",
        Tier::Clients => CLIENT_STAGES.get(stage).copied().unwrap_or(""),
        Tier::Static => DEVICE_STAGES.get(stage).copied().unwrap_or(""),
    }
}

/// What one stage read of the endpoints it owns.
///
/// A stage that kept its last value because a read failed is not an error: the
/// tier still lands, with the list marked unread. It is not a measurement either,
/// so its duration describes a failure and the scheduler must not learn a stage
/// length from it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StageRead {
    /// Every endpoint the stage owns answered, or refused and is named in
    /// `unsupported`.
    Answered,
    /// A read failed without a refusal and the stage kept the last value under
    /// this id.
    Held(&'static str),
}

/// One stage of a slow tier into `snap`. A stage writes only fields its tier
/// owns, so a caller that stages into a copy can merge the copy back with
/// [`merge_tier`] once every stage has answered.
pub fn collect_stage(
    c: &mut HuaweiClient,
    snap: &mut Snapshot,
    tier: crate::worker::Tier,
    stage: usize,
    now: &dyn Fn() -> u64,
    trace: &mut impl FnMut(Phase, PhaseState),
) -> Result<StageRead, ApiError> {
    use crate::worker::Tier;
    let mut read = StageRead::Answered;
    match (tier, stage) {
        (Tier::Radio, _) => {
            return collect_tier(c, snap, tier, now, trace).map(|()| StageRead::Answered)
        }
        (Tier::Clients, 0) => {
            match step(trace, Phase::Clients, || c.get("wlan/host-list")) {
                Ok(node) => {
                    snap.unsupported.retain(|id| id != "clients");
                    note_unread(&mut snap.unread, "clients", true);
                    snap.clients = parse::parse_clients(&node);
                    snap.wifi_read_at = now();
                }
                Err(e) if is_endpoint_refusal(&e) => {
                    note_unsupported(&mut snap.unsupported, "clients", &e);
                    note_unread(&mut snap.unread, "clients", true);
                    snap.clients = Vec::new();
                }
                // A busy or dropped read says nothing about who is connected:
                // the last list stays until a read answers, marked unread.
                Err(_) => {
                    note_unread(&mut snap.unread, "clients", false);
                    read = StageRead::Held("clients");
                }
            }
        }
        // The cable hosts, read after the Wi-Fi list as the one-shot collect
        // reads them.
        (Tier::Clients, _) => match step(trace, Phase::Clients, || c.get("lan/HostInfo")) {
            Ok(node) => {
                snap.unsupported.retain(|id| id != "wired");
                note_unread(&mut snap.unread, "wired", true);
                snap.wired_hosts = Some(parse::parse_wired_hosts(&node));
                snap.known_hosts = Some(parse::inactive_hosts(&node));
                snap.wired_read_at = now();
            }
            Err(e) if is_endpoint_refusal(&e) => {
                note_unsupported(&mut snap.unsupported, "wired", &e);
                note_unread(&mut snap.unread, "wired", true);
                snap.wired_hosts = None;
                snap.known_hosts = None;
            }
            // A failed read cannot replace a measured list with an unknown one.
            Err(_) => {
                note_unread(&mut snap.unread, "wired", false);
                read = StageRead::Held("wired");
            }
        },
        (Tier::Static, 0) => {
            snap.plmn = parse::parse_plmn(&step(trace, Phase::Plmn, || c.get("net/current-plmn"))?);
            snap.device =
                parse::parse_device(&step(trace, Phase::Device, || c.get("device/information"))?);
            snap.net_mode =
                parse::parse_net_mode(&step(trace, Phase::NetMode, || c.get("net/net-mode"))?);
        }
        (Tier::Static, 1) => {
            // Optional sensor: a firmware without it answers an error, which is
            // not a failed scan - the TEMP tile simply does not exist.
            snap.temperature = step(trace, Phase::Device, || c.get("device/temperature").ok())
                .and_then(|node| parse::parse_temperature(&node));
            // The router's own month counter, and the cycle day only when the
            // counter answered at all.
            match step(trace, Phase::Traffic, || {
                c.get("monitoring/month_statistics")
            }) {
                Ok(node) => {
                    snap.unsupported.retain(|id| id != "quota");
                    note_unread(&mut snap.unread, "quota", true);
                    let start = step(trace, Phase::Traffic, || {
                        c.get("monitoring/start_date").ok()
                    });
                    let mut quota = parse::parse_quota(&node, start.as_ref());
                    quota.read_at = now();
                    // A held quota keeps the last sound figure
                    // (`Quota::month_missing`).
                    if quota.month_missing && snap.quota.as_ref().is_some_and(|q| !q.month_missing)
                    {
                        read = StageRead::Held("quota");
                        note_unread(&mut snap.unread, "quota", false);
                    } else {
                        snap.quota = Some(quota);
                    }
                }
                Err(e) if is_endpoint_refusal(&e) => {
                    note_unsupported(&mut snap.unsupported, "quota", &e);
                    note_unread(&mut snap.unread, "quota", true);
                    snap.quota = None;
                }
                // A failed read keeps the last counter on screen: a held
                // figure says more than a blank row. It keeps its own
                // `read_at`, so the ledger records no new reading of it, and
                // it is named unread, so no budget reset stands on it.
                Err(_) => {
                    read = StageRead::Held("quota");
                    note_unread(&mut snap.unread, "quota", false);
                }
            }
        }
        (Tier::Static, 2) => {
            snap.sms = step(trace, Phase::Sms, || c.get("sms/sms-count").ok())
                .map(|n| parse::parse_sms_count(&n));
            // The same flag the web UI checks before drawing the DNS fields.
            snap.dns = step(trace, Phase::Dns, || c.get("dhcp/settings").ok())
                .map(|n| parse::parse_dns(&n))
                .map(|mut d| {
                    d.editable = c.dhcp_dns_editable();
                    d
                });
        }
        (Tier::Static, _) => match step(trace, Phase::Bands, || c.get("net/net-mode-list")) {
            Ok(node) => {
                let catalog = bands::from_net_mode_list(&node);
                note_unread(&mut snap.unread, "bands", true);
                snap.supported_bands = catalog
                    .defs
                    .iter()
                    .filter_map(|d| d.band.map(u32::from))
                    .collect();
                snap.all_bands_mask = catalog.lte_all.map(bands::to_hex);
                snap.network_bands_mask = catalog.network_all.map(bands::to_hex);
            }
            Err(e) if is_endpoint_refusal(&e) => {
                note_unread(&mut snap.unread, "bands", true);
                snap.supported_bands = Vec::new();
                snap.all_bands_mask = None;
                snap.network_bands_mask = None;
            }
            // A dropped read is not a firmware without bands: the last catalog
            // stays, marked unread. A band write cannot lean on it alone, since
            // every write is verified by reading the router back.
            Err(_) => {
                note_unread(&mut snap.unread, "bands", false);
                read = StageRead::Held("bands");
            }
        },
    }
    Ok(read)
}

/// The ids in `unsupported` and `unread` a tier answers for.
fn tier_ids(tier: crate::worker::Tier) -> &'static [&'static str] {
    use crate::worker::Tier;
    match tier {
        Tier::Radio => &[],
        Tier::Clients => &["clients", "wired"],
        Tier::Static => &["quota", "bands"],
    }
}

/// Copies the fields `tier` owns from a staged copy into `dst`, and only those:
/// the radio fields read since the copy was taken stay as `dst` has them, so a
/// finished slow tier lands whole and never rolls a newer radio read back.
pub fn merge_tier(dst: &mut Snapshot, staged: &Snapshot, tier: crate::worker::Tier) {
    use crate::worker::Tier;
    match tier {
        Tier::Radio => {
            dst.signal = staged.signal.clone();
            dst.connection = staged.connection.clone();
            dst.traffic = staged.traffic.clone();
        }
        Tier::Clients => {
            dst.clients = staged.clients.clone();
            dst.wired_hosts = staged.wired_hosts.clone();
            dst.known_hosts = staged.known_hosts.clone();
            dst.wifi_read_at = staged.wifi_read_at;
            dst.wired_read_at = staged.wired_read_at;
        }
        Tier::Static => {
            dst.plmn = staged.plmn.clone();
            dst.device = staged.device.clone();
            dst.net_mode = staged.net_mode.clone();
            dst.temperature = staged.temperature;
            dst.quota = staged.quota.clone();
            dst.sms = staged.sms.clone();
            dst.dns = staged.dns.clone();
            dst.supported_bands = staged.supported_bands.clone();
            dst.all_bands_mask = staged.all_bands_mask.clone();
            dst.network_bands_mask = staged.network_bands_mask.clone();
        }
    }
    let ids = tier_ids(tier);
    for (to, from) in [
        (&mut dst.unsupported, &staged.unsupported),
        (&mut dst.unread, &staged.unread),
    ] {
        to.retain(|id| !ids.contains(&id.as_str()));
        to.extend(from.iter().filter(|id| ids.contains(&id.as_str())).cloned());
    }
}

/// Lazily-fetched extras (opened by the SMS/Device tabs, the `R` key, or `sms`).
/// Kept out of the 2s poll: each of these costs a round trip the dashboard
/// does not need.
pub fn fetch_extras(c: &mut HuaweiClient) -> crate::model::DeviceExtras {
    let pin = c.pin_status().ok().map(|n| parse::parse_pin(&n));
    let mobile_data = c
        .mobile_data_switch()
        .ok()
        .map(|n| parse::parse_mobile_data(&n));
    let (sms_inbox, sms_error) = match c.sms_list(1) {
        Ok(n) => (parse::parse_sms_list(&n), None),
        Err(e) => (Vec::new(), Some(e.to_string())),
    };
    let wifi_radios = c.get_wifi_switch().map(|(r, _)| r).unwrap_or_default();
    let cell_lock = c
        .get("net/net-feature-switch")
        .ok()
        .and_then(|n| parse::parse_cell_lock(&n));
    crate::model::DeviceExtras {
        pin,
        mobile_data,
        sms_inbox,
        sms_error,
        wifi_radios,
        cell_lock,
    }
}

/// Write every probed endpoint's raw XML plus a parsed snapshot to one JSON file.
pub fn dump_to(
    c: &mut HuaweiClient,
    ip: &str,
    path: &std::path::Path,
    redact: bool,
    force: bool,
) -> Result<usize, ApiError> {
    let snap = collect(c, ip)?;
    let mut raw = serde_json::Map::new();
    for spec in crate::router::endpoints::PROBE {
        let value = match c.raw(spec.path) {
            // `--redact` keeps the shapes and drops the IMEI, serial, MACs and
            // network names; a dump is only shareable in this mode.
            Ok(body) => serde_json::Value::String(if redact {
                crate::scrub::scrub_xml(&body)
            } else {
                body
            }),
            Err(e) => serde_json::Value::String(format!("<error: {e}>")),
        };
        raw.insert(spec.path.to_string(), value);
    }
    let generated_at = snap.generated_at;
    let snapshot = if redact {
        crate::report::redacted(&snap)
    } else {
        snap
    };
    // The redacted snapshot carries the router's address as a stand-in; the
    // header repeats that stand-in rather than the address.
    let router = if redact {
        snapshot.router.clone()
    } else {
        ip.to_string()
    };
    let doc = serde_json::json!({
        "schema_version": 1,
        "generated_at": generated_at,
        "router": router,
        "snapshot": snapshot,
        "raw": raw,
    });
    let text = serde_json::to_string_pretty(&doc)
        .map_err(|e| ApiError::Config(format!("serialize dump: {e}")))?;
    crate::output::write_private(path, text.as_bytes(), force)
        .map_err(|e| ApiError::Config(format!("{}: {e}", path.display())))?;
    Ok(text.len())
}

#[derive(Debug, Clone, Serialize)]
pub struct Capability {
    pub id: String,
    pub state: String,
    pub reason: String,
    pub detail: String,
    pub next_check: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DoctorReport {
    pub schema_version: u32,
    pub scope: &'static str,
    pub platform: &'static str,
    pub router: Option<String>,
    pub capabilities: Vec<Capability>,
}

/// The failures `doctor --live` should exit non-zero on. Reachability, auth and
/// config are the promises every firmware must keep; a missing optional endpoint
/// is reported as degraded, not as a broken router.
pub fn first_core_failure(caps: &[Capability]) -> Option<&Capability> {
    caps.iter().find(|c| {
        c.state == "failed" && matches!(c.id.as_str(), "reachability" | "auth" | "config")
    })
}

fn cap(
    id: &str,
    state: &str,
    reason: &str,
    detail: impl Into<String>,
    next: Option<&str>,
) -> Capability {
    Capability {
        id: id.to_string(),
        state: state.to_string(),
        reason: reason.to_string(),
        detail: detail.into(),
        next_check: next.map(str::to_string),
    }
}

/// Is this helper on PATH? Distros disagree on package names, so routwatch
/// probes for the binary instead of assuming a distribution.
fn tool_present(name: &str) -> bool {
    std::env::var_os("PATH")
        .map(|paths| {
            std::env::split_paths(&paths).any(|dir| {
                let candidate = dir.join(name);
                candidate.is_file()
            })
        })
        .unwrap_or(false)
}

/// Optional helpers differ per distro and desktop: `iputils-ping` vs `iputils`,
/// `wl-clipboard` vs `xclip`/`xsel`, `libsecret-tools` for the keyring. Report
/// what this machine has instead of failing later with a silent no-op.
fn helpers_capability() -> Capability {
    let ping = tool_present("ping");
    let clipboard = ["wl-copy", "xclip", "xsel"]
        .into_iter()
        .find(|tool| tool_present(tool));
    let keyring = tool_present("secret-tool");
    let detail = format!(
        "ping {} · clipboard {} · keyring {}",
        if ping { "found" } else { "missing" },
        clipboard.unwrap_or("none"),
        if keyring {
            "secret-tool"
        } else {
            "env/config only"
        }
    );
    let ready = ping && clipboard.is_some();
    cap(
        "helpers",
        if ready { "ready" } else { "degraded" },
        if ready {
            "helpers_present"
        } else {
            "helpers_missing"
        },
        detail,
        if ready {
            None
        } else {
            Some(
                "install what is missing: iputils-ping (or iputils), wl-clipboard or xclip, libsecret-tools",
            )
        },
    )
}

/// Static checks never contact the router; `--live` adds reachability, auth and
/// the endpoint capability map (same shape as netwatch's doctor --json).
pub fn doctor(
    cfg: &Config,
    config_path: &str,
    live: bool,
    stdin_password: Option<&str>,
) -> DoctorReport {
    let mut caps = Vec::new();

    caps.push(cap(
        "config",
        "ready",
        "config_valid",
        format!("parsed {config_path}; mode 0600 enforced"),
        Some("routwatch --generate-config writes a fresh file"),
    ));

    // A theme name the build does not ship silently renders as `dark`; say so
    // here instead of leaving the user to wonder why the colours changed.
    let wanted = cfg.app.theme.trim();
    let resolved = crate::theme::by_name(wanted);
    if crate::theme::is_known(wanted) {
        caps.push(cap(
            "theme",
            "ready",
            "theme_valid",
            format!("theme {wanted:?} → {}", resolved.id),
            None,
        ));
    } else {
        caps.push(cap(
            "theme",
            "degraded",
            "theme_unknown",
            format!(
                "theme {wanted:?} is not built in; rendering as {:?}",
                resolved.id
            ),
            Some("routwatch --theme <dark|terminal|ocean|solarized|dracula|nord|sky|paper>"),
        ));
    }

    caps.push(helpers_capability());

    match crate::config::resolve_password(&cfg.router.password, stdin_password) {
        Ok((_, source)) => caps.push(cap(
            "credentials",
            "ready",
            "credentials_present",
            format!("source: {}", source.label()),
            None,
        )),
        Err(_) => caps.push(cap(
            "credentials",
            "failed",
            "no_credentials",
            format!("checked {}", crate::config::CREDENTIAL_SOURCES),
            Some("export ROUTWATCH_PASSWORD or run `secret-tool store --label=routwatch service routwatch`"),
        )),
    }

    if !live {
        caps.push(cap(
            "reachability",
            "not_checked",
            "static_scope",
            "router not contacted in static mode",
            Some("routwatch doctor --live"),
        ));
        return DoctorReport {
            schema_version: 1,
            scope: "static",
            platform: std::env::consts::OS,
            router: Some(cfg.router.ip.clone()),
            capabilities: caps,
        };
    }

    let mut client = HuaweiClient::new(&cfg.router.ip, cfg.app.timeout_ms);

    match client.root() {
        Ok(_) => caps.push(cap(
            "reachability",
            "ready",
            "http_answered",
            format!("http://{} answered", cfg.router.ip),
            None,
        )),
        Err(e) => {
            caps.push(cap(
                "reachability",
                "failed",
                e.class(),
                e.to_string(),
                Some("check the LAN path to the router; ping the configured IP"),
            ));
            return DoctorReport {
                schema_version: 1,
                scope: "live",
                platform: std::env::consts::OS,
                router: Some(cfg.router.ip.clone()),
                capabilities: caps,
            };
        }
    }

    let pass = crate::config::resolve_password(&cfg.router.password, stdin_password);
    match pass.and_then(|(p, _)| client.login(&cfg.router.username, &p)) {
        Ok(()) => caps.push(cap(
            "auth",
            "ready",
            "login_ok",
            format!("session established; client authed={}", client.is_authed()),
            None,
        )),
        Err(e) => {
            caps.push(cap(
                "auth",
                "failed",
                e.class(),
                e.to_string(),
                Some("credentials are never retried automatically; fix them and rerun"),
            ));
            return DoctorReport {
                schema_version: 1,
                scope: "live",
                platform: std::env::consts::OS,
                router: Some(cfg.router.ip.clone()),
                capabilities: caps,
            };
        }
    }

    let results = endpoints::probe_all(&mut client);
    let ready = results.iter().filter(|r| r.cap.state() == "ready").count();
    caps.push(cap(
        "endpoints",
        if ready == results.len() {
            "ready"
        } else {
            "degraded"
        },
        "capability_probe",
        format!("{ready}/{} endpoints answered", results.len()),
        Some("unsupported endpoints are marked per entry below"),
    ));
    for r in &results {
        caps.push(cap(
            r.path,
            r.cap.state(),
            &r.cap.reason(),
            r.cap
                .detail()
                .unwrap_or_else(|| format!("group: {}", r.group)),
            None,
        ));
    }

    match client.get("net/net-mode-list") {
        Ok(node) => {
            let catalog = bands::from_net_mode_list(&node);
            caps.push(cap(
                "bands",
                "ready",
                "device_band_list",
                format!(
                    "{} LTE bands, all-bands mask {}",
                    catalog.defs.len(),
                    catalog
                        .lte_all
                        .map(bands::to_hex)
                        .unwrap_or_else(|| "unknown".into())
                ),
                Some("routwatch bands --list shows the map the UI will use"),
            ));
        }
        Err(e) => caps.push(cap(
            "bands",
            "degraded",
            e.class(),
            format!("cannot read the device band list: {e}"),
            Some("fall back to a static band table"),
        )),
    }

    // The same audit `privacy` prints, on one line: a user reading `--live`
    // should not have to run a second command to learn who can reach the router.
    let audit = crate::privacy::Audit::collect(&mut client);
    caps.push(cap(
        "privacy",
        "reported",
        "read_only_audit",
        audit.summary(),
        Some("routwatch privacy prints every check beside its source endpoint"),
    ));

    client.logout();

    DoctorReport {
        schema_version: 1,
        scope: "live",
        platform: std::env::consts::OS,
        router: Some(cfg.router.ip.clone()),
        capabilities: caps,
    }
}

// ---------------------------------------------------------------- status output

/// Waybar's custom-module contract: exactly these four keys.
#[derive(Debug, Clone, Serialize)]
pub struct WaybarStatus {
    pub text: String,
    pub tooltip: String,
    pub class: String,
    pub percentage: u8,
}

/// Bars glyph for a reading, using the same 3GPP edges as the TUI.
fn bars_glyph(rsrp: f32) -> &'static str {
    if rsrp >= -80.0 {
        "▇"
    } else if rsrp >= -90.0 {
        "▆"
    } else if rsrp >= -100.0 {
        "▄"
    } else if rsrp >= -110.0 {
        "▂"
    } else {
        "▁"
    }
}

/// RSRP mapped onto 0..100 over the physical domain (-140..-44 dBm).
pub fn rsrp_percent(rsrp: f32) -> u8 {
    let span = -44.0 - -140.0;
    (((rsrp - -140.0) / span) * 100.0).clamp(0.0, 100.0).round() as u8
}

/// Quality class shared by the bar and the TUI.
pub fn quality_class(rsrp: f32) -> &'static str {
    if rsrp >= -80.0 {
        "good"
    } else if rsrp >= -100.0 {
        "fair"
    } else {
        "poor"
    }
}

/// The tooltip's byte label. It divides by 1024 and keeps the decimal unit
/// words the tooltip has always printed: a script that reads the tooltip sees
/// the same text, and the unit wording outside the TUI is the owner's call.
fn waybar_bytes(v: u64) -> String {
    const K: f64 = 1024.0;
    let f = v as f64;
    if f >= K * K * K * K {
        format!("{:.2} TB", f / (K * K * K * K))
    } else if f >= K * K * K {
        format!("{:.2} GB", f / (K * K * K))
    } else if f >= K * K {
        format!("{:.1} MB", f / (K * K))
    } else if f >= K {
        format!("{:.0} KB", f / K)
    } else {
        format!("{v} B")
    }
}

/// Build the Waybar payload. `None` (or a network failure) yields class
/// "offline" with a readable tooltip rather than an empty string.
pub fn status_waybar(snap: Option<&Snapshot>, err: Option<&str>) -> WaybarStatus {
    let Some(s) = snap else {
        return WaybarStatus {
            text: "no link".into(),
            tooltip: format!(
                "routwatch · offline\n{}",
                err.unwrap_or("router unreachable")
            ),
            class: "offline".into(),
            percentage: 0,
        };
    };
    let nr = s.signal.nr.as_ref();
    // Prefer the 5G reading when the link is actually carrying NR data.
    let rsrp = match (nr.and_then(|n| n.rsrp_dbm), s.connection.endc) {
        (Some(v), true) => Some(v),
        _ => s.signal.rsrp_dbm,
    };
    let net = if s.connection.endc && rsrp.is_some() && nr.is_some() {
        "5G"
    } else if s.connection.net_type.contains("NR") {
        "NR"
    } else {
        "LTE"
    };
    let Some(rsrp) = rsrp else {
        return WaybarStatus {
            text: format!("{net}  - "),
            tooltip: "routwatch · this firmware reports no RSRP".into(),
            class: "unknown".into(),
            percentage: 0,
        };
    };

    let text = format!("{net} {} {rsrp:.0}dBm", bars_glyph(rsrp));
    let band = s.signal.band.clone().unwrap_or_else(|| "-".into());
    let mut tooltip = vec![
        format!("{} ({})", s.plmn.name, s.plmn.numeric),
        format!(
            "{} · ENDC {} · {} bars",
            s.connection.net_type,
            if s.connection.endc { "on" } else { "off" },
            if s.connection.endc {
                s.connection.nr_bars
            } else {
                s.connection.signal_bars
            }
        ),
    ];
    if let Some(n) = nr {
        if n.rsrp_dbm.is_some() {
            tooltip.push(format!(
                "NR  RSRP {:.0} dBm · RSRQ {} dB · SINR {} dB",
                n.rsrp_dbm.unwrap_or(0.0),
                n.rsrq_db
                    .map(|v| format!("{v:.0}"))
                    .unwrap_or_else(|| "-".into()),
                n.sinr_db
                    .map(|v| format!("{v:.0}"))
                    .unwrap_or_else(|| "-".into()),
            ));
        }
    }
    tooltip.push(format!(
        "LTE RSRP {} dBm · RSRQ {} dB · SINR {} dB",
        // A field the firmware did not answer is a dash, the same way RSRQ and
        // SINR already print: 0 dBm is a real and very good reading.
        s.signal
            .rsrp_dbm
            .map(|v| format!("{v:.0}"))
            .unwrap_or_else(|| "-".into()),
        s.signal
            .rsrq_db
            .map(|v| format!("{v:.0}"))
            .unwrap_or_else(|| "-".into()),
        s.signal
            .sinr_db
            .map(|v| format!("{v:.0}"))
            .unwrap_or_else(|| "-".into()),
    ));
    tooltip.push(format!(
        "{band} · {} MHz · PCI {}",
        s.signal
            .dl_mhz
            .map(|v| v.to_string())
            .unwrap_or_else(|| "-".into()),
        s.signal
            .pci
            .map(|v| v.to_string())
            .unwrap_or_else(|| "-".into())
    ));
    tooltip.push(format!(
        "↓ {} · ↑ {}",
        crate::ui::widgets::rate_text(s.traffic.dl_rate_bytes, s.traffic.dl_rate_missing),
        crate::ui::widgets::rate_text(s.traffic.ul_rate_bytes, s.traffic.ul_rate_missing)
    ));
    tooltip.push(format!(
        "session ↓ {} · ↑ {}",
        if s.traffic.session_missing {
            "n/a".into()
        } else {
            waybar_bytes(s.traffic.session_dl_bytes)
        },
        if s.traffic.session_missing {
            "n/a".into()
        } else {
            waybar_bytes(s.traffic.session_ul_bytes)
        }
    ));
    tooltip.push(format!(
        "{} clients · mode {}",
        s.wifi_count_text(),
        s.net_mode
            .network_mode
            .clone()
            .unwrap_or_else(|| "-".into())
    ));

    WaybarStatus {
        text,
        tooltip: tooltip.join("\n"),
        class: quality_class(rsrp).into(),
        percentage: rsrp_percent(rsrp),
    }
}

/// Compact one-line JSON for scripts: stable keys, no ANSI, no secrets.
pub fn status_json(s: &Snapshot) -> serde_json::Value {
    let nr = s.signal.nr.as_ref();
    serde_json::json!({
        "router": s.router,
        "operator": s.plmn.name,
        "operator_numeric": s.plmn.numeric,
        "net_type": s.connection.net_type,
        "endc": s.connection.endc,
        "nr_bars": s.connection.nr_bars,
        "rsrp_dbm": s.signal.rsrp_dbm,
        "rsrq_db": s.signal.rsrq_db,
        "sinr_db": s.signal.sinr_db,
        "rssi_dbm": s.signal.rssi_dbm,
        "nr_rsrp_dbm": nr.and_then(|n| n.rsrp_dbm),
        "nr_sinr_db": nr.and_then(|n| n.sinr_db),
        "nr_band": nr.and_then(|n| n.band.clone()),
        "band": s.signal.band,
        "dl_mhz": s.signal.dl_mhz,
        "pci": s.signal.pci,
        // A missing rate keeps the numeric 0 for existing consumers and says
        // so in its own flag; each direction stands alone.
        "dl_bps": if s.traffic.dl_rate_missing { 0 } else { s.traffic.dl_rate_bytes.saturating_mul(8) },
        "ul_bps": if s.traffic.ul_rate_missing { 0 } else { s.traffic.ul_rate_bytes.saturating_mul(8) },
        "dl_rate_missing": s.traffic.dl_rate_missing,
        "ul_rate_missing": s.traffic.ul_rate_missing,
        "session_dl_bytes": s.traffic.session_dl_bytes,
        "session_ul_bytes": s.traffic.session_ul_bytes,
        "clients": s.clients.len(),
        "clients_known": !s.unsupported.iter().any(|u| u == "clients"),
        "wifi_clients_missing": s.client_source("clients") == crate::model::ClientSource::Missing,
        "lan_clients_missing": s.client_source("wired") == crate::model::ClientSource::Missing,
        "clients_source": s.clients_source(),
        "net_mode": s.net_mode.network_mode,
        "dns_primary": s.dns.as_ref().and_then(|d| d.primary.clone()),
        // Null on a firmware that refuses the month counters; an object when it
        // answers them. Traffic totals, safe in a redacted report.
        "quota": s.quota,
        "generated_at": s.generated_at,
    })
}

#[cfg(test)]
mod status_tests {
    use super::*;

    fn snap_with(rsrp: Option<f32>, endc: bool, nr_rsrp: Option<f32>) -> Snapshot {
        let mut s = Snapshot::default();
        s.signal.rsrp_dbm = rsrp;
        s.signal.band = Some("B1".into());
        s.signal.pci = Some(481);
        s.connection.net_type = "LTE".into();
        s.connection.endc = endc;
        s.connection.nr_bars = 2;
        s.plmn.name = "Test Net".into();
        s.plmn.numeric = "00101".into();
        if let Some(v) = nr_rsrp {
            s.signal.nr = Some(crate::model::Nr {
                rsrp_dbm: Some(v),
                rsrq_db: Some(-12.0),
                sinr_db: Some(4.0),
                band: Some("N41".into()),
                ..Default::default()
            });
        }
        s
    }

    #[test]
    fn waybar_payload_matches_the_documented_shape() {
        let s = snap_with(Some(-96.0), false, None);
        let w = status_waybar(Some(&s), None);
        assert!(w.text.starts_with("LTE ▄"), "{}", w.text);
        assert_eq!(w.class, "fair");
        assert_eq!(w.percentage, rsrp_percent(-96.0));
        assert!((0..=100).contains(&w.percentage));
        assert!(w.tooltip.contains("Test Net") && w.tooltip.contains("B1"));
        assert!(w.text.chars().count() <= 24, "bar text must stay short");
        let json = serde_json::to_value(&w).unwrap();
        let keys: Vec<&str> = json
            .as_object()
            .unwrap()
            .keys()
            .map(|k| k.as_str())
            .collect();
        assert_eq!(
            keys.len(),
            4,
            "exactly text/tooltip/class/percentage: {keys:?}"
        );
    }

    #[test]
    fn waybar_tooltip_keeps_its_unit_words() {
        assert_eq!(waybar_bytes(1024 * 1024 * 1024), "1.00 GB");
        assert_eq!(waybar_bytes(1024 * 1024), "1.0 MB");
        assert_eq!(waybar_bytes(1024), "1 KB");
        assert_eq!(waybar_bytes(1024 * 1024 * 1024 * 1024), "1.00 TB");
        let mut s = snap_with(Some(-96.0), false, None);
        s.traffic.session_dl_bytes = 3 * 1024 * 1024 * 1024;
        let w = status_waybar(Some(&s), None);
        assert!(w.tooltip.contains("3.00 GB"), "{}", w.tooltip);
        assert!(!w.tooltip.contains("GiB"), "{}", w.tooltip);
    }

    /// A session counter the read did not carry prints `n/a` in the tooltip,
    /// and the JSON keeps its numeric 0 with the key set unchanged.
    #[test]
    fn a_missing_session_counter_is_not_zero_used() {
        let mut s = snap_with(Some(-96.0), false, None);
        s.traffic.session_missing = true;
        let w = status_waybar(Some(&s), None);
        assert!(w.tooltip.contains("session ↓ n/a · ↑ n/a"), "{}", w.tooltip);
        let v = status_json(&s);
        assert_eq!(v["session_dl_bytes"], 0);
        assert!(
            v.get("session_missing").is_none(),
            "no new key in status --json"
        );
    }

    #[test]
    fn waybar_prefers_nr_when_endc_carries_it() {
        let s = snap_with(Some(-96.0), true, Some(-115.0));
        let w = status_waybar(Some(&s), None);
        assert!(w.text.starts_with("5G"), "{}", w.text);
        assert_eq!(w.class, "poor");
        assert!(w.tooltip.contains("NR  RSRP -115"));
    }

    #[test]
    fn a_live_link_without_rsrp_is_unknown_not_offline() {
        let s = snap_with(None, false, None);
        let w = status_waybar(Some(&s), None);
        assert_eq!(
            w.class, "unknown",
            "a live link without RSRP is not offline"
        );
        assert_eq!(w.percentage, 0);
    }

    /// The waybar plots the 5G reading when ENDC carries one, and the tooltip
    /// still prints the LTE row: a field the firmware did not answer is a dash,
    /// never 0 dBm.
    #[test]
    fn a_tooltip_without_the_lte_rsrp_shows_a_dash() {
        let s = snap_with(None, true, Some(-115.0));
        let w = status_waybar(Some(&s), None);
        assert!(
            w.tooltip.contains("LTE RSRP - dBm"),
            "an absent LTE RSRP printed as a number: {}",
            w.tooltip
        );
        assert!(w.tooltip.contains("NR  RSRP -115"), "{}", w.tooltip);
    }

    #[test]
    fn status_rates_are_bits_per_second() {
        let mut s = snap_with(Some(-96.0), false, None);
        s.traffic.dl_rate_bytes = 1_000;
        s.traffic.ul_rate_bytes = 250;
        let v = status_json(&s);
        assert_eq!(v["dl_bps"], 8_000);
        assert_eq!(v["ul_bps"], 2_000);
        assert_eq!(v["dl_rate_missing"], false);
        assert_eq!(v["ul_rate_missing"], false);
    }

    #[test]
    fn status_rate_flags_keep_each_direction_apart() {
        // (dl bytes, dl missing, ul bytes, ul missing) -> (dl_bps, ul_bps)
        let cases = [
            ((1_000, false, 250, false), (8_000, 2_000)),
            ((0, false, 0, false), (0, 0)),
            ((0, true, 250, false), (0, 2_000)),
            ((1_000, false, 0, true), (8_000, 0)),
            ((0, true, 0, true), (0, 0)),
        ];
        for ((dl, dm, ul, um), (dl_bps, ul_bps)) in cases {
            let mut s = snap_with(Some(-96.0), false, None);
            s.traffic.dl_rate_bytes = dl;
            s.traffic.dl_rate_missing = dm;
            s.traffic.ul_rate_bytes = ul;
            s.traffic.ul_rate_missing = um;
            let v = status_json(&s);
            assert_eq!(v["dl_bps"], dl_bps);
            assert_eq!(v["ul_bps"], ul_bps);
            assert_eq!(v["dl_rate_missing"], dm, "the flag is always emitted");
            assert_eq!(v["ul_rate_missing"], um, "the flag is always emitted");
            let tip = status_waybar(Some(&s), None).tooltip;
            assert_eq!(tip.contains("↓ n/a"), dm, "{tip}");
            assert_eq!(tip.contains("↑ n/a"), um, "{tip}");
            assert!(!tip.contains("NaN"), "{tip}");
        }
    }

    #[test]
    fn clients_known_is_false_when_the_firmware_refused_the_list() {
        let mut s = snap_with(Some(-96.0), false, None);
        assert_eq!(status_json(&s)["clients_known"], true);
        s.unsupported = vec!["clients".into()];
        let v = status_json(&s);
        assert_eq!(v["clients_known"], false);
        assert_eq!(v["clients"], 0);
    }

    #[test]
    fn offline_is_a_class_not_an_empty_string() {
        let w = status_waybar(None, Some("network: timed out"));
        assert_eq!(w.class, "offline");
        assert_eq!(w.percentage, 0);
        assert!(w.tooltip.contains("timed out"));
        assert!(!w.text.is_empty());
    }

    #[test]
    fn percentage_spans_the_whole_domain() {
        assert_eq!(rsrp_percent(-140.0), 0);
        assert_eq!(rsrp_percent(-44.0), 100);
        assert_eq!(rsrp_percent(-92.0), 50);
        assert_eq!(rsrp_percent(-200.0), 0, "clamped below the domain");
        assert_eq!(rsrp_percent(0.0), 100, "clamped above the domain");
    }

    #[test]
    fn status_json_is_flat_and_secret_free() {
        let s = snap_with(Some(-96.0), false, None);
        let v = status_json(&s);
        assert_eq!(v["band"], "B1");
        assert_eq!(v["operator"], "Test Net");
        assert!(v["rsrp_dbm"].is_number());
        let text = serde_json::to_string(&v).unwrap();
        for banned in ["password", "cookie", "SessionID", "sid"] {
            assert!(
                !text.to_lowercase().contains(&banned.to_lowercase()),
                "{banned} must never appear"
            );
        }
        assert!(!text.contains('\n'), "status --json is one line");
    }

    #[derive(Clone, Copy, Debug)]
    enum List {
        Read,
        Empty,
        Failed,
        Held,
        Refused,
    }

    /// A frame whose Wi-Fi and cable lists stand as named, the way
    /// `collect_traced` and `collect_stage` leave them.
    fn with_lists(wifi: List, lan: List) -> Snapshot {
        let mut s = snap_with(Some(-96.0), false, None);
        s.clients = match wifi {
            List::Read | List::Held => vec![crate::model::Client::default(); 2],
            _ => Vec::new(),
        };
        s.wired_hosts = match lan {
            List::Read | List::Held => Some(vec![crate::model::WiredHost::default(); 3]),
            List::Empty => Some(Vec::new()),
            List::Failed | List::Refused => None,
        };
        for (id, l) in [("clients", wifi), ("wired", lan)] {
            match l {
                List::Failed | List::Held => s.unread.push(id.into()),
                List::Refused => s.unsupported.push(id.into()),
                _ => {}
            }
        }
        s
    }

    /// Every Wi-Fi x cable combination: the JSON keeps `clients` and
    /// `clients_known` as they were, `wifi_clients_missing` and
    /// `lan_clients_missing` name a failed list, and no
    /// human surface shows a failed list as a confirmed zero while a read
    /// empty list stays 0.
    #[test]
    fn every_client_source_combination_is_named() {
        use List::*;
        let all = [Read, Empty, Failed, Held, Refused];
        for wifi in all {
            for lan in all {
                let s = with_lists(wifi, lan);
                let v = status_json(&s);
                let tag = format!("{wifi:?} x {lan:?}");
                assert_eq!(v["clients"], s.clients.len(), "{tag}");
                assert_eq!(v["clients_known"], !matches!(wifi, Refused), "{tag}");
                assert_eq!(
                    v["wifi_clients_missing"],
                    matches!(wifi, Failed | Held),
                    "{tag}"
                );
                assert_eq!(
                    v["lan_clients_missing"],
                    matches!(lan, Failed | Held),
                    "{tag}"
                );
                // Rows Wi-Fi Read, Empty, Failed, Held, Refused; columns the
                // cable list in the same order.
                const SOURCE: [[&str; 5]; 5] = [
                    ["complete", "complete", "partial", "partial", "complete"],
                    ["complete", "complete", "partial", "partial", "complete"],
                    ["partial", "partial", "missing", "missing", "missing"],
                    ["partial", "partial", "missing", "missing", "missing"],
                    ["complete", "complete", "missing", "missing", "unsupported"],
                ];
                let ix = |l: List| l as usize;
                assert_eq!(v["clients_source"], SOURCE[ix(wifi)][ix(lan)], "{tag}");

                let words = s.wifi_count_text();
                let want_words = match wifi {
                    Read => "2",
                    Empty => "0",
                    Failed | Refused => "n/a",
                    Held => "2 held",
                };
                assert_eq!(words, want_words, "{tag}");
                let tip = status_waybar(Some(&s), None).tooltip;
                assert!(
                    tip.contains(&format!("{want_words} clients")),
                    "{tag}: {tip}"
                );

                let report = crate::report::markdown(&s, 0, crate::report::Redaction::redacted());
                assert!(
                    report.contains(&format!("- clients: {want_words}\n")),
                    "{tag}: {report}"
                );
                let wired_line = match lan {
                    Read => Some("- wired: 3\n"),
                    Empty => Some("- wired: 0\n"),
                    Failed => Some("- wired: n/a"),
                    Held => Some("- wired: 3 held"),
                    Refused => None,
                };
                match wired_line {
                    Some(line) => assert!(report.contains(line), "{tag}: {report}"),
                    None => assert!(!report.contains("- wired:"), "{tag}: {report}"),
                }
            }
        }
    }

    /// The top-level key set is the public contract a status bar parses.
    #[test]
    fn status_json_keeps_its_key_set() {
        let v = status_json(&Snapshot::default());
        let mut keys: Vec<&str> = v.as_object().unwrap().keys().map(|k| k.as_str()).collect();
        keys.sort_unstable();
        let mut want = vec![
            "band",
            "clients",
            "clients_known",
            "clients_source",
            "dl_bps",
            "dl_mhz",
            "dl_rate_missing",
            "dns_primary",
            "endc",
            "generated_at",
            "net_mode",
            "net_type",
            "nr_band",
            "nr_bars",
            "nr_rsrp_dbm",
            "nr_sinr_db",
            "operator",
            "operator_numeric",
            "pci",
            "quota",
            "router",
            "rsrp_dbm",
            "rsrq_db",
            "rssi_dbm",
            "session_dl_bytes",
            "session_ul_bytes",
            "sinr_db",
            "ul_bps",
            "ul_rate_missing",
            "wifi_clients_missing",
            "lan_clients_missing",
        ];
        want.sort_unstable();
        assert_eq!(keys, want);
    }

    #[test]
    fn status_json_says_whether_the_month_counter_was_read() {
        let mut s = snap_with(None, false, None);
        assert!(status_json(&s)["quota"].is_null(), "no counter, no object");
        s.quota = Some(crate::model::Quota {
            month_dl_bytes: 4_000,
            month_ul_bytes: 1_000,
            start_day: 1,
            ..Default::default()
        });
        let v = status_json(&s);
        assert_eq!(v["quota"]["month_dl_bytes"], 4_000);
        assert_eq!(v["quota"]["start_day"], 1);
    }
}

#[cfg(test)]
mod doctor_tests {
    use super::*;

    fn capability<'a>(report: &'a DoctorReport, id: &str) -> &'a Capability {
        report
            .capabilities
            .iter()
            .find(|c| c.id == id)
            .unwrap_or_else(|| panic!("no {id} capability"))
    }

    /// A refused read is recorded, a transport failure is not: a firmware that
    /// says "no such endpoint" is a fact, a dropped packet is not.
    #[test]
    fn a_refusal_is_recorded_and_a_network_error_is_not() {
        let mut seen = Vec::new();
        note_unsupported(&mut seen, "clients", &ApiError::Unsupported(125002));
        note_unsupported(&mut seen, "clients", &ApiError::Denied(100003));
        note_unsupported(&mut seen, "clients", &ApiError::Http(404));
        note_unsupported(&mut seen, "clients", &ApiError::Http(404));
        note_unsupported(&mut seen, "clients", &ApiError::Network("reset".into()));
        for error in [
            ApiError::Invalid(125002),
            ApiError::Busy(100004),
            ApiError::Parse("malformed".into()),
            ApiError::Http(500),
        ] {
            note_unsupported(&mut seen, "wired", &error);
        }
        assert_eq!(seen, vec!["clients".to_string()], "duplicates or noise");
    }

    /// The key is omitted when nothing was refused, so `--json` is unchanged for
    /// a firmware that answers everything.
    #[test]
    fn an_empty_unsupported_list_is_not_serialized() {
        let quiet = Snapshot::default();
        let json = serde_json::to_string(&quiet).expect("serialize");
        assert!(!json.contains("unsupported"), "{json}");

        let refusing = Snapshot {
            unsupported: vec!["clients".into()],
            quota: None,
            ..Snapshot::default()
        };
        let json = serde_json::to_string(&refusing).expect("serialize");
        assert!(json.contains("\"unsupported\":[\"clients\"]"), "{json}");
    }

    /// The bug this guards: `doctor --password-stdin` reported `no_credentials`
    /// while the piped password sat unread, because the diagnostic had its own
    /// private idea of the credential ladder.
    #[test]
    fn doctor_credits_the_stdin_password_instead_of_denying_it() {
        let cfg = Config::default();
        let report = doctor(&cfg, "/tmp/absent/config.toml", false, Some("from-stdin"));
        let cred = capability(&report, "credentials");
        assert_eq!(cred.state, "ready", "detail was {:?}", cred.detail);
        assert_eq!(cred.detail, "source: --password-stdin");
    }

    /// No password anywhere must still be reported as a failure, not as a pass.
    #[test]
    fn doctor_still_fails_when_the_ladder_is_empty() {
        if std::env::var("ROUTWATCH_PASSWORD").is_ok() {
            return; // the environment supplies a rung; nothing to prove here
        }
        let cfg = Config::default();
        let report = doctor(&cfg, "/tmp/absent/config.toml", false, None);
        let cred = capability(&report, "credentials");
        assert_eq!(cred.state, "failed");
        assert_eq!(
            cred.detail,
            format!("checked {}", crate::config::CREDENTIAL_SOURCES)
        );
    }

    /// A healthy mock that simply lacks optional endpoints must not fail the
    /// doctor: a 404 is "not served", not "broken router".
    #[test]
    fn a_live_doctor_on_a_healthy_mock_has_no_core_failure() {
        let _home = crate::test_env::isolate_data_home("doctor-core");
        let mock = crate::mock_cpe::MockCpe::start(crate::mock_cpe::Profile::H122373);
        let mut cfg = Config::default();
        cfg.router.ip = mock.addr().to_string();
        cfg.router.password = "pw".into();
        let report = doctor(&cfg, "/tmp/absent/config.toml", true, Some("pw"));
        let quota = capability(&report, "monitoring/month_statistics");
        assert_eq!(quota.state, "unsupported", "detail {:?}", quota.detail);
        assert!(
            first_core_failure(&report.capabilities).is_none(),
            "an optional 404 must not fail the exit code: {:?}",
            report
                .capabilities
                .iter()
                .filter(|c| c.state == "failed")
                .map(|c| (&c.id, &c.detail))
                .collect::<Vec<_>>()
        );
    }

    /// The privacy line is a live-mode fact: it names the refusal and the DNS
    /// server the firmware reports, in one row of the doctor table.
    #[test]
    fn doctor_text_names_the_privacy_line() {
        let _home = crate::test_env::isolate_data_home("doctor-text");
        let mock = crate::mock_cpe::MockCpe::start(crate::mock_cpe::Profile::H122373);
        let mut cfg = Config::default();
        cfg.router.ip = mock.addr().to_string();
        cfg.router.password = "pw".into();
        let report = doctor(&cfg, "/tmp/absent/config.toml", true, Some("pw"));
        let privacy = capability(&report, "privacy");
        assert_eq!(privacy.state, "reported", "detail {:?}", privacy.detail);
        assert!(
            privacy.detail.contains("tr069 not exposed"),
            "detail was {:?}",
            privacy.detail
        );
        assert!(
            privacy.detail.contains("dns 203.0.113.1"),
            "the DNS server must be named: {:?}",
            privacy.detail
        );
    }

    /// The flag the web UI checks before drawing the DNS fields has to reach the
    /// snapshot, because the panels and the confirm modal both read it from there.
    #[test]
    fn a_firmware_without_the_dns_row_reaches_the_snapshot() {
        let _home = crate::test_env::isolate_data_home("collect-dns-off");
        let mock = crate::mock_cpe::MockCpe::start(crate::mock_cpe::Profile::DhcpNoDns);
        let mut c = HuaweiClient::new(mock.addr(), 2000);
        c.login("admin", "demo").expect("mock login");
        let snap = collect_traced(&mut c, "127.0.0.1", &mut |_, _| {}).expect("collect");
        assert_eq!(
            snap.dns.as_ref().and_then(|d| d.editable),
            Some(false),
            "a hidden DNS row must be visible in the snapshot"
        );
    }

    /// And a firmware that does expose the row must not be reported as blocked: a
    /// refusal that fires on every device would be the same bug facing the other way.
    #[test]
    fn a_firmware_with_the_dns_row_is_not_marked_uneditable() {
        let _home = crate::test_env::isolate_data_home("collect-dns-on");
        let mock = crate::mock_cpe::MockCpe::start(crate::mock_cpe::Profile::DhcpWithDns);
        let mut c = HuaweiClient::new(mock.addr(), 2000);
        c.login("admin", "demo").expect("mock login");
        let snap = collect_traced(&mut c, "127.0.0.1", &mut |_, _| {}).expect("collect");
        assert_eq!(
            snap.dns.as_ref().and_then(|d| d.editable),
            Some(true),
            "a router with the DNS row must stay writable"
        );
    }
}

#[cfg(test)]
mod phase_tests {
    use super::*;

    #[test]
    fn a_snapshot_without_a_sensor_omits_the_temperature_key() {
        let cold = Snapshot::default();
        let json = serde_json::to_string(&cold).expect("serialize");
        assert!(
            !json.contains("temperature"),
            "absent temperature must not be serialized: {json}"
        );

        let warm = Snapshot {
            temperature: Some(41.0),
            quota: None,
            ..Snapshot::default()
        };
        let json = serde_json::to_string(&warm).expect("serialize");
        assert!(json.contains("\"temperature\":41.0"), "{json}");
    }

    #[test]
    fn a_phase_is_running_before_the_work_and_done_after_it() {
        let mut seen = Vec::new();
        let mut trace = |p: Phase, s: PhaseState| seen.push((p, s));
        let value = step(&mut trace, Phase::Signal, || 7);
        assert_eq!(value, 7);
        assert_eq!(
            seen,
            vec![
                (Phase::Signal, PhaseState::Running),
                (Phase::Signal, PhaseState::Done)
            ]
        );
    }

    #[test]
    fn a_finished_phase_is_reported_even_when_the_work_fails() {
        let mut seen = Vec::new();
        let mut trace = |p: Phase, s: PhaseState| seen.push((p, s));
        let failed: Result<(), &str> = step(&mut trace, Phase::Device, || Err("boom"));
        assert!(failed.is_err());
        assert_eq!(seen.last(), Some(&(Phase::Device, PhaseState::Done)));
    }

    #[test]
    fn the_phase_order_matches_the_endpoints_we_call() {
        let labels: Vec<&str> = Phase::ALL.iter().map(|p| p.label()).collect();
        assert_eq!(
            labels,
            vec![
                "signal", "status", "traffic", "plmn", "device", "net-mode", "clients", "sms",
                "dns", "bands"
            ]
        );
        for (i, phase) in Phase::ALL.iter().enumerate() {
            assert_eq!(phase.index(), i, "{phase:?} is out of order");
        }
    }
}

#[cfg(test)]
mod stage_read_tests {
    use super::*;
    use crate::mock_cpe::{MockCpe, Profile};
    use crate::worker::Tier;

    const BUSY: &str = "<error><code>100004</code><message></message></error>";
    const REFUSED: &str = "<error><code>100003</code><message></message></error>";
    /// Two LTE bands and the "All bands" rows, in the firmware's shape.
    const CATALOG: &str = "<response><BandList><Band><Name>All bands</Name><Value>3fffffff</Value></Band></BandList><LTEBandList><LTEBand><Name>LTE BC1/LTE BC3</Name><Value>5</Value></LTEBand><LTEBand><Name>All bands</Name><Value>7fffffffffffffff</Value></LTEBand></LTEBandList></response>";

    fn signed_in(profile: Profile) -> (MockCpe, HuaweiClient) {
        let mock = MockCpe::start(profile);
        let mut c = HuaweiClient::new(mock.addr(), 2000);
        c.login("admin", "demo").expect("mock login");
        (mock, c)
    }

    fn stage(
        c: &mut HuaweiClient,
        snap: &mut Snapshot,
        tier: Tier,
        n: usize,
        at: u64,
    ) -> Result<StageRead, ApiError> {
        collect_stage(c, snap, tier, n, &|| at, &mut |_, _| {})
    }

    #[test]
    fn a_dropped_list_is_held_and_keeps_its_read_time() {
        let _home = crate::test_env::isolate_data_home("stage-wifi-drop");
        let (_m, mut c) = signed_in(Profile::HostListReadError(0, ""));
        let mut snap = Snapshot {
            wifi_read_at: 900,
            ..Default::default()
        };
        assert_eq!(
            stage(&mut c, &mut snap, Tier::Clients, 0, 1_000),
            Ok(StageRead::Held("clients"))
        );
        assert!(snap.unread.iter().any(|u| u == "clients"));
        assert_eq!(
            snap.wifi_read_at, 900,
            "a failed read must not date the list"
        );

        let (_m, mut c) = signed_in(Profile::WiredReadError(0, ""));
        let mut snap = Snapshot::default();
        assert_eq!(
            stage(&mut c, &mut snap, Tier::Clients, 1, 1_000),
            Ok(StageRead::Held("wired"))
        );
        assert!(snap.unread.iter().any(|u| u == "wired"));
        assert_eq!(snap.wired_read_at, 0);
    }

    #[test]
    fn each_list_is_dated_by_its_own_read() {
        let _home = crate::test_env::isolate_data_home("stage-stamps");
        let (_m, mut c) = signed_in(Profile::H122373);
        let mut snap = Snapshot::default();
        assert_eq!(
            stage(&mut c, &mut snap, Tier::Clients, 0, 1_000),
            Ok(StageRead::Answered)
        );
        assert_eq!(
            stage(&mut c, &mut snap, Tier::Clients, 1, 1_002),
            Ok(StageRead::Answered)
        );
        assert_eq!((snap.wifi_read_at, snap.wired_read_at), (1_000, 1_002));
        let mut dst = Snapshot::default();
        merge_tier(&mut dst, &snap, Tier::Clients);
        assert_eq!((dst.wifi_read_at, dst.wired_read_at), (1_000, 1_002));
    }

    #[test]
    fn a_refused_or_empty_list_is_an_answer() {
        let _home = crate::test_env::isolate_data_home("stage-wifi-refused");
        let (_m, mut c) = signed_in(Profile::NoHostList);
        let mut snap = Snapshot::default();
        assert_eq!(
            stage(&mut c, &mut snap, Tier::Clients, 0, 1_000),
            Ok(StageRead::Answered)
        );
        assert!(snap.unsupported.iter().any(|u| u == "clients"));

        let (mock, mut c) = signed_in(Profile::H122373);
        mock.set_route(
            "/api/wlan/host-list",
            "<response><Hosts></Hosts></response>",
        );
        let mut snap = Snapshot::default();
        assert_eq!(
            stage(&mut c, &mut snap, Tier::Clients, 0, 1_000),
            Ok(StageRead::Answered)
        );
        assert!(snap.clients.is_empty());
        assert!(
            snap.unread.is_empty(),
            "an empty list was read: {:?}",
            snap.unread
        );
        assert_eq!(snap.wifi_read_at, 1_000);
    }

    #[test]
    fn a_busy_month_counter_is_held() {
        let _home = crate::test_env::isolate_data_home("stage-quota-busy");
        let (mock, mut c) = signed_in(Profile::Quota);
        let mut snap = Snapshot::default();
        assert_eq!(
            stage(&mut c, &mut snap, Tier::Static, 1, 1_000),
            Ok(StageRead::Answered)
        );
        let before = snap.quota.as_ref().map(|q| q.month_dl_bytes);
        assert!(before.is_some());
        mock.set_route("/api/monitoring/month_statistics", BUSY);
        assert_eq!(
            stage(&mut c, &mut snap, Tier::Static, 1, 1_060),
            Ok(StageRead::Held("quota"))
        );
        assert_eq!(snap.quota.as_ref().map(|q| q.month_dl_bytes), before);
    }

    /// A month counter of 100 GiB, with the field names of the mock's own
    /// month document.
    const MONTH_100G: &str = "<response><CurrentMonthDownload>107374182400</CurrentMonthDownload><CurrentMonthUpload>0</CurrentMonthUpload><MonthDuration>86400</MonthDuration></response>";
    const MONTH_ZERO: &str = "<response><CurrentMonthDownload>0</CurrentMonthDownload><CurrentMonthUpload>0</CurrentMonthUpload><MonthDuration>0</MonthDuration></response>";
    /// The document answered, the counter it carries did not.
    const MONTH_BLANK: &str = "<response><MonthDuration>86400</MonthDuration></response>";

    /// One month-counter stage through the worker's own path: the staged copy
    /// starts from the published snapshot, the stage reads into it, the tier
    /// merges back, and the app takes the result as a published frame.
    fn quota_round(
        c: &mut HuaweiClient,
        app: &mut crate::app::App,
        published: &mut Snapshot,
        at: u64,
    ) -> Result<StageRead, ApiError> {
        let mut copy = published.clone();
        let read = stage(c, &mut copy, Tier::Static, 1, at)?;
        merge_tier(published, &copy, Tier::Static);
        app.on_snapshot(published.clone(), 0);
        Ok(read)
    }

    fn budget_app() -> crate::app::App {
        crate::app::App::new(
            crate::theme::Theme::get("terminal"),
            crate::theme::GraphStyle::Braille,
            crate::app::View::Full,
            100,
            1000,
        )
    }

    fn first_frame() -> Snapshot {
        let mut s = crate::app::fixture_snap();
        s.quota = None;
        s.unsupported.clear();
        s.unread.clear();
        s.traffic.totals_missing = false;
        s.traffic.total_dl_bytes = 5_000;
        s.traffic.total_ul_bytes = 0;
        s
    }

    #[test]
    fn a_held_month_counter_refuses_a_budget_reset() {
        let _home = crate::test_env::isolate_data_home("stage-quota-reset");
        let (mock, mut c) = signed_in(Profile::Quota);
        let mut app = budget_app();
        let mut snap = first_frame();
        mock.set_route("/api/monitoring/month_statistics", MONTH_100G);
        assert_eq!(
            quota_round(&mut c, &mut app, &mut snap, 1_000),
            Ok(StageRead::Answered)
        );
        assert_eq!(app.reset_sample(), Ok((107_374_182_400, true)));
        // A radio frame after a sound month read leaves the reset open.
        merge_tier(&mut snap, &first_frame(), Tier::Radio);
        app.on_snapshot(snap.clone(), 0);
        assert_eq!(app.reset_sample(), Ok((107_374_182_400, true)));

        for (why, body) in [("busy", BUSY), ("counter missing", MONTH_BLANK)] {
            mock.set_route("/api/monitoring/month_statistics", body);
            assert_eq!(
                quota_round(&mut c, &mut app, &mut snap, 1_060),
                Ok(StageRead::Held("quota")),
                "{why}"
            );
            let held = snap.quota.as_ref().expect("the last figure stays");
            assert_eq!(held.month_dl_bytes, 107_374_182_400, "{why}");
            assert!(!held.month_missing, "{why}");
            assert!(app.reset_sample().is_err(), "{why}: reset on a held figure");
        }

        mock.set_route("/api/monitoring/month_statistics", MONTH_ZERO);
        assert_eq!(
            quota_round(&mut c, &mut app, &mut snap, 1_120),
            Ok(StageRead::Answered)
        );
        assert_eq!(app.reset_sample(), Ok((0, true)), "a measured zero");
    }

    #[test]
    fn a_timed_out_month_counter_refuses_a_budget_reset() {
        let _home = crate::test_env::isolate_data_home("stage-quota-timeout");
        let mock = MockCpe::start(Profile::Quota);
        let mut c = HuaweiClient::new(mock.addr(), 300);
        c.login("admin", "demo").expect("mock login");
        let mut app = budget_app();
        let mut snap = first_frame();
        assert_eq!(
            quota_round(&mut c, &mut app, &mut snap, 1_000),
            Ok(StageRead::Answered)
        );
        let sound = app.reset_sample().expect("a sound month read");
        mock.delay("/api/monitoring/month_statistics", 900);
        assert_eq!(
            quota_round(&mut c, &mut app, &mut snap, 1_060),
            Ok(StageRead::Held("quota"))
        );
        assert!(app.reset_sample().is_err(), "reset on a timed-out read");
        mock.delay("/api/monitoring/month_statistics", 0);
        assert_eq!(
            quota_round(&mut c, &mut app, &mut snap, 1_120),
            Ok(StageRead::Answered)
        );
        assert_eq!(app.reset_sample(), Ok(sound), "a recovered read");
    }

    #[test]
    fn a_month_counter_never_read_or_refused_keeps_its_reset_rule() {
        let _home = crate::test_env::isolate_data_home("stage-quota-first");
        let (mock, mut c) = signed_in(Profile::Quota);
        let mut app = budget_app();
        let mut snap = first_frame();
        mock.set_route("/api/monitoring/month_statistics", MONTH_BLANK);
        assert_eq!(
            quota_round(&mut c, &mut app, &mut snap, 1_000),
            Ok(StageRead::Answered)
        );
        assert!(snap.quota.as_ref().is_some_and(|q| q.month_missing));
        assert!(app.reset_sample().is_err(), "no month figure was ever read");

        mock.set_route("/api/monitoring/month_statistics", REFUSED);
        assert_eq!(
            quota_round(&mut c, &mut app, &mut snap, 1_060),
            Ok(StageRead::Answered)
        );
        assert!(snap.quota.is_none());
        assert_eq!(
            app.reset_sample(),
            Ok((5_000, false)),
            "a refused counter resets on the lifetime totals"
        );
    }

    #[test]
    fn a_dropped_band_catalog_is_kept_and_named() {
        let _home = crate::test_env::isolate_data_home("stage-bands");
        let (mock, mut c) = signed_in(Profile::H122373);
        mock.set_route("/api/net/net-mode-list", CATALOG);
        let mut snap = Snapshot::default();
        assert_eq!(
            stage(&mut c, &mut snap, Tier::Static, 3, 1_000),
            Ok(StageRead::Answered)
        );
        let catalog = (snap.supported_bands.clone(), snap.all_bands_mask.clone());
        assert!(!catalog.0.is_empty());

        mock.set_route("/api/net/net-mode-list", BUSY);
        assert_eq!(
            stage(&mut c, &mut snap, Tier::Static, 3, 1_060),
            Ok(StageRead::Held("bands"))
        );
        assert_eq!(
            (snap.supported_bands.clone(), snap.all_bands_mask.clone()),
            catalog
        );
        let mut dst = Snapshot::default();
        merge_tier(&mut dst, &snap, Tier::Static);
        assert!(dst.unread.iter().any(|u| u == "bands"), "{:?}", dst.unread);
        assert_eq!(dst.supported_bands, catalog.0);

        mock.set_route("/api/net/net-mode-list", REFUSED);
        assert_eq!(
            stage(&mut c, &mut snap, Tier::Static, 3, 1_120),
            Ok(StageRead::Answered)
        );
        assert!(
            snap.supported_bands.is_empty(),
            "a refusal clears the catalog"
        );
        assert!(!snap.unread.iter().any(|u| u == "bands"));
    }
}
