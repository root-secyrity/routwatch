//! What this host knows about its own network, read from procfs and sysfs.
//!
//! Every parser takes the file text and is pure, so the tests run on
//! synthetic tables. `HostFacts::read` takes the filesystem root, reads at
//! most [`READ_CAP`] bytes per file and keeps at most [`MAX_ROWS`] rows per
//! table; a file that cannot be read is named in `missing`, never shown as
//! an empty table. Link-layer addresses are never kept: a neighbour is an
//! IP, an interface and a state.
use std::{
    collections::BTreeMap,
    io::Read,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    path::Path,
};

/// Bytes read from one procfs or sysfs file.
pub const READ_CAP: u64 = 256 * 1024;
/// Rows kept from one table.
pub const MAX_ROWS: usize = 512;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Route4 {
    pub iface: String,
    pub dest: Ipv4Addr,
    pub mask: Ipv4Addr,
    pub gateway: Option<Ipv4Addr>,
    pub metric: u32,
    pub up: bool,
}

impl Route4 {
    pub fn is_default(&self) -> bool {
        self.dest.is_unspecified() && self.mask.is_unspecified()
    }
    pub fn prefix(&self) -> u32 {
        u32::from(self.mask).count_ones()
    }
    pub fn contains(&self, ip: Ipv4Addr) -> bool {
        let m = u32::from(self.mask);
        u32::from(ip) & m == u32::from(self.dest) & m
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Route6 {
    pub iface: String,
    pub dest: Ipv6Addr,
    pub prefix: u8,
    pub gateway: Option<Ipv6Addr>,
    pub metric: u32,
}

impl Route6 {
    pub fn is_default(&self) -> bool {
        self.dest.is_unspecified() && self.prefix == 0
    }
}

/// Cumulative counters of one interface, as `/proc/net/dev` prints them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counters {
    pub rx_bytes: u64,
    pub rx_packets: u64,
    pub rx_errors: u64,
    pub rx_drops: u64,
    pub tx_bytes: u64,
    pub tx_packets: u64,
    pub tx_errors: u64,
    pub tx_drops: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NeighState {
    /// The kernel holds a resolved entry. It proves a past answer, not that
    /// the device answers now.
    Resolved,
    Incomplete,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Neighbor {
    pub ip: IpAddr,
    pub iface: String,
    pub state: NeighState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IfKind {
    Loopback,
    Ethernet,
    Wireless,
    Bridge,
    /// No `device` link in sysfs: a tunnel, veth, VPN or other software link.
    Virtual,
    Other,
}

impl IfKind {
    pub fn label(self) -> &'static str {
        match self {
            IfKind::Loopback => "loopback",
            IfKind::Ethernet => "ethernet",
            IfKind::Wireless => "wireless",
            IfKind::Bridge => "bridge",
            IfKind::Virtual => "virtual",
            IfKind::Other => "other",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Interface {
    pub name: String,
    pub index: Option<u32>,
    pub kind: IfKind,
    /// `operstate` as sysfs spells it (`up`, `down`, `dormant`, `unknown`).
    pub state: Option<String>,
    pub mtu: Option<u32>,
    pub counters: Option<Counters>,
    pub v4: Vec<Ipv4Addr>,
    pub v6: Vec<Ipv6Addr>,
    /// The bridge this interface is a port of.
    pub master: Option<String>,
}

/// One read of the host's network facts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HostFacts {
    pub at_ms: u64,
    pub interfaces: Vec<Interface>,
    pub routes4: Vec<Route4>,
    pub routes6: Vec<Route6>,
    pub neighbors: Vec<Neighbor>,
    /// Sources that could not be read, by path.
    pub missing: Vec<String>,
    /// Rows a table had beyond [`MAX_ROWS`], by source; 0 for a file cut at
    /// [`READ_CAP`], whose remaining rows were not counted.
    pub truncated: Vec<(String, usize)>,
}

fn hex_v4(s: &str) -> Option<Ipv4Addr> {
    // The kernel prints the address as a little-endian u32 in hex.
    u32::from_str_radix(s, 16)
        .ok()
        .map(|v| Ipv4Addr::from(v.swap_bytes()))
}

fn hex_v6(s: &str) -> Option<Ipv6Addr> {
    (s.len() == 32)
        .then(|| u128::from_str_radix(s, 16).ok())
        .flatten()
        .map(Ipv6Addr::from)
}

pub(super) fn sane_iface(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 15
        && !name.starts_with('.')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.@:".contains(&b))
}

/// `/proc/net/route`. Rows without the up flag are kept with `up` false.
pub fn parse_route4(text: &str) -> Vec<Route4> {
    const RTF_UP: u32 = 0x1;
    const RTF_GATEWAY: u32 = 0x2;
    text.lines()
        .skip(1)
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            if f.len() < 8 || !sane_iface(f[0]) {
                return None;
            }
            let flags = u32::from_str_radix(f[3], 16).ok()?;
            let gw = hex_v4(f[2])?;
            Some(Route4 {
                iface: f[0].into(),
                dest: hex_v4(f[1])?,
                mask: hex_v4(f[7])?,
                gateway: (flags & RTF_GATEWAY != 0 && !gw.is_unspecified()).then_some(gw),
                metric: f[6].parse().ok()?,
                up: flags & RTF_UP != 0,
            })
        })
        .collect()
}

/// `/proc/net/ipv6_route`: destination, prefix, source, source prefix, next
/// hop, metric, refcount, use, flags, device. Loopback and local rows are
/// left out; they describe this host, not a path from it.
pub fn parse_route6(text: &str) -> Vec<Route6> {
    text.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            if f.len() < 10 || f[9] == "lo" || !sane_iface(f[9]) {
                return None;
            }
            let gw = hex_v6(f[4])?;
            Some(Route6 {
                iface: f[9].into(),
                dest: hex_v6(f[0])?,
                prefix: u8::from_str_radix(f[1], 16).ok()?,
                gateway: (!gw.is_unspecified()).then_some(gw),
                metric: u32::from_str_radix(f[5], 16).ok()?,
            })
        })
        .collect()
}

/// `/proc/net/dev`: two header lines, then `name: rx... tx...`.
pub fn parse_dev(text: &str) -> Vec<(String, Counters)> {
    text.lines()
        .skip(2)
        .filter_map(|l| {
            let (name, rest) = l.split_once(':')?;
            let name = name.trim();
            if !sane_iface(name) {
                return None;
            }
            let v: Vec<u64> = rest
                .split_whitespace()
                .map(|x| x.parse().ok())
                .collect::<Option<_>>()?;
            (v.len() >= 12).then(|| {
                (
                    name.to_string(),
                    Counters {
                        rx_bytes: v[0],
                        rx_packets: v[1],
                        rx_errors: v[2],
                        rx_drops: v[3],
                        tx_bytes: v[8],
                        tx_packets: v[9],
                        tx_errors: v[10],
                        tx_drops: v[11],
                    },
                )
            })
        })
        .collect()
}

/// `/proc/net/if_inet6`: address, index, prefix, scope, flags, device.
/// Link-local addresses are left out: they name the link, not a route.
pub fn parse_if_inet6(text: &str) -> Vec<(String, Ipv6Addr)> {
    text.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            if f.len() < 6 || !sane_iface(f[5]) {
                return None;
            }
            let ip = hex_v6(f[0])?;
            let link_local = ip.segments()[0] & 0xffc0 == 0xfe80;
            (!link_local && !ip.is_loopback()).then(|| (f[5].to_string(), ip))
        })
        .collect()
}

