//! The few DNS messages a run needs (RFC 1035): one question out, and a
//! verdict about what came back.

use serde::Serialize;

/// The longest message read. A reply without EDNS has 512 bytes; some servers
/// send more, and one past this is damaged or hostile.
pub const MAX_MESSAGE: usize = 4096;
/// Characters kept of the text a server gives about itself.
const TEXT_CAP: usize = 64;
/// The longest test name: 253 characters less a random label and its dot.
const NAME_CAP: usize = 236;
const HEADER: usize = 12;

/// What one query ended as. Only an answer carries a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DnsOutcome {
    Reply,
    /// The name does not exist: a complete answer, and the expected one for a
    /// random name.
    Nxdomain,
    Servfail,
    Refused,
    Timeout,
    /// Nothing listens on the port.
    PortClosed,
    Unreachable,
    /// Our reply, but damaged, without its question or with another code.
    BadReply,
    Cancelled,
    /// The group ended before this query.
    NotSent,
    /// This host could not send it.
    LocalError,
}

impl DnsOutcome {
    pub fn is_answer(self) -> bool {
        matches!(self, DnsOutcome::Reply | DnsOutcome::Nxdomain)
    }

    pub fn label(self) -> &'static str {
        match self {
            DnsOutcome::Reply => "reply",
            DnsOutcome::Nxdomain => "nxdomain",
            DnsOutcome::Servfail => "servfail",
            DnsOutcome::Refused => "refused",
            DnsOutcome::Timeout => "timeout",
            DnsOutcome::PortClosed => "port closed",
            DnsOutcome::Unreachable => "unreachable",
            DnsOutcome::BadReply => "bad reply",
            DnsOutcome::Cancelled => "cancelled",
            DnsOutcome::NotSent => "not sent",
            DnsOutcome::LocalError => "local error",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DnsQuestion {
    pub name: String,
    qtype: u16,
    qclass: u16,
}

impl DnsQuestion {
    /// The IPv4 address of `name`.
    pub fn address(name: impl Into<String>) -> DnsQuestion {
        DnsQuestion {
            name: name.into(),
            qtype: 1,
            qclass: 1,
        }
    }

    /// The software text a server may give about itself: `version.bind`, TXT,
    /// class CHAOS.
    pub fn software() -> DnsQuestion {
        DnsQuestion {
            name: "version.bind".into(),
            qtype: 16,
            qclass: 3,
        }
    }
}

/// What a received message is to the question that waits for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DnsDecoded {
    /// Another id or another question: keep waiting.
    NotOurs,
    /// Cut to fit a datagram: ask again over TCP.
    Truncated,
    Done(DnsOutcome, Option<String>),
}

/// Accept a name a run can put random labels under, without its final dot. The
/// message never repeats the name, so a redacted command stays redacted.
pub fn check_test_name(name: &str) -> Result<String, String> {
    let name = name.strip_suffix('.').unwrap_or(name);
    if name.parse::<std::net::IpAddr>().is_ok() {
        return Err("the test name is an address: pass a domain name".into());
    }
    if name.len() > NAME_CAP {
        return Err(format!(
            "the test name has {} characters: at most {NAME_CAP} leave room for a random label",
            name.len()
        ));
    }
    let good = |label: &str| {
        (1..=63).contains(&label.len())
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    };
    if !name.split('.').all(good) {
        return Err(
            "the test name is not a domain name: labels of 1 to 63 letters, digits, - or _".into(),
        );
    }
    Ok(name.to_string())
}

/// The name as length-prefixed labels.
fn wire_name(name: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(name.len() + 2);
    for label in name.split('.') {
        out.push(label.len() as u8);
        out.extend_from_slice(label.as_bytes());
    }
    out.push(0);
    out
}

/// One question with recursion desired. The name went through
/// [`check_test_name`] or is a constant.
pub fn encode_query(id: u16, q: &DnsQuestion) -> Vec<u8> {
    let mut out = Vec::with_capacity(HEADER + q.name.len() + 6);
    for word in [id, 0x0100, 1, 0, 0, 0] {
        out.extend_from_slice(&word.to_be_bytes());
    }
    out.extend_from_slice(&wire_name(&q.name));
    out.extend_from_slice(&q.qtype.to_be_bytes());
    out.extend_from_slice(&q.qclass.to_be_bytes());
    out
}

fn word(msg: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes([*msg.get(at)?, *msg.get(at + 1)?]))
}

