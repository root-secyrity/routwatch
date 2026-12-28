//! The one table of keys.
//!
//! Every key the terminal UI answers to has a row in [`KEY_TABLE`]: what is
//! pressed, where it answers, the state it needs, what the status bar calls it
//! and what the help says. The handlers in `main.rs` stay where they are, but
//! `handle_key` and `replay_key` ask [`admit`] first, so a key with no active
//! row does nothing. The status bar ([`status_hints`]), the `?` list
//! ([`table_rows`]) and `docs/keys.md` are built from the same rows.
//!
//! Only the top window takes a key ([`top_layer`]): a text field, then a write
//! in flight, a confirmation, a settled write result, the settings, the `:`
//! menu, a list it opened, the help, the event feed and the radio details, in
//! that order, and the screen itself last. Outside the full view only the
//! global keys answer; a key that would act on the tab says so with
//! [`FULL_VIEW_NOTE`].

use ratatui::crossterm::event::{KeyCode, KeyModifiers};

use crate::app::{App, Tab, View};
use crate::network::view::{NetworkPage as P, TopoView as T};

/// The note a tab key gets outside the full view, where its tab is not drawn.
pub const FULL_VIEW_NOTE: &str = "this key needs the full view: V";

/// What is pressed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chord {
    /// A letter in either case, or any other character as typed.
    Key(char),
    /// A letter without Shift: its shifted twin means something else.
    Plain(char),
    /// A letter with Shift held, or arriving in upper case.
    Shift(char),
    /// Ctrl and a letter.
    Ctrl(char),
    /// A named key.
    Code(KeyCode),
    /// Any character, typed into a text field.
    Typed,
}

impl Chord {
    pub fn matches(self, code: KeyCode, mods: KeyModifiers) -> bool {
        let ctrl = mods.contains(KeyModifiers::CONTROL);
        let alt = mods.contains(KeyModifiers::ALT);
        let shift = mods.contains(KeyModifiers::SHIFT)
            || matches!(code, KeyCode::Char(c) if c.is_ascii_uppercase());
        match (self, code) {
            (Chord::Key(k), KeyCode::Char(c)) => !ctrl && !alt && c.to_ascii_lowercase() == k,
            (Chord::Plain(k), KeyCode::Char(c)) => !ctrl && !alt && !shift && c == k,
            (Chord::Shift(k), KeyCode::Char(c)) => {
                !ctrl && !alt && shift && c.to_ascii_lowercase() == k
            }
            (Chord::Ctrl(k), KeyCode::Char(c)) => ctrl && c.to_ascii_lowercase() == k,
            (Chord::Code(k), c) => !ctrl && c == k,
            (Chord::Typed, KeyCode::Char(_)) => !ctrl && !alt,
            _ => false,
        }
    }

    /// A chord that names its case outranks one that takes either.
    fn rank(self) -> u8 {
        u8::from(!matches!(self, Chord::Key(_)))
    }

    /// The key a hand presses for this chord; none for a typed letter.
    pub fn key_event(self) -> Option<(KeyCode, KeyModifiers)> {
        Some(match self {
            Chord::Key(c) | Chord::Plain(c) => (KeyCode::Char(c), KeyModifiers::NONE),
            Chord::Shift(c) => (KeyCode::Char(c.to_ascii_uppercase()), KeyModifiers::SHIFT),
            Chord::Ctrl(c) => (KeyCode::Char(c), KeyModifiers::CONTROL),
            Chord::Code(KeyCode::BackTab) => (KeyCode::BackTab, KeyModifiers::SHIFT),
            Chord::Code(k) => (k, KeyModifiers::NONE),
            Chord::Typed => return None,
        })
    }
}

/// The window that owns the keyboard, top first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyLayer {
    Input,
    Busy,
    Confirm,
    Settled,
    Settings,
    Menu,
    List,
    Form,
    Choice,
    Help,
    Events,
    RadioDetails,
    Base,
}

/// The confirmation on screen, in the order the key handler reads them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Confirm {
    Speed,
    Write,
    Reset,
    Sms,
    Preset,
}

pub fn confirm(a: &App) -> Option<Confirm> {
    if a.speed_confirm {
        Some(Confirm::Speed)
    } else if matches!(a.write, crate::write::WriteState::Confirming(_)) {
        Some(Confirm::Write)
    } else if a.reset_confirm {
        Some(Confirm::Reset)
    } else if a.sms.confirm.is_some() {
        Some(Confirm::Sms)
    } else if a.preset_delete.is_some() {
        Some(Confirm::Preset)
    } else {
        None
    }
}

/// The window that takes the next key.
pub fn top_layer(a: &App) -> KeyLayer {
    if a.input.is_some() {
        KeyLayer::Input
    } else if a.write.is_busy() {
        KeyLayer::Busy
    } else if confirm(a).is_some() {
        KeyLayer::Confirm
    } else if a.write.is_settled() {
        KeyLayer::Settled
    } else if a.choice.is_some() {
        // The theme's choice window opens from the settings and stands in
        // for them until it closes.
        KeyLayer::Choice
    } else if a.settings_open {
        KeyLayer::Settings
    } else if a.menu.is_some() {
        KeyLayer::Menu
    } else if a.list.is_some() {
        KeyLayer::List
    } else if a.form.is_some() {
        KeyLayer::Form
    } else if a.help {
        KeyLayer::Help
    } else if a.events_open {
        KeyLayer::Events
    } else if a.radio_details && a.on_radio_tab() {
        KeyLayer::RadioDetails
    } else {
        KeyLayer::Base
    }
}

/// Where a row answers.
#[derive(Clone, Copy, Debug)]
pub enum KeyScope {
    /// Every window its condition allows.
    Anywhere,
    /// The screen itself, in any view.
    Global,
    /// The screen in the full view, on every tab.
    AnyTab,
    /// The screen in the full view, on these tabs.
    Tabs(&'static [Tab]),
    /// These Network pages in the full view (not Classic).
    Pages(&'static [P]),
    /// These Topology views in the full view.
    Topology(&'static [T]),
    /// The keys of these windows.
    Layers(&'static [KeyLayer]),
    /// The screen of a replay.
    Replay,
}

impl KeyScope {
    /// The more specific row wins when two answer the same key.
    fn rank(self) -> u8 {
        match self {
            KeyScope::Anywhere => 0,
            KeyScope::Global | KeyScope::AnyTab => 1,
            KeyScope::Tabs(_) | KeyScope::Layers(_) | KeyScope::Replay => 2,
            KeyScope::Pages(_) => 3,
            KeyScope::Topology(_) => 4,
        }
    }

    /// The order on the status bar: as [`KeyScope::rank`], and a row of one
    /// tab before a row several tabs share, so each tab leads with its own keys.
    fn bar_rank(self) -> (u8, u8) {
        let own = matches!(self, KeyScope::Tabs(ts) if ts.len() == 1);
        (self.rank(), u8::from(own))
    }

    /// Whether this row belongs to a tab and so needs the full view.
    fn on_a_tab(self) -> bool {
        matches!(
            self,
            KeyScope::AnyTab | KeyScope::Tabs(_) | KeyScope::Pages(_) | KeyScope::Topology(_)
        )
    }
}

/// What the `:` menu makes of a tab row: every row the help lists on a tab
/// says which it is, so a new one cannot be left out of the menu by silence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuMark {
    /// Not classified: refused by a test for a row the help lists on a tab.
    Unmarked,
    /// Moves, pages or sections: not a command.
    Nav,
    /// A command that acts at once.
    Run,
    /// A command that asks first: a review, a typed word or `y` comes
    /// before anything is sent or deleted.
    Asks,
}

/// One row of the table.
#[derive(Clone, Copy)]
pub struct KeyEntry {
    pub chords: &'static [Chord],
    /// The keys as printed, at most twelve columns.
    pub keys: &'static str,
    pub scope: KeyScope,
    /// The state the row needs beyond its scope.
    pub when: fn(&App) -> bool,
    /// The status bar text, empty when the row is not on the bar.
    pub bar: &'static str,
    /// Kept at the end of the bar, in this order (0 = not in the tail): the
    /// last thing on the bar to give up its room.
    pub tail: u8,
    pub short: &'static str,
    /// Empty for a state of a key whose row is already listed.
    pub full: &'static str,
    /// Also answers in a replay.
    pub replay: bool,
    pub menu: MenuMark,
    /// Where a key that left this place acts now; the row only says so.
    pub moved_to: &'static str,
    /// A key of the program, not of the section: the full view's bar leaves
    /// it to the help.
    pub app_key: bool,
}

const fn row(
    chords: &'static [Chord],
    keys: &'static str,
    scope: KeyScope,
    bar: &'static str,
    short: &'static str,
    full: &'static str,
) -> KeyEntry {
    KeyEntry {
        chords,
        keys,
        scope,
        when: always,
        bar,
        tail: 0,
        short,
        full,
        replay: false,
        menu: MenuMark::Unmarked,
        moved_to: "",
        app_key: false,
    }
}

impl KeyEntry {
    const fn when(self, when: fn(&App) -> bool) -> Self {
        KeyEntry { when, ..self }
    }
    const fn in_replay(self) -> Self {
        KeyEntry {
            replay: true,
            ..self
        }
    }
    const fn tail(self, at: u8) -> Self {
        KeyEntry { tail: at, ..self }
    }
    /// A second meaning of a listed key in another state: no help row.
    const fn quiet(self) -> Self {
        KeyEntry { full: "", ..self }
    }
    /// A key that left this place: it only names where it acts now, and no
    /// list, bar or menu shows the row.
    const fn moved_to(self, note: &'static str) -> Self {
        KeyEntry {
            moved_to: note,
            bar: "",
            full: "",
            menu: MenuMark::Unmarked,
            ..self
        }
    }
    const fn app_key(self) -> Self {
        KeyEntry {
            app_key: true,
            ..self
        }
    }
    const fn nav(self) -> Self {
        KeyEntry {
            menu: MenuMark::Nav,
            ..self
        }
    }
    const fn run(self) -> Self {
        KeyEntry {
            menu: MenuMark::Run,
            ..self
        }
    }
    const fn asks(self) -> Self {
        KeyEntry {
            menu: MenuMark::Asks,
            ..self
        }
    }

    pub fn matches(&self, code: KeyCode, mods: KeyModifiers) -> bool {
        self.chords.iter().any(|c| c.matches(code, mods))
    }

    fn rank(&self, code: KeyCode, mods: KeyModifiers) -> (u8, u8) {
        let chord = self
            .chords
            .iter()
            .filter(|c| c.matches(code, mods))
            .map(|c| c.rank())
            .max()
            .unwrap_or(0);
        (self.scope.rank(), chord)
    }

    /// Where the row answers, as `docs/keys.md` and the help print it.
    pub fn place(&self) -> String {
        let names = |v: Vec<&str>| v.join(", ");
        let base = match self.scope {
            KeyScope::Anywhere => "every window".to_string(),
            KeyScope::Global => "any view".to_string(),
            KeyScope::AnyTab => "any tab, full view".to_string(),
            KeyScope::Tabs(ts) => names(ts.iter().map(|t| t.title()).collect()),
            KeyScope::Pages(ps) => format!(
                "Network {}",
                names(ps.iter().map(|p| page_title(*p)).collect())
            ),
            KeyScope::Topology(vs) => format!(
                "Network Topology {}",
                names(vs.iter().map(|v| topo_title(*v)).collect())
            ),
            KeyScope::Layers(ls) => names(ls.iter().map(|l| layer_title(*l)).collect()),
            KeyScope::Replay => "replay".to_string(),
        };
        if self.replay && !matches!(self.scope, KeyScope::Replay) {
            format!("{base}; replay too")
        } else {
            base
        }
    }
}

fn page_title(p: P) -> &'static str {
    match p {
        P::Overview => "Overview",
        P::Latency => "Latency",
        P::Speed => "Speed",
        P::Topology => "Topology",
        P::Correlation => "Correlation",
        P::Diagnostics => "Diagnostics",
    }
}

fn topo_title(v: T) -> &'static str {
    match v {
        T::Map => "MAP",
        T::Host => "HOST",
        T::Path => "PATH",
    }
}

fn layer_title(l: KeyLayer) -> &'static str {
    match l {
        KeyLayer::Input => "text field",
        KeyLayer::Busy => "write in flight",
        KeyLayer::Confirm => "confirmation",
        KeyLayer::Settled => "write result",
        KeyLayer::Settings => "settings",
        KeyLayer::Menu => "command menu",
        KeyLayer::List => "list",
        KeyLayer::Form => "form",
        KeyLayer::Choice => "choice",
        KeyLayer::Help => "help",
        KeyLayer::Events => "event feed",
        KeyLayer::RadioDetails => "radio details",
        KeyLayer::Base => "screen",
    }
}

