//! Session recording: append snapshots to a JSONL file and replay them later.
//!
//! One file, one frame per line: `{"at": 1761000000, "snapshot": {...}}`.
//! The format is deliberately boring - `jq`, `grep` and a text editor all read it.

use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::model::Snapshot;

/// One recorded sample. `at` is unix seconds - the only place a clock is read,
/// so pruning and replay stay testable.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecordFrame {
    pub at: u64,
    pub snapshot: Snapshot,
    /// Network measurements taken around this frame. Optional and versioned:
    /// a frame without one, or with one this build cannot read, replays as
    /// "not recorded" and its snapshot still loads.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::network::radio::lenient_appendix"
    )]
    pub network: Option<crate::network::radio::NetworkAppendix>,
    /// The lists this frame's read could not answer (`Snapshot::unread`, which
    /// the snapshot's own JSON leaves out). Written only when not empty, so a
    /// frame where everything answered keeps its shape; a recording without
    /// the key cannot tell a failed read from an answered one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unread: Vec<String>,
}

impl RecordFrame {
    pub fn new(at: u64, snapshot: Snapshot) -> Self {
        Self {
            at,
            unread: snapshot.unread.clone(),
            snapshot,
            network: None,
        }
    }

    /// Capture "now" - the single impure entry point.
    pub fn capture(snapshot: Snapshot) -> Self {
        Self::new(now_unix(), snapshot)
    }
}

pub fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// `30d`, `12h`, `90m`, `45s` - also accepts a bare number of seconds.
pub fn parse_duration(text: &str) -> Result<u64, String> {
    let t = text.trim();
    if t.is_empty() {
        return Err("empty duration".into());
    }
    let (digits, unit): (String, &str) = match t.char_indices().find(|(_, c)| !c.is_ascii_digit()) {
        Some((i, _)) => (t[..i].to_string(), &t[i..]),
        None => (t.to_string(), "s"),
    };
    let value: u64 = digits
        .parse()
        .map_err(|_| format!("not a duration: {text:?}"))?;
    let scale = match unit.trim().to_ascii_lowercase().as_str() {
        "" | "s" | "sec" | "secs" => 1,
        "m" | "min" | "mins" => 60,
        "h" | "hr" | "hrs" => 3600,
        "d" | "day" | "days" => 86_400,
        other => return Err(format!("unknown duration unit {other:?}")),
    };
    value
        .checked_mul(scale)
        .ok_or_else(|| format!("duration too large: {text:?}"))
}

/// Default recording location: `$XDG_DATA_HOME/routwatch/recordings/`.
pub fn default_dir() -> PathBuf {
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("routwatch/recordings")
}

/// Append one frame, creating the parent directory (0700) on first use.
pub fn append(path: &Path, frame: &RecordFrame) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        if !dir.as_os_str().is_empty() && !dir.exists() {
            fs::create_dir_all(dir)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
            }
        }
    }
    // A recording can hold a client list; keep it to the owner. A file that
    // already existed (another tool, an older build) keeps its 0644 bits unless
    // it is tightened on every append, not only on creation.
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = file.set_permissions(fs::Permissions::from_mode(0o600));
    }
    let line = serde_json::to_string(frame).map_err(std::io::Error::other)?;
    writeln!(file, "{line}")
}

/// Read every frame, skipping lines that fail to parse (a truncated tail from a
/// killed recorder must not make the whole file unreadable).
pub fn load(path: &Path) -> std::io::Result<Vec<RecordFrame>> {
    let file = fs::File::open(path)?;
    let mut out = Vec::new();
    let mut reader = BufReader::new(file);
    let mut raw = Vec::new();
    loop {
        raw.clear();
        if reader.read_until(b'\n', &mut raw)? == 0 {
            break;
        }
        // A line that is not UTF-8 is one damaged frame, the same way a line
        // that is not JSON is: the bytes are read first, so one bad byte costs
        // that frame and not the file. A recording is written while the router
        // is talking, and a byte can tear.
        let Ok(line) = std::str::from_utf8(&raw) else {
            continue;
        };
        if line.trim().is_empty() {
            continue;
        }
        if let Ok(mut frame) = serde_json::from_str::<RecordFrame>(line) {
            frame.snapshot.unread = frame.unread.clone();
            out.push(frame);
        }
    }
    Ok(out)
}