/// The local IPv4 addresses in `/proc/net/fib_trie`: an address line
/// followed by a `/32 host LOCAL` line. Loopback addresses are left out.
pub fn parse_fib_locals(text: &str) -> Vec<Ipv4Addr> {
    let mut out = Vec::new();
    let mut last: Option<Ipv4Addr> = None;
    for l in text.lines() {
        let t = l.trim_start_matches([' ', '|', '-', '+']).trim();
        if let Ok(ip) = t.parse::<Ipv4Addr>() {
            last = Some(ip);
        } else if t.starts_with("/32 host LOCAL") {
            if let Some(ip) = last.filter(|ip| !ip.is_loopback() && !out.contains(ip)) {
                out.push(ip)
            }
        }
    }
    out
}

/// `/proc/net/arp`: IP, hardware type, flags, hardware address, mask,
/// device. The hardware address is read only to skip it.
pub fn parse_arp(text: &str) -> Vec<Neighbor> {
    const ATF_COM: u32 = 0x2;
    text.lines()
        .skip(1)
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            if f.len() < 6 || !sane_iface(f[5]) {
                return None;
            }
            let flags = u32::from_str_radix(f[2].trim_start_matches("0x"), 16).ok()?;
            Some(Neighbor {
                ip: IpAddr::V4(f[0].parse().ok()?),
                iface: f[5].into(),
                state: if flags & ATF_COM != 0 {
                    NeighState::Resolved
                } else {
                    NeighState::Incomplete
                },
            })
        })
        .collect()
}

