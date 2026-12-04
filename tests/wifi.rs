//! `routwatch wifi` against a fake firmware on a real socket: what it prints,
//! and which requests it sends. The stub records every request with its
//! method, so "the dry run posts nothing" is counted, not read off the source.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

const SES_DOC: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?><response><SesInfo>SessionID=stub-session</SesInfo><TokInfo>stub-token</TokInfo></response>";
const OK_DOC: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?><response>OK</response>";
/// The same document as `mock_cpe::RADIOS`.
const RADIOS_DOC: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?><response><radios><radio><wifienable>1</wifienable><index>0</index><ID>InternetGatewayDevice.X_Config.Wifi.Radio.1.</ID></radio><radio><wifienable>1</wifienable><index>1</index><ID>InternetGatewayDevice.X_Config.Wifi.Radio.2.</ID></radio></radios></response>";

struct Stub {
    addr: String,
    log: Arc<Mutex<Vec<(String, String)>>>,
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
                let Some((method, path, _body)) = read_request(&mut stream) else {
                    continue;
                };
                seen.lock()
                    .expect("log")
                    .push((method.clone(), path.clone()));
                let (status, body) = match path.as_str() {
                    "/api/webserver/SesTokInfo" => (200, SES_DOC.to_string()),
                    "/api/user/login" | "/api/user/logout" => (200, OK_DOC.to_string()),
                    "/api/wlan/status-switch-settings" if method == "GET" => {
                        (200, RADIOS_DOC.to_string())
                    }
                    _ => (
                        404,
                        "<error><code>125002</code><message>not found</message></error>"
                            .to_string(),
                    ),
                };
                respond(&mut stream, status, &body);
            }
        });
        Stub {
            addr,
            log,
            stop,
            handle: Some(handle),
        }
    }

    /// POSTs this run made other than the session's own login and logout.
    fn writes(&self) -> Vec<String> {
        self.log
            .lock()
            .expect("log")
            .iter()
            .filter(|(m, p)| m == "POST" && !p.starts_with("/api/user/"))
            .map(|(_, p)| p.clone())
            .collect()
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

fn read_request(stream: &mut TcpStream) -> Option<(String, String, String)> {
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
    let method = first.next()?.to_string();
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
    Some((method, path, String::from_utf8_lossy(&body).to_string()))
}

fn respond(stream: &mut TcpStream, status: u16, body: &str) {
    let reply = format!(
        "HTTP/1.1 {status} OK\r\nContent-Type: text/xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(reply.as_bytes());
    let _ = stream.flush();
}

/// A private config pointing at the stub, removed with its directory.
struct TempDir(PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn scratch(tag: &str) -> TempDir {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("rw-wifitest-{tag}-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("scratch");
    TempDir(dir)
}

fn config(dir: &TempDir, ip: &str) -> PathBuf {
    let path = dir.0.join("config.toml");
    std::fs::write(
        &path,
        format!(
            "[router]\nip = \"{ip}\"\nusername = \"admin\"\n\n[app]\nrefresh_ms = 2000\ntimeout_ms = 3000\ntheme = \"terminal\"\nview = \"full\"\ngraph_style = \"dots\"\nbudget_gb = 100\n"
        ),
    )
    .expect("write config");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).expect("chmod");
    path
}

fn run(home: &TempDir, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_routwatch"))
        .args(args)
        .env("ROUTWATCH_PASSWORD", "test-placeholder")
        .env("XDG_DATA_HOME", &home.0)
        .env("XDG_CONFIG_HOME", &home.0)
        .output()
        .expect("spawn routwatch")
}

// -------------------------------------------------------------------- tests

#[test]
fn wifi_lists_the_radios_as_json() {
    let stub = Stub::start();
    let home = scratch("list");
    let cfg = config(&home, &stub.addr);
    let out = run(
        &home,
        &["--config", cfg.to_str().unwrap(), "wifi", "--json"],
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let doc: serde_json::Value = serde_json::from_slice(&out.stdout).expect("json");
    let radios = doc["radios"].as_array().expect("radios");
    assert_eq!(radios.len(), 2);
    assert_eq!(radios[1]["index"], "1");
    assert_eq!(radios[1]["enabled"], true);
    assert!(
        stub.writes().is_empty(),
        "a list sends no write: {:?}",
        stub.writes()
    );
}

#[test]
fn wifi_dry_run_prints_the_body_and_posts_nothing() {
    let stub = Stub::start();
    let home = scratch("dry");
    let cfg = config(&home, &stub.addr);
    let out = run(
        &home,
        &[
            "--config",
            cfg.to_str().unwrap(),
            "wifi",
            "--radio",
            "1",
            "--off",
            "--dry-run",
        ],
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        text.contains("<wifienable>0</wifienable><index>1</index>"),
        "{text}"
    );
    assert!(text.contains("dry-run: nothing was sent"), "{text}");
    assert!(
        stub.writes().is_empty(),
        "a dry run sends no write: {:?}",
        stub.writes()
    );
}

#[test]
fn wifi_on_and_off_conflict() {
    let home = scratch("conflict");
    let cfg = config(&home, "127.0.0.1:1");
    let out = run(
        &home,
        &[
            "--config",
            cfg.to_str().unwrap(),
            "wifi",
            "--radio",
            "0",
            "--on",
            "--off",
            "--dry-run",
        ],
    );
    assert_eq!(out.status.code(), Some(3), "a usage error exits 3");
    assert!(String::from_utf8_lossy(&out.stderr).contains("cannot be used with"));
}

#[test]
fn wifi_without_radio_is_refused() {
    let home = scratch("noradio");
    let cfg = config(&home, "127.0.0.1:1");
    let out = run(
        &home,
        &[
            "--config",
            cfg.to_str().unwrap(),
            "wifi",
            "--off",
            "--dry-run",
        ],
    );
    assert_eq!(out.status.code(), Some(3), "a usage error exits 3");
    assert!(String::from_utf8_lossy(&out.stderr).contains("--radio"));
}
