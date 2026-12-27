//! Every list of steps the help prints, pressed in its order, reaches the
//! state the help promises, and every key a step names is a row of the key
//! table that answers at the moment it is pressed.
//!
//! Nothing leaves the machine: a step that types a host types `127.0.0.1`
//! in place of the example, a run or a trace is aimed at loopback and stopped
//! before the test ends, DNS asks a loopback socket that never answers, and
//! the speed test and the writes stop at the command handed to a worker
//! channel no worker reads.

use super::handle_key;
use super::key_layers::rich;
use super::WorkerCmd;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use routwatch::app::{App, Tab};
use routwatch::help_pages::{page_help, PageId, StepKey};
use routwatch::keys;
use routwatch::network::view::{NetworkPage as P, TopoView as T};
use std::net::UdpSocket;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};

/// The host a step types in place of the example.
const LOOPBACK: &str = "127.0.0.1";

/// The steps run one page at a time, so the loopback runs of one page never
/// overlap another's. Each session draws its own probe pool
/// (`isolate_probes` in `app()`), so this lock is not what keeps a slot free.
static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn one_at_a_time() -> std::sync::MutexGuard<'static, ()> {
    ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner())
}

fn event(code: KeyCode) -> KeyEvent {
    let mods = match code {
        KeyCode::Char(c) if c.is_ascii_uppercase() => KeyModifiers::SHIFT,
        _ => KeyModifiers::NONE,
    };
    KeyEvent::new(code, mods)
}

/// The key events one step key is.
fn events(k: StepKey) -> Vec<KeyEvent> {
    match k {
        StepKey::Char(c) => vec![event(KeyCode::Char(c))],
        StepKey::Code(c) => vec![event(c)],
        StepKey::Host => LOOPBACK.chars().map(|c| event(KeyCode::Char(c))).collect(),
    }
}

