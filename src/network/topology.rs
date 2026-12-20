//! The logical topology the Network page draws: nodes with the evidence that
//! put them there, and edges that say how a relation is known.
//!
//! A relation is only as strong as its evidence. Two devices sharing an
//! address range are not linked; the managed CPE is the host's gateway only
//! when the addresses match, and even then the link is logical, since a
//! firewall can sit between; a neighbour entry proves a past answer, not
//! that the device answers now. Nothing here is a physical map.
use super::host::{HostFacts, IfKind, NeighState};
use std::net::IpAddr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Evidence {
    /// Read from this host's own tables.
    Observed,
    RouterReported,
    /// A probe from this host measured it.
    Measured,
    /// Inferred from matching facts, such as two equal addresses.
    Logical,
    Unverified,
    Stale,
    Unavailable,
}

impl Evidence {
    pub fn label(self) -> &'static str {
        match self {
            Evidence::Observed => "observed",
            Evidence::RouterReported => "router",
            Evidence::Measured => "measured",
            Evidence::Logical => "logical",
            Evidence::Unverified => "unverified",
            Evidence::Stale => "stale",
            Evidence::Unavailable => "unavailable",
        }
    }

    pub const ALL: [Evidence; 7] = [
        Evidence::Observed,
        Evidence::RouterReported,
        Evidence::Measured,
        Evidence::Logical,
        Evidence::Unverified,
        Evidence::Stale,
        Evidence::Unavailable,
    ];

    pub fn meaning(self) -> &'static str {
        match self {
            Evidence::Observed => "read from this host's route, interface or neighbour tables",
            Evidence::RouterReported => "listed by the managed CPE's API",
            Evidence::Measured => "a probe from this host reached it",
            Evidence::Logical => "inferred from matching facts, not observed as a link",
            Evidence::Unverified => "no evidence links these two",
            Evidence::Stale => "last read is older than the refresh window",
            Evidence::Unavailable => "the source could not be read",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeKind {
    Host,
    Interface,
    Gateway,
    Neighbor,
    Cpe,
    WiredClient,
    WirelessClient,
    Radio,
    Operator,
    Target,
    /// A collapsible list of nodes of one kind.
    Group,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    /// Stable across refreshes: the kind and the address or name.
    pub id: String,
    pub kind: NodeKind,
    pub label: String,
    pub detail: String,
    pub parent: Option<usize>,
    /// How the edge from the parent is known.
    pub evidence: Evidence,
    pub note: String,
}

/// What the managed CPE reports, already reduced to what the map may show:
/// labels and addresses, never a hardware address.
#[derive(Debug, Clone, Default)]
pub struct RouterFacts {
    pub addr: Option<IpAddr>,
    pub name: Option<String>,
    pub stale: bool,
    pub radio: Option<String>,
    pub operator: Option<String>,
    /// Label and address of each Wi-Fi client.
    pub wireless: Vec<(String, Option<String>)>,
    /// `None` when the wired list was not read.
    pub wired: Option<Vec<(String, Option<String>)>>,
}

/// A target this host measured: host text and last outcome label.
#[derive(Debug, Clone)]
pub struct TargetFact {
    pub host: String,
    pub last: Option<&'static str>,
}

#[derive(Debug, Clone, Default)]
pub struct Topology {
    pub nodes: Vec<Node>,
}

impl Topology {
    #[allow(clippy::too_many_arguments)]
    fn push(
        &mut self,
        parent: Option<usize>,
        kind: NodeKind,
        id: String,
        label: String,
        detail: String,
        evidence: Evidence,
        note: impl Into<String>,
    ) -> usize {
        self.nodes.push(Node {
            id,
            kind,
            label,
            detail,
            parent,
            evidence,
            note: note.into(),
        });
        self.nodes.len() - 1
    }

    pub fn children(&self, i: usize) -> impl Iterator<Item = usize> + '_ {
        self.nodes
            .iter()
            .enumerate()
            .filter(move |(_, n)| n.parent == Some(i))
            .map(|(j, _)| j)
    }

    pub fn find(&self, id: &str) -> Option<usize> {
        self.nodes.iter().position(|n| n.id == id)
    }

    /// The chain from the root down to `i`.
    pub fn path_to(&self, mut i: usize) -> Vec<usize> {
        let mut v = vec![i];
        while let Some(p) = self.nodes[i].parent {
            v.push(p);
            i = p;
        }
        v.reverse();
        v
    }

    pub fn build(
        host: Option<&HostFacts>,
        router: Option<&RouterFacts>,
        targets: &[TargetFact],
    ) -> Topology {
        let mut t = Topology::default();
        let root = t.push(
            None,
            NodeKind::Host,
            "host".into(),
            "This host".into(),
            match host {
                Some(h) => {
                    let mut v = Vec::new();
                    if !h.missing.is_empty() {
                        v.push(format!("unread: {}", h.missing.join(", ")));
                    }
                    if !h.truncated.is_empty() {
                        let s: Vec<&str> = h.truncated.iter().map(|x| x.0.as_str()).collect();
                        v.push(format!("cut short: {}", s.join(", ")));
                    }
                    v.join("  ")
                }
                None => "host tables not read".into(),
            },
            if host.is_some() {
                Evidence::Observed
            } else {
                Evidence::Unavailable
            },
            "",
        );
        let cpe_addr = router.and_then(|r| r.addr);
        let mut cpe_parent: Option<(usize, Evidence, &'static str)> = None;
        if let Some(h) = host {
            let mut ifaces: Vec<_> = h
                .interfaces
                .iter()
                .filter(|i| i.kind != IfKind::Loopback)
                .collect();
            // Up interfaces first, then by name: a stable order.
            ifaces.sort_by_key(|i| (i.state.as_deref() != Some("up"), i.name.clone()));
            for i in ifaces {
                let mut detail = format!(
                    "{} {}  MTU {}",
                    i.kind.label(),
                    i.state.as_deref().unwrap_or("state unknown"),
                    i.mtu.map_or("unknown".into(), |m| m.to_string())
                );
                if let Some(a) = i.v4.first() {
                    detail += &format!("  {a}");
                }
                if let Some(m) = &i.master {
                    detail += &format!("  port of {m}");
                }
                let at = t.push(
                    Some(root),
                    NodeKind::Interface,
                    format!("if:{}", i.name),
                    i.name.clone(),
                    detail,
                    Evidence::Observed,
                    "interface table",
                );
                let mut gws: Vec<_> = h
                    .routes4
                    .iter()
                    .filter(|r| r.up && r.iface == i.name && r.is_default())
                    .filter_map(|r| r.gateway.map(|g| (IpAddr::V4(g), r.metric)))
                    .collect();
                gws.extend(
                    h.routes6
                        .iter()
                        .filter(|r| r.iface == i.name && r.is_default())
                        .filter_map(|r| r.gateway.map(|g| (IpAddr::V6(g), r.metric))),
                );
                for (gw, metric) in gws {
                    let g = t.push(
                        Some(at),
                        NodeKind::Gateway,
                        format!("gw:{gw}"),
                        format!("Gateway {gw}"),
                        format!("default route, metric {metric}"),
                        Evidence::Observed,
                        "default route",
                    );
                    if cpe_addr == Some(gw) {
                        cpe_parent =
                            Some((g, Evidence::Logical, "same address as the managed CPE"));
                    }
                }
                let neigh: Vec<_> = h
                    .neighbors
                    .iter()
                    .filter(|n| n.iface == i.name)
                    .filter(|n| !t.nodes.iter().any(|x| x.id == format!("gw:{}", n.ip)))
                    .collect();
                if cpe_parent.is_none() {
                    if let Some(n) = neigh.iter().find(|n| Some(n.ip) == cpe_addr) {
                        let _ = n;
                        cpe_parent = Some((
                            at,
                            Evidence::Observed,
                            "neighbour entry on this interface (a past answer)",
                        ));
                    }
                }
                let neigh: Vec<_> = neigh
                    .into_iter()
                    .filter(|n| Some(n.ip) != cpe_addr)
                    .collect();
                if !neigh.is_empty() {
                    let g = t.push(
                        Some(at),
                        NodeKind::Group,
                        format!("grp:neigh:{}", i.name),
                        "Neighbours".into(),
                        String::new(),
                        Evidence::Observed,
                        "neighbour table",
                    );
                    for n in neigh {
                        t.push(
                            Some(g),
                            NodeKind::Neighbor,
                            format!("nb:{}", n.ip),
                            n.ip.to_string(),
                            match n.state {
                                NeighState::Resolved => "resolved once, may be gone".into(),
                                NeighState::Incomplete => "no answer recorded".into(),
                            },
                            Evidence::Observed,
                            "neighbour table",
                        );
                    }
                }
            }
        }
        if let Some(r) = router {
            let (parent, ev, note) = cpe_parent.unwrap_or((
                root,
                Evidence::Unverified,
                "no route or neighbour entry links this host to the CPE",
            ));
            let cpe = t.push(
                Some(parent),
                NodeKind::Cpe,
                "cpe".into(),
                r.name.clone().unwrap_or_else(|| "Managed CPE".into()),
                r.addr.map_or("address unknown".into(), |a| a.to_string()),
                ev,
                note,
            );
            let router_ev = if r.stale {
                Evidence::Stale
            } else {
                Evidence::RouterReported
            };
            let radio = t.push(
                Some(cpe),
                NodeKind::Radio,
                "radio".into(),
                "Mobile radio".into(),
                r.radio.clone().unwrap_or_else(|| "not reported".into()),
                if r.radio.is_some() {
                    router_ev
                } else {
                    Evidence::Unavailable
                },
                "router API",
            );
            t.push(
                Some(radio),
                NodeKind::Operator,
                "operator".into(),
                "Operator".into(),
                r.operator.clone().unwrap_or_else(|| "not reported".into()),
                if r.operator.is_some() {
                    router_ev
                } else {
                    Evidence::Unavailable
                },
                "router API",
            );
            let mut seen: Vec<String> = Vec::new();
            match &r.wired {
                Some(list) => {
                    let g = t.push(
                        Some(cpe),
                        NodeKind::Group,
                        "grp:wired".into(),
                        "Wired clients".into(),
                        String::new(),
                        router_ev,
                        "router API",
                    );
                    for (k, (label, ip)) in list.iter().enumerate() {
                        let id = ip
                            .as_ref()
                            .map_or(format!("wired:#{k}"), |a| format!("cl:{a}"));
                        seen.push(id.clone());
                        t.push(
                            Some(g),
                            NodeKind::WiredClient,
                            id,
                            label.clone(),
                            ip.clone().unwrap_or_else(|| "no address".into()),
                            router_ev,
                            "router API",
                        );
                    }
                }
                None => {
                    t.push(
                        Some(cpe),
                        NodeKind::Group,
                        "grp:wired".into(),
                        "Wired clients".into(),
                        "list not read".into(),
                        Evidence::Unavailable,
                        "router API",
                    );
                }
            }
            let g = t.push(
                Some(cpe),
                NodeKind::Group,
                "grp:wireless".into(),
                "Wireless clients".into(),
                String::new(),
                router_ev,
                "router API",
            );
            for (k, (label, ip)) in r.wireless.iter().enumerate() {
                let id = ip
                    .as_ref()
                    .map_or(format!("wifi:#{k}"), |a| format!("cl:{a}"));
                // One address listed twice is one client: it stays where it
                // was listed first, and the conflict is named.
                if let Some(j) = seen.contains(&id).then(|| t.find(&id)).flatten() {
                    t.nodes[j].note = if t.nodes[j].kind == NodeKind::WiredClient {
                        "listed as wired and as wireless".into()
                    } else {
                        "listed twice as wireless".into()
                    };
                    continue;
                }
                seen.push(id.clone());
                t.push(
                    Some(g),
                    NodeKind::WirelessClient,
                    id,
                    label.clone(),
                    ip.clone().unwrap_or_else(|| "no address".into()),
                    router_ev,
                    "router API",
                );
            }
        }
        if !targets.is_empty() {
            let g = t.push(
                Some(root),
                NodeKind::Group,
                "grp:targets".into(),
                "Targets".into(),
                String::new(),
                Evidence::Measured,
                "probes from this host",
            );
            for x in targets {
                t.push(
                    Some(g),
                    NodeKind::Target,
                    format!("tg:{}", x.host),
                    x.host.clone(),
                    x.last.unwrap_or("not measured").into(),
                    if x.last.is_some() {
                        Evidence::Measured
                    } else {
                        Evidence::Unverified
                    },
                    "probe",
                );
            }
        }
        t
    }
}

/// One drawn row of the map.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapRow {
    pub node: usize,
    pub depth: usize,
    /// Tree prefix: `│` columns of the ancestors and this row's branch.
    pub prefix: String,
    /// A collapsed group: rows shown (always 0) and the hidden total.
    pub hidden: Option<(usize, usize)>,
}

