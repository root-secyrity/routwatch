//! DNS as this host sees it: which servers it knows, and how fast the one in
//! use answers.
//!
//! The module takes values (file roots, addresses, a name) and returns a
//! serialisable result. It draws nothing and opens no router session, so every
//! front end can share one result; `the_module_imports_no_screen_and_no_router`
//! holds that.

mod resolvers;
mod run;
mod session;
mod verdict;
mod wire;

pub use resolvers::{resolvers_from, DnsServer, ResolverKind, ResolverList};
pub use run::{
    dns_gate, run_dns, DnsGroup, DnsPlanRun, DnsQuery, DnsReport, DnsSoftware, DnsStats,
    MAX_QUERIES,
};
pub use session::DnsSession;
pub use verdict::{
    is_public_addr, judge_dns, network_reading, ratio_word, slow_limit, DnsConfidence,
    DnsJudgement, DnsReading, DnsVerdict, DnsVersus, MIN_REPLIES, SLOW_MS, SLOW_RATIO,
    SURE_ANSWERS, WINDOW_MS,
};
pub use wire::{check_test_name, decode_reply, encode_query, DnsDecoded, DnsOutcome, DnsQuestion};

/// The name a run asks for unless the user gives another.
pub const DNS_TEST_NAME: &str = "example.com";

#[cfg(test)]
pub(crate) use run::sample_report;

#[cfg(test)]
mod tests {
    /// Reads the directory at run time, so a file added later is covered.
    #[test]
    fn the_module_imports_no_screen_and_no_router() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/src/network/dns");
        // Written in halves so this list does not match itself.
        let banned = [
            concat!("rata", "tui"),
            concat!("Huawei", "Client"),
            concat!("crate", "::ui"),
            concat!("crate", "::app"),
            concat!("crate", "::router"),
            concat!("crate", "::{"),
            concat!("super::", "super::super"),
        ];
        let mut files = 0;
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let text = std::fs::read_to_string(&path).unwrap();
            files += 1;
            for word in banned {
                assert!(!text.contains(word), "{}: {word}", path.display());
            }
        }
        assert!(files >= 6, "only {files} files read");
    }
}
