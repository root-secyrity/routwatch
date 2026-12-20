//! Session recording: append snapshots to a JSONL file and replay them later.
//!
//! One file, one frame per line: `{"at": 1761000000, "snapshot": {...}}`.
//! The format is deliberately boring - `jq`, `grep` and a text editor all read it.

use std::collections::HashSet;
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

/// A line that only carries network samples for the frame whose `at` it
/// names in `appendix_only`: the samples a stop had no frame for, or the
/// part of an appendix past [`crate::network::radio::APPENDIX_SAMPLES`].
/// It has no snapshot, so a build that does not know it skips the line as
/// unparsable instead of replaying a snapshot twice, and [`load`] folds it
/// into its frame. `RecordFrame` keeps its fields, so code that builds one
/// keeps compiling.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct AppendixLine {
    appendix_only: u64,
    network: crate::network::radio::NetworkAppendix,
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
    let lines = frame_lines(frame).map_err(std::io::Error::other)?;
    append_lines(path, &lines)
}

/// Append prepared JSON lines, 0600 on unix.
fn append_lines(path: &Path, lines: &[String]) -> std::io::Result<()> {
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = file.set_permissions(fs::Permissions::from_mode(0o600));
    }
    // One write per call, so a line is never split by a second writer.
    let mut buf = String::new();
    for line in lines {
        buf.push_str(line);
        buf.push('\n');
    }
    file.write_all(buf.as_bytes())
}

fn append_line(path: &Path, line: &str) -> std::io::Result<()> {
    append_lines(path, std::slice::from_ref(&line.to_string()))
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
        } else if let Ok(extra) = serde_json::from_str::<AppendixLine>(line) {
            fold_appendix_frames(&mut out, extra);
        }
    }
    Ok(out)
}

/// Merge an appendix line into the frame it names, the last frame read.
/// A line whose frame is not the last one read (a damaged or reordered
/// file) is dropped rather than attached to the wrong snapshot. The merged
/// appendix may hold more than one line's worth of samples; it is never
/// written back as one line ([`frame_lines`] splits it again).
fn fold_appendix_frames(frames: &mut [RecordFrame], extra: AppendixLine) {
    let Some(frame) = frames
        .last_mut()
        .filter(|f| f.at == extra.appendix_only)
        .filter(|_| extra.network.v == crate::network::radio::APPENDIX_VERSION)
    else {
        return;
    };
    match frame.network.as_mut() {
        Some(a) => {
            a.samples.extend(extra.network.samples);
            a.spans.extend(extra.network.spans);
            a.truncated |= extra.network.truncated;
        }
        None => frame.network = Some(extra.network),
    }
}

/// `frame` as JSON lines: the frame itself with at most one appendix of
/// samples and spans, then one [`AppendixLine`] per further appendix, so a
/// frame [`load`] merged is written back without losing what a single line
/// cannot carry.
fn frame_lines(frame: &RecordFrame) -> Result<Vec<String>, serde_json::Error> {
    use crate::network::radio::{NetworkAppendix, APPENDIX_SAMPLES, APPENDIX_SPANS};
    let Some(a) = frame
        .network
        .as_ref()
        .filter(|a| a.samples.len() > APPENDIX_SAMPLES || a.spans.len() > APPENDIX_SPANS)
    else {
        return Ok(vec![serde_json::to_string(frame)?]);
    };
    let chunk = |k: usize| {
        let mut part = NetworkAppendix::new(
            a.samples
                .iter()
                .skip(k * APPENDIX_SAMPLES)
                .take(APPENDIX_SAMPLES)
                .cloned()
                .collect(),
            a.spans
                .iter()
                .skip(k * APPENDIX_SPANS)
                .take(APPENDIX_SPANS)
                .cloned()
                .collect(),
        );
        part.v = a.v;
        part
    };
    let parts = a
        .samples
        .len()
        .div_ceil(APPENDIX_SAMPLES)
        .max(a.spans.len().div_ceil(APPENDIX_SPANS));
    let mut head = frame.clone();
    let mut first = chunk(0);
    first.truncated = a.truncated;
    head.network = Some(first);
    let mut out = vec![serde_json::to_string(&head)?];
    for k in 1..parts {
        out.push(serde_json::to_string(&AppendixLine {
            appendix_only: frame.at,
            network: chunk(k),
        })?);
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
            for line in frame_lines(frame).map_err(std::io::Error::other)? {
                writeln!(file, "{line}")?;
            }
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

/// Stop an interactive recording at this size.
pub const RECORDER_CAP: u64 = 64 * 1024 * 1024;

/// An interactive recording started with `*` on the Network tab. Each frame
/// carries the router snapshot masked as `--redact` masks it, and an
/// appendix with the network samples and phase spans not written before,
/// targets masked by one [`crate::network::radio::TargetMask`] for the whole
/// file, so a replay sees each sample once and two targets stay two
/// streams. Only samples measured at or after `since_ms` are eligible; a
/// sample is marked written only after its frame reached the file. Nothing
/// starts it but the key.
pub struct Recorder {
    pub path: PathBuf,
    pub bytes: u64,
    pub frames: u64,
    /// Eligible samples the page evicted before they could be written.
    pub truncated: u64,
    /// Unix milliseconds of the `*` press, on the clock that stamps samples.
    pub since_ms: u64,
    written: HashSet<SampleKey>,
    spans: HashSet<(u64, u64)>,
    /// Eligible samples a frame had no room for, kept for the next one.
    pending: HashSet<SampleKey>,
    /// A sample was lost since the last appendix: the next says so.
    lost: bool,
    /// `at` of the last frame that reached the file: appendix lines written
    /// after it belong to it.
    last_at: Option<u64>,
    mask: crate::report::Redactor,
    targets: crate::network::radio::TargetMask,
}

impl std::fmt::Debug for Recorder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Recorder")
            .field("path", &self.path)
            .field("bytes", &self.bytes)
            .field("frames", &self.frames)
            .field("truncated", &self.truncated)
            .field("since_ms", &self.since_ms)
            .finish_non_exhaustive()
    }
}

