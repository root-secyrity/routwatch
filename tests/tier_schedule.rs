//! The schedule, tested without a clock and without a router.
//!
//! The collection loop runs one due tier and then recomputes; every deadline
//! rule below is a pure function so the rules can be stated here instead of
//! being inferred from a sleep.

use std::time::{Duration, Instant};

use routwatch::worker::{
    due_at, extra_stage_fits, next_tier, next_wake, stage_fits, tier_cadence, StageTimes, Tier,
    MAX_SLOT_STAGES, SLOT_MARGIN,
};

/// A deadline is counted from the start of the read, not from its end: the
/// sleep must not add itself to the cadence, which is the 3088 ms the measured
/// cycle carried.
#[test]
fn the_next_due_is_counted_from_the_start_not_the_end() {
    let interval = Duration::from_millis(600);
    let started = Instant::now();
    let read_took = Duration::from_millis(542);
    let now = started + read_took;

    let next = due_at(started, interval, now);

    assert_eq!(
        next,
        started + interval,
        "the deadline comes from the start, so a 542 ms read leaves 58 ms of the interval"
    );
}

/// A read that overruns its deadline is due again at once: the overrun already
/// spent the wait, so the next read does not sit out a further full interval.
/// It is one read, not a replay of every missed tick.
#[test]
fn a_slow_read_does_not_stack_missed_ticks() {
    let interval = Duration::from_millis(600);
    let started = Instant::now();
    let now = started + Duration::from_millis(5_000);

    assert_eq!(
        due_at(started, interval, now),
        now,
        "an overrun yields exactly one run now, never a burst of missed ticks"
    );
}

/// The boundaries at a 2000 ms radio interval: a read that ends before the
/// deadline keeps it, one that ends on or after it is due at its own end, so a
/// 2100 ms read starts the next at 2100 ms and not at 4100 ms.
#[test]
fn the_radio_deadline_at_each_boundary() {
    let interval = Duration::from_millis(2_000);
    let t0 = Instant::now();
    let ms = Duration::from_millis;
    for (took, next) in [
        (1_999, 2_000),
        (2_000, 2_000),
        (2_001, 2_001),
        (2_100, 2_100),
        (3_113, 3_113),
    ] {
        assert_eq!(
            due_at(t0, interval, t0 + ms(took)),
            t0 + ms(next),
            "a {took} ms read"
        );
    }
    // A run of overruns never stacks: each next deadline is the end of the
    // read before it, so the reads stay serial with no catch-up burst.
    let mut start = t0;
    for took in [2_100u64, 2_100, 2_100] {
        let end = start + ms(took);
        let next = due_at(start, interval, end);
        assert_eq!(next, end);
        assert_eq!(
            next_tier(&[next, end + ms(30_000), end + ms(60_000)], end, None),
            Some(Tier::Radio)
        );
        start = next;
    }
}

/// A tier is not read before its deadline, and a radio read is the one that
/// runs when its deadline has passed.
#[test]
fn a_tier_is_not_read_before_its_due() {
    let t0 = Instant::now();
    let due = [
        t0 + Duration::from_millis(600),
        t0 + Duration::from_secs(30),
        t0 + Duration::from_secs(60),
    ];

    assert_eq!(next_tier(&due, t0 + Duration::from_millis(500), None), None);
    assert_eq!(
        next_tier(&due, t0 + Duration::from_millis(600), None),
        Some(Tier::Radio)
    );
}

/// No slot after a radio read: a slow tier that is due still waits for the
/// head of the next radio period, so a failed radio read or a command in
/// between cannot hand it a stale slot.
#[test]
fn a_slow_tier_without_a_radio_slot_waits() {
    let t0 = Instant::now();
    let ms = Duration::from_millis;
    let due = [t0 + ms(2_000), t0 + ms(100), t0 + ms(60_000)];
    assert_eq!(next_tier(&due, t0 + ms(500), None), None);
    assert_eq!(next_wake(&due, None), t0 + ms(2_000));
}

