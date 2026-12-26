//! The judgement of a run: what its figures say, and how surely.
//!
//! The limits are provisional. They rest on one measurement of one mobile
//! network, so the reader always gets the figures beside the sentence.

use super::{DnsGroup, DnsOutcome, DnsReport};
use crate::network::stats::{nearest_rank, WindowKey};
use crate::network::{MeasurePhase, NetworkSample};
use crate::scrub::HIDDEN;
use serde::Serialize;
use std::net::IpAddr;

/// How far a Latency reply may lie from the end of the run.
pub const WINDOW_MS: u64 = 15 * 60 * 1000;
/// Replies a Latency stream needs before its median counts.
pub const MIN_REPLIES: usize = 5;
/// A median above this is slow.
pub const SLOW_MS: f64 = 150.0;
/// DNS is slow only above this many times the network.
pub const SLOW_RATIO: f64 = 2.0;
/// Answers each group needs for a sure judgement.
pub const SURE_ANSWERS: usize = 8;

/// What the Latency history says about the way out of the local network.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum DnsReading {
    #[default]
    None,
    /// Only targets on the local network answered.
    LocalOnly,
    FewOutside,
    Outside {
        address: String,
        median_ms: f64,
        replies: usize,
        newest_unix_ms: u64,
    },
}

/// The label of [`DnsReading::FewOutside`], written from [`MIN_REPLIES`].
static FEW_OUTSIDE: std::sync::LazyLock<String> =
    std::sync::LazyLock::new(|| format!("fewer than {MIN_REPLIES} outside replies"));

/// The slow limit as a sentence names it, written from [`SLOW_MS`].
pub fn slow_limit() -> String {
    format!("{SLOW_MS} ms")
}

/// How many times the network a ratio is, in words: `twice` for two.
pub fn ratio_word(ratio: f64) -> String {
    if ratio == 2.0 {
        "twice".to_string()
    } else {
        format!("{ratio} times")
    }
}

