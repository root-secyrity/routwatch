//! Bounded probe processes: every probe has a deadline, a cancel flag, a cap
//! on what it may print and a slot in a fixed-size supervisor, and it is reaped
//! before its result is returned.

use super::{AddrFamily, ProbeOutcome, ProbeState};
use std::io::{self, Read};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The most probes this process runs at once. A request past it is refused
/// with a note, so a held key cannot fork an unbounded number of `ping`s.
pub const PROBE_SLOTS: usize = 4;

/// The most bytes kept from each of stdout and stderr.
pub const OUTPUT_CAP: usize = 64 * 1024;

/// How often the runner checks the child, the deadline and the cancel flag.
const POLL: Duration = Duration::from_millis(10);

/// Counts running probes and refuses one past its limit.
#[derive(Debug, Clone)]
pub struct ProbeSupervisor {
    limit: usize,
    used: Arc<AtomicUsize>,
}

/// A held slot; dropping it frees the slot, whichever way the probe ended.
#[derive(Debug)]
pub struct ProbeSlot {
    used: Arc<AtomicUsize>,
}

impl Drop for ProbeSlot {
    fn drop(&mut self) {
        self.used.fetch_sub(1, Ordering::AcqRel);
    }
}

impl ProbeSupervisor {
    pub fn new(limit: usize) -> ProbeSupervisor {
        ProbeSupervisor {
            limit,
            used: Arc::new(AtomicUsize::new(0)),
        }
    }

    /// A slot when one is free, `None` when `limit` probes already run.
    pub fn try_acquire(&self) -> Option<ProbeSlot> {
        let mut now = self.used.load(Ordering::Acquire);
        loop {
            if now >= self.limit {
                return None;
            }
            match self
                .used
                .compare_exchange(now, now + 1, Ordering::AcqRel, Ordering::Acquire)
            {
                Ok(_) => {
                    return Some(ProbeSlot {
                        used: Arc::clone(&self.used),
                    })
                }
                Err(seen) => now = seen,
            }
        }
    }

    pub fn in_use(&self) -> usize {
        self.used.load(Ordering::Acquire)
    }

    /// A slot is free now; another thread may still take it first.
    pub fn has_room(&self) -> bool {
        self.in_use() < self.limit
    }
}

/// What a bounded run left behind.
#[derive(Debug)]
pub struct BoundedOutput {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    /// True when either stream printed more than [`OUTPUT_CAP`].
    pub truncated: bool,
    /// `None` when the process never started.
    pub status: Option<ExitStatus>,
    /// Completed (it exited on its own, any status), TimedOut, Cancelled, or
    /// Failed when it could not be started.
    pub ended: ProbeState,
    pub spawn_error: Option<io::Error>,
    pub pid: Option<u32>,
    pub elapsed: Duration,
}

impl BoundedOutput {
    /// The outcome when the run did not produce output worth parsing.
    pub fn failure_outcome(&self) -> Option<ProbeOutcome> {
        match self.ended {
            ProbeState::TimedOut => Some(ProbeOutcome::Timeout),
            ProbeState::Cancelled => Some(ProbeOutcome::Cancelled),
            ProbeState::Failed => Some(
                self.spawn_error
                    .as_ref()
                    .map(classify_io)
                    .unwrap_or(ProbeOutcome::InternalError),
            ),
            _ => None,
        }
    }

    /// stdout then stderr as text, for parsers that read both.
    pub fn text(&self) -> String {
        let mut s = String::from_utf8_lossy(&self.stdout).into_owned();
        s.push('\n');
        s.push_str(&String::from_utf8_lossy(&self.stderr));
        s
    }
}

/// Map an I/O error to a probe outcome. A missing binary is a tool problem,
/// never loss.
pub fn classify_io(e: &io::Error) -> ProbeOutcome {
    match e.kind() {
        io::ErrorKind::TimedOut => ProbeOutcome::Timeout,
        io::ErrorKind::ConnectionRefused => ProbeOutcome::ConnectionRefused,
        io::ErrorKind::PermissionDenied => ProbeOutcome::PermissionDenied,
        io::ErrorKind::NotFound => ProbeOutcome::ToolUnavailable,
        io::ErrorKind::HostUnreachable | io::ErrorKind::NetworkUnreachable => {
            ProbeOutcome::Unreachable
        }
        _ => ProbeOutcome::InternalError,
    }
}

