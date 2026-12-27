//! One bounded measurement: a fixed list of queries, one at a time.

use super::{
    check_test_name, decode_reply, encode_query, judge_dns, wire::MAX_MESSAGE, DnsDecoded,
    DnsJudgement, DnsOutcome, DnsQuestion, DnsReading, ResolverList,
};
use crate::network::probe::{classify_io, ProbeSlot, ProbeSupervisor};
use crate::network::stats::nearest_rank_sorted;
use crate::network::ProbeOutcome;
use crate::scrub::HIDDEN;
use serde::Serialize;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::{self, Read, Write as _};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, LazyLock};
use std::time::{Duration, Instant};

/// Queries in each group.
const GROUP: usize = 10;
/// The queries a run sends at most: the warm-up, three groups and the
/// software question. A reply cut to fit a datagram is asked again over TCP
/// within its own query.
pub const MAX_QUERIES: usize = 3 * GROUP + 2;
/// Timeouts in a row that end a group.
const GIVE_UP: usize = 3;
/// Answers a group needs before it has figures.
const MIN_ANSWERS: usize = 5;
/// New names answered within this of the repeated one look like cached answers.
const CACHED_MARGIN_MS: f64 = 2.0;
/// The longest wait before the cancel flag is read again.
const STEP: Duration = Duration::from_millis(20);

/// The one run this process allows at a time.
pub fn dns_gate() -> &'static ProbeSupervisor {
    static GATE: LazyLock<ProbeSupervisor> = LazyLock::new(|| ProbeSupervisor::new(1));
    &GATE
}

/// Everything a run needs, as values.
#[derive(Debug, Clone)]
pub struct DnsPlanRun {
    pub list: ResolverList,
    pub server: SocketAddr,
    /// The router to ask as well, or why it is not asked.
    pub router: Result<SocketAddr, &'static str>,
    pub name: String,
    /// For one query, its TCP repeat included.
    pub timeout: Duration,
    /// Between the end of one query and the start of the next.
    pub gap: Duration,
}

impl DnsPlanRun {
    /// A run against the server in use of `list`. `router` is its address or a
    /// fixed sentence that says why there is none.
    pub fn new(
        list: ResolverList,
        router: Result<IpAddr, &'static str>,
        name: &str,
        port: u16,
    ) -> Result<DnsPlanRun, String> {
        let name = check_test_name(name)?;
        let Some(used) = list.in_use() else {
            return Err(format!(
                "no DNS server is known: {}",
                list.problems.join("; ")
            ));
        };
        let router = router.and_then(|ip| {
            if ip.to_canonical() == used.ip {
                Err("the router is the resolver in use")
            } else {
                Ok(SocketAddr::new(ip, port))
            }
        });
        Ok(DnsPlanRun {
            server: used.socket(port),
            list,
            router,
            name,
            timeout: Duration::from_secs(2),
            gap: Duration::from_millis(100),
        })
    }
}

/// One query and how it ended.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DnsQuery {
    pub name: String,
    /// Wall clock when it was sent, absent when it never was.
    pub at_unix_ms: Option<u64>,
    pub outcome: DnsOutcome,
    /// Present on an answer only.
    pub ms: Option<f64>,
    /// The reply did not fit a datagram and was asked again over TCP.
    pub tcp: bool,
}

/// Nearest-rank figures over the answers of one group.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct DnsStats {
    pub median_ms: f64,
    pub min_ms: f64,
    pub max_ms: f64,
    pub p25_ms: f64,
    pub p75_ms: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DnsGroup {
    pub answers: usize,
    /// How many queries ended in each way.
    pub outcomes: BTreeMap<DnsOutcome, usize>,
    /// Absent below five answers.
    pub stats: Option<DnsStats>,
    pub queries: Vec<DnsQuery>,
}

impl DnsGroup {
    pub(super) fn of(queries: Vec<DnsQuery>) -> DnsGroup {
        let mut outcomes = BTreeMap::new();
        for q in &queries {
            *outcomes.entry(q.outcome).or_insert(0) += 1;
        }
        let mut ms: Vec<f64> = queries.iter().filter_map(|q| q.ms).collect();
        ms.sort_by(f64::total_cmp);
        let rank = |p| nearest_rank_sorted(&ms, p);
        let stats = (ms.len() >= MIN_ANSWERS)
            .then(|| {
                Some(DnsStats {
                    median_ms: rank(50)?,
                    min_ms: rank(0)?,
                    max_ms: rank(100)?,
                    p25_ms: rank(25)?,
                    p75_ms: rank(75)?,
                })
            })
            .flatten();
        DnsGroup {
            answers: ms.len(),
            outcomes,
            stats,
            queries,
        }
    }

