//! The DNS measurement of a running program: one run at a time on its own
//! thread, the last result, and the servers this host names.

use super::{
    dns_gate, resolvers_from, run_dns, DnsPlanRun, DnsReport, ResolverList, DNS_TEST_NAME,
};
use crate::network::probe::ProbeSupervisor;
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Between two reads of the resolver files while the tab is open.
const LIST_EVERY: Duration = Duration::from_secs(5);

struct Running {
    /// Only this run writes here, so dropping it drops a late result.
    result: Receiver<Result<DnsReport, String>>,
    cancel: Arc<AtomicBool>,
    started: Instant,
}

pub struct DnsSession {
    pub name: String,
    /// The router to ask as well, or why it is not asked.
    pub router: Result<IpAddr, &'static str>,
    /// Where the resolver files are read; `/` outside a test.
    pub root: PathBuf,
    pub port: u16,
    pub gate: ProbeSupervisor,
    /// `None` until the files were read.
    pub list: Option<ResolverList>,
    /// The last finished run and the wall clock at its end.
    pub report: Option<(DnsReport, u64)>,
    /// The last run was stopped by the user.
    pub stopped: bool,
    /// The names measured or set in this session, newest first, without the
    /// default: the DNS form offers them. Never written to a file.
    pub recent: Vec<String>,
    list_at: Option<Instant>,
    running: Option<Running>,
}

/// The names `recent` keeps.
const RECENT: usize = 4;

impl Default for DnsSession {
    fn default() -> Self {
        DnsSession {
            name: DNS_TEST_NAME.into(),
            router: Err("no config file names a router"),
            root: "/".into(),
            port: 53,
            gate: dns_gate().clone(),
            list: None,
            report: None,
            stopped: false,
            recent: Vec::new(),
            list_at: None,
            running: None,
        }
    }
}

impl DnsSession {
    /// Keep `name` first among the session's names: no repeat, never the
    /// default, at most `RECENT`.
    pub fn remember_name(&mut self, name: &str) {
        self.recent.retain(|n| n != name);
        if name != DNS_TEST_NAME {
            self.recent.insert(0, name.to_string());
            self.recent.truncate(RECENT);
        }
    }

    /// Whole seconds the current run has taken.
    pub fn seconds(&self) -> Option<u64> {
        self.running.as_ref().map(|r| r.started.elapsed().as_secs())
    }

    /// True while a run works or a stopped one still holds its slot, which
    /// lasts at most the time of one query.
    pub fn busy(&self) -> bool {
        self.running.is_some() || self.gate.in_use() > 0
    }

    /// Read the resolver files again when the last read is old; true when the
    /// list changed. This sends nothing.
    pub fn refresh_list(&mut self) -> bool {
        if self.list_at.is_some_and(|t| t.elapsed() < LIST_EVERY) {
            return false;
        }
        self.list_at = Some(Instant::now());
        let list = Some(resolvers_from(&self.root, self.router.ok()));
        let changed = list != self.list;
        self.list = list;
        changed
    }

    /// Start a run. An error is a sentence for the user, and nothing was sent.
    pub fn start(&mut self) -> Result<(), String> {
        if self.running.is_some() {
            return Err("a DNS measurement is already running".into());
        }
        if self.busy() {
            return Err("the stopped measurement is still ending: try again".into());
        }
        self.list_at = None;
        self.refresh_list();
        let list = self.list.clone().unwrap_or_default();
        let plan = DnsPlanRun::new(list, self.router, &self.name, self.port)?;
        let (tx, result) = sync_channel(1);
        let cancel = Arc::new(AtomicBool::new(false));
        let (flag, gate) = (Arc::clone(&cancel), self.gate.clone());
        std::thread::Builder::new()
            .name("routwatch-dns".into())
            .spawn(move || {
                let _ = tx.send(run_dns(&plan, &gate, &flag));
            })
            .map_err(|e| format!("the measurement did not start: {e}"))?;
        self.stopped = false;
        let name = self.name.clone();
        self.remember_name(&name);
        self.running = Some(Running {
            result,
            cancel,
            started: Instant::now(),
        });
        Ok(())
    }

    /// Stop the run and drop what it still returns; false when none works.
    /// The flag is read before every query, so none leaves after this.
    pub fn stop(&mut self) -> bool {
        let Some(run) = self.running.take() else {
            return false;
        };
        run.cancel.store(true, Ordering::Release);
        self.stopped = true;
        true
    }

    /// Take the result of a run that ended, stamped with `now`. An error keeps
    /// the last report.
    pub fn drain(&mut self, now: u64) -> Option<Result<(), String>> {
        let result = match self.running.as_ref()?.result.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => {
                Err("the DNS measurement ended without a result".into())
            }
        };
        self.running = None;
        Some(result.map(|report| self.report = Some((report, now))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::UdpSocket;

    /// A session whose only server is a loopback socket that never answers.
    fn silent(tag: &str) -> (DnsSession, UdpSocket) {
        let root = std::env::temp_dir().join(format!("routwatch-dns-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(root.join("etc")).unwrap();
        std::fs::write(root.join("etc/resolv.conf"), "nameserver 127.0.0.1\n").unwrap();
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let s = DnsSession {
            root,
            port: socket.local_addr().unwrap().port(),
            gate: ProbeSupervisor::new(1),
            ..Default::default()
        };
        (s, socket)
    }

    #[test]
    fn a_stopped_run_leaves_no_result_and_frees_its_slot() {
        let (mut s, socket) = silent("stop");
        assert!(!s.stop() && !s.stopped, "nothing works yet");
        s.start().unwrap();
        socket.recv(&mut [0u8; 600]).expect("the first query left");
        assert!(s.start().unwrap_err().contains("already running"));
        assert!(s.seconds().is_some() && s.drain(1).is_none());
        assert!(s.stop() && s.stopped);
        assert_eq!((s.seconds(), s.drain(1)), (None, None));
        let since = Instant::now();
        while s.busy() {
            assert!(since.elapsed() < Duration::from_secs(2), "the slot is held");
            std::thread::sleep(Duration::from_millis(5));
        }
        socket.set_nonblocking(true).unwrap();
        assert!(
            socket.recv(&mut [0u8; 600]).is_err(),
            "no query after a stop"
        );
        assert!(s.report.is_none());
        let _ = std::fs::remove_dir_all(&s.root);
    }

    #[test]
    fn a_held_slot_is_said_and_a_dead_thread_does_not_hang() {
        let (mut s, _socket) = silent("held");
        let slot = s.gate.try_acquire().unwrap();
        assert!(s.start().unwrap_err().contains("still ending"));
        drop(slot);
        let (tx, result) = sync_channel(1);
        drop(tx);
        s.running = Some(Running {
            result,
            cancel: Default::default(),
            started: Instant::now(),
        });
        let ended = s.drain(1).expect("the end is seen").unwrap_err();
        assert!(ended.contains("without a result"));
        assert!(!s.busy());
        let _ = std::fs::remove_dir_all(&s.root);
    }

    #[test]
    fn the_list_is_read_again_only_after_its_time() {
        let (mut s, _socket) = silent("list");
        assert!(s.refresh_list(), "the first read is a change");
        assert_eq!(s.list.as_ref().unwrap().servers.len(), 1);
        std::fs::write(s.root.join("etc/resolv.conf"), "# none\n").unwrap();
        assert!(!s.refresh_list(), "too early to read again");
        assert!(s.start().unwrap_err().contains("no DNS server is known"));
        assert!(s.list.as_ref().unwrap().servers.is_empty(), "a start reads");
        let _ = std::fs::remove_dir_all(&s.root);
    }
}
