//! What each figure and state on screen means, for the help's Metrics
//! section.
//!
//! A sentence that names a limit is written from that limit: the help passes
//! [`Limits::CODE`], built from the constants the code judges by, so a changed
//! limit changes the text and no limit is typed here.

use crate::help_pages::PageId;

/// A group of the Metrics list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MetricGroup {
    Radio,
    Network,
    Dns,
    States,
}

impl MetricGroup {
    pub fn title(self) -> &'static str {
        match self {
            MetricGroup::Radio => "RADIO",
            MetricGroup::Network => "NETWORK",
            MetricGroup::Dns => "DNS",
            MetricGroup::States => "STATES",
        }
    }
}

/// One entry of the Metrics list: a figure or a state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MetricId {
    Sinr,
    Rsrp,
    Rsrq,
    Rssi,
    Rtt,
    P50,
    P95,
    P99,
    Jitter,
    Loss,
    Repeated,
    NewNames,
    Confidence,
    Missing,
    Stale,
    Refused,
    Unverified,
    Timeout,
    LocalDrop,
}

impl MetricId {
    /// Every entry, in the order the list draws them.
    pub const ALL: &'static [MetricId] = &[
        MetricId::Sinr,
        MetricId::Rsrp,
        MetricId::Rsrq,
        MetricId::Rssi,
        MetricId::Rtt,
        MetricId::P50,
        MetricId::P95,
        MetricId::P99,
        MetricId::Jitter,
        MetricId::Loss,
        MetricId::Repeated,
        MetricId::NewNames,
        MetricId::Confidence,
        MetricId::Missing,
        MetricId::Stale,
        MetricId::Refused,
        MetricId::Unverified,
        MetricId::Timeout,
        MetricId::LocalDrop,
    ];

    /// The name the list prints, as the pages print it.
    pub fn name(self) -> &'static str {
        match self {
            MetricId::Sinr => "SINR",
            MetricId::Rsrp => "RSRP",
            MetricId::Rsrq => "RSRQ",
            MetricId::Rssi => "RSSI",
            MetricId::Rtt => "RTT",
            MetricId::P50 => "P50",
            MetricId::P95 => "P95",
            MetricId::P99 => "P99",
            MetricId::Jitter => "jitter",
            MetricId::Loss => "loss",
            MetricId::Repeated => "repeated name",
            MetricId::NewNames => "new names",
            MetricId::Confidence => "confidence",
            MetricId::Missing => "-",
            MetricId::Stale => "stale",
            MetricId::Refused => "refused",
            MetricId::Unverified => "unverified",
            MetricId::Timeout => "timeout",
            MetricId::LocalDrop => "not delivered",
        }
    }

    pub fn group(self) -> MetricGroup {
        use MetricId::*;
        match self {
            Sinr | Rsrp | Rsrq | Rssi => MetricGroup::Radio,
            Rtt | P50 | P95 | P99 | Jitter | Loss => MetricGroup::Network,
            Repeated | NewNames | Confidence => MetricGroup::Dns,
            Missing | Stale | Refused | Unverified | Timeout | LocalDrop => MetricGroup::States,
        }
    }

    /// One line for the list of a page's numbers.
    pub fn brief(self) -> &'static str {
        match self {
            MetricId::Sinr => "signal above noise and interference",
            MetricId::Rsrp => "strength of the cell's reference signal",
            MetricId::Rsrq => "quality of that signal; falls as the cell fills",
            MetricId::Rssi => "all power on the channel, wanted or not",
            MetricId::Rtt => "time to one reply and back",
            MetricId::P50 => "half the replies were faster",
            MetricId::P95 => "the slow end, without the rarest replies",
            MetricId::P99 => "the slowest replies but the very last",
            MetricId::Jitter => "how much one reply differs from the next",
            MetricId::Loss => "attempts that got no reply",
            MetricId::Repeated => "one name asked again and again",
            MetricId::NewNames => "names the resolver has not seen",
            MetricId::Confidence => "how sure the DNS sentence is",
            MetricId::Missing => "no value: never drawn as zero",
            MetricId::Stale => "the router stopped answering reads",
            MetricId::Refused => "asked, and the other side said no",
            MetricId::Unverified => "a link no evidence confirms",
            MetricId::Timeout => "sent, never answered",
            MetricId::LocalDrop => "dropped on this machine, not lost",
        }
    }
}