#[cfg(unix)]
fn capture_pair() -> io::Result<(std::os::unix::net::UnixStream, Stdio)> {
    let (read, write) = std::os::unix::net::UnixStream::pair()?;
    read.set_nonblocking(true)?;
    Ok((read, Stdio::from(std::os::fd::OwnedFd::from(write))))
}

/// Limit each turn even if the child never stops writing.
#[cfg(unix)]
fn drain_capture(stream: &mut impl Read, kept: &mut Vec<u8>, over: &mut bool) -> io::Result<bool> {
    let mut buf = [0; 8192];
    for _ in 0..16 {
        match stream.read(&mut buf) {
            Ok(0) => return Ok(true),
            Ok(n) => {
                let room = OUTPUT_CAP.saturating_sub(kept.len());
                *over |= n > room;
                kept.extend_from_slice(&buf[..n.min(room)]);
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(false)
}

#[cfg(not(unix))]
fn capped_reader<R: Read + Send + 'static>(mut r: R) -> std::thread::JoinHandle<(Vec<u8>, bool)> {
    std::thread::spawn(move || {
        let mut kept = Vec::new();
        let mut over = false;
        let mut buf = [0u8; 8192];
        loop {
            match r.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    let room = OUTPUT_CAP.saturating_sub(kept.len());
                    if n > room {
                        over = true;
                    }
                    kept.extend_from_slice(&buf[..n.min(room)]);
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
        (kept, over)
    })
}

#[cfg(unix)]
fn own_group(cmd: &mut Command) {
    use std::os::unix::process::CommandExt;
    cmd.process_group(0);
}

#[cfg(not(unix))]
fn own_group(_cmd: &mut Command) {}

/// Kill the child and anything it started in its group, so no grandchild keeps
/// the pipes open past the deadline.
fn kill_tree(child: &mut Child) {
    #[cfg(unix)]
    {
        let pid = child.id() as libc::pid_t;
        // SAFETY: kill(2) with a negative pid signals the group the child leads
        // (`process_group(0)` above); it touches no memory.
        unsafe {
            libc::kill(-pid, libc::SIGKILL);
        }
    }
    let _ = child.kill();
}

/// Run `cmd` with no stdin, capped output, a `deadline` and a `cancel` flag.
/// Returns only after the child is reaped, whichever way it ended.
pub fn run_bounded(cmd: Command, deadline: Duration, cancel: &AtomicBool) -> BoundedOutput {
    run_until(cmd, deadline, || cancel.load(Ordering::Acquire))
}

pub(crate) fn run_until(
    mut cmd: Command,
    deadline: Duration,
    stopped: impl Fn() -> bool,
) -> BoundedOutput {
    let started = Instant::now();
    let failed = |e| BoundedOutput {
        stdout: Vec::new(),
        stderr: Vec::new(),
        truncated: false,
        status: None,
        ended: ProbeState::Failed,
        spawn_error: Some(e),
        pid: None,
        elapsed: started.elapsed(),
    };
    if stopped() || deadline.is_zero() {
        return BoundedOutput {
            ended: if stopped() {
                ProbeState::Cancelled
            } else {
                ProbeState::TimedOut
            },
            spawn_error: None,
            ..failed(io::ErrorKind::Interrupted.into())
        };
    }
    cmd.stdin(Stdio::null());
    #[cfg(unix)]
    let (mut out, mut err) = {
        let ((out, w1), (err, w2)) = match capture_pair().and_then(|p| Ok((p, capture_pair()?))) {
            Ok(p) => p,
            Err(e) => return failed(e),
        };
        cmd.stdout(w1).stderr(w2);
        (out, err)
    };
    #[cfg(not(unix))]
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    own_group(&mut cmd);
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return failed(e),
    };
    drop(cmd);
    let pid = child.id();
    #[cfg(unix)]
    let (mut stdout, mut stderr, mut o1, mut o2) = (Vec::new(), Vec::new(), false, false);
    #[cfg(not(unix))]
    let (out, err) = (
        child.stdout.take().map(capped_reader),
        child.stderr.take().map(capped_reader),
    );
    let (ended, status) = loop {
        let mut stop = if stopped() {
            Some(ProbeState::Cancelled)
        } else if started.elapsed() >= deadline {
            Some(ProbeState::TimedOut)
        } else {
            None
        };
        if stop.is_none() {
            // Do not reap the group leader until both outputs close. Its pid
            // must remain reserved if a descendant holds a writer open.
            #[cfg(unix)]
            let closed = match (
                drain_capture(&mut out, &mut stdout, &mut o1),
                drain_capture(&mut err, &mut stderr, &mut o2),
            ) {
                (Ok(a), Ok(b)) => a && b,
                _ => {
                    stop = Some(ProbeState::Failed);
                    false
                }
            };
            #[cfg(not(unix))]
            let closed = true;
            if closed {
                match child.try_wait() {
                    Ok(Some(s)) => break (ProbeState::Completed, Some(s)),
                    Ok(None) => (),
                    Err(_) => stop = Some(ProbeState::Failed),
                }
            }
        }
        if let Some(reason) = stop {
            kill_tree(&mut child);
            break (reason, child.wait().ok());
        }
        std::thread::sleep(POLL.min(deadline.saturating_sub(started.elapsed())));
    };
    #[cfg(not(unix))]
    let (stdout, o1) = out.and_then(|h| h.join().ok()).unwrap_or_default();
    #[cfg(not(unix))]
    let (stderr, o2) = err.and_then(|h| h.join().ok()).unwrap_or_default();
    BoundedOutput {
        stdout,
        stderr,
        truncated: o1 || o2,
        status,
        ended,
        spawn_error: None,
        pid: Some(pid),
        elapsed: started.elapsed(),
    }
}

/// One echo request read from a `ping` transcript.
#[derive(Debug, Clone, PartialEq)]
pub struct PingAttempt {
    /// One-based, whichever numbering the tool printed.
    pub seq: u32,
    pub outcome: ProbeOutcome,
    /// Present only on `Success`.
    pub rtt_ms: Option<f64>,
    /// The address the tool resolved the target to, from its header line.
    pub addr: Option<String>,
}

fn field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    line.split_whitespace()
        .find_map(|w| w.strip_prefix(key))
        .map(|v| v.trim_end_matches([':', ',']))
}

/// The address in a header such as `PING host (192.0.2.1) 56(84) bytes` or
/// BusyBox's `PING host (192.0.2.1): 56 data bytes`.
fn header_addr(text: &str) -> Option<String> {
    let line = text.lines().find(|l| l.starts_with("PING "))?;
    let open = line.find('(')?;
    let close = open + line[open..].find(')')?;
    let addr = &line[open + 1..close];
    (AddrFamily::of(addr) != AddrFamily::Unknown).then(|| addr.to_string())
}

/// Read a `ping -c count` transcript one attempt at a time.
///
/// iputils numbers `icmp_seq=` from 1 and BusyBox numbers `seq=` from 0; both
/// are read here as one-based. Only a transmitted attempt can be a no-reply.
/// A `From ... Unreachable` line is unreachable, and a
/// duplicate reply is not counted twice. When the tool says the name did not
/// resolve or the send was refused, an attempt with no reply line carries that
/// outcome instead of no-reply, header or not, because nothing left this host.
pub fn parse_ping_attempts(text: &str, count: u32) -> Vec<PingAttempt> {
    let addr = header_addr(text);
    let lower = text.to_ascii_lowercase();
    let local = if addr.is_none()
        && (lower.contains("unknown host")
            || lower.contains("name or service not known")
            || lower.contains("bad address")
            || lower.contains("temporary failure in name resolution")
            || lower.contains("no address associated"))
    {
        Some(ProbeOutcome::ResolutionFailed)
    } else if lower.contains("operation not permitted") || lower.contains("permission denied") {
        Some(ProbeOutcome::PermissionDenied)
    } else {
        None
    };
    let sent = text
        .lines()
        .find_map(|l| {
            l.trim()
                .split_once(" packets transmitted")
                .and_then(|(n, _)| n.parse::<usize>().ok())
        })
        .unwrap_or(0);
    let busybox = !text.contains("icmp_seq=") && text.contains(" seq=");
    let mut seen: Vec<Option<(ProbeOutcome, Option<f64>)>> = vec![None; count as usize];
    for line in text.lines() {
        let raw = field(line, "icmp_seq=").or_else(|| field(line, "seq="));
        let Some(n) = raw.and_then(|v| v.parse::<u32>().ok()) else {
            continue;
        };
        let seq = if busybox { n.saturating_add(1) } else { n };
        if seq == 0 || seq > count {
            continue;
        }
        let slot = &mut seen[(seq - 1) as usize];
        if line.contains("Unreachable") || line.contains("unreachable") {
            if slot.is_none() {
                *slot = Some((ProbeOutcome::Unreachable, None));
            }
            continue;
        }
        let time = field(line, "time=")
            .map(|v| v.trim_end_matches("ms"))
            .and_then(|v| v.parse::<f64>().ok());
        if let Some(t) = time {
            if !matches!(slot, Some((ProbeOutcome::Success, _))) {
                *slot = Some((ProbeOutcome::Success, Some(t)));
            }
        }
    }
    seen.into_iter()
        .enumerate()
        .map(|(i, got)| {
            let absent = if i < sent {
                ProbeOutcome::NoReply
            } else {
                ProbeOutcome::InternalError
            };
            let (outcome, rtt_ms) = got.unwrap_or((local.unwrap_or(absent), None));
            PingAttempt {
                seq: i as u32 + 1,
                outcome,
                rtt_ms,
                addr: addr.clone(),
            }
        })
        .collect()
}

/// Refuse a target that is not a plain host name or address before any
/// process starts: a leading `-` would be read by `ping` as an option.
pub fn validate_target(host: &str) -> Result<(), String> {
    if host.is_empty() {
        return Err("no host given".into());
    }
    if host.starts_with('-') {
        return Err(format!(
            "refusing target {host:?}: it starts with '-' and ping would read it as an option"
        ));
    }
    if host.len() > 253 {
        return Err(format!(
            "refusing target: {} characters, a host name has at most 253",
            host.len()
        ));
    }
    if let Some(c) = host
        .chars()
        .find(|c| !(c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '_' | '%')))
    {
        return Err(format!(
            "refusing target {host:?}: {c:?} is not part of a host name or address"
        ));
    }
    Ok(())
}