impl DnsReading {
    pub fn label(&self) -> &'static str {
        match self {
            DnsReading::None => "no network reading",
            DnsReading::LocalOnly => "local reading only",
            DnsReading::FewOutside => FEW_OUTSIDE.as_str(),
            DnsReading::Outside { .. } => "outside target",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DnsVerdict {
    #[default]
    NoAnswer,
    /// Something came back, and none of it was an answer.
    ErrorsOnly,
    NotEnough,
    /// The test name itself does not exist: a server that denies every name
    /// must not read as a healthy one.
    NameMissing,
    /// No network reading to compare with.
    FiguresOnly,
    BothFine,
    DnsSlow,
    NetworkSlow,
    BothSlow,
}

impl DnsVerdict {
    pub fn label(self) -> &'static str {
        match self {
            DnsVerdict::NoAnswer => "resolver did not answer",
            DnsVerdict::ErrorsOnly => "resolver answers with errors only",
            DnsVerdict::NotEnough => "not enough replies",
            DnsVerdict::NameMissing => "the test name does not exist here",
            DnsVerdict::FiguresOnly => "DNS measured, not judged",
            DnsVerdict::BothFine => "DNS and network are fine",
            DnsVerdict::DnsSlow => "DNS is slow, the network is fine",
            DnsVerdict::NetworkSlow => "the network is slow, DNS does not stand out",
            DnsVerdict::BothSlow => "DNS and network are slow",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DnsConfidence {
    High,
    Low,
}

impl DnsConfidence {
    pub fn label(self) -> &'static str {
        match self {
            DnsConfidence::High => "HIGH",
            DnsConfidence::Low => "LOW",
        }
    }
}

/// The resolver in use beside the router asked directly.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DnsVersus {
    ResolverFaster,
    RouterFaster,
    NoClearDifference,
}

impl DnsVersus {
    pub fn label(self) -> &'static str {
        match self {
            DnsVersus::ResolverFaster => "the resolver in use is faster",
            DnsVersus::RouterFaster => "the router is faster",
            DnsVersus::NoClearDifference => "no clear difference",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct DnsJudgement {
    pub verdict: DnsVerdict,
    /// Absent where nothing is judged.
    pub confidence: Option<DnsConfidence>,
    /// The first reason for a low confidence.
    pub reason: Option<String>,
    pub network: DnsReading,
    /// The median of the new names less that of the repeated one: an estimate
    /// of the lookup behind the resolver.
    pub beyond_ms: Option<f64>,
    pub router: Option<DnsVersus>,
}

impl DnsJudgement {
    /// The same judgement without the address of the network reading.
    pub fn redacted(&self) -> DnsJudgement {
        let mut out = self.clone();
        if let DnsReading::Outside { address, .. } = &mut out.network {
            *address = HIDDEN.into();
        }
        out
    }
}

/// True for an address on the public internet. IPv6 counts only global
/// unicast, so a public address on the local network still passes.
pub fn is_public_addr(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v) => {
            let [a, b, c, _] = v.octets();
            !(v.is_private()
                || v.is_loopback()
                || v.is_link_local()
                || v.is_documentation()
                || a == 0
                || a >= 224
                || (a == 100 && (64..128).contains(&b))
                || (a == 198 && (b == 18 || b == 19))
                || (a, b, c) == (192, 0, 0))
        }
        IpAddr::V6(v) => {
            let [a, b, ..] = v.segments();
            let documentation = (a, b) == (0x2001, 0xdb8) || (a == 0x3fff && b < 0x1000);
            a & 0xe000 == 0x2000 && !documentation
        }
    }
}

/// The network reading for a run that ended at `end`: the outside stream with
/// the newest reply among those with enough of them. A probe inside a speed
/// test measures a loaded path, so it never counts.
pub fn network_reading<'a>(
    samples: impl Iterator<Item = &'a NetworkSample>,
    end: u64,
) -> DnsReading {
    let mut local = false;
    let mut streams: Vec<(WindowKey, Vec<f64>, &NetworkSample)> = Vec::new();
    for s in samples {
        let (Some(ms), Some(ip)) = (s.rtt_ms, s.addr.as_ref().and_then(|a| a.parse().ok())) else {
            continue;
        };
        if s.phase != MeasurePhase::Standalone || s.at_unix_ms.abs_diff(end) > WINDOW_MS {
            continue;
        }
        if !is_public_addr(ip) {
            local = true;
            continue;
        }
        let key = WindowKey::of(s);
        match streams.iter_mut().find(|(k, ..)| *k == key) {
            Some((_, all, newest)) => {
                all.push(ms);
                if s.at_unix_ms >= newest.at_unix_ms {
                    *newest = s;
                }
            }
            None => streams.push((key, vec![ms], s)),
        }
    }
    let any = !streams.is_empty();
    streams
        .into_iter()
        .filter(|(_, all, _)| all.len() >= MIN_REPLIES)
        .max_by_key(|(.., newest)| newest.at_unix_ms)
        .and_then(|(_, all, newest)| {
            Some(DnsReading::Outside {
                address: newest.addr.clone()?,
                median_ms: nearest_rank(&all, 50)?,
                replies: all.len(),
                newest_unix_ms: newest.at_unix_ms,
            })
        })
        .unwrap_or(match (any, local) {
            (true, _) => DnsReading::FewOutside,
            (_, true) => DnsReading::LocalOnly,
            _ => DnsReading::None,
        })
}

fn compare(dns: f64, network: f64) -> DnsVerdict {
    let dns_slow = dns > SLOW_MS && dns > SLOW_RATIO * network;
    match (dns_slow, network > SLOW_MS) {
        (true, true) => DnsVerdict::BothSlow,
        (true, false) => DnsVerdict::DnsSlow,
        (false, true) => DnsVerdict::NetworkSlow,
        (false, false) => DnsVerdict::BothFine,
    }
}

/// A side is faster only when the middle halves of the two do not touch.
fn versus(resolver: &DnsGroup, router: &DnsGroup) -> Option<DnsVersus> {
    let (a, b) = (resolver.stats?, router.stats?);
    Some(if a.p75_ms < b.p25_ms {
        DnsVersus::ResolverFaster
    } else if b.p75_ms < a.p25_ms {
        DnsVersus::RouterFaster
    } else {
        DnsVersus::NoClearDifference
    })
}

/// Judge a finished run. A stopped run is not judged: its owner drops it.
pub fn judge_dns(r: &DnsReport, network: DnsReading) -> DnsJudgement {
    let cached = r.new_names_look_cached == Some(true);
    let mut out = DnsJudgement {
        router: r
            .router
            .as_ref()
            .filter(|_| !cached)
            .and_then(|g| versus(&r.new_names, g)),
        network,
        ..Default::default()
    };
    let groups = [&r.repeated, &r.new_names];
    if groups.iter().all(|g| g.answers == 0) {
        use DnsOutcome::{BadReply, Refused, Servfail};
        let errors = groups.iter().any(|g| {
            [Refused, Servfail, BadReply]
                .iter()
                .any(|o| g.outcomes.contains_key(o))
        });
        out.verdict = if errors {
            DnsVerdict::ErrorsOnly
        } else {
            DnsVerdict::NoAnswer
        };
        return out;
    }
    let (Some(repeated), Some(new)) = (r.repeated.stats, r.new_names.stats) else {
        out.verdict = DnsVerdict::NotEnough;
        return out;
    };
    let beyond = new.median_ms - repeated.median_ms;
    out.beyond_ms = (!cached && beyond >= 0.0).then_some(beyond);
    let denied = |o: DnsOutcome| r.repeated.outcomes.get(&o).copied().unwrap_or(0);
    if r.warm_up.outcome == DnsOutcome::Nxdomain
        && denied(DnsOutcome::Nxdomain) > denied(DnsOutcome::Reply)
    {
        out.verdict = DnsVerdict::NameMissing;
        out.confidence = Some(DnsConfidence::Low);
        out.reason = Some("the server denies the name itself, try another one".into());
        return out;
    }
    let DnsReading::Outside { median_ms: net, .. } = out.network else {
        out.verdict = DnsVerdict::FiguresOnly;
        return out;
    };
    out.verdict = compare(new.median_ms, net);
    let few = |what: &str, g: &DnsGroup| {
        (g.answers < SURE_ANSWERS)
            .then(|| format!("{what}: {} of {} replied", g.answers, g.queries.len()))
    };
    let edges = [new.p25_ms, new.p75_ms].map(|ms| compare(ms, net));
    out.reason = few("repeated name", &r.repeated)
        .or_else(|| few("new names", &r.new_names))
        .or_else(|| cached.then(|| "the new names look cached".into()))
        .or_else(|| {
            (edges != [out.verdict; 2])
                .then(|| "the quartiles of the new names do not agree".into())
        })
        .or_else(|| {
            (out.verdict == DnsVerdict::BothFine && new.median_ms > SLOW_MS).then(|| {
                format!(
                    "DNS is above {} but not above {} the network",
                    slow_limit(),
                    ratio_word(SLOW_RATIO)
                )
            })
        });
    out.confidence = Some(match out.reason {
        Some(_) => DnsConfidence::Low,
        None => DnsConfidence::High,
    });
    out
}

#[cfg(test)]
mod tests {
    use super::super::run::sample_report;
    use super::*;
    use crate::network::speed::SpeedPhase;
    use crate::network::{
        MeasureSource, ProbeKind, ProbeOutcome, ProbeRunId, ProbeTarget, TargetKind,
    };