    fn text(&self) -> String {
        let mut out = format!("{} of {} answered", self.answers, self.queries.len());
        for (outcome, n) in self.outcomes.iter().filter(|(o, _)| !o.is_answer()) {
            let _ = write!(out, ", {n} {}", outcome.label());
        }
        match &self.stats {
            Some(s) => {
                let _ = write!(
                    out,
                    " · median {:.1} ms · min {:.1} · P25 {:.1} · P75 {:.1} · max {:.1}",
                    s.median_ms, s.min_ms, s.p25_ms, s.p75_ms, s.max_ms
                );
            }
            None => out.push_str(" · not enough answers for figures"),
        }
        out
    }
}

/// What the server says it runs.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DnsSoftware {
    pub outcome: DnsOutcome,
    pub text: Option<String>,
}

impl DnsSoftware {
    pub fn label(&self) -> &str {
        match (&self.text, self.outcome) {
            (Some(text), _) => text,
            (None, DnsOutcome::Cancelled | DnsOutcome::NotSent) => "not asked",
            (None, _) => "not disclosed",
        }
    }
}

/// The result every front end shares.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DnsReport {
    pub v: u32,
    /// Judged without a network reading: only a session that keeps Latency
    /// samples has one, and it judges again with [`judge_dns`].
    pub verdict: DnsJudgement,
    pub name: String,
    pub resolvers: ResolverList,
    /// The first query for the name. It fills the cache, so it is in no figure.
    pub warm_up: DnsQuery,
    pub repeated: DnsGroup,
    pub new_names: DnsGroup,
    /// The new names came back as fast as the repeated one, so the resolver may
    /// have answered them itself. Absent when either group has no median.
    pub new_names_look_cached: Option<bool>,
    pub router_address: Option<String>,
    pub router: Option<DnsGroup>,
    pub router_skipped: Option<&'static str>,
    pub software: DnsSoftware,
}

impl DnsReport {
    /// True when the resolver in use answered at least one address query.
    pub fn answered(&self) -> bool {
        self.warm_up.ms.is_some() || self.repeated.answers + self.new_names.answers > 0
    }

    /// The same report without addresses, names and software text. One address
    /// keeps one number.
    pub fn redacted(&self) -> DnsReport {
        let mut out = self.clone();
        let mut seen: Vec<String> = Vec::new();
        let mut mask = |address: &mut String| {
            let n = seen.iter().position(|a| a == address).unwrap_or_else(|| {
                seen.push(address.clone());
                seen.len() - 1
            });
            *address = format!("(address {})", n + 1);
        };
        for server in &mut out.resolvers.servers {
            mask(&mut server.address);
        }
        if let Some(address) = &mut out.router_address {
            mask(address);
        }
        out.verdict = out.verdict.redacted();
        out.name = "(name)".into();
        let groups = [&mut out.repeated, &mut out.new_names];
        for q in groups
            .into_iter()
            .chain(&mut out.router)
            .flat_map(|g| &mut g.queries)
            .chain([&mut out.warm_up])
        {
            q.name = "(name)".into();
        }
        if let Some(text) = &mut out.software.text {
            *text = HIDDEN.into();
        }
        out
    }

    /// The report as plain lines.
    pub fn text(&self) -> String {
        let v = &self.verdict;
        let mut out = format!("verdict        {}", v.verdict.label());
        if let Some(c) = v.confidence {
            let _ = write!(out, " · {}", c.label());
        }
        if let Some(why) = &v.reason {
            let _ = write!(out, " · {why}");
        }
        let _ = writeln!(out, "\nnetwork        {}", v.network.label());
        if let (Some(beyond), Some(s)) = (v.beyond_ms, &self.repeated.stats) {
            let _ = writeln!(
                out,
                "split          {:.1} ms to the resolver · {beyond:.1} ms beyond it, an estimate",
                s.median_ms
            );
        }
        if let Some(versus) = v.router {
            let _ = writeln!(out, "comparison     {}", versus.label());
        }
        let _ = writeln!(out, "test name      {}", self.name);
        for s in &self.resolvers.servers {
            let _ = writeln!(
                out,
                "server         {} · {} · {}{}",
                s.address,
                s.label(),
                s.source,
                if s.measured { " · measured" } else { "" }
            );
        }
        for p in &self.resolvers.problems {
            let _ = writeln!(out, "problem        {p}");
        }
        let _ = match self.warm_up.ms {
            Some(ms) => writeln!(
                out,
                "warm-up        {} {ms:.1} ms · in no figure below",
                self.warm_up.outcome.label()
            ),
            None => writeln!(out, "warm-up        {}", self.warm_up.outcome.label()),
        };
        let _ = writeln!(out, "repeated name  {}", self.repeated.text());
        let _ = writeln!(out, "new names      {}", self.new_names.text());
        if self.new_names_look_cached == Some(true) {
            out.push_str(
                "note           the new names came back as fast as the repeated one: \
                 the resolver may have answered them itself, try another --name\n",
            );
        }
        let _ = match (&self.router, &self.router_address, self.router_skipped) {
            (Some(g), Some(a), _) => writeln!(out, "router         {a} · {}", g.text()),
            (_, _, why) => writeln!(out, "router         not asked: {}", why.unwrap_or("-")),
        };
        let _ = writeln!(out, "software       {}", self.software.label());
        out
    }
}