/// The default gateway of this host from the text of `/proc/net/route`: the
/// up, gatewayed default route with the lowest metric. `None` when there is
/// no such route. Never read from the router's own answers.
pub fn host_gateway(route_table: &str) -> Option<std::net::Ipv4Addr> {
    default_route(route_table).map(|(_, ip)| ip)
}

pub fn default_route(route_table: &str) -> Option<(&str, std::net::Ipv4Addr)> {
    const RTF_UP: u32 = 0x1;
    const RTF_GATEWAY: u32 = 0x2;
    route_table
        .lines()
        .skip(1)
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            if f.len() < 8 {
                return None;
            }
            let dest = u32::from_str_radix(f[1], 16).ok()?;
            let gw = u32::from_str_radix(f[2], 16).ok()?;
            let flags = u32::from_str_radix(f[3], 16).ok()?;
            let metric: u32 = f[6].parse().ok()?;
            let mask = u32::from_str_radix(f[7], 16).ok()?;
            let default = dest == 0 && mask == 0;
            let usable = flags & RTF_UP != 0 && flags & RTF_GATEWAY != 0 && gw != 0;
            // The kernel prints the address in host byte order of a
            // little-endian u32, so the first octet is the low byte.
            (default && usable)
                .then(|| (metric, (f[0], std::net::Ipv4Addr::from(gw.to_le_bytes()))))
        })
        .min_by_key(|(m, _)| *m)
        .map(|(_, a)| a)
}