/// The name at `at` without compression, and the place after it. A pointer may
/// only lead backwards, so a loop ends the read instead of running on.
fn read_name(msg: &[u8], at: usize) -> Option<(Vec<u8>, usize)> {
    let mut out = Vec::new();
    let (mut pos, mut floor, mut after) = (at, at, None);
    loop {
        let len = usize::from(*msg.get(pos)?);
        match len & 0xC0 {
            0 => {
                out.extend_from_slice(msg.get(pos..=pos + len)?);
                pos += 1 + len;
                if out.len() > 255 {
                    return None;
                }
                if len == 0 {
                    return Some((out, after.unwrap_or(pos)));
                }
            }
            0xC0 => {
                let to = usize::from(word(msg, pos)? & 0x3FFF);
                after = after.or(Some(pos + 2));
                if to >= floor {
                    return None;
                }
                (pos, floor) = (to, to);
            }
            _ => return None,
        }
    }
}

/// Walk the answer records. `None` when one does not fit the message; otherwise
/// the text of the first TXT record of the asked class, when there is one.
fn read_answers(msg: &[u8], mut at: usize, q: &DnsQuestion) -> Option<Option<String>> {
    let mut text = None;
    for _ in 0..word(msg, 6)? {
        let (_, next) = read_name(msg, at)?;
        let (rtype, class) = (word(msg, next)?, word(msg, next + 2)?);
        let len = usize::from(word(msg, next + 8)?);
        at = next + 10 + len;
        let mut data = msg.get(next + 10..at)?;
        if rtype == 16 && q.qtype == 16 && class == q.qclass && text.is_none() {
            let mut joined = Vec::new();
            while let Some((&n, rest)) = data.split_first() {
                joined.extend_from_slice(rest.get(..usize::from(n))?);
                data = &rest[usize::from(n)..];
            }
            text = Some(clean(&joined));
        }
    }
    Some(text)
}

/// The text comes from the network and goes to a terminal: only printable ASCII
/// stays.
fn clean(raw: &[u8]) -> String {
    let kept = raw
        .iter()
        .filter(|b| b.is_ascii_graphic() || **b == b' ')
        .map(|b| char::from(*b));
    kept.take(TEXT_CAP).collect::<String>().trim().to_string()
}

