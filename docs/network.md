# Network workspace

This file answers: what the Network section measures, how each sub-page reads its
data, how a probe starts and stops, and what a recording keeps. Keys are listed in
[keys.md](keys.md#network); the limits are collected in [limits.md](limits.md#network-measurements).

## What it is

The Network section (`4`) has six sub-pages and the earlier single-page layout,
called Classic. Router facts (cell, link, band, radio values) come from the same
Huawei polling as every other section. Latency comes from this machine: a host-side
measurement engine runs `ping` and TCP connects from the computer routwatch runs on,
never from the router. The two sources meet only on screen and in the
correlation step, which lines them up by timestamp.

```text
Huawei router ── Huawei worker (polling) ── snapshots ── radio samples ─┐
                                                                        │
Host measurement engine (ICMP / TCP probes, speed test phases)         │
        │                                                               │
        └──────────── correlation (by timestamp, never by cause) ───────┤
                                                                        │
              measurement history + shared Network view state ──────────┘
                                │
              native ratatui · Unicode Solid · Kitty RGBA (opt-in)
```

## The six sub-pages

`Left` and `Right` move between them; `c` toggles Classic.

| Page | What it shows |
|---|---|
| Overview | CELL and LINK panels, the radio row with its sample age, the last recorded speed test, host connectivity (interface, gateway, address families, RTT, jitter, loss) and a logical path. Extra space shows the selected RTT trend, router traffic when available, or a host measurement summary |
| Latency | the selected target as a time series: RTT, jitter, loss and percentiles over the window, a cursor that pins one sample with its exact values, and timeouts or missing replies drawn as gaps, never as zero |
| Speed & Quality | saved speed test runs: throughput bars, idle latency and latency loaded by download and by upload, the phase coverage of each run, and older runs that only kept a combined loaded mean |
| Topology | a five-node logical path, LAN, CPE, CELL, OPERATOR and WAN, with what the router reports for each node, plus the host route this machine uses |
| Correlation | RTT beside RSRP, SINR, RSRQ, RSSI, jitter and ICMP no-reply, each on its own Y scale, sharing one time axis and one cursor, with an event strip (cell, band and network type changes, latency spikes, no-reply bursts, measurement gaps, stale radio, probe failures and cancels, speed test phases) |
| Diagnostics | the probe jobs per target with their status, the event log, and the engine state: router API, host, TCP and resolver timing |

Topology is logical: it draws what the router reports about each hop, not a
traceroute, and the host route is marked unverified. Correlation shows events that
happened close together in time; it does not say one caused the other.

## The measurement engine

- **Explicit start**: nothing is probed until you press `Enter` on Latency,
  Correlation or Diagnostics. The default target is the IPv4 default gateway read
  from `/proc/net/route` at startup, or `127.0.0.1` when there is none. `u` adds a
  host, `n` moves to the next target, `o` switches between ICMP and TCP (port 443).
- **One run, bounded**: a run sends at most 60 attempts, one per second. ICMP uses
  the system `ping` (one echo, three-second bound per attempt); TCP connects with a
  two-second total timeout. At most four runs share the probe slots; a fifth start
  is refused with `All probe slots busy`. Each run and each sample carries its own
  id, so a reply from a cancelled run is dropped instead of being drawn.
- **Cancellation**: `x` stops the active runs. A `ping` child is killed and reaped;
  output is read without blocking and capped. A TCP connect is abandoned at the
  deadline and its late answer is discarded.
- **DNS**: a hostname is resolved off the UI thread with one resolver call at a
  time. Cancelling it is logical: routwatch stops waiting and ignores the result,
  but the system resolver may finish in the background.
- **Outcomes, not zeros**: every attempt ends as a named outcome: success, timeout,
  no reply, connection refused, unreachable, permission denied, tool unavailable,
  resolution failed, cancelled, internal error or not measured. Statistics use
  replies only; a target with no reply shows `-`, never `0 ms`.
- **Speed test**: `T` still runs the same speed test. While it runs, latency is
  sampled in phases (idle baseline, download, upload), each with its coverage
  (complete, partial, too few replies, cancelled, not measured). Host probes and the
  speed test do not overlap: the test refuses to start while a probe runs, and
  `Enter` does not start a probe while the test runs. The recovery phase is listed
  but never scheduled, so it always reads `not measured`.
- **Separation from polling**: probes run in their own threads and never touch the
  router session, so a probe cannot delay a router read and a router timeout cannot
  stall a probe.

## History, statistics and events

- The view keeps up to 4320 samples for each of 8 target and protocol streams.
  `w` cycles the window through 60 s, 5 min, 15 min and 1 h.
- Statistics per window: current, minimum, maximum, mean, P50, P95, P99, jitter
  (mean absolute difference of consecutive replies within one run) and loss.
- A latency spike is a reply above twice the median of the previous ten replies and
  at least 20 ms above it. Three consecutive ICMP attempts without a reply make a
  burst. A gap of
  more than five seconds starts a new comparison instead of bridging the line.
- Radio values are stamped when the router read them. A radio sample older than
  three refresh intervals (at least six seconds) is drawn as stale. The ENDC flag
  is shown as the router reports it; an NR leg is called unknown unless the router
  also sent an NR metric, and an ENDC change never produces an event.
- Speed test runs are kept on disk as before; the section retains the newest 200,
  and Classic still lists the newest ten.

## Rendering

- **Native ratatui** draws every panel, card, table and bar.
- The chart grid adapts to the plot size. A separate row holds Latency gap markers
  above the local timestamps. Correlation reduces the number of visible metrics
  on short screens. Use `m` to rotate through the metrics.
- Network counts each nonempty MAC once per list and once across the combined
  inventory. Rows without an identity remain separate. An unavailable list
  contributes no reported count.
- **Unicode Solid** draws the Latency and Correlation lines with block characters.
  It works in any terminal with a Unicode font and is the default.
- **Kitty RGBA** draws the Latency chart as an anti-aliased RGBA image on a
  transparent background, with the cursor on a separate image layer so moving it
  does not resend the chart. It is off unless you set `kitty_latency = true` under
  `[app]` (see [install.md](install.md#configure)), and even then it is used only in
  a local Kitty window: `TERM=xterm-kitty`, no SSH, tmux or screen variables, and
  the `KITTY_PID` process owning this terminal. Anything else falls back to Unicode
  Solid. Images are capped at 600,000 pixels, nothing is queried from the terminal,
  and both images are deleted when the chart leaves the screen (another page, an
  overlay, Classic) or the program closes. The `ascii` graph style turns it off.
- Layouts adapt from 80x24 up; panels shrink in a fixed order rather than clip, and
  the theme background stays transparent.

## Record and replay

A recording frame can carry a network appendix (version 1): up to 256 samples and
64 speed test phase spans per frame, marked `truncated` when the cap dropped older
entries. Redaction removes probe details, typed targets and addresses. A replay
draws the recorded samples and starts no probe; `Enter`, `u` and `x` do nothing
there. `routwatch record` does not fill the appendix yet, so its recordings replay
the network pages as `Not recorded`, while every router panel replays as before.

Back: [README](../README.md) · [all docs](README.md)