fn looks_cached(repeated: &DnsGroup, new: &DnsGroup) -> Option<bool> {
    let (repeated, new) = (repeated.stats?, new.stats?);
    Some(new.median_ms < repeated.median_ms + CACHED_MARGIN_MS)
}

/// The random part of a run, read before anything is sent.
struct Dice {
    ids: std::vec::IntoIter<u16>,
    /// One set of labels for the resolver and one for the router.
    labels: [Vec<String>; 2],
}

impl Dice {
    fn roll() -> io::Result<Dice> {
        const LABEL: usize = 8;
        const IDS: usize = MAX_QUERIES;
        let mut raw = [0u8; 2 * IDS + 2 * GROUP * LABEL];
        std::fs::File::open("/dev/urandom")?.read_exact(&mut raw)?;
        let (ids, labels) = raw.split_at(2 * IDS);
        let ids: Vec<u16> = ids
            .as_chunks()
            .0
            .iter()
            .map(|b| u16::from_ne_bytes(*b))
            .collect();
        let mut all: Vec<String> = Vec::with_capacity(2 * GROUP);
        for b in labels.as_chunks::<LABEL>().0 {
            let label: String = b.iter().map(|v| format!("{v:02x}")).collect();
            if all.contains(&label) {
                return Err(io::Error::other("the random source repeats itself"));
            }
            all.push(label);
        }
        let second = all.split_off(GROUP);
        Ok(Dice {
            ids: ids.into_iter(),
            labels: [all, second],
        })
    }
}

/// Run `plan` to its end or until `cancel` is set. An error means that nothing
/// was sent: another run holds the slot of `gate`, or there is no random source.
pub fn run_dns(
    plan: &DnsPlanRun,
    gate: &ProbeSupervisor,
    cancel: &AtomicBool,
) -> Result<DnsReport, String> {
    let slot = gate
        .try_acquire()
        .ok_or("a DNS measurement is already running")?;
    let dice = Dice::roll().map_err(|e| format!("/dev/urandom: {e}"))?;
    let mut run = Run {
        plan,
        cancel,
        slot: Arc::new(slot),
        ids: dice.ids,
        started: false,
    };
    let [ours, theirs] = dice
        .labels
        .map(|set| set.into_iter().map(|l| format!("{l}.{}", plan.name)));
    let (warm_up, _) = run.ask(plan.server, &DnsQuestion::address(plan.name.clone()));
    let same = std::iter::repeat_n(plan.name.clone(), GROUP);
    let repeated = run.group(plan.server, same);
    let new_names = run.group(plan.server, ours);
    let router = plan.router.ok().map(|to| run.group(to, theirs));
    let (software, text) = run.ask(plan.server, &DnsQuestion::software());
    let mut report = DnsReport {
        v: 1,
        verdict: DnsJudgement::default(),
        name: plan.name.clone(),
        resolvers: plan.list.clone(),
        new_names_look_cached: looks_cached(&repeated, &new_names),
        warm_up,
        repeated,
        new_names,
        router_address: plan.router.ok().map(|a| a.ip().to_string()),
        router,
        router_skipped: plan.router.err(),
        software: DnsSoftware {
            outcome: software.outcome,
            text,
        },
    };
    report.verdict = judge_dns(&report, DnsReading::None);
    Ok(report)
}

struct Run<'a> {
    plan: &'a DnsPlanRun,
    cancel: &'a AtomicBool,
    /// Shared with a TCP connect that outlives a cancel, so the next run waits
    /// for it.
    slot: Arc<ProbeSlot>,
    ids: std::vec::IntoIter<u16>,
    started: bool,
}

impl Run<'_> {
    fn group(&mut self, server: SocketAddr, names: impl Iterator<Item = String>) -> DnsGroup {
        let mut silent = 0;
        let queries = names
            .map(|name| {
                if silent == GIVE_UP {
                    return DnsQuery {
                        name,
                        at_unix_ms: None,
                        outcome: DnsOutcome::NotSent,
                        ms: None,
                        tcp: false,
                    };
                }
                let (query, _) = self.ask(server, &DnsQuestion::address(name));
                let timed_out = query.outcome == DnsOutcome::Timeout;
                silent = if timed_out { silent + 1 } else { 0 };
                query
            })
            .collect();
        DnsGroup::of(queries)
    }

    /// One query after the gap, with the text of a software question.
    fn ask(&mut self, server: SocketAddr, q: &DnsQuestion) -> (DnsQuery, Option<String>) {
        let mut query = DnsQuery {
            name: q.name.clone(),
            at_unix_ms: None,
            outcome: DnsOutcome::NotSent,
            ms: None,
            tcp: false,
        };
        let id = self.ids.next();
        let (Some(id), true) = (id, self.pause()) else {
            return (query, None);
        };
        query.at_unix_ms = Some(crate::network::unix_ms_now());
        let clock = Clock {
            start: Instant::now(),
            timeout: self.plan.timeout,
            cancel: self.cancel,
        };
        let mut result = over_udp(server, id, q, &clock);
        if let Ok(DnsDecoded::Truncated) = result {
            query.tcp = true;
            result = over_tcp(server, id, q, &clock, &self.slot);
        }
        let ms = clock.start.elapsed().as_secs_f64() * 1000.0;
        let (outcome, text) = match result {
            Ok(DnsDecoded::Done(outcome, text)) => (outcome, text),
            // The TCP repeat was cut as well.
            Ok(_) => (DnsOutcome::BadReply, None),
            Err(outcome) => (outcome, None),
        };
        query.outcome = outcome;
        query.ms = outcome
            .is_answer()
            .then_some((ms * 1000.0).round() / 1000.0);
        (query, text)
    }

    /// Wait for the gap; false when the run was cancelled.
    fn pause(&mut self) -> bool {
        let gap = if self.started {
            self.plan.gap
        } else {
            Duration::ZERO
        };
        self.started = true;
        let start = Instant::now();
        while !self.cancel.load(Ordering::Acquire) {
            let left = gap.saturating_sub(start.elapsed());
            if left.is_zero() {
                return true;
            }
            std::thread::sleep(left.min(STEP));
        }
        false
    }
}