/// Drop frames older than `keep` seconds relative to `now`; returns how many
/// were kept. `now` is injected so the test does not depend on the wall clock.
pub fn prune(path: &Path, keep: u64, now: u64) -> std::io::Result<usize> {
    let frames = load(path)?;
    let cutoff = now.saturating_sub(keep);
    let kept: Vec<RecordFrame> = frames.into_iter().filter(|f| f.at >= cutoff).collect();
    // Written beside the recording and renamed over it, because the recording
    // is the only copy: a kill between a truncate and the last rewritten line
    // would otherwise leave nothing to replay. The new file is set 0600 before
    // the rename.
    let tmp = path.with_extension("rwr.tmp");
    {
        let mut file = fs::File::create(&tmp)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = file.set_permissions(fs::Permissions::from_mode(0o600));
        }
        for frame in &kept {
            let line = serde_json::to_string(frame).map_err(std::io::Error::other)?;
            writeln!(file, "{line}")?;
        }
        file.sync_all()?;
    }
    fs::rename(&tmp, path)?;
    Ok(kept.len())
}

/// The widest pace a recording may claim: a day. The radio windows multiply
/// the pace, and the file is arbitrary input, so a stamp far in the future
/// must not make the session's own arithmetic wrap.
const CADENCE_MAX_MS: u64 = 24 * 60 * 60 * 1000;

