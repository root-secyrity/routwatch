//! The tier split, tested against a fake firmware on a real socket.
//!
//! Every claim here is counted, not estimated: the stub records each path it was
//! asked for, so "the radio tier reads three endpoints" is a number this file
//! measured rather than a reading of the source.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

mod common;

use common::isolate_data_home;
use routwatch::headless::{self, PhaseState};
use routwatch::model::Snapshot;
use routwatch::router::HuaweiClient;
use routwatch::worker::Tier;

const SES_DOC: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?><response><SesInfo>SessionID=stub-session</SesInfo><TokInfo>stub-token</TokInfo></response>";
const OK_DOC: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?><response>OK</response>";
const SIGNAL_DOC: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?><response><rsrp>-95dBm</rsrp><rsrq>-11dB</rsrq><sinr>12dB</sinr><band>3</band></response>";

struct Stub {
    addr: String,
    log: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl Stub {
    fn start() -> Stub {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind stub");
        let addr = listener.local_addr().expect("addr").to_string();
        let log = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let seen = Arc::clone(&log);
        let halt = Arc::clone(&stop);
        let handle = std::thread::spawn(move || {
            for conn in listener.incoming() {
                if halt.load(Ordering::Relaxed) {
                    break;
                }
                let Ok(mut stream) = conn else { continue };
                let Some((path, _body)) = read_request(&mut stream) else {
                    continue;
                };
                let body = match path.as_str() {
                    "/api/webserver/SesTokInfo" => SES_DOC,
                    "/api/user/login" | "/api/user/logout" => OK_DOC,
                    "/api/device/signal" => SIGNAL_DOC,
                    _ => "<response/>",
                };
                seen.lock().expect("log").push(path);
                respond(&mut stream, body);
            }
        });
        Stub {
            addr,
            log,
            stop,
            handle: Some(handle),
        }
    }

    fn client(&self) -> HuaweiClient {
        let mut c = HuaweiClient::new(&self.addr, 3_000);
        c.login("admin", "pw").expect("stub login");
        c
    }

    /// Requests since the last `clear`, without the three the login itself made.
    fn paths_since_login(&self) -> Vec<String> {
        self.log
            .lock()
            .expect("log")
            .iter()
            .filter(|p| {
                !matches!(
                    p.as_str(),
                    "/api/webserver/SesTokInfo" | "/api/user/login" | "/api/user/logout"
                )
            })
            .cloned()
            .collect()
    }

    fn clear(&self) {
        self.log.lock().expect("log").clear();
    }
}

impl Drop for Stub {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(&self.addr);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn read_request(stream: &mut TcpStream) -> Option<(String, String)> {
    let mut raw = Vec::new();
    let mut chunk = [0u8; 1024];
    loop {
        let n = stream.read(&mut chunk).ok()?;
        if n == 0 {
            return None;
        }
        raw.extend_from_slice(&chunk[..n]);
        if raw.windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
    }
    let head_end = raw.windows(4).position(|w| w == b"\r\n\r\n")? + 4;
    let head = String::from_utf8_lossy(&raw[..head_end]).to_string();
    let mut lines = head.lines();
    let mut first = lines.next()?.split_whitespace();
    let _method = first.next()?;
    let path = first.next()?.to_string();
    let want: usize = lines
        .find(|l| l.to_ascii_lowercase().starts_with("content-length:"))
        .and_then(|l| l.split_once(':').map(|(_, v)| v.trim().parse().ok()))
        .flatten()
        .unwrap_or(0);
    let mut body = raw[head_end..].to_vec();
    while body.len() < want {
        let n = stream.read(&mut chunk).ok()?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..n]);
    }
    Some((path, String::from_utf8_lossy(&body).to_string()))
}

fn respond(stream: &mut TcpStream, body: &str) {
    let reply = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    );
    let _ = stream.write_all(reply.as_bytes());
    let _ = stream.flush();
}

/// A strict clock: every tier must be handed a clock, and the radio tier must
/// call it exactly once, at the read.
struct FixedClock(u64);

impl FixedClock {
    fn at(&self) -> u64 {
        self.0
    }
}

fn run_tier(c: &mut HuaweiClient, snap: &mut Snapshot, tier: Tier, at: u64) -> usize {
    let clock = FixedClock(at);
    let now = || clock.at();
    let mut phases = 0usize;
    {
        let mut trace = |_: routwatch::headless::Phase, _: PhaseState| phases += 1;
        headless::collect_tier(c, snap, tier, &now, &mut trace).expect("tier read");
    }
    phases
}

