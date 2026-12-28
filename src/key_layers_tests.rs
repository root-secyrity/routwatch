//! The keys as a whole: which layer owns a key, which view answers it, and
//! whether the table, the status bar, the help and `docs/keys.md` describe
//! the keys `handle_key` and `replay_key` actually answer to.
//!
//! The defect tests (`k1_` to `k9_`, `preset_delete_`) drive only `handle_key`
//! and public `App` state, so the same file runs against a tree without the
//! table and shows them failing there.

use super::handle_key;
use super::WorkerCmd;
use super::{replay_key, ReplayKey};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use routwatch::app::{App, InputKind, Tab, View};
use routwatch::keys::{self, KeyEntry};
use routwatch::viewers::ListKind;
use routwatch::viewers::{ChoiceKind, FormField, FormKind, FormState};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{channel, Receiver, Sender};

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn ch(c: char) -> KeyEvent {
    if c.is_ascii_uppercase() {
        KeyEvent::new(KeyCode::Char(c), KeyModifiers::SHIFT)
    } else {
        key(KeyCode::Char(c))
    }
}

fn ctrl_c() -> KeyEvent {
    KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)
}

/// A session with the synthetic fixture read, a merge preset selected and a
/// config path that does not exist, so a key that saves fails to a note and
/// never reaches the real file. No probe or DNS run starts: preview refuses.
fn app() -> App {
    let mut a = App::new(
        routwatch::theme::by_name("dark"),
        routwatch::theme::GraphStyle::Braille,
        View::Full,
        100,
        2000,
    );
    a.config_path = Some(std::env::temp_dir().join("routwatch-key-tests-absent/config.toml"));
    a.net.preview = true;
    a.net.isolate_probes();
    let snap = serde_json::from_str(include_str!("../fixtures/sample-snapshot.json"))
        .expect("the synthetic fixture parses");
    a.on_snapshot(snap, 0);
    a.band_presets = vec![routwatch::config::BandPreset {
        name: "B1+B3".into(),
        bands: vec![1, 3],
    }];
    a.preset_cursor = Some(0);
    a
}

fn press(a: &mut App, tx: &Sender<WorkerCmd>, k: KeyEvent) {
    handle_key(a, k, tx);
}

fn sent(rx: &Receiver<WorkerCmd>) -> Vec<String> {
    rx.try_iter().map(|c| format!("{c:?}")).collect()
}

/// The status row: the last line of a rendered frame.
fn status_row(a: &App, w: u16, h: u16) -> String {
    let frame = routwatch::ui::render_to_string(a, w, h);
    frame.lines().last().unwrap_or_default().to_string()
}

// --- nothing behind the help or the event feed ---

#[test]
fn k1_keys_behind_the_help_and_the_feed_do_nothing() {
    for open in ["help", "feed"] {
        let setup = |tab: Tab| {
            let mut a = app();
            a.select_tab(tab);
            match open {
                "help" => a.help = true,
                _ => a.events_open = true,
            }
            a
        };
        let (tx, rx) = channel();
        let mut a = setup(Tab::Bands);
        press(&mut a, &tx, ch('x'));
        assert_eq!(a.band_presets.len(), 1, "{open}: x deleted a preset");

        let mut a = setup(Tab::Device);
        press(&mut a, &tx, ch('x'));
        press(&mut a, &tx, ch('b'));
        assert!(a.input.is_none(), "{open}: b opened the restart prompt");

        let mut a = setup(Tab::Dns);
        press(&mut a, &tx, ch('a'));
        press(&mut a, &tx, ch('z'));
        assert!(a.write.intent().is_none(), "{open}: a or z staged a write");

        let mut a = setup(Tab::Traffic);
        press(&mut a, &tx, ch('P'));
        assert!(!a.paused, "{open}: P paused the polling");
        assert_eq!(sent(&rx), Vec::<String>::new(), "{open}: a worker command");
    }
}

// --- tab keys need the full view ---

#[test]
fn k2_tab_keys_answer_only_in_the_full_view() {
    for view in [View::Gauges, View::Lite, View::Dense] {
        let (tx, rx) = channel();
        let mut a = app();
        a.select_tab(Tab::Bands);
        a.view = view;
        press(&mut a, &tx, ch('x'));
        assert_eq!(a.band_presets.len(), 1, "{view:?}: x deleted a preset");
        let said = a.notice.clone().map(|n| n.0).unwrap_or_default();
        assert!(
            said.contains("needs the full view"),
            "{view:?}: x must say why it does nothing, said {said:?}"
        );

        let mut a = app();
        a.select_tab(Tab::Device);
        a.view = view;
        press(&mut a, &tx, ch('b'));
        press(&mut a, &tx, ch('x'));
        assert!(a.input.is_none(), "{view:?}: b opened the restart prompt");
        assert_eq!(sent(&rx), Vec::<String>::new(), "{view:?}: x sent a dump");
    }
}

// --- Esc closes the top window before it stops a speed test ---

#[test]
fn k3_esc_closes_the_help_and_the_feed_before_the_test() {
    for open in ["help", "feed"] {
        let (tx, _rx) = channel();
        let mut a = app();
        a.select_tab(Tab::Network);
        a.start_speed_test();
        match open {
            "help" => a.help = true,
            _ => a.events_open = true,
        }
        press(&mut a, &tx, key(KeyCode::Esc));
        assert!(!a.help && !a.events_open, "{open}: Esc must close it");
        assert!(
            !a.speed_cancel.load(Ordering::Relaxed),
            "{open}: Esc stopped the test behind the window"
        );
        press(&mut a, &tx, key(KeyCode::Esc));
        assert!(
            a.speed_cancel.load(Ordering::Relaxed),
            "the next Esc stops it"
        );
    }
}

// --- the settings overlay ---

#[test]
fn k5_settings_close_quit_and_take_letters_in_either_case() {
    let (tx, _rx) = channel();
    for close in [ch(','), ch('S'), ch('s'), key(KeyCode::Esc)] {
        let mut a = app();
        a.settings_open = true;
        press(&mut a, &tx, close);
        assert!(!a.settings_open, "{close:?} must close the settings");
    }
    let mut a = app();
    a.settings_open = true;
    press(&mut a, &tx, ch('q'));
    assert!(a.quit, "q must quit from the settings");

    let mut a = app();
    a.settings_open = true;
    let theme = a.theme.id.clone();
    press(&mut a, &tx, ch('T'));
    assert_ne!(a.theme.id, theme, "T must cycle the theme like t");
    press(&mut a, &tx, ch('V'));
    assert_eq!(a.view, View::Gauges, "V must cycle the view like v");
    let identity = a.report_identity;
    press(&mut a, &tx, ch('I'));
    assert_ne!(
        a.report_identity, identity,
        "I must flip the identity like i"
    );
    assert!(a.settings_open, "none of them closes the overlay");
}

// --- the probe pool ---

/// Two sessions of this crate count their probes apart (`NetworkView::isolate_probes`).
#[test]
fn two_sessions_never_share_the_probe_pool() {
    use routwatch::network::engine::MeasureMode;
    let mut holder = app();
    holder.net.preview = false;
    // Loopback ICMP: nothing leaves the host.
    holder.net.target("127.0.0.1").unwrap();
    holder.net.mode = MeasureMode::Periodic;
    holder.net.start();
    assert_eq!(holder.net.used(), 1, "the run holds a permit");
    assert_eq!(app().net.used(), 0, "a second session counts none of it");
    let mut other = app();
    other.select_tab(Tab::Network);
    assert!(other.begin_speed_test(), "and its speed test still starts");
    holder.net.cancel();
}

// --- Ctrl+C quits from every window ---

#[test]
fn k6_ctrl_c_quits_from_settings_confirms_and_fields() {
    let (tx, _rx) = channel();
    let mut a = app();
    a.settings_open = true;
    press(&mut a, &tx, ctrl_c());
    assert!(a.quit, "settings");

    let mut a = app();
    a.select_tab(Tab::Network);
    a.begin_speed_test();
    assert!(a.speed_confirm);
    press(&mut a, &tx, ctrl_c());
    assert!(a.quit, "speed test confirm");

    let mut a = app();
    a.select_tab(Tab::Clients);
    a.open_input(InputKind::ClientSearch);
    let before = a.input.as_ref().map(|i| i.value.clone());
    press(&mut a, &tx, ctrl_c());
    assert!(a.quit, "a text field");
    let after = a.input.as_ref().map(|i| i.value.clone());
    assert_eq!(after, before, "Ctrl+C typed into the field");

    let mut a = app();
    a.select_tab(Tab::Clients);
    a.open_input(InputKind::ClientSearch);
    press(&mut a, &tx, ch('q'));
    assert!(!a.quit, "q is a letter in a text field");
}

// --- the bar outside the full view names keys that answer ---

#[test]
fn k7_the_bar_outside_the_full_view_names_no_tab_key() {
    for (tab, dead) in [
        (Tab::Dns, ["m measure", "x stop", "n test name"].as_slice()),
        (Tab::Network, ["c Classic"].as_slice()),
    ] {
        for view in [View::Gauges, View::Lite, View::Dense] {
            let mut a = app();
            a.select_tab(tab);
            a.view = view;
            let row = status_row(&a, 200, 40);
            for d in dead {
                assert!(!row.contains(d), "{tab:?} {view:?} bar names {d:?}: {row}");
            }
        }
    }
}

// --- radio details name only their own keys ---

#[test]
fn k8_radio_details_bar_names_only_keys_that_answer() {
    let (tx, _rx) = channel();
    let mut a = app();
    a.select_tab(Tab::Align);
    press(&mut a, &tx, ch('d'));
    assert!(a.radio_details, "d opens the details");
    let row = status_row(&a, 200, 40);
    assert!(!row.contains("? help"), "{row}");
    assert!(!row.contains("i events"), "{row}");
    press(&mut a, &tx, ch('?'));
    press(&mut a, &tx, ch('i'));
    assert!(!a.help && !a.events_open, "neither opens over the details");
}

// --- j/k move a list only where one is drawn ---

#[test]
fn k9_j_and_k_leave_the_clients_cursor_alone_off_its_tab() {
    let (tx, _rx) = channel();
    for tab in [Tab::Signal, Tab::Align, Tab::Traffic, Tab::Device] {
        let mut a = app();
        a.select_tab(tab);
        press(&mut a, &tx, ch('j'));
        press(&mut a, &tx, key(KeyCode::Down));
        assert_eq!(a.client_sel, 0, "{tab:?}: j moved the Clients cursor");
    }
    let mut a = app();
    a.select_tab(Tab::Clients);
    press(&mut a, &tx, ch('j'));
    assert_eq!(a.client_sel, 1, "Clients keeps its own j");
}

// --- a preset is deleted only after y ---

#[test]
fn preset_delete_asks_and_names_the_preset() {
    let (tx, rx) = channel();
    let mut a = app();
    a.select_tab(Tab::Bands);
    press(&mut a, &tx, ch('x'));
    assert_eq!(a.band_presets.len(), 1, "x alone deleted the preset");
    let frame = routwatch::ui::render_to_string(&a, 120, 40);
    assert!(
        frame.contains("B1+B3"),
        "the confirm names the preset:\n{frame}"
    );
    for cancel in [ch('n'), key(KeyCode::Esc)] {
        let mut b = app();
        b.select_tab(Tab::Bands);
        press(&mut b, &tx, ch('x'));
        press(&mut b, &tx, cancel);
        assert_eq!(b.band_presets.len(), 1, "{cancel:?} kept it");
        press(&mut b, &tx, ch('y'));
        assert_eq!(
            b.band_presets.len(),
            1,
            "a y after the cancel deletes nothing"
        );
    }
    press(&mut a, &tx, ch('y'));
    assert!(a.band_presets.is_empty(), "y deletes it");
    assert_eq!(
        sent(&rx),
        Vec::<String>::new(),
        "nothing reaches the router"
    );
}

// --- a replay uses the same windows ---

/// A replay session: the recording is the only source, and no probe runs.
fn replay_app() -> App {
    let mut a = app();
    a.net.preview = false;
    a.net.replay = Some(Default::default());
    a
}

#[test]
fn k4_the_replay_help_scrolls_and_esc_closes_it_first() {
    let mut a = replay_app();
    assert_eq!(replay_key(&mut a, ch('?')), ReplayKey::Draw);
    assert!(a.help, "? opens the help in a replay");
    a.help_cap.set(5);
    let top = a.help_off;
    replay_key(&mut a, ch('j'));
    assert_eq!(a.help_off, top + 1, "j scrolls the help");
    replay_key(&mut a, key(KeyCode::Down));
    assert_eq!(a.help_off, top + 2, "Down scrolls the help");
    assert_ne!(
        replay_key(&mut a, key(KeyCode::Esc)),
        ReplayKey::Quit,
        "Esc with the help open must not end the replay"
    );
    assert!(!a.help, "Esc closes the help");
    assert_eq!(replay_key(&mut a, key(KeyCode::Esc)), ReplayKey::Quit);
}

#[test]
fn k4_replay_letters_answer_in_either_case() {
    let mut a = replay_app();
    assert_eq!(
        replay_key(&mut a, ch('Q')),
        ReplayKey::Quit,
        "Q quits like q"
    );
}

// --- the table against the handlers: forward, reverse, the bar, the docs ---

/// Every key a hand reaches: letters in both cases, digits, ASCII
/// punctuation, the named keys and Ctrl+C.
fn all_chords() -> Vec<KeyEvent> {
    let mut out: Vec<KeyEvent> = ('a'..='z')
        .flat_map(|c| [ch(c), ch(c.to_ascii_uppercase())])
        .collect();
    out.extend(('0'..='9').map(ch));
    out.extend(
        (' '..='~')
            .filter(|c| c.is_ascii_punctuation() || *c == ' ')
            .map(ch),
    );
    out.extend(
        [
            KeyCode::Esc,
            KeyCode::Enter,
            KeyCode::Tab,
            KeyCode::Backspace,
            KeyCode::Up,
            KeyCode::Down,
            KeyCode::Left,
            KeyCode::Right,
            KeyCode::PageUp,
            KeyCode::PageDown,
            KeyCode::Home,
            KeyCode::End,
            KeyCode::Delete,
            KeyCode::Insert,
            KeyCode::F(1),
        ]
        .map(key),
    );
    out.push(KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT));
    out.push(ctrl_c());
    out
}

/// A session with something behind every key: an inbox, Wi-Fi radios, a
/// log, probe samples on more than one target, saved speed tests and the
/// intervals of a run. Synthetic addresses only.
pub(super) fn rich() -> App {
    use routwatch::network::{
        MeasurePhase, MeasureSource, NetworkSample, ProbeKind, ProbeOutcome, ProbeRunId,
    };
    let mut a = app();
    a.allow_write = true;
    let msg = |i: &str| routwatch::model::SmsMessage {
        index: Some(i.into()),
        phone: None,
        content: Some("a synthetic message body".into()),
        date: None,
        unread: true,
    };
    let radio = |i: &str| routwatch::model::WifiSwitch {
        index: i.into(),
        id: String::new(),
        enabled: Some(true),
    };
    a.on_extras(routwatch::model::DeviceExtras {
        sms_inbox: vec![msg("101"), msg("102")],
        wifi_radios: vec![radio("0"), radio("1")],
        ..Default::default()
    });
    for i in 0..4 {
        a.log(routwatch::app::LogLevel::Info, format!("line {i}"));
    }
    // The targets answer far apart, so a key that switches the target changes
    // every reading drawn from it.
    for (host, base) in [("192.0.2.11", 20.0), ("192.0.2.10", 180.0)] {
        a.net.target(host).unwrap();
        let target = a.net.key().unwrap().target.clone();
        for i in (1..=20u32).chain(50..=70) {
            a.net.ingest(NetworkSample::new(
                ProbeRunId(7),
                i,
                target.clone(),
                None,
                ProbeKind::Icmp,
                MeasureSource::Replay,
                MeasurePhase::Standalone,
                1_800_000_000_000 + u64::from(i) * 1000,
                0,
                ProbeOutcome::Success,
                Some(base + f64::from(i % 7)),
            ));
        }
    }
    for k in 0..3u64 {
        let mut e = routwatch::history::Entry::blank();
        e.download_bps = (40 + 10 * k) as f64 * 1e6;
        e.started_unix = 1_800_000_000 - 3600 * k;
        e.ended_unix = e.started_unix + 30;
        a.history.push(e);
    }
    for i in 0..8u64 {
        a.net.rates.push_back((
            1_800_000_000_000 + i * 250,
            30.0 + i as f64,
            routwatch::speedtest::Phase::Download,
        ));
        a.net.rate_avg.push_back((30.0, 1));
    }
    a.speed_wall_start = 1_800_000_000_000;
    a.sms.total = Some(45);
    let iface = |name: &str| routwatch::network::host::Interface {
        name: name.into(),
        index: Some(2),
        kind: routwatch::network::host::IfKind::Ethernet,
        state: Some("up".into()),
        mtu: Some(1500),
        counters: None,
        v4: vec![],
        v6: vec![],
        master: None,
    };
    a.net.set_host(routwatch::network::host::HostFacts {
        interfaces: vec![iface("eth0"), iface("eth1"), iface("eth2")],
        ..Default::default()
    });
    a.band_cursor = 1;
    a.dash_sel = 1;
    a.sms.cursor = 1;
    a
}

/// Enough wireless clients that the map folds them into a group.
fn crowd(a: &mut App) {
    if let Some(s) = a.snap.as_mut() {
        s.clients = (0..30)
            .map(|i| routwatch::model::Client {
                name: Some(format!("device-{i:03}")),
                ip: Some(format!("192.168.8.{}", 20 + i)),
                ..Default::default()
            })
            .collect();
    }
}

type Setup = Box<dyn Fn(&mut App)>;

/// A place a key can be pressed: a tab, page or Topology view in a view,
/// with a window open, in a state, or in a replay.
struct Ctx {
    name: String,
    setup: Setup,
    replay: bool,
    /// The terminal the frame is drawn in; a short one makes a list scroll.
    size: (u16, u16),
}

fn ctx(name: impl Into<String>, setup: impl Fn(&mut App) + 'static) -> Ctx {
    Ctx {
        name: name.into(),
        setup: Box::new(setup),
        replay: false,
        size: (120, 40),
    }
}

fn on(tab: Tab) -> impl Fn(&mut App) {
    move |a: &mut App| a.select_tab(tab)
}

fn net(page: usize, view: routwatch::network::view::TopoView) -> impl Fn(&mut App) {
    move |a: &mut App| {
        a.select_tab(Tab::Network);
        a.net.classic = false;
        a.net.page = page;
        a.net.topo.view = view;
    }
}

fn hide_dns(a: &mut App) {
    if let Some(d) = a.snap.as_mut().and_then(|s| s.dns.as_mut()) {
        d.editable = Some(false);
    }
}