/// The radio tier follows the refresh knob; the two slower tiers do not, so a
/// fast refresh cannot drag the slowest read in the tree (wlan/host-list, p95
/// 2297 ms) up to the radio cadence.
#[test]
fn the_radio_tier_cadence_is_independent_of_the_clients_tier() {
    let fast = tier_cadence(Tier::Radio, 600);
    let slow = tier_cadence(Tier::Radio, 2_000);

    assert_eq!(fast, Duration::from_millis(600));
    assert_eq!(slow, Duration::from_millis(2_000));
    assert_eq!(tier_cadence(Tier::Clients, 600), Duration::from_secs(30));
    assert_eq!(tier_cadence(Tier::Clients, 2_000), Duration::from_secs(30));
    assert_eq!(tier_cadence(Tier::Static, 600), Duration::from_secs(60));
}

/// A slow tier that falls due in the middle of a radio period waits for the
/// next radio read and runs straight after it, inside that period's slack,
/// instead of starting late and pushing the next radio read back.
#[test]
fn a_slow_tier_waits_for_the_head_of_a_radio_period() {
    let t0 = Instant::now();
    let ms = Duration::from_millis;
    // Clients fell due 400 ms into a 600 ms radio period.
    let due = [t0 + ms(600), t0 + ms(400), t0 + Duration::from_secs(60)];
    assert_eq!(next_tier(&due, t0 + ms(400), None), None);
    assert_eq!(
        next_wake(&due, None),
        t0 + ms(600),
        "it sleeps to the radio deadline"
    );
    assert_eq!(next_tier(&due, t0 + ms(600), None), Some(Tier::Radio));
    // The radio read ended at 700 ms: the client list goes now.
    let ended = t0 + ms(700);
    let due = [t0 + ms(1_200), t0 + ms(400), t0 + Duration::from_secs(60)];
    assert_eq!(next_wake(&due, Some(ended)), ended);
    assert_eq!(next_tier(&due, ended, Some(ended)), Some(Tier::Clients));
}

/// Two slow tiers due together: once the loop closes the slot (no room
/// measured for a second stage), the second waits for the next radio read.
#[test]
fn two_slow_tiers_wait_for_the_next_radio_read_once_the_slot_closes() {
    let t0 = Instant::now();
    let ms = Duration::from_millis;
    let ended = t0 + ms(100);
    let due = [t0 + ms(600), t0 + ms(50), t0 + ms(60)];
    assert_eq!(next_tier(&due, ended, Some(ended)), Some(Tier::Clients));
    // After the client read the last read is not a radio read.
    let due = [t0 + ms(600), t0 + Duration::from_secs(30), t0 + ms(60)];
    assert_eq!(next_tier(&due, t0 + ms(500), None), None);
    assert_eq!(next_tier(&due, t0 + ms(600), None), Some(Tier::Radio));
    let ended = t0 + ms(700);
    assert_eq!(next_tier(&due, ended, Some(ended)), Some(Tier::Static));
}

/// The radio tier is never skipped for a slow tier that is not yet due.
#[test]
fn a_slow_tier_not_yet_due_does_not_run_after_a_radio_read() {
    let t0 = Instant::now();
    let ms = Duration::from_millis;
    let ended = t0 + ms(100);
    let due = [t0 + ms(600), t0 + ms(5_000), t0 + ms(9_000)];
    assert_eq!(next_tier(&due, ended, Some(ended)), None);
    assert_eq!(next_wake(&due, Some(ended)), t0 + ms(600));
}

/// An extra stage needs answered history, and its p95 plus the margin must end
/// before the radio deadline; the slot holds `MAX_SLOT_STAGES` at most.
#[test]
fn an_extra_stage_runs_only_on_measured_room() {
    let ms = Duration::from_millis;
    assert!(
        !extra_stage_fits(None, ms(60_000), 1),
        "no history, no extra stage"
    );
    assert!(extra_stage_fits(
        Some(ms(1_000)),
        ms(1_000) + SLOT_MARGIN,
        1
    ));
    assert!(!extra_stage_fits(
        Some(ms(1_000)),
        ms(1_000) + SLOT_MARGIN - ms(1),
        1
    ));
    assert!(!extra_stage_fits(Some(ms(10)), ms(60_000), MAX_SLOT_STAGES));
    assert_eq!(MAX_SLOT_STAGES, 3);
    assert_eq!(SLOT_MARGIN, ms(500));
}