    const END: u64 = 1_800_000_000_000;
    const OUT: &str = "9.9.9.9";

    fn probe(addr: Option<&str>, ms: f64, at: u64) -> NetworkSample {
        NetworkSample {
            run: ProbeRunId(1),
            seq: 1,
            target: ProbeTarget {
                kind: TargetKind::User,
                host: addr.unwrap_or("some-name").into(),
                port: None,
            },
            addr: addr.map(String::from),
            family: crate::network::AddrFamily::V4,
            kind: ProbeKind::Icmp,
            source: MeasureSource::Tui,
            phase: MeasurePhase::Standalone,
            at_unix_ms: at,
            mono_ms: 0,
            rtt_ms: Some(ms),
            outcome: ProbeOutcome::Success,
            detail: String::new(),
        }
    }

    fn five(addr: &str, ms: f64, at: u64) -> Vec<NetworkSample> {
        (0..5).map(|_| probe(Some(addr), ms, at)).collect()
    }

    fn read(samples: &[NetworkSample]) -> DnsReading {
        network_reading(samples.iter(), END)
    }

    fn outside(ms: f64) -> DnsReading {
        read(&five(OUT, ms, END))
    }

    #[test]
    fn a_public_address_is_told_from_a_local_one() {
        let table = [
            ("1.1.1.1", true),
            ("100.63.0.1", true),
            ("100.64.0.1", false),
            ("100.127.0.1", false),
            ("100.128.0.1", true),
            ("0.0.0.0", false),
            ("10.0.0.1", false),
            ("127.0.0.1", false),
            ("169.254.1.1", false),
            ("172.31.0.1", false),
            ("192.0.0.8", false),
            ("192.168.8.1", false),
            ("192.0.2.1", false),
            ("198.18.0.1", false),
            ("198.51.100.7", false),
            ("203.0.113.9", false),
            ("224.0.0.1", false),
            ("255.255.255.255", false),
            ("::", false),
            ("::1", false),
            ("::ffff:192.168.8.1", false),
            ("::ffff:1.1.1.1", true),
            ("fe80::1", false),
            ("fd00::1", false),
            ("ff02::1", false),
            ("2001:db8::1", false),
            ("3fff::1", false),
            ("2606:4700:4700::1111", true),
        ];
        for (ip, want) in table {
            assert_eq!(is_public_addr(ip.parse().unwrap()), want, "{ip}");
        }
    }