fn contexts() -> Vec<Ctx> {
    use routwatch::network::view::TopoView as T;
    use routwatch::write::{WriteIntent, WriteState};
    let mut out = Vec::new();
    for tab in Tab::ALL {
        for view in View::ALL {
            out.push(ctx(format!("{tab:?} {view:?}"), move |a| {
                a.select_tab(tab);
                a.view = view;
            }));
        }
    }
    for page in 0..6 {
        out.push(ctx(format!("Network page {page}"), net(page, T::Map)));
    }
    for view in [T::Host, T::Path] {
        out.push(ctx(format!("Topology {view:?}"), net(3, view)));
    }
    // States a key needs before it has anything to do: a pinned cursor, an
    // older saved test, a node below the root, a later inbox page.
    for (name, page, view, keys) in [
        ("Latency pinned", 1, T::Map, "k"),
        ("Correlation pinned", 4, T::Map, "k"),
        ("Speed older test", 2, T::Map, "j"),
        ("Topology MAP deep", 3, T::Map, "jjj"),
        ("Topology MAP group", 3, T::Map, ""),
        ("Topology HOST second", 3, T::Host, "j"),
        ("Topology PATH later", 3, T::Path, ">"),
    ] {
        out.push(ctx(name, move |a| {
            if name.ends_with("group") {
                crowd(a);
            }
            net(page, view)(a);
            let (tx, _rx) = channel();
            for c in keys.chars() {
                handle_key(a, ch(c), &tx);
            }
            // The group is wherever the map puts it: walk down to it.
            if name.ends_with("group") {
                let _ = routwatch::ui::render_to_string(a, 120, 40);
                for _ in 0..80 {
                    if a.net
                        .topo
                        .selected
                        .as_deref()
                        .is_some_and(|s| s.starts_with("grp:"))
                    {
                        break;
                    }
                    handle_key(a, key(KeyCode::Down), &tx);
                }
                assert!(
                    a.net
                        .topo
                        .selected
                        .as_deref()
                        .is_some_and(|s| s.starts_with("grp:")),
                    "no group on the map"
                );
            }
        }));
    }
    out.push(ctx("Clients second row", |a| {
        a.select_tab(Tab::Clients);
        let (tx, _rx) = channel();
        handle_key(a, ch('j'), &tx);
    }));
    out.push(ctx("SMS page 2", |a| {
        a.select_tab(Tab::Sms);
        a.sms.page = 2;
    }));
    out.push(ctx("Network Classic", |a| {
        a.select_tab(Tab::Network);
        a.net.classic = true;
    }));
    for tab in [Tab::Dns, Tab::Traffic] {
        out.push(ctx(format!("{tab:?} DNS hidden"), move |a| {
            a.select_tab(tab);
            hide_dns(a);
        }));
    }
    out.push(ctx("Dns hidden Gauges", |a| {
        a.select_tab(Tab::Dns);
        hide_dns(a);
        a.view = View::Gauges;
    }));
    for (name, page) in [("Speed", 2), ("Overview", 0), ("Latency", 1)] {
        out.push(ctx(format!("{name} with a test running"), move |a| {
            net(page, T::Map)(a);
            a.start_speed_test();
        }));
    }
    out.push(ctx("Classic with a test running", |a| {
        a.select_tab(Tab::Network);
        a.net.classic = true;
        a.start_speed_test();
    }));
    out.push(ctx("Latency recording", |a| {
        net(1, T::Map)(a);
        recording(a);
    }));
    out.push(ctx("Clients narrowed", |a| {
        a.select_tab(Tab::Clients);
        a.client_query = "phone".into();
    }));
    out.push(ctx("SMS reading", |a| {
        a.select_tab(Tab::Sms);
        a.sms_open();
    }));
    out.push(ctx("Bands no preset", |a| {
        a.select_tab(Tab::Bands);
        a.preset_cursor = None;
    }));
    for tab in [Tab::Dashboard, Tab::Bands] {
        out.push(ctx(format!("help on {tab:?}"), move |a| {
            a.select_tab(tab);
            a.help = true;
        }));
    }
    out.push(ctx("help in Gauges", |a| {
        a.view = View::Gauges;
        a.help = true;
    }));
    out.push(ctx("feed", |a| a.events_open = true));
    out.push(ctx("feed entry", |a| {
        a.events_open = true;
        a.detail_open = true;
    }));
    for tab in [Tab::Align, Tab::Bands] {
        out.push(ctx(format!("radio details on {tab:?}"), move |a| {
            a.select_tab(tab);
            a.radio_details = true;
        }));
    }
    out.push(Ctx {
        size: (100, 14),
        ..ctx("radio details, short terminal", |a| {
            a.select_tab(Tab::Signal);
            a.radio_details = true;
        })
    });
    out.push(ctx("settings", |a| a.settings_open = true));
    out.push(ctx("settings on Save", |a| {
        a.settings_open = true;
        a.settings_sel = routwatch::ui::SETTINGS_SAVE;
    }));
    out.push(ctx("theme choice", |a| {
        a.settings_open = true;
        a.open_choice(ChoiceKind::Theme);
    }));
    out.push(ctx("text field", |a| {
        a.select_tab(Tab::Clients);
        a.open_input(InputKind::ClientSearch);
        a.input_push('x');
    }));
    out.push(ctx("empty text field", |a| {
        a.select_tab(Tab::Clients);
        a.open_input(InputKind::ClientSearch)
    }));
    out.push(ctx("speed confirm", |a| {
        net(2, T::Map)(a);
        a.begin_speed_test();
    }));
    out.push(ctx("write review", |a| {
        a.select_tab(Tab::Bands);
        a.write = WriteState::Confirming(WriteIntent::ResetDns);
    }));
    out.push(ctx("budget confirm", |a| {
        a.select_tab(Tab::Traffic);
        a.reset_confirm = true;
    }));
    out.push(ctx("SMS plan", |a| {
        a.select_tab(Tab::Sms);
        a.sms_plan_delete(false);
    }));
    out.push(ctx("preset confirm", |a| {
        a.select_tab(Tab::Bands);
        a.preset_delete = Some(0);
    }));
    for tab in [Tab::Bands, Tab::Dns] {
        out.push(ctx(format!("settled write on {tab:?}"), move |a| {
            a.select_tab(tab);
            a.settle_write(WriteState::Failed {
                intent: WriteIntent::ResetDns,
                err: "error 100006".into(),
            });
        }));
    }
    out.push(ctx("write in flight", |a| {
        a.write = WriteState::Pending {
            intent: WriteIntent::ResetDns,
            since: std::time::Instant::now(),
        };
    }));
    let replays: Vec<(&str, Setup)> = vec![
        ("replay Dashboard", Box::new(on(Tab::Dashboard))),
        ("replay Latency", Box::new(net(1, T::Map))),
        ("replay Correlation", Box::new(net(4, T::Map))),
        ("replay Topology", Box::new(net(3, T::Map))),
        (
            "replay Latency pinned",
            Box::new(|a: &mut App| {
                net(1, T::Map)(a);
                replay_key(a, ch('k'));
            }),
        ),
        (
            "replay Topology deep",
            Box::new(|a: &mut App| {
                net(3, T::Map)(a);
                for _ in 0..3 {
                    replay_key(a, ch('j'));
                }
            }),
        ),
        ("replay Align", Box::new(on(Tab::Align))),
        (
            "replay Bands Gauges",
            Box::new(|a: &mut App| {
                a.select_tab(Tab::Bands);
                a.view = View::Gauges;
            }),
        ),
        (
            "replay paused",
            Box::new(|a: &mut App| a.replay_paused = true),
        ),
        ("replay help", Box::new(|a: &mut App| a.help = true)),
        (
            "replay radio details",
            Box::new(|a: &mut App| {
                a.select_tab(Tab::Signal);
                a.radio_details = true;
            }),
        ),
        (
            "replay menu on Latency",
            Box::new(|a: &mut App| {
                net(1, T::Map)(a);
                a.open_menu();
            }),
        ),
        (
            "replay events list",
            Box::new(|a: &mut App| {
                with_events(a, 60);
                a.open_list(ListKind::Events);
            }),
        ),
    ];
    for (name, setup) in replays {
        out.push(Ctx {
            name: name.into(),
            setup: Box::new(move |a| {
                a.net.preview = false;
                a.net.replay = Some(Default::default());
                setup(a);
            }),
            replay: true,
            size: (120, 40),
        });
    }
    out.extend(menu_contexts());
    out.extend(list_contexts());
    out.extend(form_contexts());
    out.extend(help_section_contexts());
    out
}

/// The `:` menu open on tabs with commands of each kind, and on a Network
/// page where `w` is a command, so a typed letter has one to run.
fn menu_contexts() -> Vec<Ctx> {
    let mut out = Vec::new();
    for tab in [Tab::Dashboard, Tab::Traffic, Tab::Clients] {
        out.push(ctx(format!("menu on {tab:?}"), move |a| {
            a.select_tab(tab);
            a.open_menu();
        }));
    }
    out.push(ctx("menu on Latency", |a| {
        net(1, routwatch::network::view::TopoView::Map)(a);
        a.open_menu();
    }));
    out
}

/// `n` warnings in the session log, every fifth an error.
fn with_events(a: &mut App, n: usize) {
    for i in 0..n {
        let level = if i % 5 == 0 {
            routwatch::app::LogLevel::Error
        } else {
            routwatch::app::LogLevel::Warn
        };
        a.log(level, format!("synthetic event {i}"));
    }
}

/// A recording that runs, its file already unlinked, so a stop leaves nothing.
fn recording(a: &mut App) {
    static AT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let at = u64::from(std::process::id()) * 1_000_000 + AT.fetch_add(1, Ordering::Relaxed);
    let r = routwatch::record::Recorder::start(&std::env::temp_dir(), at).expect("a recording");
    let _ = std::fs::remove_file(&r.path);
    a.recorder = Some(r);
}

/// A ledger of `n` days to the fixture's day, so the list has months.
fn with_days(a: &mut App, n: i64) {
    let now = a.snap.as_ref().map_or(0, |s| s.generated_at);
    let today = routwatch::usage::local_day(now).num;
    a.usage.days = (0..n)
        .map(|i| routwatch::usage::DayBucket {
            day: today - n + 1 + i,
            dl: 1_000_000 + i as u64 * 7_919,
            ul: 50_000,
        })
        .collect();
    a.usage.last_at = now;
}

/// Each list open on its tab with rows to move over, the events list on
/// its saved source and on one event's full text, and a list's search.
fn list_contexts() -> Vec<Ctx> {
    vec![
        ctx("ledger list", |a| {
            a.select_tab(Tab::Traffic);
            with_days(a, 70);
            a.open_list(ListKind::Ledger);
        }),
        ctx("events list", |a| {
            with_events(a, 60);
            a.open_list(ListKind::Events);
        }),
        ctx("events list saved", |a| {
            with_events(a, 3);
            a.open_list(ListKind::Events);
            let (tx, _rx) = channel();
            press(a, &tx, key(KeyCode::Right));
        }),
        ctx("events list full text", |a| {
            with_events(a, 3);
            // Longer than the window, so the text has lines to scroll to.
            let long: Vec<String> = (0..400).map(|i| format!("word{i}")).collect();
            a.log(routwatch::app::LogLevel::Warn, long.join(" "));
            a.open_list(ListKind::Events);
            let (tx, _rx) = channel();
            press(a, &tx, key(KeyCode::Enter));
        }),
        ctx("known list", |a| {
            a.select_tab(Tab::Clients);
            a.open_list(ListKind::Known);
        }),
        ctx("speed list", |a| {
            net(2, routwatch::network::view::TopoView::Map)(a);
            a.open_list(ListKind::SpeedTests);
        }),
        ctx("activity list", |a| {
            net(5, routwatch::network::view::TopoView::Map)(a);
            a.net.events = (0..40).map(|i| format!("event {i}")).collect();
            a.open_list(ListKind::Activity);
        }),
        ctx("known list search", |a| {
            a.select_tab(Tab::Clients);
            a.open_list(ListKind::Known);
            let (tx, _rx) = channel();
            press(a, &tx, ch('/'));
        }),
    ]
}

/// A form with a text field, a choice and the buttons of a run.
fn test_form() -> FormState {
    FormState::new(
        FormKind::LatencyRun,
        "A test form",
        vec![
            FormField::Text {
                label: "Host",
                value: "example.com".into(),
                cursor: 11,
            },
            FormField::Choice {
                label: "Protocol",
                options: vec!["ICMP", "TCP 443"],
                chosen: 0,
            },
        ],
        vec!["Start", "Select only", "Cancel"],
    )
}

/// A form with the focus on its text field, on its choice and on its
/// buttons, the closing one selected so Enter has something to do; the run
/// form `u` opens; TARGETS live and in a replay.
fn form_contexts() -> Vec<Ctx> {
    fn latency(a: &mut App) {
        use routwatch::network::view::{NetworkPage as P, TopoView};
        net(P::Latency.index(), TopoView::Map)(a);
    }
    fn targets(a: &mut App) {
        latency(a);
        a.net.target("127.0.0.1").expect("loopback");
        a.net.target("127.0.0.2").expect("loopback");
    }
    let mut out = vec![
        ctx("run form", |a| {
            latency(a);
            a.open_form(FormKind::LatencyRun);
        }),
        ctx("DNS form on a name", |a| {
            a.select_tab(Tab::Dns);
            a.dns.remember_name("lab.example");
            a.open_form(FormKind::DnsName);
        }),
        ctx("DNS form on its text", |a| {
            a.select_tab(Tab::Dns);
            a.dns.name = "lab.example".into();
            a.open_form(FormKind::DnsName);
        }),
        ctx("ping form", |a| {
            a.ping_hosts = vec!["192.0.2.7".into()];
            a.open_form(FormKind::Ping);
        }),
        ctx("targets list", |a| {
            targets(a);
            a.open_list(ListKind::ProbeTargets);
        }),
        Ctx {
            name: "replay targets list".into(),
            setup: Box::new(|a| {
                targets(a);
                a.net.preview = false;
                a.net.replay = Some(Default::default());
                a.open_list(ListKind::ProbeTargets);
            }),
            replay: true,
            size: (120, 40),
        },
    ];
    out.push(ctx("choice window", |a| {
        latency(a);
        a.open_choice(ChoiceKind::Window);
    }));
    out.push(Ctx {
        name: "replay choice window".into(),
        setup: Box::new(|a| {
            latency(a);
            a.net.preview = false;
            a.net.replay = Some(Default::default());
            a.open_choice(ChoiceKind::Mode);
        }),
        replay: true,
        size: (120, 40),
    });
    out.extend(vec![
        ctx("form text field", |a| a.form = Some(test_form())),
        ctx("form choice", |a| {
            let mut f = test_form();
            f.focus = 1;
            a.form = Some(f);
        }),
        ctx("form buttons", |a| {
            let mut f = test_form();
            f.focus = 2;
            f.button = 2;
            a.form = Some(f);
        }),
    ]);
    out
}

/// The help's own sections, last so the slices above keep their contexts:
/// Metrics live and in a replay, and This page with a number selected.
fn help_section_contexts() -> Vec<Ctx> {
    use routwatch::app::HelpPart;
    use routwatch::network::view::TopoView as T;
    let metrics = |a: &mut App| {
        a.help = true;
        a.help_part = HelpPart::Metrics;
        a.help_off = 1;
    };
    let search = |a: &mut App| {
        a.help = true;
        a.help_back = Some((HelpPart::Keys, 1));
        a.open_input(routwatch::app::InputKind::HelpSearch);
        for c in "se".chars() {
            a.input_push(c);
        }
    };
    vec![
        ctx("help search", search),
        ctx("list search", |a| {
            with_events(a, 30);
            a.open_list(ListKind::Events);
            a.open_input(routwatch::app::InputKind::ListSearch);
            a.input_push('s');
        }),
        ctx("client search", |a| {
            a.select_tab(Tab::Clients);
            a.open_input(routwatch::app::InputKind::ClientSearch);
            a.input_push('d');
        }),
        Ctx {
            name: "replay help search".into(),
            setup: Box::new(move |a| {
                a.net.preview = false;
                a.net.replay = Some(Default::default());
                search(a);
            }),
            replay: true,
            size: (120, 40),
        },
        ctx("help Metrics", metrics),
        ctx("help This page on a number", |a| {
            net(1, T::Map)(a);
            a.help = true;
            a.help_part = HelpPart::Page;
            let rows = routwatch::ui::help::selectable_rows(a);
            a.help_off = (0..rows.len())
                .find(|i| {
                    a.help_off = *i as u16;
                    routwatch::ui::help::selected_metric(a).is_some()
                })
                .expect("Latency's This page lists a number") as u16;
        }),
        Ctx {
            name: "replay help Metrics".into(),
            setup: Box::new(move |a| {
                a.net.preview = false;
                a.net.replay = Some(Default::default());
                metrics(a);
            }),
            replay: true,
            size: (120, 40),
        },
        ctx("help This page on a Network page", |a| {
            net(1, T::Map)(a);
            a.help = true;
            a.help_part = HelpPart::Page;
            let rows = routwatch::ui::help::selectable_rows(a);
            a.help_off = (0..rows.len())
                .find(|i| {
                    a.help_off = *i as u16;
                    matches!(
                        routwatch::ui::help::selected_item(a),
                        Some(routwatch::ui::help::HelpItem::Goto { here: false, .. })
                    )
                })
                .expect("Latency's This page lists the other Network pages")
                as u16;
        }),
    ]
}

fn build(c: &Ctx) -> App {
    super::KEY_SANDBOX.with(|s| s.set(true));
    let mut a = rich();
    (c.setup)(&mut a);
    a
}

/// What a key can change that some screen does not draw.
fn unseen(a: &App) -> String {
    format!(
        "{:?}",
        (
            (&a.band_option, a.sms.page, a.sms.scroll, a.net.pinned()),
            (&a.net.topo.selected, &a.net.topo.open, a.net.speed_inspect),
            (a.net.topo.detail, a.net.topo.reread, a.net.attempts_view),
            (a.net.topo.iface, a.net.topo.segment),
            (a.client_sel, a.dash_sel, a.dns_preset, a.sms.cursor),
            (a.band_cursor, a.help_off, a.help_part, a.radio_details_off),
            (a.help_detail, a.help_hit, a.help_back),
            (a.preset_cursor, &a.theme.id, a.paused, a.refresh_ms),
            (a.replay_paused, &a.menu, &a.list),
        )
    )
}

/// Whether `k` changes anything in `c`: the frame, a note, the unseen state,
/// a worker command, the quit flag, or the replay's next step.
fn effect(c: &Ctx, k: KeyEvent) -> bool {
    effect_after(c, None, k)
}

/// The key that undoes a move, so a key that moves back has room to act.
fn opposite(k: KeyEvent) -> Option<KeyEvent> {
    Some(match k.code {
        KeyCode::Char('k') => ch('j'),
        KeyCode::Up => key(KeyCode::Down),
        KeyCode::PageUp => key(KeyCode::PageDown),
        KeyCode::Home => key(KeyCode::End),
        KeyCode::Left => key(KeyCode::Right),
        KeyCode::Char('<') => ch('>'),
        _ => return None,
    })
}

/// [`effect`] after `pre` has been pressed in the same context.
fn effect_after(c: &Ctx, pre: Option<KeyEvent>, k: KeyEvent) -> bool {
    let (w, h) = c.size;
    // A screen that draws a clock or the age of a read changes with time
    // alone, so a frame that moved after the key is compared with a twin of
    // the same context that got no key, drawn at the same moment.
    let prepare = || {
        let mut a = build(c);
        let _ = routwatch::ui::render_to_string(&a, w, h);
        if let Some(p) = pre {
            let (tx, _rx) = channel();
            if c.replay {
                replay_key(&mut a, p);
            } else {
                handle_key(&mut a, p, &tx);
            }
            a.quit = false;
        }
        let _ = routwatch::ui::render_to_string(&a, w, h);
        a
    };
    let mut a = prepare();
    let before = timeless(&routwatch::ui::render_to_string(&a, w, h));
    let (tx, rx) = channel();
    let note = a.notice.as_ref().map(|n| n.1);
    let state = unseen(&a);
    let step = if c.replay {
        matches!(replay_key(&mut a, k), ReplayKey::Quit | ReplayKey::Step)
    } else {
        handle_key(&mut a, k, &tx);
        false
    };
    step || a.quit
        || rx.try_recv().is_ok()
        || a.notice.as_ref().map(|n| n.1) != note
        || unseen(&a) != state
        || {
            // A frame that moved is checked against the twin, built only then.
            let after = timeless(&routwatch::ui::render_to_string(&a, w, h));
            after != before && after != timeless(&routwatch::ui::render_to_string(&prepare(), w, h))
        }
}

/// A frame without the age of the last read (`fresh 3 ms`, `last read 1 ms`),
/// which two frames drawn a millisecond apart print differently. Spaces go too, since
/// a wider number moves the padding after it.
fn timeless(frame: &str) -> String {
    let mut out = String::with_capacity(frame.len());
    let mut rest = frame;
    let next = |r: &str| {
        ["fresh ", "last read "]
            .iter()
            .filter_map(|w| r.find(w).map(|at| (at, w.len())))
            .min()
    };
    while let Some((at, len)) = next(rest) {
        out.push_str(&rest[..at]);
        let tail = &rest[at + len..];
        let tail = tail.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.');
        let tail = tail.trim_start_matches(' ');
        rest = tail.trim_start_matches(|c: char| c.is_ascii_alphabetic());
    }
    out.push_str(rest);
    out.retain(|c| c != ' ');
    out
}

fn matching(a: &App, k: KeyEvent) -> Vec<&'static KeyEntry> {
    keys::active(a)
        .filter(|e| e.matches(k.code, k.modifiers))
        .collect()
}

/// Reverse: a key that changes anything is a key the table names there, or a
/// tab key outside the full view, which says why it is idle.
fn reverse(range: std::ops::Range<usize>) {
    let all = contexts();
    let mut stray = Vec::new();
    for c in &all[range.start.min(all.len())..range.end.min(all.len())] {
        let probe = build(c);
        for k in all_chords() {
            let named = !matching(&probe, k).is_empty()
                || keys::needs_full_view(&probe, k.code, k.modifiers);
            // A difference is confirmed once before it is reported.
            if !named && effect(c, k) && effect(c, k) {
                stray.push(format!("{}: {:?} {:?}", c.name, k.code, k.modifiers));
            }
        }
    }
    assert!(stray.is_empty(), "keys that act with no row: {stray:#?}");
}

// The contexts are split so the halves run on separate test threads.
#[test]
fn table_reverse_tabs_full_and_gauges() {
    reverse(0..20);
}

#[test]
fn table_reverse_tabs_lite_and_dense() {
    reverse(20..40);
}

#[test]
fn table_reverse_pages_and_states() {
    reverse(40..62);
}

#[test]
fn table_reverse_windows() {
    reverse(62..80);
}

#[test]
fn table_reverse_confirms_and_replay() {
    reverse(80..contexts().len() - help_section_contexts().len());
}

#[test]
fn table_reverse_help_sections() {
    let all = contexts().len();
    reverse(all - help_section_contexts().len()..all);
}

/// Rows a test cannot make active without a real probe or trace thread,
/// which preview refuses to start: listed, never silently skipped.
const NEEDS_A_THREAD: &[&str] = &["x"];

/// Forward: every row has an effect in some context where it is active, and
/// so does every chord of it. A row can be a no-op in one state (End when the
/// chart is already live), so one context is not the test. The table is
/// split so the parts run on separate test threads.
#[test]
fn table_forward_every_row_acts_first_third() {
    forward(0, 3);
}

#[test]
fn table_forward_every_row_acts_second_third() {
    forward(1, 3);
}

#[test]
fn table_forward_every_row_acts_last_third() {
    forward(2, 3);
}