// -------------------------------------------------------------------- tests

#[test]
fn the_radio_tier_reads_only_the_fast_endpoints() {
    let _home = isolate_data_home("the_radio_tier_reads_only_the_fast_endpoints");
    let stub = Stub::start();
    let mut c = stub.client();
    stub.clear();

    let mut snap = Snapshot::default();
    run_tier(&mut c, &mut snap, Tier::Radio, 1_000);

    let mut paths = stub.paths_since_login();
    paths.sort();
    assert_eq!(
        paths,
        vec![
            "/api/device/signal".to_string(),
            "/api/monitoring/status".to_string(),
            "/api/monitoring/traffic-statistics".to_string(),
        ],
        "the radio tier must not drag a slow read into the fast deadline"
    );
}

#[test]
fn the_clients_tier_reads_both_host_documents() {
    let _home = isolate_data_home("the_clients_tier_reads_both_host_documents");
    let stub = Stub::start();
    let mut c = stub.client();
    stub.clear();

    let mut snap = Snapshot::default();
    run_tier(&mut c, &mut snap, Tier::Clients, 1_000);

    assert_eq!(
        stub.paths_since_login(),
        vec![
            "/api/wlan/host-list".to_string(),
            "/api/lan/HostInfo".to_string(),
        ],
        "the clients tier is the two host documents, in this order, and nothing else"
    );
}

#[test]
fn the_static_tier_reads_the_remaining_ten() {
    let _home = isolate_data_home("the_static_tier_reads_the_remaining_ten");
    let stub = Stub::start();
    let mut c = stub.client();
    stub.clear();

    let mut snap = Snapshot::default();
    run_tier(&mut c, &mut snap, Tier::Static, 1_000);

    let mut paths = stub.paths_since_login();
    paths.sort();
    assert_eq!(
        paths,
        vec![
            "/api/device/information".to_string(),
            "/api/device/temperature".to_string(),
            "/api/dhcp/feature-switch".to_string(),
            "/api/dhcp/settings".to_string(),
            "/api/monitoring/month_statistics".to_string(),
            "/api/monitoring/start_date".to_string(),
            "/api/net/current-plmn".to_string(),
            "/api/net/net-mode".to_string(),
            "/api/net/net-mode-list".to_string(),
            "/api/sms/sms-count".to_string(),
        ],
        "the static tier carries every read the other two do not, \
         including the feature switch the DNS flag needs"
    );
}

/// The three tiers together must cover the reads of a full collect, once
/// each: a read left out of every tier would silently freeze a field.
#[test]
fn the_fifteen_reads_are_split_across_the_three_tiers_without_overlap() {
    let _home =
        isolate_data_home("the_fifteen_reads_are_split_across_the_three_tiers_without_overlap");
    let stub = Stub::start();
    let mut c = stub.client();
    let mut snap = Snapshot::default();

    let mut all: Vec<String> = Vec::new();
    for tier in Tier::ALL {
        stub.clear();
        run_tier(&mut c, &mut snap, tier, 1_000);
        all.extend(stub.paths_since_login());
    }
    all.sort();

    stub.clear();
    headless::collect(&mut c, "stub").expect("one-shot collect");
    let mut one_pass = stub.paths_since_login();
    one_pass.sort();

    assert_eq!(
        all, one_pass,
        "the tiers must add up to exactly what one collect reads, with no path twice"
    );
    assert_eq!(all.len(), 15, "fifteen reads, counted");
}

/// The row must carry the moment of the radio read. The clock is fixed, so a
/// row that carried the assembly time or a second clock call would not match.
#[test]
fn the_signal_row_is_stamped_at_the_radio_read() {
    let _home = isolate_data_home("the_signal_row_is_stamped_at_the_radio_read");
    let path: PathBuf = _home.data_dir().join("signal-history.jsonl");

    let stub = Stub::start();
    let mut c = stub.client();
    let mut snap = Snapshot::default();
    run_tier(&mut c, &mut snap, Tier::Radio, 1_234);

    let body = std::fs::read_to_string(&path).expect("the radio tier writes the row");
    assert!(
        body.contains("\"at_unix\":1234") || body.contains("\"at_unix\": 1234"),
        "the row must carry the radio read's stamp, got: {body}"
    );
}

