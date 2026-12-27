//! Bounded measurement storage: one ordered history per target and probe kind.
//!
//! Every sample that does not land in a history is counted by the reason it
//! did not, so a local storage limit is never mistaken for a network result.
use super::{stats::WindowKey, NetworkSample};

/// Rows kept per stream before the oldest row is evicted.
pub const HISTORY: usize = 4320;
/// Streams kept at once; a new key evicts an unprotected stream first.
pub const STREAMS: usize = 8;

/// Why samples did not stay in a history. None of these is packet loss.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StoreCounters {
    /// Rows removed from the front of a full history.
    pub evicted: u64,
    /// Samples whose `(at_unix_ms, run, seq)` was already stored.
    pub duplicates: u64,
    /// Samples with no stream to go to: every stream was selected or owned by
    /// a running job.
    pub unplaced: u64,
    /// Samples refused for an invalid host.
    pub rejected: u64,
}

pub(crate) struct Stream {
    pub key: WindowKey,
    pub rows: Vec<NetworkSample>,
}

/// What `insert` did with one sample.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placed {
    /// Stored in the stream at this index.
    Stored(usize),
    Duplicate,
    Unplaced,
    Rejected,
}

#[derive(Default)]
pub struct MeasureStore {
    pub(crate) streams: Vec<Stream>,
    pub counters: StoreCounters,
}

impl MeasureStore {
    pub fn len(&self) -> usize {
        self.streams.len()
    }

    pub fn is_empty(&self) -> bool {
        self.streams.is_empty()
    }

    pub fn key(&self, i: usize) -> Option<&WindowKey> {
        self.streams.get(i).map(|s| &s.key)
    }

    pub fn rows(&self, i: usize) -> &[NetworkSample] {
        self.streams.get(i).map_or(&[], |s| s.rows.as_slice())
    }

    pub fn position(&self, key: &WindowKey) -> Option<usize> {
        self.streams.iter().position(|s| &s.key == key)
    }

    /// Every stored sample, stream by stream.
    pub fn all(&self) -> impl Iterator<Item = &NetworkSample> {
        self.streams.iter().flat_map(|s| s.rows.iter())
    }

    pub fn latest(&self) -> impl Iterator<Item = &NetworkSample> {
        self.streams.iter().filter_map(|s| s.rows.last())
    }

    /// The stream for `key`, created when absent. At capacity the first stream
    /// that is neither `selected` nor in `protected` makes room; `None` when
    /// every stream is protected. The second value is the index of a removed
    /// stream, so the caller can shift its own selection.
    pub fn ensure(
        &mut self,
        key: WindowKey,
        protected: &[WindowKey],
        selected: usize,
    ) -> Option<(usize, Option<usize>)> {
        let keys: Vec<&WindowKey> = self.streams.iter().map(|s| &s.key).collect();
        let removed = Self::makes_room(&keys, &key, protected, selected)?;
        if let Some(i) = self.position(&key) {
            return Some((i, None));
        }
        if let Some(i) = removed {
            self.streams.remove(i);
        }
        self.streams.push(Stream {
            key,
            rows: Vec::new(),
        });
        Some((self.streams.len() - 1, removed))
    }

    /// What storing `key` among `keys` costs: `Some(None)` when it is there
    /// or there is room, `Some(Some(i))` when stream `i` goes (the first
    /// that is neither `selected` nor in `protected`), `None` when every
    /// stream is kept. The one rule [`ensure`](Self::ensure) and a form's
    /// warning both read, so the stream named is the stream removed.
    pub fn makes_room(
        keys: &[&WindowKey],
        key: &WindowKey,
        protected: &[WindowKey],
        selected: usize,
    ) -> Option<Option<usize>> {
        if keys.contains(&key) || keys.len() < STREAMS {
            return Some(None);
        }
        keys.iter()
            .enumerate()
            .position(|(i, k)| i != selected && !protected.contains(k))
            .map(Some)
    }

    /// Store one sample in time order. The caller has already sanitised it.
    pub fn insert(
        &mut self,
        s: NetworkSample,
        protected: &[WindowKey],
        selected: usize,
    ) -> (Placed, Option<usize>) {
        if s.target.host.len() > 253 || s.target.host.chars().any(char::is_control) {
            self.counters.rejected += 1;
            return (Placed::Rejected, None);
        }
        let Some((index, removed)) = self.ensure(WindowKey::of(&s), protected, selected) else {
            self.counters.unplaced += 1;
            return (Placed::Unplaced, None);
        };
        let rows = &mut self.streams[index].rows;
        let key = |s: &NetworkSample| (s.at_unix_ms, s.run, s.seq);
        let Err(i) = rows.binary_search_by_key(&key(&s), key) else {
            self.counters.duplicates += 1;
            return (Placed::Duplicate, removed);
        };
        rows.insert(i, s);
        if rows.len() > HISTORY {
            rows.remove(0);
            self.counters.evicted += 1;
        }
        (Placed::Stored(index), removed)
    }

