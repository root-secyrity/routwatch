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

// --- K1: nothing behind the help or the event feed ---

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

// --- K2: tab keys need the full view ---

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

// --- K3: Esc closes the top window before it stops a speed test ---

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

// --- K5: the settings overlay ---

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

// --- K6: Ctrl+C quits from every window ---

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
    a.open_input(InputKind::Dns);
    let before = a.input.as_ref().map(|i| i.value.clone());
    press(&mut a, &tx, ctrl_c());
    assert!(a.quit, "a text field");
    let after = a.input.as_ref().map(|i| i.value.clone());
    assert_eq!(after, before, "Ctrl+C typed into the field");

    let mut a = app();
    a.open_input(InputKind::Dns);
    press(&mut a, &tx, ch('q'));
    assert!(!a.quit, "q is a letter in a text field");
}

// --- K7: the bar outside the full view names keys that answer ---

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

// --- K8: radio details name only their own keys ---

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

// --- K9: j/k move a list only where one is drawn ---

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

// --- decision 8: a preset is deleted only after y ---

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

// --- K4: a replay uses the same windows ---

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