fn read_capped(path: &Path) -> Option<String> {
    read_counted(path).map(|(s, _)| s)
}

/// The text and whether the file was longer than [`READ_CAP`].
pub(super) fn read_counted(path: &Path) -> Option<(String, bool)> {
    let mut s = String::new();
    let mut f = std::fs::File::open(path).ok()?.take(READ_CAP + 1);
    f.read_to_string(&mut s).ok()?;
    let over = s.len() as u64 > READ_CAP;
    if over {
        let mut end = READ_CAP as usize;
        while !s.is_char_boundary(end) {
            end -= 1;
        }
        // Drop the partial last line as well: a cut row would parse wrong.
        let cut = s[..end].rfind('\n').map_or(0, |i| i + 1);
        s.truncate(cut);
    }
    Some((s, over))
}

fn first_line(path: &Path) -> Option<String> {
    read_capped(path).map(|s| s.lines().next().unwrap_or("").trim().to_string())
}

fn kind_of(dir: &Path, name: &str, arphrd: Option<u32>) -> IfKind {
    if name == "lo" || arphrd == Some(772) {
        IfKind::Loopback
    } else if dir.join("bridge").is_dir() {
        IfKind::Bridge
    } else if dir.join("wireless").is_dir() || dir.join("phy80211").exists() {
        IfKind::Wireless
    } else if !dir.join("device").exists() {
        IfKind::Virtual
    } else if arphrd == Some(1) {
        IfKind::Ethernet
    } else {
        IfKind::Other
    }
}

fn cap<T>(v: &mut Vec<T>, source: &str, truncated: &mut Vec<(String, usize)>) {
    if v.len() > MAX_ROWS {
        truncated.push((source.into(), v.len() - MAX_ROWS));
        v.truncate(MAX_ROWS);
    }
}