/// The loopback socket DNS asks and the scratch directory that holds its
/// resolv.conf, both gone when the test ends, a failed one included.
struct Scratch {
    _socket: UdpSocket,
    root: std::path::PathBuf,
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// A live session on `id` with nothing aimed off the machine.
fn session(id: PageId) -> (App, Scratch) {
    let mut a = rich();
    a.net.preview = false;
    a.allow_write = true;
    let root = std::env::temp_dir().join(format!(
        "routwatch-help-steps-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    std::fs::create_dir_all(root.join("etc")).unwrap();
    std::fs::write(root.join("etc/resolv.conf"), "nameserver 127.0.0.1\n").unwrap();
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    a.dns.root = root.clone();
    a.dns.port = socket.local_addr().unwrap().port();
    a.dns.gate = routwatch::network::probe::ProbeSupervisor::new(1);
    let page = |p: P| P::ALL.iter().position(|x| *x == p).unwrap();
    match id {
        PageId::Tab(t) => a.select_tab(t),
        PageId::Classic => {
            a.select_tab(Tab::Network);
            a.net.classic = true;
        }
        PageId::Net(p) => {
            a.select_tab(Tab::Network);
            a.net.classic = false;
            a.net.page = page(p);
        }
        PageId::Topo(v) => {
            a.select_tab(Tab::Network);
            a.net.classic = false;
            a.net.page = page(P::Topology);
            a.net.topo.view = v;
        }
    }
    // The selected target is loopback wherever a step starts a run on it,
    // and on PATH the next destination is.
    match id {
        PageId::Net(P::Overview | P::Diagnostics) => {
            a.net.target(LOOPBACK).unwrap();
        }
        // Replies with one spike, so the page has an event to walk to.
        PageId::Net(P::Correlation) => {
            use routwatch::network::{
                MeasurePhase, MeasureSource, NetworkSample, ProbeKind, ProbeOutcome, ProbeRunId,
            };
            a.net.target(LOOPBACK).unwrap();
            let target = a.net.key().unwrap().target.clone();
            for i in 1..=30u32 {
                a.net.ingest(NetworkSample::new(
                    ProbeRunId(9),
                    i,
                    target.clone(),
                    None,
                    ProbeKind::Icmp,
                    MeasureSource::Replay,
                    MeasurePhase::Standalone,
                    1_800_000_000_000 + u64::from(i) * 1000,
                    0,
                    ProbeOutcome::Success,
                    Some(if i == 20 { 400.0 } else { 20.0 }),
                ));
            }
        }
        PageId::Topo(T::Path) => {
            a.net.target(LOOPBACK).unwrap();
            a.net.target("192.0.2.10").unwrap();
        }
        _ => {}
    }
    (
        a,
        Scratch {
            _socket: socket,
            root,
        },
    )
}

/// Press the steps of `id` in order. Before each key: it is admitted, and an
/// active row the help lists takes it. A key that starts a run or a trace on
/// a Network page is refused unless the target is loopback.
fn walk(a: &mut App, tx: &Sender<WorkerCmd>, id: PageId, mut after: impl FnMut(usize, &App)) {
    let help = page_help(id);
    assert!(!help.steps.is_empty(), "{id:?} has no steps");
    for (n, step) in help.steps.iter().enumerate() {
        for k in step.press.iter().flat_map(|k| events(*k)) {
            assert_eq!(
                keys::admit(a, k.code, k.modifiers),
                keys::Admit::Yes,
                "{id:?} step {}: {:?} is not admitted",
                n + 1,
                k.code
            );
            assert!(
                keys::active(a).any(|e| e.matches(k.code, k.modifiers) && !e.full.is_empty()),
                "{id:?} step {}: {:?} is no listed row here",
                n + 1,
                k.code
            );
            let page = a.net.page_kind();
            let starts = a.tab == Tab::Network
                && a.input.is_none()
                && match k.code {
                    KeyCode::Enter => !matches!(page, Some(P::Topology)),
                    KeyCode::Char('g') => page == Some(P::Topology),
                    _ => false,
                };
            if starts {
                // A run form starts the host typed in it.
                let host = match &a.form {
                    Some(f) => f.text(0).map(str::to_string),
                    None => a.net.key().map(|k| k.target.host.clone()),
                };
                assert_eq!(
                    host.as_deref(),
                    Some(LOOPBACK),
                    "{id:?}: a run off the machine"
                );
            }
            handle_key(a, k, tx);
        }
        after(n + 1, a);
    }
}

/// Stop what the steps started, so no thread outlives the test.
fn settle(a: &mut App) {
    a.net.cancel();
    a.net.cancel_trace();
    a.dns.stop();
    let t = Instant::now();
    while (a.net.active().next().is_some() || a.net.topo.tracing.is_some() || a.dns.busy())
        && t.elapsed() < Duration::from_secs(10)
    {
        a.net.drain();
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn sent(rx: &Receiver<WorkerCmd>) -> Vec<String> {
    rx.try_iter().map(|c| format!("{c:?}")).collect()
}

fn running_on_loopback(a: &App) -> bool {
    a.net.active().any(|(_, k, _, _)| k.target.host == LOOPBACK)
}

/// Every key a step names answers at the moment it is pressed.
#[test]
fn every_step_key_is_active_when_pressed() {
    let _one = one_at_a_time();
    let mut with_steps = 0;
    for id in PageId::all() {
        if page_help(id).steps.is_empty() {
            continue;
        }
        with_steps += 1;
        let (mut a, _socket) = session(id);
        let (tx, _rx) = channel();
        walk(&mut a, &tx, id, |_, _| {});
        settle(&mut a);
    }
    // The six Network pages (Topology as its three views), DNS, Align, Bands.
    assert_eq!(with_steps, 11);
}

#[test]
fn overview_steps_start_a_run_and_show_latency() {
    let id = PageId::Net(P::Overview);
    let _one = one_at_a_time();
    let (mut a, _s) = session(id);
    let (tx, _rx) = channel();
    walk(&mut a, &tx, id, |n, a| match n {
        1 => assert!(running_on_loopback(a), "Enter starts a run"),
        2 => assert_eq!(a.net.page_kind(), Some(P::Latency)),
        _ => {}
    });
    settle(&mut a);
}

#[test]
fn latency_steps_measure_a_typed_host_and_time_dns() {
    let id = PageId::Net(P::Latency);
    let _one = one_at_a_time();
    let (mut a, _s) = session(id);
    let (tx, _rx) = channel();
    walk(&mut a, &tx, id, |n, a| match n {
        1 => {
            let f = a.form.as_ref().expect("u opens the run form");
            assert_eq!(f.text(0), Some(LOOPBACK), "the host is typed in the form");
        }
        2 => {
            assert!(a.form.is_none(), "Enter starts and closes the form");
            let host = a.net.key().map(|k| k.target.host.clone());
            assert_eq!(host.as_deref(), Some(LOOPBACK), "Enter selects the host");
            assert!(running_on_loopback(a), "Enter starts the run");
        }
        3 => {
            assert_eq!(a.tab, Tab::Dns, "8 shows DNS");
            assert!(a.dns.busy(), "m starts a DNS measurement");
        }
        _ => {}
    });
    settle(&mut a);
}

#[test]
fn speed_steps_ask_start_and_stop() {
    let id = PageId::Net(P::Speed);
    let _one = one_at_a_time();
    let (mut a, _s) = session(id);
    let (tx, rx) = channel();
    // The test refuses to start while a host probe holds a slot, and the
    // slots are shared with the other tests of this process.
    let t = Instant::now();
    while a.net.used() > 0 && t.elapsed() < Duration::from_secs(20) {
        std::thread::sleep(Duration::from_millis(20));
    }
    walk(&mut a, &tx, id, |n, a| match n {
        1 => assert!(a.speed_confirm, "T asks first: {:?}", a.notice),
        2 => {
            assert!(a.speed_running, "y starts the test");
            let cmds = sent(&rx);
            assert_eq!(cmds.len(), 1, "{cmds:?}");
            assert!(cmds[0].starts_with("SpeedTest"), "{cmds:?}");
        }
        3 => assert!(a.speed_cancel.load(Ordering::Relaxed), "Esc stops it"),
        _ => {}
    });
    settle(&mut a);
}

#[test]
fn map_steps_select_inspect_and_explain() {
    let id = PageId::Topo(T::Map);
    let _one = one_at_a_time();
    let (mut a, _s) = session(id);
    let (tx, _rx) = channel();
    let before = a.net.topo.selected.clone();
    walk(&mut a, &tx, id, |n, a| match n {
        1 => assert_ne!(a.net.topo.selected, before, "j selects a node"),
        2 => assert!(a.net.topo.detail, "Enter opens the inspector"),
        3 => assert!(a.net.topo.legend, "b shows the legend"),
        _ => {}
    });
    settle(&mut a);
}

#[test]
fn host_steps_select_count_and_reread() {
    let id = PageId::Topo(T::Host);
    let _one = one_at_a_time();
    let (mut a, _s) = session(id);
    let (tx, _rx) = channel();
    let before = a.net.topo.iface;
    walk(&mut a, &tx, id, |n, a| match n {
        1 => assert_ne!(a.net.topo.iface, before, "j selects an interface"),
        2 => assert!(a.net.topo.detail, "Enter shows the exact counters"),
        3 => assert!(a.net.topo.reread, "r asks for a re-read"),
        _ => {}
    });
    settle(&mut a);
}

#[test]
fn path_steps_pick_trace_and_cancel() {
    let id = PageId::Topo(T::Path);
    let _one = one_at_a_time();
    let (mut a, _s) = session(id);
    let (tx, _rx) = channel();
    walk(&mut a, &tx, id, |n, a| match n {
        1 => {
            let host = a.net.key().map(|k| k.target.host.clone());
            assert_eq!(
                host.as_deref(),
                Some(LOOPBACK),
                "n picks the next destination"
            );
        }
        2 => assert_eq!(a.net.topo.tracing.as_deref(), Some(LOOPBACK), "g traces it"),
        3 => {}
        _ => {}
    });
    // x asked the trace to stop: it ends within its bound.
    settle(&mut a);
    assert!(a.net.topo.tracing.is_none(), "x cancels the trace");
}

#[test]
fn correlation_steps_run_filter_and_walk_the_events() {
    let id = PageId::Net(P::Correlation);
    let _one = one_at_a_time();
    let (mut a, _s) = session(id);
    let (tx, _rx) = channel();
    let filter = format!("{:?}", a.net.filter);
    walk(&mut a, &tx, id, |n, a| match n {
        1 => assert!(running_on_loopback(a), "Enter starts a run"),
        2 => assert_ne!(
            format!("{:?}", a.net.filter),
            filter,
            "f changes the filter"
        ),
        3 => assert!(a.net.event.is_some(), "> selects an event"),
        _ => {}
    });
    settle(&mut a);
}

#[test]
fn diagnostics_steps_run_swap_and_cancel() {
    let id = PageId::Net(P::Diagnostics);
    let _one = one_at_a_time();
    let (mut a, _s) = session(id);
    let (tx, _rx) = channel();
    let view = a.net.attempts_view;
    walk(&mut a, &tx, id, |n, a| match n {
        1 => assert!(running_on_loopback(a), "Enter starts a run"),
        2 => assert_ne!(a.net.attempts_view, view, "a swaps the lists"),
        3 => assert!(
            a.net.active().all(|(_, _, _, stopping)| stopping),
            "x cancels the run"
        ),
        _ => {}
    });
    settle(&mut a);
    assert!(a.net.active().next().is_none(), "no run is left");
}

#[test]
fn dns_steps_measure_and_stop() {
    let id = PageId::Tab(Tab::Dns);
    let _one = one_at_a_time();
    let (mut a, _s) = session(id);
    let (tx, _rx) = channel();
    walk(&mut a, &tx, id, |n, a| match n {
        1 => assert!(a.dns.busy(), "m starts a measurement"),
        2 => assert!(a.dns.stopped, "x stops it"),
        _ => {}
    });
    settle(&mut a);
}

#[test]
fn align_steps_rescale_and_open_the_details() {
    let id = PageId::Tab(Tab::Align);
    let _one = one_at_a_time();
    let (mut a, _s) = session(id);
    let (tx, _rx) = channel();
    let scale = a.align_scale_absolute;
    walk(&mut a, &tx, id, |n, a| match n {
        2 => assert_ne!(a.align_scale_absolute, scale, "h flips the strip scale"),
        3 => assert!(a.radio_details, "d opens the details"),
        _ => {}
    });
    settle(&mut a);
}

#[test]
fn bands_steps_tick_review_and_send() {
    let id = PageId::Tab(Tab::Bands);
    let _one = one_at_a_time();
    let (mut a, _s) = session(id);
    let (tx, rx) = channel();
    let cursor = a.band_cursor;
    let ticks = a.bands_selected.clone();
    walk(&mut a, &tx, id, |n, a| match n {
        1 => assert_ne!(a.band_cursor, cursor, "j moves the cursor"),
        2 => assert_ne!(a.bands_selected, ticks, "space ticks the band"),
        3 => assert!(
            matches!(a.write, routwatch::write::WriteState::Confirming(_)),
            "a stages the review"
        ),
        4 => {
            let cmds = sent(&rx);
            assert_eq!(cmds.len(), 1, "y sends one write: {cmds:?}");
        }
        _ => {}
    });
    settle(&mut a);
}