fn remaining(
    start: Instant,
    timeout: Duration,
    cancel: &AtomicBool,
) -> Result<Duration, ProbeOutcome> {
    if cancel.load(Ordering::Acquire) {
        return Err(ProbeOutcome::Cancelled);
    }
    timeout
        .checked_sub(start.elapsed())
        .filter(|t| !t.is_zero())
        .ok_or(ProbeOutcome::Timeout)
}

/// The physical permit belongs to the system lookup, not to its waiter. A
/// retired receiver cannot deliver a late answer to a later operation.
fn resolve_bounded(
    gate: &ProbeSupervisor,
    start: Instant,
    timeout: Duration,
    cancel: &AtomicBool,
    lookup: impl FnOnce() -> Option<std::net::SocketAddr> + Send + 'static,
) -> Result<std::net::SocketAddr, ProbeOutcome> {
    use std::sync::mpsc::{sync_channel, RecvTimeoutError};
    remaining(start, timeout, cancel)?;
    let permit = gate.try_acquire().ok_or(ProbeOutcome::NotMeasured)?;
    let (tx, rx) = sync_channel(1);
    std::thread::Builder::new()
        .name("routwatch-resolve".into())
        .spawn(move || {
            let answer = lookup();
            drop(permit);
            let _ = tx.send(answer);
        })
        .map_err(|_| ProbeOutcome::InternalError)?;
    loop {
        let wait = remaining(start, timeout, cancel)?.min(POLL);
        let reply = rx.recv_timeout(wait);
        remaining(start, timeout, cancel)?;
        match reply {
            Ok(addr) => return addr.ok_or(ProbeOutcome::ResolutionFailed),
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return Err(ProbeOutcome::InternalError),
        }
    }
}

