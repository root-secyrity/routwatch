//! Latency statistics over bounded windows of samples.
//!
//! A window holds one target measured one way, so an ICMP RTT and a TCP
//! connect time never land in the same percentile. Loss is reported only for
//! ICMP and counts only probes that left this host.

use super::{NetworkSample, ProbeKind, ProbeOutcome, ProbeTarget};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

/// What a window measures: one target, one probe kind.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
pub struct WindowKey {
    pub target: ProbeTarget,
    pub kind: ProbeKind,
}

impl WindowKey {
    pub fn of(s: &NetworkSample) -> WindowKey {
        WindowKey {
            target: s.target.clone(),
            kind: s.kind,
        }
    }
}

/// Nearest-rank percentile: the value at one-based rank `ceil(p/100 * n)` of
/// the sorted input, the same rule as `incidents::gap_p95`. `None` when empty.
pub fn nearest_rank(xs: &[f64], p: u32) -> Option<f64> {
    let mut v: Vec<f64> = xs.iter().copied().filter(|x| x.is_finite()).collect();
    v.sort_by(|a, b| a.total_cmp(b));
    nearest_rank_sorted(&v, p)
}

/// [`nearest_rank`] over values already sorted ascending and finite, so one
/// sort serves several percentiles.
pub fn nearest_rank_sorted(sorted: &[f64], p: u32) -> Option<f64> {
    if sorted.is_empty() {
        return None;
    }
    let rank = (sorted.len() * p.min(100) as usize).div_ceil(100).max(1);
    Some(sorted[rank - 1])
}

/// Mean absolute difference between adjacent replies of one run. A pair
/// broken by a non-reply or by a run change is skipped, so a gap is never read
/// as variation. This is a plain average, not the RFC 3550 smoothed estimate.
pub fn jitter_ms(samples: &[NetworkSample]) -> Option<f64> {
    let mut sum = 0.0;
    let mut pairs = 0u32;
    for w in samples.windows(2) {
        let (a, b) = (&w[0], &w[1]);
        if a.run != b.run || b.at_unix_ms.saturating_sub(a.at_unix_ms) > super::radio::RUN_GAP_MS {
            continue;
        }
        if let (Some(x), Some(y)) = (a.rtt_ms, b.rtt_ms) {
            sum += (y - x).abs();
            pairs += 1;
        }
    }
    (pairs > 0).then_some(sum / pairs as f64)
}

/// Counts and figures for one window. Every count is a number of attempts.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LatencyStats {
    pub attempts: u32,
    pub replies: u32,
    /// Timeout and no-reply: sent, never answered.
    pub no_reply: u32,
    pub unreachable: u32,
    pub refused: u32,
    pub not_measured: u32,
    /// The probe never measured the path: tool, permission, resolver, parser.
    pub errors: u32,
    pub cancelled: u32,
    /// The newest sample's RTT, `None` when the newest was not a reply.
    pub current_ms: Option<f64>,
    pub min_ms: Option<f64>,
    pub max_ms: Option<f64>,
    pub mean_ms: Option<f64>,
    pub p50_ms: Option<f64>,
    pub p95_ms: Option<f64>,
    pub p99_ms: Option<f64>,
    pub jitter_ms: Option<f64>,
    /// ICMP only: unanswered over sent, where sent counts replies, no-replies
    /// and unreachables. `None` for TCP or when nothing was sent.
    pub loss_pct: Option<f64>,
}

/// Replies needed before P95 is shown: with fewer, the nearest rank is one
/// of the top two values and says nothing a maximum does not.
pub const P95_MIN_REPLIES: u32 = 20;
/// Replies needed before P99 is shown: under 100 the nearest-rank P99 is the
/// maximum itself.
pub const P99_MIN_REPLIES: u32 = 100;

impl LatencyStats {
    /// `p95_ms` when the window holds enough replies to mean something.
    pub fn p95_shown(&self) -> Option<f64> {
        self.p95_ms.filter(|_| self.replies >= P95_MIN_REPLIES)
    }

    /// `p99_ms` when the window holds enough replies to mean something.
    pub fn p99_shown(&self) -> Option<f64> {
        self.p99_ms.filter(|_| self.replies >= P99_MIN_REPLIES)
    }

