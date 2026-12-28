//! What each page of the screen answers, for the help's This page section.
//!
//! A page is a tab, a Network sub-page or a Topology view. Its keys are not
//! here: they come from the key table (`keys::page_rows`), so this file holds
//! only what the table cannot say.

use ratatui::crossterm::event::KeyCode;

use crate::app::{App, Tab};
use crate::network::view::{NetworkPage as P, TopoView as T};

/// A page the help can explain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageId {
    /// A tab other than Network.
    Tab(Tab),
    /// Network in its single-page layout.
    Classic,
    /// A Network sub-page other than Topology.
    Net(P),
    /// A view of the Topology sub-page.
    Topo(T),
}

impl PageId {
    /// Every page, in the order of the tab bar and the sub-pages.
    pub fn all() -> Vec<PageId> {
        let mut out = Vec::new();
        for tab in Tab::ALL {
            if tab != Tab::Network {
                out.push(PageId::Tab(tab));
                continue;
            }
            out.push(PageId::Classic);
            out.extend(network_pages());
        }
        out
    }
}

/// The Network pages in the order of the page bar, Topology as its views.
pub fn network_pages() -> Vec<PageId> {
    P::ALL
        .into_iter()
        .flat_map(|p| match p {
            P::Topology => T::ALL.map(PageId::Topo).to_vec(),
            p => vec![PageId::Net(p)],
        })
        .collect()
}

/// One line on what a Network page shows, for the help's list of them.
/// Empty for a page outside that list.
pub fn page_brief(id: PageId) -> &'static str {
    match id {
        PageId::Net(P::Overview) => "reply time, loss, last speed test and radio",
        PageId::Net(P::Latency) => "each reply from one host, and how many are lost",
        PageId::Net(P::Speed) => "download, upload, and the delay while busy",
        PageId::Topo(T::Map) => "what is connected to what",
        PageId::Topo(T::Host) => "this machine's own link and addresses",
        PageId::Topo(T::Path) => "each hop on the way to a host",
        PageId::Net(P::Correlation) => "events beside radio and reply times",
        PageId::Net(P::Diagnostics) => "why a target fails",
        _ => "",
    }
}

/// Put the session on a Network page as the page keys do: the page, the
/// Topology view and the end of Classic. Nothing is measured or sent.
pub fn show_page(a: &mut App, id: PageId) {
    let (page, view) = match id {
        PageId::Net(p) => (p, None),
        PageId::Topo(v) => (P::Topology, Some(v)),
        _ => return,
    };
    a.net.classic = false;
    a.net.page = page.index();
    if let Some(v) = view {
        a.net.topo.view = v;
    }
}

/// The page on screen.
pub fn page_id(a: &App) -> PageId {
    if a.tab != Tab::Network {
        return PageId::Tab(a.tab);
    }
    match a.net.page_kind() {
        _ if a.net.classic => PageId::Classic,
        Some(P::Topology) => PageId::Topo(a.net.topo.view),
        Some(p) => PageId::Net(p),
        None => PageId::Classic,
    }
}

/// Where the page sits, as the help's top line names it.
pub fn you_are_on(id: PageId) -> String {
    let topo = |v: T| match v {
        T::Map => "MAP",
        T::Host => "HOST",
        T::Path => "PATH",
    };
    match id {
        PageId::Tab(t) => t.title().to_string(),
        PageId::Classic => "Network › Classic".to_string(),
        PageId::Net(p) => format!("Network › {}", net_title(p)),
        PageId::Topo(v) => format!("Network › Topology › {}", topo(v)),
    }
}

fn net_title(p: P) -> &'static str {
    match p {
        P::Overview => "Overview",
        P::Latency => "Latency",
        P::Speed => "Speed",
        P::Topology => "Topology",
        P::Correlation => "Correlation",
        P::Diagnostics => "Diagnostics",
    }
}

/// What the help says about one page.
pub struct PageHelp {
    /// The question the page answers.
    pub answer: &'static str,
    /// The task the steps do, drawn beside DO THIS; empty with no steps.
    pub goal: &'static str,
    /// The steps of the page's main task, in order.
    pub steps: &'static [HelpStep],
    /// Why the steps are what they are, drawn dim under them.
    pub why: &'static str,
    /// What a strange reading means: the sign on screen, then its meaning.
    pub odd: &'static [(&'static str, &'static str)],
}