fn forward(part: usize, parts: usize) {
    let mine = |at: usize| at % parts == part;
    let all = contexts();
    let mut dead = Vec::new();
    let mut chord_hit: std::collections::HashSet<(usize, usize)> = Default::default();
    let mut row_seen: std::collections::HashSet<usize> = Default::default();
    for c in &all {
        let probe = build(c);
        for e in keys::active(&probe) {
            let at = keys::KEY_TABLE
                .iter()
                .position(|x| std::ptr::eq(x, e))
                .unwrap();
            if !mine(at) {
                continue;
            }
            row_seen.insert(at);
            let mut any = false;
            for (n, chord) in e.chords.iter().enumerate() {
                let Some(k) = chord_event(*chord) else {
                    continue;
                };
                if effect(c, k) || opposite(k).is_some_and(|p| effect_after(c, Some(p), k)) {
                    any = true;
                    chord_hit.insert((at, n));
                }
            }
            if any {
                dead.retain(|d: &String| !d.ends_with(&format!("#{at}")));
            } else if !row_acted(&chord_hit, at) {
                dead.push(format!("{}: {} ({}) #{at}", c.name, e.keys, e.place()));
            }
        }
    }
    dead.retain(|d| {
        let at: usize = d.rsplit('#').next().unwrap().parse().unwrap();
        !row_acted(&chord_hit, at)
    });
    assert!(dead.is_empty(), "rows with no effect anywhere: {dead:#?}");
    let mut never = Vec::new();
    for (at, e) in keys::KEY_TABLE
        .iter()
        .enumerate()
        .filter(|(at, _)| mine(*at))
    {
        if !row_seen.contains(&at) {
            if e.full.is_empty() && NEEDS_A_THREAD.contains(&e.keys) {
                continue;
            }
            never.push(format!("row never active: {} ({})", e.keys, e.place()));
            continue;
        }
        for (n, chord) in e.chords.iter().enumerate() {
            if chord_event(*chord).is_some() && !chord_hit.contains(&(at, n)) {
                never.push(format!(
                    "{chord:?} of {} ({}) never acts",
                    e.keys,
                    e.place()
                ));
            }
        }
    }
    assert!(never.is_empty(), "{never:#?}");
}

fn row_acted(hit: &std::collections::HashSet<(usize, usize)>, at: usize) -> bool {
    hit.iter().any(|(r, _)| *r == at)
}

/// A key event for a chord; `Typed` is any letter.
fn chord_event(c: keys::Chord) -> Option<KeyEvent> {
    use keys::Chord::*;
    Some(match c {
        Key(c) | Plain(c) => ch(c),
        Shift(c) => ch(c.to_ascii_uppercase()),
        Ctrl(c) => KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL),
        Code(KeyCode::BackTab) => KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT),
        Code(code) => key(code),
        Typed => ch('w'),
    })
}

/// The bar, read back from the frame: every key text it draws belongs to a
/// row that answers in that context, and one of that row's chords is admitted
/// there. That each row acts is [`forward`]; together
/// they say the bar offers no key the screen drops.
#[test]
fn status_every_key_on_the_bar_answers() {
    let mut wrong = Vec::new();
    let mut drawn_any = 0;
    for c in contexts() {
        let probe = build(&c);
        let frame = routwatch::ui::render_to_string(&probe, 300, 40);
        let row = frame.lines().last().unwrap_or_default().to_string();
        let texts: Vec<&str> = keys::KEY_TABLE
            .iter()
            .map(|e| e.bar)
            .filter(|b| !b.is_empty())
            .collect();
        for text in texts {
            // A bar text is drawn between separators, never as part of another.
            let drawn = [" · ", " Replay · "]
                .iter()
                .any(|sep| row.contains(&format!("{sep}{text} ·")))
                || row.trim_end().ends_with(&format!(" · {text}"));
            if !drawn {
                continue;
            }
            drawn_any += 1;
            let answers = keys::active(&probe).filter(|e| e.bar == text).any(|e| {
                e.chords
                    .iter()
                    .filter_map(|c| chord_event(*c))
                    .any(|k| keys::admit(&probe, k.code, k.modifiers) == keys::Admit::Yes)
            });
            if !answers {
                wrong.push(format!("{}: {text:?} in {row:?}", c.name));
            }
        }
    }
    assert!(drawn_any > 100, "the bars drew {drawn_any} keys");
    assert!(
        wrong.is_empty(),
        "keys on the bar that do not answer: {wrong:#?}"
    );
}

// --- one name for the DNS reset, and a hidden setting ---

#[test]
fn dns_reset_is_z_on_the_bar_and_d_upper_resets() {
    {
        let tab = Tab::Dns;
        let mut a = app();
        a.select_tab(tab);
        let row = status_row(&a, 300, 40);
        assert!(row.contains("z auto DNS"), "{tab:?}: {row}");
        assert!(!row.contains("D auto"), "{tab:?}: {row}");
        let (tx, _rx) = channel();
        // An upper-case D without the Shift flag is still the reset.
        press(&mut a, &tx, key(KeyCode::Char('D')));
        assert!(a.input.is_none(), "{tab:?}: D opened the edit field");
        assert!(
            matches!(
                a.write.intent(),
                Some(routwatch::write::WriteIntent::ResetDns)
            ),
            "{tab:?}: D stages the reset z stages"
        );
    }
}

#[test]
fn dns_hidden_setting_says_so_and_leaves_the_bar() {
    {
        let tab = Tab::Dns;
        let mut a = app();
        a.select_tab(tab);
        hide_dns(&mut a);
        let row = status_row(&a, 300, 40);
        for gone in ["d type", "d edit DNS", "z auto DNS"] {
            assert!(!row.contains(gone), "{tab:?}: {gone} on {row}");
        }
        for k in [ch('d'), ch('z'), ch('D')] {
            let (tx, _rx) = channel();
            let mut b = app();
            b.select_tab(tab);
            hide_dns(&mut b);
            press(&mut b, &tx, k);
            assert!(b.input.is_none() && b.write.intent().is_none(), "{k:?}");
            let said = b.notice.map(|n| n.0).unwrap_or_default();
            assert_eq!(said, "this router hides its DNS setting", "{tab:?} {k:?}");
        }
    }
}

// --- the acceptance line: the help sends nothing of its own ---

#[test]
fn no_request_from_the_help() {
    // Opening, moving in, switching the sections of and closing the help sends
    // nothing, on every tab, and a measurement that runs goes on: Esc closes
    // the help and leaves a running speed test alone.
    for tab in Tab::ALL {
        let (tx, rx) = channel();
        let mut a = rich();
        a.extras = None;
        a.select_tab(tab);
        a.speed_running = true;
        for k in [
            ch('?'),
            ch('j'),
            key(KeyCode::Enter),
            key(KeyCode::Right),
            ch('j'),
            key(KeyCode::PageDown),
            key(KeyCode::Right),
            key(KeyCode::PageDown),
            key(KeyCode::Left),
            key(KeyCode::Left),
            ch('k'),
            key(KeyCode::Esc),
        ] {
            press(&mut a, &tx, k);
        }
        assert!(!a.help, "{tab:?}");
        assert_eq!(sent(&rx), Vec::<String>::new(), "{tab:?}");
        assert!(a.speed_running, "{tab:?}");
        assert!(
            !a.speed_cancel.load(std::sync::atomic::Ordering::Relaxed),
            "{tab:?}: the help stopped the speed test"
        );
    }
    // The same switch with and without a window open sends the same commands.
    for open in ["none", "help", "feed"] {
        for k in [ch('6'), ch('7'), ch('0'), key(KeyCode::Tab)] {
            let run = |open: &str| {
                let (tx, rx) = channel();
                let mut a = rich();
                a.extras = None;
                match open {
                    "help" => a.help = true,
                    "feed" => a.events_open = true,
                    _ => {}
                }
                press(&mut a, &tx, k);
                (sent(&rx), a.tab)
            };
            assert_eq!(run(open), run("none"), "{open} {k:?}");
        }
    }
    // On a Network page, Enter on another page's row opens that page and
    // sends nothing.
    let (tx, rx) = channel();
    let mut a = rich();
    a.extras = None;
    net(1, routwatch::network::view::TopoView::Map)(&mut a);
    for k in [ch('?'), ch('k'), key(KeyCode::Enter)] {
        press(&mut a, &tx, k);
    }
    assert!(a.help);
    assert_ne!(a.net.page, 1, "Enter on a page row stayed on Latency");
    assert_eq!(sent(&rx), Vec::<String>::new());
}

/// Enter on a row of NETWORK PAGES opens that page from every Network page
/// and from Classic, the help open on its This page from the first step or
/// key and the top of the section; on the page in view it does nothing and
/// the status row does not offer it. Nothing is sent and no run starts. A
/// fresh open and a return through the sections start at the same row.
#[test]
fn enter_moves_between_network_pages() {
    use routwatch::app::HelpPart;
    use routwatch::help_pages::{network_pages, page_id, show_page, PageId};
    use routwatch::ui::help::{page_start, selectable_rows, selected_item, HelpItem};
    let mut from_all = network_pages();
    from_all.push(PageId::Classic);
    for from in from_all {
        for to in network_pages() {
            let (tx, rx) = channel();
            let mut a = rich();
            a.extras = None;
            a.select_tab(Tab::Network);
            if from == PageId::Classic {
                a.net.classic = true;
            } else {
                show_page(&mut a, from);
            }
            press(&mut a, &tx, ch('?'));
            assert_eq!(a.help_off, page_start(&a), "{from:?}: a fresh open");
            let runs = a.net.active().count();
            let rows = selectable_rows(&a);
            let at = (0..rows.len())
                .find(|i| {
                    a.help_off = *i as u16;
                    matches!(selected_item(&a), Some(HelpItem::Goto { page, .. }) if page == to)
                })
                .unwrap_or_else(|| panic!("{from:?} lists no row for {to:?}"))
                as u16;
            a.help_off = at;
            let place = |a: &App| (page_id(a), a.net.page, a.net.classic, a.net.topo.view);
            let before = place(&a);
            let (own, global) = routwatch::keys::status_hints(&a);
            let offered = own.iter().chain(&global).any(|h| h.starts_with("Enter"));
            press(&mut a, &tx, key(KeyCode::Enter));
            assert!(a.help, "{from:?} -> {to:?}: the help closed");
            assert_eq!(a.help_part, HelpPart::Page, "{from:?} -> {to:?}");
            if from == to {
                assert!(!offered, "{from:?}: Enter offered on the page in view");
                assert_eq!(
                    place(&a),
                    before,
                    "{from:?}: Enter on the page in view moved"
                );
                assert_eq!(a.help_off, at, "{from:?}: the selection moved");
            } else {
                assert!(offered, "{from:?} -> {to:?}: Enter not offered");
                assert_eq!(page_id(&a), to, "{from:?} -> {to:?}");
                assert!(!a.net.classic);
                assert_eq!(a.help_off, page_start(&a), "{from:?} -> {to:?}: start row");
                assert_eq!(a.help_top.get(), 0, "{from:?} -> {to:?}: window top");
            }
            assert_eq!(sent(&rx), Vec::<String>::new(), "{from:?} -> {to:?}");
            assert_eq!(
                a.net.active().count(),
                runs,
                "{from:?} -> {to:?}: a run started"
            );
        }
    }
    // Back to This page through the other sections: the same start row.
    let (tx, _rx) = channel();
    let mut a = rich();
    net(1, routwatch::network::view::TopoView::Map)(&mut a);
    press(&mut a, &tx, ch('?'));
    for k in [
        ch('k'),
        key(KeyCode::Right),
        key(KeyCode::Right),
        key(KeyCode::Right),
    ] {
        press(&mut a, &tx, k);
    }
    assert_eq!(a.help_part, HelpPart::Page);
    assert_eq!(a.help_off, page_start(&a), "a return through the sections");
    // `/` finds a page row, and its Enter stands on the row without moving.
    press(&mut a, &tx, ch('/'));
    for c in "topology map".chars() {
        press(&mut a, &tx, ch(c));
    }
    press(&mut a, &tx, key(KeyCode::Enter));
    assert_eq!(a.help_part, HelpPart::Page);
    assert_eq!(
        page_id(&a),
        PageId::Net(routwatch::network::view::NetworkPage::Latency)
    );
    assert!(matches!(
        selected_item(&a),
        Some(HelpItem::Goto {
            page: PageId::Topo(routwatch::network::view::TopoView::Map),
            ..
        })
    ));
}

// --- docs/keys.md lists the table, and the table lists docs/keys.md ---

#[test]
fn docs_keys_md_is_the_table() {
    let doc = include_str!("../docs/keys.md");
    let want = keys::docs_table();
    let begin = "<!-- keys:begin -->\n";
    let end = "<!-- keys:end -->";
    let at = doc.find(begin).expect("the generated block begins") + begin.len();
    let to = doc[at..].find(end).expect("the generated block ends") + at;
    let got = &doc[at..to];
    if got != want {
        let missing: Vec<&str> = want.lines().filter(|l| !got.contains(l)).collect();
        let extra: Vec<&str> = got.lines().filter(|l| !want.contains(l)).collect();
        panic!(
            "docs/keys.md differs from the table\nmissing: {missing:#?}\nextra: {extra:#?}\n\nthe block is:\n{want}"
        );
    }
}

/// Each tab's bar leads with the tab's own keys, in the order its hints
/// have always used, before keys it shares with other tabs and the global ones.
#[test]
fn status_bar_leads_with_each_tab_own_keys() {
    let want: [(Tab, &[&str]); 10] = [
        (Tab::Dashboard, &["j/k", "enter open", "s sort"]),
        (Tab::Bands, &["space tick", "s save", "a apply"]),
        (Tab::Traffic, &["b reset budget"]),
        (
            Tab::Network,
            &["Enter start latency run", "c Classic", "* rec"],
        ),
        (Tab::Clients, &["j/k", "/ search", "f filter"]),
        (Tab::Sms, &["j/k", "Enter open", "space mark"]),
        (Tab::Device, &["x dump json", "b restart", "W renew"]),
        (Tab::Dns, &["m measure", "x stop", "n test name"]),
        (Tab::Signal, &["d details"]),
        (Tab::Align, &["h scale", "d details"]),
    ];
    for (tab, first) in want {
        let mut a = app();
        a.select_tab(tab);
        let (own, _) = keys::status_hints(&a);
        assert!(own.starts_with(first), "{tab:?}: {own:?}");
        // The drawn bar shows them too, in that order.
        let row = status_row(&a, 200, 40);
        assert!(row.contains(&first.join(" · ")), "{tab:?}: {row}");
    }
    // At 120 columns DNS still names its measurement keys first.
    let mut a = app();
    a.select_tab(Tab::Dns);
    let row = status_row(&a, 120, 40);
    assert!(row.contains("m measure · x stop · n test name"), "{row}");
}

/// Correlation leads with the keys only that page has, the event walk, the
/// lanes and the filter, before the keys it shares with Latency and
/// Diagnostics, so a 120 column bar still shows them.
#[test]
fn correlation_bar_leads_with_its_own_keys() {
    let mut a = app();
    net(4, routwatch::network::view::TopoView::Map)(&mut a);
    let (own, _) = keys::status_hints(&a);
    assert_eq!(
        own[..4],
        ["</> event", "m lanes", "f filter", "j/k sample"],
        "{own:?}"
    );
    // The keys follow the session prefix of the row, and these three come first.
    let row = status_row(&a, 120, 40);
    let keys = row.find(" · </> event").map(|at| &row[at + " · ".len()..]);
    assert!(
        keys.is_some_and(|k| k.starts_with("</> event · m lanes · f filter · ")),
        "{row}"
    );
}

/// `n` on Latency switches the target Correlation's lanes read, live and in
/// a replay, and Correlation's drawn reading follows it.
#[test]
fn n_on_latency_switches_the_target_correlation_reads() {
    for replay in [false, true] {
        let mut a = rich();
        if replay {
            a.net.preview = false;
            a.net.replay = Some(Default::default());
        }
        net(4, routwatch::network::view::TopoView::Map)(&mut a);
        let before = (
            format!("{:?}", a.net.key()),
            routwatch::ui::render_to_string(&a, 120, 40),
        );
        a.net.page = 1;
        if replay {
            replay_key(&mut a, ch('n'));
        } else {
            let (tx, _rx) = channel();
            press(&mut a, &tx, ch('n'));
        }
        a.net.page = 4;
        let after = (
            format!("{:?}", a.net.key()),
            routwatch::ui::render_to_string(&a, 120, 40),
        );
        assert_ne!(
            before.0, after.0,
            "replay {replay}: the target did not change"
        );
        assert_ne!(
            before.1, after.1,
            "replay {replay}: the frame did not change"
        );
    }
}

/// A replay has no live run: `*` and `x` say so instead of doing nothing.
#[test]
fn replay_record_and_cancel_say_why_they_do_nothing() {
    use routwatch::network::view::TopoView as T;
    for (page, view, k, said) in [
        (1, T::Map, '*', "nothing live to record here"),
        (1, T::Map, 'x', "nothing is running to cancel"),
        (5, T::Map, 'x', "nothing is running to cancel"),
        (3, T::Path, 'x', "no trace is running"),
    ] {
        let mut a = rich();
        a.net.preview = false;
        a.net.replay = Some(Default::default());
        net(page, view)(&mut a);
        replay_key(&mut a, ch(k));
        assert_eq!(
            a.notice.map(|n| n.0).as_deref(),
            Some(said),
            "page {page} {view:?} {k}"
        );
    }
}

// --- the `:` menu ---

/// What a run of keys leaves behind in `c`: the frame without its clocks and
/// digits, the notice, the unseen state, the quit flag, the kinds of the
/// commands sent, and the replay's answer to the last key.
type Outcome = (
    String,
    Option<String>,
    String,
    bool,
    Vec<String>,
    Option<String>,
);

fn outcome(c: &Ctx, keys: &[KeyEvent]) -> Outcome {
    let (w, h) = c.size;
    let mut a = build(c);
    let _ = routwatch::ui::render_to_string(&a, w, h);
    let (tx, rx) = channel();
    let mut last = None;
    for k in keys {
        if c.replay {
            last = Some(format!("{:?}", replay_key(&mut a, *k)));
        } else {
            handle_key(&mut a, *k, &tx);
        }
    }
    // A dump's file name and a notice carry the second they were made in,
    // and the header the time a poll took: a run of digits is one mark, so
    // two times of different digit widths read alike.
    let no_digits = |s: String| {
        let mut out = String::with_capacity(s.len());
        for c in s.chars() {
            if !c.is_ascii_digit() {
                out.push(c);
            } else if !out.ends_with('#') {
                out.push('#');
            }
        }
        out
    };
    let frame = no_digits(timeless(&routwatch::ui::render_to_string(&a, w, h)));
    let sent = rx
        .try_iter()
        .map(|c| {
            let s = format!("{c:?}");
            s.split(['(', ' ', '{'])
                .next()
                .unwrap_or_default()
                .to_string()
        })
        .collect();
    let note = a.notice.clone().map(|n| no_digits(n.0));
    (frame, note, unseen(&a), a.quit, sent, last)
}

/// Choosing a command in the menu, by Enter on its row or by its key, acts
/// as the key pressed on the screen: the same frame, notice, state, quit
/// flag and commands to the worker, live and in a replay, on every tab,
/// Network page and Topology view the sweeps press keys in.
#[test]
fn menu_commands_act_as_their_keys() {
    let colon = ch(':');
    let mut checked = 0;
    for c in contexts() {
        let probe = build(&c);
        if probe.view != View::Full || keys::top_layer(&probe) != keys::KeyLayer::Base {
            continue;
        }
        let rows = keys::menu_rows(&probe);
        // A list row opens its list, which the list tests cover.
        for (i, e) in rows
            .iter()
            .enumerate()
            .filter_map(|(i, r)| r.entry().map(|e| (i, e)))
        {
            let (code, mods) = e.chords[0].key_event().expect("a pressable chord");
            let direct = KeyEvent::new(code, mods);
            let want = outcome(&c, &[direct]);
            let mut by_enter = vec![colon];
            by_enter.extend(std::iter::repeat_n(ch('j'), i));
            by_enter.push(key(KeyCode::Enter));
            // Enter on a command with a window opens it; enter_opens_the_window
            // covers those.
            if routwatch::viewers::opens_window(&probe, e).is_none() {
                assert_eq!(
                    outcome(&c, &by_enter),
                    want,
                    "{}: Enter on {}",
                    c.name,
                    e.keys
                );
            }
            if matches!(code, KeyCode::Char(_)) {
                assert_eq!(
                    outcome(&c, &[colon, direct]),
                    want,
                    "{}: {} typed in the menu",
                    c.name,
                    e.keys
                );
            }
            checked += 1;
        }
    }
    assert!(checked > 100, "{checked} commands checked");
}

/// Inside the menu Tab and the digits do nothing, q and Ctrl+C quit, and
/// outside the full view `:` says why it does nothing. The narrow status
/// rows keep their tail without the menu's key.
#[test]
fn the_menu_holds_its_keys() {
    let (tx, rx) = channel();
    for k in [key(KeyCode::Tab), ch('3'), ch('0')] {
        let mut a = app();
        a.select_tab(Tab::Traffic);
        a.open_menu();
        let before = (a.menu.clone(), a.tab);
        press(&mut a, &tx, k);
        assert_eq!((a.menu.clone(), a.tab), before, "{k:?}");
    }
    for k in [ch('q'), ctrl_c()] {
        let mut a = app();
        a.open_menu();
        press(&mut a, &tx, k);
        assert!(a.quit, "{k:?}");
    }
    let mut a = app();
    a.view = View::Gauges;
    press(&mut a, &tx, ch(':'));
    assert!(a.menu.is_none());
    assert_eq!(a.notice.map(|n| n.0).as_deref(), Some(keys::FULL_VIEW_NOTE));
    assert_eq!(sent(&rx), Vec::<String>::new());
    for (w, h) in [(24u16, 6u16), (60, 24)] {
        for tab in Tab::ALL {
            let mut a = app();
            a.select_tab(tab);
            let row = status_row(&a, w, h);
            assert!(!row.contains(": menu"), "{tab:?} {w}x{h}: {row}");
        }
    }
    // A wide row names it.
    let mut a = app();
    a.select_tab(Tab::Traffic);
    assert!(status_row(&a, 212, 40).contains(" · : menu · q quit"));
}

