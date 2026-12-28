//! The state of the windows that open over a tab from the `:` key: the
//! command menu, and the lists it opens. The lists read what this session
//! already holds (the usage ledger, the session log, the router's known
//! devices) and, when chosen, the saved event log; nothing here asks the
//! router or the network, and nothing here writes a file.

use std::cell::{Cell, RefCell};
use std::path::Path;

use crate::app::{App, LogLevel, Tab};
use crate::events::{EventKind, ObsEvent};
use crate::ui::usage_view::{ledger_days, LedgerDay};

/// The `:` menu while it is open.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MenuState {
    /// The selected row, counted over `rows`.
    pub sel: usize,
    /// The rows listed when the menu opened. They hold until it closes, so a
    /// command that stops answering meanwhile keeps its place and the
    /// selection never slides onto another; its key then answers as it would
    /// when pressed directly.
    pub rows: Vec<crate::keys::MenuRow>,
}

impl MenuState {
    /// Move the selection by `delta` rows within `rows`.
    pub fn step(&mut self, delta: isize, rows: usize) {
        let last = rows.saturating_sub(1);
        self.sel = self.sel.saturating_add_signed(delta).min(last);
    }
}

/// What a form is for: its fields, its notes and what its buttons do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormKind {
    /// A new latency run: the host, the protocol and the mode.
    LatencyRun,
    /// The DNS test name, to measure with or only to keep.
    DnsName,
    /// A host to ping from this machine.
    Ping,
    /// The DNS pair the router hands out, reviewed and then confirmed with y.
    RouterDns,
    /// The router's restart, behind its word.
    Reboot,
}

/// What a form's button leaves for the caller that holds the worker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FormAction {
    /// Ping this host, checked already.
    Ping(String),
    /// Restart the router: the word matched and writes are on.
    Restart,
}

/// One field of a form.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FormField {
    /// Typed in place; `cursor` counts characters, not bytes.
    Text {
        label: &'static str,
        value: String,
        cursor: usize,
    },
    /// One of `options`; Left and Right step through them and wrap.
    Choice {
        label: &'static str,
        options: Vec<&'static str>,
        chosen: usize,
    },
    /// One of `options` or a text typed under them, one per line: Up and
    /// Down walk them and the line under the focus is the one chosen.
    /// `chosen == options.len()` is the typed text, which takes the letters,
    /// at most `cap` of them.
    Pick {
        label: &'static str,
        options: Vec<String>,
        chosen: usize,
        value: String,
        cursor: usize,
        cap: usize,
    },
}

/// The characters a text field holds, as the one-line field before it.
const FORM_TEXT_CAP: usize = 64;

/// The characters a typed DNS name holds: the longest name DNS carries, so
/// `check_test_name` refuses a long one in its own words.
const PICK_TEXT_CAP: usize = 253;

/// A form while it is open. `focus` counts the fields, then the button row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormState {
    pub kind: FormKind,
    pub title: &'static str,
    pub fields: Vec<FormField>,
    /// The last button closes the form and changes nothing.
    pub buttons: Vec<&'static str>,
    pub focus: usize,
    /// The selected button while the focus is on the button row.
    pub button: usize,
    /// A refusal and the field it is about, drawn under that field. The
    /// form stays open, so the text can be corrected rather than retyped.
    pub error: Option<(usize, String)>,
    /// The text the form opened with is untouched: the first letter typed
    /// replaces it, so a new host is typed without clearing the old one;
    /// any other key keeps it for editing.
    pub fresh: bool,
    /// Per field, whether it still holds the text the form opened with,
    /// untouched: walking onto such a field makes it [`Self::fresh`] again,
    /// so a filled second field is replaced as the first one is.
    pub pristine: Vec<bool>,
}

impl FormState {
    pub fn new(
        kind: FormKind,
        title: &'static str,
        fields: Vec<FormField>,
        buttons: Vec<&'static str>,
    ) -> Self {
        let pristine = vec![true; fields.len()];
        FormState {
            kind,
            title,
            fields,
            buttons,
            focus: 0,
            button: 0,
            error: None,
            fresh: true,
            pristine,
        }
    }

    /// The text of field `i`: a text field's, or a pick's chosen line.
    pub fn text(&self, i: usize) -> Option<&str> {
        match self.fields.get(i)? {
            FormField::Text { value, .. } => Some(value),
            FormField::Pick {
                options,
                chosen,
                value,
                ..
            } => Some(options.get(*chosen).unwrap_or(value)),
            FormField::Choice { .. } => None,
        }
    }

    /// The chosen option of field `i`, when it is a choice.
    pub fn chosen(&self, i: usize) -> Option<usize> {
        match self.fields.get(i)? {
            FormField::Choice { chosen, .. } => Some(*chosen),
            _ => None,
        }
    }

    /// The button Enter presses: the selected one on the button row, else
    /// the first.
    pub fn pressed(&self) -> usize {
        if self.focus >= self.fields.len() {
            self.button
        } else {
            0
        }
    }

    /// The text the focus types into and its cap, when it is on one.
    fn typed(&mut self) -> Option<(&mut String, &mut usize, usize)> {
        match self.fields.get_mut(self.focus)? {
            FormField::Text { value, cursor, .. } => Some((value, cursor, FORM_TEXT_CAP)),
            FormField::Pick {
                options,
                chosen,
                value,
                cursor,
                cap,
                ..
            } if *chosen == options.len() => Some((value, cursor, *cap)),
            _ => None,
        }
    }

    /// Up or Down: over a pick's lines first, then between the fields and
    /// the buttons.
    fn walk(&mut self, down: bool) {
        let focus = self.focus;
        if let Some(FormField::Pick {
            options, chosen, ..
        }) = self.fields.get_mut(focus)
        {
            let next = if down {
                (*chosen < options.len()).then(|| *chosen + 1)
            } else {
                chosen.checked_sub(1)
            };
            if let Some(next) = next {
                *chosen = next;
                clear_error(self, focus);
                return;
            }
        }
        self.focus = if down {
            (focus + 1).min(self.fields.len())
        } else {
            focus.saturating_sub(1)
        };
    }
}

/// The focus of the open form takes every letter: a text field, or any line
/// of a list of choices, where a letter or a digit starts a new text.
pub fn form_typing(a: &App) -> bool {
    a.form.as_ref().is_some_and(|f| {
        matches!(
            f.fields.get(f.focus),
            Some(FormField::Text { .. } | FormField::Pick { .. })
        )
    })
}

/// A key in the open form. Esc and the last button close it with no trace;
/// another button is handed to its kind, and what it leaves for the worker
/// comes back.
pub fn form_key(a: &mut App, code: ratatui::crossterm::event::KeyCode) -> Option<FormAction> {
    use ratatui::crossterm::event::KeyCode as K;
    let typing = form_typing(a);
    let f = a.form.as_mut()?;
    if !matches!(code, K::Char(_)) || !typing {
        f.fresh = false;
    }
    let step =
        |by: isize, len: usize, at: usize| (at as isize + by).rem_euclid(len as isize) as usize;
    match code {
        K::Esc => a.form = None,
        K::Enter => {
            let b = f.pressed();
            if b + 1 >= f.buttons.len() {
                a.form = None;
            } else {
                return form_button(a, b);
            }
        }
        K::Up | K::Down | K::Char('k' | 'j') if matches!(code, K::Up | K::Down) || !typing => {
            let at = f.focus;
            f.walk(matches!(code, K::Down | K::Char('j')));
            if f.focus != at {
                f.fresh = f.pristine.get(f.focus).copied().unwrap_or(false);
            }
        }
        K::Left | K::Right => {
            let by = if code == K::Right { 1 } else { -1 };
            let focus = f.focus;
            if let Some((value, cursor, _)) = f.typed() {
                let len = value.chars().count();
                *cursor = (*cursor as isize + by).clamp(0, len as isize) as usize;
                if let Some(p) = f.pristine.get_mut(focus) {
                    *p = false;
                }
            } else {
                match f.fields.get_mut(focus) {
                    Some(FormField::Choice {
                        options, chosen, ..
                    }) => {
                        *chosen = step(by, options.len().max(1), *chosen);
                        clear_error(f, focus);
                    }
                    None => f.button = step(by, f.buttons.len().max(1), f.button),
                    _ => {}
                }
            }
        }
        K::Backspace if typing => {
            let focus = f.focus;
            if let Some((value, cursor, _)) = f.typed() {
                if *cursor > 0 {
                    let at = byte_at(value, *cursor - 1);
                    value.remove(at);
                    *cursor -= 1;
                    clear_error(f, focus);
                }
                if let Some(p) = f.pristine.get_mut(focus) {
                    *p = false;
                }
            }
        }
        // A pair typed or pasted into Primary fills both fields; a space
        // after text in Primary splits it as the comma does.
        K::Char(c @ (',' | ' '))
            if typing
                && f.kind == FormKind::RouterDns
                && f.focus == 0
                && (c == ',' || (!f.fresh && f.text(0).is_some_and(|t| !t.trim().is_empty()))) =>
        {
            f.fresh = false;
            if let Some(FormField::Text { value, cursor, .. }) = f.fields.get_mut(1) {
                value.clear();
                *cursor = 0;
            }
            f.pristine.iter_mut().take(2).for_each(|p| *p = false);
            f.focus = 1;
            clear_error(f, 0);
        }
        K::Char(c) if typing => {
            let focus = f.focus;
            let mut fresh = std::mem::take(&mut f.fresh);
            if let Some(FormField::Pick {
                options, chosen, ..
            }) = f.fields.get_mut(focus)
            {
                if *chosen < options.len() {
                    if !c.is_alphanumeric() {
                        return None;
                    }
                    *chosen = options.len();
                    fresh = true;
                }
            }
            if let Some((value, cursor, cap)) = f.typed() {
                if fresh {
                    value.clear();
                    *cursor = 0;
                }
                if value.chars().count() < cap && !c.is_control() {
                    let at = byte_at(value, *cursor);
                    value.insert(at, c);
                    *cursor += 1;
                    clear_error(f, focus);
                }
                if let Some(p) = f.pristine.get_mut(focus) {
                    *p = false;
                }
            }
        }
        _ => {}
    }
    None
}

/// The byte offset of character `i` of `s`, or its end.
fn byte_at(s: &str, i: usize) -> usize {
    s.char_indices().nth(i).map_or(s.len(), |(b, _)| b)
}

/// An edit of the field an error is about answers it.
fn clear_error(f: &mut FormState, field: usize) {
    if f.error.as_ref().is_some_and(|(i, _)| *i == field) {
        f.error = None;
    }
}