/// The time one query has, its TCP repeat included.
struct Clock<'a> {
    start: Instant,
    timeout: Duration,
    cancel: &'a AtomicBool,
}

impl Clock<'_> {
    fn left(&self) -> Result<Duration, DnsOutcome> {
        if self.cancel.load(Ordering::Acquire) {
            return Err(DnsOutcome::Cancelled);
        }
        let left = self.timeout.saturating_sub(self.start.elapsed());
        if left.is_zero() {
            return Err(DnsOutcome::Timeout);
        }
        Ok(left)
    }

    /// The next short wait.
    fn step(&self) -> Result<Duration, DnsOutcome> {
        Ok(self.left()?.min(STEP))
    }
}

fn outcome_of(e: &io::Error) -> DnsOutcome {
    use io::ErrorKind::{BrokenPipe, ConnectionAborted, ConnectionReset, NetworkDown};
    match (e.kind(), classify_io(e)) {
        // The server closed the TCP connection instead of answering.
        (BrokenPipe | ConnectionAborted | ConnectionReset, _) => DnsOutcome::BadReply,
        (NetworkDown, _) | (_, ProbeOutcome::Unreachable) => DnsOutcome::Unreachable,
        (_, ProbeOutcome::ConnectionRefused) => DnsOutcome::PortClosed,
        (_, ProbeOutcome::Timeout) => DnsOutcome::Timeout,
        _ => DnsOutcome::LocalError,
    }
}

/// True for the end of one short wait.
fn waited(e: &io::Error) -> bool {
    use io::ErrorKind::{Interrupted, TimedOut, WouldBlock};
    matches!(e.kind(), Interrupted | TimedOut | WouldBlock)
}

/// A new socket for each query: the kernel drops what other addresses send, and
/// a late reply finds a closed port instead of the next query.
fn over_udp(
    server: SocketAddr,
    id: u16,
    q: &DnsQuestion,
    clock: &Clock,
) -> Result<DnsDecoded, DnsOutcome> {
    let local: IpAddr = match server {
        SocketAddr::V4(_) => Ipv4Addr::UNSPECIFIED.into(),
        SocketAddr::V6(_) => Ipv6Addr::UNSPECIFIED.into(),
    };
    let fail = |e: io::Error| outcome_of(&e);
    let socket = UdpSocket::bind((local, 0)).map_err(fail)?;
    socket.connect(server).map_err(fail)?;
    socket.send(&encode_query(id, q)).map_err(fail)?;
    // One byte more than a message may have, so a longer one shows.
    let mut buf = [0u8; MAX_MESSAGE + 1];
    loop {
        socket.set_read_timeout(Some(clock.step()?)).map_err(fail)?;
        match socket.recv(&mut buf) {
            Ok(n) => match decode_reply(&buf[..n], id, q) {
                DnsDecoded::NotOurs => {}
                decoded => return Ok(decoded),
            },
            Err(e) if waited(&e) => {}
            Err(e) => return Err(outcome_of(&e)),
        }
    }
}

/// The same question over TCP, where a two-byte length stands before each
/// message.
fn over_tcp(
    server: SocketAddr,
    id: u16,
    q: &DnsQuestion,
    clock: &Clock,
    slot: &Arc<ProbeSlot>,
) -> Result<DnsDecoded, DnsOutcome> {
    let fail = |e: io::Error| outcome_of(&e);
    let mut stream = connect(server, clock, slot)?;
    let query = encode_query(id, q);
    let mut framed = (query.len() as u16).to_be_bytes().to_vec();
    framed.extend_from_slice(&query);
    stream
        .set_write_timeout(Some(clock.step()?))
        .map_err(fail)?;
    stream.write_all(&framed).map_err(fail)?;
    let mut got: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 1024];
    loop {
        while let [a, b, rest @ ..] = got.as_slice() {
            let len = usize::from(u16::from_be_bytes([*a, *b]));
            if len > MAX_MESSAGE {
                return Err(DnsOutcome::BadReply);
            }
            let Some(message) = rest.get(..len) else {
                break;
            };
            match decode_reply(message, id, q) {
                DnsDecoded::NotOurs => got.drain(..2 + len),
                decoded => return Ok(decoded),
            };
        }
        stream.set_read_timeout(Some(clock.step()?)).map_err(fail)?;
        match stream.read(&mut chunk) {
            Ok(0) => return Err(DnsOutcome::BadReply),
            Ok(n) => got.extend_from_slice(&chunk[..n]),
            Err(e) if waited(&e) => {}
            Err(e) => return Err(outcome_of(&e)),
        }
    }
}