/// One step: the keys as printed, the keys pressed, and what the step does.
/// A step with no key is something the reader does away from the keyboard.
pub struct HelpStep {
    pub keys: &'static str,
    pub press: &'static [StepKey],
    pub text: &'static str,
}

/// A key a step presses.
#[derive(Clone, Copy, Debug)]
pub enum StepKey {
    /// A character as typed.
    Char(char),
    /// A named key.
    Code(KeyCode),
    /// A host typed into the field: the step names an example, a test types
    /// one that never leaves the machine.
    Host,
}

use StepKey::{Char as K, Code as C, Host};

const ENTER: StepKey = C(KeyCode::Enter);
const NONE: PageHelp = PageHelp {
    answer: "",
    goal: "",
    steps: &[],
    why: "",
    odd: &[],
};

/// The pages with steps, and their steps: the six Network pages (Topology as
/// its three views), DNS, Align and Bands.
fn full(id: PageId) -> PageHelp {
    match id {
        PageId::Net(P::Overview) => PageHelp {
            goal: "start a reading from here",
            steps: &[
                HelpStep { keys: "Enter", press: &[ENTER], text: "start a latency run on the selected target" },
                HelpStep { keys: "→", press: &[C(KeyCode::Right)], text: "Latency draws each reply as it comes" },
            ],
            why: "Nothing is measured until a run starts.",
            odd: &[
                ("-", "nothing was measured yet: Enter starts a run"),
                ("saved", "the newest saved speed test, not this moment: T on Speed & Quality runs a new one"),
                ("no samples in the last", "nothing recent on this target: a run fills the trend"),
            ],
            ..NONE
        },
        PageId::Net(P::Latency) => PageHelp {
            goal: "measure outside your LAN",
            steps: &[
                HelpStep { keys: "u", press: &[K('u'), Host], text: "open a new run and type a host, for example 1.1.1.1" },
                HelpStep { keys: "Enter", press: &[ENTER], text: "start the run" },
                HelpStep { keys: "8 m", press: &[K('8'), K('m')], text: "open DNS and time it beside these replies" },
            ],
            why: "The default target is your gateway, so it only times your own network.",
            odd: &[
                ("READY", "no run yet on this target: Enter starts one"),
                (
                    "timeout",
                    "the host may drop ICMP: o tries TCP port 443; a TCP reply does not prove the line is clean",
                ),
                ("spike at the top", "the range leaves it out: f scales to the largest reply"),
            ],
            ..NONE
        },
        PageId::Net(P::Speed) => PageHelp {
            goal: "run a speed test",
            steps: &[
                HelpStep { keys: "T", press: &[K('T')], text: "it asks first: the test spends data" },
                HelpStep { keys: "y", press: &[K('y')], text: "start it" },
                HelpStep { keys: "Esc", press: &[C(KeyCode::Esc)], text: "stop it early if you need to" },
            ],
            why: "Its bytes count in the router's month total.",
            odd: &[
                ("-", "that transfer did not run; it is never drawn as zero"),
                ("partial result", "the run was cut; the figure covers what it measured"),
                ("finish host probes", "a manual probe run is going: x on Latency cancels it"),
                ("PING", "the last p from this machine until the next: replies of sent, loss and the mean, or why it failed"),
            ],
            ..NONE
        },
        PageId::Topo(T::Map) => PageHelp {
            goal: "see how the router is reached",
            steps: &[
                HelpStep { keys: "j k", press: &[K('j')], text: "select a node: the router, a gateway, an interface" },
                HelpStep { keys: "Enter", press: &[ENTER], text: "open its inspector" },
                HelpStep { keys: "b", press: &[K('b')], text: "show what each evidence tag means" },
            ],
            why: "The map is logical: every link says how it is known.",
            odd: &[
                ("unverified", "no evidence links these two nodes; the link is drawn dashed"),
                ("N/M shown", "the group is folded: space opens it"),
                ("unavailable", "this machine could not read one of its tables; the map names it"),
            ],
            ..NONE
        },
        PageId::Topo(T::Host) => PageHelp {
            goal: "check an interface",
            steps: &[
                HelpStep { keys: "j k", press: &[K('j')], text: "select an interface" },
                HelpStep { keys: "Enter", press: &[ENTER], text: "show its exact byte counters" },
                HelpStep { keys: "r", press: &[K('r')], text: "read this machine's tables again" },
            ],
            why: "These figures come from this machine, never from the router.",
            odd: &[(
                "reset",
                "a counter went back or the interface was replaced; it is never drawn as a spike",
            )],
            ..NONE
        },
        PageId::Topo(T::Path) => PageHelp {
            goal: "trace the way out",
            steps: &[
                HelpStep { keys: "n", press: &[K('n')], text: "pick the destination" },
                HelpStep { keys: "g", press: &[K('g')], text: "run tracepath once to it" },
                HelpStep { keys: "x", press: &[K('x')], text: "cancel it if it hangs" },
            ],
            why: "g needs tracepath installed and never runs on its own.",
            odd: &[
                ("partial", "the hops were kept; the target itself did not answer"),
                ("tool unavailable", "tracepath is not installed on this machine"),
                ("no link drawn", "hops are answers to probes; the links between them are not seen"),
            ],
            ..NONE
        },
        PageId::Net(P::Correlation) => PageHelp {
            goal: "line up a drop with the radio",
            steps: &[
                HelpStep { keys: ": Enter Enter", press: &[K(':'), ENTER, ENTER], text: "start the selected target from TARGETS" },
                HelpStep { keys: "f", press: &[K('f')], text: "show one kind of event" },
                HelpStep { keys: "< >", press: &[K('>')], text: "walk to an event: the window follows it" },
            ],
            why: "Two things at the same time do not mean one caused the other.",
            odd: &[
                ("no data: SINR", "that lane had nothing in the window; its rows go to the others"),
                ("nearest outside", "no event in the window: the list names the closest one"),
            ],
            ..NONE
        },
        PageId::Net(P::Diagnostics) => PageHelp {
            goal: "find why a target fails",
            steps: &[
                HelpStep { keys: ": Enter Enter", press: &[K(':'), ENTER, ENTER], text: "start the selected target from TARGETS" },
                HelpStep { keys: "a", press: &[K('a')], text: "where both do not fit, swap the activity and the attempts list" },
                HelpStep { keys: "x", press: &[K('x')], text: "cancel the run" },
            ],
            why: "Each protocol defines its own loss; a local drop is never loss.",
            odd: &[
                ("not delivered", "this machine's queue overflowed; it is not packet loss"),
                ("permission denied", "this machine did not let ping run"),
                ("tool unavailable", "ping is not installed on this machine"),
            ],
            ..NONE
        },
        PageId::Tab(Tab::Dns) => PageHelp {
            goal: "time your DNS",
            steps: &[
                HelpStep { keys: "m", press: &[K('m')], text: "time this machine's DNS server; only this key sends queries" },
                HelpStep { keys: "x", press: &[K('x')], text: "stop early; the last result stays" },
            ],
            why: "The verdict compares DNS with the replies of an outside Latency target.",
            odd: &[
                ("no network reading", "no outside target was measured: run Latency on an outside host"),
                ("local reading only", "only hosts inside your network replied"),
                ("hides its DNS setting", "the firmware does not offer it: d and z do nothing here"),
            ],
            ..NONE
        },
        PageId::Tab(Tab::Align) => PageHelp {
            goal: "aim the antenna",
            steps: &[
                HelpStep { keys: "", press: &[], text: "turn or move the router a little, then hold it still" },
                HelpStep { keys: "h", press: &[K('h')], text: "compare positions on the whole SINR range" },
                HelpStep { keys: "d", press: &[K('d')], text: "read the cells on file and the statistics" },
            ],
            why: "The direction compares the window now with the window before it.",
            odd: &[
                ("need N s more", "the window is still filling: hold still and wait"),
                ("peak cleared", "the router changed cell, so the old peak no longer compares"),
                ("no SINR read in", "the router sent no SINR in this window"),
            ],
            ..NONE
        },
        PageId::Tab(Tab::Bands) => PageHelp {
            goal: "allow only some bands",
            steps: &[
                HelpStep { keys: "j k", press: &[K('j')], text: "move to a band" },
                HelpStep { keys: "space", press: &[K(' ')], text: "tick or untick it" },
                HelpStep { keys: "a", press: &[K('a')], text: "review what the write changes" },
                HelpStep { keys: "y", press: &[K('y')], text: "send it; it is read back to verify" },
            ],
            why: "The link drops while the router moves to the new bands.",
            odd: &[
                ("carries the link", "your ticks leave out the band in use: the link will move"),
                ("writes are off", "start routwatch with --allow-write to send"),
            ],
            ..NONE
        },
        _ => NONE,
    }
}

