//! A closed terminal must end the session, not orphan it.
//!
//! Both screen loops wait for input between frames. A wait that a dead
//! terminal never releases turns a closed window into a process that outlives
//! its user at full speed on one core, and that process also ignores SIGTERM,
//! because the loop never reaches the check that reads the flag the handler
//! set. The tests below close the window from the outside and require the
//! child to leave by itself.
//!
//! Nothing here talks to a real router. Most live arms point at 127.0.0.1
//! with nothing listening, because the screen loop runs whether the worker
//! logged in or failed, and the loop is what is under test. The arm that
//! checks the logout and the ledger talks to `RouterStub` on loopback.
//!
//! A closed window is an ordinary end of a session, so every arm that closes
//! one also requires exit code 0.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::io::RawFd;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long the child is given to draw its first frame, and how long it is
/// given to leave once the terminal is gone. The measured exit is immediate;
/// these bounds exist so a regression fails the run instead of hanging it.
const DRAW_WINDOW: Duration = Duration::from_secs(10);
const EXIT_WINDOW: Duration = Duration::from_secs(10);

/// The cursor position query a terminal library sends at startup, and the
/// answer a terminal gives: row 1, column 1.
const QUERY: &[u8] = b"\x1b[6n";
const REPLY: &[u8] = b"\x1b[1;1R";