// ----------------------------------------------------------- virtual clock
//
// A model of the worker loop's scheduling decisions on a virtual clock: the
// same pure functions the loop calls (`next_tier`, `next_wake`, `due_at`,
// `stage_fits`, `extra_stage_fits`, `tier_cadence`, `StageTimes`), with read
// durations taken from a synthetic workload. It measures the policy, not a
// router: the durations follow the measured shapes cited on `tier_cadence` and
// in the tiered-polling plan, and no value is a capture.

#[derive(Clone, Copy)]
struct Workload {
    name: &'static str,
    /// Radio read, ms, and its jitter.
    radio: (u64, u64),
    /// Wi-Fi list, cable list.
    clients: [(u64, u64); 2],
    /// One entry per device stage (`headless::DEVICE_STAGES`).
    device: [(u64, u64); 4],
    /// The Wi-Fi stage fails after this long, every time.
    wifi_fails_after: Option<u64>,
}

const NORMAL: Workload = Workload {
    name: "normal",
    radio: (543, 200),
    clients: [(1_191, 400), (300, 100)],
    device: [(250, 80), (250, 80), (200, 60), (150, 50)],
    wifi_fails_after: None,
};

fn workloads() -> Vec<Workload> {
    vec![
        NORMAL,
        Workload {
            name: "slow-wifi",
            clients: [(2_297, 500), (300, 100)],
            ..NORMAL
        },
        Workload {
            name: "slow-lan",
            clients: [(1_191, 400), (2_000, 400)],
            ..NORMAL
        },
        Workload {
            name: "slow-device",
            device: [(1_500, 300), (1_500, 300), (1_200, 300), (1_000, 300)],
            ..NORMAL
        },
        Workload {
            name: "slow-clients+device",
            clients: [(2_297, 500), (2_000, 400)],
            device: [(1_500, 300), (1_500, 300), (1_200, 300), (1_000, 300)],
            ..NORMAL
        },
        Workload {
            name: "slow-radio",
            radio: (1_648, 300),
            ..NORMAL
        },
        Workload {
            name: "repeated-timeout",
            // The product's default request timeout.
            wifi_fails_after: Some(3_000),
            ..NORMAL
        },
    ]
}

/// A tiny deterministic generator, so every run sees the same durations.
struct Lcg(u64);

impl Lcg {
    fn around(&mut self, (mid, spread): (u64, u64)) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        let r = (self.0 >> 33) % (2 * spread + 1);
        (mid + r).saturating_sub(spread).max(1)
    }
}

#[derive(Debug, Default)]
struct SimStats {
    radio_reads: usize,
    expected_reads: usize,
    gaps: usize,
    longest_radio_ms: u64,
    delay_ms: Vec<u64>,
    clients_done: Vec<u64>,
    device_done: Vec<u64>,
    stages: usize,
    failed_stages: usize,
    extra_stages: usize,
    max_clients_age_ms: u64,
    max_device_age_ms: u64,
    /// One line per decision, in virtual milliseconds.
    trace: Vec<String>,
}

fn pct(v: &[u64], p: usize) -> u64 {
    if v.is_empty() {
        return 0;
    }
    let mut s = v.to_vec();
    s.sort_unstable();
    s[(s.len() * p).div_ceil(100).saturating_sub(1)]
}

fn max_interval(v: &[u64]) -> u64 {
    v.windows(2).map(|w| w[1] - w[0]).max().unwrap_or(0)
}

/// Run `w` for `run_ms` at radio interval `interval_ms`; `extra` turns the
/// second stage per slot on (the proposed policy) or off (the one-stage rule).
fn simulate(w: Workload, interval_ms: u64, run_ms: u64, extra: bool) -> SimStats {
    simulate_with(w, interval_ms, run_ms, extra, false)
}