/// A button other than the closing one. A refusal stays in the form, under
/// the field it is about.
fn form_button(a: &mut App, button: usize) -> Option<FormAction> {
    let kind = a.form.as_ref()?.kind;
    let done = match kind {
        FormKind::LatencyRun => latency_run(a, button == 0),
        FormKind::DnsName => dns_name(a, button == 0),
        FormKind::Ping => {
            let host = a.form.as_ref()?.text(0)?.trim().to_string();
            match crate::network::probe::validate_target(&host) {
                Ok(()) => {
                    a.form = None;
                    return Some(FormAction::Ping(host));
                }
                Err(e) => Err((0, e)),
            }
        }
        FormKind::RouterDns => router_dns(a),
        FormKind::Reboot => {
            let typed = a.form.as_ref()?.text(0)?.to_string();
            if !a.allow_write {
                Err((
                    0,
                    format!("restart not sent: {}", crate::worker::WRITES_OFF),
                ))
            } else if crate::app::restart_allowed(&typed) {
                a.form = None;
                return Some(FormAction::Restart);
            } else {
                Err((0, reboot_refusal()))
            }
        }
    };
    // A refused text stays to be corrected, so its next letter appends.
    if let (Err(e), Some(f)) = (done, a.form.as_mut()) {
        if let Some(p) = f.pristine.get_mut(e.0) {
            *p = false;
        }
        f.error = Some(e);
    }
    None
}

/// The restart form's refusal of a word that is not the one asked for.
fn reboot_refusal() -> String {
    format!("not sent: type {} exactly to restart", App::restart_word())
}

/// A `parse_dns_pair` refusal under the field it is about: the field shows
/// the text, so the refusal does not repeat it.
fn dns_field_refusal(e: &str) -> String {
    e.split(": \"").next().unwrap_or(e).to_string()
}

/// Review on the router DNS form: the pair passes `parse_dns_pair`, then the
/// form closes and `set dns?` asks for y. A refusal stays under the field
/// it is about; one that names no field goes under Primary, unless only
/// Secondary is empty.
fn router_dns(a: &mut App) -> Result<(), (usize, String)> {
    let f = a.form.as_ref().ok_or((0, String::new()))?;
    let (p, s) = (
        f.text(0).unwrap_or_default().trim().to_string(),
        f.text(1).unwrap_or_default().trim().to_string(),
    );
    let raw = format!("{p},{s}");
    if let Err(e) = crate::write::parse_dns_pair(&raw) {
        let second = e.starts_with("secondary") || (!p.is_empty() && s.is_empty());
        return Err((usize::from(second), dns_field_refusal(&e)));
    }
    a.form = None;
    a.begin_dns_confirm(&raw).map_err(|e| (0, e))
}

/// The DNS form's Measure (`measure`) or Set name only. The name passes
/// `check_test_name`, and a measurement every refusal of `m`, before the
/// session's name changes, so a refused form leaves the name as it was.
/// Success closes the form and says so as `m` and the prompt did.
fn dns_name(a: &mut App, measure: bool) -> Result<(), (usize, String)> {
    let raw = a.form.as_ref().and_then(|f| f.text(0)).unwrap_or_default();
    let name = crate::network::dns::check_test_name(raw.trim()).map_err(|e| (0, e))?;
    if measure {
        if let Some(why) = a.dns_refusal() {
            return Err((0, why.into()));
        }
        let kept = std::mem::replace(&mut a.dns.name, name);
        if let Err(why) = a.dns.start() {
            a.dns.name = kept;
            return Err((0, why));
        }
        a.note("measuring DNS · x stops");
    } else {
        a.note(format!("test name {name} · m measures"));
        a.dns.remember_name(&name);
        a.dns.name = name;
    }
    a.form = None;
    Ok(())
}

/// The modes a run form offers, in the order `m` steps through them.
const RUN_MODES: [crate::network::engine::MeasureMode; 3] = [
    crate::network::engine::MeasureMode::Manual,
    crate::network::engine::MeasureMode::Periodic,
    crate::network::engine::MeasureMode::Continuous,
];

/// The fields of the run form: the host, protocol and mode the screen holds
/// now, so Enter with nothing changed starts the run the page shows.
pub(crate) const RUN_HOST: usize = 0;
pub(crate) const RUN_PROTOCOL: usize = 1;
pub(crate) const RUN_MODE: usize = 2;

/// A form of `kind`, filled from the session.
pub fn new_form(a: &App, kind: FormKind) -> FormState {
    use crate::network::ProbeKind;
    match kind {
        FormKind::LatencyRun => {
            let key = a.net.key();
            let host = key.map(|k| k.target.host.clone()).unwrap_or_default();
            let tcp = key.is_some_and(|k| k.kind == ProbeKind::Tcp);
            let mode = RUN_MODES.iter().position(|m| *m == a.net.mode).unwrap_or(0);
            FormState::new(
                kind,
                "New latency run",
                vec![
                    FormField::Text {
                        label: "Host",
                        cursor: host.chars().count(),
                        value: host,
                    },
                    FormField::Choice {
                        label: "Protocol",
                        options: vec!["ICMP", "TCP 443"],
                        chosen: usize::from(tcp),
                    },
                    FormField::Choice {
                        label: "Mode",
                        options: RUN_MODES.iter().map(|m| m.label()).collect(),
                        chosen: mode,
                    },
                ],
                vec!["Start", "Select only", "Cancel"],
            )
        }
        FormKind::DnsName => {
            // The default first, then the session's names; the name in
            // force is the line chosen, or the typed one when it left the list.
            let mut options = vec![crate::network::dns::DNS_TEST_NAME.to_string()];
            options.extend(a.dns.recent.iter().cloned());
            let chosen = options
                .iter()
                .position(|o| *o == a.dns.name)
                .unwrap_or(options.len());
            let value = if chosen == options.len() {
                a.dns.name.clone()
            } else {
                String::new()
            };
            FormState::new(
                kind,
                "Measure DNS",
                vec![FormField::Pick {
                    label: "Test name",
                    cursor: value.chars().count(),
                    value,
                    options,
                    chosen,
                    cap: PICK_TEXT_CAP,
                }],
                vec!["Measure", "Set name only", "Cancel"],
            )
        }
        FormKind::RouterDns => {
            let (p, s) = a
                .snap
                .as_ref()
                .and_then(|s| s.dns.as_ref())
                .map(|d| {
                    (
                        d.primary.clone().unwrap_or_default(),
                        d.secondary.clone().unwrap_or_default(),
                    )
                })
                .unwrap_or_default();
            let text = |label, value: String| FormField::Text {
                label,
                cursor: value.chars().count(),
                value,
            };
            FormState::new(
                kind,
                "DNS servers the router hands out",
                vec![text("Primary", p), text("Secondary", s)],
                vec!["Review", "Cancel"],
            )
        }
        // Empty every time: the word is typed for this restart alone.
        FormKind::Reboot => FormState::new(
            kind,
            "Restart the router",
            vec![FormField::Text {
                label: "Type REBOOT",
                value: String::new(),
                cursor: 0,
            }],
            vec!["Restart", "Cancel"],
        ),
        FormKind::Ping => {
            // The default first and only once, then the last host tried and
            // the others of this session; the form opens on the last one.
            let last = a.ping_hosts.first().or(a.ping.as_ref().map(|p| &p.host));
            let mut options = vec!["1.1.1.1".to_string()];
            for h in a.ping_hosts.iter().chain(a.ping.iter().map(|p| &p.host)) {
                if !options.contains(h) {
                    options.push(h.clone());
                }
            }
            options.truncate(1 + crate::app::PING_HOSTS);
            let chosen = last
                .and_then(|h| options.iter().position(|o| o == h))
                .unwrap_or(0);
            FormState::new(
                kind,
                "Ping a host",
                vec![FormField::Pick {
                    label: "Host",
                    options,
                    chosen,
                    value: String::new(),
                    cursor: 0,
                    cap: FORM_TEXT_CAP,
                }],
                vec!["Ping", "Cancel"],
            )
        }
    }
}

/// Why no latency run may start now, for every way to start one: the page's
/// Enter, the run form and TARGETS.
pub fn run_refusal(a: &App) -> Option<&'static str> {
    a.speed_running
        .then_some("a speed test is running; start the run after it")
}

/// Every refusal a form of `kind` can show, the checks' own words on the
/// longest input a field takes, so the form keeps the rows the longest one
/// needs. `every_form_error_is_whole` draws each one.
pub fn form_refusals(kind: FormKind) -> Vec<String> {
    let wide: String = std::iter::once('-')
        .chain(std::iter::repeat_n('中', FORM_TEXT_CAP - 1))
        .collect();
    let spaced = format!("a b{}", "c".repeat(FORM_TEXT_CAP - 3));
    let hosts: Vec<String> = ["", "-c", &spaced, &wide, "中 文"]
        .iter()
        .filter_map(|h| crate::network::probe::validate_target(h).err())
        .collect();
    match kind {
        FormKind::Ping => hosts,
        FormKind::LatencyRun => {
            let mut out = hosts;
            out.extend(
                [
                    "every stored target is running or selected; cancel a run with x first",
                    "a speed test is running; start the run after it",
                    "a preview or a replay never starts a measurement",
                    "Two probe slots stay free for manual runs and p",
                    "All probe slots busy",
                ]
                .map(String::from),
            );
            out.push(format!(
                "At most {} continuous streams",
                crate::network::engine::MAX_CONTINUOUS
            ));
            out
        }
        FormKind::Reboot => vec![
            format!("restart not sent: {}", crate::worker::WRITES_OFF),
            reboot_refusal(),
        ],
        FormKind::RouterDns => {
            let long = "1".repeat(FORM_TEXT_CAP);
            [
                format!("{long},192.0.2.7"),
                format!("192.0.2.1,{long}"),
                ",".into(),
                format!("192.0.2.1,{long},x"),
            ]
            .iter()
            .filter_map(|raw| crate::write::parse_dns_pair(raw).err())
            .map(|e| dns_field_refusal(&e))
            .collect()
        }
        FormKind::DnsName => {
            let long = "a".repeat(PICK_TEXT_CAP);
            let mut out: Vec<String> = ["192.0.2.1", &long, "a..b"]
                .iter()
                .filter_map(|n| crate::network::dns::check_test_name(n).err())
                .collect();
            out.extend(
                [
                    "a preview or replay never measures DNS",
                    "a speed test is running: measure DNS after it",
                    "a DNS measurement is already running",
                    "the stopped measurement is still ending: try again",
                ]
                .map(String::from),
            );
            out
        }
    }
}

/// The run form's Start (`start`) or Select only: the host stored with the
/// chosen protocol alone, the mode as `m` sets it, then the start as Enter.
/// Every refusal is read before anything changes, so a refused form leaves
/// the stored streams, the selection and the mode as they were. Success
/// closes the form.
pub fn latency_run(a: &mut App, start: bool) -> Result<(), (usize, String)> {
    use crate::network::ProbeKind;
    let Some(f) = a.form.as_ref() else {
        return Ok(());
    };
    let host = f.text(RUN_HOST).unwrap_or_default().trim().to_string();
    let kind = if f.chosen(RUN_PROTOCOL) == Some(1) {
        ProbeKind::Tcp
    } else {
        ProbeKind::Icmp
    };
    let mode = RUN_MODES[f.chosen(RUN_MODE).unwrap_or(0).min(RUN_MODES.len() - 1)];
    crate::network::probe::validate_target(&host).map_err(|e| (RUN_HOST, e))?;
    a.net.replaced_by(&host, kind).map_err(|e| (RUN_HOST, e))?;
    if start {
        if let Some(why) = run_refusal(a) {
            return Err((RUN_MODE, why.into()));
        }
        let key = crate::network::view::NetworkView::host_key(host.clone(), kind);
        if let Some(why) = a.net.start_refusal(&key, mode) {
            return Err((RUN_MODE, why));
        }
    }
    a.net.target_as(&host, kind).map_err(|e| (RUN_HOST, e))?;
    while a.net.mode != mode {
        a.net.cycle_mode();
    }
    if start {
        a.net.start();
        let key = a.net.key().cloned();
        let running = key.is_some_and(|k| a.net.active().any(|(_, r, _, _)| *r == k));
        if !running {
            return Err((RUN_MODE, a.net.status.clone()));
        }
    }
    a.form = None;
    Ok(())
}

