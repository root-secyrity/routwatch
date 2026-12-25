//! What each page of the screen answers, for the help's This page section.
//!
//! A page is a tab, a Network sub-page or a Topology view. Its keys are not
//! here: they come from the key table (`keys::page_rows`), so this file holds
//! only what the table cannot say.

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
            for p in P::ALL {
                if p == P::Topology {
                    out.extend([T::Map, T::Host, T::Path].map(PageId::Topo));
                } else {
                    out.push(PageId::Net(p));
                }
            }
        }
        out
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
    PageHelp { answer }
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