/// The help of a page.
pub fn page_help(id: PageId) -> PageHelp {
    let answer = match id {
        PageId::Tab(Tab::Dashboard) => {
            "How is the router doing right now: the link, the traffic and the clients on one screen?"
        }
        PageId::Tab(Tab::Bands) => "Which bands may the router use, and what will an apply change?",
        PageId::Tab(Tab::Traffic) => {
            "How much data has the router moved against your budget, and which DNS does it hand out?"
        }
        PageId::Tab(Tab::Clients) => {
            "Which devices are on the router's network, by name, address and band?"
        }
        PageId::Tab(Tab::Sms) => "What is in the SIM's inbox, and which messages are read?",
        PageId::Tab(Tab::Device) => {
            "What is this router, its SIM and its Wi-Fi, and how do you restart or renew it?"
        }
        PageId::Tab(Tab::Dns) => {
            "How fast does this machine's DNS answer, and which DNS does the router hand out?"
        }
        PageId::Tab(Tab::Signal) => "How does the link read now and over the last minutes?",
        PageId::Tab(Tab::Align) => "Is the antenna getting better or worse than a moment ago?",
        PageId::Tab(Tab::Network) | PageId::Classic => {
            "How do reply time, speed and the link look together, in the single-page layout?"
        }
        PageId::Net(P::Overview) => {
            "How is the connection right now: reply time, loss, the last speed test and the radio?"
        }
        PageId::Net(P::Latency) => {
            "How long does a reply take, and how many are lost, from this machine to one host?"
        }
        PageId::Net(P::Speed) => {
            "How fast is the link through this machine, and how much does the reply time grow under load?"
        }
        PageId::Net(P::Correlation) => {
            "Did a change on the radio come at the same time as a change in reply time?"
        }
        PageId::Net(P::Diagnostics) => {
            "Why does a target fail: which outcomes, how often, and under which timeout?"
        }
        PageId::Net(P::Topology) | PageId::Topo(T::Map) => {
            "What sits between this machine and the internet, and how is each link known?"
        }
        PageId::Topo(T::Host) => {
            "Which interfaces does this machine have, and how much does each one carry?"
        }
        PageId::Topo(T::Path) => {
            "Which hops lead from this machine to the target, and how is each one known?"
        }
    };
    PageHelp { answer, ..full(id) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::View;

    fn app() -> App {
        App::new(
            crate::theme::by_name("dark"),
            crate::theme::GraphStyle::Braille,
            View::Full,
            100,
            2000,
        )
    }

    /// A session on `id`, help closed.
    fn on(id: PageId) -> App {
        let mut a = app();
        match id {
            PageId::Tab(t) => a.select_tab(t),
            PageId::Classic => {
                a.select_tab(Tab::Network);
                a.net.classic = true;
            }
            PageId::Net(p) => {
                a.select_tab(Tab::Network);
                a.net.classic = false;
                a.net.page = P::ALL.iter().position(|x| *x == p).unwrap();
            }
            PageId::Topo(v) => {
                a.select_tab(Tab::Network);
                a.net.classic = false;
                a.net.page = P::ALL.iter().position(|x| *x == P::Topology).unwrap();
                a.net.topo.view = v;
            }
        }
        a
    }

    /// Every page answers one question, and `page_id` finds the page a
    /// session is on.
    #[test]
    fn every_page_has_an_answer() {
        for id in PageId::all() {
            let a = on(id);
            assert_eq!(page_id(&a), id);
            let h = page_help(id);
            assert!(h.answer.ends_with('?'), "{id:?}: {}", h.answer);
            assert!(!you_are_on(id).is_empty());
        }
    }

    /// Every key This page prints answers on that page: it is an active row
    /// of the key table there, in the full view, with the help closed.
    #[test]
    fn this_page_lists_only_active_keys() {
        for id in PageId::all() {
            let a = on(id);
            let rows = crate::keys::page_rows(&a);
            assert!(!rows.is_empty(), "{id:?} lists no key");
            for e in rows {
                assert!(
                    crate::keys::active(&a).any(|x| std::ptr::eq(x, e)),
                    "{id:?}: {} is not active there",
                    e.keys
                );
            }
        }
    }
}
