//! CLI-level regression tests.
//!
//! These exercise the real binary: exit codes, JSON shapes and the render path
//! that packaging depends on. Nothing here talks to the router: every test is
//! either a fixture render or a deliberate offline failure.

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Output};

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_routwatch"))
}

/// Reads one HTTP request from a stand-in router and leaves none of it unread.
/// A reply written while the request body still sits in the socket's receive
/// queue turns the close that follows into a TCP reset, so the client reports
/// `read body: io: Peer disconnected` on a run that did nothing wrong. A single
/// read is enough only while the head and the body arrive in one segment, which
/// is a property of the machine, not of the protocol.
fn request_path(stream: &mut std::net::TcpStream) -> Option<String> {
    use std::io::Read;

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
    let path = lines
        .next()?
        .split_whitespace()
        .nth(1)
        .unwrap_or("/")
        .split('?')
        .next()
        .unwrap_or("/")
        .to_string();
    let want: usize = lines
        .find(|l| l.to_ascii_lowercase().starts_with("content-length:"))
        .and_then(|l| l.split_once(':').map(|(_, v)| v.trim().parse().ok()))
        .flatten()
        .unwrap_or(0);
    let mut have = raw.len() - head_end;
    while have < want {
        let n = stream.read(&mut chunk).ok()?;
        if n == 0 {
            break;
        }
        have += n;
    }
    Some(path)
}

/// A config file that deletes its own directory when the test ends, panic or
/// not, so a run leaves no `routwatch-it-<pid>-*` tree in `$TMPDIR`.
struct TempConfig(PathBuf);

impl std::ops::Deref for TempConfig {
    type Target = std::path::Path;

    fn deref(&self) -> &std::path::Path {
        &self.0
    }
}