/// What a choice window picks: every value a key steps through.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChoiceKind {
    /// The time window `w` steps through on the reader pages.
    Window,
    /// The mode of the next run, `m` on Latency.
    Mode,
    /// The colour theme, `t` in the settings.
    Theme,
    /// The client order, `s` on Dashboard and Clients.
    Sort,
    /// The clients the Dashboard table shows, `f` there.
    DashShown,
    /// The rows the Clients list shows, `f` there.
    ClientsShown,
    /// The lane in focus on Correlation, `m` there.
    Lane,
    /// The events Correlation lists, `f` there.
    CorrFilter,
    /// The Topology view, `z`.
    View,
    /// The destination PATH traces, `n` there: the stored targets of the
    /// selected one's protocol.
    PathTarget,
    /// The network mode of the next band write, `m` on Bands.
    BandMode,
    /// The NR option of the next band write, `o` on Bands.
    NrOption,
    /// A saved merge preset to load into the ticks, `n` on Bands.
    Preset,
}

/// A choice window while it is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChoiceState {
    pub kind: ChoiceKind,
    /// The selected value, counted over [`choice_values`].
    pub sel: usize,
}

impl ChoiceKind {
    pub fn title(self) -> &'static str {
        match self {
            ChoiceKind::Window => "Time window",
            ChoiceKind::Mode => "Mode of the next run",
            ChoiceKind::Theme => "Theme",
            ChoiceKind::Sort => "Sort the clients",
            ChoiceKind::DashShown | ChoiceKind::ClientsShown => "Clients shown",
            ChoiceKind::Lane => "Lane in focus",
            ChoiceKind::CorrFilter => "Events shown",
            ChoiceKind::View => "Topology view",
            ChoiceKind::PathTarget => "Destination",
            ChoiceKind::BandMode => "Network mode of the next apply",
            ChoiceKind::NrOption => "NR option of the next apply",
            ChoiceKind::Preset => "Preset to load",
        }
    }

    /// The key that steps through the values, once per value.
    pub fn key(self) -> char {
        match self {
            ChoiceKind::Window => 'w',
            ChoiceKind::Mode => 'm',
            ChoiceKind::Theme => 't',
            ChoiceKind::Sort => 's',
            ChoiceKind::DashShown | ChoiceKind::ClientsShown | ChoiceKind::CorrFilter => 'f',
            ChoiceKind::Lane | ChoiceKind::BandMode => 'm',
            ChoiceKind::View => 'z',
            ChoiceKind::PathTarget | ChoiceKind::Preset => 'n',
            ChoiceKind::NrOption => 'o',
        }
    }
}

/// The values of `kind` in the order its key steps through them, and the
/// one in force.
pub fn choice_values(a: &App, kind: ChoiceKind) -> (Vec<String>, usize) {
    match kind {
        ChoiceKind::Window => {
            let now = a.net.seconds();
            let all = crate::network::view::WINDOWS;
            (
                all.iter()
                    .map(|s| crate::antenna::window_label(*s))
                    .collect(),
                all.iter().position(|s| *s == now).unwrap_or(0),
            )
        }
        ChoiceKind::Mode => (
            RUN_MODES.iter().map(|m| m.label().to_string()).collect(),
            RUN_MODES.iter().position(|m| *m == a.net.mode).unwrap_or(0),
        ),
        ChoiceKind::Theme => {
            let names = crate::theme::names();
            (
                names.iter().map(|n| n.to_string()).collect(),
                names.iter().position(|n| *n == a.theme.id).unwrap_or(0),
            )
        }
        ChoiceKind::Sort => cycle(
            crate::app::SortKey::Name,
            a.client_sort,
            |k| k.next(),
            |k| k.name(),
        ),
        ChoiceKind::DashShown => cycle(
            crate::app::DashFilter::All,
            a.dash_filter,
            |k| k.next(),
            |k| k.name(),
        ),
        ChoiceKind::ClientsShown => cycle(
            crate::app::ClientFilter::All,
            a.client_filter,
            |k| k.next(),
            |k| k.name(),
        ),
        ChoiceKind::Lane => (
            crate::ui::network::LANES
                .iter()
                .map(|l| l.0.to_string())
                .collect(),
            a.net.metric,
        ),
        ChoiceKind::CorrFilter => {
            use crate::network::view::EventFilter as F;
            (
                F::ALL
                    .iter()
                    .map(|f| filter_label(*f).to_string())
                    .collect(),
                F::ALL.iter().position(|f| *f == a.net.filter).unwrap_or(0),
            )
        }
        ChoiceKind::View => {
            use crate::network::view::TopoView as T;
            (
                T::ALL.iter().map(|v| v.label().to_string()).collect(),
                T::ALL
                    .iter()
                    .position(|v| *v == a.net.topo.view)
                    .unwrap_or(0),
            )
        }
        ChoiceKind::PathTarget => {
            let all = path_targets(a);
            let now = all.iter().position(|(_, sel)| *sel).unwrap_or(0);
            (all.into_iter().map(|(host, _)| host).collect(), now)
        }
        // The codes in the order cycle_mode and cycle_option step through.
        ChoiceKind::BandMode => codes(&["00", "03", "08"], &a.band_mode, |c| {
            crate::router::bands::mode_name(c).to_string()
        }),
        ChoiceKind::NrOption => codes(&["0", "1", "2"], &a.band_option, |c| {
            crate::router::bands::option_name(c)
        }),
        ChoiceKind::Preset => (
            a.band_presets
                .iter()
                .map(|p| {
                    let bands: Vec<String> = p.bands.iter().map(|b| format!("B{b}")).collect();
                    format!("{} · {}", p.name, bands.join(" "))
                })
                .collect(),
            a.preset_cursor.unwrap_or(0),
        ),
    }
}

/// Codes named by `name`, and where `now` stands among them.
fn codes(all: &[&str], now: &str, name: impl Fn(&str) -> String) -> (Vec<String>, usize) {
    (
        all.iter().map(|c| name(c)).collect(),
        all.iter().position(|c| *c == now).unwrap_or(0),
    )
}

/// The values a key steps through from `first`, and where `now` stands.
fn cycle<T: Copy + PartialEq>(
    first: T,
    now: T,
    next: impl Fn(T) -> T,
    name: impl Fn(T) -> &'static str,
) -> (Vec<String>, usize) {
    let mut all = vec![first];
    while let Some(n) = Some(next(*all.last().unwrap_or(&first))).filter(|n| *n != first) {
        all.push(n);
    }
    let at = all.iter().position(|v| *v == now).unwrap_or(0);
    (all.into_iter().map(|v| name(v).to_string()).collect(), at)
}

/// The stored targets PATH's `n` steps through: those of the selected
/// target's protocol, in store order, with the selected one marked.
pub fn path_targets(a: &App) -> Vec<(String, bool)> {
    let Some(kind) = a.net.key().map(|k| k.kind) else {
        return Vec::new();
    };
    a.net
        .streams()
        .into_iter()
        .filter(|(k, _, _)| k.kind == kind)
        .map(|(k, _, sel)| (k.target.host.clone(), sel))
        .collect()
}

/// The Correlation event filter in words.
pub fn filter_label(f: crate::network::view::EventFilter) -> &'static str {
    use crate::network::view::EventFilter as F;
    match f {
        F::All => "all",
        F::Radio => "radio",
        F::Measurement => "measurement",
        F::SpeedTest => "speed test",
        F::InferredOnly => "inferred only",
    }
}

/// What value `i` of `kind` does, for the line under the values.
pub fn choice_about(kind: ChoiceKind, i: usize) -> String {
    match kind {
        ChoiceKind::Window => {
            let s = crate::network::view::WINDOWS[i.min(crate::network::view::WINDOWS.len() - 1)];
            format!(
                "the plots and figures cover the last {}",
                crate::antenna::window_label(s)
            )
        }
        ChoiceKind::Mode => mode_about(RUN_MODES[i.min(RUN_MODES.len() - 1)]),
        ChoiceKind::Theme => match crate::theme::names().get(i) {
            Some(&"terminal") => "the terminal's own colours; Save in the settings keeps it",
            Some(&"auto") => {
                "the desktop's palette, else the terminal's; Save in the settings keeps it"
            }
            _ => "a palette of its own; Save in the settings keeps it",
        }
        .into(),
        ChoiceKind::Sort => format!(
            "the client rows in order of {}",
            ["name", "IP address", "Wi-Fi band", "connected time"][i.min(3)]
        ),
        ChoiceKind::DashShown => [
            "every client",
            "clients on 5 GHz Wi-Fi",
            "clients on 2.4 GHz Wi-Fi",
        ][i.min(2)]
        .into(),
        ChoiceKind::ClientsShown => [
            "every row",
            "Wi-Fi clients",
            "cable (LAN) clients",
            "clients on 5 GHz Wi-Fi",
            "clients on 2.4 GHz Wi-Fi",
        ][i.min(4)]
        .into(),
        ChoiceKind::Lane => {
            let l = crate::ui::network::LANES[i.min(crate::ui::network::LANES.len() - 1)];
            format!("{} in focus, in {}", l.0, l.1)
        }
        ChoiceKind::CorrFilter => [
            "every event in the window",
            "radio events only",
            "host measurement outcomes only",
            "speed-test phases only",
            "inferred events only",
        ][i.min(4)]
        .into(),
        ChoiceKind::View => [
            "the evidence tree",
            "this host's interfaces",
            "what is known between this host and the selected target",
        ][i.min(2)]
        .into(),
        ChoiceKind::PathTarget => "the destination PATH traces, of the same protocol".into(),
        ChoiceKind::BandMode => "the draft only: a sends it, after the review and y".into(),
        ChoiceKind::NrOption => "sent with 5G NR only".into(),
        ChoiceKind::Preset => "loads its bands into the ticks: a sends them, after y".into(),
    }
}

/// What a run of `mode` does, from the engine's constants.
pub fn mode_about(mode: crate::network::engine::MeasureMode) -> String {
    use crate::network::engine::{
        MeasureMode, ATTEMPTS, MAX_CONTINUOUS, PERIODIC_ATTEMPTS, PERIODIC_SECS,
    };
    match mode {
        MeasureMode::Manual => format!("one run of {ATTEMPTS} attempts, then it stops"),
        MeasureMode::Periodic => format!(
            "an attempt every {} min, {PERIODIC_ATTEMPTS} times; x stops it",
            PERIODIC_SECS / 60
        ),
        MeasureMode::Continuous => {
            format!("an attempt a second until x, {MAX_CONTINUOUS} at most")
        }
    }
}