/// A connect cannot be interrupted, so it has its own thread. After a cancel
/// that thread ends with the time of its query and frees the run slot then.
fn connect(
    server: SocketAddr,
    clock: &Clock,
    slot: &Arc<ProbeSlot>,
) -> Result<TcpStream, DnsOutcome> {
    let budget = clock.left()?;
    let (tx, rx) = mpsc::sync_channel(1);
    let slot = Arc::clone(slot);
    std::thread::Builder::new()
        .name("routwatch-dns-tcp".into())
        .spawn(move || {
            let stream = TcpStream::connect_timeout(&server, budget);
            drop(slot);
            let _ = tx.send(stream);
        })
        .map_err(|e| outcome_of(&e))?;
    loop {
        match rx.recv_timeout(clock.step()?) {
            Ok(stream) => return stream.map_err(|e| outcome_of(&e)),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return Err(DnsOutcome::LocalError),
        }
    }
}

/// A report made of answer times: every query below ten is a timeout.
#[cfg(test)]
pub(crate) fn sample_report(repeated: &[f64], new: &[f64], router: Option<&[f64]>) -> DnsReport {
    let group = |ms: &[f64], label: &str, answer| {
        DnsGroup::of(
            (0..GROUP)
                .map(|i| DnsQuery {
                    name: format!("{label}{}", "example.com"),
                    at_unix_ms: Some(1_800_000_000_000 + 1000 * i as u64),
                    outcome: ms.get(i).map_or(DnsOutcome::Timeout, |_| answer),
                    ms: ms.get(i).copied(),
                    tcp: false,
                })
                .collect(),
        )
    };
    let (repeated, new_names) = (
        group(repeated, "", DnsOutcome::Reply),
        group(new, "0123456789abcdef.", DnsOutcome::Nxdomain),
    );
    let mut report = DnsReport {
        v: 1,
        verdict: DnsJudgement::default(),
        name: "example.com".into(),
        resolvers: ResolverList::default(),
        new_names_look_cached: looks_cached(&repeated, &new_names),
        warm_up: repeated.queries[0].clone(),
        repeated,
        new_names,
        router_address: router.map(|_| "192.0.2.1".into()),
        router: router.map(|ms| group(ms, "fedcba9876543210.", DnsOutcome::Nxdomain)),
        router_skipped: router.is_none().then_some("no config file names a router"),
        software: DnsSoftware {
            outcome: DnsOutcome::Refused,
            text: None,
        },
    };
    report.verdict = judge_dns(&report, DnsReading::None);
    report
}

#[cfg(test)]
mod tests {
    use super::super::{DnsServer, ResolverKind};
    use super::*;
    use std::net::TcpListener;
    use std::sync::Mutex;

    /// How the responder treats one datagram.
    #[derive(Clone, Copy)]
    enum Act {
        Code(u8),
        Late(u64),
        Silent,
        Cut,
        /// A wrong id, a wrong question, then the reply.
        Noise,
    }

