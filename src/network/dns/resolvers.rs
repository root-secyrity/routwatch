//! The DNS servers this host is told to use, read from its own files.

use crate::network::host::{parse_route4, parse_route6, read_counted, sane_iface};
use serde::Serialize;
use std::net::{IpAddr, SocketAddr, SocketAddrV4, SocketAddrV6};
use std::path::Path;

const RESOLV_CONF: &str = "/etc/resolv.conf";
/// The servers behind the stub of systemd-resolved.
const RESOLVED_CONF: &str = "/run/systemd/resolve/resolv.conf";

/// What a server is to this host. The address decides, never a guess about the
/// software behind it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ResolverKind {
    Local,
    Router,
    Gateway,
    LinkLocal,
    Private,
    Public,
}

impl ResolverKind {
    pub fn label(self) -> &'static str {
        match self {
            ResolverKind::Local => "local",
            ResolverKind::Router => "router",
            ResolverKind::Gateway => "gateway",
            ResolverKind::LinkLocal => "link-local",
            ResolverKind::Private => "private",
            ResolverKind::Public => "public",
        }
    }
}

/// One `nameserver` line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DnsServer {
    /// The address as the file spells it, interface included.
    pub address: String,
    pub kind: ResolverKind,
    /// The stub of systemd-resolved, whose cache hides the server behind it.
    pub stub: bool,
    /// The server a run asks.
    pub measured: bool,
    /// The file that names it.
    pub source: &'static str,
    #[serde(skip)]
    pub ip: IpAddr,
    /// The interface index an IPv6 link-local address needs.
    #[serde(skip)]
    pub scope_id: u32,
}

impl DnsServer {
    pub fn socket(&self, port: u16) -> SocketAddr {
        match self.ip {
            IpAddr::V4(ip) => SocketAddrV4::new(ip, port).into(),
            IpAddr::V6(ip) => SocketAddrV6::new(ip, port, 0, self.scope_id).into(),
        }
    }

    pub fn label(&self) -> &'static str {
        if self.stub {
            "local stub"
        } else {
            self.kind.label()
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ResolverList {
    pub servers: Vec<DnsServer>,
    /// Fixed sentences that name a file and never a value from it.
    pub problems: Vec<String>,
}

impl ResolverList {
    pub fn in_use(&self) -> Option<&DnsServer> {
        self.servers.iter().find(|s| s.measured)
    }
}

/// The servers named under `root` (`/` on a real host). The first one is marked
/// as measured; behind the stub of systemd-resolved it is the first upstream
/// server, or the stub itself when that file does not help.
pub fn resolvers_from(root: &Path, router: Option<IpAddr>) -> ResolverList {
    let mut list = ResolverList::default();
    let gateways = gateways(root, &mut list.problems);
    let known = Known {
        root,
        router: router.map(|ip| ip.to_canonical()),
        gateways,
    };
    let mut measured = known.add(RESOLV_CONF, &mut list);
    if measured.is_some_and(|i| list.servers[i].stub) {
        measured = known.add(RESOLVED_CONF, &mut list).or(measured);
    }
    if let Some(i) = measured {
        list.servers[i].measured = true;
    }
    list
}

/// Default gateways with the interface each one is reached through.
fn gateways(root: &Path, problems: &mut Vec<String>) -> Vec<(IpAddr, String)> {
    let mut out = Vec::new();
    match read_counted(&root.join("proc/net/route")) {
        Some((text, _)) => out.extend(
            parse_route4(&text)
                .into_iter()
                .filter(|r| r.up && r.is_default())
                .filter_map(|r| Some((IpAddr::V4(r.gateway?), r.iface))),
        ),
        None => problems.push("/proc/net/route cannot be read: a gateway is not recognised".into()),
    }
    // A host without IPv6 has no such file, so its absence is not a problem.
    if let Some((text, _)) = read_counted(&root.join("proc/net/ipv6_route")) {
        out.extend(
            parse_route6(&text)
                .into_iter()
                .filter(|r| r.is_default())
                .filter_map(|r| Some((IpAddr::V6(r.gateway?), r.iface))),
        );
    }
    out
}

struct Known<'a> {
    root: &'a Path,
    router: Option<IpAddr>,
    gateways: Vec<(IpAddr, String)>,
}

impl Known<'_> {
    /// Adds the servers `source` names and returns the place of its first one.
    fn add(&self, source: &'static str, list: &mut ResolverList) -> Option<usize> {
        let Some((text, cut)) = read_counted(&self.root.join(&source[1..])) else {
            list.problems.push(format!("{source} cannot be read"));
            return None;
        };
        if cut {
            list.problems
                .push(format!("{source} is too long: only its start was read"));
        }
        let (mut first, mut bad) = (None, false);
        // The C library reads the keyword only at the start of a line.
        for rest in text.lines().filter_map(|l| l.strip_prefix("nameserver")) {
            if !rest.starts_with([' ', '\t']) {
                continue;
            }
            let Some(server) = rest
                .split_whitespace()
                .next()
                .and_then(|word| self.server(word, source))
            else {
                bad = true;
                continue;
            };
            let same = |s: &DnsServer| (s.ip, s.scope_id) == (server.ip, server.scope_id);
            let at = list.servers.iter().position(same).unwrap_or_else(|| {
                list.servers.push(server);
                list.servers.len() - 1
            });
            first = first.or(Some(at));
        }
        if bad {
            list.problems
                .push(format!("{source} has a nameserver line without an address"));
        }
        if first.is_none() {
            list.problems.push(format!("{source} names no server"));
        }
        first
    }