/// A key in the open choice window. Enter closes it and returns the key to
/// press and how many times, so the value is reached as its own key
/// reaches it; Esc closes with no trace.
pub fn choice_key(a: &mut App, code: ratatui::crossterm::event::KeyCode) -> Option<(char, usize)> {
    use ratatui::crossterm::event::KeyCode as K;
    let c = a.choice?;
    let (values, now) = choice_values(a, c.kind);
    let last = values.len().saturating_sub(1);
    let ch = a.choice.as_mut()?;
    match code {
        K::Esc => a.choice = None,
        K::Up | K::Char('k') => ch.sel = ch.sel.saturating_sub(1),
        K::Down | K::Char('j') => ch.sel = (ch.sel + 1).min(last),
        K::Enter => {
            a.choice = None;
            let n = values.len().max(1);
            let presses = (c.sel + n - now) % n;
            // A preset is loaded by the press that reaches it, so the one in
            // force takes a whole round to load again, and none loaded yet
            // takes one press more.
            let presses = match (c.kind, a.preset_cursor) {
                (ChoiceKind::Preset, None) => c.sel + 1,
                (ChoiceKind::Preset, Some(_)) if presses == 0 => n,
                _ => presses,
            };
            return (presses > 0).then_some((c.kind.key(), presses));
        }
        _ => {}
    }
    None
}

/// The value a menu command shows: the state its key changes, where the
/// code holds one. A command with no such state shows none.
pub fn menu_value(a: &App, e: &crate::keys::KeyEntry) -> Option<String> {
    use crate::network::view::NetworkPage as P;
    let page = (a.tab == Tab::Network && !a.net.classic)
        .then(|| a.net.page_kind())
        .flatten();
    let reader = matches!(page, Some(P::Latency | P::Correlation | P::Diagnostics));
    Some(match (a.tab, page, e.keys) {
        (Tab::Network, _, "w") if reader => crate::antenna::window_label(a.net.seconds()),
        (Tab::Network, _, "n") if reader => a.net.key()?.target.host.clone(),
        (Tab::Network, _, "o") if reader => protocol(a.net.key()?.kind).to_string(),
        (Tab::Network, Some(P::Latency), "m") => a.net.mode.label().to_string(),
        (Tab::Network, Some(P::Latency), "f") => {
            if a.net.full_range { "full" } else { "robust" }.to_string()
        }
        (Tab::Network, Some(P::Correlation), "m") => {
            crate::ui::network::LANES.get(a.net.metric)?.0.to_string()
        }
        (Tab::Network, Some(P::Correlation), "f") => filter_label(a.net.filter).to_string(),
        (Tab::Network, Some(P::Topology), "z") => a.net.topo.view.label().to_string(),
        (Tab::Network, Some(P::Topology), "n") => a.net.key()?.target.host.clone(),
        (Tab::Network, Some(P::Topology), "b") => {
            if a.net.topo.legend { "shown" } else { "hidden" }.to_string()
        }
        (Tab::Align, _, "h") => if a.align_scale_absolute {
            "the whole SINR range"
        } else {
            "the window's own reads"
        }
        .to_string(),
        // `a` marks the page in view; n and p move between pages.
        (Tab::Sms, _, "a") => format!("page {}", a.sms.page_or_one()),
        (Tab::Sms, _, "space") => format!("{} marked", a.sms.selected.len()),
        (Tab::Bands, _, "m") => crate::router::bands::mode_name(&a.band_mode).to_string(),
        (Tab::Bands, _, "o") => crate::router::bands::option_name(&a.band_option),
        (Tab::Bands, _, "n") => a.band_presets.get(a.preset_cursor?)?.name.clone(),
        (Tab::Network, Some(P::Diagnostics), "a") => if a.net.attempts_view {
            "attempts"
        } else {
            "activity"
        }
        .to_string(),
        (Tab::Dashboard | Tab::Clients, _, "s") => a.client_sort.name().to_string(),
        (Tab::Dashboard, _, "f") => a.dash_filter.name().to_string(),
        (Tab::Clients, _, "f") => a.client_filter.name().to_string(),
        (Tab::Dns, _, "m" | "n") => a.dns.name.clone(),
        _ => return None,
    })
}

/// The window Enter on a menu command opens instead of pressing its key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Opens {
    Choice(ChoiceKind),
    Form(FormKind),
}

/// The window Enter on a menu command opens instead of pressing its key;
/// the key itself keeps its effect, in the menu and outside it.
pub fn opens_window(a: &App, e: &crate::keys::KeyEntry) -> Option<Opens> {
    use crate::network::view::NetworkPage as P;
    if a.tab == Tab::Dns && matches!(e.keys, "m" | "n") {
        return Some(Opens::Form(FormKind::DnsName));
    }
    match (a.tab, e.keys) {
        (Tab::Bands, "m") => return Some(Opens::Choice(ChoiceKind::BandMode)),
        (Tab::Bands, "o") => return Some(Opens::Choice(ChoiceKind::NrOption)),
        (Tab::Bands, "n") if !a.band_presets.is_empty() => {
            return Some(Opens::Choice(ChoiceKind::Preset))
        }
        (Tab::Dashboard | Tab::Clients, "s") => return Some(Opens::Choice(ChoiceKind::Sort)),
        (Tab::Dashboard, "f") => return Some(Opens::Choice(ChoiceKind::DashShown)),
        (Tab::Clients, "f") => return Some(Opens::Choice(ChoiceKind::ClientsShown)),
        _ => {}
    }
    if a.tab != Tab::Network || a.net.classic {
        return None;
    }
    match (a.net.page_kind()?, e.keys) {
        (P::Latency | P::Correlation | P::Diagnostics, "w") => {
            Some(Opens::Choice(ChoiceKind::Window))
        }
        (P::Latency, "m") => Some(Opens::Choice(ChoiceKind::Mode)),
        (P::Correlation, "m") => Some(Opens::Choice(ChoiceKind::Lane)),
        (P::Correlation, "f") => Some(Opens::Choice(ChoiceKind::CorrFilter)),
        (P::Topology, "z") => Some(Opens::Choice(ChoiceKind::View)),
        // One destination of the protocol: nothing to choose, the key steps.
        (P::Topology, "n") if path_targets(a).len() > 1 => {
            Some(Opens::Choice(ChoiceKind::PathTarget))
        }
        _ => None,
    }
}

/// A list the menu opens: each is the whole of a panel that shows a part.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListKind {
    /// Traffic's LEDGER: every day the usage ledger keeps.
    Ledger,
    /// Dashboard's EVENTS / ERRORS: this session's log, or the saved one.
    Events,
    /// Clients' KNOWN, NOT CONNECTED: every device the router remembers.
    Known,
    /// The Network pages' TARGETS: every stream the session stores, to
    /// select or start one, or to open the run form for a new host.
    ProbeTargets,
    /// Traffic's GAPS: every stretch the ledger kept with no read.
    Gaps,
    /// Speed & Quality: every saved test; Enter selects one on the page.
    SpeedTests,
    /// Diagnostics' ACTIVITY: every event the page keeps.
    Activity,
    /// Clients' ACTIVITY: every client event of this run.
    ClientActivity,
}

impl ListKind {
    /// The lists of the view on screen, in the order the menu lists them.
    pub fn on(a: &App) -> Vec<ListKind> {
        use crate::network::view::NetworkPage as P;
        match a.tab {
            Tab::Traffic => vec![ListKind::Ledger, ListKind::Gaps],
            Tab::Dashboard | Tab::Device => vec![ListKind::Events],
            Tab::Clients => vec![ListKind::Known, ListKind::ClientActivity],
            Tab::Network if !a.net.classic => match a.net.page_kind() {
                Some(P::Latency | P::Correlation) => vec![ListKind::ProbeTargets],
                Some(P::Diagnostics) => vec![ListKind::ProbeTargets, ListKind::Activity],
                Some(P::Speed) => vec![ListKind::SpeedTests],
                _ => Vec::new(),
            },
            _ => Vec::new(),
        }
    }

    /// The panel's name, which the window and the menu row carry too.
    pub fn title(self) -> &'static str {
        match self {
            ListKind::Ledger => "LEDGER",
            ListKind::Events => "EVENTS / ERRORS",
            ListKind::Known => "KNOWN, NOT CONNECTED",
            ListKind::ProbeTargets => "TARGETS",
            ListKind::Gaps => "GAPS",
            ListKind::SpeedTests => "SPEED",
            ListKind::Activity => "ACTIVITY",
            ListKind::ClientActivity => "ACTIVITY · this run",
        }
    }

    /// What the whole list holds, for the menu row.
    pub fn about(self) -> &'static str {
        match self {
            ListKind::Ledger => "every day kept",
            ListKind::Events => "this session and the saved log",
            ListKind::Known => "every known device",
            ListKind::ProbeTargets => "select, start or add a host",
            ListKind::Gaps => "every gap the ledger keeps",
            ListKind::SpeedTests => "every saved test; Enter selects it",
            ListKind::Activity => "every event the page keeps",
            ListKind::ClientActivity => "every client event of this run",
        }
    }
}

/// The rows each panel drew on the last frame. Reset at the start of every
/// draw and set by the panels, so the menu's `shown of saved` is what the
/// reader just saw; a panel not drawn leaves `None`.
#[derive(Debug, Default)]
pub struct PanelCounts {
    ledger: Cell<Option<usize>>,
    events: Cell<Option<usize>>,
    known: Cell<Option<usize>>,
}

impl PanelCounts {
    /// The cell of a list a panel shows part of; none for a list no panel
    /// draws.
    fn cell(&self, k: ListKind) -> Option<&Cell<Option<usize>>> {
        match k {
            ListKind::Ledger => Some(&self.ledger),
            ListKind::Events => Some(&self.events),
            ListKind::Known => Some(&self.known),
            _ => None,
        }
    }
    pub fn reset(&self) {
        for k in [ListKind::Ledger, ListKind::Events, ListKind::Known] {
            if let Some(c) = self.cell(k) {
                c.set(None);
            }
        }
    }
    pub fn set(&self, k: ListKind, n: usize) {
        if let Some(c) = self.cell(k) {
            c.set(Some(n));
        }
    }
    pub fn get(&self, k: ListKind) -> Option<usize> {
        self.cell(k).and_then(Cell::get)
    }
}

/// Where the event list reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventSource {
    /// This session's log, newest first.
    Session,
    /// The saved event log on this machine, read when chosen.
    Saved,
}

/// The saved event log as read: newest first, each row laid out once with
/// its kind for the filter, the rows that would not parse counted, and the
/// time the read took.
#[derive(Clone, Debug, PartialEq)]
pub struct SavedLog {
    pub rows: Vec<(Option<EventKind>, ListRow)>,
    pub damaged: usize,
    pub warn: Option<String>,
    pub read_ms: f64,
}

/// Read the saved log at `path` without writing to it.
pub fn read_saved(path: &Path) -> SavedLog {
    let started = std::time::Instant::now();
    let loaded = crate::events::load(path);
    let rows = loaded
        .rows
        .iter()
        .rev()
        .enumerate()
        .map(|(i, e)| {
            let (kind, mut row) = saved_row(e);
            row.key = Some(RowKey::Id(i.to_string()));
            (kind, row)
        })
        .collect();
    SavedLog {
        rows,
        damaged: loaded.damaged,
        warn: loaded.warn,
        read_ms: started.elapsed().as_secs_f64() * 1000.0,
    }
}