    /// Every question seen by any responder of a test: who, name, type.
    type Log = Arc<Mutex<Vec<(&'static str, String, u8)>>>;

    fn reply(query: &[u8], flags: [u8; 2]) -> Vec<u8> {
        let mut m = query.to_vec();
        m[2..4].copy_from_slice(&flags);
        m
    }

    /// A DNS server on loopback, UDP and TCP on one port. `act` gets the place
    /// of the question among those this server saw, from 0.
    fn responder(
        who: &'static str,
        log: &Log,
        act: impl Fn(usize, &str) -> Act + Send + 'static,
    ) -> SocketAddr {
        let (udp, tcp) = loop {
            let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
            if let Ok(tcp) = TcpListener::bind(udp.local_addr().unwrap()) {
                break (udp, tcp);
            }
        };
        let addr = udp.local_addr().unwrap();
        let log = Arc::clone(log);
        std::thread::spawn(move || {
            let mut buf = [0u8; 600];
            for seen in 0.. {
                let Ok((n, from)) = udp.recv_from(&mut buf) else {
                    return;
                };
                let query = &buf[..n];
                let mut labels = Vec::new();
                let mut at = 12;
                while query[at] != 0 {
                    let end = at + 1 + usize::from(query[at]);
                    labels.push(String::from_utf8_lossy(&query[at + 1..end]).into_owned());
                    at = end;
                }
                let name = labels.join(".");
                log.lock().unwrap().push((who, name.clone(), query[at + 2]));
                let send = |m: &[u8]| {
                    let _ = udp.send_to(m, from);
                };
                match act(seen, &name) {
                    Act::Code(c) => send(&reply(query, [0x81, 0x80 | c])),
                    Act::Late(ms) => {
                        std::thread::sleep(Duration::from_millis(ms));
                        send(&reply(query, [0x81, 0x83]));
                    }
                    Act::Silent => {}
                    Act::Cut => send(&reply(query, [0x83, 0x80])),
                    Act::Noise => {
                        let mut other = reply(query, [0x81, 0x80]);
                        other[0] ^= 0xFF;
                        send(&other);
                        let mut other = reply(query, [0x81, 0x80]);
                        other[13] ^= 1;
                        send(&other);
                        send(&reply(query, [0x81, 0x83]));
                    }
                }
            }
        });
        // Over TCP: a message with another id first, then the reply in pieces.
        std::thread::spawn(move || {
            for mut s in tcp.incoming().flatten() {
                let mut len = [0u8; 2];
                if s.read_exact(&mut len).is_err() {
                    continue;
                }
                let mut query = vec![0u8; usize::from(u16::from_be_bytes(len))];
                s.read_exact(&mut query).unwrap();
                let mut out = Vec::new();
                let mut other = reply(&query, [0x81, 0x80]);
                other[0] ^= 0xFF;
                for m in [other, reply(&query, [0x81, 0x80])] {
                    out.extend_from_slice(&len);
                    out.extend_from_slice(&m);
                }
                for piece in out.chunks(23) {
                    let _ = s.write_all(piece);
                    let _ = s.flush();
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
        });
        addr
    }

    fn list(address: &str) -> ResolverList {
        let ip = address.split('%').next().unwrap().parse().unwrap();
        ResolverList {
            servers: vec![DnsServer {
                address: address.into(),
                kind: ResolverKind::Local,
                stub: false,
                measured: true,
                source: "/etc/resolv.conf",
                ip,
                scope_id: 0,
            }],
            problems: Vec::new(),
        }
    }

    fn plan(server: SocketAddr) -> DnsPlanRun {
        let mut p = DnsPlanRun::new(
            list("127.0.0.1"),
            Err("no config file names a router"),
            "example.com",
            server.port(),
        )
        .unwrap();
        assert_eq!(p.server, server);
        assert_eq!(p.timeout, Duration::from_secs(2));
        assert_eq!(p.gap, Duration::from_millis(100));
        p.gap = Duration::from_millis(1);
        p
    }

    fn go(p: &DnsPlanRun) -> DnsReport {
        run_dns(p, &ProbeSupervisor::new(1), &AtomicBool::new(false)).unwrap()
    }

    fn outcomes(g: &DnsGroup) -> Vec<DnsOutcome> {
        g.queries.iter().map(|q| q.outcome).collect()
    }

    #[test]
    fn a_run_asks_in_order_and_keeps_the_warm_up_apart() {
        let log = Log::default();
        let server = responder("server", &log, |n, name| match name {
            "example.com" if n == 0 => Act::Late(40),
            "version.bind" => Act::Code(5),
            _ => Act::Code(3),
        });
        let router = responder("router", &log, |_, _| Act::Code(3));
        let mut p = plan(server);
        p.router = Ok(router);
        let r = go(&p);

        let log = log.lock().unwrap();
        let who: Vec<_> = log.iter().map(|(w, ..)| *w).collect();
        assert_eq!(who[..21], ["server"; 21]);
        assert_eq!(who[21..31], ["router"; 10]);
        assert_eq!(who[31..], ["server"]);
        assert!(log[..11]
            .iter()
            .all(|(_, n, t)| n == "example.com" && *t == 1));
        let mut new: Vec<_> = log[11..31].iter().map(|(_, n, _)| n.clone()).collect();
        for name in &new {
            let label = name.strip_suffix(".example.com").expect("under the name");
            assert_eq!(label.len(), 16);
            assert!(label.bytes().all(|b| b.is_ascii_hexdigit()));
        }
        new.sort();
        new.dedup();
        assert_eq!(new.len(), 20, "a new name is asked once, of one server");
        assert_eq!((log[31].1.as_str(), log[31].2), ("version.bind", 16));

        assert!(r.warm_up.ms.unwrap() >= 40.0);
        let sent: Vec<_> = r.repeated.queries.iter().map(|q| q.at_unix_ms).collect();
        assert!(sent.is_sorted() && sent[0] > r.warm_up.at_unix_ms);
        assert_eq!(r.verdict, judge_dns(&r, DnsReading::None));
        for g in [&r.repeated, &r.new_names, r.router.as_ref().unwrap()] {
            assert_eq!((g.queries.len(), g.answers), (10, 10));
            let slowest = g.queries.iter().filter_map(|q| q.ms).fold(0.0, f64::max);
            assert_eq!(g.stats.unwrap().max_ms, slowest);
        }
        assert_eq!(r.software.label(), "not disclosed");
        assert_eq!(r.router_address.as_deref(), Some("127.0.0.1"));
        assert!(r.answered());
    }

    #[test]
    fn three_timeouts_end_a_group() {
        let log = Log::default();
        // Place 0 is the warm-up, 1 to 3 the repeated name, then the new names.
        let server = responder("server", &log, |n, _| match n {
            1..=3 | 4 | 5 | 7..=9 => Act::Silent,
            _ => Act::Code(3),
        });
        let mut p = plan(server);
        p.timeout = Duration::from_millis(250);
        let r = go(&p);
        use DnsOutcome::{NotSent, Nxdomain, Timeout};
        let mut want = vec![Timeout; 3];
        want.resize(10, NotSent);
        assert_eq!(outcomes(&r.repeated), want);
        let mut want = vec![Timeout, Timeout, Nxdomain, Timeout, Timeout, Timeout];
        want.resize(10, NotSent);
        assert_eq!(outcomes(&r.new_names), want);
        let timed = |q: &&DnsQuery| q.ms.is_some();
        assert_eq!(r.repeated.queries.iter().filter(timed).count(), 0);
        let sent = |q: &&DnsQuery| q.at_unix_ms.is_some();
        assert_eq!(r.repeated.queries.iter().filter(sent).count(), 3);
        assert_eq!(r.repeated.outcomes[&NotSent], 7);
        assert_eq!(
            log.lock().unwrap().len(),
            11,
            "nothing was sent past the end"
        );
    }

    #[test]
    fn a_truncated_reply_is_asked_again_over_tcp() {
        let log = Log::default();
        let server = responder("server", &log, |_, _| Act::Cut);
        let r = go(&plan(server));
        assert_eq!(
            (r.warm_up.outcome, r.warm_up.tcp),
            (DnsOutcome::Reply, true)
        );
        assert_eq!(r.repeated.answers, 10);
        assert!(r.repeated.queries.iter().all(|q| q.tcp && q.ms.is_some()));
        // The reply was cut and nothing listens on TCP.
        let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
        let server = udp.local_addr().unwrap();
        std::thread::spawn(move || {
            let mut buf = [0u8; 600];
            while let Ok((n, from)) = udp.recv_from(&mut buf) {
                let _ = udp.send_to(&reply(&buf[..n], [0x83, 0x80]), from);
            }
        });
        let r = go(&plan(server));
        assert_eq!(r.warm_up.outcome, DnsOutcome::PortClosed);
        assert_eq!(r.warm_up.ms, None);
    }

    #[test]
    fn a_closed_port_is_named() {
        // Port 1 needs a privileged service, which no test host runs.
        let server = "127.0.0.1:1".parse().unwrap();
        let r = go(&plan(server));
        assert_eq!(outcomes(&r.repeated), [DnsOutcome::PortClosed; 10]);
        assert_eq!(r.repeated.stats, None);
        assert!(!r.answered());
        assert_eq!(r.router_skipped, Some("no config file names a router"));
        assert!(r.text().contains("0 of 10 answered, 10 port closed"));
    }

    #[test]
    fn a_foreign_reply_is_ignored() {
        let log = Log::default();
        let server = responder("server", &log, |_, _| Act::Noise);
        let r = go(&plan(server));
        assert_eq!(outcomes(&r.repeated), [DnsOutcome::Nxdomain; 10]);
    }

    #[test]
    fn a_cancel_ends_the_run_at_once() {
        let log = Log::default();
        let silent = responder("server", &log, |_, _| Act::Silent);
        // Cut over UDP, and a TCP side that takes the connection and is mute.
        let mute = {
            let (udp, tcp) = loop {
                let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
                if let Ok(tcp) = TcpListener::bind(udp.local_addr().unwrap()) {
                    break (udp, tcp);
                }
            };
            let addr = udp.local_addr().unwrap();
            std::thread::spawn(move || {
                let _open = tcp;
                let mut buf = [0u8; 600];
                while let Ok((n, from)) = udp.recv_from(&mut buf) {
                    let _ = udp.send_to(&reply(&buf[..n], [0x83, 0x80]), from);
                }
            });
            addr
        };
        for (server, tcp) in [(silent, false), (mute, true)] {
            let gate = ProbeSupervisor::new(1);
            let cancel = Arc::new(AtomicBool::new(false));
            let flag = Arc::clone(&cancel);
            let raised = std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(100));
                flag.store(true, Ordering::Release);
                Instant::now()
            });
            let r = run_dns(&plan(server), &gate, &cancel).unwrap();
            let ended = Instant::now();
            let late = ended.saturating_duration_since(raised.join().unwrap());
            assert!(late < Duration::from_millis(200), "{late:?}");
            assert_eq!(r.warm_up.outcome, DnsOutcome::Cancelled);
            assert_eq!(r.warm_up.tcp, tcp);
            assert_eq!(outcomes(&r.new_names), [DnsOutcome::NotSent; 10]);
            assert_eq!(r.software.label(), "not asked");
            assert_eq!(gate.in_use(), 0, "the slot came back");
        }
    }