fn replaying(a: &App) -> bool {
    a.net.replay.is_some()
}

/// Whether `e` answers now, judged as if the view were `view`.
fn live_in(e: &KeyEntry, a: &App, layer: KeyLayer, view: View) -> bool {
    let replay = replaying(a);
    if replay && !e.replay && !matches!(e.scope, KeyScope::Replay) {
        return false;
    }
    let base = layer == KeyLayer::Base;
    let full = view == View::Full;
    let network = a.tab == Tab::Network && !a.net.classic;
    let scoped = match e.scope {
        KeyScope::Anywhere => true,
        KeyScope::Global => base,
        KeyScope::AnyTab => base && full,
        KeyScope::Replay => base && replay,
        KeyScope::Layers(ls) => ls.contains(&layer),
        KeyScope::Tabs(ts) => base && full && ts.contains(&a.tab),
        KeyScope::Pages(ps) => {
            base && full && network && a.net.page_kind().is_some_and(|p| ps.contains(&p))
        }
        KeyScope::Topology(vs) => {
            base && full
                && network
                && a.net.page_kind() == Some(P::Topology)
                && vs.contains(&a.net.topo.view)
        }
    };
    scoped && (e.when)(a)
}

/// The rows that answer now, in table order.
pub fn active(a: &App) -> impl Iterator<Item = &'static KeyEntry> + '_ {
    let layer = top_layer(a);
    KEY_TABLE
        .iter()
        .filter(move |e| live_in(e, a, layer, a.view))
}

/// The row that takes `code` as if the view were `view`: the most specific
/// one, the first in table order among equals.
fn taker(a: &App, code: KeyCode, mods: KeyModifiers, view: View) -> Option<&'static KeyEntry> {
    taker_in(a, code, mods, top_layer(a), view)
}

/// [`taker`] as if `layer` were on top.
fn taker_in(
    a: &App,
    code: KeyCode,
    mods: KeyModifiers,
    layer: KeyLayer,
    view: View,
) -> Option<&'static KeyEntry> {
    let mut best: Option<&'static KeyEntry> = None;
    for e in KEY_TABLE
        .iter()
        .filter(|e| e.matches(code, mods) && live_in(e, a, layer, view))
    {
        if best.is_none_or(|b| e.rank(code, mods) > b.rank(code, mods)) {
            best = Some(e);
        }
    }
    best
}

/// What the router does with a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Admit {
    /// A row answers: hand the key to the handlers.
    Yes,
    /// A tab key outside the full view: say [`FULL_VIEW_NOTE`].
    FullView,
    /// A key that acts elsewhere now: say where, and nothing else.
    Elsewhere(&'static str),
    /// No row answers: nothing happens.
    No,
}

pub fn admit(a: &App, code: KeyCode, mods: KeyModifiers) -> Admit {
    if a.view != View::Full && needs_full_view(a, code, mods) {
        return Admit::FullView;
    }
    match taker(a, code, mods, a.view) {
        Some(e) if !e.moved_to.is_empty() => Admit::Elsewhere(e.moved_to),
        Some(_) => Admit::Yes,
        None => Admit::No,
    }
}

/// A moved key's note as the screen says it: inside the Network tab the
/// tab's name is where the reader already is, so only the page is named.
pub fn moved_note(a: &App, note: &str) -> String {
    if a.tab == crate::app::Tab::Network {
        note.replace("Network · ", "")
    } else {
        note.to_string()
    }
}

/// Whether the key would act on the tab in the full view, where the screen
/// draws it; outside that view the tab is not on screen, so it does nothing.
pub fn needs_full_view(a: &App, code: KeyCode, mods: KeyModifiers) -> bool {
    top_layer(a) == KeyLayer::Base
        && taker(a, code, mods, View::Full).is_some_and(|e| e.scope.on_a_tab())
}

/// The status bar: the bar texts of the rows that answer now, tab rows first,
/// and the tail kept apart so it is the last thing to give up its room.
pub fn status_hints(a: &App) -> (Vec<&'static str>, Vec<&'static str>) {
    // The full view's bar is the section's; the program's keys answer there
    // all the same, and the help lists them.
    let section = a.view == View::Full && top_layer(a) == KeyLayer::Base && !replaying(a);
    let mut rows: Vec<&KeyEntry> = active(a)
        .filter(|e| !e.bar.is_empty() && !(section && e.app_key))
        .collect();
    // The most specific rows lead: a Network page's keys before the keys the
    // whole tab shares, a tab's own keys before keys several tabs share, and
    // all of them before the global ones, so a narrow bar cuts the general
    // keys first. The sort is stable, so table order holds within.
    rows.sort_by_key(|e| std::cmp::Reverse(e.scope.bar_rank()));
    let mut own: Vec<&'static str> = Vec::new();
    for e in &rows {
        if e.tail == 0 && !own.contains(&e.bar) {
            own.push(e.bar);
        }
    }
    let mut tail: Vec<&KeyEntry> = rows.iter().copied().filter(|e| e.tail > 0).collect();
    tail.sort_by_key(|e| e.tail);
    (own, tail.iter().map(|e| e.bar).collect())
}

/// A heading of the `?` list and the rows under it.
pub type Section = (&'static str, Vec<&'static KeyEntry>);

/// A row of the `:` menu.
#[derive(Clone, Copy)]
pub enum MenuRow {
    /// A list of the tab: Enter opens it.
    List(crate::viewers::ListKind),
    /// A command: the row whose key the menu presses.
    Key(&'static KeyEntry),
}

impl PartialEq for MenuRow {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (MenuRow::List(a), MenuRow::List(b)) => a == b,
            (MenuRow::Key(a), MenuRow::Key(b)) => std::ptr::eq(*a, *b),
            _ => false,
        }
    }
}

impl Eq for MenuRow {}

impl std::fmt::Debug for MenuRow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MenuRow::List(k) => write!(f, "List({k:?})"),
            MenuRow::Key(e) => write!(f, "Key({})", e.keys),
        }
    }
}

impl MenuRow {
    /// The command's row of the table; none for a list.
    pub fn entry(self) -> Option<&'static KeyEntry> {
        match self {
            MenuRow::Key(e) => Some(e),
            MenuRow::List(_) => None,
        }
    }
}