/// What a row is, apart from where it stands: a session entry by its
/// sequence number, a device by its MAC (else its IP and name), a ledger
/// day or a saved row by its own number.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowKey {
    Seq(u64),
    Id(String),
}

/// An open list.
#[derive(Clone, Debug, PartialEq)]
pub struct ListState {
    pub kind: ListKind,
    /// The selected row among the rows in view, when no pin places it.
    pub sel: usize,
    /// The row the selection stands on, so a row that arrives or leaves
    /// above it does not move it to another.
    pub pin: Option<RowKey>,
    /// The row at the top of the window, so the window holds still when
    /// rows arrive above it. Set by the draw.
    pub top: RefCell<Option<RowKey>>,
    /// The first line of the full text in view.
    pub full_top: usize,
    /// The lines the full text takes at the window's width. Set by the draw.
    pub full_lines: Cell<usize>,
    /// The ledger: the month in view, counted back from the newest.
    pub month: usize,
    pub source: EventSource,
    /// The filter in view, an index into [`filters`].
    pub filter: usize,
    /// The search kept with Enter; empty when none.
    pub query: String,
    /// The selected event's whole text is on screen.
    pub full: bool,
    /// The saved log, once it is chosen.
    pub saved: Option<SavedLog>,
}

impl ListState {
    pub fn new(kind: ListKind) -> Self {
        ListState {
            kind,
            sel: 0,
            pin: None,
            top: RefCell::new(None),
            full_top: 0,
            full_lines: Cell::new(0),
            month: 0,
            source: EventSource::Session,
            filter: 0,
            query: String::new(),
            full: false,
            saved: None,
        }
    }
}

/// One row of a list: its cells as drawn, the text a search and Enter read,
/// and what it carries for its keys.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ListRow {
    pub cells: Vec<String>,
    pub text: String,
    pub level: Option<LogLevel>,
    /// The MAC `c` copies.
    pub copy: Option<String>,
    pub key: Option<RowKey>,
}

/// What a key in a list asks the caller to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ListAction {
    /// Copy this text through the clipboard path of the Clients tab.
    Copy(String),
}

/// The filters of the event list's source: the session log knows only its
/// levels; the saved log has its kinds.
pub fn filters(source: EventSource) -> Vec<&'static str> {
    match source {
        EventSource::Session => vec!["all", "errors", "warnings"],
        EventSource::Saved => std::iter::once("all")
            .chain(EventKind::EVERY.iter().map(|k| k.as_str()))
            .collect(),
    }
}

/// Today for the ledger: the day of the last snapshot, else of the ledger's
/// last read.
fn ledger_today(a: &App) -> i64 {
    let now = a.snap.as_ref().map_or(a.usage.last_at, |s| s.generated_at);
    crate::usage::local_day(now).num
}

/// Every day the ledger holds, newest first, grouped by month.
pub(crate) fn ledger_months(a: &App) -> Vec<((i64, u32), Vec<LedgerDay>)> {
    let mut out: Vec<((i64, u32), Vec<LedgerDay>)> = Vec::new();
    for d in ledger_days(&a.usage, ledger_today(a), None) {
        let (y, m, _) = crate::usage::civil_from_days(d.day);
        match out.last_mut() {
            Some((ym, days)) if *ym == (y, m) => days.push(d),
            _ => out.push(((y, m), vec![d])),
        }
    }
    out
}

/// The days the ledger viewer lists over all its months.
pub fn ledger_len(a: &App) -> usize {
    ledger_days(&a.usage, ledger_today(a), None).len()
}

/// The rows a list holds before a search or a filter narrows them.
pub fn list_len(a: &App, kind: ListKind) -> usize {
    match kind {
        ListKind::Ledger => ledger_len(a),
        ListKind::Events => a.event_log.len(),
        ListKind::Known => crate::ui::hosts_view::known_hosts(a).len(),
        ListKind::ProbeTargets => a.net.streams().len(),
        ListKind::Gaps => a.usage.gaps.len(),
        ListKind::SpeedTests => a.history.len(),
        ListKind::Activity => a.net.events.len(),
        ListKind::ClientActivity => a.client_events.len(),
    }
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// `Oct 2026`.
pub fn month_name((y, m): (i64, u32)) -> String {
    format!("{} {y}", MONTHS[(m as usize).clamp(1, 12) - 1])
}

/// The weekday of a day number (day 0, 1970-01-01, was a Thursday).
fn weekday(day: i64) -> &'static str {
    ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"][day.rem_euclid(7) as usize]
}

/// The search in force: the field's text while it is typed, else the kept one.
pub fn query(a: &App) -> String {
    match &a.input {
        Some(i) if i.kind == crate::app::InputKind::ListSearch => i.value.clone(),
        _ => a.list.as_ref().map(|l| l.query.clone()).unwrap_or_default(),
    }
}

/// The key of the TARGETS row that opens the run form.
const NEW_HOST: &str = "+ new host";

/// TARGETS: a row per stored stream with the median of its last run, then
/// the row that opens the run form, which a replay does not list.
fn target_rows(a: &App) -> Vec<ListRow> {
    let mut rows: Vec<ListRow> = a
        .net
        .streams()
        .into_iter()
        .map(|(k, samples, _)| {
            let median = last_run_median(k.kind, samples)
                .map_or_else(|| "not measured".to_string(), |ms| format!("{ms:.0} ms"));
            let id = target_id(k);
            ListRow {
                cells: vec![k.target.host.clone(), protocol(k.kind).into(), median],
                text: id.clone(),
                key: Some(RowKey::Id(id)),
                ..ListRow::default()
            }
        })
        .collect();
    if a.net.replay.is_none() {
        rows.push(ListRow {
            cells: vec![NEW_HOST.into(), String::new(), String::new()],
            text: NEW_HOST.into(),
            key: Some(RowKey::Id(NEW_HOST.into())),
            ..ListRow::default()
        });
    }
    rows
}

/// A probe kind as the windows name it.
pub fn protocol(kind: crate::network::ProbeKind) -> &'static str {
    match kind {
        crate::network::ProbeKind::Icmp => "ICMP",
        crate::network::ProbeKind::Tcp => "TCP 443",
    }
}

/// What a TARGETS row stands for, apart from where it stands.
pub fn target_id(k: &crate::network::stats::WindowKey) -> String {
    format!("{} {}", protocol(k.kind), k.target.host)
}

/// The median reply of a stream's newest run, when it has one.
fn last_run_median(
    kind: crate::network::ProbeKind,
    samples: &[crate::network::NetworkSample],
) -> Option<f64> {
    let last = samples.iter().map(|s| s.run).max()?;
    let run: Vec<_> = samples.iter().filter(|s| s.run == last).cloned().collect();
    crate::network::stats::LatencyStats::of(kind, &run).p50_ms
}

/// The rows of the open list in view: the month, the source and filter, and
/// the search applied.
pub fn list_rows(a: &App) -> Vec<ListRow> {
    let Some(l) = &a.list else {
        return Vec::new();
    };
    let rows = match l.kind {
        ListKind::Ledger => ledger_months(a)
            .into_iter()
            .nth(l.month)
            .map(|(_, days)| days.iter().map(ledger_row).collect())
            .unwrap_or_default(),
        ListKind::Events => match l.source {
            EventSource::Session => session_rows(a, l.filter),
            EventSource::Saved => l
                .saved
                .as_ref()
                .map(|s| saved_rows(s, l.filter))
                .unwrap_or_default(),
        },
        ListKind::ProbeTargets => target_rows(a),
        ListKind::Gaps => gap_list_rows(a),
        ListKind::SpeedTests => speed_list_rows(a),
        ListKind::Activity => keyed(a.net.events.iter().rev().map(|e| vec![e.clone()])),
        ListKind::ClientActivity => keyed(a.client_events.iter().map(|e| {
            let (_, _, _, hh, mm, ss) = crate::signal_history::local_parts(e.at);
            vec![
                format!("{hh:02}:{mm:02}:{ss:02}"),
                e.kind.to_string(),
                e.text.clone(),
            ]
        })),
        ListKind::Known => {
            // The router's list may repeat a device or send rows with no
            // MAC, IP or name, so a repeated id takes its occurrence number
            // and every row stays one the selection can stand on.
            let mut seen: std::collections::HashMap<String, usize> =
                std::collections::HashMap::new();
            crate::ui::hosts_view::known_hosts(a)
                .into_iter()
                .map(|k| {
                    let name = k.name.clone().unwrap_or_else(|| "(unnamed)".into());
                    let ip = k.ip.clone().unwrap_or_else(|| "-".into());
                    let mac = k.mac.clone().unwrap_or_else(|| "-".into());
                    let mut key = match &k.mac {
                        Some(m) => format!("mac {}", m.to_lowercase()),
                        None => format!("ip {ip} name {name}"),
                    };
                    let n = seen.entry(key.clone()).or_insert(0);
                    *n += 1;
                    if *n > 1 {
                        key += &format!(" #{n}");
                    }
                    ListRow {
                        text: format!("{name} {ip} {mac}"),
                        copy: k.mac.clone(),
                        cells: vec![name, ip, mac],
                        key: Some(RowKey::Id(key)),
                        ..ListRow::default()
                    }
                })
                .collect()
        }
    };
    let q = query(a).to_lowercase();
    if q.is_empty() {
        return rows;
    }
    rows.into_iter()
        .filter(|r| r.text.to_lowercase().contains(&q))
        .collect()
}

/// Rows of cells, newest first, each keyed by its text and how often that
/// text came before it, so a row that arrives above moves no selection.
fn keyed(rows: impl Iterator<Item = Vec<String>>) -> Vec<ListRow> {
    let mut seen: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let rows: Vec<Vec<String>> = rows.collect();
    let mut out: Vec<ListRow> = rows
        .into_iter()
        .rev()
        .map(|cells| {
            let text = cells.join(" ");
            let n = seen.entry(text.clone()).or_insert(0);
            *n += 1;
            ListRow {
                key: Some(RowKey::Id(format!("{text} #{n}"))),
                text,
                cells,
                ..ListRow::default()
            }
        })
        .collect();
    out.reverse();
    out
}

/// GAPS, newest first: when the reads stopped, when they came back, and
/// how long the ledger went without one.
fn gap_list_rows(a: &App) -> Vec<ListRow> {
    use crate::signal_history::local_stamp;
    a.usage
        .gaps
        .iter()
        .rev()
        .map(|g| {
            let cells = vec![
                local_stamp(g.from),
                local_stamp(g.to),
                crate::usage::span(g.to.saturating_sub(g.from)),
            ];
            ListRow {
                text: cells.join(" "),
                cells,
                key: Some(RowKey::Id(g.from.to_string())),
                ..ListRow::default()
            }
        })
        .collect()
}