impl HostFacts {
    /// Read the facts under `root` (`/` on a real host).
    pub fn read(root: &Path, at_ms: u64) -> HostFacts {
        let mut h = HostFacts {
            at_ms,
            ..Default::default()
        };
        let over = std::cell::RefCell::new(Vec::new());
        let get = |rel: &str, missing: &mut Vec<String>| match read_counted(&root.join(rel)) {
            Some((t, cut)) => {
                if cut {
                    over.borrow_mut().push((format!("/{rel}"), 0));
                }
                t
            }
            None => {
                missing.push(format!("/{rel}"));
                String::new()
            }
        };
        let mut missing = Vec::new();
        h.routes4 = parse_route4(&get("proc/net/route", &mut missing));
        h.routes6 = parse_route6(&get("proc/net/ipv6_route", &mut missing));
        let dev = parse_dev(&get("proc/net/dev", &mut missing));
        let v6 = parse_if_inet6(&get("proc/net/if_inet6", &mut missing));
        let locals = parse_fib_locals(&get("proc/net/fib_trie", &mut missing));
        h.neighbors = parse_arp(&get("proc/net/arp", &mut missing));
        let mut names: BTreeMap<String, ()> = dev.iter().map(|(n, _)| (n.clone(), ())).collect();
        let sys = root.join("sys/class/net");
        match std::fs::read_dir(&sys) {
            Ok(rd) => {
                for e in rd.flatten().take(MAX_ROWS) {
                    if let Some(n) = e.file_name().to_str().filter(|n| sane_iface(n)) {
                        names.insert(n.to_string(), ());
                    }
                }
            }
            Err(_) => missing.push("/sys/class/net".into()),
        }
        for name in names.into_keys() {
            let dir = sys.join(&name);
            let arphrd = first_line(&dir.join("type")).and_then(|s| s.parse().ok());
            let master = std::fs::read_link(dir.join("master"))
                .ok()
                .and_then(|p| p.file_name()?.to_str().map(str::to_string))
                .filter(|n| sane_iface(n));
            let v4 = locals
                .iter()
                .copied()
                .filter(|ip| {
                    h.routes4
                        .iter()
                        .any(|r| r.iface == name && r.gateway.is_none() && r.contains(*ip))
                })
                .collect();
            h.interfaces.push(Interface {
                kind: kind_of(&dir, &name, arphrd),
                index: first_line(&dir.join("ifindex")).and_then(|s| s.parse().ok()),
                state: first_line(&dir.join("operstate")),
                mtu: first_line(&dir.join("mtu")).and_then(|s| s.parse().ok()),
                counters: dev.iter().find(|(n, _)| *n == name).map(|(_, c)| *c),
                v6: v6
                    .iter()
                    .filter(|(n, _)| *n == name)
                    .map(|(_, ip)| *ip)
                    .collect(),
                v4,
                master,
                name,
            });
        }
        h.missing = missing;
        // A file cut at `READ_CAP` is listed with 0: the rows past it were
        // never read, so their number is unknown.
        h.truncated = over.into_inner();
        let t = &mut h.truncated;
        cap(&mut h.interfaces, "interfaces", t);
        cap(&mut h.routes4, "/proc/net/route", t);
        cap(&mut h.routes6, "/proc/net/ipv6_route", t);
        cap(&mut h.neighbors, "/proc/net/arp", t);
        h
    }

    /// The up IPv4 default routes, lowest metric first.
    pub fn defaults4(&self) -> Vec<&Route4> {
        let mut v: Vec<&Route4> = self
            .routes4
            .iter()
            .filter(|r| r.up && r.is_default() && r.gateway.is_some())
            .collect();
        v.sort_by_key(|r| r.metric);
        v
    }

    pub fn defaults6(&self) -> Vec<&Route6> {
        let mut v: Vec<&Route6> = self
            .routes6
            .iter()
            .filter(|r| r.is_default() && r.gateway.is_some())
            .collect();
        v.sort_by_key(|r| r.metric);
        v
    }

    pub fn interface(&self, name: &str) -> Option<&Interface> {
        self.interfaces.iter().find(|i| i.name == name)
    }

    /// The most specific up IPv4 route to `ip`, the lowest metric among equals.
    pub fn route_to(&self, ip: Ipv4Addr) -> Option<&Route4> {
        self.routes4
            .iter()
            .filter(|r| r.up && r.contains(ip))
            .max_by(|a, b| a.prefix().cmp(&b.prefix()).then(b.metric.cmp(&a.metric)))
    }
}

/// Rates of one interface between two reads. A counter that went backwards
/// or an interface whose index changed is a reset: no rate, never a spike.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Rate {
    Bps {
        rx: f64,
        tx: f64,
    },
    Reset,
    /// The first read, or reads too close together to divide by.
    Unknown,
}

pub fn rate(before: (&Interface, u64), after: (&Interface, u64)) -> Rate {
    let (a, b) = match (before.0.counters, after.0.counters) {
        (Some(a), Some(b)) => (a, b),
        _ => return Rate::Unknown,
    };
    if before.0.index != after.0.index {
        return Rate::Reset;
    }
    let dt = after.1.saturating_sub(before.1);
    if dt < 100 {
        return Rate::Unknown;
    }
    match (
        b.rx_bytes.checked_sub(a.rx_bytes),
        b.tx_bytes.checked_sub(a.tx_bytes),
    ) {
        (Some(rx), Some(tx)) => Rate::Bps {
            rx: rx as f64 * 8000.0 / dt as f64,
            tx: tx as f64 * 8000.0 / dt as f64,
        },
        _ => Rate::Reset,
    }
}