/// The STATES entry a sign of IF IT LOOKS WRONG explains, if any.
pub fn state_of_sign(sign: &str) -> Option<MetricId> {
    MetricId::ALL
        .iter()
        .copied()
        .filter(|m| m.group() == MetricGroup::States)
        .find(|m| m.name() == sign)
}

/// The numbers a page draws, for its NUMBERS HERE block: a value or a panel
/// of the figure's series, with full data at the page's widest size.
pub fn numbers_on(id: PageId) -> &'static [MetricId] {
    use crate::app::Tab;
    use crate::network::view::{NetworkPage as P, TopoView as T};
    use MetricId::*;
    match id {
        PageId::Tab(Tab::Dashboard) => &[Sinr, Rsrp, Rsrq, Rtt, P50, P95],
        PageId::Tab(Tab::Bands) => &[Sinr, Rsrp],
        PageId::Tab(Tab::Signal) => &[Sinr, Rsrp, Rsrq, Rssi],
        PageId::Tab(Tab::Align) => &[Sinr, Rsrp, Rsrq],
        PageId::Tab(Tab::Dns) => &[Sinr, Rsrp, Repeated, NewNames, Confidence],
        PageId::Classic => &[Rsrp],
        PageId::Net(P::Overview) => &[Sinr, Rtt, P50, P95, Jitter, Loss],
        PageId::Net(P::Latency) => &[Rtt, P50, P95, P99, Jitter, Loss],
        PageId::Net(P::Speed) => &[P50],
        PageId::Net(P::Correlation) => &[Sinr, Rsrp, Rsrq, Rtt, Jitter],
        PageId::Net(P::Diagnostics) => &[Sinr, Rtt, P50, P95, Loss],
        PageId::Topo(T::Path) => &[P50],
        _ => &[],
    }
}

/// The word `page` prints for `id`: the Dashboard spells RTT `latency`.
pub fn name_on(id: MetricId, page: PageId) -> &'static str {
    match (id, page) {
        (MetricId::Rtt, PageId::Tab(crate::app::Tab::Dashboard)) => "latency",
        _ => id.name(),
    }
}

/// A page as a sentence names it: where the help's top line says the reader
/// is, read as one name.
pub fn page_label(page: PageId) -> String {
    crate::help_pages::you_are_on(page).replace(" › ", " ")
}