/// The `:` menu of the tab in view: its list, then its commands, the rows
/// marked run or asks that answer now on the screen in the full view, each
/// only where it is the row its own key reaches, the page's own first.
pub fn menu_rows(a: &App) -> Vec<MenuRow> {
    let lists = crate::viewers::ListKind::on(a)
        .into_iter()
        .map(MenuRow::List);
    let mut rows: Vec<&'static KeyEntry> = KEY_TABLE
        .iter()
        .filter(|e| {
            matches!(e.menu, MenuMark::Run | MenuMark::Asks)
                && live_in(e, a, KeyLayer::Base, View::Full)
                && e.chords
                    .first()
                    .and_then(|c| c.key_event())
                    .and_then(|(code, mods)| taker_in(a, code, mods, KeyLayer::Base, View::Full))
                    .is_some_and(|t| std::ptr::eq(t, *e))
        })
        .collect();
    rows.sort_by_key(|e| std::cmp::Reverse(e.scope.bar_rank()));
    lists
        .into_iter()
        .chain(rows.into_iter().map(MenuRow::Key))
        .collect()
}

/// The keys of the page in view, as the help's This page lists them: the rows
/// that answer there on the screen in the full view, the page's own first, in
/// the order of the status bar.
pub fn page_rows(a: &App) -> Vec<&'static KeyEntry> {
    let mut rows: Vec<&'static KeyEntry> = KEY_TABLE
        .iter()
        .filter(|e| {
            e.scope.on_a_tab()
                && !matches!(e.scope, KeyScope::AnyTab)
                && !e.full.is_empty()
                && live_in(e, a, KeyLayer::Base, View::Full)
        })
        .collect();
    rows.sort_by_key(|e| std::cmp::Reverse(e.scope.bar_rank()));
    rows
}

/// A heading of the `?` list split into what the help draws on the title
/// colour and the dim tag after it: `BANDS (Tab 2)` is `BANDS` and `2`,
/// `SETTINGS (overlay)` is `SETTINGS` and `overlay`.
pub fn section_parts(head: &str) -> (&str, &str) {
    match head.strip_suffix(')').and_then(|h| h.split_once(" (")) {
        Some((title, tag)) => (title, tag.strip_prefix("Tab ").unwrap_or(tag)),
        None => (head, ""),
    }
}

/// The sections of the `?` list, each with its rows, in the order it is shown.
/// A replay lists only the keys a replay answers to. Built once per process.
pub fn table_rows(replay: bool) -> &'static [Section] {
    static LIVE: std::sync::OnceLock<Vec<Section>> = std::sync::OnceLock::new();
    static REPLAY: std::sync::OnceLock<Vec<Section>> = std::sync::OnceLock::new();
    let cell = if replay { &REPLAY } else { &LIVE };
    cell.get_or_init(|| {
        sections(replay)
            .into_iter()
            .map(|(head, rows)| (&*Box::leak(head.into_boxed_str()), rows))
            .collect()
    })
}

fn sections(replay: bool) -> Vec<(String, Vec<&'static KeyEntry>)> {
    let listed = |e: &&KeyEntry| {
        !e.full.is_empty() && (!replay || e.replay || matches!(e.scope, KeyScope::Replay))
    };
    let mut out: Vec<(String, Vec<&'static KeyEntry>)> = Vec::new();
    let mut push = |head: String, rows: Vec<&'static KeyEntry>| {
        if !rows.is_empty() {
            out.push((head, rows));
        }
    };
    let pick = |f: &dyn Fn(&KeyEntry) -> bool| -> Vec<&'static KeyEntry> {
        KEY_TABLE.iter().filter(listed).filter(|e| f(e)).collect()
    };
    push(
        "GLOBAL KEYS".into(),
        pick(&|e| {
            matches!(
                e.scope,
                KeyScope::Global | KeyScope::AnyTab | KeyScope::Anywhere
            )
        }),
    );
    if replay {
        push(
            "REPLAY".into(),
            pick(&|e| matches!(e.scope, KeyScope::Replay)),
        );
    }
    for tab in Tab::ALL {
        let head = format!("{} (Tab {})", tab.title().to_ascii_uppercase(), tab.key());
        push(
            head,
            pick(&|e| matches!(e.scope, KeyScope::Tabs(ts) if ts.contains(&tab))),
        );
        if tab == Tab::Network {
            for p in P::ALL {
                if p == P::Topology {
                    for v in [T::Map, T::Host, T::Path] {
                        push(
                            format!("NETWORK · TOPOLOGY {}", topo_title(v)),
                            pick(&|e| matches!(e.scope, KeyScope::Topology(vs) if vs.contains(&v))),
                        );
                    }
                    continue;
                }
                push(
                    format!("NETWORK · {}", page_title(p).to_ascii_uppercase()),
                    pick(&|e| matches!(e.scope, KeyScope::Pages(ps) if ps.contains(&p))),
                );
            }
        }
    }
    for layer in [
        KeyLayer::Settings,
        KeyLayer::Menu,
        KeyLayer::List,
        KeyLayer::Form,
        KeyLayer::Choice,
        KeyLayer::Help,
        KeyLayer::Events,
        KeyLayer::RadioDetails,
        KeyLayer::Confirm,
        KeyLayer::Settled,
        KeyLayer::Busy,
        KeyLayer::Input,
    ] {
        push(
            format!("{} (overlay)", layer_title(layer).to_ascii_uppercase()),
            pick(&|e| matches!(e.scope, KeyScope::Layers(ls) if ls[0] == layer)),
        );
    }
    out
}

/// The bar a fresh session shows on `tab` in the full view with no window
/// open: what `Tab::hints` returns. Built once per process.
pub fn tab_hints(tab: Tab) -> &'static str {
    static CACHE: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    let all = CACHE.get_or_init(|| {
        Tab::ALL
            .iter()
            .map(|t| {
                let mut a = probe();
                a.tab = *t;
                a.net.classic = true;
                status_hints(&a).0.join(" · ")
            })
            .collect()
    });
    &all[tab.index()]
}

/// The keys of one Network page, or of a Topology view of it, without the
/// keys the whole tab and every section share.
pub fn page_hints(page: P, view: T) -> &'static str {
    static CACHE: std::sync::OnceLock<Vec<((P, T), String)>> = std::sync::OnceLock::new();
    let all = CACHE.get_or_init(|| {
        let mut out = Vec::new();
        for (i, p) in P::ALL.into_iter().enumerate() {
            for v in [T::Map, T::Host, T::Path] {
                let mut a = probe();
                a.tab = Tab::Network;
                a.net.classic = false;
                a.net.page = i;
                a.net.topo.view = v;
                let own: Vec<&str> = active(&a)
                    .filter(|e| {
                        !e.bar.is_empty()
                            && matches!(e.scope, KeyScope::Pages(_) | KeyScope::Topology(_))
                    })
                    .map(|e| e.bar)
                    .collect();
                out.push(((p, v), own.join(" · ")));
            }
        }
        out
    });
    all.iter()
        .find(|(key, _)| *key == (page, view))
        .map_or("", |(_, line)| line.as_str())
}

/// A session with nothing read and nothing open.
fn probe() -> App {
    App::new(
        crate::theme::by_name("terminal"),
        crate::theme::GraphStyle::Braille,
        View::Full,
        100,
        2000,
    )
}

/// The tables of `docs/keys.md`: one per section of the `?` list, then the
/// replay's own keys. A test holds the file to this text.
pub fn docs_table() -> String {
    let mut out = String::new();
    let mut sections: Vec<(&str, Vec<&KeyEntry>)> = table_rows(false)
        .iter()
        .map(|(h, r)| (*h, r.clone()))
        .collect();
    sections.push((
        "REPLAY",
        KEY_TABLE
            .iter()
            .filter(|e| matches!(e.scope, KeyScope::Replay) && !e.full.is_empty())
            .collect(),
    ));
    for (head, rows) in sections {
        out.push_str(&format!(
            "\n### {head}\n\n| Key | Where | Action |\n|---|---|---|\n"
        ));
        for e in rows {
            out.push_str(&format!("| `{}` | {} | {} |\n", e.keys, e.place(), e.full));
        }
    }
    out.push('\n');
    out
}

// --- the conditions a row can need ---

fn always(_: &App) -> bool {
    true
}
fn not_replay(a: &App) -> bool {
    !replaying(a)
}
fn idle(a: &App) -> bool {
    !replaying(a) && crate::viewers::run_refusal(a).is_none()
}
fn speed_running(a: &App) -> bool {
    a.speed_running
}
fn speed_still(a: &App) -> bool {
    !a.speed_running
}
fn runs_to_cancel(a: &App) -> bool {
    !replaying(a) && (a.net.active().next().is_some() || a.net.paused_count() > 0)
}
fn tracing(a: &App) -> bool {
    a.net.topo.tracing.is_some()
}
fn dns_shown(a: &App) -> bool {
    !a.dns_setting_hidden()
}
fn dns_hidden(a: &App) -> bool {
    a.dns_setting_hidden()
}
fn sms_reading(a: &App) -> bool {
    a.sms.open.is_some()
}
fn sms_closable(a: &App) -> bool {
    a.sms.open.is_some() && !a.speed_running
}
fn clients_narrowed(a: &App) -> bool {
    a.client_narrowed() && !a.speed_running
}
/// `p` acts on Speed & Quality and in Classic, in the full view; anywhere
/// else but SMS it names that place.
fn ping_moved(a: &App) -> bool {
    let here = a.net.classic || a.net.page_kind() == Some(P::Speed);
    a.tab != Tab::Sms && !(a.view == View::Full && a.tab == Tab::Network && here)
}
fn net_classic(a: &App) -> bool {
    a.net.classic
}
fn recording_runs(a: &App) -> bool {
    a.recorder.is_some()
}
fn not_recording(a: &App) -> bool {
    a.recorder.is_none()
}
fn report_tab(a: &App) -> bool {
    !matches!(a.tab, Tab::Sms | Tab::Device)
}
fn quits(a: &App) -> bool {
    !matches!(top_layer(a), KeyLayer::Input | KeyLayer::Busy) && !form_typing(a)
}
fn ctrl_quits(a: &App) -> bool {
    top_layer(a) != KeyLayer::Busy
}
fn typed_text(a: &App) -> bool {
    a.input.as_ref().is_some_and(|i| !i.value.is_empty())
}
/// A help search is open: its field takes the keys.
pub fn help_searching(a: &App) -> bool {
    a.input
        .as_ref()
        .is_some_and(|i| i.kind == crate::app::InputKind::HelpSearch)
}