    pub fn of(kind: ProbeKind, samples: &[NetworkSample]) -> LatencyStats {
        let mut s = LatencyStats {
            attempts: samples.len() as u32,
            ..LatencyStats::default()
        };
        let mut rtts = Vec::new();
        for x in samples {
            match x.outcome {
                ProbeOutcome::Success => {
                    s.replies += 1;
                    if let Some(r) = x.rtt_ms {
                        rtts.push(r);
                    }
                }
                ProbeOutcome::Timeout | ProbeOutcome::NoReply => s.no_reply += 1,
                ProbeOutcome::Unreachable => s.unreachable += 1,
                ProbeOutcome::ConnectionRefused => s.refused += 1,
                ProbeOutcome::NotMeasured => s.not_measured += 1,
                ProbeOutcome::Cancelled => s.cancelled += 1,
                ProbeOutcome::PermissionDenied
                | ProbeOutcome::ToolUnavailable
                | ProbeOutcome::ResolutionFailed
                | ProbeOutcome::InternalError => s.errors += 1,
            }
        }
        s.current_ms = samples.last().and_then(|x| x.rtt_ms);
        if !rtts.is_empty() {
            s.min_ms = rtts.iter().copied().reduce(f64::min);
            s.max_ms = rtts.iter().copied().reduce(f64::max);
            s.mean_ms = Some(rtts.iter().sum::<f64>() / rtts.len() as f64);
            s.p50_ms = nearest_rank(&rtts, 50);
            s.p95_ms = nearest_rank(&rtts, 95);
            s.p99_ms = nearest_rank(&rtts, 99);
        }
        s.jitter_ms = jitter_ms(samples);
        let sent = s.replies + s.no_reply + s.unreachable;
        if kind == ProbeKind::Icmp && sent > 0 {
            s.loss_pct = Some(f64::from(s.no_reply + s.unreachable) * 100.0 / f64::from(sent));
        }
        s
    }
}

/// The newest `cap` samples of one key, oldest first.
#[derive(Debug, Clone)]
pub struct LatencyWindow {
    key: WindowKey,
    cap: usize,
    samples: VecDeque<NetworkSample>,
}

impl LatencyWindow {
    pub fn new(key: WindowKey, cap: usize) -> LatencyWindow {
        LatencyWindow {
            key,
            cap: cap.max(1),
            samples: VecDeque::new(),
        }
    }

    pub fn key(&self) -> &WindowKey {
        &self.key
    }

    /// Add a sample of this window's key; a sample of another key is handed
    /// back untouched.
    pub fn push(&mut self, s: NetworkSample) -> Result<(), Box<NetworkSample>> {
        if WindowKey::of(&s) != self.key {
            return Err(Box::new(s));
        }
        self.samples.push_back(s);
        while self.samples.len() > self.cap {
            self.samples.pop_front();
        }
        Ok(())
    }

    pub fn len(&self) -> usize {
        self.samples.len()
    }

    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }

    pub fn samples(&self) -> Vec<NetworkSample> {
        self.samples.iter().cloned().collect()
    }

    pub fn stats(&self) -> LatencyStats {
        LatencyStats::of(self.key.kind, &self.samples())
    }
}

/// Windows by key, at most `max_windows` of them; the window updated longest
/// ago is dropped first.
#[derive(Debug, Clone)]
pub struct LatencyStore {
    max_windows: usize,
    per_window: usize,
    windows: Vec<LatencyWindow>,
}

impl LatencyStore {
    pub fn new(max_windows: usize, per_window: usize) -> LatencyStore {
        LatencyStore {
            max_windows: max_windows.max(1),
            per_window,
            windows: Vec::new(),
        }
    }

    pub fn push(&mut self, s: NetworkSample) {
        let key = WindowKey::of(&s);
        let mut w = match self.windows.iter().position(|w| w.key == key) {
            Some(i) => self.windows.remove(i),
            None => LatencyWindow::new(key, self.per_window),
        };
        let _ = w.push(s);
        self.windows.push(w);
        while self.windows.len() > self.max_windows {
            self.windows.remove(0);
        }
    }

    pub fn window(&self, key: &WindowKey) -> Option<&LatencyWindow> {
        self.windows.iter().find(|w| &w.key == key)
    }

    pub fn len(&self) -> usize {
        self.windows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.windows.is_empty()
    }