/// A scratch directory that removes itself, so a failed run leaves nothing in
/// the scratch tree.
struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Scratch {
        let p = std::env::temp_dir().join(format!("rw-pty-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).expect("create the scratch directory");
        Scratch(p)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The child plus the master side of its terminal. Dropping it kills the child
/// whatever the test did, so no arm can leave a spinning process behind.
struct PtyChild {
    child: Child,
    master: Option<RawFd>,
    /// Bytes the drainer has taken off the master side so far.
    drawn: Arc<AtomicU64>,
    /// Everything the child wrote to its terminal, for a test that reads the
    /// screen.
    screen: Arc<Mutex<Vec<u8>>>,
    /// Asks the drainer to let go of the master side.
    stop: Arc<AtomicBool>,
    drainer: Option<std::thread::JoinHandle<()>>,
}

impl PtyChild {
    /// Closes the terminal the child is attached to. This is what a closed
    /// window or a logout does: the slave side hangs up.
    fn hang_up(&mut self) {
        // The drainer must let go first: a `read` already in flight keeps the
        // master side open after `close`, and the slave then never sees the
        // hangup. Closing every descriptor is what a closed window does.
        self.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.drainer.take() {
            let _ = h.join();
        }
        if let Some(fd) = self.master.take() {
            unsafe { libc::close(fd) };
        }
    }

    /// Waits until the child has drawn a frame and gone quiet, as proof that
    /// it reached the wait between frames. The quiet part matters: taking the
    /// terminal away in the middle of the first frame would measure the write
    /// path, and the wait is what is under test here.
    fn wait_for_frame(&mut self) {
        let deadline = Instant::now() + DRAW_WINDOW;
        let mut last = 0u64;
        let mut quiet_since: Option<Instant> = None;
        while Instant::now() < deadline {
            let now = self.drawn.load(Ordering::SeqCst);
            if now > 0 && now == last {
                let since = quiet_since.get_or_insert_with(Instant::now);
                if since.elapsed() >= Duration::from_millis(400) {
                    return;
                }
            } else {
                quiet_since = None;
            }
            last = now;
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("the child drew no settled frame within {DRAW_WINDOW:?}: it never reached its wait");
    }

    /// The text the child has drawn so far, with the escape sequences and the
    /// spaces taken out: a terminal library moves the cursor over blank cells
    /// instead of printing them, so only the glyphs are comparable.
    fn screen_text(&self) -> String {
        let raw = self.screen.lock().expect("screen lock").clone();
        let raw = String::from_utf8_lossy(&raw);
        let mut out = String::new();
        let mut chars = raw.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '\x1b' {
                if chars.peek() == Some(&'[') {
                    chars.next();
                    for c in chars.by_ref() {
                        if c.is_ascii_alphabetic() || c == '~' {
                            break;
                        }
                    }
                } else {
                    chars.next();
                }
            } else if c != ' ' {
                out.push(c);
            }
        }
        out
    }

    /// Types the keys in one write, so the child reads them together.
    fn press(&mut self, keys: &[u8]) {
        let fd = self.master.expect("the terminal is still open");
        let n = unsafe { libc::write(fd, keys.as_ptr().cast(), keys.len()) };
        assert_eq!(
            n,
            keys.len() as isize,
            "writing the keys failed: {}",
            std::io::Error::last_os_error()
        );
    }

    /// Resizes the terminal as a window does: the ioctl signals the child.
    fn resize(&mut self, rows: u16, cols: u16) {
        let fd = self.master.expect("the terminal is still open");
        let ws = libc::winsize {
            ws_row: rows,
            ws_col: cols,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        let rc = unsafe { libc::ioctl(fd, libc::TIOCSWINSZ, &ws) };
        assert_eq!(
            rc,
            0,
            "resizing the terminal failed: {}",
            std::io::Error::last_os_error()
        );
    }

    /// Requires the child to be gone within the window and returns how it
    /// ended. On a timeout it is killed first and the test fails after, so the
    /// defect cannot hang CI.
    fn expect_gone(&mut self, what: &str) -> ExitStatus {
        let deadline = Instant::now() + EXIT_WINDOW;
        while Instant::now() < deadline {
            match self.child.try_wait().expect("wait on the child") {
                Some(status) => return status,
                None => std::thread::sleep(Duration::from_millis(50)),
            }
        }
        // What the stuck child was doing belongs in the failure: a state of
        // `R` names a spin, `S` names a wait that never returns.
        let pid = self.child.id();
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
        let state = stat
            .rsplit(')')
            .next()
            .and_then(|rest| rest.split_whitespace().next())
            .unwrap_or("?")
            .to_string();
        let _ = self.child.kill();
        let _ = self.child.wait();
        panic!(
            "{what} outlived its terminal by {EXIT_WINDOW:?} (pid {pid}, state {state}) and had to be killed"
        );
    }

    /// A closed window is an ordinary end of the session, so it exits 0. A
    /// panic on the way out exits 101 and a returned error exits with its own
    /// code; both are failures here.
    fn expect_clean_exit(&mut self, what: &str) {
        let status = self.expect_gone(what);
        assert_eq!(
            status.code(),
            Some(0),
            "{what} ended with {status} instead of a clean exit"
        );
    }

    /// How many times the child has opened its pre-draw window so far.
    fn pre_draw_marks(&self) -> usize {
        let raw = self.screen.lock().expect("screen lock");
        raw.windows(PRE_DRAW_MARK.len())
            .filter(|w| *w == PRE_DRAW_MARK)
            .count()
    }

    /// Waits until the child opens its pre-draw window `count` times in all.
    fn wait_for_pre_draw(&self, count: usize) {
        let deadline = Instant::now() + DRAW_WINDOW;
        while self.pre_draw_marks() < count {
            assert!(
                Instant::now() < deadline,
                "the child opened its pre-draw window {} of {count} times within {DRAW_WINDOW:?}",
                self.pre_draw_marks()
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for PtyChild {
    fn drop(&mut self) {
        self.hang_up();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Spawns the binary on its own pseudo terminal, as its controlling terminal,
/// in its own session. A missing `/dev/ptmx` or a refused `TIOCSCTTY` fails the
/// test with its errno: this guard is never silently skipped.
fn spawn_in_pty(args: &[&str], envs: &[(&str, &str)]) -> PtyChild {
    let mut master: libc::c_int = -1;
    let mut slave: libc::c_int = -1;
    let ws = libc::winsize {
        ws_row: 34,
        ws_col: 120,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    let rc = unsafe {
        libc::openpty(
            &mut master,
            &mut slave,
            std::ptr::null_mut(),
            std::ptr::null(),
            &ws,
        )
    };
    assert_eq!(rc, 0, "openpty failed: {}", std::io::Error::last_os_error());
    // The child must not inherit the master side. `openpty` hands back plain
    // descriptors, and an inherited one keeps the terminal open after this
    // process closes its copy, so the hangup never reaches the child and the
    // test would measure nothing.
    let marked = unsafe { libc::fcntl(master, libc::F_SETFD, libc::FD_CLOEXEC) };
    assert_eq!(
        marked,
        0,
        "marking the master side close-on-exec failed: {}",
        std::io::Error::last_os_error()
    );

    let mut cmd = Command::new(env!("CARGO_BIN_EXE_routwatch"));
    cmd.args(args);
    // A placeholder, never a real credential: the password ladder only needs a
    // value so this test does not read the machine's secret store.
    cmd.env("ROUTWATCH_PASSWORD", "test-placeholder");
    for (k, v) in envs {
        cmd.env(k, v);
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    let slave_fd = slave;
    unsafe {
        cmd.pre_exec(move || {
            if libc::setsid() < 0 {
                return Err(std::io::Error::last_os_error());
            }
            if libc::ioctl(slave_fd, libc::TIOCSCTTY, 0) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            for target in 0..3 {
                if libc::dup2(slave_fd, target) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
            }
            if slave_fd > 2 {
                libc::close(slave_fd);
            }
            Ok(())
        });
    }

    let child = cmd.spawn().expect("spawn routwatch on a pty");
    unsafe { libc::close(slave) };

    // A real terminal keeps reading. Without a drainer the master's buffer
    // fills after a few kilobytes and the child blocks inside its first full
    // frame, which would make this test measure the buffer instead of the
    // wait.
    let drawn = Arc::new(AtomicU64::new(0));
    let screen = Arc::new(Mutex::new(Vec::new()));
    let stop = Arc::new(AtomicBool::new(false));
    let counter = Arc::clone(&drawn);
    let copy = Arc::clone(&screen);
    let quit = Arc::clone(&stop);
    let drainer = std::thread::spawn(move || {
        let mut buf = [0u8; 8192];
        while !quit.load(Ordering::SeqCst) {
            let mut p = libc::pollfd {
                fd: master,
                events: libc::POLLIN,
                revents: 0,
            };
            let rc = unsafe { libc::poll(&mut p, 1, 100) };
            if rc < 0 {
                return;
            }
            if rc == 0 {
                continue;
            }
            if p.revents & libc::POLLIN != 0 {
                let n = unsafe { libc::read(master, buf.as_mut_ptr().cast(), buf.len()) };
                if n <= 0 {
                    return;
                }
                counter.fetch_add(n as u64, Ordering::SeqCst);
                copy.lock()
                    .expect("screen lock")
                    .extend_from_slice(&buf[..n as usize]);
                // A terminal answers the cursor position query; a pipe that
                // only swallows it leaves the child waiting for a reply that
                // never comes, and the test would then measure the startup
                // handshake instead of the wait between frames.
                let seen = &buf[..n as usize];
                if seen.windows(QUERY.len()).any(|w| w == QUERY) {
                    let _ = unsafe { libc::write(master, REPLY.as_ptr().cast(), REPLY.len()) };
                }
            }
            if p.revents & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL) != 0 {
                return;
            }
        }
    });

    PtyChild {
        child,
        master: Some(master),
        drawn,
        screen,
        stop,
        drainer: Some(drainer),
    }
}

/// A recording long enough that it cannot finish on its own inside the test
/// window: the arm must end because the terminal went away.
fn long_recording(dir: &Path) -> PathBuf {
    let raw = std::fs::read_to_string("fixtures/sample-snapshot.json").expect("read the fixture");
    let snap: routwatch::model::Snapshot = serde_json::from_str(&raw).expect("parse the fixture");
    let mut text = String::new();
    for i in 0..600u64 {
        let frame = routwatch::record::RecordFrame::new(1_700_000_000 + i, snap.clone());
        text.push_str(&serde_json::to_string(&frame).expect("frame json"));
        text.push('\n');
    }
    let path = dir.join("long.rwr");
    std::fs::write(&path, text).expect("write the recording");
    path
}

/// A config that resolves without a router: the address is in the loopback
/// range with nothing listening, so the worker fails and the screen loop runs,
/// which is the code under test.
fn offline_config(dir: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;

    let path = dir.join("config.toml");
    std::fs::write(
        &path,
        r#"[router]
ip = "127.0.0.1"
username = "admin"

[app]
refresh_ms = 2000
timeout_ms = 300
theme = "terminal"
view = "full"
graph_style = "dots"
budget_gb = 100
"#,
    )
    .expect("write the config");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).expect("chmod 600");
    path
}

#[test]
fn a_closed_terminal_ends_the_replay() {
    let dir = Scratch::new("replay");
    let rec = long_recording(dir.path());
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).expect("create the data home");

    let mut child = spawn_in_pty(
        &["replay", rec.to_str().expect("utf-8 path"), "--speed", "1"],
        &[
            ("XDG_DATA_HOME", data.to_str().expect("utf-8 path")),
            ("XDG_CONFIG_HOME", dir.path().to_str().expect("utf-8 path")),
        ],
    );
    child.wait_for_frame();
    child.hang_up();
    child.expect_clean_exit("the replay loop");
}

/// How often [`run_shim`] tries a script the kernel still calls busy.
const SHIM_TRIES: u32 = 20;

/// Run a freshly written script and report how many attempts it took. Another
/// test thread forking while the file is open for writing keeps a write
/// handle in its child until that child execs, so the kernel can refuse the
/// exec with ETXTBSY for that moment; only that error is tried again, any
/// other one is returned at once.
fn run_shim(shim: &Path) -> (std::io::Result<ExitStatus>, u32) {
    let mut tries = 0;
    loop {
        tries += 1;
        match Command::new(shim).status() {
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy && tries < SHIM_TRIES => {
                std::thread::sleep(Duration::from_millis(50));
            }
            other => return (other, tries),
        }
    }
}

/// A missing script is an error on the first attempt: the retry is for a busy
/// executable only.
#[test]
fn run_shim_returns_other_errors_at_once() {
    let dir = Scratch::new("shim-missing");
    let (res, tries) = run_shim(&dir.path().join("absent"));
    let err = res.expect_err("a missing script cannot run");
    assert_eq!(err.kind(), std::io::ErrorKind::NotFound);
    assert_eq!(tries, 1);
}

/// A replay draws recorded measurements and starts none. A `ping` first on
/// PATH leaves a sentinel when anything runs it; the control proves the
/// sentinel works, and the load check proves the frames, appendix included,
/// parse (a frame that failed to load would also leave the sentinel absent).
#[test]
fn a_replay_starts_no_probe() {
    use routwatch::network::radio::NetworkAppendix;
    use routwatch::network::speed::{PhaseTimeline, SpeedPhase};
    use routwatch::network::{
        MeasurePhase, MeasureSource, NetworkSample, ProbeKind, ProbeOutcome, ProbeRunId,
        ProbeTarget, TargetKind,
    };
    use std::os::unix::fs::PermissionsExt;

    let dir = Scratch::new("replay-probe");
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).expect("create the shim dir");
    let sentinel = dir.path().join("ran");
    let shim = bin.join("ping");
    std::fs::write(
        &shim,
        format!("#!/bin/sh\ntouch '{}'\nexit 0\n", sentinel.display()),
    )
    .expect("write the shim");
    std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o755)).expect("chmod");

    // Control: the shim does leave the sentinel when it runs.
    let ok = run_shim(&shim).0.expect("run the shim");
    assert!(ok.success());
    assert!(sentinel.exists(), "the control must see the sentinel");
    std::fs::remove_file(&sentinel).expect("reset the sentinel");

    let raw = std::fs::read_to_string("fixtures/sample-snapshot.json").expect("read the fixture");
    let snap: routwatch::model::Snapshot = serde_json::from_str(&raw).expect("parse the fixture");
    let mut timeline = PhaseTimeline::default();
    timeline.push(ProbeRunId(1), SpeedPhase::Download, 0, 1_000);
    let mut text = String::new();
    for i in 0..600u64 {
        let sample = NetworkSample::new(
            ProbeRunId(1),
            i as u32,
            ProbeTarget {
                kind: TargetKind::Router,
                host: "192.0.2.1".into(),
                port: None,
            },
            None,
            ProbeKind::Icmp,
            MeasureSource::Tui,
            MeasurePhase::Standalone,
            1_700_000_000_000 + i * 1_000,
            i * 1_000,
            ProbeOutcome::Success,
            Some(10.0),
        );
        let mut frame = routwatch::record::RecordFrame::new(1_700_000_000 + i, snap.clone());
        frame.network = Some(NetworkAppendix::new(vec![sample], timeline.spans.clone()));
        text.push_str(&serde_json::to_string(&frame).expect("frame json"));
        text.push('\n');
    }
    let rec = dir.path().join("probes.rwr");
    std::fs::write(&rec, text).expect("write the recording");
    let loaded = routwatch::record::load(&rec).expect("load the recording");
    assert_eq!(loaded.len(), 600);
    assert!(loaded.iter().all(|f| f
        .network
        .as_ref()
        .is_some_and(|a| a.samples.len() == 1 && a.spans.len() == 1)));

    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).expect("create the data home");
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let mut child = spawn_in_pty(
        &["replay", rec.to_str().expect("utf-8 path"), "--speed", "1"],
        &[
            ("XDG_DATA_HOME", data.to_str().expect("utf-8 path")),
            ("XDG_CONFIG_HOME", dir.path().to_str().expect("utf-8 path")),
            ("PATH", &path),
        ],
    );
    child.wait_for_frame();
    child.hang_up();
    child.expect_clean_exit("the replay loop");
    assert!(!sentinel.exists(), "a replay must not start a probe");
}

/// A recording of the fixture snapshot at `1_700_000_000 + at` for each `at`.
fn recording_at(dir: &Path, name: &str, ats: &[u64]) -> PathBuf {
    let raw = std::fs::read_to_string("fixtures/sample-snapshot.json").expect("read the fixture");
    let snap: routwatch::model::Snapshot = serde_json::from_str(&raw).expect("parse the fixture");
    let mut text = String::new();
    for at in ats {
        let frame = routwatch::record::RecordFrame::new(1_700_000_000 + at, snap.clone());
        text.push_str(&serde_json::to_string(&frame).expect("frame json"));
        text.push('\n');
    }
    let path = dir.join(format!("{name}.rwr"));
    std::fs::write(&path, text).expect("write the recording");
    path
}

/// The pace the Align evidence states for one replay of `rec` under `cfg`,
/// read off the screen the real binary drew.
fn replayed_pace(dir: &Path, cfg: &Path, rec: &Path) -> String {
    let data = dir.join("data");
    std::fs::create_dir_all(&data).expect("create the data home");
    let mut child = spawn_in_pty(
        &[
            "--config",
            cfg.to_str().expect("utf-8 path"),
            "--tab",
            "align",
            "replay",
            rec.to_str().expect("utf-8 path"),
            "--speed",
            "1",
        ],
        &[
            ("XDG_DATA_HOME", data.to_str().expect("utf-8 path")),
            ("XDG_CONFIG_HOME", dir.to_str().expect("utf-8 path")),
        ],
    );
    child.wait_for_frame();
    let text = child.screen_text();
    child.hang_up();
    child.expect_clean_exit("the replay loop");
    let at = text
        .find("every")
        .expect("the Align evidence states a pace");
    text[at..].chars().take_while(|c| *c != '│').collect()
}

/// The config polls every 2 s; each recording carries its own pace, and the
/// replay judges its radio evidence by the recording. A recording too short
/// to have a pace keeps the config's.
#[test]
fn a_replay_paces_by_the_recording_not_the_refresh() {
    let dir = Scratch::new("pace");
    let cfg = offline_config(dir.path());
    let irregular = [0, 3, 6, 10, 13, 16, 19, 23, 26, 29, 32, 36, 39, 42];
    let gap: Vec<u64> = (0..20).chain(300..320).collect();
    let cases: [(&str, Vec<u64>, &str); 4] = [
        ("regular", (0..40).collect(), "every1.0s"),
        ("irregular", irregular.to_vec(), "every3.0s"),
        ("gap", gap, "every1.0s"),
        ("short", vec![0], "every2.0s"),
    ];
    for (name, ats, want) in cases {
        let rec = recording_at(dir.path(), name, &ats);
        let got = replayed_pace(dir.path(), &cfg, &rec);
        assert_eq!(got, want, "{name}");
    }
}

/// A replay rebuilds CELLS SEEN from its own frames, in memory: the live
/// catalog on disk is neither shown nor written.
#[test]
fn a_replay_never_writes_the_live_cell_catalog() {
    let dir = Scratch::new("replay-cells");
    let data = dir.path().join("data");
    let catalog = data.join("routwatch").join("cells.json");
    std::fs::create_dir_all(catalog.parent().expect("parent")).expect("create the data home");
    let live = r#"[{"band":"B7","pci":999,"earfcn_dl":3100,"earfcn_ul":null,"tac":null,"first_seen":1600000000,"last_seen":1600000000,"rows":1,"best_sinr":null,"best_sinr_at":null,"earfcn_unknown":false}]"#;
    std::fs::write(&catalog, live).expect("seed the live catalog");
    let (seeded, warn) = routwatch::cells::read_records(&catalog);
    assert_eq!(
        (seeded.len(), warn),
        (1, None),
        "the seed is a valid catalog"
    );

    let rec = recording_at(dir.path(), "cells", &(0..40).collect::<Vec<_>>());
    let mut child = spawn_in_pty(
        &[
            "--tab",
            "align",
            "replay",
            rec.to_str().expect("utf-8 path"),
            "--speed",
            "1",
        ],
        &[
            ("XDG_DATA_HOME", data.to_str().expect("utf-8 path")),
            ("XDG_CONFIG_HOME", dir.path().to_str().expect("utf-8 path")),
        ],
    );
    child.wait_for_frame();
    let text = child.screen_text();
    child.hang_up();
    child.expect_clean_exit("the replay loop");

    let at = text.rfind("CELLSSEEN").expect("the ledger is drawn");
    let ledger = &text[at..];
    assert!(ledger.contains("B1481100"), "the replayed cell: {ledger}");
    assert!(
        !ledger.contains("999"),
        "the live catalog leaked in: {ledger}"
    );
    assert_eq!(
        std::fs::read_to_string(&catalog).expect("read the catalog"),
        live,
        "a replay must not write the live catalog"
    );
    let files: Vec<_> = walk(&data);
    assert_eq!(files, vec![catalog], "a replay adds no file");
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).expect("read the dir").flatten() {
        let path = entry.path();
        if path.is_dir() {
            out.extend(walk(&path));
        } else {
            out.push(path);
        }
    }
    out
}

#[test]
fn the_screen_loop_leaves_when_the_terminal_hangs_up() {
    let dir = Scratch::new("tui");
    let cfg = offline_config(dir.path());
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).expect("create the data home");

    let mut child = spawn_in_pty(
        &["--config", cfg.to_str().expect("utf-8 path")],
        &[
            ("XDG_DATA_HOME", data.to_str().expect("utf-8 path")),
            ("XDG_CONFIG_HOME", dir.path().to_str().expect("utf-8 path")),
        ],
    );
    child.wait_for_frame();
    child.hang_up();
    child.expect_clean_exit("the screen loop");
}

/// Milliseconds a debug build waits between its own look at the terminal and the
/// event library's poll. The hangup lands in there on every run; without the
/// watchdog both loops then spin and ignore SIGTERM (crossterm 0.29, measured
/// 2026-12-25). How often chance alone hits that window is unverified.
const RACE_WINDOW: (&str, &str) = ("ROUTWATCH_RACE_WINDOW_MS", "200");

#[test]
fn the_replay_leaves_when_the_terminal_hangs_up_inside_the_window() {
    let dir = Scratch::new("replay-window");
    let rec = long_recording(dir.path());
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).expect("create the data home");

    let mut child = spawn_in_pty(
        &["replay", rec.to_str().expect("utf-8 path"), "--speed", "1"],
        &[
            ("XDG_DATA_HOME", data.to_str().expect("utf-8 path")),
            ("XDG_CONFIG_HOME", dir.path().to_str().expect("utf-8 path")),
            RACE_WINDOW,
        ],
    );
    child.wait_for_frame();
    child.hang_up();
    child.expect_clean_exit("the replay loop with the hangup inside the window");
}

#[test]
fn the_screen_loop_leaves_when_the_terminal_hangs_up_inside_the_window() {
    let dir = Scratch::new("tui-window");
    let cfg = offline_config(dir.path());
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).expect("create the data home");

    let mut child = spawn_in_pty(
        &["--config", cfg.to_str().expect("utf-8 path")],
        &[
            ("XDG_DATA_HOME", data.to_str().expect("utf-8 path")),
            ("XDG_CONFIG_HOME", dir.path().to_str().expect("utf-8 path")),
            RACE_WINDOW,
        ],
    );
    child.wait_for_frame();
    child.hang_up();
    child.expect_clean_exit("the screen loop with the hangup inside the window");
}

/// crossterm 0.29 (measured 2026-12-25) delivers the resize with no byte on the
/// terminal, so the paused loop has to ask it even when `poll(2)` is quiet.
#[test]
fn a_resize_while_paused_redraws() {
    let dir = Scratch::new("resize-paused");
    let rec = long_recording(dir.path());
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).expect("create the data home");

    let mut child = spawn_in_pty(
        &["replay", rec.to_str().expect("utf-8 path"), "--speed", "1"],
        &[
            ("XDG_DATA_HOME", data.to_str().expect("utf-8 path")),
            ("XDG_CONFIG_HOME", dir.path().to_str().expect("utf-8 path")),
        ],
    );
    child.wait_for_frame();
    child.press(b" ");
    child.wait_for_frame();
    let before = child.drawn.load(Ordering::SeqCst);
    child.resize(40, 100);
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if child.drawn.load(Ordering::SeqCst) > before {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("a paused replay did not redraw after a resize");
}

/// crossterm 0.29 (measured 2026-12-25) reads both bytes at once and keeps the
/// second key, so nothing is left on the terminal to announce it.
#[test]
fn two_keys_in_one_write_both_arrive() {
    let dir = Scratch::new("two-keys");
    let rec = long_recording(dir.path());
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).expect("create the data home");

    let mut child = spawn_in_pty(
        &["replay", rec.to_str().expect("utf-8 path"), "--speed", "1"],
        &[
            ("XDG_DATA_HOME", data.to_str().expect("utf-8 path")),
            ("XDG_CONFIG_HOME", dir.path().to_str().expect("utf-8 path")),
        ],
    );
    child.wait_for_frame();
    // `5` selects a tab and `q` ends the replay; only the second one can end
    // it, so an exit proves both were handled.
    child.press(b"5q");
    child.expect_clean_exit("the replay after two keys in one write");
}