/// Whether `Enter` in the help opens something: This page is on screen and
/// its selected row is a number or a sign Metrics explains, or a Network
/// page other than the one in view.
pub fn help_enter_opens(a: &App) -> bool {
    use crate::ui::help::{selected_item, selected_metric, HelpItem};
    a.help_part == crate::app::HelpPart::Page
        && help_has_page(a)
        && (selected_metric(a).is_some()
            || matches!(selected_item(a), Some(HelpItem::Goto { here: false, .. })))
}

/// This page is offered where the page's keys answer: the full view of a
/// live session.
pub fn help_has_page(a: &App) -> bool {
    a.view == View::Full && !replaying(a)
}
fn on_bands(a: &App) -> bool {
    a.tab == Tab::Bands
}
fn open_list(a: &App) -> Option<&crate::viewers::ListState> {
    a.list.as_ref()
}
/// A list is open on its rows, not on one event's full text.
fn list_browsing(a: &App) -> bool {
    open_list(a).is_some_and(|l| !l.full)
}
fn list_ledger(a: &App) -> bool {
    open_list(a).is_some_and(|l| l.kind == crate::viewers::ListKind::Ledger)
}
fn events_list(a: &App) -> bool {
    open_list(a).is_some_and(|l| l.kind == crate::viewers::ListKind::Events)
}
fn list_events(a: &App) -> bool {
    events_list(a) && list_browsing(a)
}
/// The events list on its rows, with a row to open.
fn events_listed(a: &App) -> bool {
    list_events(a) && !crate::viewers::list_rows(a).is_empty()
}
/// One event's whole text is on screen.
fn list_full(a: &App) -> bool {
    open_list(a).is_some_and(|l| l.full)
}
fn list_known(a: &App) -> bool {
    open_list(a).is_some_and(|l| l.kind == crate::viewers::ListKind::Known)
}
fn list_searchable(a: &App) -> bool {
    use crate::viewers::ListKind as L;
    list_known(a)
        || list_events(a)
        || open_list(a).is_some_and(|l| {
            matches!(
                l.kind,
                L::Gaps | L::SpeedTests | L::Activity | L::ClientActivity
            )
        })
}
fn list_speed(a: &App) -> bool {
    open_list(a).is_some_and(|l| l.kind == crate::viewers::ListKind::SpeedTests)
}
fn list_targets(a: &App) -> bool {
    open_list(a).is_some_and(|l| l.kind == crate::viewers::ListKind::ProbeTargets)
}
/// TARGETS in a live session, where Enter starts a run.
fn targets_live(a: &App) -> bool {
    list_targets(a) && !replaying(a)
}
/// TARGETS in a replay, where a row is only selected.
fn targets_replay(a: &App) -> bool {
    list_targets(a) && replaying(a) && !crate::viewers::list_rows(a).is_empty()
}
fn form_typing(a: &App) -> bool {
    crate::viewers::form_typing(a)
}
/// A form is open with its focus off a text field, so letters are keys.
fn form_choosing(a: &App) -> bool {
    a.form.is_some() && !form_typing(a)
}
fn replay_paused(a: &App) -> bool {
    a.replay_paused
}
fn c_speed(a: &App) -> bool {
    confirm(a) == Some(Confirm::Speed)
}
fn c_write(a: &App) -> bool {
    confirm(a) == Some(Confirm::Write)
}
fn c_reset(a: &App) -> bool {
    confirm(a) == Some(Confirm::Reset)
}
fn c_sms(a: &App) -> bool {
    confirm(a) == Some(Confirm::Sms)
}
fn c_preset(a: &App) -> bool {
    confirm(a) == Some(Confirm::Preset)
}

// --- shorthands for the table ---

use Chord::{Code, Ctrl, Key, Plain, Shift, Typed};
use KeyScope::{AnyTab, Anywhere, Global, Layers, Pages, Replay, Tabs, Topology};

const UP: Chord = Code(KeyCode::Up);
const DOWN: Chord = Code(KeyCode::Down);
const ESC: Chord = Code(KeyCode::Esc);
const ENTER: Chord = Code(KeyCode::Enter);
const SPACE: Chord = Key(' ');
const MOVE: &[Chord] = &[Key('j'), Key('k'), DOWN, UP];
const SWITCH: &[Chord] = &[
    Code(KeyCode::Tab),
    Code(KeyCode::BackTab),
    Key('1'),
    Key('2'),
    Key('3'),
    Key('4'),
    Key('5'),
    Key('6'),
    Key('7'),
    Key('8'),
    Key('9'),
    Key('0'),
];

const NET: &[Tab] = &[Tab::Network];
const RADIO: &[Tab] = &[Tab::Bands, Tab::Signal, Tab::Align];
/// The pages that read one probe target: a time window.
const READERS: &[P] = &[P::Latency, P::Correlation, P::Diagnostics];
/// The pages a key left for Speed & Quality.
const OFF_SPEED: &[P] = &[
    P::Overview,
    P::Latency,
    P::Topology,
    P::Correlation,
    P::Diagnostics,
];
/// The pages a key left for Overview.
const OFF_OVERVIEW: &[P] = &[
    P::Latency,
    P::Speed,
    P::Topology,
    P::Correlation,
    P::Diagnostics,
];
/// The pages a key left for Latency.
const OFF_LATENCY: &[P] = &[P::Correlation, P::Diagnostics];
/// The pages that draw a sample cursor over a chart.
const CHARTS: &[P] = &[P::Latency, P::Correlation];
const PAGES_ALL: &[P] = &[
    P::Overview,
    P::Latency,
    P::Speed,
    P::Topology,
    P::Correlation,
    P::Diagnostics,
];
const OVERLAYS: &[KeyLayer] = &[KeyLayer::Help, KeyLayer::Events, KeyLayer::RadioDetails];