/// The pace a recording was sampled at, in milliseconds: the median spacing
/// between frames that carry a later `at` than the one before. A recording is
/// written every `--interval` seconds plus the time the read took, on a clock
/// with whole seconds, so the spacings scatter around the interval and the
/// median keeps a single long pause from setting the pace. `None` when fewer
/// than two frames advance the clock.
pub fn cadence_ms(frames: &[RecordFrame]) -> Option<u64> {
    let mut steps: Vec<u64> = frames
        .windows(2)
        .filter_map(|w| w[1].at.checked_sub(w[0].at))
        .filter(|&d| d > 0)
        .collect();
    if steps.is_empty() {
        return None;
    }
    steps.sort_unstable();
    Some(
        steps[steps.len() / 2]
            .saturating_mul(1000)
            .min(CADENCE_MAX_MS),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmpdir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("routwatch-test-{name}-{}", now_unix()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn durations_parse_in_every_documented_form() {
        assert_eq!(parse_duration("45s").unwrap(), 45);
        assert_eq!(parse_duration("90m").unwrap(), 5400);
        assert_eq!(parse_duration("12h").unwrap(), 43_200);
        assert_eq!(parse_duration("30d").unwrap(), 2_592_000);
        assert_eq!(parse_duration("7").unwrap(), 7, "bare number is seconds");
        assert_eq!(
            parse_duration(" 2 H ").unwrap(),
            7200,
            "case and spaces are fine"
        );
        for bad in ["", "abc", "5y", "1.5h"] {
            assert!(parse_duration(bad).is_err(), "{bad:?} must be rejected");
        }
    }

    #[test]
    fn frames_round_trip_through_the_file() {
        let dir = tmpdir("roundtrip");
        let path = dir.join("session.rwr");
        for i in 0..3 {
            append(&path, &RecordFrame::new(1000 + i, Snapshot::default())).unwrap();
        }
        let frames = load(&path).unwrap();
        assert_eq!(frames.len(), 3);
        assert_eq!(frames[0].at, 1000);
        assert_eq!(frames[2].at, 1002);

        let raw = fs::read_to_string(&path).unwrap();
        assert_eq!(raw.lines().count(), 3, "one JSON object per line");
        let first: serde_json::Value = serde_json::from_str(raw.lines().next().unwrap()).unwrap();
        assert!(first.get("at").is_some() && first.get("snapshot").is_some());

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "a recording can name clients: owner only");
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn record_appends_and_prunes_by_age() {
        let dir = tmpdir("prune");
        let path = dir.join("session.rwr");
        append(&path, &RecordFrame::new(100, Snapshot::default())).unwrap();
        append(&path, &RecordFrame::new(500, Snapshot::default())).unwrap();
        append(&path, &RecordFrame::new(900, Snapshot::default())).unwrap();

        // keep the last 500s of a 900s timeline
        let kept = prune(&path, 500, 900).unwrap();
        assert_eq!(kept, 2);
        let frames = load(&path).unwrap();
        assert_eq!(
            frames.iter().map(|f| f.at).collect::<Vec<_>>(),
            vec![500, 900]
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_truncated_tail_does_not_break_replay() {
        let dir = tmpdir("truncated");
        let path = dir.join("session.rwr");
        append(&path, &RecordFrame::new(1, Snapshot::default())).unwrap();
        let mut f = OpenOptions::new().append(true).open(&path).unwrap();
        writeln!(f, "{{\"at\":2,\"snapshot\":{{\"sign").unwrap();
        let frames = load(&path).unwrap();
        assert_eq!(frames.len(), 1, "the partial line is skipped, not fatal");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_existing_loose_file_is_tightened_on_append() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tmpdir("perm");
        let path = dir.join("old.rwr");
        fs::write(&path, "").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();

        append(&path, &RecordFrame::new(1, Snapshot::default())).unwrap();

        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "record kept the world-readable bits");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_bad_byte_costs_one_frame_not_the_file() {
        let dir = tmpdir("bad-byte");
        let path = dir.join("session.rwr");
        let first = serde_json::to_string(&RecordFrame::new(1_000, Snapshot::default())).unwrap();
        let last = serde_json::to_string(&RecordFrame::new(1_200, Snapshot::default())).unwrap();
        let mut bytes = Vec::new();
        bytes.extend_from_slice(first.as_bytes());
        bytes.push(b'\n');
        bytes.extend_from_slice(&[0xff, 0xfe, b'{', b'\n']);
        bytes.extend_from_slice(last.as_bytes());
        bytes.push(b'\n');
        fs::write(&path, &bytes).unwrap();

        let frames = load(&path).expect("one bad line must not abort the load");
        assert_eq!(frames.len(), 2, "{}", frames.len());
        assert_eq!(frames[0].at, 1_000);
        assert_eq!(frames[1].at, 1_200);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn prune_keeps_the_frames_and_the_mode() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tmpdir("prune-mode");
        let path = dir.join("session.rwr");
        for at in [1_000, 2_000, 3_000] {
            append(&path, &RecordFrame::new(at, Snapshot::default())).unwrap();
        }
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();

        let kept = prune(&path, 1_000, 3_000).unwrap();
        assert_eq!(kept, 2);
        let frames = load(&path).unwrap();
        assert_eq!(
            frames.iter().map(|f| f.at).collect::<Vec<_>>(),
            vec![2_000, 3_000]
        );
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(
            mode, 0o600,
            "the rewrite must not loosen the file: {mode:o}"
        );
        assert!(
            !path.with_extension("rwr.tmp").exists(),
            "the temp file is renamed, never left beside the recording"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_recording_sets_its_own_pace() {
        let frames = |ats: &[u64]| -> Vec<RecordFrame> {
            ats.iter()
                .map(|&at| RecordFrame::new(at, Snapshot::default()))
                .collect()
        };
        // `record --interval 2` on a whole-second clock: the read time makes
        // some steps 3 s, and one long pause does not set the pace.
        assert_eq!(
            cadence_ms(&frames(&[10, 12, 14, 17, 19, 21, 24, 26, 60, 62])),
            Some(2_000)
        );
        assert_eq!(
            cadence_ms(&frames(&[100, 100, 105, 105, 110])),
            Some(5_000),
            "frames on the same second carry no step"
        );
        assert_eq!(cadence_ms(&frames(&[7])), None);
        assert_eq!(cadence_ms(&frames(&[7, 7])), None);
        assert_eq!(cadence_ms(&frames(&[9, 4])), None, "a clock that runs back");
    }

    #[test]
    fn a_wild_stamp_cannot_set_a_pace_that_overflows() {
        let frames = |ats: &[u64]| -> Vec<RecordFrame> {
            ats.iter()
                .map(|&at| RecordFrame::new(at, Snapshot::default()))
                .collect()
        };
        for ats in [
            vec![0, 7_000_000_000_000_000],
            vec![0, u64::MAX],
            vec![0, 1 << 53, 1 << 54],
        ] {
            let got = cadence_ms(&frames(&ats)).expect("a pace");
            assert_eq!(got, CADENCE_MAX_MS, "{ats:?}");
            assert!(got.max(2_000).checked_mul(3).is_some());
        }
        // A real pace is untouched by the cap.
        assert_eq!(cadence_ms(&frames(&[0, 300])), Some(300_000));
    }
}

#[cfg(test)]
mod unread_tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rw-rec-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir.join("r.jsonl")
    }

    /// A failed client read replays as failed: the unread set survives the
    /// file, and a frame where everything answered keeps its old shape.
    #[test]
    fn a_recording_keeps_which_lists_were_unread() {
        let path = scratch("unread");
        let failed = Snapshot {
            unread: vec!["clients".into()],
            ..Default::default()
        };
        append(&path, &RecordFrame::new(10, failed)).unwrap();
        append(&path, &RecordFrame::new(20, Snapshot::default())).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines[0].contains(r#""unread":["clients"]"#), "{}", lines[0]);
        assert!(!lines[1].contains("unread"), "{}", lines[1]);
        let frames = load(&path).unwrap();
        assert_eq!(frames[0].snapshot.unread, ["clients"]);
        assert!(frames[1].snapshot.unread.is_empty());
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    /// A recording written before the key existed loads, with nothing unread.
    #[test]
    fn an_older_recording_without_the_key_still_loads() {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/legacy-recording-v0.12.jsonl");
        let frames = load(&path).unwrap();
        assert!(!frames.is_empty());
        assert!(frames.iter().all(|f| f.snapshot.unread.is_empty()));
    }

    /// The C6 sequence: answered lists, a failed Wi-Fi read, a failed cable
    /// read, a partial collection, a recovery, a real empty list, a zero rate
    /// and a missing rate. Every case reads back the same after the file.
    #[test]
    fn a_recorded_sequence_replays_as_it_was_read() {
        use crate::model::Client;
        let host = |mac: &str| Client {
            mac: Some(mac.into()),
            ..Default::default()
        };
        let frame = |unread: &[&str], clients: Vec<Client>, rate: Option<u64>| {
            let mut s = Snapshot {
                unread: unread.iter().map(|u| u.to_string()).collect(),
                clients,
                ..Default::default()
            };
            s.traffic.dl_rate_bytes = rate.unwrap_or(0);
            s.traffic.dl_rate_missing = rate.is_none();
            s
        };
        let live = [
            frame(&[], vec![host("02:00:00:00:00:01")], Some(500)),
            frame(&["clients"], vec![host("02:00:00:00:00:01")], Some(500)),
            frame(&["wired"], vec![host("02:00:00:00:00:01")], Some(500)),
            frame(
                &["clients", "wired"],
                vec![host("02:00:00:00:00:01")],
                Some(500),
            ),
            frame(&[], vec![host("02:00:00:00:00:02")], Some(500)),
            frame(&[], Vec::new(), Some(500)),
            frame(&[], Vec::new(), Some(0)),
            frame(&[], Vec::new(), None),
        ];
        let path = scratch("sequence");
        for (i, s) in live.iter().enumerate() {
            append(&path, &RecordFrame::new(100 + i as u64, s.clone())).unwrap();
        }
        let replayed = load(&path).unwrap();
        assert_eq!(replayed.len(), live.len());
        for (l, r) in live.iter().zip(&replayed) {
            let r = &r.snapshot;
            assert_eq!(l.unread, r.unread);
            assert_eq!(l.clients.len(), r.clients.len());
            assert_eq!(
                (l.traffic.dl_rate_bytes, l.traffic.dl_rate_missing),
                (r.traffic.dl_rate_bytes, r.traffic.dl_rate_missing)
            );
        }
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }
}