    /// Samples held over all windows.
    pub fn sample_count(&self) -> usize {
        self.windows.iter().map(|w| w.len()).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::super::{MeasurePhase, MeasureSource, ProbeRunId, TargetKind};
    use super::*;

    fn target(host: &str) -> ProbeTarget {
        ProbeTarget {
            kind: TargetKind::User,
            host: host.into(),
            port: None,
        }
    }

    fn s(run: u64, seq: u32, kind: ProbeKind, o: ProbeOutcome, rtt: Option<f64>) -> NetworkSample {
        NetworkSample::new(
            ProbeRunId(run),
            seq,
            target("192.0.2.1"),
            Some("192.0.2.1".into()),
            kind,
            MeasureSource::Cli,
            MeasurePhase::Standalone,
            1_000 + u64::from(seq),
            u64::from(seq) * 1_000,
            o,
            rtt,
        )
    }

    #[test]
    fn nearest_rank_agrees_with_gap_p95() {
        let sets: [&[u64]; 5] = [
            &[7],
            &[5, 1, 9],
            &[10, 20, 30, 40, 50, 60, 70, 80, 90, 100],
            &(1..=20).collect::<Vec<_>>(),
            &(1..=37).rev().collect::<Vec<_>>(),
        ];
        for xs in sets {
            let f: Vec<f64> = xs.iter().map(|&x| x as f64).collect();
            let mut g = xs.to_vec();
            assert_eq!(
                nearest_rank(&f, 95),
                crate::incidents::gap_p95(&mut g).map(|x| x as f64),
                "{xs:?}"
            );
        }
        assert_eq!(nearest_rank(&[], 95), None);
    }

    #[test]
    fn jitter_skips_a_pair_broken_by_a_gap_or_a_run_change() {
        use ProbeOutcome::*;
        let xs = vec![
            s(1, 1, ProbeKind::Icmp, Success, Some(10.0)),
            s(1, 2, ProbeKind::Icmp, Success, Some(14.0)),
            s(1, 3, ProbeKind::Icmp, NoReply, None),
            s(1, 4, ProbeKind::Icmp, Success, Some(40.0)),
            s(2, 1, ProbeKind::Icmp, Success, Some(11.0)),
            s(2, 2, ProbeKind::Icmp, Success, Some(13.0)),
        ];
        // Pairs: 10->14 (4) and 11->13 (2); 14->gap, gap->40 and 40->11 are
        // skipped.
        assert_eq!(jitter_ms(&xs), Some(3.0));
        assert_eq!(jitter_ms(&xs[..1]), None);
    }

    #[test]
    fn a_window_refuses_another_key_and_stays_bounded() {
        use ProbeOutcome::*;
        let icmp = s(1, 1, ProbeKind::Icmp, Success, Some(1.0));
        let mut w = LatencyWindow::new(WindowKey::of(&icmp), 3);
        let tcp = s(1, 1, ProbeKind::Tcp, Success, Some(1.0));
        assert!(
            w.push(tcp).is_err(),
            "a TCP time never joins an ICMP window"
        );
        for i in 1..=5 {
            w.push(s(1, i, ProbeKind::Icmp, Success, Some(f64::from(i))))
                .unwrap();
        }
        assert_eq!(w.len(), 3);
        assert_eq!(w.stats().min_ms, Some(3.0), "the oldest fell out");
    }

    #[test]
    fn the_store_is_bounded_in_windows_and_samples() {
        let mut st = LatencyStore::new(2, 4);
        for h in ["192.0.2.1", "192.0.2.2", "192.0.2.3"] {
            for i in 1..=10 {
                let mut x = s(1, i, ProbeKind::Icmp, ProbeOutcome::Success, Some(1.0));
                x.target = target(h);
                st.push(x);
            }
        }
        assert_eq!(st.len(), 2);
        assert_eq!(st.sample_count(), 8);
        let first = WindowKey {
            target: target("192.0.2.1"),
            kind: ProbeKind::Icmp,
        };
        assert!(st.window(&first).is_none(), "the stalest window went first");
    }

    #[test]
    fn loss_is_icmp_only_and_ignores_local_failures() {
        use ProbeOutcome::*;
        let tcp = vec![
            s(1, 1, ProbeKind::Tcp, Success, Some(2.0)),
            s(1, 2, ProbeKind::Tcp, ConnectionRefused, None),
        ];
        let st = LatencyStats::of(ProbeKind::Tcp, &tcp);
        assert_eq!(st.loss_pct, None);
        assert_eq!(st.refused, 1);
        let only_errors = vec![
            s(1, 1, ProbeKind::Icmp, ToolUnavailable, None),
            s(1, 2, ProbeKind::Icmp, PermissionDenied, None),
            s(1, 3, ProbeKind::Icmp, ResolutionFailed, None),
        ];
        let st = LatencyStats::of(ProbeKind::Icmp, &only_errors);
        assert_eq!(st.loss_pct, None, "nothing was sent, so nothing was lost");
        assert_eq!(st.errors, 3);
        assert_eq!(st.no_reply, 0);
    }

    #[test]
    fn network_phase2() {
        use ProbeOutcome::*;
        // Hand-computed fixture: replies 10, 20, 30, 40 ms around one
        // timeout, one no-reply, one unreachable, one tool failure and one
        // cancel.
        let xs = vec![
            s(1, 1, ProbeKind::Icmp, Success, Some(10.0)),
            s(1, 2, ProbeKind::Icmp, Success, Some(20.0)),
            s(1, 3, ProbeKind::Icmp, Timeout, None),
            s(1, 4, ProbeKind::Icmp, Success, Some(30.0)),
            s(1, 5, ProbeKind::Icmp, Success, Some(40.0)),
            s(1, 6, ProbeKind::Icmp, NoReply, None),
            s(1, 7, ProbeKind::Icmp, Unreachable, None),
            s(1, 8, ProbeKind::Icmp, ToolUnavailable, None),
            s(1, 9, ProbeKind::Icmp, Cancelled, None),
        ];
        let st = LatencyStats::of(ProbeKind::Icmp, &xs);
        assert_eq!(st.attempts, 9);
        assert_eq!(st.replies, 4);
        assert_eq!(st.no_reply, 2);
        assert_eq!(st.unreachable, 1);
        assert_eq!(st.errors, 1);
        assert_eq!(st.cancelled, 1);
        assert_eq!(st.current_ms, None, "the newest attempt was not a reply");
        assert_eq!(st.min_ms, Some(10.0));
        assert_eq!(st.max_ms, Some(40.0));
        assert_eq!(st.mean_ms, Some(25.0));
        // n = 4: ranks ceil(2) = 2, ceil(3.8) = 4, ceil(3.96) = 4.
        assert_eq!(st.p50_ms, Some(20.0));
        assert_eq!(st.p95_ms, Some(40.0));
        assert_eq!(st.p99_ms, Some(40.0));
        // Adjacent reply pairs: 10->20 and 30->40.
        assert_eq!(st.jitter_ms, Some(10.0));
        // Sent = 4 replies + 2 unanswered + 1 unreachable = 7; lost 3.
        let loss = st.loss_pct.unwrap();
        assert!((loss - 300.0 / 7.0).abs() < 1e-9, "{loss}");

        // The per-attempt parser feeds the same window.
        let text = "PING 192.0.2.1 (192.0.2.1) 56(84) bytes of data.\n\
            64 bytes from 192.0.2.1: icmp_seq=1 ttl=57 time=10.0 ms\n\
            64 bytes from 192.0.2.1: icmp_seq=3 ttl=57 time=30.0 ms\n\
            3 packets transmitted, 2 received, 33% packet loss\n";
        let p = super::super::probe::parse_ping_attempts(text, 3);
        let outcomes: Vec<_> = p.iter().map(|a| a.outcome).collect();
        assert_eq!(outcomes, vec![Success, NoReply, Success]);
    }

    #[test]
    fn percentile_display_thresholds() {
        let window = |n: u32| {
            let rows: Vec<_> = (1..=n)
                .map(|i| {
                    s(
                        1,
                        i,
                        ProbeKind::Icmp,
                        ProbeOutcome::Success,
                        Some(f64::from(i)),
                    )
                })
                .collect();
            LatencyStats::of(ProbeKind::Icmp, &rows)
        };
        assert!(window(19).p95_ms.is_some(), "the computed value is kept");
        assert_eq!(window(19).p95_shown(), None);
        assert_eq!(window(20).p95_shown(), Some(19.0));
        assert_eq!(window(99).p99_shown(), None);
        assert_eq!(window(100).p99_shown(), Some(99.0));
    }
}