impl AsRef<std::path::Path> for TempConfig {
    fn as_ref(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempConfig {
    fn drop(&mut self) {
        if let Some(dir) = self.0.parent() {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

/// A private config in its own temp dir. The password stays empty: every test
/// here must work without credentials (offline paths only).
fn config(name: &str, timeout_ms: u64) -> TempConfig {
    let dir = std::env::temp_dir().join(format!("routwatch-it-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let path = dir.join("config.toml");
    std::fs::write(
        &path,
        format!(
            r#"[router]
ip = "192.168.8.1"
username = "admin"

[app]
refresh_ms = 2000
timeout_ms = {timeout_ms}
theme = "terminal"
view = "full"
graph_style = "dots"
budget_gb = 100
"#
        ),
    )
    .expect("write config");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).expect("chmod");
    TempConfig(path)
}

/// One data home for every `run()` in this file, so no test writes into the
/// developer's real signal log. Created per run and removed when the run ends.
fn run(args: &[&str], envs: &[(&str, &str)]) -> Output {
    let home = temp_data_home("runs");
    let mut cmd = bin();
    cmd.args(args);
    // A placeholder, never a real credential: the ladder only needs *a* value
    // so these tests do not depend on the machine's secret store.
    cmd.env("ROUTWATCH_PASSWORD", "test-placeholder");
    // Every CLI run that collects now writes a signal row. A test must not touch
    // the developer's real log, so it gets its own data dir.
    cmd.env("XDG_DATA_HOME", &*home);
    for (k, v) in envs {
        cmd.env(k, v);
    }
    cmd.output().expect("spawn routwatch")
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).to_string()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).to_string()
}

#[test]
fn version_and_shell_completion() {
    let out = run(&["--version"], &[]);
    assert!(out.status.success());
    assert!(stdout(&out).contains("routwatch"), "{}", stdout(&out));

    let out = run(&["--completion", "fish"], &[]);
    assert!(out.status.success());
    assert!(
        stdout(&out).contains("routwatch"),
        "completion must mention the binary"
    );

    let out = run(&["--completion", "tcsh"], &[]);
    assert!(
        !out.status.success(),
        "an unsupported shell must fail loudly"
    );
}

#[test]
fn preview_renders_a_fixture_without_a_router() {
    let cfg = config("preview", 250);
    let out = run(
        &[
            "--config",
            cfg.to_str().unwrap(),
            "preview",
            "--tab",
            "bands",
            "--fixture",
            "tests/fixtures/snapshot_fixed.json",
            "--size",
            "120x28",
        ],
        &[],
    );
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let text = stdout(&out);
    assert!(text.contains("SERVING CELL"), "{text}");
    assert!(
        text.contains("PROPOSED CONFIGURATION"),
        "the draft beside the device vanished\n{text}"
    );
    assert!(
        text.contains("= device · nothing to apply"),
        "the merge line vanished\n{text}"
    );
    assert!(text.contains("q quit"), "the status bar vanished\n{text}");
    assert!(
        !text.contains('\u{1b}'),
        "--ansi was not passed, so the frame must stay plain"
    );
}

#[test]
fn preview_ansi_paints_the_theme() {
    let cfg = config("ansi", 250);
    let args = [
        "--config",
        cfg.to_str().unwrap(),
        "--theme",
        "dark",
        "preview",
        "--tab",
        "dashboard",
        "--fixture",
        "tests/fixtures/snapshot_fixed.json",
        "--size",
        "80x20",
        "--ansi",
    ];
    let out = run(&args, &[]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let text = stdout(&out);
    assert!(text.contains("\u{1b}["), "expected SGR escapes\n{text}");
    // dark/accent = ANSI cyan on the active tab, so a 46 background is proof
    // the palette reached the frame instead of the default style.
    assert!(text.contains("46"), "no theme background in the frame");
}

/// `preview --redact` hides the SMS sender and body read from an extras
/// fixture, the same way it hides client names from the snapshot.
#[test]
fn preview_redact_hides_the_sms_sender_and_body() {
    let cfg = config("sms-redact", 250);
    let base = [
        "--config",
        cfg.to_str().unwrap(),
        "preview",
        "--tab",
        "sms",
        "--fixture",
        "fixtures/sample-snapshot.json",
        "--extras-fixture",
        "fixtures/sample-extras.json",
        "--size",
        "120x36",
    ];
    let open = run(&base, &[]);
    assert!(open.status.success(), "stderr: {}", stderr(&open));
    assert!(
        stdout(&open).contains("+0000000001"),
        "the plain frame must show the sender, or this test proves nothing"
    );
    let mut args = base.to_vec();
    args.push("--redact");
    let out = run(&args, &[]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let text = stdout(&out);
    assert!(!text.contains("+0000000001"), "{text}");
    assert!(!text.contains("Synthetic message one"), "{text}");
    assert!(text.contains("(hidden)"), "{text}");
}

/// `--redact` masks who the devices are, never how many there are: the count
/// line and the known-hosts panel read the same with and without it, and no
/// MAC or LAN address of the fixture reaches the masked frame.
#[test]
fn preview_redact_keeps_the_device_count_and_the_known_hosts() {
    let cfg = config("clients-redact", 250);
    let base = [
        "--config",
        cfg.to_str().unwrap(),
        "preview",
        "--tab",
        "clients",
        "--fixture",
        "fixtures/sample-snapshot.json",
        "--size",
        "160x45",
    ];
    let count = |text: &str| {
        text.lines()
            .find(|l| l.contains(" devices · Wi-Fi "))
            .and_then(|l| l.split('┃').find(|part| part.contains(" devices · Wi-Fi ")))
            .map(|part| part.trim().to_string())
    };
    let open = run(&base, &[]);
    assert!(open.status.success(), "stderr: {}", stderr(&open));
    let plain = stdout(&open);
    assert!(
        plain.contains("02:00:00:00:00:01"),
        "the plain frame shows a MAC"
    );
    let mut args = base.to_vec();
    args.push("--redact");
    let out = run(&args, &[]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let masked = stdout(&out);
    let line = count(&plain);
    assert!(line.is_some(), "no count line:\n{plain}");
    assert_eq!(count(&masked), line, "masked frame:\n{masked}");
    for text in [&plain, &masked] {
        assert!(
            text.contains("KNOWN"),
            "the known hosts panel is drawn:\n{text}"
        );
    }
    for raw in ["02:00:00:00:00", "192.168.8.1", "living-room-tv", "TestNet"] {
        assert!(!masked.contains(raw), "{raw} leaked:\n{masked}");
    }
    assert!(
        masked.contains("(mac 5)"),
        "five devices keep five stand-ins"
    );
}

/// `--redact` on a preview hides the router address on every tab, in the Full
/// and the Dense view, as text and as ANSI: the status row names it hidden and
/// no other row prints it. The fixture carries a synthetic address so a hit
/// cannot be a coincidence, and the plain frames prove the panels that carry it
/// (Network LINK and PATH, the Dense CONNECTION line) were drawn.
#[test]
fn preview_redact_hides_the_router_address_on_every_tab() {
    const ADDR: &str = "10.250.77.31";
    let cfg = config("router-redact", 250);
    let fixture = cfg.parent().unwrap().join("snapshot.json");
    let text = std::fs::read_to_string("fixtures/sample-snapshot.json").expect("fixture");
    let text = text.replacen(
        "\"router\": \"192.168.8.1\"",
        &format!("\"router\": \"{ADDR}\""),
        1,
    );
    assert!(text.contains(ADDR), "the fixture router field moved");
    std::fs::write(&fixture, text).expect("write fixture");
    let tabs = [
        "dashboard",
        "bands",
        "traffic",
        "network",
        "clients",
        "sms",
        "device",
        "dns",
        "signal",
        "align",
    ];
    let mut carriers = Vec::new();
    for view in ["full", "dense"] {
        for ansi in [false, true] {
            for tab in tabs {
                let args = |redact: bool| {
                    let mut v = vec!["--config", cfg.to_str().unwrap(), "--view", view];
                    if redact {
                        v.push("--redact");
                    }
                    v.extend([
                        "preview",
                        "--tab",
                        tab,
                        "--fixture",
                        fixture.to_str().unwrap(),
                        "--size",
                        "200x55",
                    ]);
                    if ansi {
                        v.push("--ansi");
                    }
                    v
                };
                let at = format!("{view} {tab} ansi {ansi}");
                let plain = run(&args(false), &[]);
                assert!(plain.status.success(), "{at}: {}", stderr(&plain));
                let plain = stdout(&plain);
                let rows: Vec<&str> = plain.lines().collect();
                let (status, body) = rows.split_last().expect("a frame");
                assert!(status.contains(ADDR), "{at} plain: {status}");
                if body.iter().any(|r| r.contains(ADDR)) {
                    carriers.push(format!("{view} {tab}"));
                }

                let masked = run(&args(true), &[]);
                assert!(masked.status.success(), "{at}: {}", stderr(&masked));
                let masked = stdout(&masked);
                let status = masked.lines().last().unwrap_or_default();
                assert!(
                    status.contains("router (hidden)") && !status.contains(ADDR),
                    "{at} masked: {status}"
                );
                assert!(!masked.contains(ADDR), "{at} leaked:\n{masked}");
                assert_eq!(
                    plain.lines().count(),
                    masked.lines().count(),
                    "{at}: the masked frame lost rows"
                );
            }
        }
    }
    // Positive control: the views whose body prints the address. The Full
    // Network page opens on Overview B, which names the router by model, so
    // its address is proved on the Topology page by the lib test
    // `topology_redact_hides_the_router_address`.
    for want in ["dense network", "dense dashboard"] {
        assert!(carriers.iter().any(|c| c == want), "{want}: {carriers:?}");
    }
}

/// `--redact` on a preview hides the router's LAN address where the DNS block
/// carries it, in the DNS tab and the Traffic DNS summary, in the Full and the
/// Dense view, as text and as ANSI, and the masked frame reads the DNS mode
/// the plain one reads. The fixture's router, LAN address and resolvers are
/// one synthetic address: the router answering for itself.
#[test]
fn preview_redact_hides_the_lan_address_and_keeps_the_dns_mode() {
    const ADDR: &str = "10.250.77.31";
    let cfg = config("lan-redact", 250);
    let dir = cfg.parent().unwrap();
    let text = std::fs::read_to_string("fixtures/sample-snapshot.json").expect("fixture");
    let mut base: serde_json::Value = serde_json::from_str(&text).expect("fixture json");
    base["router"] = ADDR.into();
    let cases = [
        (
            "auto",
            serde_json::json!({"status": "1", "primary": ADDR, "secondary": ADDR, "lan_ip": ADDR, "editable": true}),
            "router as resolver",
        ),
        (
            "manual",
            serde_json::json!({"status": "0", "primary": "198.51.100.53", "secondary": "198.51.100.54", "lan_ip": ADDR, "editable": true}),
            "manual",
        ),
    ];
    for (name, dns, mode) in cases {
        let mut snap = base.clone();
        snap["dns"] = dns;
        let fixture = dir.join(format!("snapshot-{name}.json"));
        std::fs::write(&fixture, snap.to_string()).expect("write fixture");
        for view in ["full", "dense"] {
            for ansi in [false, true] {
                for tab in ["dns", "traffic"] {
                    let args = |redact: bool| {
                        let mut v = vec!["--config", cfg.to_str().unwrap(), "--view", view];
                        if redact {
                            v.push("--redact");
                        }
                        v.extend([
                            "preview",
                            "--tab",
                            tab,
                            "--fixture",
                            fixture.to_str().unwrap(),
                            "--size",
                            "200x55",
                        ]);
                        if ansi {
                            v.push("--ansi");
                        }
                        v
                    };
                    let at = format!("{name} {view} {tab} ansi {ansi}");
                    let plain = run(&args(false), &[]);
                    assert!(plain.status.success(), "{at}: {}", stderr(&plain));
                    let plain = stdout(&plain);
                    let masked = run(&args(true), &[]);
                    assert!(masked.status.success(), "{at}: {}", stderr(&masked));
                    let masked = stdout(&masked);
                    assert!(!masked.contains(ADDR), "{at}: the router address leaked");
                    assert!(!masked.contains("198.51.100.5"), "{at}: a resolver leaked");
                    if tab == "dns" && view == "full" {
                        let reading = |frame: &str| {
                            frame
                                .lines()
                                .find(|l| l.contains("current "))
                                .map(|l| l.contains(mode))
                        };
                        assert_eq!(reading(&plain), Some(true), "{at}: plain reads {mode}");
                        assert_eq!(reading(&masked), Some(true), "{at}: masked reads {mode}");
                    }
                }
            }
        }
    }
}

/// A ledger kept for the fixture's router stays that router's ledger under
/// `--redact`: the masked address is not a router change, so the budget, the
/// coverage and the baseline read as the plain frame reads them.
#[test]
fn preview_redact_keeps_the_ledger_of_the_router() {
    let cfg = config("ledger-redact", 250);
    let args = |redact: bool| {
        let mut v = vec!["--config", cfg.to_str().unwrap()];
        if redact {
            v.push("--redact");
        }
        v.extend([
            "preview",
            "--tab",
            "traffic",
            "--fixture",
            "fixtures/sample-snapshot.json",
            "--usage-fixture",
            "fixtures/sample-usage.json",
            "--size",
            "140x45",
        ]);
        v
    };
    let plain = run(&args(false), &[]);
    assert!(plain.status.success(), "{}", stderr(&plain));
    let masked = run(&args(true), &[]);
    assert!(masked.status.success(), "{}", stderr(&masked));
    let (plain, masked) = (stdout(&plain), stdout(&masked));
    for key in ["budget ", "coverage ", "reset "] {
        let line = |frame: &str| frame.lines().find(|l| l.contains(key)).map(str::to_string);
        assert!(
            line(&plain).is_some(),
            "the plain frame has no {key:?} line"
        );
        assert_eq!(line(&masked), line(&plain), "{key:?} moved under --redact");
    }
}

#[test]
fn preview_needs_no_config_file_but_the_router_commands_still_do() {
    let absent = "/tmp/routwatch-absent-dir/config.toml";
    let out = run(
        &[
            "--config",
            absent,
            "preview",
            "--tab",
            "bands",
            "--fixture",
            "fixtures/sample-snapshot.json",
            "--size",
            "100x20",
        ],
        &[],
    );
    assert!(
        out.status.success(),
        "a layout review must work on a fresh machine: {}",
        stderr(&out)
    );
    assert!(stdout(&out).contains("BAND MATRIX"));

    // The strict loader is only relaxed for the offline commands: a router
    // command with no config still exits 3.
    let out = run(&["--config", absent, "status", "--json"], &[]);
    assert_eq!(
        out.status.code(),
        Some(3),
        "status must still demand a config"
    );
    assert!(stderr(&out).contains("No such file"), "{}", stderr(&out));
}

#[test]
fn invalid_theme_is_refused_with_the_family_message() {
    let cfg = config("theme", 250);
    let out = run(
        &[
            "--config",
            cfg.to_str().unwrap(),
            "--theme",
            "pink",
            "doctor",
        ],
        &[],
    );
    assert_eq!(out.status.code(), Some(3), "config errors exit 3");
    let err = stderr(&out);
    assert!(
        err.contains("Invalid theme. Use: dark, terminal, auto, ocean"),
        "{err}"
    );

    // The aliases must be accepted, not treated as typos.
    let out = run(
        &[
            "--config",
            cfg.to_str().unwrap(),
            "--theme",
            "system",
            "doctor",
        ],
        &[],
    );
    assert!(out.status.success(), "stderr: {}", stderr(&out));
}

/// Config with a deliberately unknown theme name in it.
fn config_with_theme(name: &str, theme: &str) -> TempConfig {
    let dir = std::env::temp_dir().join(format!("routwatch-it-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let path = dir.join("config.toml");
    std::fs::write(
        &path,
        format!(
            r#"[router]
ip = "192.168.8.1"
username = "admin"

[app]
refresh_ms = 2000
timeout_ms = 250
theme = "{theme}"
view = "full"
graph_style = "dots"
budget_gb = 100
"#
        ),
    )
    .expect("write config");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).expect("chmod");
    TempConfig(path)
}

#[test]
fn doctor_flags_an_unknown_theme_instead_of_rendering_dark_silently() {
    let cfg = config_with_theme("badtheme", "neon");
    let out = run(
        &["--config", cfg.to_str().unwrap(), "doctor", "--json"],
        &[],
    );
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let doc: serde_json::Value = serde_json::from_str(&stdout(&out)).expect("valid JSON");
    let theme = doc["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "theme")
        .expect("a theme capability must be reported");
    assert_eq!(theme["state"], "degraded");
    assert_eq!(theme["reason"], "theme_unknown");
    assert!(
        theme["detail"].as_str().unwrap().contains("\"dark\""),
        "the detail must say which palette is actually used: {theme}"
    );

    // A built-in name is reported as ready.
    let cfg = config_with_theme("goodtheme", "nord");
    let out = run(
        &["--config", cfg.to_str().unwrap(), "doctor", "--json"],
        &[],
    );
    let doc: serde_json::Value = serde_json::from_str(&stdout(&out)).expect("valid JSON");
    let theme = doc["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "theme")
        .unwrap()
        .clone();
    assert_eq!(theme["state"], "ready");
    assert_eq!(theme["reason"], "theme_valid");
}

#[test]
fn doctor_reports_the_capability_schema() {
    let cfg = config("doctor", 250);
    let out = run(
        &["--config", cfg.to_str().unwrap(), "doctor", "--json"],
        &[],
    );
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let doc: serde_json::Value = serde_json::from_str(&stdout(&out)).expect("valid JSON");
    assert_eq!(doc["schema_version"], 1);
    assert_eq!(doc["scope"], "static");
    let caps = doc["capabilities"].as_array().expect("capabilities array");
    assert!(!caps.is_empty());
    for cap in caps {
        for key in ["id", "state", "reason", "detail", "next_check"] {
            assert!(cap.get(key).is_some(), "capability missing {key}: {cap}");
        }
    }
    assert!(
        caps.iter()
            .any(|c| c["id"] == "config" && c["reason"] == "config_valid"),
        "config capability not reported: {caps:?}"
    );
    // Distribution support is a promise: doctor must say which optional
    // helpers this machine actually has (ping, a clipboard tool, keyring).
    let helpers = caps
        .iter()
        .find(|c| c["id"] == "helpers")
        .expect("helpers capability missing");
    let detail = helpers["detail"].as_str().unwrap();
    assert!(detail.contains("ping"), "helper detail: {detail}");
    assert!(
        matches!(helpers["state"].as_str(), Some("ready") | Some("degraded")),
        "unexpected helpers state: {helpers}"
    );
}

#[test]
fn unreachable_router_is_offline_and_exits_two() {
    let cfg = config("offline", 250);
    let out = run(
        &[
            "--config",
            cfg.to_str().unwrap(),
            "status",
            "--json",
            "--waybar",
        ],
        &[("ROUTWATCH_IP", "10.255.255.1")],
    );
    assert_eq!(out.status.code(), Some(2), "network failures exit 2");
    let text = stdout(&out);
    assert!(text.contains("\"class\":\"offline\""), "{text}");
}

/// A config directory that holds nothing, so the offline command reads the
/// defaults and never this machine's real file.
const NO_CONFIG: &str = "/nonexistent-routwatch-cli-test";

/// `privacy` talks to the router, so it takes the strict config loader: no
/// config file is a config error (exit 3, measured), not a network failure, and
/// nothing is printed half-built.
#[test]
fn privacy_without_a_router_fails_cleanly() {
    let out = run(
        &["privacy", "--json"],
        &[
            ("XDG_CONFIG_HOME", NO_CONFIG),
            ("ROUTWATCH_IP", "10.255.255.1"),
        ],
    );
    assert_eq!(out.status.code(), Some(3), "stderr: {}", stderr(&out));
    assert!(
        stderr(&out).contains("config"),
        "the message must name the missing config: {}",
        stderr(&out)
    );
    assert!(stdout(&out).is_empty(), "{}", stdout(&out));
}

#[test]
fn speedtest_dry_run_names_the_plan_and_stops_before_sending() {
    let out = run(
        &["speedtest", "--dry-run", "--json"],
        &[("XDG_CONFIG_HOME", NO_CONFIG)],
    );
    assert!(out.status.success(), "{}", stderr(&out));
    let v: serde_json::Value = serde_json::from_str(&stdout(&out)).expect("json");
    assert_eq!(v["max_mb"], 60);
    assert_eq!(v["upload_mb"], 10);
    assert_eq!(v["download_only"], false);
}

#[test]
fn speedtest_without_the_data_flag_refuses_and_names_it() {
    let out = run(&["speedtest", "--json"], &[("XDG_CONFIG_HOME", NO_CONFIG)]);
    assert_eq!(out.status.code(), Some(3), "spending data needs consent");
    assert!(stderr(&out).contains("--allow-data"), "{}", stderr(&out));
    assert!(stdout(&out).is_empty(), "nothing was measured");
}

/// A local download endpoint: every connection gets `HTTP/1.1 200` with
/// `Connection: close`, no `Content-Length` and no `Content-Encoding` (the
/// client refuses a declared length below its byte cap as a portal), then
/// zero bytes until the client hangs up. Returns the bound port.
fn serve_bytes() -> u16 {
    use std::io::{BufRead, BufReader, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    std::thread::spawn(move || {
        for stream in listener.incoming().take(4) {
            let Ok(mut stream) = stream else { continue };
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().expect("clone"));
                let mut line = String::new();
                while reader.read_line(&mut line).is_ok_and(|n| n > 0) {
                    if line == "\r\n" {
                        break;
                    }
                    line.clear();
                }
                let head = "HTTP/1.1 200 OK\r\nConnection: close\r\n\
                            Content-Type: application/octet-stream\r\n\r\n";
                if stream.write_all(head.as_bytes()).is_err() {
                    return;
                }
                let chunk = [0u8; 64 * 1024];
                for _ in 0..200 {
                    if stream.write_all(&chunk).is_err() {
                        return;
                    }
                }
            });
        }
    });
    port
}

/// The CLI speed test against a local server keeps its JSON shape, exits 0,
/// and pings nothing: only the TUI measures latency during a run.
#[test]
fn speedtest_json_keeps_its_fields_against_a_local_server() {
    let cfg = config("speed-local", 1000);
    let port = serve_bytes();
    let shim = ping_shim("speed-local", "", 0);
    let url = format!("http://127.0.0.1:{port}/");
    let out = run(
        &[
            "--config",
            cfg.to_str().unwrap(),
            "speedtest",
            "--allow-data",
            "--json",
            "--no-save",
            "--download-only",
            "--max-mb",
            "5",
            "--seconds",
            "1",
            "--download-url",
            &url,
        ],
        &[("XDG_CONFIG_HOME", NO_CONFIG), ("PATH", &shim.path_env())],
    );
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    let v: serde_json::Value = serde_json::from_str(&stdout(&out)).expect("json");
    let keys = |v: &serde_json::Value| -> std::collections::BTreeSet<String> {
        v.as_object().expect("an object").keys().cloned().collect()
    };
    let want = serde_json::to_value(routwatch::speedtest::SpeedResult::default()).unwrap();
    assert_eq!(keys(&v), keys(&want));
    assert!(v["down_bytes"].as_u64().unwrap_or(0) > 0, "{v}");
    assert_eq!(v["download_url"], url.as_str());
    assert!(!shim.ran(), "the CLI speed test runs no ping");
}

/// A fake `ping` first on PATH: it prints the transcript in the file
/// `transcript` beside it, exits with the code in `code`, and leaves the file
/// `ran` behind as proof it was started. Removed when dropped.
struct PingShim {
    dir: PathBuf,
}

impl PingShim {
    fn path_env(&self) -> String {
        format!(
            "{}:{}",
            self.dir.display(),
            std::env::var("PATH").unwrap_or_default()
        )
    }

    fn ran(&self) -> bool {
        self.dir.join("ran").exists()
    }
}

impl Drop for PingShim {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn ping_shim(name: &str, transcript: &str, code: i32) -> PingShim {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("rw-ping-{name}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("shim dir");
    std::fs::write(dir.join("transcript"), transcript).expect("transcript");
    let script = format!(
        "#!/bin/sh\nd=$(dirname \"$0\")\n: > \"$d/ran\"\ncat \"$d/transcript\"\nexit {code}\n"
    );
    let bin = dir.join("ping");
    std::fs::write(&bin, script).expect("shim");
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    PingShim { dir }
}

#[test]
fn ping_json_keeps_its_six_keys() {
    let ok = ping_shim(
        "ok",
        "PING 127.0.0.1 (127.0.0.1) 56(84) bytes of data.\n\
         64 bytes from 127.0.0.1: icmp_seq=1 ttl=64 time=0.050 ms\n\n\
         --- 127.0.0.1 ping statistics ---\n\
         1 packets transmitted, 1 received, 0% packet loss, time 0ms\n\
         rtt min/avg/max/mdev = 0.050/0.050/0.050/0.000 ms\n",
        0,
    );
    let path = ok.path_env();
    let out = run(
        &["ping", "127.0.0.1", "--count", "1", "--json"],
        &[("XDG_CONFIG_HOME", NO_CONFIG), ("PATH", &path)],
    );
    assert!(ok.ran(), "the shim answered, not the system ping");
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let v: serde_json::Value = serde_json::from_str(&stdout(&out)).expect("json");
    let mut keys: Vec<&str> = v.as_object().unwrap().keys().map(|k| k.as_str()).collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        ["avg_ms", "host", "loss_pct", "ok", "received", "sent"]
    );
    assert_eq!(v["host"], "127.0.0.1");
    assert_eq!(v["received"], 1);
    assert_eq!(v["ok"], true);

    let lost = ping_shim(
        "lost",
        "PING 127.0.0.1 (127.0.0.1) 56(84) bytes of data.\n\n\
         --- 127.0.0.1 ping statistics ---\n\
         1 packets transmitted, 0 received, 100% packet loss, time 0ms\n",
        1,
    );
    let path = lost.path_env();
    let out = run(
        &["ping", "127.0.0.1", "--count", "1", "--json"],
        &[("XDG_CONFIG_HOME", NO_CONFIG), ("PATH", &path)],
    );
    assert!(lost.ran());
    assert_eq!(out.status.code(), Some(2), "no reply is a network error");
    let v: serde_json::Value = serde_json::from_str(&stdout(&out)).expect("json");
    assert_eq!(v.as_object().unwrap().len(), 6);
    assert_eq!(v["ok"], false);
}

#[test]
fn cli_ping_deadline() {
    use std::time::{Duration, Instant};
    let shim = ping_shim("deadline", "", 0);
    let ping = shim.dir.join("ping");
    std::fs::write(
        &ping,
        "#!/bin/sh\necho $$ > \"${0%/*}/ran\"\nexec /bin/sleep 35\n",
    )
    .unwrap();
    let args = ["ping", "127.0.0.1", "--count", "1", "--json"];
    let env = [
        ("XDG_CONFIG_HOME", NO_CONFIG),
        ("PATH", shim.dir.to_str().unwrap()),
    ];
    let start = Instant::now();
    let out = run(&args, &env);
    let elapsed = start.elapsed();
    let pid: u32 = std::fs::read_to_string(shim.dir.join("ran"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert!(!std::path::Path::new(&format!("/proc/{pid}")).exists());
    assert_eq!(out.status.code(), Some(2), "{}", stderr(&out));
    assert!(stderr(&out).contains("ping did not finish in 8 s"));
    assert!(stdout(&out).is_empty());
    assert!(
        (Duration::from_secs(8)..Duration::from_secs(25)).contains(&elapsed),
        "{elapsed:?}"
    );
    std::fs::remove_file(ping).unwrap();
    let missing = run(&args, &env);
    assert_eq!(missing.status.code(), Some(3));
    assert!(stderr(&missing).contains("cannot run ping"));
    assert!(stdout(&missing).is_empty());
}

#[test]
fn ping_refuses_an_option_like_target() {
    let shim = ping_shim("opt", "", 0);
    let path = shim.path_env();
    let out = run(
        &["ping", "--json", "--", "-W"],
        &[("XDG_CONFIG_HOME", NO_CONFIG), ("PATH", &path)],
    );
    assert_eq!(out.status.code(), Some(3), "{}", stderr(&out));
    assert!(
        stderr(&out).contains("refusing target \"-W\""),
        "{}",
        stderr(&out)
    );
    assert!(!shim.ran(), "no ping process was started");
    assert!(stdout(&out).is_empty());
}

/// Each of these ends before a query could leave: the parser or the name check
/// refuses it.
#[test]
fn dns_measure_refuses_write_flags_and_a_bad_name() {
    let env = [("XDG_CONFIG_HOME", NO_CONFIG)];
    let write: [&[&str]; 5] = [
        &["--set", "1.1.1.1,1.0.0.1"],
        &["--reset"],
        &["--dry-run"],
        &["--allow-write"],
        &["--force"],
    ];
    for flags in write {
        let out = run(&[&["dns", "--measure"], flags].concat(), &env);
        assert_eq!(out.status.code(), Some(3), "{flags:?}: {}", stderr(&out));
        assert!(
            stderr(&out).contains("cannot be used with"),
            "{flags:?}: {}",
            stderr(&out)
        );
        assert!(stdout(&out).is_empty());
    }
    let out = run(&["dns", "--name", "example.com"], &env);
    assert_eq!(out.status.code(), Some(3), "--name needs --measure");
    assert!(stderr(&out).contains("--measure"), "{}", stderr(&out));

    for name in ["192.0.2.77", "secret..zone", "secret_zone/x"] {
        let args = ["--redact", "dns", "--measure", "--json", "--name", name];
        let out = run(&args, &env);
        assert_eq!(out.status.code(), Some(3), "{name}: {}", stderr(&out));
        assert!(stderr(&out).contains("the test name"), "{}", stderr(&out));
        assert!(!stderr(&out).contains(name), "{}", stderr(&out));
        assert!(stdout(&out).is_empty());
    }
}

#[test]
fn speedtest_dry_run_honours_the_size_flags_and_clamps_them() {
    let out = run(
        &[
            "speedtest",
            "--dry-run",
            "--json",
            "--max-mb",
            "9999",
            "--upload-mb",
            "0",
            "--download-only",
        ],
        &[("XDG_CONFIG_HOME", NO_CONFIG)],
    );
    assert!(out.status.success(), "{}", stderr(&out));
    let v: serde_json::Value = serde_json::from_str(&stdout(&out)).expect("json");
    assert_eq!(v["max_mb"], 500);
    assert_eq!(v["upload_mb"], 1);
    assert_eq!(v["download_only"], true);
}

#[test]
fn a_world_readable_config_is_refused() {
    let cfg = config("perms", 250);
    std::fs::set_permissions(&cfg, std::fs::Permissions::from_mode(0o644)).expect("chmod");
    let out = run(
        &["--config", cfg.to_str().unwrap(), "doctor", "--json"],
        &[],
    );
    assert_eq!(out.status.code(), Some(3));
    assert!(
        stderr(&out).contains("chmod 600"),
        "the message must say how to fix it: {}",
        stderr(&out)
    );
}

/// A throwaway XDG_DATA_HOME, removed on drop, so a test never writes into the
/// ledger of the person running it.
struct TempDataHome(PathBuf);

impl std::ops::Deref for TempDataHome {
    type Target = std::path::Path;

    fn deref(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempDataHome {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn temp_data_home(name: &str) -> TempDataHome {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let d = std::env::temp_dir().join(format!("rw-xdg-{name}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("temp data home");
    TempDataHome(d)
}

#[test]
fn preview_with_a_fixture_never_reads_the_real_ledger() {
    // A ledger day no fixture carries (777 GiB, rendered "777.00 GiB", two days
    // before the fixture clock so no time zone makes it today): if it shows up
    // in a fixture frame, the preview read the ledger in XDG_DATA_HOME.
    let home = temp_data_home("preview-ledger");
    let marker_bytes: u64 = 777 * 1024 * 1024 * 1024;
    write_ledger(
        &home,
        &format!(
            r#"{{"version":1,"base_bytes":0,"reset_at":0,"source":0,"cycle_start":20455,"last_at":1770000000,"last_dl":0,"last_ul":0,"last_total":0,"thr_80":false,"thr_95":false,"days":[{{"day":20484,"dl":{marker_bytes},"ul":0}}],"gaps":[]}}"#
        ),
    );
    let cfg = config("preview-ledger", 250);
    let args = |extra: &[&'static str]| {
        let mut v = vec![
            "--config",
            cfg.to_str().unwrap(),
            "preview",
            "--tab",
            "traffic",
            "--fixture",
            "fixtures/sample-snapshot.json",
            "--size",
            "120x36",
        ];
        v.extend_from_slice(extra);
        v.into_iter().map(str::to_string).collect::<Vec<_>>()
    };
    let envs = [("XDG_DATA_HOME", home.to_str().unwrap())];

    let plain = args(&[]);
    let plain: Vec<&str> = plain.iter().map(String::as_str).collect();
    let out = run(&plain, &envs);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let text = stdout(&out);
    assert!(text.contains("LEDGER"), "the ledger panel vanished\n{text}");
    assert!(
        !text.contains("777.00 GiB"),
        "a fixture preview read the real ledger\n{text}"
    );

    let fed = args(&["--usage-fixture", "fixtures/sample-usage.json"]);
    let fed: Vec<&str> = fed.iter().map(String::as_str).collect();
    let out = run(&fed, &envs);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let text = stdout(&out);
    assert!(
        !text.contains("777.00 GiB"),
        "the usage fixture replaces the ledger\n{text}"
    );
    // 02-01 of fixtures/sample-usage.json: 8.8e9 bytes down.
    assert!(
        text.contains("8.20 GiB"),
        "the rows come from the usage fixture\n{text}"
    );
}

/// A usage ledger written by hand, so the budget report has a fixed month to
/// read. The bytes are the shape `usage.rs` persists; nothing here is measured.
fn write_ledger(home: &std::path::Path, body: &str) {
    let dir = home.join("routwatch");
    std::fs::create_dir_all(&dir).expect("ledger dir");
    let path = dir.join("usage.json");
    std::fs::write(&path, body).expect("write ledger");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).expect("chmod");
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).expect("chmod dir");
}

/// One month of the reference ledger: 2 GB used over a two hour window that
/// was watched the whole time, so a rate exists and the coverage is measured.
const LEDGER_TWO_HOURS: u64 = 1_790_000_000;

fn ledger_body(used: u64, reset_at: u64, last_at: u64) -> String {
    format!(
        r#"{{"version":1,"base_bytes":1000000000,"reset_at":{reset_at},"source":0,"cycle_start":20780,"last_at":{last_at},"last_dl":0,"last_ul":0,"last_total":{},"thr_80":false,"thr_95":false,"days":[],"gaps":[]}}"#,
        1_000_000_000 + used
    )
}

#[test]
fn the_budget_command_reports_the_ledger() {
    let home = temp_data_home("budget-text");
    let base = LEDGER_TWO_HOURS;
    write_ledger(&home, &ledger_body(2_000_000_000, base, base + 7200));
    let cfg = config("budget-text", 2000);
    let out = bin()
        .env("XDG_DATA_HOME", &*home)
        .args(["--config", cfg.to_str().expect("path"), "budget"])
        .output()
        .expect("run");
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    let text = stdout(&out);
    assert!(text.contains("Budget · 100 GiB"), "{}", text);
    assert!(
        text.contains("used 1.86 GiB of 100 GiB (1.86%)"),
        "{}",
        text
    );
    assert!(text.contains("rate "), "{}", text);
    assert!(text.contains("/day"), "{}", text);
    assert!(text.contains("coverage measured"), "{}", text);
    assert!(text.contains("watched of"), "{}", text);
}

#[test]
fn the_budget_command_needs_no_config() {
    let home = temp_data_home("budget-nocfg");
    let base = LEDGER_TWO_HOURS;
    write_ledger(&home, &ledger_body(2_000_000_000, base, base + 7200));
    let out = bin()
        .env("XDG_DATA_HOME", &*home)
        .env("XDG_CONFIG_HOME", NO_CONFIG)
        .args(["budget"])
        .output()
        .expect("run");
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    let text = stdout(&out);
    // The default must say it is a default: a limit read from nowhere is not
    // the configured limit and must not look like it.
    assert!(text.contains("default: no config file"), "{}", text);
    assert!(text.contains("Budget · 100 GiB"), "{}", text);
}

#[derive(serde::Deserialize)]
struct BudgetJson {
    used_bytes: u64,
    budget_gb: u64,
    budget_bytes: u64,
    percent: f64,
    window_secs: u64,
    watched_secs: u64,
    coverage: String,
    per_day_bytes: Option<u64>,
    days_left: Option<u32>,
    over: bool,
    as_of: String,
    budget_default: bool,
}

#[test]
fn the_budget_command_json_parses() {
    let home = temp_data_home("budget-json");
    let base = LEDGER_TWO_HOURS;
    write_ledger(&home, &ledger_body(2_000_000_000, base, base + 7200));
    let cfg = config("budget-json", 2000);
    let out = bin()
        .env("XDG_DATA_HOME", &*home)
        .args(["--config", cfg.to_str().expect("path"), "budget", "--json"])
        .output()
        .expect("run");
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    let r: BudgetJson = serde_json::from_str(&stdout(&out)).expect("the twelve keys parse");
    assert_eq!(r.used_bytes, 2_000_000_000);
    assert_eq!(r.budget_gb, 100);
    assert_eq!(r.budget_bytes, 100 * 1024 * 1024 * 1024);
    assert_eq!(r.window_secs, 7200);
    assert_eq!(r.watched_secs, 7200);
    assert_eq!(r.coverage, "measured");
    assert_eq!(r.per_day_bytes, Some(24_000_000_000));
    assert_eq!(r.days_left, Some(5));
    assert!(!r.over);
    assert!(!r.budget_default);
    assert!(r.percent > 1.8 && r.percent < 1.9, "{}", r.percent);
    assert!(!r.as_of.is_empty());
}

/// A baseline taken mid-cycle on the router's month counter: 0 B since the
/// baseline, 119 GiB in the cycle. The JSON verdict is the cycle's, as the
/// Traffic tab and the text report say, and the twelve keys keep their names.
#[test]
fn the_budget_json_verdict_follows_the_router_cycle() {
    let home = temp_data_home("budget-cycle-json");
    let gib = 1024 * 1024 * 1024u64;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_secs();
    // A cycle that started yesterday by any time zone's day number, so the
    // last sample's cycle has not ended when the command runs.
    let cycle_start = now / 86_400 - 1;
    let body = format!(
        r#"{{"version":1,"base_bytes":{t},"reset_at":{now},"source":1,"cycle_start":{cycle_start},"last_at":{now},"last_dl":0,"last_ul":0,"last_total":{t},"total_at":{now},"thr_80":false,"thr_95":false,"days":[],"gaps":[]}}"#,
        t = 119 * gib
    );
    write_ledger(&home, &body);
    let cfg = config("budget-cycle-json", 2000);
    let run = |json: bool| {
        let mut args = vec!["--config", cfg.to_str().expect("path"), "budget"];
        if json {
            args.push("--json");
        }
        let out = bin()
            .env("XDG_DATA_HOME", &*home)
            .args(&args)
            .output()
            .expect("run");
        assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
        stdout(&out)
    };
    let json = run(true);
    let r: BudgetJson = serde_json::from_str(&json).expect("the twelve keys parse");
    assert_eq!(r.used_bytes, 0, "nothing since the baseline");
    assert!(r.over, "119 of 100 GiB is over: {json}");
    let v: serde_json::Value = serde_json::from_str(&json).expect("json");
    assert_eq!(v["cycle_bytes"], 119 * gib);
    assert_eq!(v["cycle_percent"], 119.0);
    assert!(v.get("cycle_ended").is_none(), "{json}");
    let text = run(false);
    assert!(
        text.contains("router month 119.00 GiB (119.00%) · over by 19.00 GiB"),
        "{text}"
    );
}

#[test]
fn the_budget_command_opens_no_session() {
    use std::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let addr = listener.local_addr().expect("addr");
    listener.set_nonblocking(true).expect("nonblocking");
    let home = temp_data_home("budget-offline");
    let base = LEDGER_TWO_HOURS;
    write_ledger(&home, &ledger_body(2_000_000_000, base, base + 7200));
    let cfg = config_for(&addr.to_string());
    let out = bin()
        .env("XDG_DATA_HOME", &*home)
        .args(["--config", cfg.to_str().expect("path"), "budget", "--json"])
        .output()
        .expect("run");
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    // The ledger is on disk and the report is arithmetic over it, so nothing
    // waited on the router socket when the command returned.
    assert!(
        listener.accept().is_err(),
        "budget opened a session to {addr}"
    );
}

#[test]
fn history_lists_without_a_config_or_a_network() {
    let home = temp_data_home("hist");
    let out = bin()
        .env("XDG_DATA_HOME", &*home)
        .env("XDG_CONFIG_HOME", NO_CONFIG)
        .args(["speedtest", "--history"])
        .output()
        .expect("run");
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    assert!(
        stdout(&out).contains("no saved speed runs"),
        "{}",
        stdout(&out)
    );
}

#[test]
fn a_run_over_local_http_is_saved_and_no_save_keeps_the_file_absent() {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let server = std::thread::spawn(move || {
        for _ in 0..2 {
            let Ok((mut s, _)) = listener.accept() else {
                return;
            };
            let mut buf = [0u8; 1024];
            let _ = s.read(&mut buf);
            // The downloader wants its whole budget (5 MB even for --max-mb 1),
            // so answer with a body long enough to satisfy it, then let the
            // client close the socket.
            let chunk = vec![0u8; 64 * 1024];
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                12_000_000
            );
            if s.write_all(head.as_bytes()).is_err() {
                continue;
            }
            for _ in 0..183 {
                if s.write_all(&chunk).is_err() {
                    break;
                }
            }
        }
    });

    let home = temp_data_home("live");
    let url = format!("http://127.0.0.1:{port}/down?bytes=65536");
    let run = |extra: &[&str]| {
        let mut c = bin();
        c.env("XDG_DATA_HOME", &*home)
            .env("XDG_CONFIG_HOME", NO_CONFIG)
            .args([
                "speedtest",
                "--allow-data",
                "--download-only",
                "--seconds",
                "1",
                "--max-mb",
                "1",
                "--download-url",
                &url,
            ])
            .args(extra);
        c.output().expect("run")
    };

    let out = run(&["--no-save"]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "the local server must answer: {}",
        stderr(&out)
    );
    let file = home.join("routwatch/speed-history.jsonl");
    assert!(!file.exists(), "--no-save wrote {}", file.display());

    let out = run(&[]);
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    assert_eq!(
        std::fs::read_to_string(&file)
            .expect("ledger")
            .lines()
            .count(),
        1,
        "one run is one row"
    );
    server.join().ok();
}

#[test]
fn twenty_sequential_runs_never_exhaust_the_sessions() {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::Arc;

    /// The firmware keeps one session per login: while one is open a second
    /// login is refused with 108003 (H122-373, WEBUI 11.0.2.21, measured
    /// 2026-11-22). This stand-in does the same, so a command that forgets to
    /// log out fails the *next* run instead of quietly leaking.
    fn session_fake_router() -> (String, Arc<AtomicUsize>, Arc<AtomicUsize>) {
        use std::io::Write;
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let open = Arc::new(AtomicBool::new(false));
        let logins = Arc::new(AtomicUsize::new(0));
        let logouts = Arc::new(AtomicUsize::new(0));
        let (o, li, lo) = (Arc::clone(&open), Arc::clone(&logins), Arc::clone(&logouts));
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut s) = stream else { return };
                let Some(path) = request_path(&mut s) else {
                    continue;
                };
                let body = match path.as_str() {
                    "/" => "<html><input name=\"csrf_token\" value=\"t\" /></html>".to_string(),
                    "/api/user/state-login" => "<response><State>0</State></response>".to_string(),
                    "/api/webserver/SesTokInfo" => {
                        "<response><SesInfo>SessionID=s</SesInfo><TokInfo>t</TokInfo></response>"
                            .to_string()
                    }
                    "/api/user/login" => {
                        if o.swap(true, Ordering::SeqCst) {
                            "<error><code>108003</code></error>".to_string()
                        } else {
                            li.fetch_add(1, Ordering::SeqCst);
                            "<response>OK</response>".to_string()
                        }
                    }
                    "/api/user/logout" => {
                        o.store(false, Ordering::SeqCst);
                        lo.fetch_add(1, Ordering::SeqCst);
                        "<response>OK</response>".to_string()
                    }
                    "/api/device/signal" => concat!(
                        "<response><band>3</band><pci>481</pci><rsrp>-95dBm</rsrp>",
                        "<rsrq>-7dB</rsrq><sinr>5dB</sinr></response>"
                    )
                    .to_string(),
                    "/api/monitoring/status" => concat!(
                        "<response><ConnectionStatus>901</ConnectionStatus>",
                        "<CurrentNetworkType>19</CurrentNetworkType>",
                        "<SignalIcon>5</SignalIcon></response>"
                    )
                    .to_string(),
                    _ => "<response></response>".to_string(),
                };
                let head = format!(
                    "HTTP/1.1 200 Ok\r\nContent-Type: text/xml\r\nSet-Cookie: ***\r\n__Response_Code: 0\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = s.write_all(head.as_bytes());
                let _ = s.write_all(body.as_bytes());
            }
        });
        (format!("127.0.0.1:{port}"), logins, logouts)
    }

    let (ip, logins, logouts) = session_fake_router();
    let cfg = config_for(&ip);
    for n in 1..=20 {
        // The guard is bound, not passed inline: dropping it deletes the
        // directory, and the child needs the path to exist while it runs.
        let home = temp_data_home("sessions");
        let mut cmd = bin();
        cmd.env("ROUTWATCH_PASSWORD", "test-placeholder")
            .env("XDG_DATA_HOME", home.to_path_buf())
            .args(["--config", cfg.to_str().unwrap(), "status", "--json"]);
        let out = cmd.output().expect("run status");
        assert_eq!(
            out.status.code(),
            Some(0),
            "run {n} failed, a session from an earlier run was still open: {}",
            stderr(&out)
        );
    }
    assert_eq!(logins.load(Ordering::SeqCst), 20, "every run logs in once");
    assert_eq!(
        logouts.load(Ordering::SeqCst),
        20,
        "every run must close its session, not only the first"
    );
}

#[test]
fn scan_without_allow_write_names_the_flag() {
    let out = run(&["scan", "--set", "1,3", "--allow-data"], &[]);
    assert_eq!(out.status.code(), Some(3), "stderr: {}", stderr(&out));
    assert!(
        stderr(&out).contains("--allow-write"),
        "the refusal must name the flag: {}",
        stderr(&out)
    );
    assert!(stderr(&out).contains("--dry-run"), "{}", stderr(&out));
}

#[test]
fn scan_dry_run_reports_sets_and_time_without_a_router() {
    let out = run(
        &["scan", "--set", "1,3", "--set", "20", "--dry-run"],
        &[("XDG_CONFIG_HOME", NO_CONFIG)],
    );
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    let s = stdout(&out);
    assert!(s.contains("2 sets"), "{}", s);
    assert!(s.contains("upper bound"), "{}", s);
    // The estimate is derived, not written down: the same three ceilings the
    // run prints, with the measurement ceiling coming from the module that
    // spends it. A change to a phase of the speed test moves this number.
    let plan = routwatch::config::Speedtest::default().sanitised();
    let per_set = 60 + 5 + routwatch::speedtest::worst_case_secs(&plan);
    assert!(
        s.contains(&format!("{} s", per_set * 2)),
        "the two set estimate must be {} s: {}",
        per_set * 2,
        s
    );
    assert!(
        s.contains(&format!("{} MB", plan.max_mb * 2)),
        "the data estimate must follow the plan: {}",
        s
    );
    assert!(s.contains("nothing was sent"), "{}", s);
}

/// A router stand-in for the collect path: the login handshake, the documents a
/// snapshot reads, and logout. Each document carries one real figure so a signal
/// row exists, and nothing else is invented.
fn fake_router() -> (String, std::thread::JoinHandle<()>) {
    use std::io::Write;
    use std::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let server = std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut s) = stream else { return };
            let Some(path) = request_path(&mut s) else {
                continue;
            };
            let body = match path.as_str() {
                "/" => "<html><input name=\"csrf_token\" value=\"t\" /></html>".to_string(),
                "/api/user/state-login" => "<response><State>0</State></response>".to_string(),
                "/api/webserver/SesTokInfo" => {
                    "<response><SesInfo>SessionID=s</SesInfo><TokInfo>t</TokInfo></response>"
                        .to_string()
                }
                "/api/user/login" => "<response>OK</response>".to_string(),
                "/api/user/logout" => "<response>OK</response>".to_string(),
                "/api/device/signal" => concat!(
                    "<response><band>3</band><pci>481</pci><rsrp>-95dBm</rsrp>",
                    "<rsrq>-7dB</rsrq><sinr>5dB</sinr></response>"
                )
                .to_string(),
                "/api/monitoring/status" => concat!(
                    "<response><ConnectionStatus>901</ConnectionStatus>",
                    "<CurrentNetworkType>19</CurrentNetworkType>",
                    "<SignalIcon>5</SignalIcon></response>"
                )
                .to_string(),
                "/api/net/net-mode-list" => "<response></response>".to_string(),
                _ => "<response></response>".to_string(),
            };
            let head = format!(
                "HTTP/1.1 200 Ok\r\nContent-Type: text/xml\r\nSet-Cookie: SessionID=s; Path=/\r\n__Response_Code: 0\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = s.write_all(head.as_bytes());
            let _ = s.write_all(body.as_bytes());
        }
    });
    (format!("127.0.0.1:{port}"), server)
}

/// A stand-in router for the DNS commands: the login, the whole `dhcp/settings` document
/// and a count of the requests that named it, whatever the method.
fn dns_fake_router() -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
    use std::io::Write;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let addr = listener.local_addr().expect("addr").to_string();
    let asked = std::sync::Arc::new(AtomicUsize::new(0));
    let seen = std::sync::Arc::clone(&asked);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut s) = stream else { return };
            let Some(path) = request_path(&mut s) else {
                continue;
            };
            let body = match path.as_str() {
                "/api/webserver/SesTokInfo" => {
                    "<response><SesInfo>SessionID=s</SesInfo><TokInfo>t</TokInfo></response>"
                }
                "/api/user/login" | "/api/user/logout" => "<response>OK</response>",
                "/api/dhcp/settings" => {
                    seen.fetch_add(1, Ordering::SeqCst);
                    concat!(
                        "<response><DnsStatus>1</DnsStatus>",
                        "<DhcpStartIPAddress>192.168.8.100</DhcpStartIPAddress>",
                        "<DhcpIPAddress>192.168.8.1</DhcpIPAddress>",
                        "<accessipaddress></accessipaddress><homeurl>homerouter.cpe</homeurl>",
                        "<DhcpStatus>1</DhcpStatus><DhcpLanNetmask>255.255.255.0</DhcpLanNetmask>",
                        "<SecondaryDns>192.168.8.1</SecondaryDns>",
                        "<PrimaryDns>192.168.8.1</PrimaryDns>",
                        "<DhcpEndIPAddress>192.168.8.200</DhcpEndIPAddress>",
                        "<DhcpLeaseTime>86400</DhcpLeaseTime></response>"
                    )
                }
                _ => "<response></response>",
            };
            let head = format!(
                "HTTP/1.1 200 Ok\r\nContent-Type: text/xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = s.write_all(head.as_bytes());
            let _ = s.write_all(body.as_bytes());
        }
    });
    (addr, asked)
}

/// `--dry-run` prints the exact body, `DnsStatus` included, and sends none of it: the one
/// request to `dhcp/settings` is the read.
#[test]
fn the_dns_dry_run_prints_the_status_it_sends() {
    let cases: [(&[&str], &str, &str); 2] = [
        (
            &["--set", "1.1.1.1,1.0.0.1"],
            "<DnsStatus>0</DnsStatus>",
            "<PrimaryDns>1.1.1.1</PrimaryDns>",
        ),
        (
            &["--reset"],
            "<DnsStatus>1</DnsStatus>",
            "<PrimaryDns>192.168.8.1</PrimaryDns>",
        ),
    ];
    for (change, status, primary) in cases {
        let (ip, asked) = dns_fake_router();
        let cfg = config_for(&ip);
        let home = temp_data_home("dnsdry");
        let out = bin()
            .env("XDG_DATA_HOME", &*home)
            .env("ROUTWATCH_PASSWORD", "test-placeholder")
            .args(["--config", cfg.to_str().unwrap(), "dns"])
            .args(change)
            .arg("--dry-run")
            .output()
            .expect("run dns");
        let text = stdout(&out);
        assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
        let payload = text
            .lines()
            .find(|l| l.starts_with("payload: "))
            .expect("payload line");
        assert!(payload.contains(status), "{payload}");
        assert!(payload.contains(primary), "{payload}");
        assert!(text.contains("dry-run: nothing was sent"), "{text}");
        assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 1);
    }
}

fn config_for(ip: &str) -> TempConfig {
    // Its own directory per call: `TempConfig` removes the parent on drop, and two
    // tests in one process must not share one.
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("routwatch-it-ip-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let path = dir.join("config.toml");
    std::fs::write(
        &path,
        concat!(
            "[router]\nip = \"{ip}\"\nusername = \"admin\"\n\n[app]\n",
            "refresh_ms = 2000\ntimeout_ms = 4000\ntheme = \"terminal\"\n",
            "view = \"full\"\ngraph_style = \"dots\"\nbudget_gb = 100\n"
        )
        .replace("{ip}", ip),
    )
    .expect("write config");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).expect("chmod");
    TempConfig(path)
}

fn signal_log(home: &std::path::Path) -> PathBuf {
    home.join("routwatch/signal-history.jsonl")
}

#[test]
fn collect_writes_one_signal_row_a_minute_into_its_own_data_home() {
    let (ip, server) = fake_router();
    let cfg = config_for(&ip);
    let home = temp_data_home("sigrow");
    let run_status = |extra: &[(&str, &str)], home: &TempDataHome| {
        let mut cmd = bin();
        cmd.env("XDG_DATA_HOME", &**home)
            .env("ROUTWATCH_PASSWORD", "test-placeholder")
            .args(["--config", cfg.to_str().unwrap(), "status", "--json"]);
        for (k, v) in extra {
            cmd.env(k, v);
        }
        cmd.output().expect("run status")
    };

    let out = run_status(&[], &home);
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    let log = signal_log(&home);
    let first = std::fs::read_to_string(&log).expect("one row");
    assert_eq!(first.lines().count(), 1, "{first}");
    assert!(first.contains("\"rsrp_dbm\":-95.0"), "{first}");

    // A second run inside the same minute must not add a row: the timestamp comes
    // from the file, not from this process's memory.
    let out = run_status(&[], &home);
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    assert_eq!(
        std::fs::read_to_string(&log).unwrap().lines().count(),
        1,
        "two runs in one minute are one sample"
    );

    // The switch a script that reads every second needs.
    let quiet = temp_data_home("sigrow-off");
    let out = run_status(&[("ROUTWATCH_DISABLE_SIGNAL_LOG", "1")], &quiet);
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    assert!(
        !signal_log(&quiet).exists(),
        "the switch must leave no file"
    );
    drop(server);
}

#[test]
fn history_signal_reads_the_log_without_a_config_or_a_network() {
    let home = temp_data_home("siglist");
    let log = signal_log(&home);
    std::fs::create_dir_all(log.parent().unwrap()).expect("data dir");
    let row = |at: u64, rsrp: f32| {
        format!(
            "{{\"v\":1,\"at_unix\":{at},\"net_type\":\"LTE\",\"band\":\"B3\",\"nr_band\":null,\
             \"rsrp_dbm\":{rsrp},\"rsrq_db\":-7.0,\"sinr_db\":5.0,\"pci\":481,\"endc\":false}}\n"
        )
    };
    std::fs::write(
        &log,
        row(1_700_000_000, -95.0) + &row(1_700_000_060, -101.0),
    )
    .expect("log");
    let out = bin()
        .env("XDG_DATA_HOME", &*home)
        .env("XDG_CONFIG_HOME", NO_CONFIG)
        .args(["history", "--signal"])
        .output()
        .expect("run");
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    let text = stdout(&out);
    assert_eq!(text.lines().count(), 2, "{text}");
    assert!(text.contains("B3"), "{text}");
    assert!(text.contains("-101.0"), "{text}");
    // The newest row is last, and --limit takes the tail, not the head.
    let out = bin()
        .env("XDG_DATA_HOME", &*home)
        .env("XDG_CONFIG_HOME", NO_CONFIG)
        .args(["history", "--signal", "--limit", "1"])
        .output()
        .expect("run");
    let one = stdout(&out);
    assert_eq!(one.lines().count(), 1, "{one}");
    assert!(one.contains("-101.0"), "{one}");
}

#[test]
fn a_row_from_a_newer_build_is_counted_out_loud_by_both_readers() {
    let home = temp_data_home("signewer");
    let log = signal_log(&home);
    std::fs::create_dir_all(log.parent().unwrap()).expect("data dir");
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_secs();
    let ours = format!(
        "{{\"v\":2,\"at_unix\":{},\"band\":\"B1\",\"earfcn_dl\":100,\"earfcn_ul\":18100,\
         \"pci\":481,\"rsrp_dbm\":-96.0,\"rsrq_db\":-6.0,\"sinr_db\":4.5,\"tm\":\"TM[4]\",\
         \"endc\":true,\"net_type\":\"LTE\",\"nr_band\":null}}\n",
        now - 60
    );
    let future = format!(
        "{{\"v\":99,\"at_unix\":{},\"band\":\"B1\",\"pci\":481}}\n",
        now
    );
    std::fs::write(&log, ours + &future).expect("log");

    // The row this build cannot read is skipped, and the reader says so rather
    // than returning a log that is quietly one row shorter.
    for args in [
        vec!["history", "--signal", "--json"],
        vec!["antenna", "worth", "--json"],
    ] {
        let out = bin()
            .env("XDG_DATA_HOME", &*home)
            .env("XDG_CONFIG_HOME", NO_CONFIG)
            .args(&args)
            .output()
            .expect("run");
        assert_eq!(
            out.status.code(),
            Some(0),
            "{} stderr: {}",
            args[0],
            stderr(&out)
        );
        assert!(
            stderr(&out).contains("1 line(s) from a newer routwatch ignored"),
            "{} stderr: {}",
            args[0],
            stderr(&out)
        );
    }
}

/// A missing flag is a usage mistake, so it exits 3, the code the docs reserve
/// for usage. 2 is the network code.
#[test]
fn history_without_signal_says_why_and_exits_three() {
    let home = temp_data_home("sighint");
    let out = bin()
        .env("XDG_DATA_HOME", &*home)
        .env("XDG_CONFIG_HOME", NO_CONFIG)
        .args(["history"])
        .output()
        .expect("run");
    assert_eq!(out.status.code(), Some(3), "stderr: {}", stderr(&out));
    assert!(stderr(&out).contains("--signal"), "{}", stderr(&out));
    assert!(stdout(&out).is_empty(), "{}", stdout(&out));
}

#[test]
fn ip_renew_without_allow_write_names_the_flag_and_exits_three() {
    let out = bin()
        .env("XDG_CONFIG_HOME", NO_CONFIG)
        .args(["ip", "renew"])
        .output()
        .expect("run");
    assert_eq!(out.status.code(), Some(3), "stderr: {}", stderr(&out));
    assert!(stderr(&out).contains("--allow-write"), "{}", stderr(&out));
}

#[test]
fn wifi_without_allow_write_refuses_and_exits_three() {
    let out = bin()
        .env("XDG_CONFIG_HOME", NO_CONFIG)
        .args(["wifi", "--radio", "0", "--off"])
        .output()
        .expect("run");
    assert_eq!(out.status.code(), Some(3), "stderr: {}", stderr(&out));
    assert!(stderr(&out).contains("--allow-write"), "{}", stderr(&out));
}

#[test]
fn bands_watch_without_set_is_refused_before_any_connection() {
    // A valid config, pointed at a port nothing listens on: if the guard did not
    // fire first, this would fail as a network error instead of naming the flag.
    let cfg = config_for("127.0.0.1");
    let out = bin()
        .args(["--config", cfg.to_str().unwrap(), "bands", "--watch", "180"])
        .output()
        .expect("run");
    assert_eq!(out.status.code(), Some(3), "stderr: {}", stderr(&out));
    assert!(
        stderr(&out).contains("--watch needs --set"),
        "{}",
        stderr(&out)
    );
    assert!(stdout(&out).is_empty(), "{}", stdout(&out));
}

/// A data dir of its own: incidents read files, so the test writes them. The
/// config home is redirected too, so no run reads the developer's real config.
/// Removed when the test ends, so a run leaves no `rw-*` behind.
struct LogHome(std::path::PathBuf);

impl std::ops::Deref for LogHome {
    type Target = std::path::Path;
    fn deref(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for LogHome {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn log_home(name: &str) -> LogHome {
    let d = std::env::temp_dir().join(format!("rw-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("routwatch")).expect("temp data home");
    // A run that finds a config home but no file fails before reaching the logs,
    // so the base config lives here too. No credential: nothing in these tests
    // is allowed to reach a router.
    let cfg = d.join("routwatch").join("config.toml");
    std::fs::write(
        &cfg,
        "[router]\nip = \"192.168.8.1\"\nusername = \"admin\"\n",
    )
    .expect("config");
    std::fs::set_permissions(&cfg, std::fs::Permissions::from_mode(0o600)).expect("chmod");
    LogHome(d)
}

fn write_events(home: &std::path::Path) {
    let body = concat!(
        r#"{"v":1,"at_unix":1000,"tier":"signal","kind":"read","outcome":"failed"}"#,
        "\n",
        r#"{"v":1,"at_unix":1060,"tier":"signal","kind":"read","outcome":"failed"}"#,
        "\n",
        r#"{"v":1,"at_unix":1200,"tier":"wan","kind":"wan","outcome":"up"}"#,
        "\n"
    );
    std::fs::write(home.join("routwatch").join("events.jsonl"), body).expect("events");
}

#[test]
fn incidents_come_from_the_logs_and_never_from_a_router() {
    let home = log_home("incidents");
    write_events(&home);
    let h = home.to_str().unwrap();
    let out = run(
        &["incidents", "list"],
        &[("XDG_DATA_HOME", h), ("XDG_CONFIG_HOME", h)],
    );
    assert!(out.status.success(), "{}", stderr(&out));
    let text = stdout(&out);
    assert!(text.contains("read-1000"), "{text}");
    assert!(
        text.contains("2 rows"),
        "the recovery row is not a row: {text}"
    );
}

#[test]
fn a_report_names_an_incident_and_can_hide_its_detail() {
    let home = log_home("report");
    write_events(&home);
    let h = home.to_str().unwrap();
    let envs = [("XDG_DATA_HOME", h), ("XDG_CONFIG_HOME", h)];
    let out = run(&["report", "--incident", "read-1000"], &envs);
    assert!(out.status.success(), "{}", stderr(&out));
    let text = stdout(&out);
    assert!(text.contains("# routwatch incident"), "{text}");
    assert!(text.contains("signal read: failed"), "{text}");
    assert!(text.contains("No cause is named"), "{text}");

    let out = run(&["report", "--incident", "read-1000", "--redact"], &envs);
    assert!(out.status.success(), "{}", stderr(&out));
    let text = stdout(&out);
    assert!(text.contains("(hidden)"), "{text}");
    assert!(
        !text.contains("signal read: failed"),
        "a redacted report must not carry the detail line: {text}"
    );

    // The global flag, written before the subcommand, asks for the same mask.
    let out = run(&["--redact", "report", "--incident", "read-1000"], &envs);
    assert!(out.status.success(), "{}", stderr(&out));
    let text = stdout(&out);
    assert!(text.contains("(hidden)"), "{text}");
    assert!(
        !text.contains("signal read: failed"),
        "the global --redact must hide the detail line too: {text}"
    );

    let out = run(&["incidents", "show", "wan-9999"], &envs);
    assert!(!out.status.success(), "an unknown id must fail");
    assert!(
        stderr(&out).contains("no incident with id"),
        "{}",
        stderr(&out)
    );
}

/// `--redact` reaches `incidents show` and `incidents list --json`: a row is a
/// log line, and a log line can carry an address.
#[test]
fn incidents_under_redact_hide_every_row() {
    let home = log_home("incidents-redact");
    let body = concat!(
        r#"{"v":1,"at_unix":1000,"tier":"signal","kind":"read","outcome":"failed","detail":"connect 203.0.113.9 refused"}"#,
        "\n",
        r#"{"v":1,"at_unix":1060,"tier":"signal","kind":"read","outcome":"failed","detail":"connect 203.0.113.9 refused"}"#,
        "\n"
    );
    std::fs::write(home.join("routwatch").join("events.jsonl"), body).expect("events");
    let h = home.to_str().unwrap();
    let envs = [("XDG_DATA_HOME", h), ("XDG_CONFIG_HOME", h)];
    let open = run(&["incidents", "show", "read-1000"], &envs);
    assert!(open.status.success(), "{}", stderr(&open));
    assert!(stdout(&open).contains("203.0.113.9"), "{}", stdout(&open));
    for args in [
        &["--redact", "incidents", "show", "read-1000"][..],
        &["--redact", "incidents", "show", "read-1000", "--json"][..],
        &["--redact", "incidents", "list", "--json"][..],
    ] {
        let out = run(args, &envs);
        assert!(out.status.success(), "{args:?}: {}", stderr(&out));
        let text = stdout(&out);
        assert!(!text.contains("203.0.113.9"), "{args:?}: {text}");
        assert!(text.contains("(hidden)"), "{args:?}: {text}");
        assert!(text.contains("read-1000"), "{args:?}: {text}");
    }
}

fn cells_file(home: &std::path::Path) -> PathBuf {
    home.join("routwatch/cells.json")
}

fn cell_row(band: &str, pci: u16, earfcn: u32, last_seen: u64) -> routwatch::cells::CellRecord {
    routwatch::cells::CellRecord {
        band: band.to_string(),
        pci,
        earfcn_dl: Some(earfcn),
        earfcn_ul: Some(earfcn + 18_000),
        tac: Some(516),
        first_seen: last_seen - 86_400,
        last_seen,
        rows: 7,
        best_sinr: Some(9),
        best_sinr_at: Some(last_seen - 10),
        earfcn_unknown: false,
    }
}

fn write_cells(home: &std::path::Path, records: &[routwatch::cells::CellRecord]) {
    let p = cells_file(home);
    std::fs::create_dir_all(p.parent().expect("parent")).expect("data dir");
    std::fs::write(&p, serde_json::to_string_pretty(records).expect("json")).expect("cells");
}

#[test]
fn cells_list_on_an_empty_home_prints_zero_unique() {
    let home = temp_data_home("cells-empty");
    let out = bin()
        .env("XDG_DATA_HOME", &*home)
        .env("XDG_CONFIG_HOME", NO_CONFIG)
        .args(["cells", "list"])
        .output()
        .expect("run");
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    assert_eq!(stdout(&out), "Cells · 0 unique\n", "{}", stdout(&out));
    assert!(stderr(&out).is_empty(), "{}", stderr(&out));
}

#[test]
fn cells_list_prints_the_newest_cell_first() {
    let home = temp_data_home("cells-order");
    // The file is written oldest first on purpose: the order on screen must come
    // from last_seen, not from the order the records happen to sit in.
    write_cells(
        &home,
        &[
            cell_row("B3", 395, 300, 1_700_000_000),
            cell_row("B1", 481, 100, 1_700_090_000),
        ],
    );
    let out = bin()
        .env("XDG_DATA_HOME", &*home)
        .env("XDG_CONFIG_HOME", NO_CONFIG)
        .args(["cells", "list"])
        .output()
        .expect("run");
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    let text = stdout(&out);
    assert!(text.starts_with("Cells · 2 unique\n"), "{text}");
    let b1 = text.find("B1").expect("B1 row");
    let b3 = text.find("B3").expect("B3 row");
    assert!(b1 < b3, "the newest last_seen comes first:\n{text}");
    assert!(text.contains("481"), "{text}");
    assert!(text.contains("9 dB"), "best_sinr is whole dB here: {text}");
    assert!(
        !text.contains("cap 64"),
        "two cells are below the cap: {text}"
    );
}

#[test]
fn cells_list_json_round_trips_into_cellrecord() {
    let home = temp_data_home("cells-json");
    let rows = vec![
        cell_row("B1", 481, 100, 1_700_090_000),
        cell_row("B3", 395, 300, 1_700_000_000),
    ];
    write_cells(&home, &rows);
    let out = bin()
        .env("XDG_DATA_HOME", &*home)
        .env("XDG_CONFIG_HOME", NO_CONFIG)
        .args(["cells", "list", "--json"])
        .output()
        .expect("run");
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    let parsed: Vec<routwatch::cells::CellRecord> =
        serde_json::from_str(&stdout(&out)).expect("the output parses back into CellRecord");
    assert_eq!(parsed, rows, "the JSON is the record, key for key");
}

#[test]
fn cells_without_a_subcommand_is_a_usage_error() {
    let home = temp_data_home("cells-usage");
    let out = bin()
        .env("XDG_DATA_HOME", &*home)
        .env("XDG_CONFIG_HOME", NO_CONFIG)
        .args(["cells"])
        .output()
        .expect("run");
    // 3 is this project's usage failure (clap's 2 means a network error here).
    assert_eq!(out.status.code(), Some(3), "stderr: {}", stderr(&out));
    assert!(stdout(&out).is_empty(), "{}", stdout(&out));
}

#[test]
fn cells_list_never_opens_a_router_session() {
    let home = temp_data_home("cells-offline");
    write_cells(&home, &[cell_row("B1", 481, 100, 1_700_090_000)]);
    // TEST-NET-1 answers nothing: a run that tried to log in would fail here.
    let cfg = config_for("192.0.2.1");
    let mut cmd = bin();
    cmd.env("XDG_DATA_HOME", &*home)
        .arg("--config")
        .arg(&*cfg)
        .args(["cells", "list"]);
    let out = cmd.output().expect("run");
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    assert!(
        stdout(&out).starts_with("Cells · 1 unique\n"),
        "{}",
        stdout(&out)
    );
    assert!(stderr(&out).is_empty(), "{}", stderr(&out));
}

/// An event log written by hand, in the file's own line-delimited shape, so the
/// reader is tested without a collection run.
fn write_change_log(home: &std::path::Path, rows: &[routwatch::events::ObsEvent]) {
    let dir = home.join("routwatch");
    std::fs::create_dir_all(&dir).expect("events dir");
    let path = dir.join("events.jsonl");
    let mut body = String::new();
    for r in rows {
        body.push_str(&serde_json::to_string(r).expect("json"));
        body.push('\n');
    }
    std::fs::write(&path, body).expect("events");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).expect("chmod");
}

fn a_cell_row(at: u64) -> routwatch::events::ObsEvent {
    routwatch::events::ObsEvent::new(
        routwatch::events::EventKind::Cell,
        "signal",
        at,
        "changed",
        Some("earfcn_dl 100 pci 481 -> earfcn_dl 300 pci 395 band B3 tac 516 held 2".into()),
    )
}

#[test]
fn cells_changes_prints_the_log_without_a_session() {
    let home = temp_data_home("cells-changes");
    write_change_log(
        &home,
        &[
            a_cell_row(1_700_000_000),
            routwatch::events::ObsEvent::new(
                routwatch::events::EventKind::Tm,
                "signal",
                1_700_000_500,
                "changed",
                Some("earfcn_dl 100 pci 481 tm TM3 -> TM4".into()),
            ),
        ],
    );
    // TEST-NET-1 answers nothing: a run that tried to log in would fail here.
    let cfg = config_for("192.0.2.1");
    let out = bin()
        .env("XDG_DATA_HOME", &*home)
        .arg("--config")
        .arg(&*cfg)
        .args(["cells", "changes"])
        .output()
        .expect("run");
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    let text = stdout(&out);
    assert!(text.starts_with("Cell changes · 1\n"), "{text}");
    // The id is the log's own time, so a later command can name this row.
    assert!(text.contains("cell-1700000000"), "{text}");
    assert!(
        !text.contains("TM3"),
        "a tm row is not a cell change: {text}"
    );
    assert!(stderr(&out).is_empty(), "{}", stderr(&out));
}

#[test]
fn cells_changes_json_is_a_documented_array() {
    let home = temp_data_home("cells-changes-json");
    write_change_log(
        &home,
        &[a_cell_row(1_700_000_000), a_cell_row(1_700_090_000)],
    );
    let out = bin()
        .env("XDG_DATA_HOME", &*home)
        .env("XDG_CONFIG_HOME", NO_CONFIG)
        .args(["cells", "changes", "--json"])
        .output()
        .expect("run");
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    let rows: Vec<serde_json::Value> = serde_json::from_str(&stdout(&out)).expect("json array");
    assert_eq!(rows.len(), 2);
    // The newest row first, and the six keys the docs name.
    assert_eq!(rows[0]["id"], "cell-1700090000");
    for key in ["id", "at_unix", "at", "tier", "outcome", "detail"] {
        assert!(rows[0].get(key).is_some(), "missing {key} in {}", rows[0]);
    }
}

/// One row per 60 s slot, so a window of 600 s holds ten of them.
fn a_signal_row(at: u64, sinr: f32) -> routwatch::signal_history::Row {
    routwatch::signal_history::Row {
        v: 1,
        at_unix: at,
        net_type: None,
        band: Some("B3".into()),
        nr_band: None,
        rsrp_dbm: Some(-100.0),
        rsrq_db: None,
        sinr_db: Some(sinr),
        pci: Some(481),
        endc: None,
        earfcn_dl: Some(100),
        earfcn_ul: None,
        tm: None,
    }
}

fn write_signal_log(home: &std::path::Path, rows: &[routwatch::signal_history::Row]) {
    let dir = home.join("routwatch");
    std::fs::create_dir_all(&dir).expect("signal dir");
    let mut body = String::new();
    for r in rows {
        body.push_str(&serde_json::to_string(r).expect("json"));
        body.push('\n');
    }
    std::fs::write(dir.join("signal-history.jsonl"), body).expect("signal log");
}

/// Ten rows inside each 600 s side, all on one cell, SINR 10 rising to 15.
fn a_signal_step(home: &std::path::Path, t0: u64) {
    let mut rows = Vec::new();
    for i in 0..10u64 {
        rows.push(a_signal_row(t0 - 600 + i * 60, 10.0));
        rows.push(a_signal_row(t0 + 60 + i * 60, 15.0));
    }
    write_signal_log(home, &rows);
}

#[test]
fn the_compare_command_prints_a_segment() {
    let home = temp_data_home("compare-segment");
    let t0 = 1_700_003_000u64;
    write_change_log(&home, &[a_cell_row(t0)]);
    a_signal_step(&home, t0);
    let out = bin()
        .env("XDG_DATA_HOME", &*home)
        .env("XDG_CONFIG_HOME", NO_CONFIG)
        .args([
            "compare",
            "--around",
            &format!("cell-{t0}"),
            "--window",
            "600",
        ])
        .output()
        .expect("run");
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    let text = stdout(&out);
    assert!(
        text.starts_with(&format!("compare cell-{t0} · cell at ")),
        "{text}"
    );
    assert!(text.contains("segment 1 · earfcn_dl 100 pci 481"), "{text}");
    assert!(text.contains("sinr +5.0 dB"), "{text}");
    assert!(text.contains("class: improved"), "{text}");
    assert!(text.contains("10 rows"), "{text}");
}

#[test]
fn the_compare_json_names_the_segments() {
    let home = temp_data_home("compare-json");
    let t0 = 1_700_004_000u64;
    write_change_log(&home, &[a_cell_row(t0)]);
    a_signal_step(&home, t0);
    let out = bin()
        .env("XDG_DATA_HOME", &*home)
        .env("XDG_CONFIG_HOME", NO_CONFIG)
        .args([
            "compare",
            "--around",
            &format!("cell-{t0}"),
            "--window",
            "600",
            "--json",
        ])
        .output()
        .expect("run");
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    let v: serde_json::Value = serde_json::from_str(&stdout(&out)).expect("json");
    assert_eq!(v["event_id"], format!("cell-{t0}"));
    assert_eq!(v["window_secs"], 600);
    assert_eq!(v["segments"][0]["before"]["rows"], 10);
    assert_eq!(v["segments"][0]["class"], "improved");
}

#[test]
fn an_unknown_event_id_exits_with_usage() {
    let home = temp_data_home("compare-unknown");
    write_change_log(&home, &[a_cell_row(1_700_005_000)]);
    let out = bin()
        .env("XDG_DATA_HOME", &*home)
        .env("XDG_CONFIG_HOME", NO_CONFIG)
        .args(["compare", "--around", "cell-1700000000"])
        .output()
        .expect("run");
    assert_eq!(out.status.code(), Some(3), "stderr: {}", stderr(&out));
    let err = stderr(&out);
    assert!(err.contains("is not in the current event log"), "{err}");
}

#[test]
fn the_compare_command_opens_no_session() {
    use std::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let addr = listener.local_addr().expect("addr");
    listener.set_nonblocking(true).expect("nonblocking");
    let home = temp_data_home("compare-offline");
    let t0 = 1_700_006_000u64;
    write_change_log(&home, &[a_cell_row(t0)]);
    a_signal_step(&home, t0);
    let cfg = config_for(&addr.to_string());
    let out = bin()
        .env("XDG_DATA_HOME", &*home)
        .args([
            "--config",
            cfg.to_str().expect("path"),
            "compare",
            "--around",
            &format!("cell-{t0}"),
            "--window",
            "600",
        ])
        .output()
        .expect("run");
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    assert!(
        listener.accept().is_err(),
        "compare opened a session to {addr}"
    );
}

#[test]
fn a_compare_with_no_speed_log_says_so() {
    let home = temp_data_home("compare-no-speed");
    let t0 = 1_700_007_000u64;
    write_change_log(&home, &[a_cell_row(t0)]);
    a_signal_step(&home, t0);
    let out = bin()
        .env("XDG_DATA_HOME", &*home)
        .env("XDG_CONFIG_HOME", NO_CONFIG)
        .args([
            "compare",
            "--around",
            &format!("cell-{t0}"),
            "--window",
            "600",
        ])
        .output()
        .expect("run");
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    let text = stdout(&out);
    assert!(text.contains("download -"), "{text}");
    assert!(text.contains("missing: speed"), "{text}");
}

#[test]
fn cells_changes_window_keeps_the_tail_of_the_log() {
    let home = temp_data_home("cells-changes-window");
    write_change_log(
        &home,
        &[a_cell_row(1_700_000_000), a_cell_row(1_700_090_000)],
    );
    let out = bin()
        .env("XDG_DATA_HOME", &*home)
        .env("XDG_CONFIG_HOME", NO_CONFIG)
        .args(["cells", "changes", "--window", "3600"])
        .output()
        .expect("run");
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    let text = stdout(&out);
    assert!(text.starts_with("Cell changes · 1\n"), "{text}");
    assert!(text.contains("cell-1700090000"), "{text}");
}

#[test]
fn a_json_replay_honours_redact() {
    let home = temp_data_home("replay-json");
    let file = home.join("one.rwr");

    // Documentation ranges only: a serial, an IMEI, a radio MAC and an operator
    // name that must never reach a redacted replay, and the serving cell with
    // them. The values are chosen so
    // that none of them is a substring of another secret in this test: a tower
    // id of zeros would sit inside the IMEI and turn an honest pass into a
    // failure.
    let mut snap = routwatch::model::Snapshot::default();
    snap.device.serial = Some("SYNTHSERIAL0001".into());
    snap.device.imei = Some("000000000000000".into());
    snap.device.mac = Some("02:00:00:00:0A:01".into());
    snap.plmn.name = "Test Net".into();
    snap.signal.cell_id = Some("SYNTHCELL-7A3".into());
    snap.signal.enodeb = Some("SYNTHENB4821".into());
    snap.signal.tac = Some(49173);
    let frame = routwatch::record::RecordFrame::new(1, snap);
    std::fs::write(
        &file,
        format!("{}\n", serde_json::to_string(&frame).expect("frame json")),
    )
    .expect("write recording");

    let envs = [("XDG_CONFIG_HOME", NO_CONFIG)];
    let path = file.to_str().expect("path");
    let plain = run(&["replay", "--json", path], &envs);
    let redacted = run(&["replay", "--json", "--redact", path], &envs);

    assert_eq!(plain.status.code(), Some(0), "stderr: {}", stderr(&plain));
    assert_eq!(
        redacted.status.code(),
        Some(0),
        "stderr: {}",
        stderr(&redacted)
    );
    let plain = stdout(&plain);
    let text = stdout(&redacted);
    assert!(
        plain.contains("SYNTHSERIAL0001"),
        "the plain run must carry the router's value: {plain}"
    );
    assert!(
        plain.contains("SYNTHCELL-7A3") && plain.contains("\"tac\":49173"),
        "the plain run must carry the serving cell: {plain}"
    );
    for (label, secret) in [
        ("serial", "SYNTHSERIAL0001"),
        ("IMEI", "000000000000000"),
        ("radio MAC", "02:00:00:00:0A:01"),
        ("operator name", "Test Net"),
        ("cell id", "SYNTHCELL-7A3"),
        ("tower id", "SYNTHENB4821"),
        ("TAC", "49173"),
    ] {
        assert!(
            !text.contains(secret),
            "a redacted replay still carries the {label}: {text}"
        );
    }
    // Guards the TAC rule that `report::redacted` states where it masks.
    assert!(text.contains("\"tac\":null"), "{text}");
    assert!(text.contains(routwatch::scrub::HIDDEN), "{text}");
}

/// The lists a read could not answer survive `replay --json --redact`: redaction
/// rebuilds each frame, and a rebuilt frame that lost `unread` would tell a
/// pasted replay that every list answered. A regression guard on code that
/// already keeps them.
#[test]
fn a_redacted_json_replay_keeps_the_unread_lists() {
    let home = temp_data_home("replay-unread");
    let file = home.join("unread.rwr");
    let mut snap = routwatch::model::Snapshot::default();
    snap.device.serial = Some("SYNTHSERIAL0002".into());
    snap.unread = vec!["clients".into(), "sms".into()];
    let frame = routwatch::record::RecordFrame::new(1, snap);
    let line = serde_json::to_string(&frame).expect("frame json");
    assert!(
        line.contains(r#""unread":["clients","sms"]"#),
        "the recording itself carries the list: {line}"
    );
    std::fs::write(&file, format!("{line}\n")).expect("write recording");

    let path = file.to_str().expect("path");
    let out = run(
        &["replay", "--json", "--redact", path],
        &[("XDG_CONFIG_HOME", NO_CONFIG)],
    );
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    let text = stdout(&out);
    assert!(!text.contains("SYNTHSERIAL0002"), "still redacted: {text}");
    let frames: Vec<serde_json::Value> = serde_json::from_str(&text).expect("the frames as JSON");
    assert_eq!(
        frames[0]["unread"],
        serde_json::json!(["clients", "sms"]),
        "{text}"
    );
}

/// A recording a v0.12 build wrote still loads whole: every frame, both serving
/// bands, and the one network appendix in a format this build cannot read is
/// dropped while its frame stays. The radio tabs over the same file are held by
/// `ui::tabs::tests::a_legacy_recording_draws_every_radio_tab`.
#[test]
fn a_legacy_recording_still_replays_every_frame() {
    let out = run(
        &["replay", "--json", "fixtures/legacy-recording-v0.12.jsonl"],
        &[("XDG_CONFIG_HOME", NO_CONFIG)],
    );
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    let frames: Vec<serde_json::Value> =
        serde_json::from_str(&stdout(&out)).expect("the frames as JSON");
    assert_eq!(frames.len(), 56);
    let bands: std::collections::BTreeSet<&str> = frames
        .iter()
        .filter_map(|f| f["snapshot"]["signal"]["band"].as_str())
        .collect();
    assert_eq!(bands.into_iter().collect::<Vec<_>>(), ["B1", "B3"]);
    assert!(
        frames.iter().all(|f| f.get("network").is_none()),
        "an unreadable appendix is dropped, never replayed"
    );
}

/// A config that points at a port nothing listens on. A test that must reach
/// the connect step uses this rather than the shared `config()`, so it can never
/// talk to whatever answers at the default address.
fn dead_config(name: &str) -> TempConfig {
    let dir = std::env::temp_dir().join(format!("routwatch-it-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let path = dir.join("config.toml");
    std::fs::write(
        &path,
        r#"[router]
ip = "127.0.0.1:1"
username = "admin"

[app]
refresh_ms = 2000
timeout_ms = 200
theme = "terminal"
view = "full"
graph_style = "dots"
budget_gb = 100
"#,
    )
    .expect("write config");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).expect("chmod");
    TempConfig(path)
}

/// Every CLI write answers the flag before it connects: without
/// `--allow-write` each one exits 3 naming the flag, and with it the same
/// command passes that gate and fails on the dead address instead. The second
/// half is what makes the first one mean something: a refusal the flag cannot
/// lift would pass the first half too.
#[test]
fn every_cli_write_refuses_without_the_flag() {
    let cfg = dead_config("write-gates");
    let path = cfg.to_str().expect("utf-8 path");
    let writes: [&[&str]; 6] = [
        &["scan", "--set", "1,3", "--allow-data"],
        &["ip", "renew"],
        &["wifi", "--radio", "0", "--on"],
        &["restart"],
        &["sms", "delete", "--all", "--yes"],
        &["dns", "--set", "1.1.1.1,8.8.8.8"],
    ];
    for write in writes {
        let mut args = vec!["--config", path];
        args.extend_from_slice(write);
        let out = run(&args, &[]);
        let text = stderr(&out);
        assert_eq!(out.status.code(), Some(3), "{write:?}: {text}");
        assert!(
            text.contains("--allow-write"),
            "{write:?} must name the flag: {text}"
        );

        args.push("--allow-write");
        let out = run(&args, &[]);
        let text = stderr(&out);
        assert!(
            !out.status.success(),
            "{write:?} reached a dead address: {text}"
        );
        assert!(
            !text.contains("pass --allow-write"),
            "{write:?} still refused with the flag: {text}"
        );
    }
}

/// A delete with no index and no --all is refused before the device is touched:
/// the short spelling must never mean the whole inbox.
#[test]
fn a_bare_sms_delete_refuses() {
    let cfg = dead_config("sms-bare");
    let path = cfg.to_str().expect("utf-8 path");
    let out = run(
        &["--config", path, "sms", "delete", "--allow-write", "--yes"],
        &[],
    );
    assert_eq!(out.status.code(), Some(3), "stderr: {}", stderr(&out));
    let text = stderr(&out);
    assert!(
        text.contains("--all"),
        "the refusal must name the way out: {text}"
    );
    assert!(
        !stdout(&out).contains("plan:"),
        "a refused delete plans nothing: {}",
        stdout(&out)
    );
}

/// The plan goes out even with --yes: the list is what stands between a piped
/// confirmation and an inbox wipe. The router here is dead, so the run must end
/// in the network class after the plan, never in a delete.
#[test]
fn a_delete_prints_its_plan() {
    let cfg = dead_config("sms-plan");
    let path = cfg.to_str().expect("utf-8 path");
    let out = run(
        &[
            "--config",
            path,
            "sms",
            "delete",
            "4001",
            "4002",
            "--allow-write",
            "--yes",
        ],
        &[],
    );
    let text = stdout(&out);
    assert!(text.contains("plan: delete 2 messages"), "{text}");
    assert!(text.contains("index 4002"), "{text}");
    assert_eq!(
        out.status.code(),
        Some(2),
        "the plan precedes the connection, so the run ends at it: {}",
        stderr(&out)
    );
}

/// `speedtest --history --json` prints the saved rows in the shape the file
/// holds: a JSON array, never the text table.
#[test]
fn speedtest_history_json_lists_the_rows() {
    let home = temp_data_home("speed-history-json");
    let dir = home.join("routwatch");
    std::fs::create_dir_all(&dir).expect("data dir");
    let path = dir.join("speed-history.jsonl");
    // Built through the crate's own blank row, so a field added to the format
    // later cannot turn this fixture into a damaged line.
    let mut row = routwatch::history::Entry::blank();
    row.status = routwatch::history::Status::Ok;
    row.started_unix = 1_761_000_000;
    row.ended_unix = 1_761_000_030;
    row.elapsed_ms = 30_000;
    row.download_bps = 42_000_000.0;
    row.upload_bps = 8_000_000.0;
    let line = serde_json::to_string(&row).expect("serialize the row");
    std::fs::write(&path, format!("{line}\n")).expect("write rows");

    let home_str = home.to_str().expect("utf-8 path");
    let out = run(
        &["speedtest", "--history", "--json"],
        &[("XDG_DATA_HOME", home_str), ("XDG_CONFIG_HOME", NO_CONFIG)],
    );
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    let text = stdout(&out);
    assert!(text.trim_start().starts_with('['), "a json array: {text}");
    assert!(text.contains("download_bps"), "{text}");
    assert!(text.contains("42000000"), "{text}");
    assert!(
        !text.contains("idle"),
        "the text table's header must not appear: {text}"
    );
}

/// A recording that cannot be read is a file problem, not a config one: the
/// message names the file and the exit code stays 3.
#[test]
fn a_missing_recording_is_not_a_config_error() {
    let out = run(
        &["replay", "/nonexistent-routwatch-recording.rwr", "--json"],
        &[("XDG_CONFIG_HOME", NO_CONFIG)],
    );
    let err = stderr(&out);
    assert_eq!(out.status.code(), Some(3), "stderr: {err}");
    assert!(
        err.contains("recording /nonexistent-routwatch-recording.rwr"),
        "{err}"
    );
    assert!(
        !err.contains("config:"),
        "a file error was labelled config: {err}"
    );
}

/// The ceiling is refused with the number in the message instead of aborting on
/// allocation.
#[test]
fn an_absurd_size_is_refused() {
    let out = run(
        &["preview", "--size", "9999x9999"],
        &[("XDG_CONFIG_HOME", NO_CONFIG)],
    );
    let err = stderr(&out);
    assert_eq!(out.status.code(), Some(3), "stderr: {err}");
    assert!(err.contains("512x256"), "{err}");
}

#[test]
fn a_config_directory_is_not_a_config_file() {
    let dir = std::env::temp_dir().join(format!("routwatch-cfgdir-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let out = run(
        &["--config", dir.to_str().expect("utf-8 path"), "status"],
        &[],
    );
    let err = stderr(&out);
    assert_eq!(out.status.code(), Some(3), "stderr: {err}");
    assert!(err.contains("is a directory"), "{err}");
    assert!(!err.contains("chmod"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `doctor` is the first step the platform docs ask for, so it runs on a
/// machine that has no config file yet.
#[test]
fn a_doctor_run_needs_no_config() {
    let out = run(&["doctor"], &[("XDG_CONFIG_HOME", NO_CONFIG)]);
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = stdout(&out);
    assert!(text.contains("config"), "{text}");
}

/// A ping runs on this machine and reads no router data, so a machine with no
/// config file can use it. `ping` itself may be missing from the image: either
/// outcome passes as long as the failure is not a missing config.
#[test]
fn a_ping_run_needs_no_config() {
    let out = run(
        &["ping", "--count", "1", "127.0.0.1"],
        &[("XDG_CONFIG_HOME", NO_CONFIG)],
    );
    let err = stderr(&out);
    assert!(
        !err.contains("config.toml"),
        "ping asked for a config file: {err}"
    );
    assert!(
        !err.starts_with("config:"),
        "ping failed as a config error: {err}"
    );
}

/// `config snapshot` logs in, so a missing or loose config stops it before any
/// socket is opened.
#[test]
fn config_list_needs_no_config_but_snapshot_checks_the_config() {
    let out = run(&["config", "list"], &[("XDG_CONFIG_HOME", NO_CONFIG)]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));

    // A machine with no config file must be told so rather than dialling a
    // default address, which ROUTWATCH_IP points at a closed port: exit 3, not 2.
    let out = run(
        &["config", "snapshot"],
        &[
            ("XDG_CONFIG_HOME", NO_CONFIG),
            ("ROUTWATCH_IP", "127.0.0.1:1"),
        ],
    );
    assert_eq!(out.status.code(), Some(3), "stderr: {}", stderr(&out));
    assert!(stderr(&out).contains("config.toml"), "{}", stderr(&out));

    let dir = std::env::temp_dir().join(format!("routwatch-it-{}-cfg-mode", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let path = TempConfig(dir.join("config.toml"));
    std::fs::write(
        &path,
        r#"[router]
ip = "127.0.0.1:1"
username = "admin"
"#,
    )
    .expect("write config");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).expect("chmod");
    let out = run(
        &[
            "--config",
            path.to_str().expect("utf-8 path"),
            "config",
            "snapshot",
        ],
        &[],
    );
    assert_eq!(out.status.code(), Some(3), "stderr: {}", stderr(&out));
    assert!(stderr(&out).contains("chmod 600"), "{}", stderr(&out));
}