/// Time the handshake only. Resolution and connection share a deadline.
pub fn tcp_connect_probe(
    host: &str,
    port: u16,
    timeout: Duration,
) -> (ProbeOutcome, Option<f64>, Option<String>) {
    tcp_connect_cancel(host, port, timeout, &AtomicBool::new(false))
}

/// Call on a probe worker. System lookup can outlive cancellation, and a
/// connect in progress can hold the worker for the rest of its budget.
pub fn tcp_connect_cancel(
    host: &str,
    port: u16,
    timeout: Duration,
    cancel: &AtomicBool,
) -> (ProbeOutcome, Option<f64>, Option<String>) {
    use std::net::{SocketAddr, ToSocketAddrs};
    static DNS: std::sync::LazyLock<ProbeSupervisor> =
        std::sync::LazyLock::new(|| ProbeSupervisor::new(1));
    let start = Instant::now();
    let bare = host
        .strip_prefix('[')
        .and_then(|v| v.strip_suffix(']'))
        .unwrap_or(host);
    if let Err(e) = validate_target(bare) {
        return (ProbeOutcome::InternalError, None, Some(e));
    }
    let addr = if let Ok(ip) = bare.parse() {
        SocketAddr::new(ip, port)
    } else {
        let name = bare.to_owned();
        match resolve_bounded(&DNS, start, timeout, cancel, move || {
            (name.as_str(), port).to_socket_addrs().ok()?.next()
        }) {
            Ok(a) => a,
            Err(o) => return (o, None, None),
        }
    };
    let budget = match remaining(start, timeout, cancel) {
        Ok(d) => d,
        Err(o) => return (o, None, None),
    };
    let began = Instant::now();
    let result = std::net::TcpStream::connect_timeout(&addr, budget);
    let ms = began.elapsed().as_secs_f64() * 1000.0;
    if let Err(o) = remaining(start, timeout, cancel) {
        return (o, None, None);
    }
    let peer = Some(addr.ip().to_string());
    match result {
        Ok(_) => (ProbeOutcome::Success, Some(ms), peer),
        Err(e) if e.kind() == io::ErrorKind::WouldBlock => (ProbeOutcome::Timeout, None, peer),
        Err(e) => (classify_io(&e), None, peer),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gone(pid: u32) -> bool {
        !std::path::Path::new(&format!("/proc/{pid}")).exists()
    }

    const IPUTILS_V4: &str = "PING 192.0.2.1 (192.0.2.1) 56(84) bytes of data.
64 bytes from 192.0.2.1: icmp_seq=1 ttl=57 time=11.2 ms
64 bytes from 192.0.2.1: icmp_seq=3 ttl=57 time=13.4 ms
64 bytes from 192.0.2.1: icmp_seq=3 ttl=57 time=99.0 ms (DUP!)

--- 192.0.2.1 ping statistics ---
4 packets transmitted, 2 received, +1 duplicates, 50% packet loss, time 3004ms
rtt min/avg/max/mdev = 11.2/12.3/13.4/1.1 ms
";

    const IPUTILS_V6: &str = "PING 2001:db8::1 (2001:db8::1) 56 data bytes
64 bytes from 2001:db8::1: icmp_seq=1 ttl=58 time=20.5 ms
From 2001:db8::fe icmp_seq=2 Destination unreachable: Address unreachable
3 packets transmitted, 1 received, 66% packet loss
";

    const BUSYBOX: &str = "PING 192.0.2.1 (192.0.2.1): 56 data bytes
64 bytes from 192.0.2.1: seq=0 ttl=57 time=9.875 ms
64 bytes from 192.0.2.1: seq=2 ttl=57 time=10.125 ms

--- 192.0.2.1 ping statistics ---
3 packets transmitted, 2 packets received, 33% packet loss
";

    #[test]
    fn iputils_v4_reads_per_attempt_and_ignores_a_duplicate() {
        let a = parse_ping_attempts(IPUTILS_V4, 4);
        let got: Vec<_> = a.iter().map(|x| (x.seq, x.outcome, x.rtt_ms)).collect();
        assert_eq!(
            got,
            vec![
                (1, ProbeOutcome::Success, Some(11.2)),
                (2, ProbeOutcome::NoReply, None),
                (3, ProbeOutcome::Success, Some(13.4)),
                (4, ProbeOutcome::NoReply, None),
            ]
        );
        assert_eq!(a[0].addr.as_deref(), Some("192.0.2.1"));
        assert_eq!(
            AddrFamily::of(a[0].addr.as_deref().unwrap()),
            AddrFamily::V4
        );
    }

    #[test]
    fn iputils_v6_reads_unreachable_and_the_family() {
        let a = parse_ping_attempts(IPUTILS_V6, 3);
        let got: Vec<_> = a.iter().map(|x| x.outcome).collect();
        assert_eq!(
            got,
            vec![
                ProbeOutcome::Success,
                ProbeOutcome::Unreachable,
                ProbeOutcome::NoReply
            ]
        );
        assert_eq!(
            AddrFamily::of(a[0].addr.as_deref().unwrap()),
            AddrFamily::V6
        );
    }

    #[test]
    fn busybox_numbers_from_zero() {
        let a = parse_ping_attempts(BUSYBOX, 3);
        let got: Vec<_> = a.iter().map(|x| (x.seq, x.outcome, x.rtt_ms)).collect();
        assert_eq!(
            got,
            vec![
                (1, ProbeOutcome::Success, Some(9.875)),
                (2, ProbeOutcome::NoReply, None),
                (3, ProbeOutcome::Success, Some(10.125)),
            ]
        );
    }

    #[test]
    fn local_failures_are_not_loss() {
        for (text, want) in [
            (
                "ping: example.invalid: Name or service not known\n",
                ProbeOutcome::ResolutionFailed,
            ),
            (
                "ping: bad address 'example.invalid'\n",
                ProbeOutcome::ResolutionFailed,
            ),
            (
                "ping: socket: Operation not permitted\n",
                ProbeOutcome::PermissionDenied,
            ),
        ] {
            let a = parse_ping_attempts(text, 2);
            assert_eq!(a.len(), 2);
            for x in &a {
                assert_eq!(x.outcome, want, "{text}");
                assert!(!x.outcome.is_loss());
            }
        }
        // A header, then a refused send: the unanswered attempts never left.
        let a = parse_ping_attempts(
            "PING 192.0.2.1 (192.0.2.1) 56(84) bytes of data.\n\
             64 bytes from 192.0.2.1: icmp_seq=1 ttl=64 time=3.0 ms\n\
             ping: sendmsg: Operation not permitted\n",
            2,
        );
        assert_eq!(a[0].outcome, ProbeOutcome::Success);
        assert_eq!(a[1].outcome, ProbeOutcome::PermissionDenied);
        // Malformed output cannot establish that any packet was sent.
        let a = parse_ping_attempts("\u{0}\u{1}garbage seq=x time=abc", 2);
        assert!(a.iter().all(|x| x.outcome == ProbeOutcome::InternalError));
        assert!(parse_ping_attempts("", 0).is_empty());
    }

    #[test]
    fn an_option_like_target_is_refused() {
        assert!(validate_target("-W").is_err());
        assert!(validate_target("--help").is_err());
        assert!(validate_target("").is_err());
        assert!(validate_target("a b").is_err());
        assert!(validate_target("x;rm").is_err());
        assert!(validate_target(&"a".repeat(254)).is_err());
        for ok in [
            "1.1.1.1",
            "2001:db8::1",
            "fe80::1%eth0",
            "router.lan",
            "my-host_1",
        ] {
            assert!(validate_target(ok).is_ok(), "{ok}");
        }
    }

    #[test]
    fn the_host_gateway_is_the_lowest_metric_default_route() {
        let table =
            "Iface\tDestination\tGateway \tFlags\tRefCnt\tUse\tMetric\tMask\t\tMTU\tWindow\tIRTT
wlan0\t00000000\t0101A8C0\t0003\t0\t0\t600\t00000000\t0\t0\t0
eth0\t00000000\t0100000A\t0003\t0\t0\t100\t00000000\t0\t0\t0
eth0\t0000000A\t00000000\t0001\t0\t0\t100\t00FFFFFF\t0\t0\t0
";
        assert_eq!(
            host_gateway(table),
            Some(std::net::Ipv4Addr::new(10, 0, 0, 1))
        );
        let no_default = "Iface\tDestination\tGateway \tFlags\tRefCnt\tUse\tMetric\tMask
eth0\t0000000A\t00000000\t0001\t0\t0\t100\t00FFFFFF
";
        assert_eq!(host_gateway(no_default), None);
        assert_eq!(host_gateway(""), None);
    }

    #[test]
    fn bounded_dns() {
        let gate = ProbeSupervisor::new(1);
        let (tx, rx) = std::sync::mpsc::channel();
        let flag = AtomicBool::new(false);
        let start = Instant::now();
        assert_eq!(
            resolve_bounded(&gate, start, Duration::from_millis(150), &flag, move || {
                rx.recv_timeout(Duration::from_secs(5)).ok()
            }),
            Err(ProbeOutcome::Timeout)
        );
        assert!(start.elapsed() < Duration::from_secs(2));
        assert_eq!(gate.in_use(), 1);
        for _ in 0..32 {
            assert_eq!(
                resolve_bounded(
                    &gate,
                    Instant::now(),
                    Duration::from_secs(1),
                    &flag,
                    || panic!("queued")
                ),
                Err(ProbeOutcome::NotMeasured)
            );
        }
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        assert_eq!(
            tcp_connect_cancel("127.0.0.1", addr.port(), Duration::from_secs(1), &flag).0,
            ProbeOutcome::Success
        );
        tx.send(addr).unwrap();
        let wait = Instant::now();
        while gate.in_use() != 0 && wait.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(POLL);
        }
        assert_eq!(gate.in_use(), 0);
        assert_eq!(
            resolve_bounded(&gate, Instant::now(), Duration::from_secs(1), &flag, || {
                None
            }),
            Err(ProbeOutcome::ResolutionFailed)
        );
    }

    #[test]
    fn late_dns() {
        let gate = ProbeSupervisor::new(1);
        let flag = Arc::new(AtomicBool::new(false));
        let stop = flag.clone();
        let got = resolve_bounded(
            &gate,
            Instant::now(),
            Duration::from_secs(2),
            &flag,
            move || {
                stop.store(true, Ordering::Release);
                Some("127.0.0.1:9".parse().unwrap())
            },
        );
        assert_eq!(got, Err(ProbeOutcome::Cancelled));
        assert_eq!(
            tcp_connect_cancel("127.0.0.1", 9, Duration::from_secs(1), &flag).0,
            ProbeOutcome::Cancelled
        );
        assert_eq!(
            tcp_connect_probe("127.0.0.1", 9, Duration::ZERO).0,
            ProbeOutcome::Timeout
        );
    }

    #[test]
    fn tcp_connect_is_measured_on_loopback() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let (o, t, a) = tcp_connect_probe("127.0.0.1", port, Duration::from_secs(2));
        assert_eq!(o, ProbeOutcome::Success);
        assert!(t.unwrap() >= 0.0);
        assert_eq!(a.as_deref(), Some("127.0.0.1"));
        drop(l);
        // A closed port answers with a reset. Tests run in parallel, so a freed
        // ephemeral port can be taken by another test's listener before this
        // probe: retry on a fresh port instead of trusting the first one.
        let refused = (0..5).find_map(|_| {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let port = l.local_addr().unwrap().port();
            drop(l);
            let (o, t, _) = tcp_connect_probe("127.0.0.1", port, Duration::from_secs(2));
            (o != ProbeOutcome::Success).then_some((o, t))
        });
        assert_eq!(refused, Some((ProbeOutcome::ConnectionRefused, None)));
        let (o, _, _) = tcp_connect_probe("-p", 80, Duration::from_secs(1));
        assert_eq!(o, ProbeOutcome::InternalError);
    }

    #[cfg(unix)]
    #[test]
    fn held_output() {
        let mut c = Command::new("sh");
        c.args(["-c", "sleep 3 & echo leader"]);
        let out = run_bounded(c, Duration::from_millis(250), &AtomicBool::new(false));
        assert!(out.elapsed < Duration::from_secs(2), "{:?}", out.elapsed);
        assert_eq!(out.ended, ProbeState::TimedOut);
        assert!(gone(out.pid.unwrap()));
        assert!(out.text().contains("leader"));
    }

    #[test]
    fn a_deadline_kills_and_reaps_the_child() {
        let mut c = Command::new("sleep");
        c.arg("30");
        let out = run_bounded(c, Duration::from_millis(200), &AtomicBool::new(false));
        assert_eq!(out.ended, ProbeState::TimedOut);
        assert!(out.elapsed < Duration::from_secs(5), "{:?}", out.elapsed);
        assert!(gone(out.pid.unwrap()), "the child is reaped on return");
        assert_eq!(out.failure_outcome(), Some(ProbeOutcome::Timeout));
    }

    #[test]
    fn a_cancel_kills_and_reaps_the_child() {
        let flag = Arc::new(AtomicBool::new(false));
        let f2 = Arc::clone(&flag);
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            f2.store(true, Ordering::Relaxed);
        });
        let mut c = Command::new("sleep");
        c.arg("30");
        let out = run_bounded(c, Duration::from_secs(20), &flag);
        t.join().unwrap();
        assert_eq!(out.ended, ProbeState::Cancelled);
        assert!(out.elapsed < Duration::from_secs(5));
        assert!(gone(out.pid.unwrap()));
        assert_eq!(out.failure_outcome(), Some(ProbeOutcome::Cancelled));
    }

    #[test]
    fn a_missing_binary_is_a_tool_failure() {
        let c = Command::new("routwatch-no-such-probe-binary");
        let out = run_bounded(c, Duration::from_secs(1), &AtomicBool::new(false));
        assert_eq!(out.ended, ProbeState::Failed);
        assert!(out.pid.is_none());
        assert!(out.spawn_error.is_some());
        assert_eq!(out.failure_outcome(), Some(ProbeOutcome::ToolUnavailable));
        assert!(!ProbeOutcome::ToolUnavailable.is_loss());
    }

    #[test]
    fn output_is_capped_per_stream() {
        let mut c = Command::new("sh");
        c.args([
            "-c",
            "head -c 200000 /dev/zero; head -c 100000 /dev/zero >&2; echo done >&2",
        ]);
        let out = run_bounded(c, Duration::from_secs(10), &AtomicBool::new(false));
        assert_eq!(out.ended, ProbeState::Completed);
        assert_eq!(out.stdout.len(), OUTPUT_CAP);
        assert_eq!(out.stderr.len(), OUTPUT_CAP);
        assert!(out.truncated);
        assert!(out.status.unwrap().success());
        assert_eq!(out.failure_outcome(), None);
    }

    #[test]
    fn a_normal_exit_keeps_status_and_text() {
        let mut c = Command::new("sh");
        c.args(["-c", "echo out; echo err >&2; exit 3"]);
        let out = run_bounded(c, Duration::from_secs(10), &AtomicBool::new(false));
        assert_eq!(out.ended, ProbeState::Completed);
        assert_eq!(out.status.unwrap().code(), Some(3));
        assert!(!out.truncated);
        let t = out.text();
        assert!(t.contains("out") && t.contains("err"));
    }

    #[test]
    fn io_errors_map_to_outcomes() {
        use io::ErrorKind as K;
        let rows = [
            (K::TimedOut, ProbeOutcome::Timeout),
            (K::ConnectionRefused, ProbeOutcome::ConnectionRefused),
            (K::PermissionDenied, ProbeOutcome::PermissionDenied),
            (K::NotFound, ProbeOutcome::ToolUnavailable),
            (K::HostUnreachable, ProbeOutcome::Unreachable),
            (K::NetworkUnreachable, ProbeOutcome::Unreachable),
            (K::Other, ProbeOutcome::InternalError),
            (K::InvalidData, ProbeOutcome::InternalError),
        ];
        for (kind, want) in rows {
            assert_eq!(classify_io(&io::Error::from(kind)), want, "{kind:?}");
        }
    }

    #[test]
    fn slots_are_freed_across_threads() {
        let sup = ProbeSupervisor::new(PROBE_SLOTS);
        let handles: Vec<_> = (0..16)
            .map(|_| {
                let s = sup.clone();
                std::thread::spawn(move || {
                    if let Some(_slot) = s.try_acquire() {
                        assert!(s.in_use() <= PROBE_SLOTS);
                        std::thread::sleep(Duration::from_millis(5));
                    }
                })
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
        assert_eq!(sup.in_use(), 0);
    }
}