// ------------------------------------------------------- the pre-draw window

/// Milliseconds a debug build holds between deciding to draw and drawing. The
/// test hangs up when it reads the marker the hold writes first, so the hold
/// only has to outlast the test's reaction: the drainer's 100 ms poll in
/// `spawn_in_pty`, which `hang_up` waits for, and the close.
const PRE_DRAW_WINDOW: (&str, &str) = ("ROUTWATCH_PRE_DRAW_MS", "1000");

/// The marker the hold writes before it sleeps: an APC string, which a
/// terminal swallows without drawing anything.
const PRE_DRAW_MARK: &[u8] = b"\x1b_routwatch-pre-draw\x1b\\";

/// A loopback router that answers the login handshake and the logout, and
/// whose traffic counters grow on every read, so each snapshot moves the usage
/// ledger. Any other path answers an empty document.
struct RouterStub {
    addr: String,
    log: Arc<Mutex<Vec<(String, String)>>>,
    traffic_reads: Arc<AtomicU64>,
    stop: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl RouterStub {
    fn start() -> RouterStub {
        const SES_DOC: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?><response><SesInfo>SessionID=stub-session</SesInfo><TokInfo>stub-token</TokInfo></response>";
        const OK_DOC: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?><response>OK</response>";
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind the stub");
        let addr = listener.local_addr().expect("stub address").to_string();
        let log = Arc::new(Mutex::new(Vec::new()));
        let traffic_reads = Arc::new(AtomicU64::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let (seen, reads, halt) = (
            Arc::clone(&log),
            Arc::clone(&traffic_reads),
            Arc::clone(&stop),
        );
        let handle = std::thread::spawn(move || {
            for conn in listener.incoming() {
                if halt.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(mut stream) = conn else { continue };
                let Some((method, path)) = stub_request(&mut stream) else {
                    continue;
                };
                let body = match path.as_str() {
                    "/api/webserver/SesTokInfo" => SES_DOC.to_string(),
                    "/api/user/login" | "/api/user/logout" => OK_DOC.to_string(),
                    "/api/monitoring/traffic-statistics" => {
                        // Both totals: a document without one of them is
                        // a read the ledger skips.
                        let n = reads.fetch_add(1, Ordering::SeqCst) + 1;
                        format!(
                            "<response><TotalDownload>{}</TotalDownload><TotalUpload>{}</TotalUpload></response>",
                            n * 1_000_000,
                            n * 1_000
                        )
                    }
                    _ => "<response/>".to_string(),
                };
                seen.lock().expect("stub log").push((method, path));
                let reply = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(reply.as_bytes());
                let _ = stream.flush();
            }
        });
        RouterStub {
            addr,
            log,
            traffic_reads,
            stop,
            handle: Some(handle),
        }
    }

    fn traffic_reads(&self) -> u64 {
        self.traffic_reads.load(Ordering::SeqCst)
    }

    fn posts(&self) -> Vec<String> {
        let log = self.log.lock().expect("stub log");
        log.iter()
            .filter(|(m, _)| m == "POST")
            .map(|(_, p)| p.clone())
            .collect()
    }
}

impl Drop for RouterStub {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // Unblocks `accept`; the thread then reads the flag and leaves.
        let _ = TcpStream::connect(&self.addr);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

/// Method and path of one request, with its body read off the socket so the
/// client never sees its request cut short.
fn stub_request(stream: &mut TcpStream) -> Option<(String, String)> {
    let mut raw = Vec::new();
    let mut chunk = [0u8; 1024];
    let head_end = loop {
        let n = stream.read(&mut chunk).ok()?;
        if n == 0 {
            return None;
        }
        raw.extend_from_slice(&chunk[..n]);
        if let Some(at) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            break at + 4;
        }
    };
    let head = String::from_utf8_lossy(&raw[..head_end]).to_string();
    let mut lines = head.lines();
    let mut first = lines.next()?.split_whitespace();
    let method = first.next()?.to_string();
    let path = first.next()?.to_string();
    let want: usize = lines
        .find(|l| l.to_ascii_lowercase().starts_with("content-length:"))
        .and_then(|l| l.split_once(':').and_then(|(_, v)| v.trim().parse().ok()))
        .unwrap_or(0);
    let mut body = raw.len() - head_end;
    while body < want {
        let n = stream.read(&mut chunk).ok()?;
        if n == 0 {
            break;
        }
        body += n;
    }
    Some((method, path))
}

/// A config for the stub: its loopback address, the fastest poll the worker
/// takes, and the 0600 mode a live run requires of its config file.
fn stub_config(dir: &Path, addr: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;

    let path = dir.join("config.toml");
    std::fs::write(
        &path,
        format!(
            r#"[router]
ip = "{addr}"
username = "admin"

[app]
refresh_ms = 500
timeout_ms = 1000
theme = "terminal"
view = "full"
graph_style = "dots"
budget_gb = 100
"#
        ),
    )
    .expect("write the config");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).expect("chmod 600");
    path
}

/// Waits for `ready` to hold, or fails the test naming `what`.
fn wait_until(what: &str, mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + DRAW_WINDOW;
    while !ready() {
        assert!(Instant::now() < deadline, "{what} within {DRAW_WINDOW:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A hangup that lands between the decision to draw and the draw makes the
/// draw fail. The session still leaves through its ordinary exit: the worker
/// logs out, and the samples taken since the last periodic save reach the
/// ledger.
#[test]
#[cfg_attr(
    not(debug_assertions),
    ignore = "the pre-draw window exists in debug builds only"
)]
fn a_hangup_just_before_a_draw_logs_out_and_saves_the_ledger() {
    let dir = Scratch::new("pre-draw");
    let stub = RouterStub::start();
    let cfg = stub_config(dir.path(), &stub.addr);
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).expect("create the data home");
    let ledger = data.join("routwatch").join("usage.json");

    let mut child = spawn_in_pty(
        &["--config", cfg.to_str().expect("utf-8 path")],
        &[
            ("XDG_DATA_HOME", data.to_str().expect("utf-8 path")),
            ("XDG_CONFIG_HOME", dir.path().to_str().expect("utf-8 path")),
            PRE_DRAW_WINDOW,
        ],
    );
    // The first sample is saved at once; later ones wait for the periodic
    // save, so only the exit path can write them.
    wait_until("the first ledger save", || {
        routwatch::usage::load(&ledger).last_dl > 0
    });
    let saved = routwatch::usage::load(&ledger).last_dl;
    // Two more reads: the one after the save has been handed to the screen
    // before the second starts, and the next window opens after a pass that
    // took it.
    let reads = stub.traffic_reads();
    wait_until("two more traffic reads", || {
        stub.traffic_reads() >= reads + 2
    });
    child.wait_for_pre_draw(child.pre_draw_marks() + 1);
    child.hang_up();
    child.expect_clean_exit("the screen loop with the hangup before a draw");

    assert!(
        stub.posts().iter().any(|p| p == "/api/user/logout"),
        "the worker never logged out: {:?}",
        stub.posts()
    );
    let last = routwatch::usage::load(&ledger).last_dl;
    assert!(
        last > saved,
        "the ledger kept {last}, the value of the first save, not a later sample"
    );
}

/// The same hangup in a replay, after a frame has been drawn.
#[test]
#[cfg_attr(
    not(debug_assertions),
    ignore = "the pre-draw window exists in debug builds only"
)]
fn a_hangup_just_before_a_replay_draw_exits_cleanly() {
    let dir = Scratch::new("replay-pre-draw");
    let rec = long_recording(dir.path());
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).expect("create the data home");

    let mut child = spawn_in_pty(
        &["replay", rec.to_str().expect("utf-8 path"), "--speed", "1"],
        &[
            ("XDG_DATA_HOME", data.to_str().expect("utf-8 path")),
            ("XDG_CONFIG_HOME", dir.path().to_str().expect("utf-8 path")),
            PRE_DRAW_WINDOW,
        ],
    );
    child.wait_for_pre_draw(2);
    child.hang_up();
    child.expect_clean_exit("the replay with the hangup before a draw");
}