/// SPEED, newest first as the page holds them: a rate the run never
/// measured reads `-`, never 0, and a run that stopped early says partial.
fn speed_list_rows(a: &App) -> Vec<ListRow> {
    use crate::ui::network::{mbps_label, upload};
    let len = a.history.len();
    a.history
        .iter()
        .enumerate()
        .map(|(i, e)| {
            let partial = e.status == crate::history::Status::Partial;
            let down = if e.bytes_down == 0 && (partial || e.download_bps == 0.) {
                "-".to_string()
            } else {
                mbps_label(Some(e.download_bps / 1e6))
            };
            let cells = vec![
                format!("#{}", len - i),
                crate::signal_history::local_stamp(e.started_unix),
                down,
                upload(e),
                e.status.label().to_string(),
            ];
            ListRow {
                text: cells.join(" "),
                cells,
                key: Some(RowKey::Id(e.started_unix.to_string())),
                ..ListRow::default()
            }
        })
        .collect()
}

fn ledger_row(d: &LedgerDay) -> ListRow {
    use crate::ui::widgets::bytes;
    let (_, m, dd) = crate::usage::civil_from_days(d.day);
    let (a, b, c) = match d.bytes {
        Some((dl, ul)) => (bytes(dl), bytes(ul), bytes(dl.saturating_add(ul))),
        None => ("-".into(), "-".into(), "-".into()),
    };
    let label = format!("{m:02}-{dd:02} {}", weekday(d.day));
    ListRow {
        text: format!("{label} {}", d.watched),
        cells: vec![label, a, b, c, d.watched.to_string()],
        key: Some(RowKey::Id(d.day.to_string())),
        ..ListRow::default()
    }
}

fn level_word(l: LogLevel) -> &'static str {
    match l {
        LogLevel::Error => "error",
        LogLevel::Warn => "warn",
        LogLevel::Info => "info",
    }
}

fn session_rows(a: &App, filter: usize) -> Vec<ListRow> {
    a.event_log
        .iter()
        .enumerate()
        .filter(|(_, e)| match filter {
            1 => e.level == LogLevel::Error,
            2 => e.level == LogLevel::Warn,
            _ => true,
        })
        .map(|(i, e)| ListRow {
            cells: vec![
                format!("{}s", e.at),
                level_word(e.level).into(),
                e.msg.clone(),
            ],
            text: e.msg.clone(),
            level: Some(e.level),
            key: Some(RowKey::Seq(a.event_seq.saturating_sub(1 + i as u64))),
            ..ListRow::default()
        })
        .collect()
}

fn saved_row(e: &ObsEvent) -> (Option<EventKind>, ListRow) {
    let mut text = format!("{} · {}", e.tier, e.outcome);
    if let Some(d) = &e.detail {
        text += &format!(" · {d}");
    }
    let row = ListRow {
        cells: vec![
            crate::signal_history::local_stamp(e.at_unix),
            e.kind.clone(),
            text.clone(),
        ],
        text,
        ..ListRow::default()
    };
    (e.event_kind(), row)
}

fn saved_rows(s: &SavedLog, filter: usize) -> Vec<ListRow> {
    let kind = filter
        .checked_sub(1)
        .and_then(|i| EventKind::EVERY.get(i).copied());
    s.rows
        .iter()
        .filter(|(k, _)| kind.is_none() || *k == kind)
        .map(|(_, r)| r.clone())
        .collect()
}

/// The selected row of `rows`. A pinned session entry is found by its
/// number, and when it has left the log the oldest row is the nearest; a
/// pinned device or day is found by what it is; otherwise the index held.
pub fn selected(l: &ListState, rows: &[ListRow]) -> usize {
    let last = rows.len().saturating_sub(1);
    match &l.pin {
        Some(RowKey::Seq(p)) => rows
            .iter()
            .position(|r| matches!(r.key, Some(RowKey::Seq(s)) if s <= *p))
            .unwrap_or(last),
        Some(pin) => position(rows, pin).unwrap_or(l.sel.min(last)),
        None => l.sel.min(last),
    }
}

/// Where the row `key` stands in `rows`.
pub fn position(rows: &[ListRow], key: &RowKey) -> Option<usize> {
    rows.iter().position(|r| r.key.as_ref() == Some(key))
}

/// Why the saved log could not be read: a read that failed leaves no row
/// and no damaged row, only its reason.
pub fn read_failed(s: &SavedLog) -> Option<&str> {
    if s.rows.is_empty() && s.damaged == 0 {
        s.warn.as_deref()
    } else {
        None
    }
}

/// Why the saved log is not read in this session, if it is not.
pub fn saved_off(a: &App) -> Option<&'static str> {
    if a.events_file.is_some() {
        None
    } else if a.net.replay.is_some() {
        Some("a replay does not read this machine's saved log")
    } else if a.net.preview {
        Some("a preview does not read this machine's saved log")
    } else {
        Some("no data directory: the saved log is off")
    }
}

/// The title of the open list: its name and the rows the source holds, or
/// the rows in view of them when a filter or a search narrows them.
pub fn list_title(a: &App) -> String {
    let Some(l) = &a.list else {
        return String::new();
    };
    let shown = list_rows(a).len();
    let total = match (l.kind, l.source) {
        (ListKind::Events, EventSource::Saved) => l.saved.as_ref().map_or(0, |s| s.rows.len()),
        (ListKind::Ledger, _) => ledger_months(a)
            .get(l.month)
            .map_or(0, |(_, days)| days.len()),
        (k, _) => list_len(a, k),
    };
    // A saved log that was not read has no count to give.
    let unread = (l.kind, l.source) == (ListKind::Events, EventSource::Saved)
        && (saved_off(a).is_some() || l.saved.as_ref().and_then(read_failed).is_some());
    if unread {
        return "EVENTS / ERRORS · saved log not read".to_string();
    }
    let narrowed = l.filter > 0 || !query(a).is_empty();
    let count = if narrowed {
        format!("{shown} of {total}")
    } else {
        total.to_string()
    };
    match (l.kind, l.source) {
        (ListKind::Ledger, _) => format!(
            "LEDGER · {count} days in the month · {} kept",
            ledger_len(a)
        ),
        (ListKind::Events, EventSource::Session) => {
            format!("EVENTS / ERRORS · {count} in this session")
        }
        (ListKind::Events, EventSource::Saved) => {
            format!("EVENTS / ERRORS · {count} in the saved log")
        }
        (ListKind::Known, _) => format!("KNOWN, NOT CONNECTED · {count}"),
        (ListKind::ProbeTargets, _) => format!(
            "TARGETS · {count} of {} kept",
            crate::network::store::STREAMS
        ),
        (ListKind::Gaps, _) => format!("GAPS · {count} kept · never filled"),
        (ListKind::SpeedTests, _) => format!("SPEED · {count} saved tests · newest first"),
        (ListKind::Activity, _) => format!("ACTIVITY · {count} · newest first"),
        (ListKind::ClientActivity, _) => format!("ACTIVITY · this run · {count}"),
    }
}

/// Hold the selection on the session entry it stands on, so an entry that
/// arrives above it does not move it.
pub fn repin(a: &mut App) {
    let rows = list_rows(a);
    if let Some(l) = a.list.as_mut() {
        if l.pin.is_none() {
            l.pin = rows.get(l.sel).and_then(|r| r.key.clone());
        }
    }
}

/// A key in the open list. `page` is the rows the window shows. Moves,
/// choices and closing happen here; a copy comes back for the caller.
pub fn list_key(
    a: &mut App,
    code: ratatui::crossterm::event::KeyCode,
    page: usize,
) -> Option<ListAction> {
    use ratatui::crossterm::event::KeyCode as K;
    let rows = list_rows(a);
    let months = match a.list.as_ref().map(|l| l.kind) {
        Some(ListKind::Ledger) => ledger_months(a).len(),
        _ => 0,
    };
    let events_file = a.events_file.clone();
    let l = a.list.as_mut()?;
    let at = selected(l, &rows);
    let go = |l: &mut ListState, to: usize| {
        let to = to.min(rows.len().saturating_sub(1));
        l.sel = to;
        l.pin = rows.get(to).and_then(|r| r.key.clone());
    };
    let fresh = |l: &mut ListState| {
        l.sel = 0;
        l.pin = None;
        l.top.replace(None);
    };
    // The full text scrolls within the lines the draw counted.
    let scroll = |l: &mut ListState, by: isize| {
        let last = l.full_lines.get().saturating_sub(page.max(1));
        l.full_top = l.full_top.saturating_add_signed(by).min(last);
    };
    let step = page.max(1) as isize;
    match code {
        K::Esc if l.full => l.full = false,
        K::Esc => a.list = None,
        K::Enter if l.full => l.full = false,
        K::Enter | K::Char(' ') if l.kind == ListKind::ProbeTargets => {
            let start = code == K::Enter && a.net.replay.is_none();
            if let Some(row) = rows.get(at) {
                pick_target(a, row, start);
            }
            return None;
        }
        K::Enter if l.kind == ListKind::SpeedTests => {
            let pick = rows.get(at).and_then(|r| r.key.clone());
            if let Some(i) = a
                .history
                .iter()
                .position(|e| pick == Some(RowKey::Id(e.started_unix.to_string())))
            {
                a.net.history_index = i;
                a.list = None;
            }
            return None;
        }
        K::Enter if l.kind == ListKind::Events && !rows.is_empty() => {
            l.full = true;
            l.full_top = 0;
        }
        K::Char('j') | K::Down if l.full => scroll(l, 1),
        K::Char('k') | K::Up if l.full => scroll(l, -1),
        K::PageDown if l.full => scroll(l, step),
        K::PageUp if l.full => scroll(l, -step),
        _ if l.full => {}
        K::Char('j') | K::Down => go(l, at + 1),
        K::Char('k') | K::Up => go(l, at.saturating_sub(1)),
        K::PageDown => go(l, at + page.max(1)),
        K::PageUp => go(l, at.saturating_sub(page.max(1))),
        K::Home => go(l, 0),
        K::End => go(l, usize::MAX),
        K::Right if l.kind == ListKind::Ledger => {
            if l.month + 1 < months {
                l.month += 1;
                fresh(l);
            }
        }
        K::Left if l.kind == ListKind::Ledger => {
            if l.month > 0 {
                l.month -= 1;
                fresh(l);
            }
        }
        K::Right if l.kind == ListKind::Events && l.source == EventSource::Session => {
            l.source = EventSource::Saved;
            l.filter = 0;
            fresh(l);
            if l.saved.is_none() {
                l.saved = events_file.as_deref().map(read_saved);
            }
        }
        K::Left if l.kind == ListKind::Events && l.source == EventSource::Saved => {
            l.source = EventSource::Session;
            l.filter = 0;
            fresh(l);
        }
        K::Char('f') if l.kind == ListKind::Events => {
            l.filter = (l.filter + 1) % filters(l.source).len();
            fresh(l);
        }
        K::Char('/') if l.kind != ListKind::Ledger => {
            a.open_input(crate::app::InputKind::ListSearch)
        }
        K::Char('c') if l.kind == ListKind::Known => {
            return rows
                .get(at)
                .and_then(|r| r.copy.clone())
                .map(ListAction::Copy);
        }
        _ => {}
    }
    repin(a);
    None
}