    #[cfg(test)]
    pub(crate) fn set_port(&mut self, i: usize, port: u16) {
        self.streams[i].key.target.port = Some(port);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::network::{
        stats::LatencyStats, MeasurePhase, MeasureSource, ProbeKind, ProbeOutcome, ProbeRunId,
        ProbeTarget, TargetKind,
    };

    fn sample(host: &str, seq: u32) -> NetworkSample {
        NetworkSample::new(
            ProbeRunId(1),
            seq,
            ProbeTarget {
                kind: TargetKind::User,
                host: host.into(),
                port: None,
            },
            None,
            ProbeKind::Icmp,
            MeasureSource::Replay,
            MeasurePhase::Standalone,
            seq as u64 * 1000,
            0,
            ProbeOutcome::Success,
            Some(1.0),
        )
    }

    #[test]
    fn each_counter_moves_once_per_case() {
        let mut st = MeasureStore::default();
        assert_eq!(st.insert(sample("a.test", 1), &[], 0).0, Placed::Stored(0));
        assert_eq!(st.insert(sample("a.test", 1), &[], 0).0, Placed::Duplicate);
        assert_eq!(st.counters.duplicates, 1);
        assert_eq!(
            st.insert(sample("bad\nhost", 1), &[], 0).0,
            Placed::Rejected
        );
        assert_eq!(st.counters.rejected, 1);
        let keys: Vec<_> = (0..STREAMS)
            .map(|i| {
                let s = sample(&format!("h{i}.test"), 1);
                let k = WindowKey::of(&s);
                if i > 0 {
                    st.insert(s, &[], 0);
                }
                k
            })
            .collect();
        assert_eq!(st.len(), STREAMS);
        // Every stream protected: the new target has nowhere to go.
        let mut protected = keys.clone();
        protected.push(WindowKey::of(&sample("a.test", 1)));
        assert_eq!(
            st.insert(sample("new.test", 1), &protected, 0).0,
            Placed::Unplaced
        );
        assert_eq!(st.counters.unplaced, 1);
        assert_eq!(
            st.counters,
            StoreCounters {
                evicted: 0,
                duplicates: 1,
                unplaced: 1,
                rejected: 1
            }
        );
        // The window counts only what was stored.
        let i = st.position(&WindowKey::of(&sample("a.test", 1))).unwrap();
        assert_eq!(LatencyStats::of(ProbeKind::Icmp, st.rows(i)).attempts, 1);
    }

    #[test]
    fn a_full_history_evicts_and_counts() {
        let mut st = MeasureStore::default();
        for seq in 1..=10_000 {
            st.insert(sample("a.test", seq), &[], 0);
        }
        assert_eq!(st.rows(0).len(), HISTORY);
        assert_eq!(st.counters.evicted, (10_000 - HISTORY) as u64);
        assert_eq!(st.rows(0)[0].seq, (10_000 - HISTORY + 1) as u32);
    }

    #[test]
    fn a_full_store_evicts_an_unprotected_stream_and_reports_it() {
        let mut st = MeasureStore::default();
        for i in 0..STREAMS {
            st.insert(sample(&format!("h{i}.test"), 1), &[], 0);
        }
        let (placed, removed) = st.insert(sample("new.test", 1), &[], 0);
        assert_eq!(removed, Some(1), "stream 0 is selected, so stream 1 goes");
        assert_eq!(placed, Placed::Stored(STREAMS - 1));
        assert_eq!(st.counters.unplaced, 0);
    }

    fn key(host: &str) -> WindowKey {
        WindowKey::of(&sample(host, 1))
    }

    #[test]
    fn a_store_with_no_room_says_why() {
        let mut s = MeasureStore::default();
        let keys: Vec<WindowKey> = (0..STREAMS).map(|i| key(&format!("192.0.2.{i}"))).collect();
        for k in &keys {
            assert!(s.ensure(k.clone(), &[], 0).is_some());
        }
        let new = key("198.51.100.1");
        // Stream 0 is selected and every other one runs.
        let protected: Vec<WindowKey> = keys[1..].to_vec();
        let refs: Vec<&WindowKey> = keys.iter().collect();
        assert_eq!(MeasureStore::makes_room(&refs, &new, &protected, 0), None);
        assert_eq!(s.ensure(new.clone(), &protected, 0), None);
        assert_eq!(s.len(), STREAMS, "nothing removed");
        for (i, k) in keys.iter().enumerate() {
            assert_eq!(s.key(i), Some(k), "stream {i} kept in place");
        }
        // One idle stream: that one is named, and that one goes.
        let protected: Vec<WindowKey> = keys[2..].to_vec();
        assert_eq!(
            MeasureStore::makes_room(&refs, &new, &protected, 0),
            Some(Some(1))
        );
        assert_eq!(s.ensure(new, &protected, 0), Some((STREAMS - 1, Some(1))));
        assert!(!(0..s.len()).any(|i| s.key(i) == Some(&keys[1])));
    }
}