/// The menu's rows are drawn whole at every size it is opened at.
#[test]
fn the_menu_draws_whole_rows() {
    for (w, h) in [(60u16, 12u16), (80, 24), (100, 28), (120, 40), (212, 68)] {
        for tab in Tab::ALL {
            let mut a = rich();
            a.select_tab(tab);
            a.open_menu();
            let frame = routwatch::ui::render_to_string(&a, w, h);
            let rows = keys::menu_rows(&a);
            let first = rows.first().and_then(|r| r.entry());
            if let Some(e) = first {
                // The row, not the pane beside it that also names the command.
                let line = frame
                    .lines()
                    .find(|l| {
                        l.split_once(e.short)
                            .is_some_and(|(pre, _)| pre.trim_end().ends_with(e.keys))
                    })
                    .unwrap_or_else(|| panic!("{tab:?} {w}x{h}: {} not drawn\n{frame}", e.short));
                // The row inside the box: between the borders around it.
                let cells: Vec<char> = line.chars().collect();
                let at = line[..line.find(e.short).unwrap()].chars().count();
                let left = cells[..at].iter().rposition(|c| *c == '│').unwrap_or(0);
                let right = cells[at..]
                    .iter()
                    .position(|c| *c == '│')
                    .map_or(cells.len(), |p| at + p);
                let line: String = cells[left..right].iter().collect();
                assert!(!line.contains('…'), "{tab:?} {w}x{h}: {line}");
                if let Some(v) = routwatch::viewers::menu_value(&a, e) {
                    assert!(line.contains(&v), "{tab:?} {w}x{h}: no value {v:?}: {line}");
                }
            }
            // The window keeps its box while the selection moves.
            let corner = |frame: &str| {
                frame
                    .lines()
                    .position(|l| l.contains("┌ MENU"))
                    .map(|y| (y, frame.lines().nth(y).unwrap().find("┌ MENU")))
            };
            let first_box = corner(&frame);
            let mut moved = a;
            let (tx, _rx) = channel();
            for _ in 0..rows.len() {
                press(&mut moved, &tx, ch('j'));
                let again = routwatch::ui::render_to_string(&moved, w, h);
                assert_eq!(corner(&again), first_box, "{tab:?} {w}x{h}: the menu moved");
                let bottom = |f: &str| f.lines().position(|l| l.contains('└'));
                assert_eq!(bottom(&again), bottom(&frame), "{tab:?} {w}x{h}: height");
            }
            assert!(frame.contains("MENU"), "{tab:?} {w}x{h}\n{frame}");
        }
    }
}

// --- the lists ---

/// Opening a list from the menu and every key inside it sends nothing to
/// the worker and opens no write, live and in a replay; `c` copies through
/// the Clients path, which the key sandbox turns into a note.
#[test]
fn a_list_sends_nothing_and_writes_nothing() {
    use routwatch::write::WriteState;
    let keys_in_list = [
        ch('j'),
        ch('k'),
        key(KeyCode::PageDown),
        key(KeyCode::PageUp),
        key(KeyCode::End),
        key(KeyCode::Home),
        key(KeyCode::Right),
        key(KeyCode::Left),
        ch('f'),
        ch('c'),
        key(KeyCode::Enter),
        key(KeyCode::Esc),
        ch('/'),
        ch('x'),
        key(KeyCode::Enter),
        key(KeyCode::Esc),
    ];
    for replay in [false, true] {
        for tab in [Tab::Traffic, Tab::Dashboard, Tab::Clients] {
            let mut a = rich();
            if replay {
                a.net.replay = Some(0);
            }
            with_events(&mut a, 30);
            with_days(&mut a, 70);
            a.select_tab(tab);
            let (tx, rx) = channel();
            let go = |a: &mut App, k: KeyEvent| {
                if replay {
                    replay_key(a, k);
                } else {
                    press(a, &tx, k);
                }
                let _ = routwatch::ui::render_to_string(a, 100, 28);
            };
            go(&mut a, ch(':'));
            go(&mut a, key(KeyCode::Enter));
            assert!(a.list.is_some(), "{tab:?} replay={replay}");
            for k in keys_in_list {
                go(&mut a, k);
            }
            assert_eq!(sent(&rx), Vec::<String>::new(), "{tab:?} replay={replay}");
            assert!(
                matches!(a.write, WriteState::Idle),
                "{tab:?} replay={replay}"
            );
            assert!(!a.quit);
            assert!(
                a.list.as_ref().is_none_or(|l| l.saved.is_none()),
                "{tab:?}: no saved log is read without the live screen's path"
            );
        }
    }
}

/// Tab and the digits do nothing in a list, q and Ctrl+C quit.
#[test]
fn a_list_holds_its_keys() {
    let (tx, _rx) = channel();
    for k in [key(KeyCode::Tab), ch('3'), ch('0')] {
        let mut a = rich();
        a.select_tab(Tab::Clients);
        a.open_list(ListKind::Known);
        let before = (a.list.clone(), a.tab);
        press(&mut a, &tx, k);
        assert_eq!((a.list.clone(), a.tab), before, "{k:?}");
    }
    for k in [ch('q'), ctrl_c()] {
        let mut a = rich();
        a.open_list(ListKind::Events);
        press(&mut a, &tx, k);
        assert!(a.quit, "{k:?}");
    }
}

/// A list's window keeps one box over its months, sources, filters and
/// searches at every size, every theme and both graph styles, draws its
/// rows whole (an event's message may be cut: Enter shows it all), and
/// names its rows below the window.
#[test]
fn a_list_keeps_its_size_and_draws_whole_rows() {
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;
    let box_of = |a: &App, w: u16, h: u16| -> (String, (usize, usize)) {
        let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
        term.draw(|f| routwatch::ui::draw(f, a)).unwrap();
        let buf = term.backend().buffer();
        let text: Vec<String> = (0..h)
            .map(|y| (0..w).map(|x| buf[(x, y)].symbol()).collect())
            .collect();
        let body = routwatch::ui::body_rect(ratatui::layout::Rect::new(0, 0, w, h));
        // The box's top-left corner: the corner before the list's title.
        let title = a.list.as_ref().map_or("", |l| l.kind.title());
        let at = (body.y..body.bottom())
            .find_map(|y| {
                let row = &text[y as usize];
                let x = row.find(&format!("┌ {title}"))?;
                Some((row[..x].chars().count(), y as usize))
            })
            .unwrap_or((usize::MAX, usize::MAX));
        (text.join("\n"), at)
    };
    for (w, h) in [(60u16, 12u16), (80, 24), (100, 28), (120, 40), (212, 68)] {
        for theme in routwatch::theme::names() {
            for graph in [
                routwatch::theme::GraphStyle::Braille,
                routwatch::theme::GraphStyle::Ascii,
            ] {
                let mut a = rich();
                a.theme = routwatch::theme::by_name(theme);
                a.graph = graph;
                with_events(&mut a, 40);
                with_days(&mut a, 70);
                let (tx, _rx) = channel();
                for (tab, kind, steps) in [
                    (
                        Tab::Traffic,
                        ListKind::Ledger,
                        vec![key(KeyCode::Right), key(KeyCode::Right)],
                    ),
                    (
                        Tab::Dashboard,
                        ListKind::Events,
                        vec![ch('f'), key(KeyCode::Right), ch('f')],
                    ),
                    (
                        Tab::Clients,
                        ListKind::Known,
                        vec![ch('/'), ch('o'), key(KeyCode::Enter)],
                    ),
                ] {
                    a.select_tab(tab);
                    a.open_list(kind);
                    let (frame, first) = box_of(&a, w, h);
                    let what = format!("{kind:?} {theme} {graph:?} {w}x{h}");
                    assert!(frame.contains(kind.title()), "{what}\n{frame}");
                    assert_ne!(first.0, usize::MAX, "{what}: no box\n{frame}");
                    for k in steps {
                        press(&mut a, &tx, k);
                        let (frame, at) = box_of(&a, w, h);
                        assert_eq!(at, first, "{what}: the box moved after {k:?}\n{frame}");
                        if kind != ListKind::Events {
                            let inside: Vec<&str> =
                                frame.lines().filter(|l| l.contains('│')).collect();
                            for l in inside {
                                let start = l.find('│').unwrap();
                                let end = l.rfind('│').unwrap();
                                assert!(!l[start..end].contains('…'), "{what}: {l}");
                            }
                        }
                    }
                    let rows = routwatch::viewers::list_rows(&a);
                    // A whole month is one page where the screen holds the
                    // ledger's window.
                    if kind == ListKind::Ledger && h >= 40 {
                        assert_eq!(rows.len(), 31, "{what}: a long month in view");
                        assert!(a.list_page.get() >= rows.len(), "{what}: the month is cut");
                    }
                    let shown = a.list_page.get().min(rows.len());
                    if rows.len() > shown {
                        let more = format!("{} more", rows.len() - shown);
                        assert!(
                            frame.contains(&more) || box_of(&a, w, h).0.contains(&more),
                            "{what}: {more}"
                        );
                    }
                    press(&mut a, &tx, key(KeyCode::Esc));
                    assert!(a.list.is_none(), "{what}");
                }
            }
        }
    }
}

/// A panel that shows part of its rows says how many of how many and how
/// to see them all; one that shows them all says nothing more, and a
/// narrow panel drops the hint whole.
#[test]
fn a_panel_names_the_rows_it_hides() {
    let mut a = rich();
    with_events(&mut a, 120);
    with_days(&mut a, 120);
    for (tab, name, kind) in [
        (Tab::Dashboard, "EVENTS / ERRORS", ListKind::Events),
        (Tab::Traffic, "LEDGER", ListKind::Ledger),
    ] {
        a.select_tab(tab);
        let frame = routwatch::ui::render_to_string(&a, 120, 40);
        let title = frame
            .lines()
            .find(|l| l.contains(name))
            .unwrap_or_else(|| panic!("{name}\n{frame}"));
        let shown = a.panel_counts.get(kind).expect("the panel was drawn");
        let total = routwatch::viewers::list_len(&a, kind);
        assert!(shown < total, "{name}: {shown} of {total}");
        assert!(
            title.contains(&format!("{shown} of {total} · : opens")),
            "{title}"
        );
        // The menu row says the same count.
        let (tx, _rx) = channel();
        press(&mut a, &tx, ch(':'));
        let menu = routwatch::ui::render_to_string(&a, 120, 40);
        assert!(menu.contains(&format!("{shown} of {total}")), "{menu}");
        press(&mut a, &tx, key(KeyCode::Esc));
    }
    // All rows shown: no hint.
    let mut a = rich();
    a.event_log.clear();
    with_events(&mut a, 2);
    let frame = routwatch::ui::render_to_string(&a, 120, 40);
    assert!(!frame.contains(": opens"), "{frame}");
    // A hint that does not fit drops whole.
    let t = routwatch::ui::dialog::with_hint(&["EVENTS / ERRORS"], 4, 200, 30);
    assert_eq!(t, "EVENTS / ERRORS");
    let t = routwatch::ui::dialog::with_hint(&["LEDGER", "local", "per day"], 9, 200, 40);
    assert_eq!(t, "LEDGER · local · 9 of 200 · : opens");
    let t = routwatch::ui::dialog::with_hint(&["LEDGER", "local", "per day"], 9, 200, 36);
    assert_eq!(t, "LEDGER · 9 of 200 · : opens");
}

// --- the status row's menu key and the list's own keys ---

/// From 80 columns on, every tab names `: menu` just before `q quit`, live
/// and in a replay; the section's keys and `i events` give it the room.
#[test]
fn the_menu_key_shows_from_80_columns_on_every_tab() {
    for replay in [false, true] {
        for tab in Tab::ALL {
            for w in [80u16, 100, 120, 160] {
                let mut a = rich();
                if replay {
                    a.net.replay = Some(0);
                }
                a.select_tab(tab);
                let row = status_row(&a, w, 40);
                assert!(
                    row.trim_end().ends_with(": menu · q quit · ? help"),
                    "{tab:?} {w} replay={replay}: {row}"
                );
                // `i events` gives way before the section's first key does.
                let (own, _) = keys::status_hints(&a);
                if row.contains("i events") {
                    assert!(row.contains(own[0]), "{tab:?} {w}: {row}");
                }
            }
        }
    }
}

/// A list's own keys come right after `Esc` and the move, before the paging
/// keys; from 80 columns every one of them is on the window's last line.
#[test]
fn a_list_names_its_own_keys_before_paging() {
    let (tx, _rx) = channel();
    let cases: [(&str, Tab, ListKind, &[&str]); 3] = [
        ("ledger", Tab::Traffic, ListKind::Ledger, &["←/→ month"]),
        (
            "events",
            Tab::Dashboard,
            ListKind::Events,
            &["←/→ source", "f filter", "/ search", "Enter full text"],
        ),
        (
            "known",
            Tab::Clients,
            ListKind::Known,
            &["/ search", "c copy MAC"],
        ),
    ];
    for (w, h) in [(60u16, 12u16), (80, 24), (100, 28), (120, 40), (212, 68)] {
        for (name, tab, kind, own) in cases {
            let mut a = rich();
            with_events(&mut a, 40);
            with_days(&mut a, 70);
            a.select_tab(tab);
            press(&mut a, &tx, ch(':'));
            a.open_list(kind);
            let frame = routwatch::ui::render_to_string(&a, w, h);
            let line = frame
                .lines()
                .find(|l| l.contains("Esc close"))
                .unwrap_or_else(|| panic!("{name} {w}x{h}: no key line\n{frame}"));
            let shown: Vec<&&str> = own.iter().filter(|k| line.contains(**k)).collect();
            if w >= 80 || line.contains("PgUp/PgDn") {
                assert_eq!(shown.len(), own.len(), "{name} {w}x{h}: {line}");
            } else {
                assert!(line.contains(own[0]), "{name} {w}x{h}: {line}");
            }
        }
    }
}

/// The menu keeps the rows and the size it opened with: a command that
/// stops answering while it is open stays where it was, and Enter on it does
/// what its key does now.
#[test]
fn the_menu_keeps_its_rows_while_it_is_open() {
    let (tx, _rx) = channel();
    let setup = |a: &mut App| {
        net(1, routwatch::network::view::TopoView::Map)(a);
    };
    let mut a = rich();
    setup(&mut a);
    a.speed_running = true;
    press(&mut a, &tx, ch(':'));
    let rows = keys::menu_rows(&a);
    let at = rows
        .iter()
        .position(|r| r.entry().is_some_and(|e| e.keys == "x"))
        .expect("x is in the menu");
    for _ in 0..at {
        press(&mut a, &tx, ch('j'));
    }
    let corner = |f: &str| {
        f.lines()
            .enumerate()
            .find_map(|(y, l)| l.find("┌ MENU").map(|x| (y, l[..x].chars().count())))
            .expect("the menu is drawn")
    };
    let before = routwatch::ui::render_to_string(&a, 120, 40);
    // The speed test ends while the menu is open.
    a.speed_running = false;
    let after = routwatch::ui::render_to_string(&a, 120, 40);
    assert_eq!(corner(&after), corner(&before), "the window moved\n{after}");
    let marked = after
        .lines()
        .find(|l| l.contains("› "))
        .unwrap_or_else(|| panic!("no selected row\n{after}"));
    assert!(marked.contains("cancel the runs"), "{marked}");
    press(&mut a, &tx, key(KeyCode::Enter));
    let mut direct = rich();
    setup(&mut direct);
    press(&mut direct, &tx, ch('x'));
    assert_eq!(
        a.notice.as_ref().map(|n| n.0.clone()),
        direct.notice.as_ref().map(|n| n.0.clone())
    );
}

// --- the form ---

/// A text field takes every letter, q, the colon and the digits included,
/// and Tab does not switch the tab under it; Ctrl+C still quits, and q
/// quits once the focus leaves the text.
#[test]
fn a_text_field_takes_every_letter() {
    let (tx, rx) = channel();
    let mut a = app();
    a.select_tab(Tab::Traffic);
    let mut f = test_form();
    if let Some(FormField::Text { value, cursor, .. }) = f.fields.first_mut() {
        value.clear();
        *cursor = 0;
    }
    a.form = Some(f);
    for k in [
        ch('q'),
        ch(':'),
        ch('1'),
        ch('9'),
        ch('j'),
        ch('k'),
        key(KeyCode::Tab),
    ] {
        press(&mut a, &tx, k);
    }
    let form = a.form.as_ref().expect("the form stays open");
    assert_eq!(form.text(0), Some("q:19jk"));
    assert_eq!(a.tab, Tab::Traffic);
    assert!(!a.quit);
    press(&mut a, &tx, ctrl_c());
    assert!(a.quit, "Ctrl+C quits from the text field");
    let mut a = app();
    let mut f = test_form();
    f.focus = 1;
    a.form = Some(f);
    press(&mut a, &tx, ch('3'));
    assert_eq!(
        a.tab,
        app().tab,
        "a digit off a text field switches nothing"
    );
    press(&mut a, &tx, ch('q'));
    assert!(a.quit, "q quits off a text field");
    assert_eq!(sent(&rx), Vec::<String>::new());
}