/// One hop of `tracepath -n`.
#[derive(Debug, Clone, PartialEq)]
pub struct Hop {
    pub ttl: u8,
    /// `None` for a hop that sent no reply.
    pub addr: Option<String>,
    pub rtt_ms: Option<f64>,
}

/// Hops of `tracepath -n` output, first answer per TTL. A hop is an
/// answer to one probe; it says nothing about links the probe did not see.
pub fn parse_tracepath(text: &str) -> Vec<Hop> {
    let mut out: Vec<Hop> = Vec::new();
    for l in text.lines().take(MAX_ROWS) {
        let Some((n, rest)) = l.trim_start().split_once(':') else {
            continue;
        };
        let Ok(ttl) = n.trim_end_matches('?').parse::<u8>() else {
            continue;
        };
        let rest = rest.trim();
        if rest.starts_with("[LOCALHOST]") || out.iter().any(|h| h.ttl == ttl) {
            continue;
        }
        let hop = if rest.starts_with("no reply") {
            Hop {
                ttl,
                addr: None,
                rtt_ms: None,
            }
        } else {
            let mut f = rest.split_whitespace();
            let Some(addr) = f.next().filter(|a| a.parse::<IpAddr>().is_ok()) else {
                continue;
            };
            Hop {
                ttl,
                addr: Some(addr.into()),
                rtt_ms: f.find_map(|x| x.strip_suffix("ms")?.parse().ok()),
            }
        };
        out.push(hop);
    }
    out
}