    fn server(&self, word: &str, source: &'static str) -> Option<DnsServer> {
        let (addr, iface) = match word.split_once('%') {
            Some((a, i)) => (a, Some(i)),
            None => (word, None),
        };
        let ip = addr.parse::<IpAddr>().ok()?.to_canonical();
        Some(DnsServer {
            address: word.to_string(),
            kind: self.kind(ip, iface),
            stub: matches!(ip, IpAddr::V4(v) if matches!(v.octets(), [127, 0, 0, 53 | 54])),
            measured: false,
            source,
            ip,
            scope_id: iface.map_or(0, |i| self.scope_id(i)),
        })
    }

    /// 0 when the interface is unknown; the query then fails on this host.
    fn scope_id(&self, iface: &str) -> u32 {
        if let Ok(n) = iface.parse() {
            return n;
        }
        // The name becomes part of a path, so only a plausible one is used.
        if !sane_iface(iface) {
            return 0;
        }
        let path = self.root.join("sys/class/net").join(iface).join("ifindex");
        read_counted(&path)
            .and_then(|(s, _)| s.trim().parse().ok())
            .unwrap_or(0)
    }

    /// The first match wins, in the order of [`ResolverKind`].
    fn kind(&self, ip: IpAddr, iface: Option<&str>) -> ResolverKind {
        let link_local = match ip {
            IpAddr::V4(v) => v.is_link_local(),
            IpAddr::V6(v) => v.is_unicast_link_local(),
        };
        let private = match ip {
            // 100.64.0.0/10 is the carrier NAT range of RFC 6598.
            IpAddr::V4(v) => {
                v.is_private() || matches!(v.octets(), [100, b, ..] if (64..128).contains(&b))
            }
            IpAddr::V6(v) => v.is_unique_local(),
        };
        // Two links can use one link-local address, so the interface counts too.
        let gateway = self
            .gateways
            .iter()
            .any(|(g, via)| *g == ip && (!link_local || iface.is_none_or(|i| i == via)));
        if ip.is_loopback() || ip.is_unspecified() {
            ResolverKind::Local
        } else if self.router == Some(ip) {
            ResolverKind::Router
        } else if gateway {
            ResolverKind::Gateway
        } else if link_local {
            ResolverKind::LinkLocal
        } else if private {
            ResolverKind::Private
        } else {
            ResolverKind::Public
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::network::host::READ_CAP;

    /// A synthetic filesystem root, removed when the test ends.
    struct Root(std::path::PathBuf);

    impl Root {
        fn new(name: &str) -> Root {
            let dir =
                std::env::temp_dir().join(format!("routwatch-dns-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            let root = Root(dir);
            // Default routes: 192.0.2.1 and fe80::1, both through eth0.
            root.file(
                "proc/net/route",
                "Iface\tDestination\tGateway\tFlags\tRefCnt\tUse\tMetric\tMask\n\
                 eth0\t00000000\t010200C0\t0003\t0\t0\t100\t00000000\t0\t0\t0\n",
            );
            let zero = "0".repeat(32);
            root.file(
                "proc/net/ipv6_route",
                &format!(
                    "{zero} 00 {zero} 00 fe800000000000000000000000000001 \
                     00000400 00000000 00000000 00000003 eth0\n"
                ),
            );
            root.file("sys/class/net/eth0/ifindex", "7\n");
            root
        }

        fn file(&self, rel: &str, text: &str) {
            let path = self.0.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }

        fn read(&self) -> ResolverList {
            resolvers_from(&self.0, Some("192.168.8.1".parse().unwrap()))
        }
    }

    impl Drop for Root {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn rows(list: &ResolverList) -> Vec<(&str, &str, bool)> {
        list.servers
            .iter()
            .map(|s| (s.address.as_str(), s.label(), s.measured))
            .collect()
    }

    #[test]
    fn the_first_server_is_measured_and_every_server_is_listed() {
        let root = Root::new("plain");
        root.file(
            "etc/resolv.conf",
            "# nameserver 198.51.100.9\n;nameserver 198.51.100.8\nsearch lan\n\
             nameserver 192.0.2.1 # the box\nnameserver\t2001:db8::53\n\
             nameserver 192.0.2.1\nnameservers 198.51.100.7\noptions edns0\n",
        );
        let list = root.read();
        assert_eq!(
            rows(&list),
            [
                ("192.0.2.1", "gateway", true),
                ("2001:db8::53", "public", false)
            ]
        );
        assert_eq!(list.problems, Vec::<String>::new());
        let used = list.in_use().unwrap();
        assert_eq!(used.socket(53), "192.0.2.1:53".parse().unwrap());
        assert_eq!(used.source, "/etc/resolv.conf");
    }

    #[test]
    fn the_systemd_stub_is_listed_and_the_server_behind_it_is_measured() {
        for stub in ["127.0.0.53", "127.0.0.54"] {
            let root = Root::new(&format!("stub-{stub}"));
            root.file("etc/resolv.conf", &format!("nameserver {stub}\n"));
            let alone = root.read();
            assert_eq!(rows(&alone), [(stub, "local stub", true)]);
            assert_eq!(
                alone.problems,
                ["/run/systemd/resolve/resolv.conf cannot be read"]
            );
            root.file("run/systemd/resolve/resolv.conf", "search .\n");
            let empty = root.read();
            assert_eq!(rows(&empty), [(stub, "local stub", true)]);
            assert_eq!(
                empty.problems,
                ["/run/systemd/resolve/resolv.conf names no server"]
            );
            root.file(
                "run/systemd/resolve/resolv.conf",
                "nameserver 192.168.8.1\nnameserver 9.9.9.9\n",
            );
            let list = root.read();
            assert_eq!(
                rows(&list),
                [
                    (stub, "local stub", false),
                    ("192.168.8.1", "router", true),
                    ("9.9.9.9", "public", false)
                ]
            );
            assert_eq!(
                list.in_use().unwrap().source,
                "/run/systemd/resolve/resolv.conf"
            );
        }
        // The upstream server may already stand in the first file.
        let root = Root::new("stub-twice");
        root.file(
            "etc/resolv.conf",
            "nameserver 127.0.0.53\nnameserver 9.9.9.9\n",
        );
        root.file("run/systemd/resolve/resolv.conf", "nameserver 9.9.9.9\n");
        assert_eq!(
            rows(&root.read()),
            [
                ("127.0.0.53", "local stub", false),
                ("9.9.9.9", "public", true)
            ]
        );
        // Another program on loopback is measured as it is.
        let root = Root::new("dnsmasq");
        root.file("etc/resolv.conf", "nameserver 127.0.0.1\n");
        assert_eq!(rows(&root.read()), [("127.0.0.1", "local", true)]);
    }

    #[test]
    fn each_address_gets_its_kind() {
        let known = Known {
            root: Path::new("/nonexistent"),
            router: Some("192.168.8.1".parse().unwrap()),
            gateways: vec![
                ("192.168.8.1".parse().unwrap(), "eth0".into()),
                ("10.0.0.1".parse().unwrap(), "eth0".into()),
                ("fe80::1".parse().unwrap(), "eth0".into()),
            ],
        };
        for (word, want) in [
            ("127.0.0.1", ResolverKind::Local),
            ("::1", ResolverKind::Local),
            ("0.0.0.0", ResolverKind::Local),
            ("::ffff:127.0.0.1", ResolverKind::Local),
            ("192.168.8.1", ResolverKind::Router),
            ("::ffff:192.168.8.1", ResolverKind::Router),
            ("10.0.0.1", ResolverKind::Gateway),
            ("fe80::1%eth0", ResolverKind::Gateway),
            ("fe80::1", ResolverKind::Gateway),
            ("fe80::1%eth1", ResolverKind::LinkLocal),
            ("fe80::2%eth0", ResolverKind::LinkLocal),
            ("169.254.1.1", ResolverKind::LinkLocal),
            ("10.0.0.2", ResolverKind::Private),
            ("fd00::1", ResolverKind::Private),
            ("100.63.255.255", ResolverKind::Public),
            ("100.64.0.0", ResolverKind::Private),
            ("100.127.255.255", ResolverKind::Private),
            ("100.128.0.0", ResolverKind::Public),
            ("9.9.9.9", ResolverKind::Public),
            ("2001:db8::1", ResolverKind::Public),
        ] {
            assert_eq!(known.server(word, "test").unwrap().kind, want, "{word}");
        }
    }

    #[test]
    fn a_link_local_server_keeps_its_scope() {
        let root = Root::new("scope");
        for (word, scope) in [
            ("fe80::5%eth0", 7),
            ("fe80::5%3", 3),
            ("fe80::5%eth9", 0),
            ("fe80::5%../eth0", 0),
            ("fe80::5", 0),
        ] {
            root.file("etc/resolv.conf", &format!("nameserver {word}\n"));
            let list = root.read();
            let server = list.in_use().unwrap();
            assert_eq!(server.address, word);
            match server.socket(53) {
                SocketAddr::V6(a) => assert_eq!(a.scope_id(), scope, "{word}"),
                a => panic!("{a} is not IPv6"),
            }
        }
    }

    #[test]
    fn an_unreadable_or_cut_file_is_named() {
        let root = Root::new("missing");
        std::fs::remove_dir_all(root.0.join("proc")).unwrap();
        let list = root.read();
        assert!(list.in_use().is_none());
        assert_eq!(
            list.problems,
            [
                "/proc/net/route cannot be read: a gateway is not recognised",
                "/etc/resolv.conf cannot be read"
            ]
        );

        let root = Root::new("cut");
        let filler = "# filler\n".repeat(READ_CAP as usize / 9 + 1);
        root.file(
            "etc/resolv.conf",
            &format!("nameserver not-an-address\nnameserver 9.9.9.9\n{filler}"),
        );
        let list = root.read();
        assert_eq!(rows(&list), [("9.9.9.9", "public", true)]);
        assert_eq!(
            list.problems,
            [
                "/etc/resolv.conf is too long: only its start was read",
                "/etc/resolv.conf has a nameserver line without an address"
            ]
        );
    }
}