/// Read one message from the connected server as the reply to `q`.
pub fn decode_reply(msg: &[u8], id: u16, q: &DnsQuestion) -> DnsDecoded {
    const BAD: DnsDecoded = DnsDecoded::Done(DnsOutcome::BadReply, None);
    if word(msg, 0) != Some(id) {
        return DnsDecoded::NotOurs;
    }
    let (Some(flags), Some(questions)) = (word(msg, 2), word(msg, 4)) else {
        return BAD;
    };
    let is_reply = flags & 0x8000 != 0 && flags & 0x7800 == 0;
    if msg.len() < HEADER || msg.len() > MAX_MESSAGE || !is_reply {
        return BAD;
    }
    let code = match flags & 0x000F {
        0 => DnsOutcome::Reply,
        2 => DnsOutcome::Servfail,
        3 => DnsOutcome::Nxdomain,
        5 => DnsOutcome::Refused,
        _ => DnsOutcome::BadReply,
    };
    // A server may refuse without repeating the question, never answer so.
    if questions == 0 && !code.is_answer() {
        return DnsDecoded::Done(code, None);
    }
    if questions != 1 {
        return BAD;
    }
    let Some((name, at)) = read_name(msg, HEADER) else {
        return BAD;
    };
    let (Some(qtype), Some(qclass)) = (word(msg, at), word(msg, at + 2)) else {
        return BAD;
    };
    // Length bytes are at most 63, below every letter, so the comparison
    // without case is safe on the whole name.
    if !name.eq_ignore_ascii_case(&wire_name(&q.name)) || (qtype, qclass) != (q.qtype, q.qclass) {
        return DnsDecoded::NotOurs;
    }
    if flags & 0x0200 != 0 {
        return DnsDecoded::Truncated;
    }
    if !code.is_answer() {
        return DnsDecoded::Done(code, None);
    }
    match read_answers(msg, at + 4, q) {
        Some(text) => DnsDecoded::Done(code, text.filter(|t| !t.is_empty())),
        None => BAD,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BAD: DnsDecoded = DnsDecoded::Done(DnsOutcome::BadReply, None);

    fn done(outcome: DnsOutcome) -> DnsDecoded {
        DnsDecoded::Done(outcome, None)
    }

    /// The query turned into a reply with these flags and answer records.
    fn reply(id: u16, q: &DnsQuestion, flags: u16, answers: &[&[u8]]) -> Vec<u8> {
        let mut m = encode_query(id, q);
        m[2..4].copy_from_slice(&flags.to_be_bytes());
        m[6..8].copy_from_slice(&(answers.len() as u16).to_be_bytes());
        for a in answers {
            m.extend_from_slice(a);
        }
        m
    }

    /// An A record whose owner points at the question.
    const A: &[u8] = &[0xC0, 12, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4, 192, 0, 2, 7];

    fn txt(strings: &[&[u8]]) -> Vec<u8> {
        let data: Vec<u8> = strings
            .iter()
            .flat_map(|s| [&[s.len() as u8], *s].concat())
            .collect();
        let mut r = vec![0xC0, 12, 0, 16, 0, 3, 0, 0, 0, 0];
        r.extend_from_slice(&(data.len() as u16).to_be_bytes());
        r.extend_from_slice(&data);
        r
    }

    #[test]
    fn a_query_is_encoded_byte_for_byte() {
        assert_eq!(
            encode_query(0xABCD, &DnsQuestion::address("ab.example")),
            *b"\xAB\xCD\x01\x00\0\x01\0\0\0\0\0\0\x02ab\x07example\0\0\x01\0\x01"
        );
        assert_eq!(
            encode_query(1, &DnsQuestion::software()),
            *b"\0\x01\x01\x00\0\x01\0\0\0\0\0\0\x07version\x04bind\0\0\x10\0\x03"
        );
    }

    #[test]
    fn each_answer_code_has_its_outcome() {
        let q = DnsQuestion::address("example.com");
        for (rcode, want) in [
            (0, DnsOutcome::Reply),
            (1, DnsOutcome::BadReply),
            (2, DnsOutcome::Servfail),
            (3, DnsOutcome::Nxdomain),
            (4, DnsOutcome::BadReply),
            (5, DnsOutcome::Refused),
        ] {
            let m = reply(9, &q, 0x8180 | rcode, &[]);
            assert_eq!(decode_reply(&m, 9, &q), done(want), "code {rcode}");
            let mut bare = m[..HEADER].to_vec();
            bare[4..6].copy_from_slice(&[0, 0]);
            let want = if want.is_answer() {
                DnsOutcome::BadReply
            } else {
                want
            };
            assert_eq!(decode_reply(&bare, 9, &q), done(want), "bare code {rcode}");
        }
        let m = reply(9, &q, 0x8180, &[A, A]);
        assert_eq!(decode_reply(&m, 9, &q), done(DnsOutcome::Reply));
        let cut = reply(9, &q, 0x8380, &[]);
        assert_eq!(decode_reply(&cut, 9, &q), DnsDecoded::Truncated);
        let answers = [DnsOutcome::Reply, DnsOutcome::Nxdomain];
        assert!(answers.iter().all(|o| o.is_answer()));
        assert!(!DnsOutcome::Timeout.is_answer());
    }

    #[test]
    fn a_reply_for_another_question_is_not_ours() {
        let q = DnsQuestion::address("example.com");
        let m = reply(9, &q, 0x8180, &[A]);
        assert_eq!(decode_reply(&m, 8, &q), DnsDecoded::NotOurs);
        let upper = DnsQuestion::address("EXAMPLE.com");
        assert_eq!(decode_reply(&m, 9, &upper), done(DnsOutcome::Reply));
        let other = DnsQuestion::address("example.net");
        assert_eq!(decode_reply(&m, 9, &other), DnsDecoded::NotOurs);
        let mut kind = q.clone();
        kind.qtype = 28;
        assert_eq!(decode_reply(&m, 9, &kind), DnsDecoded::NotOurs);
        assert_eq!(decode_reply(&[], 9, &q), DnsDecoded::NotOurs);
        assert_eq!(decode_reply(&[0], 9, &q), DnsDecoded::NotOurs);
    }

    #[test]
    fn a_damaged_message_is_a_bad_reply() {
        let q = DnsQuestion::address("example.com");
        let good = reply(9, &q, 0x8180, &[A]);
        for n in 2..good.len() {
            assert_eq!(decode_reply(&good[..n], 9, &q), BAD, "cut at {n}");
        }
        // Our own query sent back, a message past the cap, two questions.
        assert_eq!(decode_reply(&encode_query(9, &q), 9, &q), BAD);
        let mut long = good.clone();
        long.resize(MAX_MESSAGE, 0);
        assert_eq!(decode_reply(&long, 9, &q), done(DnsOutcome::Reply));
        long.push(0);
        assert_eq!(decode_reply(&long, 9, &q), BAD);
        let mut two = good.clone();
        two[5] = 2;
        assert_eq!(decode_reply(&two, 9, &q), BAD);
        // A question that points at itself, and an owner that points forwards.
        let mut own = good[..HEADER].to_vec();
        own.extend_from_slice(&[0xC0, 12, 0, 1, 0, 1]);
        assert_eq!(decode_reply(&own, 9, &q), BAD);
        let mut ahead = good.clone();
        let owner = good.len() - A.len();
        ahead[owner + 1] = owner as u8 + 2;
        assert_eq!(decode_reply(&ahead, 9, &q), BAD);
        // Fixed pseudo-random damage: every message must come back as a value.
        let mut seed = 0x2545_F491_4F6C_DD1Du64;
        for _ in 0..20_000 {
            let mut m = good.clone();
            for _ in 0..3 {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                let at = 2 + (seed >> 8) as usize % (m.len() - 2);
                m[at] = seed as u8;
            }
            let _ = decode_reply(&m, 9, &q);
        }
    }

    #[test]
    fn software_text_is_cleaned() {
        let q = DnsQuestion::software();
        let read = |strings: &[&[u8]]| {
            let record = txt(strings);
            decode_reply(&reply(9, &q, 0x8180, &[&record]), 9, &q)
        };
        let text = |s: &str| DnsDecoded::Done(DnsOutcome::Reply, Some(s.into()));
        assert_eq!(read(&[b"dnsmasq", b"-2.90"]), text("dnsmasq-2.90"));
        assert_eq!(read(&[b"a\x1b[31m\n\xE2\x80\xAEb\x07 "]), text("a[31mb"));
        assert_eq!(read(&[&[b'x'; 200]]), text(&"x".repeat(64)));
        assert_eq!(read(&[b"\x1b\n"]), done(DnsOutcome::Reply));
        assert_eq!(read(&[]), done(DnsOutcome::Reply));
        // A string longer than its record.
        let mut torn = txt(&[b"abc"]);
        torn[12] = 9;
        assert_eq!(decode_reply(&reply(9, &q, 0x8180, &[&torn]), 9, &q), BAD);
        // The text of a TXT record is not read into an address query.
        let a = DnsQuestion::address("example.com");
        let m = reply(9, &a, 0x8180, &[&txt(&[b"abc"])]);
        assert_eq!(decode_reply(&m, 9, &a), done(DnsOutcome::Reply));
    }

    #[test]
    fn a_test_name_is_checked() {
        let label = "a".repeat(63);
        for good in ["example.com", "xn--p1ai", "_srv.a-b.example", &label] {
            assert_eq!(check_test_name(good).as_deref(), Ok(good));
        }
        assert_eq!(check_test_name("example.com.").unwrap(), "example.com");
        let long = format!("{}.{}", [label.as_str(); 3].join("."), "b".repeat(44));
        assert_eq!(long.len(), NAME_CAP);
        let full = format!("{}.{long}", "0".repeat(16));
        assert_eq!(wire_name(&full).len(), 255, "the longest name DNS allows");
        assert!(check_test_name(&long).is_ok());
        for bad in [
            "",
            ".",
            "a..b",
            ".a",
            "-a.b",
            "a-.b",
            "a b",
            "ex\u{e4}mple.com",
            "a/b",
            "192.0.2.1",
            "2001:db8::1",
            &format!("{label}a"),
            &format!("{long}b"),
        ] {
            let e = check_test_name(bad).unwrap_err();
            assert!(bad.len() < 3 || !e.contains(bad), "{e}");
        }
    }
}