/// Every key the screen answers to. The order is the order of the help and of
/// the status bar inside one section; which row wins a key is decided by
/// scope, not by position (see [`admit`]).
pub static KEY_TABLE: &[KeyEntry] = &[
    // --- every window ---
    row(&[Key('q')], "q", Anywhere, "q quit", "quit", "quit (logs out); a letter in a text field, refused while a write is in flight")
        .when(quits)
        .tail(3)
        .in_replay(),
    row(&[Ctrl('c')], "Ctrl+C", Anywhere, "", "quit", "quit from any window, a text field too; during a write it says why it waits")
        .when(ctrl_quits)
        .in_replay(),
    // --- the screen, any view ---
    row(SWITCH, "0..9 / Tab", Global, "", "switch section", "jump to a section (0 is the tenth); Tab and Shift+Tab step; leaves gauges, lite and dense")
        .in_replay(),
    row(&[Key('?')], "?", Global, "? help", "this help", "open this help on the page in view; All keys lists every key")
        .tail(4)
        .in_replay(),
    row(&[Key(':')], ":", AnyTab, ": menu", "command menu", "open the menu of this tab's commands; Enter or a command's key runs it")
        .tail(2)
        .in_replay(),
    row(&[Key('i')], "i", Global, "i events", "event feed", "open the event feed: the session log, newest first")
        .tail(1)
        .app_key(),
    row(&[Plain('p')], "p", Global, "", "", "")
        .when(ping_moved)
        .moved_to("ping: Network · Speed & Quality"),
    row(&[Key('e')], "e", Global, "e report", "Markdown report", "write a Markdown report of the last sample (SMS and Device keep e for their extras)")
        .when(report_tab)
        .app_key(),
    row(&[Key('v')], "v", Global, "v view", "view: full/gauges/lite/dense", "cycle the view: full, gauges, lite, dense")
        .app_key(),
    row(&[Key('l')], "l", Global, "l lite", "lite on / off", "toggle lite and return to the view you came from")
        .app_key(),
    row(&[Key('r')], "r", Global, "r refresh", "refresh now", "read the router now").app_key(),
    row(&[Shift('p')], "P", Global, "P pause", "pause / resume", "pause or resume polling").app_key(),
    row(&[Key('t')], "t", Global, "t theme", "theme: next", "next colour theme").app_key(),
    row(&[Key('['), Key(']')], "[ / ]", Global, "", "refresh period", "refresh period in 0.5 s steps"),
    // A tab row that owns `s` or `S` outranks this one (Bands, Dashboard and
    // Clients), so `,` is the one way in that answers on every tab.
    row(&[Key(','), Shift('s'), Plain('s')], ", S s", Global, ", settings", "settings", "open the settings; S and s too where the section has no use for them")
        .app_key(),
    row(&[ESC], "Esc", Global, "Esc stop test", "stop the speed test", "stop the running speed test when no window is open")
        .when(speed_running),
    // --- Dashboard ---
    row(MOVE, "j k / ↑ ↓", Tabs(&[Tab::Dashboard]), "j/k", "move in the clients", "move the row under the cursor in the clients table")
        .nav(),
    row(&[ENTER], "Enter", Tabs(&[Tab::Dashboard]), "enter open", "open the client", "open that client in the Clients section")
        .run(),
    row(&[Plain('s')], "s", Tabs(&[Tab::Dashboard]), "s sort", "sort the clients", "sort the clients table; the order is named in the notice")
        .run(),
    row(&[Plain('f')], "f", Tabs(&[Tab::Dashboard]), "f filter", "filter the clients", "narrow the clients table to 5G, 2.4G or all")
        .run(),
    // --- Bands ---
    row(&[SPACE], "space", Tabs(&[Tab::Bands]), "space tick", "tick a band", "tick or untick the band under the cursor")
        .run(),
    row(&[Key('s')], "s", Tabs(&[Tab::Bands]), "s save", "save the merge", "save the ticked bands as a merge preset")
        .run(),
    row(&[Key('a')], "a", Tabs(&[Tab::Bands]), "a apply", "apply, then y", "review the ticked merge as a write; y sends it, n or Esc cancels")
        .asks(),
    row(&[Key('u')], "u", Tabs(&[Tab::Bands]), "u undo", "undo, then y", "review the mask the last apply replaced; y writes it back")
        .asks(),
    row(MOVE, "j k / ↑ ↓", Tabs(&[Tab::Bands]), "j/k", "move over bands", "move the cursor over the band list")
        .nav(),
    row(&[Key('n')], "n", Tabs(&[Tab::Bands]), "n preset", "next preset", "load the next merge preset into the ticks")
        .run(),
    row(&[Key('x')], "x", Tabs(&[Tab::Bands]), "x del", "delete, then y", "delete the selected merge preset; it asks with the name first, y deletes")
        .asks(),
    row(&[Key('m')], "m", Tabs(&[Tab::Bands]), "m mode", "network mode", "cycle the network mode of the next apply")
        .run(),
    row(&[Key('o')], "o", Tabs(&[Tab::Bands]), "o nr", "NR option", "cycle the NR option of the next apply")
        .run(),
    row(&[Key('d')], "d", Tabs(RADIO), "d details", "radio details", "open the radio details, read only: every radio event, cell seen and band write it keeps")
        .in_replay()
        .run(),
    // --- Traffic ---
    row(&[Key('b')], "b", Tabs(&[Tab::Traffic]), "b reset budget", "reset the budget", "reset the budget baseline (asks first; the router counters stay)")
        .asks(),
    row(&[Plain('d'), Key('z'), Shift('d')], "d z D", Tabs(&[Tab::Traffic]), "", "", "")
        .moved_to("DNS servers: the DNS tab"),
    // --- Network: every page, and Classic, which keeps the keys of its pages ---
    row(&[Shift('t')], "T", Tabs(NET), "T speed test", "speed test", "in Classic: speed test through this host; it asks first and spends data")
        .when(net_classic)
        .asks(),
    row(&[Plain('p')], "p", Tabs(NET), "p ping host", "ping a host", "in Classic: ping a host from this machine, chosen in a form")
        .when(net_classic)
        .run(),
    row(&[Code(KeyCode::Left), Code(KeyCode::Right)], "← →", Tabs(NET), "←/→ sub-page", "previous / next page", "previous or next sub-page; leaves Classic")
        .in_replay()
        .nav(),
    row(&[Key('c')], "c", Tabs(NET), "c Classic", "Classic off", "leave Classic for the pages")
        .when(net_classic)
        .in_replay()
        .run(),
    row(&[Key('*')], "*", Tabs(NET), "* rec", "record", "in Classic: start or stop an interactive recording; a preview or replay says it cannot")
        .when(net_classic)
        .run(),
    // In a replay these say why they do nothing: there is no live run to
    // record or cancel.
    row(&[Key('*')], "*", Tabs(NET), "", "", "")
        .when(replaying)
        .in_replay()
        .quiet(),
    row(&[Key('x')], "x", Pages(&[P::Latency, P::Diagnostics]), "", "", "")
        .when(replaying)
        .in_replay()
        .quiet(),
    row(&[Key('x')], "x", Topology(&[T::Path]), "", "", "")
        .when(replaying)
        .in_replay()
        .quiet(),
    // --- Network pages ---
    // Correlation's own keys come before the keys it shares with Latency and
    // Diagnostics: the bar keeps table order within a scope.
    row(&[Key('<'), Key('>'), Code(KeyCode::PageUp), Code(KeyCode::PageDown)], "< > PgUp/Dn", Pages(&[P::Correlation]), "</> event", "previous / next event", "previous or next event; the window follows it")
        .in_replay()
        .nav(),
    row(&[Key('m')], "m", Pages(&[P::Correlation]), "m lanes", "next lane", "next metric lane in focus")
        .in_replay()
        .run(),
    row(&[Key('f')], "f", Pages(&[P::Correlation]), "f filter", "event filter", "next event filter")
        .in_replay()
        .run(),
    row(&[Key('x')], "x", Pages(PAGES_ALL), "", "", "")
        .when(runs_to_cancel)
        .quiet(),
    row(&[ENTER], "Enter", Pages(&[P::Overview]), "Enter start latency run", "start a latency run", "start the selected latency run")
        .when(idle)
        .run(),
    row(&[Key('c')], "c", Pages(&[P::Overview]), "c Classic", "Classic on", "Classic: every page on one screen; c there leaves it")
        .in_replay()
        .run(),
    row(&[Key('*')], "*", Pages(&[P::Overview]), "* rec", "record", "start or stop an interactive recording; a preview or replay says it cannot")
        .run(),
    // A key that left a page says where it acts now. `*` still stops a
    // recording from every page.
    row(&[Key('*')], "*", Pages(OFF_OVERVIEW), "", "", "")
        .when(recording_runs)
        .quiet(),
    row(&[Key('*')], "*", Pages(OFF_OVERVIEW), "", "", "")
        .when(not_recording)
        .moved_to("record: Network · Overview"),
    row(&[Key('c')], "c", Pages(OFF_OVERVIEW), "", "", "")
        .in_replay()
        .moved_to("Classic: Network · Overview"),
    row(&[Shift('t')], "T", Pages(OFF_SPEED), "", "", "")
        .moved_to("speed test: Network · Speed & Quality"),
    row(&[ENTER], "Enter", Pages(OFF_LATENCY), "", "", "")
        .when(idle)
        .moved_to("start a run: Network · Latency"),
    row(&[Key('n')], "n", Pages(OFF_LATENCY), "", "", "")
        .in_replay()
        .moved_to("next target: Network · Latency"),
    row(&[Key('o')], "o", Pages(OFF_LATENCY), "", "", "")
        .in_replay()
        .moved_to("protocol: Network · Latency"),
    row(&[Key('u')], "u", Pages(OFF_LATENCY), "", "", "")
        .when(not_replay)
        .moved_to("new run: Network · Latency"),
    row(&[ENTER], "Enter", Pages(&[P::Latency]), "Enter start", "start a run", "start a probe run on the selected target")
        .when(idle)
        .run(),
    row(&[Key('x')], "x", Pages(&[P::Latency, P::Diagnostics]), "x cancel", "cancel the runs", "cancel the running probe runs; says so when none runs")
        .run(),
    row(&[Key('a')], "a", Pages(&[P::Diagnostics]), "a attempts", "attempts list", "swap the activity and the attempts list where both do not fit")
        .in_replay()
        .run(),
    row(MOVE, "j k / ↑ ↓", Pages(CHARTS), "j/k sample", "move the cursor", "move the cursor one sample; the chart pins there")
        .in_replay()
        .nav(),
    row(&[Code(KeyCode::End)], "End", Pages(CHARTS), "End newest", "back to Live", "back to the newest sample")
        .in_replay()
        .nav(),
    row(&[Key('w')], "w", Pages(READERS), "w window", "next window", "next time window: 60 s, 5 min, 15 min, 1 h")
        .in_replay()
        .run(),
    row(&[Key('n')], "n", Pages(&[P::Latency]), "n target", "next target", "next target with the same protocol")
        .in_replay()
        .run(),
    row(&[Key('o')], "o", Pages(&[P::Latency]), "o protocol", "ICMP / TCP 443", "switch the target between ICMP and TCP port 443")
        .in_replay()
        .run(),
    row(&[Key('u')], "u", Pages(&[P::Latency]), "u host", "new latency run", "a form for a new run: the host, ICMP or TCP 443 and the mode; Enter starts it")
        .when(not_replay)
        .run(),
    row(&[Key('m')], "m", Pages(&[P::Latency]), "m mode", "mode of the next run", "mode of the next Enter: manual, periodic, continuous")
        .in_replay()
        .run(),
    row(&[Key('f')], "f", Pages(&[P::Latency]), "f full range", "full range", "scale to the largest reply instead of the robust range")
        .in_replay()
        .run(),
    row(&[Shift('t')], "T", Pages(&[P::Speed]), "T speed test", "speed test", "speed test through this host; it asks first and spends data")
        .asks(),
    row(&[Plain('p')], "p", Pages(&[P::Speed]), "p ping host", "ping a host", "ping a host from this machine, not through the router, chosen in a form")
        .run(),
    row(MOVE, "j k / ↑ ↓", Pages(&[P::Speed]), "j/k saved test", "older saved test", "select an older or newer saved speed test")
        .in_replay()
        .nav(),
    row(&[Code(KeyCode::End)], "End", Pages(&[P::Speed]), "", "newest saved test", "back to the newest saved speed test")
        .in_replay()
        .nav(),
    row(&[Key('<'), Key('>')], "< >", Pages(&[P::Speed]), "</> inspect interval", "walk the intervals", "walk the intervals of the last run; past either end the inspector closes")
        .in_replay()
        .nav(),
    row(&[ESC], "Esc", Pages(&[P::Speed]), "", "says no test runs", "says no speed test is running (Esc stops one that is)")
        .when(speed_still)
        .nav(),
    // --- Network Topology ---
    row(&[Key('<'), Key('>')], "< >", Topology(&[T::Map]), "</> layer", "previous / next layer", "select the nearest node in the previous or next layer")
        .in_replay()
        .nav(),
    row(MOVE, "j k / ↑ ↓", Topology(&[T::Map]), "↑/↓ node", "select a node", "select the previous or next node")
        .in_replay()
        .nav(),
    row(MOVE, "j k / ↑ ↓", Topology(&[T::Host]), "↑/↓ interface", "select an interface", "select the previous or next interface")
        .in_replay()
        .nav(),
    row(&[ENTER], "Enter", Topology(&[T::Map]), "Enter inspector", "inspector", "open or close the inspector of the selected node")
        .in_replay()
        .run(),
    row(&[ENTER], "Enter", Topology(&[T::Host]), "Enter exact counters", "exact counters", "show the exact byte counters of the selected interface")
        .in_replay()
        .run(),
    row(&[SPACE], "space", Topology(&[T::Map]), "Space expand", "open a group", "open or close the selected group")
        .run(),
    row(&[Code(KeyCode::Backspace)], "Backspace", Topology(&[T::Map]), "Backspace parent", "select the parent", "select the parent of the selected node")
        .in_replay()
        .nav(),
    row(&[Key('r')], "r", Topology(&[T::Host]), "r re-read host", "re-read this host", "read this host's interfaces, routes and neighbours again (no router request)")
        .run(),
    row(&[Key('<'), Key('>')], "< >", Topology(&[T::Path]), "</> segment", "previous / next segment", "select the previous or next path segment")
        .in_replay()
        .nav(),
    row(&[Key('n')], "n", Topology(&[T::Path]), "n destination", "next destination", "next destination")
        .in_replay()
        .run(),
    row(&[Key('g')], "g", Topology(&[T::Path]), "g tracepath", "run tracepath", "run tracepath once to the selected target")
        .run(),
    row(&[Key('x')], "x", Topology(&[T::Path]), "x cancel", "cancel tracepath", "cancel the running tracepath; says so when none runs")
        .run(),
    row(&[Key('x')], "x", Topology(&[T::Map, T::Host]), "", "", "")
        .when(tracing)
        .quiet(),
    row(&[Key('b')], "b", Topology(&[T::Map, T::Host, T::Path]), "b legend", "evidence legend", "show or hide the evidence legend")
        .in_replay()
        .run(),
    row(&[Key('z')], "z", Topology(&[T::Map, T::Host, T::Path]), "z view", "MAP, HOST, PATH", "switch between MAP, HOST and PATH")
        .in_replay()
        .run(),
    // --- Clients ---
    row(MOVE, "j k / ↑ ↓", Tabs(&[Tab::Clients]), "j/k", "move over clients", "move the cursor over the clients")
        .nav(),
    row(&[Key('/')], "/", Tabs(&[Tab::Clients]), "/ search", "search", "search name, IP or MAC (case-insensitive substring)")
        .run(),
    row(&[Plain('f')], "f", Tabs(&[Tab::Clients]), "f filter", "filter", "show all, Wi-Fi, LAN, 5G or 2.4G rows")
        .run(),
    row(&[Plain('s')], "s", Tabs(&[Tab::Clients]), "s sort", "sort", "sort by name, IP, band or time")
        .run(),
    row(&[Key('c')], "c", Tabs(&[Tab::Clients]), "c copy mac", "copy the MAC", "copy the MAC (or the IP) of the selected client")
        .run(),
    row(&[ESC], "Esc", Tabs(&[Tab::Clients]), "Esc clear", "clear search, filter", "clear the search and the filter")
        .when(clients_narrowed)
        .run(),
    // --- SMS ---
    row(MOVE, "j k / ↑ ↓", Tabs(&[Tab::Sms]), "j/k", "move over messages", "move the cursor over the inbox rows; it wraps at both ends")
        .nav(),
    row(&[ENTER, Key('o')], "Enter / o", Tabs(&[Tab::Sms]), "Enter open", "open a message", "open the message under the cursor; opening never marks it read")
        .run(),
    row(&[ESC], "Esc", Tabs(&[Tab::Sms]), "", "close the message", "close the open message")
        .when(sms_closable)
        .run(),
    row(&[Code(KeyCode::PageUp), Code(KeyCode::PageDown)], "PgUp / PgDn", Tabs(&[Tab::Sms]), "", "scroll the message", "scroll the open message by eight lines")
        .when(sms_reading)
        .nav(),
    row(&[SPACE], "space", Tabs(&[Tab::Sms]), "space mark", "mark / unmark", "mark or unmark the row under the cursor")
        .run(),
    row(&[Key('a')], "a", Tabs(&[Tab::Sms]), "a all", "mark every row", "mark every row on the page; again clears them")
        .run(),
    row(&[Key('d')], "d", Tabs(&[Tab::Sms]), "d delete", "delete, then y", "delete the marked rows (or the one under the cursor); y confirms")
        .asks(),
    row(&[Key('m')], "m", Tabs(&[Tab::Sms]), "m read", "mark read, then y", "mark the open message read on the device; only this key does")
        .asks(),
    row(&[Key('n')], "n", Tabs(&[Tab::Sms]), "n page", "next page", "next inbox page of twenty")
        .nav(),
    row(&[Plain('p')], "p", Tabs(&[Tab::Sms]), "p page", "previous page", "previous inbox page")
        .nav(),
    row(&[Key('e'), Shift('r')], "e / R", Tabs(&[Tab::Sms]), "R inbox", "read the inbox", "read the inbox now; the SIM state and the data switch come with it")
        .run(),
    // --- Device ---
    row(&[Key('x')], "x", Tabs(&[Tab::Device]), "x dump json", "dump to JSON", "dump every endpoint to a JSON file")
        .run(),
    row(&[Key('b')], "b", Tabs(&[Tab::Device]), "b restart", "restart (type REBOOT)", "restart the router: a form asks for REBOOT, typed exactly")
        .asks(),
    row(&[Shift('w')], "W", Tabs(&[Tab::Device]), "W renew", "renew the WAN address", "renew the WAN address, then y; the connection drops for a few seconds")
        .asks(),
    row(&[Key('e'), Shift('r')], "e / R", Tabs(&[Tab::Device]), "R extras", "read the extras", "read the SIM state, the data switch and the Wi-Fi radios now")
        .run(),
    row(&[Plain('f'), Shift('f')], "f / F", Tabs(&[Tab::Device]), "f/F wifi", "Wi-Fi radio 1 / 2", "switch the first or second Wi-Fi radio, then y; read back to verify")
        .asks(),
    // --- DNS ---
    row(&[Key('m')], "m", Tabs(&[Tab::Dns]), "m measure", "measure DNS", "time this host's DNS server (at most 32 queries, sent only by this key)")
        .run(),
    row(&[Key('x')], "x", Tabs(&[Tab::Dns]), "x stop", "stop the run", "stop the DNS measurement and keep the last result; says so when none runs")
        .run(),
    row(&[Key('n')], "n", Tabs(&[Tab::Dns]), "n test name", "set the test name", "choose or type the name the measurement asks for, in a form that can measure with it")
        .run(),
    row(MOVE, "j k / ↑ ↓", Tabs(&[Tab::Dns]), "j/k choose", "choose a preset", "move over the DNS presets")
        .when(dns_shown)
        .nav(),
    row(&[ENTER, Key('a')], "Enter / a", Tabs(&[Tab::Dns]), "Enter apply", "apply, then y", "apply the selected preset as a write; the Custom row opens the form")
        .when(dns_shown)
        .asks(),
    row(&[Plain('d')], "d", Tabs(&[Tab::Dns]), "d type", "type DNS servers", "a form for the DNS pair the router hands out: Review, then y")
        .when(dns_shown)
        .asks(),
    row(&[Key('z'), Shift('d')], "z / D", Tabs(&[Tab::Dns]), "z auto DNS", "back to automatic", "hand out the router's own DNS again, then y; D does the same")
        .when(dns_shown)
        .asks(),
    row(&[Key('z'), Key('d')], "d z D", Tabs(&[Tab::Dns]), "", "", "")
        .when(dns_hidden)
        .quiet(),
    row(&[Key('j'), Key('k'), DOWN, UP, ENTER, Key('a')], "j k Enter a", Tabs(&[Tab::Dns]), "", "", "")
        .when(dns_hidden)
        .quiet(),
    // --- Align ---
    row(&[Key('h')], "h", Tabs(&[Tab::Align]), "h scale", "strip scale", "draw the strip against the window's own reads or the whole SINR range")
        .run(),
    // --- replay ---
    row(&[SPACE], "space", Replay, "Space pause", "pause / resume", "pause or resume the replay"),
    row(&[Key('.')], ".", Replay, ". step", "one frame", "one frame forward while paused")
        .when(replay_paused),
    row(&[ESC], "Esc", Replay, "", "end the replay", "end the replay when no window is open"),
    // --- settings ---
    row(&[ESC, Key(','), Key('s')], "Esc , S", Layers(&[KeyLayer::Settings]), "Esc close", "close", "close the settings"),
    row(MOVE, "j k / ↑ ↓", Layers(&[KeyLayer::Settings]), "↑/↓ move", "move", "move over the settings and Save"),
    row(&[Code(KeyCode::Left), Code(KeyCode::Right)], "← →", Layers(&[KeyLayer::Settings]), "←/→ change", "change", "change the selected setting both ways, as its own key does"),
    row(&[ENTER], "Enter", Layers(&[KeyLayer::Settings]), "Enter choose", "choose or save", "every theme to choose from on Theme; save on Save, as w does"),
    row(&[Key('t')], "t", Layers(&[KeyLayer::Settings]), "t theme", "theme", "next colour theme"),
    row(&[Key('v')], "v", Layers(&[KeyLayer::Settings]), "v view", "view", "next view"),
    row(&[Key('['), Key(']')], "[ / ]", Layers(&[KeyLayer::Settings]), "[ ] refresh", "refresh period", "refresh period in 0.5 s steps"),
    row(&[Key('-'), Key('+')], "- / +", Layers(&[KeyLayer::Settings]), "- + budget", "budget ±10 GiB", "traffic budget in 10 GiB steps"),
    row(&[Key('i')], "i", Layers(&[KeyLayer::Settings]), "i identity", "report identity", "include the device identity in the next report, or not"),
    row(&[Key('w')], "w", Layers(&[KeyLayer::Settings]), "w save", "save", "save the settings to the config file"),
    // --- the command menu ---
    row(&[ESC, Key(':')], "Esc / :", Layers(&[KeyLayer::Menu]), "Esc close", "close", "close the menu")
        .in_replay(),
    row(MOVE, "j k / ↑ ↓", Layers(&[KeyLayer::Menu]), "↑/↓ move", "move", "move over the menu's rows")
        .in_replay(),
    row(&[ENTER], "Enter", Layers(&[KeyLayer::Menu]), "Enter open or run", "open or run", "open the selected list, or the window of a command that has one, or close the menu and press the selected command's key, as a direct press would")
        .in_replay(),
    row(&[Typed], "a letter", Layers(&[KeyLayer::Menu]), "", "run that command", "the key of a command runs it, as Enter on its row does; Tab and the digits do nothing here")
        .in_replay(),
    // --- a list ---
    // The list's own keys lead after the way out and the move, so a narrow
    // window line keeps them before the paging keys.
    row(&[ESC], "Esc", Layers(&[KeyLayer::List]), "Esc close", "close", "close the full text first, then the list")
        .in_replay(),
    row(MOVE, "j k / ↑ ↓", Layers(&[KeyLayer::List]), "↑/↓ move", "move", "move the selected row; a row that arrives does not move it")
        .when(list_browsing)
        .in_replay(),
    row(MOVE, "j k / ↑ ↓", Layers(&[KeyLayer::List]), "↑/↓ scroll", "scroll", "scroll the full text a line")
        .when(list_full)
        .in_replay(),
    row(&[ENTER], "Enter", Layers(&[KeyLayer::List]), "Enter back", "back to the list", "leave the full text for the list")
        .when(list_full)
        .in_replay(),
    row(&[Code(KeyCode::Left), Code(KeyCode::Right)], "← →", Layers(&[KeyLayer::List]), "←/→ month", "newer / older month", "a newer or an older month of the ledger")
        .when(list_ledger)
        .in_replay(),
    row(&[Code(KeyCode::Left), Code(KeyCode::Right)], "← →", Layers(&[KeyLayer::List]), "←/→ source", "session / saved log", "this session's log or the saved log; the file is read when it is chosen, never written")
        .when(list_events)
        .in_replay(),
    row(&[Key('f')], "f", Layers(&[KeyLayer::List]), "f filter", "next filter", "all, errors, warnings in this session; all, then each kind in the saved log")
        .when(list_events)
        .in_replay(),
    row(&[Key('/')], "/", Layers(&[KeyLayer::List]), "/ search", "search", "search the rows, any case; Enter keeps it, Esc puts the last one back")
        .when(list_searchable)
        .in_replay(),
    row(&[ENTER], "Enter", Layers(&[KeyLayer::List]), "Enter start", "select and start", "select the target and start its run; Enter on + new host opens the run form")
        .when(targets_live),
    row(&[ENTER, SPACE], "Enter space", Layers(&[KeyLayer::List]), "Enter select", "select", "select the target the page reads")
        .when(targets_replay)
        .in_replay(),
    row(&[SPACE], "space", Layers(&[KeyLayer::List]), "space select", "select only", "select the target without starting a run")
        .when(targets_live),
    row(&[ENTER], "Enter", Layers(&[KeyLayer::List]), "Enter full text", "full text", "the selected event's whole text; nothing on an empty list")
        .when(events_listed)
        .in_replay(),
    row(&[ENTER], "Enter", Layers(&[KeyLayer::List]), "Enter select", "select the test", "select the test on the page and close the list")
        .when(list_speed)
        .in_replay(),
    row(&[Key('c')], "c", Layers(&[KeyLayer::List]), "c copy MAC", "copy the MAC", "copy the MAC of the selected device, as c does in Clients")
        .when(list_known)
        .in_replay(),
    row(&[Code(KeyCode::PageUp), Code(KeyCode::PageDown)], "PgUp / PgDn", Layers(&[KeyLayer::List]), "PgUp/PgDn page", "a page", "move the selection one window, or scroll the full text one")
        .in_replay(),
    row(&[Code(KeyCode::Home), Code(KeyCode::End)], "Home / End", Layers(&[KeyLayer::List]), "Home/End ends", "first / last row", "the first or the last row")
        .when(list_browsing)
        .in_replay(),
    // --- a form ---
    // A text field and a list of choices take every letter, q and the
    // digits too; off them, on the buttons, j, k and q are keys.
    row(&[ESC], "Esc", Layers(&[KeyLayer::Form]), "Esc close", "close", "close the form; nothing it holds is used"),
    row(&[UP, DOWN], "↑ ↓", Layers(&[KeyLayer::Form]), "↑/↓ field", "move", "move between the fields and the buttons"),
    row(&[Key('j'), Key('k')], "j k", Layers(&[KeyLayer::Form]), "", "move", "move between the fields and the buttons, off a text field and a list of choices")
        .when(form_choosing),
    row(&[Code(KeyCode::Left), Code(KeyCode::Right)], "← →", Layers(&[KeyLayer::Form]), "←/→ choice", "change", "change the choice, move along the buttons, or move the cursor in a text field"),
    row(&[ENTER], "Enter", Layers(&[KeyLayer::Form]), "Enter press", "press", "press the selected button, or the first one from a field"),
    row(&[Typed], "letters", Layers(&[KeyLayer::Form]), "", "type", "type into the field; on a list of choices a letter or a digit starts a new entry; q, the colon and digits are letters here")
        .when(form_typing),
    row(&[Code(KeyCode::Backspace)], "Backspace", Layers(&[KeyLayer::Form]), "", "delete a letter", "delete the character before the cursor")
        .when(form_typing),
    // --- a choice window ---
    // `w` and `m` answer in a replay, so their windows do too.
    row(&[ESC], "Esc", Layers(&[KeyLayer::Choice]), "Esc close", "close", "close the window; the value in force stays")
        .in_replay(),
    row(MOVE, "j k / ↑ ↓", Layers(&[KeyLayer::Choice]), "↑/↓ move", "move", "move over the values; the line below says what the selected one does")
        .in_replay(),
    row(&[ENTER], "Enter", Layers(&[KeyLayer::Choice]), "Enter choose", "choose", "use the selected value, as pressing the command's key until it is reached")
        .in_replay(),
    // --- help ---
    // Closing and the sections lead: a narrow status row keeps its first hints.
    row(&[Key('?'), ESC], "? / Esc", Layers(&[KeyLayer::Help]), "? or Esc close", "close", "close the help")
        .in_replay(),
    row(&[Code(KeyCode::Left), Code(KeyCode::Right)], "← →", Layers(&[KeyLayer::Help]), "←/→ section", "next section", "step through This page, Metrics and All keys; This page only in the full view")
        .in_replay(),
    row(MOVE, "j k / ↑ ↓", Layers(&[KeyLayer::Help]), "j/k move", "move", "move the selected row; in Metrics, read on through a long explanation first")
        .in_replay(),
    row(&[Code(KeyCode::PageUp), Code(KeyCode::PageDown)], "PgUp / PgDn", Layers(&[KeyLayer::Help]), "PgUp/PgDn page", "a page", "move the selection one window")
        .in_replay(),
    row(&[Key('/')], "/", Layers(&[KeyLayer::Help]), "/ search", "search", "search the help: keys, metrics, states and steps")
        .in_replay(),
    row(&[ENTER], "Enter", Layers(&[KeyLayer::Help]), "Enter open", "open", "on a number or a sign of This page, open its entry in Metrics; on a Network page, open that page with its help")
        .when(help_enter_opens),
    // --- event feed ---
    row(&[Key('i'), ESC], "i / Esc", Layers(&[KeyLayer::Events]), "i or Esc close", "close", "close the entry box first, then the feed"),
    row(&[ENTER], "Enter", Layers(&[KeyLayer::Events]), "Enter entry", "open the entry", "open or close the selected entry in full"),
    row(&[SPACE], "space", Layers(&[KeyLayer::Events]), "space pause", "pause the feed", "pause or follow the feed"),
    row(MOVE, "j k / ↑ ↓", Layers(&[KeyLayer::Events]), "j/k read back", "read back", "move through the log; moving pauses the feed"),
    // --- radio details ---
    row(&[Key('d'), ESC], "d / Esc", Layers(&[KeyLayer::RadioDetails]), "d or Esc close", "close", "close the radio details")
        .in_replay(),
    row(MOVE, "j k / ↑ ↓", Layers(&[KeyLayer::RadioDetails]), "j/k scroll", "scroll", "scroll the details")
        .in_replay(),
    row(SWITCH, "0..9 / Tab", Layers(OVERLAYS), "Tab or digit switch", "switch section", "switch section with the window open; the help follows, the radio details close off a radio tab")
        .in_replay(),
    // --- confirmations ---
    row(&[Key('y'), ENTER], "y / Enter", Layers(&[KeyLayer::Confirm]), "y start", "start the test", "start the speed test")
        .when(c_speed),
    row(&[Key('y'), ENTER], "y / Enter", Layers(&[KeyLayer::Confirm]), "y send", "send the write", "send the reviewed write; it is read back to verify")
        .when(c_write),
    row(&[Key('y'), ENTER], "y / Enter", Layers(&[KeyLayer::Confirm]), "y reset", "reset the budget", "reset the budget baseline")
        .when(c_reset),
    row(&[Key('y')], "y", Layers(&[KeyLayer::Confirm]), "y run", "run the SMS plan", "delete or mark the planned messages")
        .when(c_sms),
    row(&[Key('y')], "y", Layers(&[KeyLayer::Confirm]), "y delete", "delete the preset", "delete the named merge preset")
        .when(c_preset),
    row(&[Key('n'), ESC], "n / Esc", Layers(&[KeyLayer::Confirm]), "n or Esc cancel", "cancel", "cancel; nothing is sent or deleted"),
    // --- a settled write ---
    row(&[ENTER, ESC, SPACE], "Enter / Esc", Layers(&[KeyLayer::Settled]), "Enter dismiss", "dismiss", "dismiss the write result; space does the same"),
    row(&[Key('u')], "u", Layers(&[KeyLayer::Settled]), "u undo", "undo, then y", "review the mask the last apply replaced; y writes it back")
        .when(on_bands),
    // --- a write in flight: only Ctrl+C answers, with why it waits ---
    row(&[Ctrl('c')], "Ctrl+C", Layers(&[KeyLayer::Busy]), "", "says why it waits", "says the write is in progress; nothing quits until it settles"),
    // --- a text field ---
    // A replay opens one field, the help's search, so the field's rows answer there.
    row(&[Typed], "letters", Layers(&[KeyLayer::Input]), "", "type", "type into the field; q and digits are letters here")
        .in_replay(),
    row(&[Code(KeyCode::Backspace)], "Backspace", Layers(&[KeyLayer::Input]), "", "delete a letter", "delete the last character")
        .when(typed_text)
        .in_replay(),
    row(&[ENTER], "Enter", Layers(&[KeyLayer::Input]), "", "use the value", "use the value; in a help search, open the result")
        .in_replay(),
    row(&[ESC], "Esc", Layers(&[KeyLayer::Input]), "", "cancel", "close the field; a help search returns to its row")
        .in_replay(),
    row(&[Code(KeyCode::Up), Code(KeyCode::Down)], "↑ ↓", Layers(&[KeyLayer::Input]), "", "move the result", "move the selected result of a help search")
        .when(help_searching)
        .in_replay(),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::App;
    use crate::theme::GraphStyle;

    fn app() -> App {
        App::new(
            crate::theme::by_name("dark"),
            GraphStyle::Braille,
            View::Full,
            100,
            2000,
        )
    }

    fn ch(c: char) -> (KeyCode, KeyModifiers) {
        let m = if c.is_ascii_uppercase() {
            KeyModifiers::SHIFT
        } else {
            KeyModifiers::NONE
        };
        (KeyCode::Char(c), m)
    }

    #[test]
    fn letters_answer_in_either_case_unless_shift_has_its_own_row() {
        let (c, m) = ch('V');
        assert!(Key('v').matches(c, m));
        assert!(!Plain('p').matches(ch('P').0, ch('P').1));
        assert!(Shift('p').matches(ch('P').0, ch('P').1));
        // An upper-case letter without the Shift flag still reads as shifted.
        assert!(Shift('t').matches(KeyCode::Char('T'), KeyModifiers::NONE));
        assert!(!Key('c').matches(KeyCode::Char('c'), KeyModifiers::CONTROL));
        assert!(Ctrl('c').matches(KeyCode::Char('c'), KeyModifiers::CONTROL));
    }

    #[test]
    fn the_top_layer_follows_the_window_order() {
        let mut a = app();
        assert_eq!(top_layer(&a), KeyLayer::Base);
        a.radio_details = true;
        a.tab = Tab::Align;
        assert_eq!(top_layer(&a), KeyLayer::RadioDetails);
        a.events_open = true;
        assert_eq!(top_layer(&a), KeyLayer::Events);
        a.help = true;
        assert_eq!(top_layer(&a), KeyLayer::Help);
        a.settings_open = true;
        assert_eq!(top_layer(&a), KeyLayer::Settings);
        a.reset_confirm = true;
        assert_eq!(top_layer(&a), KeyLayer::Confirm);
        a.open_input(crate::app::InputKind::PingHost);
        assert_eq!(top_layer(&a), KeyLayer::Input);
    }

    #[test]
    fn a_tab_key_outside_the_full_view_needs_it_and_a_global_key_does_not() {
        let mut a = app();
        a.tab = Tab::Bands;
        a.view = View::Gauges;
        let (x, n) = ch('x');
        assert_eq!(admit(&a, x, n), Admit::FullView);
        let (v, n) = ch('v');
        assert_eq!(admit(&a, v, n), Admit::Yes);
        // A key no row takes there is neither.
        a.tab = Tab::Signal;
        let (j, n) = ch('j');
        assert_eq!(admit(&a, j, n), Admit::No);
        // The shifted twin of a global key is the tab's: T on Network.
        a.tab = Tab::Network;
        let (t, s) = ch('T');
        assert_eq!(admit(&a, t, s), Admit::FullView);
        let (t, n) = ch('t');
        assert_eq!(admit(&a, t, n), Admit::Yes);
    }

    #[test]
    fn a_window_takes_only_its_own_keys() {
        let mut a = app();
        a.tab = Tab::Device;
        a.help = true;
        for c in ['x', 'b', 'P', 'e', 't'] {
            let (k, m) = ch(c);
            assert_eq!(admit(&a, k, m), Admit::No, "{c} behind the help");
        }
        for (k, m) in [
            ch('j'),
            ch('?'),
            ch('q'),
            ch('5'),
            (KeyCode::Esc, KeyModifiers::NONE),
        ] {
            assert_eq!(admit(&a, k, m), Admit::Yes, "{k:?} in the help");
        }
    }

    #[test]
    fn every_row_fits_its_columns_and_says_something() {
        for e in KEY_TABLE {
            assert!(!e.chords.is_empty(), "{} has no chord", e.keys);
            assert!(
                e.keys.chars().count() <= 12,
                "{} is wider than its column",
                e.keys
            );
            if !e.full.is_empty() {
                assert!(!e.short.is_empty(), "{} has no short text", e.keys);
            }
        }
    }

    #[test]
    fn a_quiet_row_has_a_listed_twin() {
        // A quiet row is a second state of a key the help already lists, so
        // every chord it takes is taken by a listed row of an overlapping scope;
        // a moved key's twin is where it acts now, in any scope.
        for q in KEY_TABLE.iter().filter(|e| e.full.is_empty()) {
            for c in q.chords {
                let listed = KEY_TABLE.iter().any(|e| {
                    !e.full.is_empty()
                        && e.chords.contains(c)
                        && (!q.moved_to.is_empty()
                            || std::mem::discriminant(&e.scope) == std::mem::discriminant(&q.scope))
                });
                assert!(listed, "{} {c:?} has no listed row", q.keys);
            }
        }
    }

    #[test]
    fn every_listed_tab_row_has_a_menu_mark() {
        // A tab row the help lists says whether the `:` menu offers it; a
        // window's row or a global one never appears there.
        for e in KEY_TABLE.iter().filter(|e| !e.full.is_empty()) {
            let tab_row = matches!(
                e.scope,
                KeyScope::Tabs(_) | KeyScope::Pages(_) | KeyScope::Topology(_)
            );
            if tab_row {
                assert_ne!(e.menu, MenuMark::Unmarked, "{} ({})", e.keys, e.place());
            } else {
                assert_eq!(e.menu, MenuMark::Unmarked, "{} ({})", e.keys, e.place());
            }
        }
    }

    #[test]
    fn the_menu_lists_commands_of_the_tab_only() {
        let mut a = app();
        a.tab = Tab::Traffic;
        let rows = menu_rows(&a);
        assert!(matches!(
            rows[0],
            MenuRow::List(crate::viewers::ListKind::Ledger)
        ));
        let keys: Vec<&str> = rows
            .iter()
            .filter_map(|r| r.entry())
            .map(|e| e.keys)
            .collect();
        assert_eq!(keys, ["b"]);
        // A movement key is no command.
        a.tab = Tab::Clients;
        assert!(menu_rows(&a)
            .iter()
            .all(|r| !matches!(r, MenuRow::Key(e) if e.menu == MenuMark::Nav)));
    }

    #[test]
    fn the_replay_list_holds_only_replay_keys() {
        let all: usize = table_rows(false).iter().map(|(_, r)| r.len()).sum();
        let replay = table_rows(true);
        let n: usize = replay.iter().map(|(_, r)| r.len()).sum();
        assert!(n > 0 && n < all);
        for (_, rows) in replay {
            for e in rows {
                assert!(
                    e.replay || matches!(e.scope, KeyScope::Replay),
                    "{}",
                    e.keys
                );
            }
        }
        assert!(replay.iter().any(|(h, _)| *h == "REPLAY"));
    }
}