/// A TARGETS row chosen: the list closes, then the stream is selected and,
/// with `start`, started as Enter on the page starts it; the new-host row
/// opens the run form.
fn pick_target(a: &mut App, row: &ListRow, start: bool) {
    a.list = None;
    if row.text == NEW_HOST {
        a.open_form(FormKind::LatencyRun);
        return;
    }
    let Some(key) = a
        .net
        .streams()
        .into_iter()
        .map(|(k, _, _)| k.clone())
        .find(|k| row.key == Some(RowKey::Id(target_id(k))))
    else {
        return;
    };
    if start {
        if let Some(why) = run_refusal(a) {
            a.note(why);
            return;
        }
    }
    a.net.select_key(&key);
    if start {
        if a.net.preview {
            a.note("a preview never starts a measurement");
        }
        a.net.start();
    }
}

/// The month's line above its days, fitted to `width` cells: the month and,
/// when the ledger starts inside it, the day it starts on, so its total is
/// never read as a whole month's; then the total, the days read in full and
/// where the month stands among the others. A narrow line keeps the start
/// and shortens the total to its sum before it drops anything else.
pub(crate) fn month_line(
    month: (i64, u32),
    days: &[LedgerDay],
    first_kept: Option<i64>,
    place: (usize, usize),
    width: usize,
) -> String {
    use crate::ui::widgets::{bytes, width_of};
    let (mut dl, mut ul) = (0u64, 0u64);
    for d in days {
        if let Some((a, b)) = d.bytes {
            dl = dl.saturating_add(a);
            ul = ul.saturating_add(b);
        }
    }
    let mut name = month_name(month);
    if let Some(first) = first_kept {
        let (y, m, d) = crate::usage::civil_from_days(first);
        if (y, m) == month && d > 1 {
            name += &format!(" from {m:02}-{d:02}");
        }
    }
    let sum = bytes(dl.saturating_add(ul));
    let long = format!("↓ {} ↑ {} = {sum}", bytes(dl), bytes(ul));
    let total = if width_of(&format!("{name} · {long}")) <= width {
        long
    } else {
        format!("total {sum}")
    };
    let full = days.iter().filter(|d| d.watched == "full").count();
    let parts = [
        name,
        total,
        format!("{full} of {} days read in full", days.len()),
        format!("month {} of {}", place.0, place.1),
    ];
    let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
    crate::ui::dialog::fit_parts(&parts, width)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::View;
    use crate::model::KnownHost;
    use crate::theme::GraphStyle;
    use crate::usage::DayBucket;
    use ratatui::crossterm::event::KeyCode as K;

    fn app() -> App {
        let mut a = App::new(
            crate::theme::by_name("default"),
            GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        let snap = serde_json::from_str(include_str!("../fixtures/sample-snapshot.json"))
            .expect("the synthetic fixture parses");
        a.on_snapshot(snap, 0);
        a
    }

    fn today(a: &App) -> i64 {
        crate::usage::local_day(a.snap.as_ref().unwrap().generated_at).num
    }

    /// A ledger of `n` days back from today, every day a different size.
    fn with_days(a: &mut App, n: i64) {
        let t = today(a);
        a.usage.days = (0..n)
            .map(|i| DayBucket {
                day: t - n + 1 + i,
                dl: 1_000_000 + i as u64 * 7_919,
                ul: 50_000 + i as u64 * 31,
            })
            .collect();
        a.usage.last_at = a.snap.as_ref().unwrap().generated_at;
    }

    /// `n` devices the router knows, none of them connected.
    fn with_known(a: &mut App, n: usize) {
        let snap = a.snap.as_mut().unwrap();
        snap.known_hosts = Some(
            (0..n)
                .map(|i| KnownHost {
                    name: Some(format!("known-{i:02}")),
                    ip: Some(format!("192.0.2.{}", i + 10)),
                    mac: Some(format!("02:00:00:00:09:{i:02x}")),
                })
                .collect(),
        );
    }

    /// Every row of the open list reached by `j`, one at a time, then `End`
    /// and `Home`; returns the rows' count.
    fn walk(a: &mut App) -> usize {
        let rows = list_rows(a);
        for i in 0..rows.len() {
            let l = a.list.as_ref().unwrap();
            assert_eq!(selected(l, &list_rows(a)), i, "{:?}", l.kind);
            assert_eq!(list_key(a, K::Char('j'), 20), None);
        }
        list_key(a, K::Home, 20);
        assert_eq!(selected(a.list.as_ref().unwrap(), &rows), 0);
        list_key(a, K::End, 20);
        assert_eq!(
            selected(a.list.as_ref().unwrap(), &rows),
            rows.len().saturating_sub(1)
        );
        rows.len()
    }

    #[test]
    fn every_day_of_the_ledger_is_reached_and_each_month_adds_up() {
        let mut a = app();
        with_days(&mut a, 200);
        a.open_list(ListKind::Ledger);
        let months = ledger_months(&a);
        let mut seen = 0;
        for (m, (ym, days)) in months.iter().enumerate() {
            assert_eq!(a.list.as_ref().unwrap().month, m);
            seen += walk(&mut a);
            // The month's line sums its own rows.
            let (dl, ul): (u64, u64) = a
                .usage
                .days
                .iter()
                .filter(|b| {
                    let (y, mm, _) = crate::usage::civil_from_days(b.day);
                    (y, mm) == *ym
                })
                .fold((0, 0), |(x, y), b| (x + b.dl, y + b.ul));
            let rows: (u64, u64) = days
                .iter()
                .filter_map(|d| d.bytes)
                .fold((0, 0), |(x, y), (p, q)| (x + p, y + q));
            assert_eq!(rows, (dl, ul), "{}", month_name(*ym));
            let foot = month_line(*ym, days, None, (1, 1), 200);
            assert!(foot.contains(&crate::ui::widgets::bytes(dl + ul)), "{foot}");
            list_key(&mut a, K::Right, 20);
        }
        assert_eq!(seen, 200);
        // Newest first, and the oldest month says where the ledger starts
        // when it starts after the first.
        assert!(months[0].0 > months[months.len() - 1].0);
        let (oldest, days) = months.last().unwrap();
        let first = days.last().unwrap().day;
        let foot = month_line(*oldest, days, Some(first), (1, 1), 200);
        let (_, m, d) = crate::usage::civil_from_days(first);
        if d > 1 {
            assert!(foot.contains(&format!("from {m:02}-{d:02}")), "{foot}");
        }
    }

    #[test]
    fn every_event_is_reached_and_a_new_one_keeps_the_selection() {
        let mut a = app();
        for i in 0..200 {
            a.log(LogLevel::Warn, format!("event {i}"));
        }
        a.open_list(ListKind::Events);
        assert_eq!(walk(&mut a), 200);
        list_key(&mut a, K::Home, 20);
        list_key(&mut a, K::Char('j'), 20);
        let before = list_rows(&a)[selected(a.list.as_ref().unwrap(), &list_rows(&a))].clone();
        a.log(LogLevel::Error, "a newer event");
        let rows = list_rows(&a);
        assert_eq!(
            rows[selected(a.list.as_ref().unwrap(), &rows)].text,
            before.text
        );
        // The filter steps through the levels.
        list_key(&mut a, K::Char('f'), 20);
        assert_eq!(list_rows(&a).len(), 1, "errors");
        list_key(&mut a, K::Char('f'), 20);
        assert_eq!(
            list_rows(&a).len(),
            199,
            "warnings, the oldest dropped at 200"
        );
    }

    #[test]
    fn every_known_device_is_reached_and_copies_its_mac() {
        let mut a = app();
        with_known(&mut a, 63);
        a.open_list(ListKind::Known);
        assert_eq!(walk(&mut a), 63);
        assert_eq!(
            list_key(&mut a, K::Char('c'), 20),
            Some(ListAction::Copy("02:00:00:00:09:3e".into()))
        );
    }

    #[test]
    fn an_empty_list_takes_its_keys() {
        let mut a = app();
        with_known(&mut a, 0);
        a.usage.days.clear();
        a.event_log.clear();
        for kind in [ListKind::Ledger, ListKind::Events, ListKind::Known] {
            a.open_list(kind);
            assert!(list_rows(&a).is_empty(), "{kind:?}");
            for k in [
                K::Down,
                K::Up,
                K::End,
                K::Home,
                K::PageDown,
                K::Right,
                K::Left,
            ] {
                assert_eq!(list_key(&mut a, k, 20), None);
            }
            assert_eq!(list_key(&mut a, K::Char('c'), 20), None);
            list_key(&mut a, K::Esc, 20);
            assert!(a.list.is_none());
        }
    }

    #[test]
    fn the_saved_log_is_read_when_chosen_and_never_written() {
        let dir = std::env::temp_dir().join(format!("rw-viewers-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("events.jsonl");
        let mut text = String::new();
        for i in 0..2000u64 {
            let kind = EventKind::EVERY[i as usize % EventKind::EVERY.len()];
            let e = ObsEvent::new(
                kind,
                "status",
                1_790_000_000 + i,
                "ok",
                Some(format!("row {i}")),
            );
            text += &serde_json::to_string(&e).unwrap();
            text.push('\n');
        }
        text += "not json\n";
        std::fs::write(&path, &text).unwrap();
        let mut a = app();
        a.events_file = Some(path.clone());
        a.open_list(ListKind::Events);
        assert!(
            a.list.as_ref().unwrap().saved.is_none(),
            "not read at opening"
        );
        list_key(&mut a, K::Right, 20);
        let l = a.list.as_ref().unwrap();
        let saved = l.saved.as_ref().expect("read when chosen");
        assert_eq!((saved.rows.len(), saved.damaged), (2000, 1));
        eprintln!("saved log of 2000 rows read in {:.2} ms", saved.read_ms);
        assert_eq!(
            list_rows(&a)[0].text,
            "status · ok · row 1999",
            "newest first"
        );
        // `j` reaches the next row from every row (the walks above), and a
        // page of 20 lands on every 20th row to the last.
        for i in 0..100 {
            assert_eq!(selected(a.list.as_ref().unwrap(), &list_rows(&a)), i * 20);
            list_key(&mut a, K::PageDown, 20);
        }
        assert_eq!(selected(a.list.as_ref().unwrap(), &list_rows(&a)), 1999);
        // `f` steps from all through every kind.
        list_key(&mut a, K::Char('f'), 20);
        let n = EventKind::EVERY.len();
        assert_eq!(list_rows(&a).len(), 2000usize.div_ceil(n));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text, "unchanged");
        std::fs::remove_dir_all(&dir).unwrap();
        // No file: the reason, and nothing read.
        let mut a = app();
        a.open_list(ListKind::Events);
        list_key(&mut a, K::Right, 20);
        assert!(a.list.as_ref().unwrap().saved.is_none());
        let why = saved_off(&a).expect("a reason");
        let frame = crate::ui::render_to_string(&a, 60, 12);
        assert!(frame.contains(why), "{frame}");
    }

    const SIZES: [(u16, u16); 5] = [(60, 12), (80, 24), (100, 28), (120, 40), (212, 68)];

    fn frame(a: &App, w: u16, h: u16) -> String {
        crate::ui::render_to_string(a, w, h)
    }

    /// The saved log on the events list, read from `path`.
    fn saved_from(path: std::path::PathBuf) -> App {
        let mut a = app();
        a.events_file = Some(path);
        a.open_list(ListKind::Events);
        list_key(&mut a, K::Right, 20);
        a
    }

    #[test]
    fn a_saved_log_that_was_not_read_says_why_at_every_size() {
        let dir = std::env::temp_dir().join(format!("rw-viewers-unread-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // A directory where the file should be: the read fails.
        let a = saved_from(dir.clone());
        let saved = a.list.as_ref().unwrap().saved.clone().unwrap();
        assert!(saved.warn.is_some() && saved.rows.is_empty(), "{saved:?}");
        for (w, h) in SIZES {
            let f = frame(&a, w, h);
            assert!(f.contains("event log not read"), "{w}x{h}\n{f}");
            assert!(!f.contains("0 in the saved log"), "{w}x{h}\n{f}");
            assert!(!f.contains("holds no event"), "{w}x{h}\n{f}");
        }
        // Damaged rows: their count and the reason at every size.
        let path = dir.join("events.jsonl");
        let mut bytes = Vec::new();
        for i in 0..30u64 {
            let e = ObsEvent::new(EventKind::Wan, "status", 1_790_000_000 + i, "ok", None);
            bytes.extend(serde_json::to_vec(&e).unwrap());
            bytes.push(b'\n');
        }
        bytes.extend(b"not json\nnot json either\n\xff\xfe\n");
        std::fs::write(&path, &bytes).unwrap();
        let a = saved_from(path.clone());
        let saved = a.list.as_ref().unwrap().saved.clone().unwrap();
        assert_eq!((saved.rows.len(), saved.damaged), (30, 3));
        for (w, h) in SIZES {
            let f = frame(&a, w, h);
            assert!(f.contains("3 damaged"), "{w}x{h}\n{f}");
            assert!(f.contains("non-UTF-8"), "{w}x{h}\n{f}");
        }
        // No file yet: an empty log, said as such.
        let a = saved_from(dir.join("absent.jsonl"));
        assert!(frame(&a, 80, 24).contains("holds no event"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_month_the_ledger_starts_inside_says_so_at_every_size() {
        let mut a = app();
        let t = today(&a);
        // The ledger starts on the 25th of an older month, with GiB days.
        let mut first = t - 45;
        while crate::usage::civil_from_days(first).2 != 25 {
            first -= 1;
        }
        a.usage.days = (first..=t)
            .map(|day| DayBucket {
                day,
                dl: 3 * (1 << 30) + (day - first) as u64 * 7_000_000,
                ul: 200 * (1 << 20),
            })
            .collect();
        a.usage.last_at = a.snap.as_ref().unwrap().generated_at;
        a.open_list(ListKind::Ledger);
        let months = ledger_months(&a);
        for _ in 1..months.len() {
            list_key(&mut a, K::Right, 20);
        }
        let (ym, days) = months.last().unwrap();
        let total: u64 = days
            .iter()
            .filter_map(|d| d.bytes)
            .map(|(x, y)| x + y)
            .sum();
        let (_, m, _) = crate::usage::civil_from_days(first);
        let from = format!("{} from {m:02}-25", month_name(*ym));
        let total = crate::ui::widgets::bytes(total);
        for (w, h) in SIZES {
            let f = frame(&a, w, h);
            assert!(f.contains(&from), "{w}x{h}: {from}\n{f}");
            assert!(f.contains(&total), "{w}x{h}: {total}\n{f}");
        }
    }

    /// The screen row of the selected list row, by its text.
    fn row_of(f: &str, text: &str) -> usize {
        f.lines()
            .position(|l| l.contains(text))
            .unwrap_or_else(|| panic!("{text} not drawn\n{f}"))
    }

    #[test]
    fn a_new_event_moves_neither_the_selection_nor_the_window() {
        let mut a = app();
        a.event_log.clear();
        for i in 0..60 {
            a.log(LogLevel::Warn, format!("synthetic event {i:03}"));
        }
        a.open_list(ListKind::Events);
        for _ in 0..5 {
            list_key(&mut a, K::Down, 20);
        }
        let before = row_of(&frame(&a, 100, 28), "synthetic event 054");
        for i in 60..63 {
            a.log(LogLevel::Warn, format!("synthetic event {i:03}"));
        }
        let f = frame(&a, 100, 28);
        assert_eq!(row_of(&f, "synthetic event 054"), before, "\n{f}");
        let rows = list_rows(&a);
        let at = selected(a.list.as_ref().unwrap(), &rows);
        assert_eq!(rows[at].text, "synthetic event 054");
    }

    #[test]
    fn an_event_that_leaves_the_log_leaves_the_selection_on_the_oldest() {
        let mut a = app();
        a.event_log.clear();
        for i in 0..200 {
            a.log(LogLevel::Warn, format!("synthetic event {i:03}"));
        }
        a.open_list(ListKind::Events);
        for _ in 0..150 {
            list_key(&mut a, K::Down, 20);
        }
        // The selected entry sinks to the last row, then leaves the log.
        for i in 0..50 {
            a.log(LogLevel::Warn, format!("newer event {i:03}"));
        }
        let rows = list_rows(&a);
        assert_eq!(rows.len(), 200);
        assert_eq!(selected(a.list.as_ref().unwrap(), &rows), 199);
    }

    #[test]
    fn a_known_device_stays_selected_when_the_list_changes() {
        let mut a = app();
        with_known(&mut a, 10);
        a.open_list(ListKind::Known);
        for _ in 0..4 {
            list_key(&mut a, K::Down, 20);
        }
        let mac = "02:00:00:00:09:04".to_string();
        assert_eq!(
            list_key(&mut a, K::Char('c'), 20),
            Some(ListAction::Copy(mac.clone()))
        );
        // The router's list now opens with a new device.
        let hosts = a.snap.as_mut().unwrap().known_hosts.as_mut().unwrap();
        hosts.insert(
            0,
            KnownHost {
                name: Some("known-new".into()),
                ip: Some("192.0.2.200".into()),
                mac: Some("02:00:00:00:09:ff".into()),
            },
        );
        let rows = list_rows(&a);
        let at = selected(a.list.as_ref().unwrap(), &rows);
        assert_eq!(rows[at].cells[0], "known-04");
        assert_eq!(
            list_key(&mut a, K::Char('c'), 20),
            Some(ListAction::Copy(mac))
        );
    }

    #[test]
    fn the_full_text_scrolls_to_its_end_and_enter_goes_back() {
        let words: Vec<String> = (0..250).map(|i| format!("w{i:03}")).collect();
        for (w, h) in [(60u16, 12u16), (80, 24)] {
            let mut a = app();
            a.event_log.clear();
            a.log(LogLevel::Warn, words.join(" "));
            a.open_list(ListKind::Events);
            list_key(&mut a, K::Enter, 20);
            assert!(a.list.as_ref().unwrap().full);
            let more = |f: &str| f.lines().any(|l| l.contains('▼') && l.contains(" more"));
            let first = frame(&a, w, h);
            assert!(more(&first), "{w}x{h}: the rest is not announced\n{first}");
            if w >= 80 {
                assert!(first.contains("Enter back"), "{w}x{h}\n{first}");
            }
            let mut seen = std::collections::HashSet::new();
            for _ in 0..200 {
                let f = frame(&a, w, h);
                for t in f.split(|c: char| !c.is_ascii_alphanumeric()) {
                    if t.len() == 4 && t.starts_with('w') {
                        seen.insert(t.to_string());
                    }
                }
                if !more(&f) {
                    break;
                }
                let page = a.list_page.get();
                list_key(&mut a, K::Down, page);
            }
            let missing: Vec<&String> = words.iter().filter(|x| !seen.contains(*x)).collect();
            assert!(missing.is_empty(), "{w}x{h}: never shown {missing:?}");
            list_key(&mut a, K::Enter, 20);
            assert!(!a.list.as_ref().unwrap().full, "Enter goes back");
        }
        // Enter on an empty list does nothing.
        let mut a = app();
        a.event_log.clear();
        a.open_list(ListKind::Events);
        list_key(&mut a, K::Enter, 20);
        assert!(!a.list.as_ref().unwrap().full);
    }

    #[test]
    fn known_rows_that_share_an_id_are_each_reached() {
        let blank = || KnownHost {
            name: None,
            ip: None,
            mac: None,
        };
        let same = |i: usize| KnownHost {
            name: Some(format!("twin-{i}")),
            ip: Some(format!("192.0.2.{}", 50 + i)),
            mac: Some("02:00:00:00:0a:01".into()),
        };
        let cases: [(&str, Vec<KnownHost>); 2] = [
            (
                "one MAC",
                vec![
                    same(0),
                    same(1),
                    same(2),
                    KnownHost {
                        name: Some("fourth".into()),
                        ip: Some("192.0.2.60".into()),
                        mac: Some("02:00:00:00:0a:02".into()),
                    },
                ],
            ),
            ("no id", vec![blank(), blank(), blank()]),
        ];
        for (name, hosts) in cases {
            let mut a = app();
            a.snap.as_mut().unwrap().known_hosts = Some(hosts.clone());
            a.open_list(ListKind::Known);
            let n = list_rows(&a).len();
            assert_eq!(n, hosts.len(), "{name}: no row is dropped");
            let at = |a: &App| selected(a.list.as_ref().unwrap(), &list_rows(a));
            for i in 0..n {
                assert_eq!(at(&a), i, "{name}: down to row {i}");
                list_key(&mut a, K::Down, 20);
            }
            for i in (0..n).rev() {
                assert_eq!(at(&a), i, "{name}: up to row {i}");
                list_key(&mut a, K::Up, 20);
            }
        }
    }

    #[test]
    fn an_unread_log_says_why_before_a_filter_or_a_search() {
        let dir = std::env::temp_dir().join(format!("rw-viewers-why-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let body = |a: &App| frame(a, 100, 28);
        // A directory where the file should be, with a filter, then a search.
        let mut a = saved_from(dir.clone());
        list_key(&mut a, K::Char('f'), 20);
        let f = body(&a);
        assert!(!f.contains("no event matches the filter"), "\n{f}");
        assert!(f.matches("event log not read").count() >= 2, "\n{f}");
        a.list.as_mut().unwrap().query = "x".into();
        let f = body(&a);
        assert!(!f.contains("no row matches the search"), "\n{f}");
        assert!(f.matches("event log not read").count() >= 2, "\n{f}");
        // A file whose every row is damaged.
        let path = dir.join("damaged.jsonl");
        std::fs::write(&path, b"not json\nnot json either\n").unwrap();
        let mut a = saved_from(path);
        for (w, h) in SIZES {
            let f = frame(&a, w, h);
            assert!(f.contains("holds no readable event"), "{w}x{h}\n{f}");
        }
        list_key(&mut a, K::Char('f'), 20);
        assert!(body(&a).contains("holds no readable event"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_menu_selection_stays_on_its_rows() {
        let mut m = MenuState::default();
        m.step(-1, 3);
        assert_eq!(m.sel, 0);
        m.step(5, 3);
        assert_eq!(m.sel, 2);
        m.step(1, 0);
        assert_eq!(m.sel, 0);
    }
}