    #[test]
    fn cached_new_names_are_reported() {
        for cached in [true, false] {
            let log = Log::default();
            let server = responder("server", &log, move |_, name| {
                if (name == "example.com") == cached {
                    Act::Late(25)
                } else {
                    Act::Code(3)
                }
            });
            let r = go(&plan(server));
            assert_eq!(r.new_names_look_cached, Some(cached));
            assert_eq!(r.text().contains("try another --name"), cached);
        }
    }

    #[test]
    fn a_second_run_is_refused() {
        let log = Log::default();
        let server = responder("server", &log, |_, _| Act::Code(0));
        let gate = ProbeSupervisor::new(1);
        let held = gate.try_acquire().unwrap();
        let cancel = AtomicBool::new(false);
        let refused = run_dns(&plan(server), &gate, &cancel).unwrap_err();
        assert_eq!(refused, "a DNS measurement is already running");
        assert!(
            log.lock().unwrap().is_empty(),
            "a refused run sends nothing"
        );
        drop(held);
        assert!(run_dns(&plan(server), &gate, &cancel).is_ok());
        assert_eq!(gate.in_use(), 0);
        assert!(dns_gate()
            .try_acquire()
            .is_some_and(|_slot| dns_gate().try_acquire().is_none()));
    }

    #[test]
    fn few_answers_have_no_figures() {
        let group = |ms: &[f64]| {
            let mut queries: Vec<DnsQuery> = ms
                .iter()
                .map(|v| DnsQuery {
                    name: "example.com".into(),
                    at_unix_ms: None,
                    outcome: DnsOutcome::Reply,
                    ms: Some(*v),
                    tcp: false,
                })
                .collect();
            queries.resize(
                10,
                DnsQuery {
                    name: "example.com".into(),
                    at_unix_ms: None,
                    outcome: DnsOutcome::Servfail,
                    ms: None,
                    tcp: false,
                },
            );
            DnsGroup::of(queries)
        };
        let ten = group(&[10.0, 9.0, 8.0, 7.0, 6.0, 5.0, 4.0, 3.0, 2.0, 1.0]);
        let s = ten.stats.unwrap();
        assert_eq!(
            [s.min_ms, s.p25_ms, s.median_ms, s.p75_ms, s.max_ms],
            [1.0, 3.0, 5.0, 8.0, 10.0]
        );
        let five = group(&[4.0; 5]);
        assert!(five.stats.is_some());
        let four = group(&[4.0; 4]);
        assert_eq!((four.answers, four.stats), (4, None));
        assert_eq!(
            four.text(),
            "4 of 10 answered, 6 servfail · not enough answers for figures"
        );
        assert_eq!(looks_cached(&four, &ten), None);
        assert_eq!(looks_cached(&ten, &four), None);
        // The margin is 2 ms: 6.9 is under 5 + 2 and 7 is not.
        assert_eq!(looks_cached(&ten, &group(&[6.9; 5])), Some(true));
        assert_eq!(looks_cached(&ten, &group(&[7.0; 5])), Some(false));
    }