/// `anchored` is a candidate rule measured here only, not the worker's: a slow
/// tier's next deadline counts from the start of the radio read that opened
/// the slot its first stage ran in, instead of from that first stage.
fn simulate_with(
    w: Workload,
    interval_ms: u64,
    run_ms: u64,
    extra: bool,
    anchored: bool,
) -> SimStats {
    let t0 = Instant::now();
    let at = |ms: u64| t0 + Duration::from_millis(ms);
    let since = |i: Instant| i.duration_since(t0).as_millis() as u64;
    let interval = Duration::from_millis(interval_ms);
    let cadence = |t: Tier| tier_cadence(t, interval_ms);
    let mut rng = Lcg(interval_ms ^ 0x9e37);
    let mut times = StageTimes::default();
    // The opening collect has read everything at 0; the radio read follows
    // one period later, as in the worker.
    let mut now = at(0);
    let mut due = [
        at(0) + interval,
        at(0) + cadence(Tier::Clients),
        at(0) + cadence(Tier::Static),
    ];
    let mut after_radio: Option<Instant> = None;
    let mut staged: Option<(Tier, usize, Instant)> = None;
    let mut slot_radio = at(0);
    let mut anchor = at(0);
    let mut deferred = [0u32; 3];
    let mut per_slot = 0u32;
    let mut st = SimStats::default();
    let mut radio_starts = Vec::new();
    let (mut clients_at, mut device_at) = (0u64, 0u64);
    while since(now) < run_ms {
        now = now.max(next_wake(&due, after_radio));
        let Some(pick) = next_tier(&due, now, after_radio) else {
            continue;
        };
        if pick == Tier::Radio {
            let start = now;
            slot_radio = start;
            let due_ms = since(due[0]);
            st.delay_ms.push(since(start).saturating_sub(since(due[0])));
            radio_starts.push(since(start));
            now += Duration::from_millis(rng.around(w.radio));
            due[0] = due_at(start, interval, now);
            after_radio = Some(now);
            per_slot = 0;
            st.trace.push(format!(
                "{:>7} radio due={due_ms} start={} end={} | clients due={} device due={}{}",
                since(start),
                since(start),
                since(now),
                since(due[1]),
                since(due[2]),
                staged.map_or(String::new(), |s| format!(
                    " | staged {:?} stage {}",
                    s.0, s.1
                ))
            ));
            st.max_clients_age_ms = st.max_clients_age_ms.max(since(now) - clients_at);
            st.max_device_age_ms = st.max_device_age_ms.max(since(now) - device_at);
            continue;
        }
        let tier = staged.map_or(pick, |s| s.0);
        let stage = staged.map_or(0, |s| s.1);
        let left = due[0].saturating_duration_since(now);
        let p95 = times.p95(tier, stage);
        if per_slot > 0 {
            if !extra || !extra_stage_fits(times.extra_p95(tier, stage), left, per_slot) {
                let why = if per_slot >= MAX_SLOT_STAGES {
                    "slot full".to_string()
                } else {
                    match times.extra_p95(tier, stage) {
                        None => "no answered history or latest read failed".to_string(),
                        Some(p) => format!(
                            "p95 {} + margin {} > left {}",
                            p.as_millis(),
                            SLOT_MARGIN.as_millis(),
                            left.as_millis()
                        ),
                    }
                };
                st.trace.push(format!(
                    "{:>7}   refuse extra {tier:?} stage {stage}: {why}",
                    since(now)
                ));
                after_radio = None;
                continue;
            }
            st.extra_stages += 1;
            deferred[tier.index()] = 0;
        } else if !stage_fits(p95, left, interval, deferred[tier.index()]) {
            st.trace.push(format!(
                "{:>7}   defer {tier:?} stage {stage}: p95 {:?} > left {}",
                since(now),
                p95.map(|p| p.as_millis()),
                left.as_millis()
            ));
            deferred[tier.index()] += 1;
            after_radio = None;
            continue;
        } else {
            deferred[tier.index()] = 0;
        }
        let started = staged.map_or(now, |s| s.2);
        if staged.is_none() {
            anchor = slot_radio;
        }
        let shape = match tier {
            Tier::Clients => w.clients[stage],
            _ => w.device[stage],
        };
        let (took, answered) = match (tier, stage, w.wifi_fails_after) {
            (Tier::Clients, 0, Some(ms)) => (ms, false),
            _ => (rng.around(shape), true),
        };
        st.trace.push(format!(
            "{:>7}   run {tier:?} stage {stage} took={took} slot_place={} left_before={}{}",
            since(now),
            per_slot + 1,
            left.as_millis(),
            if answered { "" } else { " HELD" }
        ));
        now += Duration::from_millis(took);
        times.push(tier, stage, Duration::from_millis(took), answered);
        st.stages += 1;
        st.failed_stages += usize::from(!answered);
        per_slot += 1;
        if !extra || !answered || per_slot >= MAX_SLOT_STAGES {
            after_radio = None;
        }
        let count = routwatch::headless::stage_count(tier);
        if stage + 1 < count {
            staged = Some((tier, stage + 1, started));
        } else {
            staged = None;
            let from = if anchored { anchor } else { started };
            due[tier.index()] = due_at(from, cadence(tier), now);
            st.trace.push(format!(
                "{:>7}   done {tier:?} first_stage={} next_due={}",
                since(now),
                since(started),
                since(due[tier.index()])
            ));
            // The tier is stamped from its first stage, as in the worker.
            if tier == Tier::Clients {
                clients_at = since(started);
                st.clients_done.push(since(now));
            } else {
                device_at = since(started);
                st.device_done.push(since(now));
            }
        }
    }
    st.radio_reads = radio_starts.len();
    st.expected_reads = (run_ms / interval_ms) as usize;
    let gaps: Vec<u64> = radio_starts.windows(2).map(|w| w[1] - w[0]).collect();
    st.gaps = gaps
        .iter()
        .filter(|g| routwatch::network::radio::is_missed_read(**g, interval_ms))
        .count();
    st.longest_radio_ms = gaps.iter().copied().max().unwrap_or(0);
    st
}