/// The map as rows. A group is open when `open(id)` says so; a collapsed
/// group keeps its count on its own row, so nothing disappears unannounced.
pub fn rows(t: &Topology, open: &dyn Fn(&str, usize) -> bool, ascii: bool) -> Vec<MapRow> {
    let mut out = Vec::new();
    if t.nodes.is_empty() {
        return out;
    }
    #[allow(clippy::too_many_arguments)]
    fn walk(
        t: &Topology,
        i: usize,
        depth: usize,
        lead: &str,
        last: bool,
        open: &dyn Fn(&str, usize) -> bool,
        ascii: bool,
        out: &mut Vec<MapRow>,
    ) {
        let (branch, tail, bar) = if ascii {
            (if last { "`- " } else { "|- " }, "   ", "|  ")
        } else {
            (if last { "└─ " } else { "├─ " }, "   ", "│  ")
        };
        let kids: Vec<usize> = t.children(i).collect();
        let n = &t.nodes[i];
        let is_open = n.kind != NodeKind::Group || open(&n.id, kids.len());
        out.push(MapRow {
            node: i,
            depth,
            prefix: if depth == 0 {
                String::new()
            } else {
                format!("{lead}{branch}")
            },
            hidden: (!is_open && !kids.is_empty()).then_some((0, kids.len())),
        });
        if !is_open {
            return;
        }
        let next = if depth == 0 {
            String::new()
        } else {
            format!("{lead}{}", if last { tail } else { bar })
        };
        for (k, &c) in kids.iter().enumerate() {
            walk(
                t,
                c,
                depth + 1,
                &next,
                k + 1 == kids.len(),
                open,
                ascii,
                out,
            );
        }
    }
    walk(t, 0, 0, "", true, open, ascii, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::super::host::tests::{ARP, DEV, ROUTE};
    use super::super::host::*;
    use super::*;

    fn facts() -> HostFacts {
        let mut h = HostFacts {
            routes4: parse_route4(ROUTE),
            neighbors: parse_arp(ARP),
            ..Default::default()
        };
        for (name, c) in parse_dev(DEV) {
            h.interfaces.push(Interface {
                kind: if name == "lo" {
                    IfKind::Loopback
                } else {
                    IfKind::Ethernet
                },
                name,
                index: None,
                state: Some("up".into()),
                mtu: Some(1500),
                counters: Some(c),
                v4: vec![],
                v6: vec![],
                master: None,
            });
        }
        h
    }

    pub(crate) fn router(n: usize, addr: &str) -> RouterFacts {
        RouterFacts {
            addr: addr.parse().ok(),
            name: Some("Test CPE".into()),
            stale: false,
            radio: Some("LTE B3".into()),
            operator: Some("Test Net".into()),
            wireless: (0..n)
                .map(|i| (format!("phone-{i}"), Some(format!("192.168.8.{}", 100 + i))))
                .collect(),
            wired: Some(vec![("desk".into(), Some("192.168.8.2".into()))]),
        }
    }

    #[test]
    fn a_separate_gateway_never_becomes_the_cpe() {
        let t = Topology::build(Some(&facts()), Some(&router(3, "192.168.8.1")), &[]);
        let cpe = t.find("cpe").unwrap();
        assert_eq!(
            t.nodes[cpe].parent,
            Some(0),
            "hangs off the host, not a gateway"
        );
        assert_eq!(t.nodes[cpe].evidence, Evidence::Unverified);
        assert!(t.find("gw:10.0.2.1").is_some());
        assert!(t.find("gw:10.10.8.1").is_some(), "both gateways are shown");
    }

    #[test]
    fn a_matching_gateway_is_a_logical_link_only() {
        let t = Topology::build(Some(&facts()), Some(&router(1, "10.0.2.1")), &[]);
        let cpe = t.find("cpe").unwrap();
        let gw = t.find("gw:10.0.2.1").unwrap();
        assert_eq!(t.nodes[cpe].parent, Some(gw));
        assert_eq!(t.nodes[cpe].evidence, Evidence::Logical);
    }

    #[test]
    fn a_neighbour_entry_is_a_past_answer_and_not_a_client() {
        let t = Topology::build(Some(&facts()), None, &[]);
        let n = t.find("nb:10.0.2.77").unwrap();
        assert_eq!(t.nodes[n].kind, NodeKind::Neighbor);
        assert_eq!(t.nodes[n].detail, "no answer recorded");
        assert!(
            t.find("nb:10.0.2.1").is_none(),
            "the gateway is not listed twice"
        );
    }

    #[test]
    fn every_evidence_class_is_listed_once() {
        let mut seen = Evidence::ALL.to_vec();
        seen.dedup();
        assert_eq!(seen.len(), Evidence::ALL.len());
        for e in Evidence::ALL {
            // A new variant fails to compile here until it is listed.
            match e {
                Evidence::Observed
                | Evidence::RouterReported
                | Evidence::Measured
                | Evidence::Logical
                | Evidence::Unverified
                | Evidence::Stale
                | Evidence::Unavailable => assert!(!e.meaning().is_empty()),
            }
        }
    }

    #[test]
    fn two_wireless_rows_with_one_address_are_one_client() {
        let mut r = router(2, "192.168.8.1");
        r.wireless
            .push(("again".into(), Some("192.168.8.100".into())));
        r.wireless.push(("no-address".into(), None));
        let t = Topology::build(None, Some(&r), &[]);
        let g = t.find("grp:wireless").unwrap();
        assert_eq!(t.children(g).count(), 3);
        let n = t.find("cl:192.168.8.100").unwrap();
        assert_eq!(t.nodes[n].note, "listed twice as wireless");
        assert!(
            t.find("wifi:#3").is_some(),
            "an address-less client keeps a row"
        );
    }

    #[test]
    fn duplicate_clients_merge_once_and_say_so() {
        let mut r = router(2, "192.168.8.1");
        r.wireless
            .push(("desk-wifi".into(), Some("192.168.8.2".into())));
        let t = Topology::build(None, Some(&r), &[]);
        let wired = t.find("cl:192.168.8.2").unwrap();
        assert_eq!(t.nodes[wired].kind, NodeKind::WiredClient);
        assert_eq!(t.nodes[wired].note, "listed as wired and as wireless");
        let g = t.find("grp:wireless").unwrap();
        assert_eq!(t.children(g).count(), 2);
    }

    #[test]
    fn ids_are_stable_across_rebuilds_and_rows_keep_counts() {
        for n in [1, 5, 15, 30, 60, 100] {
            let a = Topology::build(Some(&facts()), Some(&router(n, "192.168.8.1")), &[]);
            let b = Topology::build(Some(&facts()), Some(&router(n, "192.168.8.1")), &[]);
            assert_eq!(a.nodes, b.nodes);
            let closed = rows(&a, &|_, _| false, false);
            let g = a.find("grp:wireless").unwrap();
            let r = closed.iter().find(|r| r.node == g).unwrap();
            assert_eq!(r.hidden, Some((0, n)));
            let open = rows(&a, &|_, _| true, false);
            assert_eq!(open.len(), a.nodes.len(), "every node has a row when open");
        }
    }

    #[test]
    fn unread_sources_are_named_and_a_missing_router_is_absent() {
        let mut h = facts();
        h.missing = vec!["/proc/net/arp".into()];
        let t = Topology::build(Some(&h), None, &[]);
        assert!(t.nodes[0].detail.contains("/proc/net/arp"));
        assert!(t.find("cpe").is_none());
        let t = Topology::build(None, None, &[]);
        assert_eq!(t.nodes[0].evidence, Evidence::Unavailable);
    }
}