    #[test]
    fn only_outside_standalone_replies_make_a_reading() {
        assert_eq!(read(&[]), DnsReading::None);
        assert_eq!(read(&five("192.168.8.1", 1.0, END)), DnsReading::LocalOnly);
        let unnamed: Vec<_> = (0..9).map(|_| probe(None, 40.0, END)).collect();
        assert_eq!(read(&unnamed), DnsReading::None);
        let mut masked = five(OUT, 40.0, END);
        masked
            .iter_mut()
            .for_each(|s| s.addr = Some("(address 1)".into()));
        assert_eq!(read(&masked), DnsReading::None);
        let mut loaded = five(OUT, 900.0, END);
        for s in &mut loaded {
            s.phase = MeasurePhase::SpeedTest(SpeedPhase::Download);
        }
        assert_eq!(read(&loaded), DnsReading::None);
        let mut lost = five(OUT, 40.0, END);
        for s in &mut lost {
            (s.rtt_ms, s.outcome) = (None, ProbeOutcome::Timeout);
        }
        assert_eq!(read(&lost), DnsReading::None);
        assert_eq!(read(&five(OUT, 40.0, END)[..4]), DnsReading::FewOutside);
        // The gateway beside an outside target changes nothing.
        let mut both = five("192.168.8.1", 1.0, END);
        both.extend(five(OUT, 40.0, END));
        assert_eq!(read(&both), outside(40.0));
        // A local history gives no word about the network.
        let r = sample_report(&[5.0; 10], &[900.0; 10], None);
        let j = judge_dns(&r, read(&five("192.168.8.1", 1.0, END)));
        assert_eq!((j.verdict, j.confidence), (DnsVerdict::FiguresOnly, None));
        assert!(!j.verdict.label().contains("network"));
    }

    #[test]
    fn the_window_stands_on_the_run_and_the_newest_stream_wins() {
        for (at, counts) in [
            (END - WINDOW_MS, true),
            (END - WINDOW_MS - 1, false),
            (END + WINDOW_MS, true),
            (END + WINDOW_MS + 1, false),
        ] {
            let got = read(&five(OUT, 40.0, at));
            assert_eq!(matches!(got, DnsReading::Outside { .. }), counts, "{at}");
        }
        let mut two = five("8.8.8.8", 70.0, END - 10);
        two.extend(five(OUT, 40.0, END - 20));
        // The newest reply of all belongs to a stream with too few of them.
        two.push(probe(Some("1.1.1.1"), 5.0, END));
        assert_eq!(
            read(&two),
            DnsReading::Outside {
                address: "8.8.8.8".into(),
                median_ms: 70.0,
                replies: 5,
                newest_unix_ms: END - 10,
            }
        );
    }

    #[test]
    fn each_limit_has_two_sides() {
        use DnsVerdict::{BothFine, BothSlow, DnsSlow, NetworkSlow};
        for (dns, network, want) in [
            (150.0, 10.0, BothFine),
            (150.1, 10.0, DnsSlow),
            (200.0, 100.0, BothFine),
            (200.1, 100.0, DnsSlow),
            (100.0, 150.0, BothFine),
            (100.0, 150.1, NetworkSlow),
            (400.0, 200.0, NetworkSlow),
            (400.1, 200.0, BothSlow),
        ] {
            let r = sample_report(&[5.0; 10], &[dns; 10], None);
            let j = judge_dns(&r, outside(network));
            assert_eq!(j.verdict, want, "{dns} beside {network}");
            // Fine by the ratio alone is not said with confidence.
            let sure = dns != 200.0;
            assert_eq!(j.confidence == Some(DnsConfidence::High), sure, "{dns}");
            assert_eq!(j.reason.is_none(), sure);
        }
        // Three slow answers of ten move P75 over the limit and not the median.
        let mut new = [100.0; 10];
        new[..3].fill(400.0);
        let j = judge_dns(&sample_report(&[5.0; 10], &new, None), outside(40.0));
        assert_eq!(
            (j.verdict, j.confidence),
            (BothFine, Some(DnsConfidence::Low))
        );
        assert_eq!(
            j.reason.as_deref(),
            Some("the quartiles of the new names do not agree")
        );
    }