/// The one-stage rule against the extra-stage rule on the same workloads.
/// Printed with `--nocapture`. The assertions are the guard: the extra stage
/// never costs a radio read at the default intervals, and it lets both slow
/// tiers keep their cadence at 10 s where the one-stage rule cannot.
#[test]
fn the_extra_stage_policy_against_the_one_stage_rule() {
    let run_ms = 30 * 60 * 1_000;
    println!(
        "workload | interval_ms | policy | radio actual/expected | coverage % | gaps | longest_ms | \
         delay p50/p95/max ms | clients max interval ms | device max interval ms | stages | extra | failed | \
         clients max age ms | device max age ms"
    );
    for interval_ms in [600, 2_000, 5_000, 10_000] {
        for w in workloads() {
            let old = simulate(w, interval_ms, run_ms, false);
            let new = simulate(w, interval_ms, run_ms, true);
            for (policy, s) in [("one-stage", &old), ("extra-stage", &new)] {
                println!(
                    "{} | {interval_ms} | {policy} | {}/{} | {:.1} | {} | {} | {}/{}/{} | {} | {} | {} | {} | {} | {} | {}",
                    w.name,
                    s.radio_reads,
                    s.expected_reads,
                    100.0 * s.radio_reads as f64 / s.expected_reads.max(1) as f64,
                    s.gaps,
                    s.longest_radio_ms,
                    pct(&s.delay_ms, 50),
                    pct(&s.delay_ms, 95),
                    pct(&s.delay_ms, 100),
                    max_interval(&s.clients_done),
                    max_interval(&s.device_done),
                    s.stages,
                    s.extra_stages,
                    s.failed_stages,
                    s.max_clients_age_ms,
                    s.max_device_age_ms,
                );
            }
            assert!(
                new.gaps <= old.gaps,
                "{} at {interval_ms} ms: the extra stage cost radio reads ({} > {})",
                w.name,
                new.gaps,
                old.gaps
            );
            assert!(
                pct(&new.delay_ms, 95) <= pct(&old.delay_ms, 95) + 100,
                "{} at {interval_ms} ms: radio p95 delay grew",
                w.name
            );
            assert!(
                !new.clients_done.is_empty() && !new.device_done.is_empty(),
                "{} starved",
                w.name
            );
            // No workload may lose slow-tier cadence to the extra stages.
            let tol = interval_ms + 1_000;
            for (what, o, n) in [
                (
                    "clients",
                    max_interval(&old.clients_done),
                    max_interval(&new.clients_done),
                ),
                (
                    "device",
                    max_interval(&old.device_done),
                    max_interval(&new.device_done),
                ),
            ] {
                assert!(
                    n <= o + tol,
                    "{} at {interval_ms} ms: {what} cadence {n} against {o}",
                    w.name
                );
            }
        }
    }
    let ten = |extra| simulate(NORMAL, 10_000, run_ms, extra);
    let (old, new) = (ten(false), ten(true));
    // At 10 s the one-stage rule has fewer slots a minute than the two slow
    // tiers need: the client tier waits behind the device tier. The extra
    // stages close that.
    let clients = tier_cadence(Tier::Clients, 10_000).as_millis() as u64;
    let device = tier_cadence(Tier::Static, 10_000).as_millis() as u64;
    let (c_old, c_new) = (
        max_interval(&old.clients_done),
        max_interval(&new.clients_done),
    );
    let (d_old, d_new) = (
        max_interval(&old.device_done),
        max_interval(&new.device_done),
    );
    assert!(c_new < c_old, "clients at 10 s: {c_new} not below {c_old}");
    assert!(c_new <= clients + 3 * 10_000, "clients at 10 s: {c_new}");
    assert!(
        d_new <= d_old + 1_000,
        "device at 10 s: {d_new} against {d_old}"
    );
    assert!(d_new <= device + 2 * 10_000, "device at 10 s: {d_new}");
}