/// Esc closes a form that was edited all over and leaves the session as it
/// was before the form opened.
#[test]
fn esc_leaves_no_trace() {
    let (tx, rx) = channel();
    let mut a = rich();
    a.select_tab(Tab::Network);
    let dir = std::env::temp_dir().join(format!("rw-form-esc-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("scratch dir");
    let cfg = dir.join("config.toml");
    std::fs::write(&cfg, "refresh_ms = 2000\n").expect("scratch config");
    a.config_path = Some(cfg.clone());
    let look = |a: &App| {
        (
            a.tab,
            a.net.page,
            a.net.key().cloned(),
            a.net.mode,
            a.net.streams().len(),
            a.notice.as_ref().map(|n| n.0.clone()),
            a.quit,
            a.menu.clone(),
        )
    };
    let before = look(&a);
    let bytes = std::fs::read(&cfg).expect("config");
    a.form = Some(test_form());
    for k in [
        ch('x'),
        key(KeyCode::Backspace),
        key(KeyCode::Left),
        key(KeyCode::Down),
        key(KeyCode::Right),
        key(KeyCode::Down),
        key(KeyCode::Right),
    ] {
        press(&mut a, &tx, k);
    }
    press(&mut a, &tx, key(KeyCode::Esc));
    assert!(a.form.is_none());
    assert_eq!(look(&a), before);
    assert_eq!(std::fs::read(&cfg).expect("config"), bytes);
    assert_eq!(sent(&rx), Vec::<String>::new());
    let _ = std::fs::remove_dir_all(&dir);
}

// --- the run form and the targets list ---

/// A live session on Latency, measuring nothing yet, its own probe pool.
fn latency_app() -> App {
    use routwatch::network::view::NetworkPage as P;
    let mut a = app();
    a.net.preview = false;
    net(P::Latency.index(), routwatch::network::view::TopoView::Map)(&mut a);
    a
}

/// Type `host` over whatever the run form's Host holds.
fn retype(a: &mut App, tx: &Sender<WorkerCmd>, host: &str) {
    for _ in 0..80 {
        press(a, tx, key(KeyCode::Backspace));
    }
    for c in host.chars() {
        press(a, tx, ch(c));
    }
}

/// What a start leaves behind, compared across the two routes.
fn run_state(a: &App) -> impl PartialEq + std::fmt::Debug {
    (
        a.net.key().cloned(),
        a.net.mode,
        a.net
            .streams()
            .iter()
            .map(|(k, _, _)| (*k).clone())
            .collect::<Vec<_>>(),
        a.net
            .active()
            .map(|(_, k, _, _)| k.clone())
            .collect::<Vec<_>>(),
        a.net.status.clone(),
        a.notice.as_ref().map(|n| n.0.clone()),
        a.form.is_some(),
    )
}

/// Start in the run form does what the keys did: `u` and a host with Enter,
/// `o` when the protocol differs, `m` to the mode, then Enter. For a stored
/// host and a new one, both protocols and every mode, on loopback only.
#[test]
fn form_start_is_the_old_route() {
    for host in ["127.0.0.1", "127.0.0.2"] {
        for tcp in [false, true] {
            for m in 0..3usize {
                let what = format!("{host} tcp={tcp} mode={m}");
                let (tx, rx) = channel();
                let mut by_form = latency_app();
                by_form.net.target("127.0.0.1").expect("loopback");
                press(&mut by_form, &tx, ch('u'));
                assert!(by_form.form.is_some(), "{what}: u opens the form");
                retype(&mut by_form, &tx, host);
                press(&mut by_form, &tx, key(KeyCode::Down));
                if tcp {
                    press(&mut by_form, &tx, key(KeyCode::Right));
                }
                press(&mut by_form, &tx, key(KeyCode::Down));
                for _ in 0..m {
                    press(&mut by_form, &tx, key(KeyCode::Right));
                }
                press(&mut by_form, &tx, key(KeyCode::Enter));

                let mut by_keys = latency_app();
                by_keys.net.target("127.0.0.1").expect("loopback");
                by_keys.net.target(host).expect("a valid host");
                let want = if tcp {
                    routwatch::network::ProbeKind::Tcp
                } else {
                    routwatch::network::ProbeKind::Icmp
                };
                if by_keys.net.key().map(|k| k.kind) != Some(want) {
                    press(&mut by_keys, &tx, ch('o'));
                }
                for _ in 0..m {
                    press(&mut by_keys, &tx, ch('m'));
                }
                press(&mut by_keys, &tx, key(KeyCode::Enter));

                if host == "127.0.0.2" && tcp {
                    // a_new_host_stores_its_protocol_only guards this case.
                    let ids: Vec<String> = by_form
                        .net
                        .streams()
                        .iter()
                        .map(|(k, _, _)| routwatch::viewers::target_id(k))
                        .collect();
                    assert_eq!(ids, ["ICMP 127.0.0.1", "TCP 443 127.0.0.2"], "{what}");
                    assert_eq!(by_form.net.key(), by_keys.net.key(), "{what}");
                    assert_eq!(by_form.net.mode, by_keys.net.mode, "{what}");
                } else {
                    assert_eq!(run_state(&by_form), run_state(&by_keys), "{what}");
                }
                assert!(by_form.form.is_none(), "{what}: Start closes the form");
                assert_eq!(sent(&rx), Vec::<String>::new(), "{what}");
                by_form.net.cancel();
                by_keys.net.cancel();
            }
        }
    }
    // With a speed test running the keys started nothing; the form says why
    // and stays open.
    let (tx, _rx) = channel();
    let mut a = latency_app();
    a.net.target("127.0.0.1").expect("loopback");
    a.speed_running = true;
    let before = a.net.active().count();
    a.open_form(FormKind::LatencyRun);
    press(&mut a, &tx, key(KeyCode::Enter));
    let f = a.form.as_ref().expect("the form stays open");
    assert!(f
        .error
        .as_ref()
        .is_some_and(|(_, e)| e.contains("speed test")));
    assert_eq!(a.net.active().count(), before);
}

/// Every stored stream and the new-host row are reached, and each acts as
/// its key says, live and in a replay.
#[test]
fn every_target_is_reached() {
    use routwatch::network::store::STREAMS;
    let (tx, rx) = channel();
    let hosts: Vec<String> = (1..=STREAMS).map(|i| format!("127.0.0.{i}")).collect();
    let fill = |a: &mut App| {
        for h in &hosts {
            a.net.target(h).expect("loopback");
        }
    };
    let mut a = latency_app();
    fill(&mut a);
    a.open_list(ListKind::ProbeTargets);
    let title = routwatch::viewers::list_title(&a);
    assert!(
        title.contains(&format!("{STREAMS} of {STREAMS}")),
        "{title}"
    );
    let rows = routwatch::viewers::list_rows(&a);
    assert_eq!(
        rows.len(),
        STREAMS + 1,
        "a row per stream and the new-host row"
    );
    // It opens on the stream the page reads, the last one chosen.
    press(&mut a, &tx, key(KeyCode::Home));
    let mut seen = Vec::new();
    for _ in 0..rows.len() {
        let at = routwatch::viewers::selected(a.list.as_ref().unwrap(), &rows);
        seen.push(rows[at].cells[0].clone());
        press(&mut a, &tx, key(KeyCode::Down));
    }
    let mut want: Vec<String> = hosts.clone();
    want.push("+ new host".into());
    assert_eq!(seen, want, "every row is reached in order");
    // space selects the third stream and starts nothing.
    let pick = |a: &mut App, n: usize, k: KeyEvent| {
        a.open_list(ListKind::ProbeTargets);
        press(a, &tx, key(KeyCode::Home));
        for _ in 0..n {
            press(a, &tx, key(KeyCode::Down));
        }
        press(a, &tx, k);
    };
    pick(&mut a, 2, ch(' '));
    assert!(a.list.is_none());
    assert_eq!(
        a.net.key().map(|k| k.target.host.as_str()),
        Some("127.0.0.3")
    );
    assert_eq!(a.net.active().count(), 0, "space only selects");
    pick(&mut a, 4, key(KeyCode::Enter));
    assert_eq!(
        a.net.key().map(|k| k.target.host.as_str()),
        Some("127.0.0.5")
    );
    assert_eq!(a.net.active().count(), 1, "Enter starts the selected one");
    a.net.cancel();
    pick(&mut a, STREAMS, key(KeyCode::Enter));
    assert!(a.list.is_none());
    assert_eq!(a.form.as_ref().map(|f| f.kind), Some(FormKind::LatencyRun));
    assert_eq!(sent(&rx), Vec::<String>::new());
    // An empty store still offers the new-host row.
    let mut e = latency_app();
    e.open_list(ListKind::ProbeTargets);
    assert_eq!(routwatch::viewers::list_rows(&e).len(), 1);
    // A replay lists the streams only, and Enter selects without a run.
    let mut r = latency_app();
    fill(&mut r);
    r.net.replay = Some(Default::default());
    r.open_list(ListKind::ProbeTargets);
    assert_eq!(routwatch::viewers::list_rows(&r).len(), STREAMS);
    assert_eq!(replay_key(&mut r, key(KeyCode::Home)), ReplayKey::Draw);
    assert_eq!(replay_key(&mut r, key(KeyCode::Enter)), ReplayKey::Draw);
    assert!(r.list.is_none());
    assert_eq!(
        r.net.key().map(|k| k.target.host.as_str()),
        Some("127.0.0.1")
    );
    assert_eq!(r.net.active().count(), 0, "a replay starts nothing");
}

/// Enter in TARGETS waits for a speed test as the page's Enter and the run
/// form do: the selection stays and the reason is said.
#[test]
fn targets_enter_waits_for_the_speed_test() {
    let (tx, rx) = channel();
    let mut a = latency_app();
    a.net.target("127.0.0.2").expect("loopback");
    a.net.target("127.0.0.1").expect("loopback");
    a.speed_running = true;
    a.open_list(ListKind::ProbeTargets);
    press(&mut a, &tx, key(KeyCode::Home));
    press(&mut a, &tx, key(KeyCode::Enter));
    assert_eq!(a.net.active().count(), 0, "no run during the speed test");
    assert_eq!(
        a.net.key().map(|k| k.target.host.as_str()),
        Some("127.0.0.1"),
        "the selection stays"
    );
    let said = a.notice.as_ref().map(|n| n.0.clone()).unwrap_or_default();
    assert!(said.contains("speed test"), "{said:?}");
    assert_eq!(sent(&rx), Vec::<String>::new());
    a.net.cancel();
}

// --- the choice window ---

/// A frame with its clock and its timings read as marks, so two sessions
/// built a moment apart compare alike.
fn steady(a: &App, w: u16, h: u16) -> String {
    let mut out = String::new();
    for c in timeless(&routwatch::ui::render_to_string(a, w, h)).chars() {
        if !c.is_ascii_digit() {
            out.push(c);
        } else if !out.ends_with('#') {
            out.push('#');
        }
    }
    out
}

/// A key to a live session or a replay, as the loop would hand it.
fn hand(a: &mut App, tx: &Sender<WorkerCmd>, k: KeyEvent, replay: bool) {
    if replay {
        replay_key(a, k);
    } else {
        press(a, tx, k);
    }
}

/// Choosing a value in the window does what pressing its key until the
/// value is reached does, for every value of both kinds, live and in a
/// replay; Esc leaves the value in force.
#[test]
fn choosing_equals_the_key() {
    let (tx, rx) = channel();
    for kind in [ChoiceKind::Window, ChoiceKind::Mode] {
        for replay in [false, true] {
            let fresh = || {
                let mut a = latency_app();
                if replay {
                    a.net.replay = Some(Default::default());
                }
                a
            };
            let n = routwatch::viewers::choice_values(&fresh(), kind).0.len();
            for target in 0..n {
                let what = format!("{kind:?} replay={replay} value {target}");
                let mut chosen = fresh();
                chosen.open_choice(kind);
                for _ in 0..n {
                    hand(&mut chosen, &tx, key(KeyCode::Up), replay);
                }
                for _ in 0..target {
                    hand(&mut chosen, &tx, key(KeyCode::Down), replay);
                }
                hand(&mut chosen, &tx, key(KeyCode::Enter), replay);
                assert!(chosen.choice.is_none(), "{what}: Enter closes");
                let mut keyed = fresh();
                for _ in 0..n {
                    if routwatch::viewers::choice_values(&keyed, kind).1 == target {
                        break;
                    }
                    hand(&mut keyed, &tx, ch(kind.key()), replay);
                }
                assert_eq!(
                    routwatch::viewers::choice_values(&chosen, kind).1,
                    target,
                    "{what}"
                );
                assert_eq!(
                    (chosen.net.seconds(), chosen.net.mode),
                    (keyed.net.seconds(), keyed.net.mode),
                    "{what}"
                );
                assert_eq!(steady(&chosen, 120, 40), steady(&keyed, 120, 40), "{what}");
                assert_eq!(
                    chosen.notice.as_ref().map(|n| n.0.clone()),
                    keyed.notice.as_ref().map(|n| n.0.clone()),
                    "{what}"
                );
                // Esc after moving leaves the value in force.
                let mut esc = fresh();
                let before = routwatch::viewers::choice_values(&esc, kind).1;
                esc.open_choice(kind);
                hand(&mut esc, &tx, key(KeyCode::Down), replay);
                hand(&mut esc, &tx, key(KeyCode::Esc), replay);
                assert!(esc.choice.is_none(), "{what}: Esc closes");
                assert_eq!(
                    routwatch::viewers::choice_values(&esc, kind).1,
                    before,
                    "{what}"
                );
            }
        }
    }
    let mut q = latency_app();
    q.open_choice(ChoiceKind::Window);
    press(&mut q, &tx, ch('3'));
    assert!(q.choice.is_some(), "a digit does nothing in the window");
    press(&mut q, &tx, ch('q'));
    assert!(q.quit, "q quits from the window");
    assert_eq!(sent(&rx), Vec::<String>::new());
}

/// A viewer drawn at the sizes the owner set: EVENTS at 85% of the body,
/// LEDGER over the whole body where a month needs it.
#[test]
fn a_viewer_draws_at_its_size() {
    let boxed = |screen: &str, title: &str| -> (usize, usize) {
        let rows: Vec<Vec<char>> = screen.lines().map(|r| r.chars().collect()).collect();
        for (y, r) in rows.iter().enumerate() {
            let line: String = r.iter().collect();
            if let Some(at) = line.find(&format!("┌ {title}")) {
                let x = line[..at].chars().count();
                let w = r[x..].iter().position(|c| *c == '┐').unwrap() + 1;
                let h = rows[y..]
                    .iter()
                    .position(|r| r.get(x) == Some(&'└'))
                    .unwrap()
                    + 1;
                return (w, h);
            }
        }
        panic!("no {title} box\n{screen}");
    };
    for ((w, h), size) in [((212u16, 68u16), (180, 55)), ((120, 40), (102, 32))] {
        let mut a = app();
        with_events(&mut a, 60);
        a.open_list(ListKind::Events);
        let screen = routwatch::ui::render_to_string(&a, w, h);
        assert_eq!(boxed(&screen, "EVENTS"), size, "{w}x{h}");
    }
    let mut a = app();
    a.select_tab(Tab::Traffic);
    with_days(&mut a, 70);
    a.open_list(ListKind::Ledger);
    let screen = routwatch::ui::render_to_string(&a, 120, 40);
    assert_eq!(
        boxed(&screen, "LEDGER"),
        (120, 37),
        "LEDGER takes the body at 120x40"
    );
}

// --- the menu's values and Enter ---

/// A command's value in the menu is the state its own key changes: press
/// the key and the row reads the new value.
#[test]
fn a_menu_value_is_the_state() {
    use routwatch::network::view::{NetworkPage as P, TopoView};
    let (tx, rx) = channel();
    type Case = (&'static str, Box<dyn Fn(&mut App)>, &'static str);
    let cases: Vec<Case> = vec![
        (
            "latency w",
            Box::new(|a: &mut App| net(P::Latency.index(), TopoView::Map)(a)),
            "w",
        ),
        (
            "latency m",
            Box::new(|a: &mut App| net(P::Latency.index(), TopoView::Map)(a)),
            "m",
        ),
        (
            "latency f",
            Box::new(|a: &mut App| net(P::Latency.index(), TopoView::Map)(a)),
            "f",
        ),
        (
            "correlation m",
            Box::new(|a: &mut App| net(P::Correlation.index(), TopoView::Map)(a)),
            "m",
        ),
        (
            "diagnostics a",
            Box::new(|a: &mut App| net(P::Diagnostics.index(), TopoView::Map)(a)),
            "a",
        ),
        (
            "dashboard s",
            Box::new(|a: &mut App| a.select_tab(Tab::Dashboard)),
            "s",
        ),
        (
            "dashboard f",
            Box::new(|a: &mut App| a.select_tab(Tab::Dashboard)),
            "f",
        ),
        (
            "clients s",
            Box::new(|a: &mut App| a.select_tab(Tab::Clients)),
            "s",
        ),
        (
            "clients f",
            Box::new(|a: &mut App| a.select_tab(Tab::Clients)),
            "f",
        ),
    ];
    for (what, setup, k) in cases {
        let mut a = rich();
        setup(&mut a);
        let value = |a: &App| {
            keys::menu_rows(a)
                .iter()
                .filter_map(|r| r.entry())
                .find(|e| e.keys == k)
                .and_then(|e| routwatch::viewers::menu_value(a, e))
        };
        let before = value(&a).unwrap_or_else(|| panic!("{what}: no value"));
        press(&mut a, &tx, ch(k.chars().next().unwrap()));
        let after = value(&a).unwrap_or_else(|| panic!("{what}: no value after"));
        assert_ne!(
            before, after,
            "{what}: the key changed nothing the row shows"
        );
        a.open_menu();
        let frame = routwatch::ui::render_to_string(&a, 120, 40);
        assert!(
            frame.contains(&after),
            "{what}: {after:?} not drawn\n{frame}"
        );
    }
    assert_eq!(sent(&rx), Vec::<String>::new());
}

/// Enter on a command with a choice window opens the window and changes
/// nothing else; the letter typed in the menu still steps the value.
#[test]
fn enter_opens_the_window() {
    use routwatch::network::view::{NetworkPage as P, TopoView};
    let (tx, rx) = channel();
    for (page, k, kind) in [
        (P::Latency, "w", ChoiceKind::Window),
        (P::Correlation, "w", ChoiceKind::Window),
        (P::Diagnostics, "w", ChoiceKind::Window),
        (P::Latency, "m", ChoiceKind::Mode),
    ] {
        let mut a = app();
        net(page.index(), TopoView::Map)(&mut a);
        let state = |a: &App| (a.net.seconds(), a.net.mode, a.tab, a.net.page);
        let before = state(&a);
        a.open_menu();
        let at = keys::menu_rows(&a)
            .iter()
            .position(|r| r.entry().is_some_and(|e| e.keys == k))
            .unwrap_or_else(|| panic!("{page:?}: no {k} row"));
        for _ in 0..at {
            press(&mut a, &tx, ch('j'));
        }
        press(&mut a, &tx, key(KeyCode::Enter));
        assert!(a.menu.is_none(), "{page:?} {k}: the menu closes");
        assert_eq!(a.choice.map(|c| c.kind), Some(kind), "{page:?} {k}");
        assert_eq!(state(&a), before, "{page:?} {k}: nothing else moved");
        press(&mut a, &tx, key(KeyCode::Esc));
        assert_eq!(state(&a), before, "{page:?} {k}: Esc");
        a.open_menu();
        press(&mut a, &tx, ch(k.chars().next().unwrap()));
        assert!(
            a.choice.is_none(),
            "{page:?} {k}: the letter opens no window"
        );
        assert_ne!(
            state(&a),
            before,
            "{page:?} {k}: the letter steps the value"
        );
    }
    assert_eq!(sent(&rx), Vec::<String>::new());
}

// --- the explanation, the value and the hour word ---

/// The rows of `r` in `frame`, inside its border.
fn inside(frame: &str, r: ratatui::layout::Rect) -> Vec<String> {
    frame
        .lines()
        .skip(r.y as usize + 1)
        .take(r.height.saturating_sub(2) as usize)
        .map(|l| {
            l.chars()
                .skip(r.x as usize + 1)
                .take(r.width.saturating_sub(2) as usize)
                .collect()
        })
        .collect()
}

fn menu_box(a: &App, w: u16, h: u16) -> ratatui::layout::Rect {
    let body = routwatch::ui::body_rect(ratatui::layout::Rect::new(0, 0, w, h));
    routwatch::ui::menu_view::menu_rect(a, &a.menu.as_ref().expect("a menu").rows, body)
}

/// The selected row's explanation as one string: the pane's text, else the
/// two lines under the rows.
fn explanation(rows: &[String]) -> String {
    let pane: Vec<&str> = rows
        .iter()
        .filter_map(|r| r.split_once('│').map(|(_, p)| p))
        .collect();
    let lines = if pane.is_empty() {
        rows[rows.len().saturating_sub(4)..rows.len() - 2]
            .iter()
            .map(String::as_str)
            .collect()
    } else {
        pane
    };
    lines.iter().map(|l| l.trim()).collect()
}

fn select_key(a: &mut App, k: &str) {
    let m = a.menu.as_mut().expect("a menu");
    m.sel = m
        .rows
        .iter()
        .position(|r| r.entry().is_some_and(|e| e.keys == k))
        .unwrap_or_else(|| panic!("no {k} row"));
}

/// A long value is cut in its row, two cells after the name, and read whole
/// in the explanation.
#[test]
fn m1_a_long_value_reads_whole() {
    let name = format!("{}.{}.example.com", "a".repeat(50), "b".repeat(50));
    let (tx, _rx) = channel();
    for (w, h) in [(80u16, 24u16), (120, 40)] {
        let mut a = rich();
        a.select_tab(Tab::Dns);
        a.dns.name = name.clone();
        press(&mut a, &tx, ch(':'));
        select_key(&mut a, "m");
        let frame = routwatch::ui::render_to_string(&a, w, h);
        let rows = inside(&frame, menu_box(&a, w, h));
        let row = rows
            .iter()
            .find(|r| {
                r.split_once("measure DNS")
                    .is_some_and(|(pre, _)| pre.trim_end().ends_with('m'))
            })
            .unwrap_or_else(|| panic!("{w}x{h}\n{frame}"));
        let after = row.split_once("measure DNS").unwrap().1;
        let after = after.split('│').next().unwrap();
        let gap = after.len() - after.trim_start().len();
        assert!(gap >= 2 && after.contains('…'), "{w}x{h}: {row}");
        assert!(
            explanation(&rows)
                .replace(' ', "")
                .contains(&format!("now{name}")),
            "{w}x{h}: the value is not whole\n{frame}"
        );
    }
}

/// The explanation is beside the rows exactly when the window is 90 wide or
/// more, behind a line, led by the selected row's name; the box holds while
/// the counts grow under it.
#[test]
fn m2_the_pane_follows_the_width() {
    let (tx, _rx) = channel();
    for tab in Tab::ALL {
        for w in [60u16, 80, 89, 90, 100, 120, 150, 212] {
            for h in [24u16, 40] {
                let mut a = rich();
                a.select_tab(tab);
                with_events(&mut a, 9);
                routwatch::ui::render_to_string(&a, w, h);
                press(&mut a, &tx, ch(':'));
                let Some(m) = a.menu.clone() else { continue };
                let r = menu_box(&a, w, h);
                let frame = routwatch::ui::render_to_string(&a, w, h);
                let rows = inside(&frame, r);
                let room = &rows[..rows.len() - 2];
                let what = format!("{tab:?} {w}x{h}");
                let pane = r.width >= 90;
                assert_eq!(
                    room.iter().all(|l| l.contains('│')),
                    pane,
                    "{what}\n{frame}"
                );
                if pane {
                    let name = match m.rows[m.sel] {
                        keys::MenuRow::List(k) => k.title(),
                        keys::MenuRow::Key(e) => e.short,
                    };
                    assert_eq!(room[0].split_once('│').unwrap().1.trim(), name, "{what}");
                    for l in room {
                        let left = l.split_once('│').unwrap().0;
                        assert!(!left.contains(ListKind::Events.about()), "{what}: {l}");
                    }
                }
                with_events(&mut a, 150);
                routwatch::ui::render_to_string(&a, w, h);
                assert_eq!(menu_box(&a, w, h), r, "{what}: the box moved");
            }
        }
    }
}

/// The new windows say an hour as `1 h`.
#[test]
fn m4_an_hour_reads_1_h() {
    let (tx, _rx) = channel();
    let mut a = latency_app();
    while a.net.seconds() != 3600 {
        press(&mut a, &tx, ch('w'));
    }
    press(&mut a, &tx, ch(':'));
    select_key(&mut a, "w");
    let menu = inside(
        &routwatch::ui::render_to_string(&a, 120, 40),
        menu_box(&a, 120, 40),
    )
    .join("\n");
    press(&mut a, &tx, key(KeyCode::Enter));
    let c = a.choice.expect("the choice window");
    let body = routwatch::ui::body_rect(ratatui::layout::Rect::new(0, 0, 120, 40));
    let r = routwatch::ui::dialog::window_rect(
        body,
        false,
        routwatch::ui::choice_view::height(&a, c.kind),
    );
    let choice = inside(&routwatch::ui::render_to_string(&a, 120, 40), r).join("\n");
    for text in [menu, choice] {
        assert!(text.contains("1 h") && !text.contains("1.0h"), "{text}");
    }
}

/// `p` opens the ping form; Ping sends the one command the prompt sent, for
/// the host chosen or typed, and a refused or closed form sends nothing.
#[test]
fn the_ping_form_pings_the_chosen_host() {
    let (tx, rx) = channel();
    let mut a = rich();
    net(2, routwatch::network::view::TopoView::Map)(&mut a);
    let ping = |a: &mut App, keys: &[KeyEvent]| {
        press(a, &tx, ch('p'));
        assert_eq!(a.form.as_ref().map(|f| f.kind), Some(FormKind::Ping));
        for k in keys {
            press(a, &tx, *k);
        }
    };
    ping(&mut a, &[key(KeyCode::Enter)]);
    let mut typed: Vec<KeyEvent> = vec![key(KeyCode::Down)];
    typed.extend("192.0.2.7".chars().map(ch));
    typed.push(key(KeyCode::Enter));
    ping(&mut a, &typed);
    assert_eq!(a.live_notice(), Some("pinging 192.0.2.7…"));
    let got = sent(&rx);
    assert_eq!(got.len(), 2, "{got:?}");
    assert!(
        got[0].contains("Ping(") && got[0].contains("\"1.1.1.1\""),
        "{got:?}"
    );
    assert!(got[1].contains("\"192.0.2.7\""), "{got:?}");
    assert_eq!(a.ping_hosts, ["192.0.2.7", "1.1.1.1"]);
    for i in 0..9 {
        press(&mut a, &tx, ch('p'));
        while !routwatch::viewers::form_typing(&a) {
            press(&mut a, &tx, key(KeyCode::Down));
        }
        for c in format!("192.0.2.{}", 20 + i).chars() {
            press(&mut a, &tx, ch(c));
        }
        press(&mut a, &tx, key(KeyCode::Enter));
    }
    assert_eq!(a.ping_hosts.len(), routwatch::app::PING_HOSTS);
    assert_eq!(a.ping_hosts[0], "192.0.2.28");
    let _ = sent(&rx);
    // The session's hosts come back, and the form opens on the last one.
    press(&mut a, &tx, ch('p'));
    assert_eq!(a.form.as_ref().and_then(|f| f.text(0)), Some("192.0.2.28"));
    press(&mut a, &tx, key(KeyCode::Esc));
    press(&mut a, &tx, ch('p'));
    while a.form.as_ref().and_then(|f| f.text(0)) != Some("") {
        press(&mut a, &tx, key(KeyCode::Down));
    }
    for k in [ch('-'), ch('x'), key(KeyCode::Enter)] {
        press(&mut a, &tx, k);
    }
    assert!(a.form.as_ref().is_some_and(|f| f.error.is_some()));
    press(&mut a, &tx, key(KeyCode::Esc));
    assert!(a.form.is_none());
    assert_eq!(sent(&rx), Vec::<String>::new());
}

/// The settings window keeps every key's effect; Left and Right press the
/// selected row's key, Enter chooses a theme or saves as w does.
#[test]
fn settings_keys_keep_their_effect() {
    let look = |a: &App| {
        let budget = a.budget_gb as i64;
        (
            a.theme.id.clone(),
            a.view,
            a.refresh_ms,
            budget,
            a.report_identity,
        )
    };
    let open = || {
        let mut a = rich();
        a.settings_open = true;
        a
    };
    let (tx, _rx) = channel();
    type Step = fn(&mut App);
    let keys: [(char, Step); 7] = [
        ('t', |a| a.theme = routwatch::theme::cycle(&a.theme.id)),
        ('v', |a| a.view = a.view.next()),
        ('[', |a| a.adjust_refresh(-500)),
        (']', |a| a.adjust_refresh(500)),
        ('-', |a| a.adjust_budget(-10.0)),
        ('+', |a| a.adjust_budget(10.0)),
        ('i', |a| a.report_identity = !a.report_identity),
    ];
    for (k, step) in keys {
        let (mut a, mut b) = (open(), open());
        press(&mut a, &tx, ch(k));
        step(&mut b);
        assert_eq!(look(&a), look(&b), "{k}");
    }
    for (sel, k) in [(0usize, 't'), (1, 'v'), (2, ']'), (3, '+'), (4, 'i')] {
        let (mut a, mut b) = (open(), open());
        (a.settings_sel, b.settings_sel) = (sel, sel);
        let before = look(&a);
        press(&mut a, &tx, key(KeyCode::Right));
        press(&mut b, &tx, ch(k));
        assert_eq!(look(&a), look(&b), "row {sel}");
        press(&mut a, &tx, key(KeyCode::Left));
        assert_eq!(look(&a), before, "row {sel}: Left undoes Right");
    }
    for (i, name) in routwatch::theme::names().iter().enumerate() {
        let mut a = open();
        press(&mut a, &tx, key(KeyCode::Enter));
        assert_eq!(a.choice.map(|c| c.kind), Some(ChoiceKind::Theme));
        for _ in 0..i {
            press(&mut a, &tx, ch('j'));
        }
        press(&mut a, &tx, key(KeyCode::Enter));
        assert_eq!(&a.theme.id, name);
        assert!(a.choice.is_none() && a.settings_open);
    }
    let mut a = open();
    press(&mut a, &tx, ch('w'));
    let mut b = open();
    b.settings_sel = routwatch::ui::SETTINGS_SAVE;
    press(&mut b, &tx, key(KeyCode::Enter));
    let said = a.live_notice().map(String::from);
    assert!(
        said.as_ref().is_some_and(|s| s.contains("save")),
        "{said:?}"
    );
    assert_eq!(b.live_notice().map(String::from), said);
    for k in [key(KeyCode::Esc), ch(','), ch('S')] {
        let mut a = open();
        let before = look(&a);
        press(&mut a, &tx, k);
        assert!(!a.settings_open && look(&a) == before, "{k:?}");
    }
}

/// A search is typed on the line that names it: the list's head line, the
/// help's heading and the DEVICES summary. Opening it moves no other row,
/// and the status bar holds no prompt.
#[test]
fn search_stays_in_place() {
    let (tx, _rx) = channel();
    let frame = |a: &App| routwatch::ui::render_to_string(a, 120, 40);
    type Setup = fn(&mut App);
    let cases: [(Setup, &str); 3] = [
        (
            |a| {
                with_events(a, 30);
                a.open_list(ListKind::Events)
            },
            "search the list:",
        ),
        (|a| a.select_tab(Tab::Clients), "search name, IP or MAC:"),
        (|a| a.help = true, "search the help:"),
    ];
    for (setup, label) in cases {
        let mut a = rich();
        setup(&mut a);
        let before = frame(&a);
        press(&mut a, &tx, ch('/'));
        press(&mut a, &tx, ch('e'));
        let after = frame(&a);
        let rows: Vec<&str> = after.lines().collect();
        let at = rows.iter().position(|r| r.contains(label));
        let at = at.unwrap_or_else(|| panic!("{label}\n{after}"));
        assert!(!rows[rows.len() - 1].contains(label), "{label}: the bar");
        if label.starts_with("search the help") {
            assert!(rows[at].contains(" HELP"), "{label}: {}", rows[at]);
            continue;
        }
        // The list narrows as it is typed, so the rows are compared at the
        // key that opens the field.
        press(&mut a, &tx, key(KeyCode::Backspace));
        let open = frame(&a);
        // The field's line, the status bar and a window's key line may
        // change; every other row stays.
        for (y, (b, o)) in before.lines().zip(open.lines()).enumerate() {
            let keys = b.contains("Esc close");
            assert!(
                b == o || y == at || keys || y + 1 == rows.len(),
                "{label} row {y}\n{b}\n{o}"
            );
        }
    }
}

/// On a line of choices of the DNS and ping forms a letter or a digit starts
/// a new text on the typed line, q, j and k too; Up and Down walk the lines,
/// Left and Right change nothing there, and the button row keeps q and j.
#[test]
fn n1_a_letter_on_a_choice_types_another() {
    use routwatch::network::view::TopoView as T;
    let (tx, _rx) = channel();
    let text = |a: &App| a.form.as_ref().and_then(|f| f.text(0)).map(String::from);
    let mut a = rich();
    a.select_tab(Tab::Dns);
    press(&mut a, &tx, ch('n'));
    for c in "lab.example".chars() {
        press(&mut a, &tx, ch(c));
    }
    assert_eq!(text(&a).as_deref(), Some("lab.example"));
    for first in ['q', 'j', 'k'] {
        let mut a = rich();
        a.select_tab(Tab::Dns);
        press(&mut a, &tx, ch('n'));
        press(&mut a, &tx, ch(first));
        assert!(!a.quit, "{first} quit");
        assert_eq!(text(&a), Some(first.to_string()), "{first}");
    }
    let mut a = rich();
    net(2, T::Map)(&mut a);
    press(&mut a, &tx, ch('p'));
    let open = text(&a);
    for k in [key(KeyCode::Left), key(KeyCode::Right)] {
        press(&mut a, &tx, k);
        assert_eq!(text(&a), open, "{k:?} on a choice");
    }
    press(&mut a, &tx, ch('9'));
    assert_eq!(text(&a).as_deref(), Some("9"));
    press(&mut a, &tx, key(KeyCode::Up));
    assert_eq!(text(&a).as_deref(), Some("1.1.1.1"), "Up walks back");
    press(&mut a, &tx, key(KeyCode::Down));
    assert_eq!(
        text(&a).as_deref(),
        Some("9"),
        "the typed line keeps its text"
    );
    press(&mut a, &tx, key(KeyCode::Down));
    press(&mut a, &tx, ch('j'));
    assert!(a.form.as_ref().is_some_and(|f| f.focus == f.fields.len()));
    press(&mut a, &tx, ch('q'));
    assert!(a.quit, "q on the buttons quits");
    // The run form's choices keep j.
    let mut a = rich();
    net(1, T::Map)(&mut a);
    press(&mut a, &tx, ch('u'));
    press(&mut a, &tx, key(KeyCode::Down));
    press(&mut a, &tx, ch('j'));
    assert_eq!(a.form.as_ref().map(|f| f.focus), Some(2));
}

/// The ping form lists 1.1.1.1 first, the only line tagged default, then the
/// hosts of this session without a repeat, and opens on the last one tried.
#[test]
fn n2_the_default_stays_first() {
    use routwatch::network::view::TopoView as T;
    let (tx, _rx) = channel();
    let mut a = rich();
    net(2, T::Map)(&mut a);
    a.ping_hosts = vec!["192.0.2.77".into()];
    a.ping = Some(routwatch::worker::PingOutcome {
        host: "192.0.2.77".into(),
        sent: 4,
        received: 4,
        loss_pct: 0,
        avg_ms: Some(12.0),
        ok: true,
        detail: "4/4 replies".into(),
    });
    press(&mut a, &tx, ch('p'));
    let f = a.form.clone().expect("the ping form");
    assert_eq!(f.text(0), Some("192.0.2.77"), "it opens on the last host");
    let Some(FormField::Pick { options, .. }) = f.fields.first() else {
        panic!("no host list");
    };
    assert_eq!(options[..2], ["1.1.1.1", "192.0.2.77"]);
    let frame = routwatch::ui::render_to_string(&a, 120, 40);
    for l in frame.lines() {
        if l.contains("192.0.2.77") {
            assert!(!l.contains("default"), "{l}");
        }
        if l.contains("1.1.1.1") {
            assert!(l.contains("default"), "{l}");
        }
    }
    a.form = None;
    a.ping_hosts = (0..9).map(|i| format!("192.0.2.{i}")).collect();
    a.ping_hosts.insert(3, "1.1.1.1".into());
    press(&mut a, &tx, ch('p'));
    let f = a.form.clone().expect("the ping form");
    let Some(FormField::Pick { options, .. }) = f.fields.first() else {
        panic!("no host list");
    };
    assert_eq!(options.len(), 1 + routwatch::app::PING_HOSTS, "{options:?}");
    assert_eq!(options.iter().filter(|o| *o == "1.1.1.1").count(), 1);
}

/// A list's search names Enter and Esc on the window's own key line and
/// keeps its field line for the field; Clients names Enter and Esc on its
/// field line, both at 80 columns.
#[test]
fn n3_a_search_names_enter_and_esc() {
    let (tx, _rx) = channel();
    for (w, h) in [(80, 24), (120, 40)] {
        for kind in [ListKind::Events, ListKind::Known] {
            let mut a = rich();
            with_events(&mut a, 30);
            a.open_list(kind);
            press(&mut a, &tx, ch('/'));
            press(&mut a, &tx, ch('e'));
            let frame = routwatch::ui::render_to_string(&a, w, h);
            let field = frame.lines().find(|l| l.contains("search the list:"));
            let field = field.unwrap_or_else(|| panic!("{kind:?} {w}x{h}\n{frame}"));
            assert!(!field.contains("Enter"), "{kind:?} {w}x{h}: {field}");
            assert!(
                frame
                    .lines()
                    .any(|l| l.contains("Enter keeps it · Esc puts the last one back")),
                "{kind:?} {w}x{h}\n{frame}"
            );
        }
        let mut a = rich();
        a.select_tab(Tab::Clients);
        press(&mut a, &tx, ch('/'));
        press(&mut a, &tx, ch('d'));
        let frame = routwatch::ui::render_to_string(&a, w, h);
        let field = frame
            .lines()
            .find(|l| l.contains("search name, IP or MAC:"));
        let field = field.unwrap_or_else(|| panic!("{w}x{h}\n{frame}"));
        assert!(
            field.contains("Enter keeps it") && field.contains("Esc cancel"),
            "{w}x{h}: {field}"
        );
    }
}

/// The `:` menu of every Network page, Topology view and Classic holds the
/// keys that act there, in this order, and no other.
#[test]
fn n4_the_menu_of_each_page_is_the_table() {
    use routwatch::network::view::TopoView as T;
    let names = |a: &App| -> Vec<String> {
        keys::menu_rows(a)
            .iter()
            .map(|r| match r {
                keys::MenuRow::List(k) => k.title().to_string(),
                keys::MenuRow::Key(e) => e.keys.to_string(),
            })
            .collect()
    };
    let want: [(usize, T, &[&str]); 8] = [
        (0, T::Map, &["Enter", "c", "*"]),
        (
            1,
            T::Map,
            &["TARGETS", "Enter", "x", "w", "n", "o", "u", "m", "f"],
        ),
        (2, T::Map, &["SPEED", "T", "p"]),
        (3, T::Map, &["Enter", "space", "b", "z"]),
        (3, T::Host, &["Enter", "r", "b", "z"]),
        (3, T::Path, &["n", "g", "x", "b", "z"]),
        (4, T::Map, &["TARGETS", "m", "f", "w"]),
        (5, T::Map, &["TARGETS", "ACTIVITY", "x", "a", "w"]),
    ];
    for (page, view, rows) in want {
        let mut a = rich();
        net(page, view)(&mut a);
        assert_eq!(names(&a), rows, "page {page} {view:?}");
    }
    let mut a = rich();
    a.select_tab(Tab::Network);
    a.net.classic = true;
    assert_eq!(names(&a), ["T", "p", "c", "*"], "Classic");
}

/// The note as `keys::moved_note` puts it on the screen, for the assertions below.
fn screen_note(a: &App, note: &str) -> String {
    if a.tab == Tab::Network {
        note.replace("Network · ", "")
    } else {
        note.to_string()
    }
}

/// A moved key in each place it left, with the note it leaves there.
type MovedCase = (Box<dyn Fn(&mut App)>, char, &'static str);

fn moved_cases() -> Vec<MovedCase> {
    use routwatch::network::view::TopoView as T;
    let speed = "speed test: Network · Speed & Quality";
    let ping = "ping: Network · Speed & Quality";
    let mut cases: Vec<MovedCase> = Vec::new();
    for page in [0, 1, 3, 4, 5] {
        cases.push((Box::new(net(page, T::Map)), 'T', speed));
        cases.push((Box::new(net(page, T::Map)), 'p', ping));
    }
    for page in [1, 2, 3, 4, 5] {
        cases.push((
            Box::new(net(page, T::Map)),
            'c',
            "Classic: Network · Overview",
        ));
        cases.push((
            Box::new(net(page, T::Map)),
            '*',
            "record: Network · Overview",
        ));
    }
    for page in [4, 5] {
        cases.push((
            Box::new(net(page, T::Map)),
            '\n',
            "start a run: Network · Latency",
        ));
        cases.push((
            Box::new(net(page, T::Map)),
            'n',
            "next target: Network · Latency",
        ));
        cases.push((
            Box::new(net(page, T::Map)),
            'o',
            "protocol: Network · Latency",
        ));
        cases.push((
            Box::new(net(page, T::Map)),
            'u',
            "new run: Network · Latency",
        ));
    }
    for tab in Tab::ALL {
        if !matches!(tab, Tab::Sms | Tab::Network) {
            cases.push((Box::new(on(tab)), 'p', ping));
        }
    }
    for view in [View::Gauges, View::Lite, View::Dense] {
        cases.push((Box::new(move |a: &mut App| a.view = view), 'p', ping));
    }
    for k in ['d', 'z', 'D'] {
        cases.push((Box::new(on(Tab::Traffic)), k, "DNS servers: the DNS tab"));
    }
    cases
}

/// A key that left a place says where it acts now and does nothing else
/// there: no command, no window, the theme and the state as they were. It
/// acts in its new place.
#[test]
fn n4_a_moved_key_only_names_its_place() {
    use routwatch::network::view::TopoView as T;
    let state = |a: &App| {
        format!(
            "{:?}",
            (
                (&a.theme.id, a.tab, a.view, a.net.page, a.net.classic),
                (a.speed_confirm, a.recorder.is_some(), a.input.is_some()),
                (a.form.is_some(), a.menu.is_some(), a.list.is_some()),
                (
                    a.choice.is_some(),
                    a.settings_open,
                    a.write.intent().is_some()
                ),
                (format!("{:?}", a.net.key()), a.net.active().count()),
            )
        )
    };
    let cases = moved_cases();
    for (setup, k, note) in &cases {
        let (tx, rx) = channel();
        let mut a = rich();
        setup(&mut a);
        let before = state(&a);
        let k = if *k == '\n' {
            key(KeyCode::Enter)
        } else {
            ch(*k)
        };
        press(&mut a, &tx, k);
        assert_eq!(sent(&rx), Vec::<String>::new(), "{k:?} {before}");
        assert_eq!(state(&a), before, "{k:?}");
        let want = screen_note(&a, note);
        assert_eq!(a.live_notice(), Some(want.as_str()), "{k:?} {before}");
    }
    // Each acts where it is now.
    let (tx, _rx) = channel();
    let mut a = rich();
    net(2, T::Map)(&mut a);
    press(&mut a, &tx, ch('T'));
    assert!(a.speed_confirm, "T on Speed & Quality asks");
    let mut a = rich();
    net(2, T::Map)(&mut a);
    press(&mut a, &tx, ch('p'));
    assert_eq!(a.form.as_ref().map(|f| f.kind), Some(FormKind::Ping));
    let mut a = rich();
    net(0, T::Map)(&mut a);
    press(&mut a, &tx, ch('c'));
    assert!(a.net.classic, "c on Overview");
    press(&mut a, &tx, ch('p'));
    assert_eq!(
        a.form.as_ref().map(|f| f.kind),
        Some(FormKind::Ping),
        "p in Classic"
    );
    a.form = None;
    press(&mut a, &tx, ch('T'));
    assert!(a.speed_confirm, "T in Classic asks");
    let mut a = rich();
    net(1, T::Map)(&mut a);
    press(&mut a, &tx, ch('u'));
    assert_eq!(a.form.as_ref().map(|f| f.kind), Some(FormKind::LatencyRun));
    let mut a = rich();
    a.select_tab(Tab::Dns);
    press(&mut a, &tx, ch('z'));
    assert!(a.write.intent().is_some(), "z on DNS stages the reset");
    // A page text that names where a key acts is drawn whole.
    let mut a = app();
    net(5, T::Map)(&mut a);
    for (w, h) in [(80, 24), (100, 28), (120, 40), (212, 68)] {
        let frame = routwatch::ui::render_to_string(&a, w, h);
        let named: Vec<&str> = frame
            .lines()
            .filter(|l| l.contains("u on Latency"))
            .collect();
        assert!(!named.is_empty(), "{w}x{h}\n{frame}");
        for l in named {
            assert!(!l.contains('…'), "{w}x{h}: {l}");
        }
    }
}

/// `Esc` stops a running speed test and `*` a running recording from every
/// Network page and from Classic.
#[test]
fn n4_esc_and_star_stop_from_every_page() {
    use routwatch::network::view::TopoView as T;
    let (tx, _rx) = channel();
    for page in 0..7 {
        let setup = |a: &mut App| {
            net(page.min(5), T::Map)(a);
            a.net.classic = page == 6;
        };
        let mut a = rich();
        setup(&mut a);
        a.start_speed_test();
        press(&mut a, &tx, key(KeyCode::Esc));
        assert!(a.speed_cancel.load(Ordering::Relaxed), "Esc on {page}");
        let mut a = rich();
        setup(&mut a);
        recording(&mut a);
        press(&mut a, &tx, ch('*'));
        assert!(a.recorder.is_none(), "* on {page}");
    }
}

/// The menu's title names the Network page, and the Topology view; a narrow
/// title drops the tab's name first.
#[test]
fn n4_the_menu_title_names_the_page() {
    use routwatch::network::view::TopoView as T;
    for (page, view, title) in [
        (1, T::Map, "MENU · Network · Latency"),
        (2, T::Map, "MENU · Network · Speed & Quality"),
        (3, T::Path, "MENU · Network · Topology · PATH"),
    ] {
        let mut a = rich();
        net(page, view)(&mut a);
        a.open_menu();
        let frame = routwatch::ui::render_to_string(&a, 120, 40);
        assert!(frame.contains(title), "{title}\n{frame}");
    }
    let mut a = rich();
    a.select_tab(Tab::Network);
    a.net.classic = true;
    a.open_menu();
    let frame = routwatch::ui::render_to_string(&a, 120, 40);
    assert!(frame.contains("MENU · Network · Classic"), "{frame}");
    net(3, T::Path)(&mut a);
    assert_eq!(
        routwatch::ui::menu_view::menu_title(&a, 24),
        "MENU · Topology · PATH"
    );
}

/// The full view's bar names the section's keys, then `: menu`, `q quit`
/// and `? help`. The program's own keys leave it, still answer and are in
/// the help; outside the full view the bar keeps them. A key that answers
/// and is not on the bar is in the help, in every context of the sweeps.
#[test]
fn n5_the_bar_is_the_sections() {
    use routwatch::network::view::TopoView as T;
    let program = [
        "e report",
        "v view",
        "l lite",
        "r refresh",
        "P pause",
        "t theme",
        ", settings",
        "i events",
    ];
    let global = &keys::table_rows(false)[0];
    assert_eq!(global.0, "GLOBAL KEYS");
    for k in ["e", "v", "l", "r", "P", "t", ", S s", "i"] {
        assert!(global.1.iter().any(|e| e.keys == k), "{k} not in the help");
    }
    type Setup = Box<dyn Fn(&mut App)>;
    let mut setups: Vec<Setup> = Vec::new();
    for tab in Tab::ALL {
        setups.push(Box::new(on(tab)));
    }
    for page in 0..6 {
        setups.push(Box::new(net(page, T::Map)));
    }
    for setup in &setups {
        let mut a = app();
        setup(&mut a);
        let row = status_row(&a, 212, 40);
        assert!(
            row.trim_end().ends_with(" · : menu · q quit · ? help"),
            "{row}"
        );
        for k in program {
            assert!(!row.contains(k), "{k}: {row}");
        }
        for c in ['e', 'v', 'l', 'r', 'P', 't', ',', 'i'] {
            let k = ch(c);
            assert_eq!(
                keys::admit(&a, k.code, k.modifiers),
                keys::Admit::Yes,
                "{c}"
            );
        }
    }
    for view in [View::Gauges, View::Lite, View::Dense] {
        let mut a = app();
        a.view = view;
        let row = status_row(&a, 212, 40);
        assert!(row.contains("v view") && row.contains("t theme"), "{row}");
        assert!(!row.contains("p ping host"), "{row}");
    }
    for c in contexts() {
        let probe = build(&c);
        let (own, tail) = keys::status_hints(&probe);
        for e in keys::active(&probe) {
            if !e.bar.is_empty() && !own.contains(&e.bar) && !tail.contains(&e.bar) {
                assert!(!e.full.is_empty(), "{}: {} is in neither", c.name, e.keys);
            }
        }
    }
}

/// O1: the status row as drawn keeps a moved key's note whole and, with no
/// notice, the section's first command whole, at 60 to 120 columns. The
/// refresh gives way first and the router address after it.
#[test]
fn o1_the_bar_keeps_the_notice_and_the_first_command() {
    use routwatch::network::view::TopoView as T;
    let router = app().snap.map(|s| s.router).unwrap_or_default();
    let order = |row: &str, at: &str| {
        assert!(
            row.contains("refresh") <= row.contains(&router),
            "{at}: the router left before the refresh\n{row}"
        );
    };
    for (setup, k, note) in &moved_cases() {
        for w in [60u16, 80, 100, 120] {
            let (tx, _rx) = channel();
            let mut a = rich();
            setup(&mut a);
            let k = if *k == '\n' {
                key(KeyCode::Enter)
            } else {
                ch(*k)
            };
            press(&mut a, &tx, k);
            let want = screen_note(&a, note);
            if a.tab == Tab::Network {
                assert!(!want.contains("Network ·"), "{want}");
            }
            let row = status_row(&a, w, 24);
            let at = format!("{k:?} on {:?} page {} at {w}", a.tab, a.net.page);
            assert!(row.contains(&want), "{at}: the note is not whole\n{row}");
            order(&row, &at);
        }
    }
    let mut sections: Vec<Setup> = Vec::new();
    for tab in Tab::ALL {
        sections.push(Box::new(on(tab)));
    }
    for page in 0..6 {
        sections.push(Box::new(net(page, T::Map)));
    }
    sections.push(Box::new(net(3, T::Host)));
    sections.push(Box::new(net(3, T::Path)));
    sections.push(Box::new(|a: &mut App| {
        a.select_tab(Tab::Network);
        a.net.classic = true;
    }));
    for setup in &sections {
        for w in [60u16, 80, 100, 120] {
            let mut a = rich();
            setup(&mut a);
            let first = keys::status_hints(&a).0.first().copied().unwrap_or("");
            let row = status_row(&a, w, 24);
            let at = format!("{:?} page {} at {w}", a.tab, a.net.page);
            assert!(row.contains(first), "{at}: no {first:?}\n{row}");
            if a.tab == Tab::Bands && w >= 80 {
                assert!(row.contains(" · 0x"), "{at}: the mask left\n{row}");
            }
            order(&row, &at);
        }
    }
    // Where the row has room, nothing gives way.
    let mut a = rich();
    a.select_tab(Tab::Dashboard);
    assert!(status_row(&a, 212, 40).contains("refresh"));
}

/// Open `key`'s row of the `:` menu with Enter.
fn menu_enter(a: &mut App, tx: &Sender<WorkerCmd>, key_name: &str) {
    let at = keys::menu_rows(a)
        .iter()
        .position(|r| r.entry().is_some_and(|e| e.keys == key_name))
        .unwrap_or_else(|| panic!("{key_name} is not in the menu"));
    press(a, tx, ch(':'));
    for _ in 0..at {
        press(a, tx, key(KeyCode::Down));
    }
    press(a, tx, key(KeyCode::Enter));
}

/// A3: Enter on a menu row opens a window with every value its letter steps
/// through, the value in force selected; choosing a value is the letter
/// pressed to it, sends nothing, and Esc changes nothing.
#[test]
fn a3_every_choice_window_equals_its_key() {
    use routwatch::network::view::TopoView as T;
    use routwatch::viewers::{choice_about, choice_values};
    let state = |a: &App| {
        format!(
            "{:?}",
            (
                (a.client_sort, a.dash_filter, a.client_filter),
                (a.net.metric, a.net.filter, a.net.topo.view),
                (
                    a.net.key().map(|k| k.target.host.clone()),
                    a.tab,
                    a.net.page
                ),
                (a.client_sel, a.net.topo.segment),
            )
        )
    };
    let rows: Vec<(Setup, &str, usize)> = vec![
        (Box::new(on(Tab::Dashboard)), "s", 4),
        (Box::new(on(Tab::Dashboard)), "f", 3),
        (Box::new(on(Tab::Clients)), "s", 4),
        (Box::new(on(Tab::Clients)), "f", 5),
        (Box::new(net(4, T::Map)), "m", 6),
        (Box::new(net(4, T::Map)), "f", 5),
        (Box::new(net(3, T::Map)), "z", 3),
        (Box::new(net(3, T::Path)), "n", 2),
    ];
    for (setup, k, len) in &rows {
        let fresh = || {
            let mut a = rich();
            setup(&mut a);
            a
        };
        let (tx, rx) = channel();
        let mut a = fresh();
        let before = state(&a);
        menu_enter(&mut a, &tx, k);
        let kind = &a
            .choice
            .map(|c| c.kind)
            .unwrap_or_else(|| panic!("{k} on {:?}: Enter opened no window", a.tab));
        let (values, now) = choice_values(&a, *kind);
        assert_eq!(values.len(), *len, "{k} {kind:?}: {values:?}");
        assert_eq!(a.choice.map(|c| c.sel), Some(now), "{k} {kind:?}");
        for (i, v) in values.iter().enumerate() {
            assert!(!choice_about(*kind, i).is_empty(), "{kind:?} {v}");
        }
        press(&mut a, &tx, key(KeyCode::Down));
        press(&mut a, &tx, key(KeyCode::Esc));
        assert_eq!(state(&a), before, "{k} {kind:?}: Esc changed the state");
        for i in 0..values.len() {
            let mut by_window = fresh();
            menu_enter(&mut by_window, &tx, k);
            for _ in 0..values.len() {
                press(&mut by_window, &tx, key(KeyCode::Up));
            }
            for _ in 0..i {
                press(&mut by_window, &tx, key(KeyCode::Down));
            }
            press(&mut by_window, &tx, key(KeyCode::Enter));
            assert!(by_window.choice.is_none(), "{k} {kind:?} {i}");
            let mut by_key = fresh();
            for _ in 0..(i + values.len() - now) % values.len() {
                press(&mut by_key, &tx, ch(k.chars().next().unwrap()));
            }
            assert_eq!(state(&by_window), state(&by_key), "{k} {kind:?} value {i}");
            assert_eq!(
                choice_values(&by_window, *kind).1,
                i,
                "{k} {kind:?} value {i}"
            );
        }
        assert_eq!(sent(&rx), Vec::<String>::new(), "{k} {kind:?}");
    }
    // One destination of the protocol: no window, and n keeps its effect.
    let (tx, _rx) = channel();
    let mut a = app();
    a.net.target("192.0.2.30").unwrap();
    net(3, T::Path)(&mut a);
    menu_enter(&mut a, &tx, "n");
    assert!(a.choice.is_none(), "one destination opened a window");
    // Every menu row that holds a state shows it, whole, at every size.
    let valued: Vec<(Setup, &str)> = vec![
        (Box::new(net(4, T::Map)), "f"),
        (Box::new(net(3, T::Map)), "z"),
        (Box::new(net(3, T::Map)), "b"),
        (Box::new(net(3, T::Path)), "n"),
        (Box::new(on(Tab::Align)), "h"),
        (Box::new(on(Tab::Sms)), "space"),
        (Box::new(on(Tab::Sms)), "a"),
    ];
    for (setup, k) in &valued {
        for (w, h) in [(60, 12), (80, 24), (100, 28), (120, 40), (212, 68)] {
            let mut a = rich();
            setup(&mut a);
            let row = keys::menu_rows(&a)
                .into_iter()
                .find(|r| r.entry().is_some_and(|e| e.keys == *k))
                .and_then(|r| r.entry())
                .unwrap_or_else(|| panic!("{k} not in the menu"));
            let value = routwatch::viewers::menu_value(&a, row)
                .unwrap_or_else(|| panic!("{k}: no value in the menu"));
            let (tx, _rx) = channel();
            let at = keys::menu_rows(&a)
                .iter()
                .position(|r| r.entry().is_some_and(|e| e.keys == *k))
                .unwrap();
            press(&mut a, &tx, ch(':'));
            for _ in 0..at {
                press(&mut a, &tx, key(KeyCode::Down));
            }
            let frame = routwatch::ui::render_to_string(&a, w, h);
            assert!(frame.contains(&value), "{k} {w}x{h}: {value}\n{frame}");
        }
    }
}

/// The rows of the window whose top border carries `title`, cut to its
/// columns, borders included.
fn window_rows(frame: &str, title: &str) -> Vec<String> {
    let lines: Vec<Vec<char>> = frame.lines().map(|l| l.chars().collect()).collect();
    let Some(top) = lines
        .iter()
        .position(|l| l.iter().collect::<String>().contains(title))
    else {
        return Vec::new();
    };
    let corner = |c: char| matches!(c, '┌' | '┐' | '└' | '┘' | '+');
    let x0 = lines[top].iter().position(|c| corner(*c)).unwrap_or(0);
    let x1 = lines[top].iter().rposition(|c| corner(*c)).unwrap_or(0);
    let mut out = Vec::new();
    for l in &lines[top..] {
        out.push(
            l.get(x0..=x1.min(l.len().saturating_sub(1)))
                .unwrap_or(&[])
                .iter()
                .collect(),
        );
        if out.len() > 1 && l.get(x0).is_some_and(|c| corner(*c)) {
            break;
        }
    }
    out
}

/// Open the `:` menu's list whose title is `title` with Enter.
fn menu_list(a: &mut App, tx: &Sender<WorkerCmd>, title: &str) {
    let at = keys::menu_rows(a)
        .iter()
        .position(|r| matches!(r, keys::MenuRow::List(k) if k.title() == title))
        .unwrap_or_else(|| panic!("no {title} in the menu of {:?}", a.tab));
    press(a, tx, ch(':'));
    for _ in 0..at {
        press(a, tx, key(KeyCode::Down));
    }
    press(a, tx, key(KeyCode::Enter));
}

/// A4: each full list opens from its section's menu and reaches every row
/// kept, newest first; empty, it says the panel's words; a search narrows
/// it; Enter on a SPEED row selects that test; nothing reaches the worker.
#[test]
fn a4_every_full_list_opens_from_the_menu() {
    use routwatch::app::LogLevel;
    use routwatch::network::view::TopoView as T;
    let gaps = |a: &mut App, n: u64| {
        a.select_tab(Tab::Traffic);
        a.usage.gaps = (0..n)
            .map(|i| routwatch::usage::Gap {
                from: 1_800_000_000 + i * 7200,
                to: 1_800_000_000 + i * 7200 + 600 + i,
            })
            .collect();
    };
    let tests = |a: &mut App, n: usize| {
        net(2, T::Map)(a);
        a.history = (0..n as u64)
            .map(|i| {
                let mut e = routwatch::history::Entry::blank();
                e.started_unix = 1_800_000_000 - 3600 * i;
                e.download_bps = if i % 3 == 0 { 0.0 } else { 50e6 };
                e.bytes_down = if i % 3 == 0 { 0 } else { 1 << 20 };
                if i == 1 {
                    e.status = routwatch::history::Status::Partial;
                }
                e
            })
            .collect();
    };
    let activity = |a: &mut App, n: usize| {
        net(5, T::Map)(a);
        a.net.events = (0..n).map(|i| format!("event {i:03}")).collect();
    };
    let clients = |a: &mut App, n: usize| {
        a.select_tab(Tab::Clients);
        a.client_events = (0..n as u64)
            .rev()
            .map(|i| routwatch::app::ClientEvent {
                at: 1_800_000_000 + i,
                kind: "joined",
                key: None,
                text: format!("device-{i:03}"),
            })
            .collect();
    };
    let gap_needle = routwatch::signal_history::local_stamp(1_800_000_000 + 19 * 7200);
    type Fill = Box<dyn Fn(&mut App, usize)>;
    let cases: Vec<(Fill, &str, usize, &str, &str, &str)> = vec![
        (
            Box::new(move |a, n| gaps(a, n as u64)),
            "GAPS",
            20,
            "no gap over",
            &gap_needle,
            "",
        ),
        (
            Box::new(tests),
            "SPEED",
            200,
            "No saved tests yet",
            "#200",
            "#200",
        ),
        (
            Box::new(activity),
            "ACTIVITY",
            128,
            "Not measured",
            "event 05",
            "event 127",
        ),
        (
            Box::new(clients),
            "ACTIVITY · this run",
            64,
            "no client read yet",
            "device-06",
            "device-063",
        ),
    ];
    for (fill, title, n, empty, needle, newest) in &cases {
        let (tx, rx) = channel();
        let mut a = rich();
        fill(&mut a, *n);
        menu_list(&mut a, &tx, title);
        assert_eq!(a.list.as_ref().map(|l| l.kind.title()), Some(*title));
        let rows = routwatch::viewers::list_rows(&a);
        assert_eq!(rows.len(), *n, "{title}");
        if !newest.is_empty() {
            assert!(rows[0].text.contains(newest), "{title}: {:?}", rows[0].text);
        }
        press(&mut a, &tx, key(KeyCode::End));
        assert_eq!(
            routwatch::viewers::selected(a.list.as_ref().unwrap(), &rows),
            n - 1,
            "{title}: End"
        );
        press(&mut a, &tx, ch('/'));
        for c in needle.chars() {
            press(&mut a, &tx, ch(c));
        }
        press(&mut a, &tx, key(KeyCode::Enter));
        let narrowed = routwatch::viewers::list_rows(&a).len();
        assert!(
            narrowed > 0 && narrowed < *n,
            "{title}: search {needle} kept {narrowed}"
        );
        assert_eq!(sent(&rx), Vec::<String>::new(), "{title}");
        // Empty, at every size, theme and glyph set, live and in a replay.
        for replay in [false, true] {
            for theme in routwatch::theme::names() {
                for graph in [
                    routwatch::theme::GraphStyle::Braille,
                    routwatch::theme::GraphStyle::Ascii,
                ] {
                    for full in [false, true] {
                        let mut a = rich();
                        a.theme = routwatch::theme::by_name(theme);
                        a.graph = graph;
                        fill(&mut a, if full { *n } else { 0 });
                        let kind = routwatch::viewers::ListKind::on(&a)
                            .into_iter()
                            .find(|k| k.title() == *title)
                            .unwrap();
                        if replay {
                            a.net.replay = Some(Default::default());
                        }
                        a.open_list(kind);
                        for (w, h) in [(60, 12), (80, 24), (100, 28), (120, 40), (212, 68)] {
                            let frame = routwatch::ui::render_to_string(&a, w, h);
                            let at = format!("{title} {theme} {graph:?} {w}x{h} full {full}");
                            if full {
                                if matches!(*title, "GAPS" | "SPEED") {
                                    let rows = window_rows(&frame, title);
                                    assert!(rows.len() > 3, "{at}\n{frame}");
                                    assert!(rows.iter().all(|r| !r.contains('…')), "{at}\n{frame}");
                                }
                            } else if *title != "ACTIVITY" || !replay {
                                let word = empty.split_whitespace().next().unwrap();
                                assert!(frame.contains(word), "{at}\n{frame}");
                            }
                        }
                    }
                }
            }
        }
    }
    // SPEED: a missed rate reads `-`, a partial run says so, and Enter
    // selects the test on the page.
    let (tx, rx) = channel();
    let mut a = rich();
    tests(&mut a, 200);
    menu_list(&mut a, &tx, "SPEED");
    let rows = routwatch::viewers::list_rows(&a);
    assert_eq!(rows[0].cells[2], "-", "{:?}", rows[0].cells);
    assert!(
        !rows.iter().any(|r| r.cells[2] == "0"),
        "a missed rate read 0"
    );
    assert_eq!(rows[1].cells[4], "partial");
    for _ in 0..5 {
        press(&mut a, &tx, key(KeyCode::Down));
    }
    press(&mut a, &tx, key(KeyCode::Enter));
    assert!(a.list.is_none(), "Enter closes SPEED");
    assert_eq!(a.net.history_index, 5);
    assert_eq!(sent(&rx), Vec::<String>::new());
    // Device: the Dashboard's event list, on Device.
    let mut a = rich();
    a.log(LogLevel::Warn, "a synthetic warning");
    a.select_tab(Tab::Device);
    menu_list(&mut a, &tx, "EVENTS / ERRORS");
    assert_eq!(
        routwatch::viewers::list_rows(&a).len(),
        a.event_log.len(),
        "Device lists the session's events"
    );
}

/// B1: the band review names what `y` sends: the bands, the mode by name
/// and the NR option, which goes out with 5G NR alone.
#[test]
fn b1_the_review_is_the_payload() {
    for (mode, option) in [("08", Some("2")), ("03", None), ("00", None)] {
        let (tx, rx) = channel();
        let mut a = rich();
        a.select_tab(Tab::Bands);
        a.bands_supported = vec![1, 3, 7, 28];
        a.bands_selected = vec![1, 3];
        a.band_mode = mode.into();
        a.band_option = "2".into();
        // The names the Bands panel gives the modes.
        let name = match mode {
            "08" => "5G NR",
            "03" => "4G only",
            _ => "Auto",
        };
        let panel = routwatch::ui::render_to_string(&a, 120, 40);
        assert_eq!(
            panel.contains("NR option 2 (sa+nsa)"),
            option.is_some(),
            "{mode}: PROPOSED\n{panel}"
        );
        press(&mut a, &tx, ch('a'));
        let review = routwatch::ui::render_to_string(&a, 120, 40);
        assert!(review.contains("apply bands?"), "{mode}\n{review}");
        let row = |key: &str| {
            review
                .lines()
                .find(|l| l.contains(&format!("  {key:<12} ")))
                .map(|l| l.to_string())
        };
        let mode_row = row("mode").unwrap_or_else(|| panic!("{mode}: no mode row\n{review}"));
        assert!(mode_row.contains(name), "{mode}: {mode_row}");
        assert!(
            !mode_row.contains(mode),
            "{mode}: the code, not the name: {mode_row}"
        );
        assert_eq!(
            row("NR option").map(|r| r.contains("2 (sa+nsa)")),
            option.map(|_| true),
            "{mode}\n{review}"
        );
        assert!(row("bands after").is_some_and(|r| r.contains("B1") && r.contains("B3")));
        assert_eq!(sent(&rx), Vec::<String>::new(), "{mode}: a review sent");
        let mask = a.band_mask_hex();
        press(&mut a, &tx, ch('y'));
        let cmds: Vec<WorkerCmd> = rx.try_iter().collect();
        assert_eq!(cmds.len(), 1, "{mode}: one write");
        match &cmds[0] {
            WorkerCmd::ApplyBands {
                payload, intent, ..
            } => {
                assert_eq!(payload.network_mode, mode);
                assert_eq!(payload.network_option.as_deref(), option, "{mode}");
                assert_eq!(payload.lte_band.to_uppercase(), mask.to_uppercase());
                assert_eq!(
                    intent,
                    &routwatch::write::WriteIntent::ApplyBands {
                        mode: mode.into(),
                        bands: vec![1, 3],
                        mask: mask.clone(),
                        option: option.map(String::from),
                    }
                );
            }
            other => panic!("{mode}: {other:?}"),
        }
    }
}

/// B2: the Bands choices for the mode, the NR option and the presets. Each
/// value chosen is the letter pressed to it; nothing is sent and no review
/// opens.
#[test]
fn b2_the_band_choices_change_the_draft_only() {
    let draft = |a: &App| {
        format!(
            "{:?}",
            (
                &a.band_mode,
                &a.band_option,
                &a.bands_selected,
                a.preset_cursor
            )
        )
    };
    let presets = |a: &mut App| {
        a.select_tab(Tab::Bands);
        a.bands_supported = vec![1, 3, 7, 28];
        a.band_presets = ["1 3", "3 7", "7 28"]
            .iter()
            .map(|b| routwatch::config::BandPreset {
                name: b.replace(' ', "+"),
                bands: b.split(' ').map(|n| n.parse().unwrap()).collect(),
            })
            .collect();
    };
    for loaded in [None, Some(1)] {
        for (k, len) in [("m", 3), ("o", 3), ("n", 3)] {
            let fresh = || {
                let mut a = rich();
                presets(&mut a);
                a.preset_cursor = loaded;
                a
            };
            let (tx, rx) = channel();
            let mut a = fresh();
            let before = draft(&a);
            menu_enter(&mut a, &tx, k);
            let kind = a
                .choice
                .map(|c| c.kind)
                .unwrap_or_else(|| panic!("{k}: Enter opened no window"));
            let (values, now) = routwatch::viewers::choice_values(&a, kind);
            assert_eq!(values.len(), len, "{k}: {values:?}");
            if k == "o" {
                assert_eq!(values, ["0 (nsa)", "1 (sa)", "2 (sa+nsa)"]);
                let about = routwatch::viewers::choice_about(kind, 0);
                assert!(about.contains("sent with 5G NR only"), "{about}");
            }
            press(&mut a, &tx, key(KeyCode::Down));
            press(&mut a, &tx, key(KeyCode::Esc));
            assert_eq!(draft(&a), before, "{k}: Esc changed the draft");
            for i in 0..len {
                let mut by_window = fresh();
                menu_enter(&mut by_window, &tx, k);
                for _ in 0..len {
                    press(&mut by_window, &tx, key(KeyCode::Up));
                }
                for _ in 0..i {
                    press(&mut by_window, &tx, key(KeyCode::Down));
                }
                press(&mut by_window, &tx, key(KeyCode::Enter));
                let presses = match (k, loaded) {
                    ("n", None) => i + 1,
                    ("n", Some(c)) if i == c => len,
                    _ => (i + len - now) % len,
                };
                let mut by_key = fresh();
                for _ in 0..presses {
                    press(&mut by_key, &tx, ch(k.chars().next().unwrap()));
                }
                assert_eq!(
                    draft(&by_window),
                    draft(&by_key),
                    "{k} {loaded:?} value {i}"
                );
                assert!(by_window.write.intent().is_none(), "{k}: a review opened");
                if k == "n" {
                    assert_eq!(by_window.preset_cursor, Some(i), "{k} value {i}");
                }
            }
            assert_eq!(sent(&rx), Vec::<String>::new(), "{k}: a command was sent");
        }
    }
}

/// B3: `d` and Enter on Custom open the router DNS form; a pasted pair
/// fills both fields; Review opens `set dns?` and sends nothing; only y with
/// `--allow-write` writes; a refusal stays under its field.
#[test]
fn b3_the_dns_form_reviews_before_y() {
    let dns = |allow: bool| {
        let mut a = rich();
        a.allow_write = allow;
        a.select_tab(Tab::Dns);
        a
    };
    let typed = |a: &mut App, tx: &Sender<WorkerCmd>, s: &str| {
        for c in s.chars() {
            press(a, tx, ch(c));
        }
    };
    for open in ["d", "custom"] {
        for allow in [false, true] {
            let (tx, rx) = channel();
            let mut a = dns(allow);
            if open == "d" {
                press(&mut a, &tx, ch('d'));
            } else {
                let mut guard = 0;
                while !a.dns_preset_is_custom() && guard < 16 {
                    a.dns_preset_move(1);
                    guard += 1;
                }
                press(&mut a, &tx, key(KeyCode::Enter));
            }
            assert!(a.input.is_none(), "{open}: a field on the bottom row");
            assert!(a.form.is_some(), "{open}: no form");
            typed(&mut a, &tx, "192.0.2.1,192.0.2.7");
            let f = a.form.as_ref().unwrap();
            assert_eq!(
                (f.text(0), f.text(1)),
                (Some("192.0.2.1"), Some("192.0.2.7"))
            );
            press(&mut a, &tx, key(KeyCode::Enter));
            assert!(a.form.is_none(), "{open}: Review closes the form");
            let frame = routwatch::ui::render_to_string(&a, 120, 40);
            assert!(frame.contains("set dns?"), "{open}\n{frame}");
            assert_eq!(sent(&rx), Vec::<String>::new(), "{open}: Review sent");
            press(&mut a, &tx, ch('y'));
            let writes: Vec<String> = sent(&rx)
                .into_iter()
                .filter(|c| c.starts_with("ApplyDns"))
                .collect();
            assert_eq!(
                writes.len(),
                usize::from(allow),
                "{open} allow {allow}: {writes:?}"
            );
            if allow {
                assert!(writes[0].contains("192.0.2.1") && writes[0].contains("192.0.2.7"));
            }
        }
    }
    // A refusal under its field, the text kept; Esc and Cancel leave no trace.
    let (tx, rx) = channel();
    let mut a = dns(true);
    press(&mut a, &tx, ch('d'));
    typed(&mut a, &tx, "192.0.2.1,300.1.1.1");
    press(&mut a, &tx, key(KeyCode::Enter));
    let f = a.form.as_ref().expect("a refusal keeps the form");
    assert_eq!(f.error.as_ref().map(|e| e.0), Some(1), "{:?}", f.error);
    assert_eq!(f.text(1), Some("300.1.1.1"));
    press(&mut a, &tx, key(KeyCode::Esc));
    assert!(a.form.is_none() && a.write.intent().is_none());
    press(&mut a, &tx, ch('d'));
    press(&mut a, &tx, key(KeyCode::Down));
    press(&mut a, &tx, key(KeyCode::Down));
    press(&mut a, &tx, key(KeyCode::Right));
    press(&mut a, &tx, key(KeyCode::Enter));
    assert!(a.form.is_none() && a.write.intent().is_none(), "Cancel");
    assert_eq!(sent(&rx), Vec::<String>::new());
    // A firmware that hides the setting opens no form.
    let mut a = dns(true);
    hide_dns(&mut a);
    press(&mut a, &tx, ch('d'));
    assert!(a.form.is_none() && a.input.is_none(), "hidden setting");
}

/// B4: `b` on Device opens the restart form, empty every time; only the
/// exact word with `--allow-write` sends the restart, and a refusal stays
/// in the form.
#[test]
fn b4_the_restart_form_needs_the_word() {
    let device = |allow: bool| {
        let mut a = rich();
        a.allow_write = allow;
        a.select_tab(Tab::Device);
        a
    };
    let restarts = |rx: &Receiver<WorkerCmd>| sent(rx).iter().filter(|c| *c == "Restart").count();
    for (allow, word, sends) in [
        (true, "REBOOT", true),
        (true, "reboot", false),
        (true, "REBOOT ", false),
        (true, "", false),
        (false, "REBOOT", false),
    ] {
        let (tx, rx) = channel();
        let mut a = device(allow);
        press(&mut a, &tx, ch('b'));
        assert!(a.input.is_none(), "a field on the bottom row");
        let f = a.form.as_ref().expect("b opens a form");
        assert_eq!(f.text(0), Some(""), "the form opens empty");
        for c in word.chars() {
            press(&mut a, &tx, ch(c));
        }
        press(&mut a, &tx, key(KeyCode::Enter));
        assert_eq!(restarts(&rx), usize::from(sends), "{allow} {word:?}");
        if sends {
            assert!(a.form.is_none());
        } else {
            let f = a.form.as_ref().expect("a refusal keeps the form");
            assert!(f.error.is_some(), "{allow} {word:?}: no refusal shown");
            // Esc leaves it with nothing sent, and it opens empty again.
            press(&mut a, &tx, key(KeyCode::Esc));
            assert!(a.form.is_none());
            press(&mut a, &tx, ch('b'));
            assert_eq!(a.form.as_ref().and_then(|f| f.text(0)), Some(""));
            assert_eq!(restarts(&rx), 0);
        }
    }
    // Cancel sends nothing.
    let (tx, rx) = channel();
    let mut a = device(true);
    press(&mut a, &tx, ch('b'));
    for c in "REBOOT".chars() {
        press(&mut a, &tx, ch(c));
    }
    press(&mut a, &tx, key(KeyCode::Down));
    press(&mut a, &tx, key(KeyCode::Right));
    press(&mut a, &tx, key(KeyCode::Enter));
    assert!(a.form.is_none());
    assert_eq!(sent(&rx), Vec::<String>::new(), "Cancel");
}

/// B5: no key opens a field on the bottom row: over every context of the
/// sweep, a key leaves `app.input` empty or on a search drawn in place.
#[test]
fn b5_no_key_opens_a_field_on_the_bar() {
    let mut opened = Vec::new();
    for c in contexts() {
        if c.replay {
            continue;
        }
        for k in all_chords() {
            let mut a = build(&c);
            if a.input.is_some() {
                continue;
            }
            let (tx, _rx) = channel();
            press(&mut a, &tx, k);
            if let Some(i) = &a.input {
                if !matches!(
                    i.kind,
                    InputKind::ListSearch | InputKind::HelpSearch | InputKind::ClientSearch
                ) {
                    opened.push(format!("{}: {:?} opened {:?}", c.name, k.code, i.kind));
                }
            }
        }
    }
    opened.sort();
    opened.dedup();
    assert!(opened.is_empty(), "{opened:#?}");
}

/// A router write is confirmed by `y` alone. Enter held down, as a key
/// repeat sends it, never writes from any review, and the review stays open.
#[test]
fn p1_held_enter_never_writes() {
    let writes = |rx: &Receiver<WorkerCmd>| -> Vec<String> {
        sent(rx)
            .into_iter()
            .filter(|c| {
                ["ApplyBands", "ApplyDns", "Renew", "ApplyWifi"]
                    .iter()
                    .any(|w| c.starts_with(w))
            })
            .collect()
    };
    fn bands(a: &mut App) {
        a.select_tab(Tab::Bands);
        a.bands_supported = vec![1, 3];
        a.bands_selected = vec![1];
    }
    let undo = |a: &mut App| {
        bands(a);
        a.undo_full = Some(routwatch::app::UndoPoint {
            net_mode: "00".into(),
            bands: vec![1, 3],
            mask: "80000009".into(),
            option: None,
        });
        a.undo_mask = Some(vec![1, 3]);
    };
    let dns_row = |row: usize| {
        move |a: &mut App| {
            a.select_tab(Tab::Dns);
            a.dns_preset_move(-99);
            a.dns_preset_move(row as isize);
        }
    };
    let custom = |a: &mut App| {
        a.select_tab(Tab::Dns);
        let mut guard = 0;
        while !a.dns_preset_is_custom() && guard < 32 {
            a.dns_preset_move(1);
            guard += 1;
        }
    };
    let device = |a: &mut App| a.select_tab(Tab::Device);
    type Path = (&'static str, Box<dyn Fn(&mut App)>, Vec<KeyEvent>);
    let menu_a = |a: &App| {
        let at = keys::menu_rows(a)
            .iter()
            .position(|r| r.entry().is_some_and(|e| e.keys == "a"))
            .expect("a is in the Bands menu");
        let mut k = vec![ch(':')];
        k.extend(std::iter::repeat_n(key(KeyCode::Down), at));
        k
    };
    let mut probe = app();
    bands(&mut probe);
    let paths: Vec<Path> = vec![
        ("Bands a", Box::new(bands), vec![ch('a')]),
        ("Bands A", Box::new(bands), vec![ch('A')]),
        ("Bands menu row a", Box::new(bands), menu_a(&probe)),
        ("Bands u", Box::new(undo), vec![ch('u')]),
        (
            "DNS form Review",
            Box::new(dns_row(0)),
            std::iter::once(ch('d'))
                .chain("192.0.2.1,192.0.2.7".chars().map(ch))
                .collect(),
        ),
        ("DNS automatic row", Box::new(dns_row(0)), vec![]),
        ("DNS servers row", Box::new(dns_row(1)), vec![]),
        ("DNS Custom row", Box::new(custom), vec![]),
        ("DNS z", Box::new(dns_row(0)), vec![ch('z')]),
        ("DNS D", Box::new(dns_row(0)), vec![ch('D')]),
        ("Device W", Box::new(device), vec![ch('W')]),
        ("Device f", Box::new(device), vec![ch('f')]),
    ];
    for (name, setup, open) in &paths {
        let (tx, rx) = channel();
        let mut a = rich();
        setup(&mut a);
        for k in open {
            press(&mut a, &tx, *k);
        }
        for _ in 0..10 {
            press(&mut a, &tx, key(KeyCode::Enter));
        }
        assert_eq!(writes(&rx), Vec::<String>::new(), "{name}: Enter wrote");
        assert!(
            matches!(a.write, routwatch::write::WriteState::Confirming(_)),
            "{name}: the review is not open after ten Enter: {:?}",
            a.write
        );
        press(&mut a, &tx, ch('y'));
        assert_eq!(writes(&rx).len(), 1, "{name}: y sends one write");
    }
}

/// The band review keeps what is sent, the warning and `y` at every
/// size, the revert included, and names the payload's bands once.
#[test]
fn p2_the_band_review_keeps_what_is_sent() {
    let cases: [(&str, Vec<u8>, &str); 3] = [
        ("2 bands", vec![1, 3], "B1,B3"),
        (
            "7 bands",
            vec![1, 3, 5, 7, 8, 20, 28],
            "B1,B3,B5,B7,B8,B20,B28",
        ),
        ("63 bands", (1..=63).collect(), "B1-B63"),
    ];
    for (w, h) in [(60u16, 12u16), (80, 24), (100, 28)] {
        for revert in [false, true] {
            for (name, bands, list) in &cases {
                let tag = format!("{name} {w}x{h} revert {revert}");
                let (tx, rx) = channel();
                let mut a = rich();
                a.select_tab(Tab::Bands);
                a.band_mode = "08".into();
                a.band_option = "2".into();
                a.bands_supported = bands.iter().map(|b| u32::from(*b)).collect();
                if revert {
                    let mask = bands.iter().fold(0u64, |m, b| m | 1 << (b - 1));
                    a.bands_selected = vec![1];
                    a.undo_full = Some(routwatch::app::UndoPoint {
                        net_mode: "08".into(),
                        bands: bands.clone(),
                        mask: format!("{mask:X}"),
                        option: Some("2".into()),
                    });
                    a.undo_mask = Some(bands.clone());
                    press(&mut a, &tx, ch('u'));
                } else {
                    a.bands_selected = bands.clone();
                    press(&mut a, &tx, ch('a'));
                }
                assert!(
                    matches!(a.write, routwatch::write::WriteState::Confirming(_)),
                    "{tag}: no review"
                );
                let frame = routwatch::ui::render_to_string(&a, w, h);
                let row = |k: &str| {
                    frame
                        .lines()
                        .find(|l| l.contains(&format!("  {k:<12} ")))
                        .map(str::to_string)
                };
                let after = row("bands after").unwrap_or_default();
                assert!(after.contains(list), "{tag}: bands after\n{frame}");
                assert!(
                    row("mode").is_some_and(|r| r.contains("5G NR")),
                    "{tag}: mode\n{frame}"
                );
                assert!(
                    row("NR option").is_some_and(|r| r.contains("2 (sa+nsa)")),
                    "{tag}: NR option\n{frame}"
                );
                if revert {
                    assert!(row("mask back").is_some(), "{tag}: mask back\n{frame}");
                    assert!(row("change").is_some(), "{tag}: change\n{frame}");
                }
                assert!(
                    frame.contains("applying bands restarts the radio"),
                    "{tag}: warning\n{frame}"
                );
                assert!(frame.contains("y confirm"), "{tag}: y\n{frame}");
                assert!(
                    !frame.contains(" bands ("),
                    "{tag}: a first line repeats the bands\n{frame}"
                );
                assert_eq!(sent(&rx), Vec::<String>::new(), "{tag}: a review sent");
            }
        }
    }
}

/// A field the form opened filled is replaced by the first letter typed
/// in it, unless a key moved inside it first; a space after the Primary text
/// splits the pair as a comma does.
#[test]
fn p3_a_filled_field_is_replaced() {
    let typed = |a: &mut App, tx: &Sender<WorkerCmd>, s: &str| {
        for c in s.chars() {
            press(a, tx, ch(c));
        }
    };
    let open = |tx: &Sender<WorkerCmd>| {
        let mut a = rich();
        a.select_tab(Tab::Dns);
        press(&mut a, tx, ch('d'));
        a
    };
    let texts = |a: &App| {
        let f = a.form.as_ref().expect("the form is open");
        (
            f.text(0).unwrap_or_default().to_string(),
            f.text(1).unwrap_or_default().to_string(),
        )
    };
    let (tx, rx) = channel();
    let (p0, s0) = texts(&open(&tx));
    assert!(!p0.is_empty() && !s0.is_empty(), "the form opens filled");

    let mut a = open(&tx);
    press(&mut a, &tx, key(KeyCode::Down));
    typed(&mut a, &tx, "9.9.9.9");
    assert_eq!(texts(&a), (p0.clone(), "9.9.9.9".into()), "Secondary");

    let mut a = open(&tx);
    press(&mut a, &tx, key(KeyCode::Right));
    typed(&mut a, &tx, "9");
    assert_eq!(texts(&a).0, format!("{p0}9"), "a moved cursor appends");

    let mut a = open(&tx);
    press(&mut a, &tx, key(KeyCode::Down));
    press(&mut a, &tx, key(KeyCode::Up));
    typed(&mut a, &tx, "8");
    assert_eq!(texts(&a), ("8".into(), s0.clone()), "back on Primary");

    let mut a = open(&tx);
    typed(&mut a, &tx, "9.9.9.9 1.1.1.1");
    assert_eq!(
        texts(&a),
        ("9.9.9.9".into(), "1.1.1.1".into()),
        "a space splits"
    );
    press(&mut a, &tx, key(KeyCode::Enter));
    assert!(a.form.is_none(), "Review closes the form");
    assert_eq!(
        a.write.intent().map(|i| i.label()),
        Some("DNS 9.9.9.9 / 1.1.1.1".to_string())
    );

    let mut a = open(&tx);
    typed(&mut a, &tx, "1.2.3");
    press(&mut a, &tx, key(KeyCode::Enter));
    assert!(
        a.form.as_ref().is_some_and(|f| f.error.is_some()),
        "refused"
    );
    typed(&mut a, &tx, ".4");
    assert_eq!(texts(&a).0, "1.2.3.4", "a refused field keeps its text");

    let writes: Vec<String> = sent(&rx)
        .into_iter()
        .filter(|c| c.starts_with("ApplyDns"))
        .collect();
    assert!(writes.is_empty(), "nothing is sent before y: {writes:?}");
}

/// The brackets mark the preset in force, so none is bracketed before
/// one is loaded.
#[test]
fn p4_no_brackets_without_a_loaded_preset() {
    let window = |cursor: Option<usize>| {
        let (tx, _rx) = channel();
        let mut a = rich();
        a.select_tab(Tab::Bands);
        a.band_presets = vec![
            routwatch::config::BandPreset {
                name: "low".into(),
                bands: vec![1, 3],
            },
            routwatch::config::BandPreset {
                name: "high".into(),
                bands: vec![7, 38],
            },
        ];
        a.preset_cursor = cursor;
        menu_enter(&mut a, &tx, "n");
        assert!(a.choice.is_some(), "Enter on n opened no window");
        routwatch::ui::render_to_string(&a, 120, 40)
    };
    let row = |frame: &str, name: &str| {
        frame
            .lines()
            .find(|l| l.contains(&format!("{name} · B")))
            .map(str::to_string)
            .unwrap_or_else(|| panic!("no {name} row\n{frame}"))
    };
    let none = window(None);
    for name in ["low", "high"] {
        assert!(
            !row(&none, name).contains(&format!("[{name}")),
            "{name} bracketed with nothing loaded\n{none}"
        );
    }
    let second = window(Some(1));
    assert!(row(&second, "high").contains("[high"), "{second}");
    assert!(!row(&second, "low").contains("[low"), "{second}");
}