/// The `tracepath` arguments for `host`: numeric output and a hop limit,
/// the host as one argument (no shell). `None` for a host the probe
/// validation refuses.
pub fn tracepath_args(host: &str) -> Option<Vec<String>> {
    super::probe::validate_target(host).ok()?;
    Some(vec!["-n".into(), "-m".into(), "16".into(), host.into()])
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub const ROUTE: &str =
        "Iface\tDestination\tGateway \tFlags\tRefCnt\tUse\tMetric\tMask\t\tMTU\tWindow\tIRTT
eth0\t00000000\t0102000A\t0003\t0\t0\t100\t00000000\t0\t0\t0
eth0\t0002000A\t00000000\t0001\t0\t0\t100\t00FFFFFF\t0\t0\t0
wlan0\t00000000\t01080A0A\t0003\t0\t0\t600\t00000000\t0\t0\t0
wlan0\t00080A0A\t00000000\t0001\t0\t0\t600\t00FFFFFF\t0\t0\t0
";
    pub const DEV: &str = "Inter-|   Receive                                                |  Transmit
 face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed
    lo:    1000      10    0    0    0     0          0         0     1000      10    0    0    0     0       0          0
  eth0: 5000000    4000    2    1    0     0          0         0   900000    3000    0    3    0     0       0          0
 wlan0:  700000     600    0    0    0     0          0         0    80000     500    0    0    0     0       0          0
";
    pub const ARP: &str =
        "IP address       HW type     Flags       HW address            Mask     Device
10.0.2.1         0x1         0x2         02:00:00:00:00:01     *        eth0
10.0.2.77        0x1         0x0         00:00:00:00:00:00     *        eth0
";
    pub const IF6: &str = "20010db8000000000000000000000010 02 40 00 00 eth0
fe800000000000000000000000000001 02 40 20 80 eth0
00000000000000000000000000000001 01 80 10 80 lo
";
    pub const ROUTE6: &str = "00000000000000000000000000000000 00 00000000000000000000000000000000 00 20010db8000000000000000000000001 00000400 00000001 00000000 00000003 eth0
20010db8000000000000000000000000 40 00000000000000000000000000000000 00 00000000000000000000000000000000 00000100 00000001 00000000 00000001 eth0
00000000000000000000000000000001 80 00000000000000000000000000000000 00 00000000000000000000000000000000 00000000 00000002 00000000 80200001 lo
";
    pub const FIB: &str = "Main:
  +-- 0.0.0.0/0 3 0 5
     |-- 0.0.0.0
        /0 universe UNICAST
     +-- 10.0.2.0/24 2 0 2
        |-- 10.0.2.0
           /24 link UNICAST
        |-- 10.0.2.15
           /32 host LOCAL
     |-- 10.10.8.20
        /32 host LOCAL
     |-- 127.0.0.1
        /32 host LOCAL
";

    #[test]
    fn tracepath_output_parses_into_hops() {
        // tracepath ends a hop line with a space; `\x20` keeps it visible.
        let text = " 1?: [LOCALHOST]                      pmtu 1500
 1:  10.0.2.1                                              0.512ms\x20
 1:  10.0.2.1                                              0.401ms\x20
 2:  192.0.2.1                                             5.123ms asymm  3
 3:  no reply
 4:  198.51.100.9                                         12.900ms reached
     Resume: pmtu 1500 hops 4 back 4
";
        let h = parse_tracepath(text);
        assert_eq!(h.len(), 4);
        assert_eq!(h[0].addr.as_deref(), Some("10.0.2.1"));
        assert_eq!(h[0].rtt_ms, Some(0.512));
        assert_eq!(
            h[2],
            Hop {
                ttl: 3,
                addr: None,
                rtt_ms: None
            }
        );
        assert_eq!(h[3].rtt_ms, Some(12.9));
        assert_eq!(
            tracepath_args("192.0.2.1").unwrap().last().unwrap(),
            "192.0.2.1"
        );
        assert!(tracepath_args("-x; rm").is_none());
    }

    #[test]
    fn route_tables_parse_with_byte_order_and_flags() {
        let r = parse_route4(ROUTE);
        assert_eq!(r.len(), 4);
        assert_eq!(r[0].gateway, Some(Ipv4Addr::new(10, 0, 2, 1)));
        assert!(r[0].is_default() && r[0].up);
        assert_eq!(r[1].dest, Ipv4Addr::new(10, 0, 2, 0));
        assert_eq!(r[1].prefix(), 24);
        assert_eq!(r[1].gateway, None);
        let r6 = parse_route6(ROUTE6);
        assert_eq!(r6.len(), 2, "loopback rows are left out");
        assert!(r6[0].is_default());
        assert_eq!(r6[0].gateway, Some("2001:db8::1".parse().unwrap()));
        assert_eq!(r6[0].metric, 1024);
    }

    #[test]
    fn counters_neighbours_and_addresses_parse() {
        let d = parse_dev(DEV);
        assert_eq!(d.len(), 3);
        assert_eq!(d[1].0, "eth0");
        assert_eq!(d[1].1.rx_bytes, 5_000_000);
        assert_eq!(d[1].1.rx_errors, 2);
        assert_eq!(d[1].1.tx_drops, 3);
        let n = parse_arp(ARP);
        assert_eq!(n.len(), 2);
        assert_eq!(n[0].state, NeighState::Resolved);
        assert_eq!(n[1].state, NeighState::Incomplete);
        let v6 = parse_if_inet6(IF6);
        assert_eq!(
            v6,
            vec![("eth0".to_string(), "2001:db8::10".parse().unwrap())]
        );
        assert_eq!(
            parse_fib_locals(FIB),
            vec![Ipv4Addr::new(10, 0, 2, 15), Ipv4Addr::new(10, 10, 8, 20)]
        );
    }

    #[test]
    fn malformed_rows_and_hostile_names_are_skipped() {
        assert!(parse_route4(
            "header\neth0 zz 00 0003 0 0 1 00\n../x 00000000 0102000A 0003 0 0 1 00000000\n"
        )
        .is_empty());
        assert!(parse_dev("a\nb\n eth0: 1 2 3\n").is_empty());
        assert!(parse_arp("h\n10.0.0.1 0x1 0x2 aa *\n").is_empty());
        assert!(parse_route6("short line\n").is_empty());
    }

    #[test]
    fn multiple_gateways_order_by_metric_and_routes_pick_the_longest_prefix() {
        let h = HostFacts {
            routes4: parse_route4(ROUTE),
            ..Default::default()
        };
        let d = h.defaults4();
        assert_eq!(d.len(), 2);
        assert_eq!(d[0].iface, "eth0");
        assert_eq!(d[1].gateway, Some(Ipv4Addr::new(10, 10, 8, 1)));
        assert_eq!(
            h.route_to(Ipv4Addr::new(10, 10, 8, 1)).unwrap().prefix(),
            24
        );
        assert_eq!(
            h.route_to(Ipv4Addr::new(192, 0, 2, 9)).unwrap().iface,
            "eth0"
        );
    }

    #[test]
    fn a_missing_source_is_named_not_shown_empty() {
        let dir = std::env::temp_dir().join(format!("rw-host-missing-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("proc/net")).unwrap();
        std::fs::write(dir.join("proc/net/route"), ROUTE).unwrap();
        std::fs::write(dir.join("proc/net/dev"), DEV).unwrap();
        let eth = dir.join("sys/class/net/eth0");
        std::fs::create_dir_all(eth.join("device")).unwrap();
        for (f, v) in [
            ("type", "1"),
            ("mtu", "1500"),
            ("operstate", "up"),
            ("ifindex", "2"),
        ] {
            std::fs::write(eth.join(f), v).unwrap();
        }
        std::fs::create_dir_all(dir.join("sys/class/net/br0/bridge")).unwrap();
        let h = HostFacts::read(&dir, 5);
        std::fs::remove_dir_all(&dir).ok();
        assert!(h.missing.contains(&"/proc/net/arp".to_string()));
        assert!(h.missing.contains(&"/proc/net/ipv6_route".to_string()));
        let eth = h.interface("eth0").unwrap();
        assert_eq!(
            (eth.kind, eth.mtu, eth.index),
            (IfKind::Ethernet, Some(1500), Some(2))
        );
        assert_eq!(eth.state.as_deref(), Some("up"));
        assert_eq!(h.interface("br0").unwrap().kind, IfKind::Bridge);
        assert_eq!(
            h.interface("wlan0").unwrap().kind,
            IfKind::Virtual,
            "no sysfs entry"
        );
        assert_eq!(h.interface("lo").unwrap().kind, IfKind::Loopback);
    }

    #[test]
    fn a_file_past_the_cap_is_cut_at_a_line_and_reported() {
        let dir = std::env::temp_dir().join(format!("rw-host-cap-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("proc/net")).unwrap();
        let row = "eth0\t0002000A\t00000000\t0001\t0\t0\t100\t00FFFFFF\t0\t0\t0\n";
        let big = format!("header\n{}", row.repeat(READ_CAP as usize / row.len() + 10));
        std::fs::write(dir.join("proc/net/route"), &big).unwrap();
        let h = HostFacts::read(&dir, 1);
        std::fs::remove_dir_all(&dir).ok();
        assert!(
            h.truncated.iter().any(|(s, _)| s == "/proc/net/route"),
            "{:?}",
            h.truncated
        );
        assert!(
            h.routes4.iter().all(|r| r.prefix() == 24),
            "no half-read row parsed"
        );
    }

    #[test]
    fn counter_resets_and_replaced_interfaces_give_no_rate() {
        let iface = |idx, rx, tx| Interface {
            name: "eth0".into(),
            index: Some(idx),
            kind: IfKind::Ethernet,
            state: None,
            mtu: None,
            counters: Some(Counters {
                rx_bytes: rx,
                tx_bytes: tx,
                ..Default::default()
            }),
            v4: vec![],
            v6: vec![],
            master: None,
        };
        assert_eq!(
            rate((&iface(2, 0, 0), 0), (&iface(2, 1_000_000, 125_000), 1000)),
            Rate::Bps {
                rx: 8_000_000.0,
                tx: 1_000_000.0
            }
        );
        assert_eq!(
            rate((&iface(2, 900, 0), 0), (&iface(2, 10, 0), 1000)),
            Rate::Reset
        );
        assert_eq!(
            rate((&iface(2, 0, 0), 0), (&iface(3, 50, 0), 1000)),
            Rate::Reset
        );
        assert_eq!(
            rate((&iface(2, 0, 0), 0), (&iface(2, 50, 0), 10)),
            Rate::Unknown
        );
    }
}