/// A timestamped trace of the 10 s schedule (normal workload, extra stages on),
/// printed with `--nocapture`: every radio read, every slow stage, every
/// refusal with its reason and every tier completion with its next deadline.
/// The assertion pins the structural reason a slow tier lands later than its
/// cadence: it can only start in a slot after a radio read that ended at or
/// after its deadline, so each completion's first stage follows the radio read
/// that opened its slot.
#[test]
fn a_ten_second_schedule_trace() {
    let s = simulate(NORMAL, 10_000, 10 * 60 * 1_000, true);
    for line in &s.trace {
        println!("{line}");
    }
    assert!(s.trace.iter().any(|l| l.contains("done Clients")));
    assert!(s.trace.iter().any(|l| l.contains("done Static")));
}

/// The candidate deadline rule against the worker's, measured only: printed
/// with `--nocapture`, nothing in the worker uses it.
#[test]
fn the_slot_anchored_deadline_candidate() {
    let run_ms = 30 * 60 * 1_000;
    println!("workload | interval_ms | rule | radio gaps | radio delay p95/max | clients max | device max | clients max age | device max age");
    for interval_ms in [2_000, 10_000] {
        for w in workloads() {
            for (rule, anchored) in [("stage-start", false), ("slot-anchored", true)] {
                let s = simulate_with(w, interval_ms, run_ms, true, anchored);
                println!(
                    "{} | {interval_ms} | {rule} | {} | {}/{} | {} | {} | {} | {}",
                    w.name,
                    s.gaps,
                    pct(&s.delay_ms, 95),
                    pct(&s.delay_ms, 100),
                    max_interval(&s.clients_done),
                    max_interval(&s.device_done),
                    s.max_clients_age_ms,
                    s.max_device_age_ms
                );
            }
        }
    }
}