/// Where a figure shows: every page whose NUMBERS HERE lists it, and the
/// word a page uses when it is not the figure's own name.
fn shown_on(id: MetricId) -> String {
    PageId::all()
        .into_iter()
        .filter(|p| numbers_on(*p).contains(&id))
        .map(|p| match name_on(id, p) {
            word if word == id.name() => page_label(p),
            word => format!("{} (as {word})", page_label(p)),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// The limits the sentences are written from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    /// Good from, then fair from, for each radio figure.
    pub rsrp: (f32, f32),
    pub rsrq: (f32, f32),
    pub sinr: (f32, f32),
    pub rssi: (f32, f32),
    pub p95_min: u32,
    pub p99_min: u32,
    pub dns_window_ms: u64,
    pub dns_min_replies: usize,
    pub dns_slow_ms: f64,
    pub dns_slow_ratio: f64,
    pub dns_sure_answers: usize,
}

impl Limits {
    /// The limits this build judges by.
    pub const CODE: Limits = {
        use crate::network::dns as d;
        use crate::radio as r;
        Limits {
            rsrp: (r::RSRP_GOOD_DBM, r::RSRP_FAIR_DBM),
            rsrq: (r::RSRQ_GOOD_DB, r::RSRQ_FAIR_DB),
            sinr: (r::SINR_GOOD_DB, r::SINR_FAIR_DB),
            rssi: (r::RSSI_GOOD_DBM, r::RSSI_FAIR_DBM),
            p95_min: crate::network::stats::P95_MIN_REPLIES,
            p99_min: crate::network::stats::P99_MIN_REPLIES,
            dns_window_ms: d::WINDOW_MS,
            dns_min_replies: d::MIN_REPLIES,
            dns_slow_ms: d::SLOW_MS,
            dns_slow_ratio: d::SLOW_RATIO,
            dns_sure_answers: d::SURE_ANSWERS,
        }
    };
}

/// The explanation of one entry. Every field is filled.
#[derive(Clone, Debug, PartialEq)]
pub struct MetricHelp {
    /// What it measures.
    pub measures: String,
    /// Its unit, or what kind of thing it is.
    pub unit: &'static str,
    /// How to read it.
    pub read: String,
    /// What a missing value means.
    pub absent: String,
    /// Where it shows.
    pub shown: String,
}

/// A number as a sentence spells it: no trailing `.0`.
fn num(v: f64) -> String {
    if v.fract() == 0.0 {
        format!("{v:.0}")
    } else {
        format!("{v}")
    }
}

/// A time window in the largest whole unit.
fn span(ms: u64) -> String {
    if ms.is_multiple_of(60_000) {
        format!("{} min", ms / 60_000)
    } else if ms.is_multiple_of(1_000) {
        format!("{} s", ms / 1_000)
    } else {
        format!("{ms} ms")
    }
}

const BANDS: &str = "These are display bands of this tool, not a 3GPP rule.";
const NO_ZERO: &str = "A missing value is drawn as -, never as zero.";

fn radio_read(unit: &str, (good, fair): (f32, f32)) -> String {
    format!(
        "Higher is better: good from {} {unit}, fair from {} {unit}, poor below. {BANDS}",
        num(f64::from(good)),
        num(f64::from(fair))
    )
}

fn dns_rule(l: &Limits) -> String {
    format!(
        "DNS reads slow when the median of the new names is above {} ms and over {} times \
         the network's median, taken from an outside Latency target with {} replies or more \
         within {} of the run. These limits are provisional: they rest on one measurement \
         of one mobile network.",
        num(l.dns_slow_ms),
        num(l.dns_slow_ratio),
        l.dns_min_replies,
        span(l.dns_window_ms)
    )
}

/// The explanation of `id`, written from `l`.
pub fn metric_help(id: MetricId, l: &Limits) -> MetricHelp {
    let s = |t: &str| t.to_string();
    let radio_absent =
        s("The router sent no reading for it. A missing value is drawn as -, never as zero.");
    let rtt_absent = s("No reply came back, or nothing was measured yet: - stands in its place.");
    match id {
        MetricId::Sinr => MetricHelp {
            measures: s("How far the wanted signal stands above noise and interference from other cells. It limits speed more than strength does."),
            unit: "dB",
            read: radio_read("dB", l.sinr),
            absent: radio_absent,
            shown: shown_on(id),
        },
        MetricId::Rsrp => MetricHelp {
            measures: s("The power of the serving cell's reference signal as the router hears it: how strong the cell is, not how clean."),
            unit: "dBm",
            read: radio_read("dBm", l.rsrp),
            absent: radio_absent,
            shown: shown_on(id),
        },
        MetricId::Rsrq => MetricHelp {
            measures: s("The reference signal against all power on the channel. It falls when the cell is busy or other cells are loud."),
            unit: "dB",
            read: radio_read("dB", l.rsrq),
            absent: radio_absent,
            shown: shown_on(id),
        },
        MetricId::Rssi => MetricHelp {
            measures: s("All power the router receives on the channel: the cell, its neighbours and noise together."),
            unit: "dBm",
            read: radio_read("dBm", l.rssi),
            absent: radio_absent,
            shown: shown_on(id),
        },
        MetricId::Rtt => MetricHelp {
            measures: s("Round-trip time: from this machine sending one probe to its reply arriving, over the whole path."),
            unit: "ms",
            read: s("Lower is better. A single high reply is common; a high run of them is the path."),
            absent: rtt_absent,
            shown: shown_on(id),
        },
        MetricId::P50 => MetricHelp {
            measures: s("The median reply time in the window: half the replies were faster."),
            unit: "ms",
            read: s("The usual reply time. Compare it with P95 to see how far the slow end strays."),
            absent: rtt_absent,
            shown: shown_on(id),
        },
        MetricId::P95 => MetricHelp {
            measures: s("The reply time that only one reply in twenty exceeds: the slow end without the rarest replies."),
            unit: "ms",
            read: format!(
                "Shown from {} replies in the window; with fewer it would be one of the top two replies and say nothing a maximum does not.",
                l.p95_min
            ),
            absent: format!("Below {} replies the page prints n<{} in its place.", l.p95_min, l.p95_min),
            shown: shown_on(id),
        },
        MetricId::P99 => MetricHelp {
            measures: s("The reply time that only one reply in a hundred exceeds."),
            unit: "ms",
            read: format!(
                "Shown from {} replies in the window; with fewer it would be the maximum itself.",
                l.p99_min
            ),
            absent: format!("Below {} replies the page prints n<{} in its place.", l.p99_min, l.p99_min),
            shown: shown_on(id),
        },
        MetricId::Jitter => MetricHelp {
            measures: s("The mean difference between one reply time and the next in the window. A pair broken by a missing reply is skipped; it is a plain average, not the smoothed estimate RTP uses."),
            unit: "ms",
            read: s("Lower is steadier. Calls and games feel jitter before they feel a high RTT."),
            absent: s("No two replies in a row in the window: there is no difference to take."),
            shown: shown_on(id),
        },
        MetricId::Loss => MetricHelp {
            measures: s("The share of ICMP attempts that got no reply in the window."),
            unit: "%",
            read: s("Some hosts drop ICMP on purpose: a loss on one host with TCP replies on the same host is that host, not the line."),
            absent: s("TCP probes have no loss figure: they count refused and timed out attempts instead."),
            shown: shown_on(id),
        },
        MetricId::Repeated => MetricHelp {
            measures: s("The median answer time for one name asked over and over: what the resolver's cache answers in."),
            unit: "ms",
            read: dns_rule(l),
            absent: s("Too few answers came back for a median: the run reads not enough replies."),
            shown: shown_on(id),
        },
        MetricId::NewNames => MetricHelp {
            measures: s("The median answer time for names the resolver has not seen: the cache plus the lookup behind it."),
            unit: "ms",
            read: dns_rule(l),
            absent: s("Too few answers came back for a median, or the names look cached and say nothing new."),
            shown: shown_on(id),
        },
        MetricId::Confidence => MetricHelp {
            measures: s("How sure the DNS sentence is: HIGH or LOW, with the first reason when it is LOW."),
            unit: "HIGH or LOW",
            read: format!(
                "HIGH needs {} answers or more in each group, new names that do not look cached, and the quartiles of the new names agreeing with their median. {}",
                l.dns_sure_answers,
                dns_rule(l)
            ),
            absent: s("No confidence is given when nothing is judged: no answer, errors only, or no network reading to compare with."),
            shown: shown_on(id),
        },
        MetricId::Missing => MetricHelp {
            measures: s("A value that was not read or not measured."),
            unit: "a state",
            read: s(NO_ZERO),
            absent: s("It is itself the sign of a missing value."),
            shown: s("every page"),
        },
        MetricId::Stale => MetricHelp {
            measures: s("The newest radio read is several refresh periods old: the router stopped answering."),
            unit: "a state",
            read: s("The figures on screen are the last ones read, not the link now."),
            absent: s("Fresh reads print no mark."),
            shown: s("the header, Network Overview, Diagnostics"),
        },
        MetricId::Refused => MetricHelp {
            measures: s("The other side answered no: the router refused a read, or a host refused a TCP connection."),
            unit: "a state",
            read: s("A TCP refusal is a reply: the path works and the port is closed."),
            absent: s("Without a refusal nothing is printed."),
            shown: s("Device, Network Latency, Overview, Diagnostics"),
        },
        MetricId::Unverified => MetricHelp {
            measures: s("A link on the map that no evidence connects."),
            unit: "a state",
            read: s("The link is drawn dashed: it is a guess from the layout, not a measurement."),
            absent: s("A link with evidence is drawn solid."),
            shown: s("Network Topology"),
        },
        MetricId::Timeout => MetricHelp {
            measures: s("A probe or a query that was sent and never answered in its time."),
            unit: "a state",
            read: s("It counts as loss on ICMP; on TCP the host may simply drop the port."),
            absent: s("An answered attempt is a reply, not a timeout."),
            shown: s("Network Latency, Diagnostics, Topology, DNS"),
        },
        MetricId::LocalDrop => MetricHelp {
            measures: s("Samples this machine's own queue could not take."),
            unit: "a count",
            read: s("It is not packet loss: the network never saw them."),
            absent: s("No local drop prints nothing."),
            shown: s("Network Diagnostics"),
        },
    }
}

/// The list in its groups, in the order the help draws it.
pub fn metric_list() -> Vec<(MetricGroup, Vec<MetricId>)> {
    let mut out: Vec<(MetricGroup, Vec<MetricId>)> = Vec::new();
    for id in MetricId::ALL {
        match out.last_mut() {
            Some((g, ids)) if *g == id.group() => ids.push(*id),
            _ => out.push((id.group(), vec![*id])),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A limit set whose every spelling is `7777`: removing that leaves no
    /// digit that came from a limit.
    const MARK: Limits = Limits {
        rsrp: (7777.0, -7777.0),
        rsrq: (7777.0, -7777.0),
        sinr: (7777.0, -7777.0),
        rssi: (7777.0, -7777.0),
        p95_min: 7777,
        p99_min: 7777,
        dns_window_ms: 7777 * 60_000,
        dns_min_replies: 7777,
        dns_slow_ms: 7777.0,
        dns_slow_ratio: 7777.0,
        dns_sure_answers: 7777,
    };

    fn fields(h: &MetricHelp) -> [&str; 5] {
        [&h.measures, h.unit, &h.read, &h.absent, &h.shown]
    }

    #[test]
    fn every_metric_has_a_full_explanation() {
        for id in MetricId::ALL {
            let h = metric_help(*id, &Limits::CODE);
            for f in fields(&h) {
                assert!(!f.trim().is_empty(), "{id:?} has an empty field");
            }
            assert!(!id.brief().is_empty(), "{id:?}");
        }
        let groups: Vec<_> = metric_list().iter().map(|(g, _)| g.title()).collect();
        assert_eq!(groups, ["RADIO", "NETWORK", "DNS", "STATES"]);
    }

    /// A sentence with a limit is written from it: other limits, other text,
    /// and the code's own limits appear in the help's text.
    #[test]
    fn a_limit_change_changes_the_text() {
        let limited = [
            MetricId::Sinr,
            MetricId::Rsrp,
            MetricId::Rsrq,
            MetricId::Rssi,
            MetricId::P95,
            MetricId::P99,
            MetricId::Repeated,
            MetricId::NewNames,
            MetricId::Confidence,
        ];
        for id in limited {
            assert_ne!(
                metric_help(id, &Limits::CODE),
                metric_help(id, &MARK),
                "{id:?} ignores its limits"
            );
        }
        let rsrp = metric_help(MetricId::Rsrp, &Limits::CODE).read;
        assert!(rsrp.contains(&num(f64::from(crate::radio::RSRP_GOOD_DBM))));
        assert!(rsrp.contains(&num(f64::from(crate::radio::RSRP_FAIR_DBM))));
        let p95 = metric_help(MetricId::P95, &Limits::CODE).read;
        assert!(p95.contains(&crate::network::stats::P95_MIN_REPLIES.to_string()));
        let dns = metric_help(MetricId::Repeated, &Limits::CODE).read;
        assert!(dns.contains(&num(crate::network::dns::SLOW_MS)), "{dns}");
    }

    /// Every digit in the explanations comes from a limit: with each limit
    /// spelled `7777`, removing that spelling leaves no digit outside the
    /// names that carry one.
    #[test]
    fn no_limit_number_is_typed() {
        for id in MetricId::ALL {
            let h = metric_help(*id, &MARK);
            for f in fields(&h).into_iter().chain([id.brief()]) {
                let mut rest = f.replace("7777", "");
                for name in ["3GPP", "P50", "P95", "P99"] {
                    rest = rest.replace(name, "");
                }
                assert!(
                    !rest.chars().any(|c| c.is_ascii_digit()),
                    "{id:?} types a number: {f:?}"
                );
            }
        }
    }
}