type SampleKey = (u64, u64, u32);

fn sample_key(s: &crate::network::NetworkSample) -> SampleKey {
    (s.at_unix_ms, s.run.0, s.seq)
}

impl Recorder {
    /// A new file `tui-<at>.rwr` in `dir`, created now so a path that
    /// cannot be written fails at the key press, not later.
    pub fn start(dir: &Path, at: u64) -> std::io::Result<Recorder> {
        let path = dir.join(format!("tui-{at}.rwr"));
        if path.exists() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                format!("{} exists", path.display()),
            ));
        }
        if !dir.exists() {
            fs::create_dir_all(dir)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
            }
        }
        let f = OpenOptions::new()
            .create_new(true)
            .append(true)
            .open(&path)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            f.set_permissions(fs::Permissions::from_mode(0o600))?;
        }
        Ok(Recorder {
            path,
            bytes: 0,
            frames: 0,
            truncated: 0,
            since_ms: crate::network::unix_ms_now(),
            written: HashSet::new(),
            spans: HashSet::new(),
            pending: HashSet::new(),
            lost: false,
            last_at: None,
            mask: crate::report::Redactor::new(),
            targets: Default::default(),
        })
    }

    /// Append one frame. `samples` and `spans` are everything the Network
    /// page holds now; at most one appendix worth of the oldest eligible
    /// samples not yet written goes out, the rest waits for the next frame.
    /// An error or the size cap ends the recording (`Err` carries the
    /// reason) and marks nothing written.
    pub fn frame<'a>(
        &mut self,
        at: u64,
        snapshot: Snapshot,
        samples: impl Iterator<Item = &'a crate::network::NetworkSample>,
        spans: impl Iterator<Item = &'a crate::network::speed::PhaseSpan>,
    ) -> Result<(), String> {
        use crate::network::radio::{NetworkAppendix, APPENDIX_SAMPLES, APPENDIX_SPANS};
        let mut fresh = Vec::new();
        let mut present = HashSet::new();
        for s in samples.filter(|s| s.at_unix_ms >= self.since_ms) {
            let k = sample_key(s);
            present.insert(k);
            if !self.written.contains(&k) {
                fresh.push(s);
            }
        }
        let lost = self.pending.iter().filter(|k| !present.contains(k)).count() as u64;
        fresh.sort_by_key(|s| sample_key(s));
        let take = fresh.len().min(APPENDIX_SAMPLES);
        let batch: Vec<_> = fresh[..take].iter().map(|s| (*s).clone()).collect();
        let mut new_spans = Vec::new();
        for sp in spans {
            let k = (sp.run.0, sp.start_ms);
            if !self.spans.contains(&k) && new_spans.len() < APPENDIX_SPANS {
                new_spans.push(sp.clone());
            }
        }
        let mut frame = RecordFrame::new(at, self.mask.snapshot(&snapshot));
        if !batch.is_empty() || !new_spans.is_empty() || lost > 0 || self.lost {
            let mut a = NetworkAppendix::new(batch, new_spans).redacted_with(&mut self.targets);
            a.truncated = lost > 0 || self.lost;
            frame.network = Some(a);
        }
        let line = serde_json::to_string(&frame)
            .map_err(|e| e.to_string())?
            .len() as u64
            + 1;
        if self.bytes + line > RECORDER_CAP {
            self.mark_truncated();
            return Err(format!(
                "recording stopped at the {} MiB cap",
                RECORDER_CAP / 1024 / 1024
            ));
        }
        if let Err(e) = append(&self.path, &frame) {
            self.mark_truncated();
            return Err(format!("recording stopped: {e}"));
        }
        self.bytes += line;
        self.frames += 1;
        self.last_at = Some(at);
        self.truncated += lost;
        self.lost = false;
        for s in &fresh[..take] {
            self.written.insert(sample_key(s));
        }
        if let Some(a) = &frame.network {
            self.spans
                .extend(a.spans.iter().map(|sp| (sp.run.0, sp.start_ms)));
        }
        // What the page evicted cannot come back, so the sets stay bounded
        // by what it holds.
        self.written.retain(|k| present.contains(k));
        self.pending = fresh[take..].iter().map(|s| sample_key(s)).collect();
        Ok(())
    }

    /// Eligible samples the page holds that no frame has written yet: what
    /// a stop leaves out. No frame is written for them, since a repeated
    /// frame would add a step to the frame cadence and feed the radio ring
    /// a second copy of the last snapshot.
    pub fn flush_pending<'a>(
        &self,
        samples: impl Iterator<Item = &'a crate::network::NetworkSample>,
    ) -> u64 {
        samples
            .filter(|s| s.at_unix_ms >= self.since_ms && !self.written.contains(&sample_key(s)))
            .count() as u64
    }

    /// Remove the recorder's own file when nothing ever reached it (no
    /// router reading to anchor a frame, or the first frame failed), so an
    /// empty recording is never left looking like a finished one. Returns
    /// true when the file is gone.
    pub fn discard_empty(&self) -> bool {
        self.bytes == 0
            && fs::metadata(&self.path).is_ok_and(|m| m.len() == 0)
            && fs::remove_file(&self.path).is_ok()
    }

    /// Write every eligible sample and span no frame has written yet, as
    /// appendix lines of the last frame, and return how many samples are
    /// still unwritten (0 unless the cap or the disk refused a line, or no
    /// frame was written at all). A line repeats no snapshot and adds no
    /// frame, so the replay's frame cadence and its radio history are the
    /// ones the frames recorded. A remainder is counted in `truncated` and,
    /// when a line still fits, marked in the file.
    pub fn drain_pending<'a, I, J>(&mut self, samples: I, spans: J) -> u64
    where
        I: Iterator<Item = &'a crate::network::NetworkSample> + Clone,
        J: Iterator<Item = &'a crate::network::speed::PhaseSpan> + Clone,
    {
        use crate::network::radio::{NetworkAppendix, APPENDIX_SAMPLES, APPENDIX_SPANS};
        let Some(at) = self.last_at else {
            return self.flush_pending(samples);
        };
        loop {
            let mut fresh: Vec<&crate::network::NetworkSample> = samples
                .clone()
                .filter(|s| s.at_unix_ms >= self.since_ms && !self.written.contains(&sample_key(s)))
                .collect();
            let new_spans: Vec<crate::network::speed::PhaseSpan> = spans
                .clone()
                .filter(|sp| !self.spans.contains(&(sp.run.0, sp.start_ms)))
                .take(APPENDIX_SPANS)
                .cloned()
                .collect();
            if fresh.is_empty() && new_spans.is_empty() {
                return 0;
            }
            fresh.sort_by_key(|s| sample_key(s));
            let take = fresh.len().min(APPENDIX_SAMPLES);
            let batch = fresh[..take].iter().map(|s| (*s).clone()).collect();
            let keys: Vec<(u64, u64)> =
                new_spans.iter().map(|sp| (sp.run.0, sp.start_ms)).collect();
            let network = NetworkAppendix::new(batch, new_spans).redacted_with(&mut self.targets);
            let written = serde_json::to_string(&AppendixLine {
                appendix_only: at,
                network,
            })
            .ok()
            .filter(|l| self.bytes + (l.len() as u64) < RECORDER_CAP)
            .and_then(|l| append_line(&self.path, &l).ok().map(|_| l.len() as u64 + 1));
            let Some(len) = written else {
                let left = fresh.len() as u64;
                self.truncated += left;
                self.mark_truncated();
                return left;
            };
            self.bytes += len;
            for s in &fresh[..take] {
                self.written.insert(sample_key(s));
            }
            self.spans.extend(keys);
        }
    }

    /// Say in the file that samples of the last frame never reached it: an
    /// empty appendix line with `truncated`, written only when it fits under
    /// the cap and the disk takes it. A recording that cannot say so keeps
    /// the count in `truncated` for the stop note.
    fn mark_truncated(&mut self) {
        self.lost = true;
        let Some(at) = self.last_at else { return };
        let mut network = crate::network::radio::NetworkAppendix::new(Vec::new(), Vec::new());
        network.truncated = true;
        let Ok(line) = serde_json::to_string(&AppendixLine {
            appendix_only: at,
            network,
        }) else {
            return;
        };
        let len = line.len() as u64 + 1;
        if self.bytes + len <= RECORDER_CAP && append_line(&self.path, &line).is_ok() {
            self.bytes += len;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn canaries() -> Snapshot {
        use crate::model::{Client, KnownHost, WiredHost};
        let mut s = Snapshot::default();
        s.device.imei = Some("SYNTH_IMEI".into());
        s.device.serial = Some("SYNTH_SERIAL".into());
        s.device.mac = Some("02:00:5e:00:53:01".into());
        s.device.wan_ip = Some("198.51.100.77".into());
        s.device.wan_ipv6 = Some("2001:db8::77".into());
        s.router = "192.0.2.254".into();
        s.plmn.name = "SYNTH_PLMN".into();
        s.signal.cell_id = Some("SYNTH_CELL".into());
        s.clients = vec![Client {
            name: Some("SYNTH_NAME".into()),
            mac: Some("02:00:5e:00:53:02".into()),
            ip: Some("192.0.2.77".into()),
            ssid: Some("SYNTH_SSID".into()),
            ..Default::default()
        }];
        s.wired_hosts = Some(vec![WiredHost {
            name: Some("SYNTH_WIRED".into()),
            mac: Some("02:00:5e:00:53:03".into()),
            ..Default::default()
        }]);
        s.known_hosts = Some(vec![KnownHost {
            name: Some("SYNTH_KNOWN".into()),
            mac: Some("02:00:5e:00:53:04".into()),
            ..Default::default()
        }]);
        s
    }

    fn target_sample(
        kind: crate::network::TargetKind,
        host: &str,
        port: Option<u16>,
        seq: u32,
        rtt: f64,
    ) -> crate::network::NetworkSample {
        let mut s = net_sample(seq, host);
        s.target.kind = kind;
        s.target.port = port;
        if port.is_some() {
            s.kind = crate::network::ProbeKind::Tcp;
        }
        s.rtt_ms = Some(rtt);
        s.addr = Some("203.0.113.9".into());
        s.detail = "SYNTH_DETAIL".into();
        s
    }

    #[test]
    fn recorder_hides_every_identity_canary() {
        use crate::network::TargetKind::*;
        let dir = tmpdir("canary");
        let mut r = Recorder::start(&dir, 11).unwrap();
        r.since_ms = 0;
        let first = vec![
            target_sample(User, "192.0.2.1", None, 1, 10.0),
            target_sample(Router, "192.0.2.254", None, 2, 3.0),
            target_sample(HostGateway, "10.9.8.1", None, 3, 1.0),
        ];
        let mut both = first.clone();
        both.push(target_sample(
            TcpEndpoint,
            "198.51.100.40",
            Some(443),
            4,
            30.0,
        ));
        r.frame(1, canaries(), first.iter(), std::iter::empty())
            .unwrap();
        r.frame(2, canaries(), both.iter(), std::iter::empty())
            .unwrap();
        let text = fs::read_to_string(&r.path).unwrap();
        let leaks: Vec<&str> = [
            "SYNTH_IMEI",
            "SYNTH_SERIAL",
            "02:00:5e:00:53:01",
            "198.51.100.77",
            "2001:db8::77",
            "192.0.2.254",
            "SYNTH_PLMN",
            "SYNTH_CELL",
            "SYNTH_NAME",
            "02:00:5e:00:53:02",
            "192.0.2.77",
            "SYNTH_SSID",
            "SYNTH_WIRED",
            "02:00:5e:00:53:03",
            "SYNTH_KNOWN",
            "02:00:5e:00:53:04",
            "192.0.2.1\"",
            "10.9.8.1",
            "198.51.100.40",
            "203.0.113.9",
            "SYNTH_DETAIL",
        ]
        .into_iter()
        .filter(|c| text.contains(c))
        .collect();
        assert!(leaks.is_empty(), "the recording shows {leaks:?}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&r.path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "a regression guard: the file stays private");
        }
        let mut v = crate::network::view::NetworkView::default();
        for f in load(&r.path).unwrap() {
            v.replay_frame(f.at, f.network.as_ref());
        }
        assert_eq!(v.all_samples().count(), 4, "every sample survives the mask");
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn two_targets_stay_two_streams_after_redaction() {
        use crate::network::TargetKind::*;
        let dir = tmpdir("two");
        let mut r = Recorder::start(&dir, 12).unwrap();
        r.since_ms = 0;
        // Different frames carry different targets: the numbering must hold.
        let a = vec![target_sample(User, "192.0.2.1", None, 1, 10.0)];
        let mut ab = a.clone();
        ab.push(target_sample(User, "192.0.2.2", None, 2, 20.0));
        ab.push(target_sample(User, "192.0.2.1", None, 3, 10.0));
        ab.push(target_sample(TcpEndpoint, "192.0.2.3", Some(80), 4, 5.0));
        ab.push(target_sample(TcpEndpoint, "192.0.2.3", Some(443), 5, 6.0));
        r.frame(1, Snapshot::default(), a.iter(), std::iter::empty())
            .unwrap();
        r.frame(2, Snapshot::default(), ab.iter(), std::iter::empty())
            .unwrap();
        let frames = load(&r.path).unwrap();
        let text = fs::read_to_string(&r.path).unwrap();
        assert!(!text.contains("192.0.2.1\"") && !text.contains("192.0.2.2"));
        let check = |frames: &[RecordFrame]| {
            let mut v = crate::network::view::NetworkView::default();
            for f in frames {
                v.replay_frame(f.at, f.network.as_ref());
            }
            let mut p50: Vec<(String, Option<u16>, f64)> = Vec::new();
            for k in v
                .latest()
                .map(crate::network::stats::WindowKey::of)
                .collect::<Vec<_>>()
            {
                let rows: Vec<f64> = v
                    .all_samples()
                    .filter(|s| crate::network::stats::WindowKey::of(s) == k)
                    .filter_map(|s| s.rtt_ms)
                    .collect();
                p50.push((
                    k.target.host.clone(),
                    k.target.port,
                    rows.iter().sum::<f64>() / rows.len() as f64,
                ));
            }
            p50.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
            p50
        };
        let want = vec![
            ("(target 1)".to_string(), None, 10.0),
            ("(target 2)".to_string(), None, 20.0),
            ("(target 3)".to_string(), Some(80), 5.0),
            ("(target 4)".to_string(), Some(443), 6.0),
        ];
        assert_eq!(check(&frames), want, "recorder file");
        // A second redaction over the stream keeps the numbers.
        let mut mask = crate::network::radio::TargetMask::default();
        let again: Vec<RecordFrame> = frames
            .iter()
            .map(|f| {
                let mut g = RecordFrame::new(f.at, f.snapshot.clone());
                g.network = f.network.as_ref().map(|a| a.redacted_with(&mut mask));
                g
            })
            .collect();
        assert_eq!(check(&again), want, "redacted twice");
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn recorder_writes_every_eligible_sample() {
        let count = |path: &Path| {
            let mut v = crate::network::view::NetworkView::default();
            for f in load(path).unwrap() {
                v.replay_frame(f.at, f.network.as_ref());
            }
            v.all_samples().count()
        };
        for n in [256u32, 257, 300] {
            let dir = tmpdir(&format!("eligible-{n}"));
            let mut r = Recorder::start(&dir, u64::from(n)).unwrap();
            r.since_ms = 0;
            let many: Vec<_> = (1..=n).map(|i| net_sample(i, "x")).collect();
            for at in 1..=3 {
                r.frame(at, Snapshot::default(), many.iter(), std::iter::empty())
                    .unwrap();
            }
            assert_eq!(count(&r.path), n as usize, "{n} samples");
            assert_eq!(r.flush_pending(many.iter()), 0);
            assert_eq!(r.truncated, 0);
            fs::remove_dir_all(&dir).ok();
        }
        // A failed append marks nothing written; the retry writes each once.
        let dir = tmpdir("eligible-retry");
        let mut r = Recorder::start(&dir, 1).unwrap();
        r.since_ms = 0;
        let some: Vec<_> = (1..=10).map(|i| net_sample(i, "x")).collect();
        let saved = r.bytes;
        r.bytes = RECORDER_CAP;
        assert!(r
            .frame(1, Snapshot::default(), some.iter(), std::iter::empty())
            .is_err());
        r.bytes = saved;
        r.frame(2, Snapshot::default(), some.iter(), std::iter::empty())
            .unwrap();
        r.frame(3, Snapshot::default(), some.iter(), std::iter::empty())
            .unwrap();
        assert_eq!(count(&r.path), 10);
        let lines: usize = load(&r.path)
            .unwrap()
            .iter()
            .map(|f| f.network.as_ref().map_or(0, |a| a.samples.len()))
            .sum();
        assert_eq!(lines, 10, "no sample written twice");
        // A pending sample the page evicts is counted and flagged.
        let many: Vec<_> = (1..=300).map(|i| net_sample(i, "y")).collect();
        let mut r = Recorder::start(&dir, 2).unwrap();
        r.since_ms = 0;
        r.frame(1, Snapshot::default(), many.iter(), std::iter::empty())
            .unwrap();
        let held: Vec<_> = many[..290].to_vec();
        r.frame(2, Snapshot::default(), held.iter(), std::iter::empty())
            .unwrap();
        assert_eq!(r.truncated, 10, "the 10 newest pending ones were evicted");
        assert!(
            load(&r.path).unwrap()[1]
                .network
                .as_ref()
                .unwrap()
                .truncated
        );
        // Samples held before the press are never written.
        let mut r = Recorder::start(&dir, 3).unwrap();
        r.since_ms = 1_000_000 + 1000 * 100;
        let before: Vec<_> = (1..=99).map(|i| net_sample(i, "z")).collect();
        r.frame(1, Snapshot::default(), before.iter(), std::iter::empty())
            .unwrap();
        assert!(load(&r.path).unwrap()[0].network.is_none());
        assert_eq!(r.flush_pending(before.iter()), 0);
        let after: Vec<_> = (100..=102).map(|i| net_sample(i, "z")).collect();
        assert_eq!(
            r.flush_pending(after.iter()),
            3,
            "pending at stop is counted"
        );
        fs::remove_dir_all(&dir).ok();
    }

    fn net_sample(seq: u32, host: &str) -> crate::network::NetworkSample {
        use crate::network::*;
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
            MeasureSource::Tui,
            MeasurePhase::Standalone,
            1_000_000 + u64::from(seq) * 1000,
            0,
            ProbeOutcome::Success,
            Some(f64::from(seq)),
        )
    }

    /// Writes the synthetic recording the endurance run replays: 2000 frames
    /// a second apart over the synthetic sample snapshot, three ICMP targets,
    /// every third frame without samples. Run by hand with
    /// `ROUTWATCH_ENDURANCE_DIR` set; it never touches the network.
    #[test]
    #[ignore = "writes the endurance recording; run by hand"]
    fn endurance_recording() {
        let Some(dir) = std::env::var_os("ROUTWATCH_ENDURANCE_DIR") else {
            return;
        };
        let dir = std::path::PathBuf::from(dir);
        fs::create_dir_all(&dir).unwrap();
        let snap: Snapshot = serde_json::from_str(include_str!("../fixtures/sample-snapshot.json"))
            .expect("the synthetic snapshot parses");
        let t0 = 1_800_000_000u64;
        let mut r = Recorder::start(&dir, t0).unwrap();
        r.since_ms = 0;
        let hosts = ["192.0.2.10", "198.51.100.7", "203.0.113.9"];
        let mut all = Vec::new();
        for i in 0..2000u64 {
            if i % 3 != 2 {
                for (k, h) in hosts.iter().enumerate() {
                    let mut s = net_sample((i * 3 + k as u64) as u32, h);
                    s.at_unix_ms = (t0 + i) * 1000 + k as u64 * 100;
                    s.rtt_ms = Some(18.0 + ((i * 7 + k as u64 * 13) % 40) as f64 * 0.5);
                    all.push(s);
                }
            }
            r.frame(t0 + i, snap.clone(), all.iter(), std::iter::empty())
                .unwrap();
            if all.len() > 3000 {
                all.drain(..1000);
            }
        }
        let frames = load(&r.path).unwrap();
        assert_eq!(frames.len(), 2000);
        println!("{}", r.path.display());
    }

    #[test]
    fn recorder_writes_each_sample_once_redacted_and_replays_it() {
        let dir = tmpdir("recorder");
        let mut r = Recorder::start(&dir, 7).unwrap();
        r.since_ms = 0;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&r.path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        assert!(Recorder::start(&dir, 7).is_err(), "never overwrites a file");
        let first: Vec<_> = (1..=3).map(|i| net_sample(i, "198.51.100.7")).collect();
        r.frame(1, Snapshot::default(), first.iter(), std::iter::empty())
            .unwrap();
        let mut more = first.clone();
        more.extend((4..=5).map(|i| net_sample(i, "198.51.100.7")));
        r.frame(2, Snapshot::default(), more.iter(), std::iter::empty())
            .unwrap();
        r.frame(3, Snapshot::default(), more.iter(), std::iter::empty())
            .unwrap();
        let frames = load(&r.path).unwrap();
        assert_eq!(frames.len(), 3);
        let counts: Vec<usize> = frames
            .iter()
            .map(|f| f.network.as_ref().map_or(0, |a| a.samples.len()))
            .collect();
        assert_eq!(counts, vec![3, 2, 0], "a delta per frame");
        let text = fs::read_to_string(&r.path).unwrap();
        assert!(!text.contains("198.51.100.7"), "a typed target is hidden");
        let mut v = crate::network::view::NetworkView::default();
        for f in &frames {
            v.replay_frame(f.at, f.network.as_ref());
        }
        assert_eq!(v.all_samples().count(), 5, "replayed once each");
        assert_eq!(v.lifecycle().label(), "REPLAY");
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_span_whose_samples_went_out_earlier_still_replays() {
        use crate::network::speed::{PhaseCoverage, PhaseSpan, SpeedPhase};
        use crate::network::{MeasurePhase, ProbeRunId, ProbeState, SPEED_RUN_BASE};
        let dir = tmpdir("recorder-span");
        let mut r = Recorder::start(&dir, 9).unwrap();
        r.since_ms = 0;
        let run = ProbeRunId(SPEED_RUN_BASE + 3);
        let mut s = net_sample(1, "192.0.2.1");
        s.run = run;
        s.phase = MeasurePhase::SpeedTest(SpeedPhase::Download);
        r.frame(1, Snapshot::default(), [&s].into_iter(), std::iter::empty())
            .unwrap();
        let span = PhaseSpan {
            phase: SpeedPhase::Download,
            run,
            start_ms: 0,
            end_ms: 4000,
            outcome: ProbeState::Completed,
            coverage: PhaseCoverage::Complete,
            cancelled: false,
            samples: 1,
        };
        r.frame(
            2,
            Snapshot::default(),
            [&s].into_iter(),
            [&span].into_iter(),
        )
        .unwrap();
        let frames = load(&r.path).unwrap();
        let second = frames[1].network.as_ref().unwrap();
        assert!(second.samples.is_empty() && second.spans.len() == 1);
        let mut v = crate::network::view::NetworkView::default();
        for f in &frames {
            v.replay_frame(f.at, f.network.as_ref());
        }
        assert_eq!(v.phase_spans().count(), 1, "the mark survives the delta");
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_span_whose_anchor_comes_in_a_later_frame_still_replays() {
        use crate::network::speed::{PhaseCoverage, PhaseSpan, SpeedPhase};
        use crate::network::{MeasurePhase, ProbeRunId, ProbeState, SPEED_RUN_BASE};
        let run = ProbeRunId(SPEED_RUN_BASE + 4);
        let span = PhaseSpan {
            phase: SpeedPhase::Download,
            run,
            start_ms: 0,
            end_ms: 4000,
            outcome: ProbeState::Completed,
            coverage: PhaseCoverage::Complete,
            cancelled: false,
            samples: 1,
        };
        // One sample past `APPENDIX_SAMPLES`, the span's only anchor, goes
        // out with the next frame after the span itself.
        for n in [256u32, 257, 300] {
            let dir = tmpdir(&format!("span-anchor-{n}"));
            let mut r = Recorder::start(&dir, u64::from(n)).unwrap();
            r.since_ms = 0;
            let mut many: Vec<_> = (1..n).map(|i| net_sample(i, "x")).collect();
            let mut s = net_sample(n, "192.0.2.1");
            s.run = run;
            s.phase = MeasurePhase::SpeedTest(SpeedPhase::Download);
            many.push(s);
            for at in 1..=3 {
                r.frame(at, Snapshot::default(), many.iter(), [&span].into_iter())
                    .unwrap();
            }
            let frames = load(&r.path).unwrap();
            let mut v = crate::network::view::NetworkView::default();
            for f in &frames {
                v.replay_frame(f.at, f.network.as_ref());
            }
            assert_eq!(v.all_samples().count(), n as usize, "{n} samples");
            assert_eq!(v.phase_spans().count(), 1, "{n}: the span replays once");
            fs::remove_dir_all(&dir).ok();
        }
    }

    #[test]
    fn recorder_stops_at_its_size_cap() {
        let dir = tmpdir("recorder-size");
        let mut r = Recorder::start(&dir, 10).unwrap();
        r.since_ms = 0;
        r.bytes = RECORDER_CAP - 10;
        let err = r
            .frame(
                1,
                Snapshot::default(),
                std::iter::empty(),
                std::iter::empty(),
            )
            .unwrap_err();
        assert!(err.contains("64 MiB"), "{err}");
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn recorder_marks_a_full_appendix_and_stops_on_a_write_error() {
        let dir = tmpdir("recorder-cap");
        let mut r = Recorder::start(&dir, 8).unwrap();
        r.since_ms = 0;
        let many: Vec<_> = (1..=300).map(|i| net_sample(i, "x")).collect();
        r.frame(1, Snapshot::default(), many.iter(), std::iter::empty())
            .unwrap();
        let frames = load(&r.path).unwrap();
        let a = frames[0].network.as_ref().unwrap();
        assert!(!a.truncated, "a full frame defers, it does not drop");
        assert_eq!(a.samples.len(), crate::network::radio::APPENDIX_SAMPLES);
        assert_eq!(r.truncated, 0);
        // The file disappears under it and its directory turns read-only.
        fs::remove_file(&r.path).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o500)).unwrap();
            let err = r
                .frame(2, Snapshot::default(), many.iter(), std::iter::empty())
                .unwrap_err();
            assert!(err.starts_with("recording stopped"), "{err}");
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        }
        fs::remove_dir_all(&dir).ok();
    }

    /// `n` ICMP replies to one target plus a third as many TCP attempts to a
    /// second target on another run.
    fn two_streams(n: u32) -> Vec<crate::network::NetworkSample> {
        let mut v: Vec<_> = (1..=n).map(|i| net_sample(i, "198.51.100.9")).collect();
        v.extend((1..=n / 3).map(|i| {
            let mut s = net_sample(i, "web.test");
            s.run = crate::network::ProbeRunId(2);
            s.kind = crate::network::ProbeKind::Tcp;
            s.target.port = Some(443);
            s
        }));
        v
    }

    #[test]
    fn a_stop_writes_every_pending_sample() {
        for n in [0u32, 1, 255, 256, 257, 300, 1000] {
            let dir = tmpdir(&format!("drain-{n}"));
            let mut r = Recorder::start(&dir, u64::from(n) + 100).unwrap();
            r.since_ms = 0;
            let many = two_streams(n);
            r.frame(1, Snapshot::default(), many.iter(), std::iter::empty())
                .unwrap();
            assert_eq!(r.drain_pending(many.iter(), std::iter::empty()), 0, "{n}");
            assert_eq!(r.flush_pending(many.iter()), 0, "{n}");
            assert_eq!(r.truncated, 0, "{n}");
            let frames = load(&r.path).unwrap();
            assert_eq!(frames.len(), 1, "a stop adds no frame ({n})");
            let a = frames[0].network.as_ref();
            assert!(!a.is_some_and(|a| a.truncated), "{n}");
            let mut v = crate::network::view::NetworkView::default();
            for f in &frames {
                v.replay_frame(f.at, f.network.as_ref());
            }
            assert_eq!(v.all_samples().count(), many.len(), "{n} replayed");
            // A second stop finds nothing left and writes nothing.
            let bytes = fs::metadata(&r.path).unwrap().len();
            assert_eq!(r.drain_pending(many.iter(), std::iter::empty()), 0);
            assert_eq!(fs::metadata(&r.path).unwrap().len(), bytes);
            assert!(!fs::read_to_string(&r.path)
                .unwrap()
                .contains("198.51.100.9"));
            fs::remove_dir_all(&dir).ok();
        }
        // Samples measured since the last frame are written by the stop too,
        // and nothing from before the press.
        let dir = tmpdir("drain-since");
        let mut r = Recorder::start(&dir, 99).unwrap();
        let first = two_streams(10);
        r.since_ms = first[5].at_unix_ms;
        r.frame(1, Snapshot::default(), first.iter(), std::iter::empty())
            .unwrap();
        let mut later = first.clone();
        later.extend((11..=20).map(|i| net_sample(i, "198.51.100.9")));
        assert_eq!(r.drain_pending(later.iter(), std::iter::empty()), 0);
        let total: usize = load(&r.path)
            .unwrap()
            .iter()
            .map(|f| f.network.as_ref().map_or(0, |a| a.samples.len()))
            .sum();
        let eligible = later.iter().filter(|s| s.at_unix_ms >= r.since_ms).count();
        assert_eq!(total, eligible);
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn appendix_frames_fold_into_their_frame() {
        let dir = tmpdir("fold");
        let mut r = Recorder::start(&dir, 5).unwrap();
        r.since_ms = 0;
        let many = two_streams(300);
        let mut snap = Snapshot::default();
        snap.signal.sinr_db = Some(7.0);
        r.frame(1, snap.clone(), many.iter(), std::iter::empty())
            .unwrap();
        r.frame(3, snap.clone(), many.iter(), std::iter::empty())
            .unwrap();
        let paced = cadence_ms(&load(&r.path).unwrap());
        let mut more = many.clone();
        more.extend((301..=700).map(|i| net_sample(i, "198.51.100.9")));
        assert_eq!(r.drain_pending(more.iter(), std::iter::empty()), 0);
        let text = fs::read_to_string(&r.path).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines.len() > 2, "the stop wrote appendix lines");
        // An older reader sees no extra frame: the line has no snapshot.
        assert!(serde_json::from_str::<RecordFrame>(lines[lines.len() - 1]).is_err());
        let frames = load(&r.path).unwrap();
        assert_eq!(frames.len(), 2, "folded into the last frame");
        assert_eq!(cadence_ms(&frames), paced, "the pace is the frames' own");
        let held: usize = frames
            .iter()
            .map(|f| f.network.as_ref().map_or(0, |a| a.samples.len()))
            .sum();
        assert_eq!(held, more.len());
        // Pruning rewrites the merged frame as a frame plus appendix lines.
        prune(&r.path, 1_000, 3).unwrap();
        let again = load(&r.path).unwrap();
        assert_eq!(again.len(), 2);
        let held2: usize = again
            .iter()
            .map(|f| f.network.as_ref().map_or(0, |a| a.samples.len()))
            .sum();
        assert_eq!(held2, more.len(), "prune loses nothing");
        // A line naming another frame is dropped, never attached elsewhere.
        append_line(
            &r.path,
            r#"{"appendix_only":42,"network":{"v":1,"samples":[],"spans":[],"truncated":true}}"#,
        )
        .unwrap();
        let frames = load(&r.path).unwrap();
        assert!(!frames[1].network.as_ref().unwrap().truncated);
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_stop_that_cannot_write_counts_what_it_lost() {
        let dir = tmpdir("drain-fail");
        let mut r = Recorder::start(&dir, 6).unwrap();
        r.since_ms = 0;
        let many = two_streams(300);
        r.frame(1, Snapshot::default(), many.iter(), std::iter::empty())
            .unwrap();
        let pending = r.flush_pending(many.iter());
        assert!(pending > 0);
        // At the cap: nothing more fits, the count says so.
        let saved = r.bytes;
        r.bytes = RECORDER_CAP;
        assert_eq!(r.drain_pending(many.iter(), std::iter::empty()), pending);
        assert_eq!(r.truncated, pending);
        r.bytes = saved;
        // A refused write (a read-only file) leaves them counted.
        let mut r2 = Recorder::start(&dir, 7).unwrap();
        r2.since_ms = 0;
        r2.frame(1, Snapshot::default(), many.iter(), std::iter::empty())
            .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&r2.path, fs::Permissions::from_mode(0o400)).unwrap();
            let left = r2.drain_pending(many.iter(), std::iter::empty());
            assert_eq!(left, pending, "a refused write leaves them counted");
            assert_eq!(r2.truncated, pending);
            fs::set_permissions(&r2.path, fs::Permissions::from_mode(0o600)).unwrap();
        }
        fs::remove_dir_all(&dir).ok();
    }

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