    #[test]
    fn a_redacted_report_names_no_server_and_no_name() {
        let log = Log::default();
        let server = responder("server", &log, |_, _| Act::Code(3));
        let mut p = plan(server);
        p.router = Ok(server);
        p.list = list("fe80::1234%wlan7");
        p.list.servers.extend(list("198.51.100.7").servers);
        p.list.servers.extend(list("127.0.0.1").servers);
        p.name = "private-zone.example".into();
        let mut r = go(&p);
        r.software.text = Some("secret-box 1.2".into());
        let full = format!("{}{}", r.text(), serde_json::to_string(&r).unwrap());
        let hidden = r.redacted();
        let shown = format!(
            "{}{}",
            hidden.text(),
            serde_json::to_string(&hidden).unwrap()
        );
        let mut words: Vec<String> = ["fe80", "wlan7", "198.51.100.7", "127.0.0.1", "secret-box"]
            .map(String::from)
            .to_vec();
        for (_, name, _) in log.lock().unwrap().iter() {
            words.extend(name.split('.').map(String::from));
        }
        words.retain(|w| w != "version" && w != "bind");
        assert!(words.iter().any(|w| w == "private-zone"));
        for w in &words {
            assert!(full.contains(w.as_str()), "{w} is in the full report");
            assert!(!shown.contains(w.as_str()), "{w} survived: {shown}");
        }
        let json = serde_json::to_value(&hidden).unwrap();
        assert_eq!(json["v"], 1);
        assert_eq!(json["resolvers"]["servers"][2]["address"], "(address 3)");
        assert_eq!(
            json["router_address"], "(address 3)",
            "one address, one number"
        );
        assert_eq!(json["new_names"]["queries"][0]["name"], "(name)");
        assert_eq!(json["new_names"]["outcomes"]["nxdomain"], 10);
        assert_eq!(json["software"]["text"], "(hidden)");
    }
}