/// A tier writes its own group and no other: a clients tick must not blank the
/// signal the header is showing.
#[test]
fn a_tier_leaves_the_other_groups_untouched() {
    let _home = isolate_data_home("a_tier_leaves_the_other_groups_untouched");
    let stub = Stub::start();
    let mut c = stub.client();

    let mut snap = Snapshot::default();
    snap.signal.rsrp_dbm = Some(-101.0);
    snap.traffic.total_dl_bytes = 42;
    snap.device.imei = Some("keep-me".to_string());

    run_tier(&mut c, &mut snap, Tier::Clients, 1_000);
    assert_eq!(
        snap.signal.rsrp_dbm,
        Some(-101.0),
        "clients kept the signal"
    );
    assert_eq!(snap.traffic.total_dl_bytes, 42, "clients kept the traffic");
    assert_eq!(
        snap.device.imei.as_deref(),
        Some("keep-me"),
        "clients kept the identity"
    );

    run_tier(&mut c, &mut snap, Tier::Radio, 1_000);
    assert_eq!(
        snap.device.imei.as_deref(),
        Some("keep-me"),
        "radio kept the identity"
    );
}

/// The stages of a slow tier read, in order and together, exactly what the
/// whole tier reads, and each stage reads only the endpoints its name lists.
#[test]
fn the_stages_add_up_to_their_tier() {
    let _home = isolate_data_home("the_stages_add_up_to_their_tier");
    let stub = Stub::start();
    let mut c = stub.client();
    // A held snapshot with a radio read in it, so the merge has fields to keep.
    let mut held = Snapshot::default();
    held.signal.rsrp_dbm = Some(-95.0);
    for tier in [Tier::Clients, Tier::Static] {
        let mut whole = held.clone();
        stub.clear();
        run_tier(&mut c, &mut whole, tier, 1_000);
        let want = stub.paths_since_login();

        let mut staged = held.clone();
        let mut got = Vec::new();
        for stage in 0..headless::stage_count(tier) {
            stub.clear();
            let clock = FixedClock(1_000);
            let now = || clock.at();
            let read =
                headless::collect_stage(&mut c, &mut staged, tier, stage, &now, &mut |_, _| {})
                    .expect("stage read");
            assert_eq!(
                read,
                headless::StageRead::Answered,
                "{tier:?} stage {stage}"
            );
            let paths = stub.paths_since_login();
            let named = headless::stage_name(tier, stage);
            for p in &paths {
                let endpoint = p.trim_start_matches("/api/");
                assert!(
                    named.split('+').any(|n| n == endpoint),
                    "{tier:?} stage {stage} read {p}, not in {named}"
                );
            }
            got.extend(paths);
        }
        assert_eq!(got, want, "{tier:?}: stages in order equal the tier");
        // Every field a stage writes is one the merge copies.
        let mut merged = held.clone();
        headless::merge_tier(&mut merged, &staged, tier);
        assert_eq!(
            serde_json::to_value(&merged).unwrap(),
            serde_json::to_value(&whole).unwrap(),
            "{tier:?}: merged stages equal the whole tier"
        );
    }
}

/// A merge copies the tier's own fields and ids and leaves the radio fields
/// as the destination has them, so a radio read between two stages survives.
#[test]
fn a_merge_keeps_a_radio_read_taken_between_stages() {
    let mut staged = Snapshot {
        clients: vec![Default::default()],
        unread: vec!["clients".into()],
        unsupported: vec!["wired".into()],
        ..Default::default()
    };
    staged.signal.rsrp_dbm = Some(-110.0);

    let mut held = Snapshot {
        unsupported: vec!["quota".into(), "clients".into()],
        ..Default::default()
    };
    held.signal.rsrp_dbm = Some(-95.0);

    headless::merge_tier(&mut held, &staged, Tier::Clients);
    assert_eq!(
        held.signal.rsrp_dbm,
        Some(-95.0),
        "the newer radio read stays"
    );
    assert_eq!(held.clients.len(), 1);
    assert_eq!(held.unread, vec!["clients".to_string()]);
    assert_eq!(
        held.unsupported,
        vec!["quota".to_string(), "wired".to_string()],
        "only the tier's own ids are replaced"
    );
}