    #[test]
    fn missing_replies_lower_the_judgement_and_then_end_it() {
        let ten = [60.0; 10];
        let judge = |a: &[f64], b: &[f64]| judge_dns(&sample_report(a, b, None), outside(40.0));
        let low = Some(DnsConfidence::Low);
        assert_eq!(judge(&ten[..8], &ten).verdict, DnsVerdict::BothFine);
        assert_eq!(
            judge(&[5.0; 8], &ten[..8]).confidence,
            Some(DnsConfidence::High)
        );
        let j = judge(&[5.0; 7], &ten[..7]);
        assert_eq!(j.confidence, low);
        assert_eq!(j.reason.as_deref(), Some("repeated name: 7 of 10 replied"));
        let j = judge(&[5.0; 10], &ten[..5]);
        assert_eq!(j.confidence, low);
        assert_eq!(j.reason.as_deref(), Some("new names: 5 of 10 replied"));
        for j in [judge(&[5.0; 10], &ten[..4]), judge(&[5.0; 4], &ten)] {
            assert_eq!((j.verdict, j.confidence), (DnsVerdict::NotEnough, None));
        }
        assert_eq!(judge(&[5.0; 10], &[]).verdict, DnsVerdict::NotEnough);
        let j = judge(&[], &[]);
        assert_eq!((j.verdict, j.confidence), (DnsVerdict::NoAnswer, None));
        for outcome in [
            DnsOutcome::Refused,
            DnsOutcome::Servfail,
            DnsOutcome::BadReply,
        ] {
            let mut r = sample_report(&[], &[], None);
            r.new_names.outcomes.insert(outcome, 1);
            let j = judge_dns(&r, outside(40.0));
            assert_eq!(j.verdict, DnsVerdict::ErrorsOnly, "{outcome:?}");
        }
    }

    #[test]
    fn a_denied_test_name_never_reads_as_healthy() {
        let mut r = sample_report(&[5.0; 10], &[60.0; 10], None);
        r.warm_up.outcome = DnsOutcome::Nxdomain;
        assert_eq!(judge_dns(&r, outside(40.0)).verdict, DnsVerdict::BothFine);
        r.repeated.outcomes = [(DnsOutcome::Nxdomain, 5), (DnsOutcome::Reply, 5)].into();
        assert_eq!(judge_dns(&r, outside(40.0)).verdict, DnsVerdict::BothFine);
        r.repeated.outcomes = [(DnsOutcome::Nxdomain, 6), (DnsOutcome::Reply, 4)].into();
        for reading in [outside(40.0), DnsReading::None] {
            let j = judge_dns(&r, reading);
            assert_eq!(j.verdict, DnsVerdict::NameMissing);
            assert_eq!(j.confidence, Some(DnsConfidence::Low));
            assert!(
                j.reason.is_some() && j.beyond_ms.is_some(),
                "the times stay"
            );
        }
        r.new_names = sample_report(&[], &[60.0; 4], None).new_names;
        assert_eq!(judge_dns(&r, outside(40.0)).verdict, DnsVerdict::NotEnough);
    }

    #[test]
    fn the_split_and_the_router_need_honest_figures() {
        let spread = [40.0, 40.0, 50.0, 60.0, 60.0, 70.0, 70.0, 80.0, 90.0, 90.0];
        // P25 to P75 of `spread` is 50 to 80.
        for (router, want) in [
            ([80.0; 10], DnsVersus::NoClearDifference),
            ([80.1; 10], DnsVersus::ResolverFaster),
            ([50.0; 10], DnsVersus::NoClearDifference),
            ([49.9; 10], DnsVersus::RouterFaster),
        ] {
            let r = sample_report(&[5.0; 10], &spread, Some(&router));
            let j = judge_dns(&r, DnsReading::None);
            assert_eq!(j.router, Some(want), "{}", router[0]);
            assert_eq!(j.beyond_ms, Some(55.0));
        }
        let r = sample_report(&[5.0; 10], &spread, Some(&[1.0; 4]));
        assert_eq!(judge_dns(&r, DnsReading::None).router, None);
        // As fast as the repeated name: neither a split nor a comparison.
        let r = sample_report(&[5.0; 10], &[4.0; 10], Some(&[90.0; 10]));
        let j = judge_dns(&r, outside(40.0));
        assert_eq!((j.beyond_ms, j.router), (None, None));
        assert_eq!(j.confidence, Some(DnsConfidence::Low));
        assert_eq!(j.reason.as_deref(), Some("the new names look cached"));
    }

    #[test]
    fn a_masked_judgement_names_no_target() {
        let r = sample_report(&[5.0; 10], &[60.0; 10], None);
        let j = judge_dns(&r, outside(40.0));
        let json = |j: &DnsJudgement| serde_json::to_string(j).unwrap();
        assert!(json(&j).contains(OUT));
        assert!(!json(&j.redacted()).contains(OUT));
        assert_eq!(j.redacted().verdict, j.verdict);
    }
}
