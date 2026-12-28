# Network workspace

This file answers: what the Network section measures, how each sub-page reads its
data, how a probe starts and stops, and what a recording keeps. Keys are listed in
[keys.md](keys.md#network-tab-4); the limits are collected in [limits.md](limits.md#network-measurements).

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
              native ratatui · Unicode line · Kitty RGBA (opt-in)
```

## The six sub-pages

`Left` and `Right` move between them; `c` on Overview toggles Classic. Each page answers its
own keys; a key pressed on another page names the page it acts on.

| Page | What it shows |
|---|---|
| Overview | a metric strip (RTT, jitter, loss, and the download and upload of the running or newest test, each labelled live, run, result, partial, failed or saved; only the transfer that is running is live, so neither is live during recovery), fifteen-minute trends (an empty row says `no samples in the last 15 min` with the age of the newest reading, or that nothing was measured in this session), the radio and router STATE card and the latest events |
| Latency | each target on its own scale over one shared time window: RTT with missing replies as marks under the line, never as zero, its statistics, an inspector for the pinned sample and the reply distribution |
| Speed & Quality | MEASUREMENT: the phase line (idle, download, upload, recovery), then a DOWNLOAD and an UPLOAD line chart, each on its own scale from zero and on its own phase's elapsed time, with the interval rate as the line and the running average (bytes over time, from the meter) as a dotted second line; side by side from 110 columns, stacked below. The title of each says now, average and peak while it runs, `run avg` once its transfer ended inside the run, `result` (the transfer's own bytes over its window, the figure the saved test holds) with the sampled average beside it once the run completed, `partial result` when it was cut, and `failed: sampled avg` when the run failed. PHASE LATENCY draws the P50 of idle, download, upload and recovery as bars from zero with their reply counts and the difference from idle; SAVED TESTS draws a download and an upload bar per run (a run with no upload shows `-`, never a zero bar) with the run numbers. Older runs that kept one loaded mean show it as `legacy loaded`, never split into download and upload. PING · this host names the last `p` (a line under 100x28; a long host is shortened with `…`, the figures stay whole). In the `:` menu SPEED lists every saved test, newest first, and `Enter` selects one on the page |
| Topology | three views, `z` to switch (the `:` menu lists them). MAP: from 120 columns a layered map (host, interfaces, gateways, router, access, upstream) with an evidence tag on every connector, the path to the selection, and from 140x40 the selection's relationships and the client inventory; narrower, the same nodes as a tree. HOST: the interfaces table, the selected interface's detail beside its routes and neighbours, and below them the RX and TX rates in one row of one height (byte totals in units, `Enter` for the exact counters, `r` to read the host again), the default routes for both families, neighbours and the source the routing table picks for the target. PATH: the ordered logical relationships from this host to the target with how each is known (`<` `>` select one, long evidence wraps), every other destination with its protocol and port (`n` selects it; with several of the protocol the `:` menu lists them), the end-to-end figures and an optional `tracepath` run |
| Correlation | the events first (with their filter, `f`; the `:` menu lists the filters and the lanes), then RTT, SINR, throughput, RSRP, RSRQ and jitter around the selected event, each lane on its own scale, one cursor, `<` `>` or PgUp PgDn to walk the events. A lane with no data in the window gives its rows to the measured lanes and is named on the lane line (`no data: ...`); with no event in the window the list says what the window holds and names the nearest event outside it as outside |
| Diagnostics | the targets with their state and age, the measurement slots, the interfaces and router API state; the selected target's attempts by outcome, percentiles, the loss its protocol defines and the timeout policy; its attempts newest first and the important activity, where the same outcome of one run, target and port right after itself folds into one line `first-last ... x N` while every attempt stays in the list (`a` swaps them where both do not fit; the `:` menu opens the whole ACTIVITY list), the reply distribution and the radio context on wide terminals |

Topology is logical, never a physical map. Every node and link carries its
evidence: `observed` (this host's own tables), `router` (the CPE's API), `measured`
(a probe from this host), `logical` (inferred from matching facts), `unverified`,
`stale` and `unavailable`; `b` shows the legend. The CPE hangs under a gateway only
when the addresses are equal, and that link is `logical`: a firewall can sit between
them. Otherwise it hangs under this host as `unverified`. A neighbour entry is a past
answer, not proof the device is there now. Hardware addresses are never read into
the map. Correlation shows events that happened close together in time; it does not
say one caused the other.

- **Host tables** are read from `/proc/net/route`, `ipv6_route`, `dev`, `if_inet6`,
  `fib_trie` and `arp` and from `/sys/class/net` every 5 s while the Network tab is
  open, never in a replay or preview; no `ip` command, no scan, no new dependency. A
  file that cannot be read is named on the map. Rates come from two reads; a counter
  that went back or an interface that was replaced shows `reset`, never a spike.
- **Large inventories**: a group opens by itself only when its rows fit; otherwise
  it shows `0/N shown`, Space opens or closes it and the choice survives refreshes.
  A map taller than the screen pages around the selection and says `rows a-b of N`.
- **Path measurement** runs `tracepath -n -m 16 <target>` once when you press `g` on
  PATH (up to 30 s, `x` cancels). It needs `tracepath` installed and is never run on
  its own, in a replay or in a preview. Hops are answers to probes; the links between
  them are not observed. The page names the state of the hop listing: ready, running,
  completed (the target answered), partial (hops kept, the target did not answer, also
  after a timeout that printed hops), cancelled, timed out, failed, tool unavailable,
  or unavailable in a replay.
- **Throughput figures** share one format on every page: `-` when nothing was
  measured, `0` for a true zero, `<0.01` below a hundredth of a Mbit/s, two decimals
  below 0.1, one below 100, whole numbers above. A positive rate is never shown as 0.

## The measurement engine

- **Explicit start**: nothing is probed until you press `Enter` on Overview or
  Latency, or on a target in TARGETS. The default target is the IPv4 default gateway read
  from `/proc/net/route` at startup, or `127.0.0.1` when there is none. On Latency `u` adds a
  host, `n` moves to the next target, `o` switches between ICMP and TCP (port 443).
- **One run, bounded**: a run sends at most 60 attempts, one per second. ICMP uses
  the system `ping` (one echo, three-second bound per attempt); TCP connects with a
  two-second total timeout. At most four runs share the probe slots; a fifth start
  is refused with `All probe slots busy`. Each run and each sample carries its own
  id, so a reply from a cancelled run is dropped instead of being drawn.
- **Cancellation**: `x` stops the active runs. A `ping` child is killed and reaped;
  output is read without blocking and capped. A TCP connect is abandoned at the
  deadline and its late answer is discarded.
- **The DNS tab reads Latency**: its verdict compares DNS with the replies of an outside target
  measured here (`docs/limits.md`). It starts no probe and writes nothing back. To give it one:
  `4` and `Right` open Latency, `u` takes the host, the first `Enter` selects it and the
  second starts the run.
- **DNS**: a hostname is resolved off the UI thread with one resolver call at a
  time. Cancelling it is logical: routwatch stops waiting and ignores the result,
  but the system resolver may finish in the background.
- **Outcomes, not zeros**: every attempt ends as a named outcome: success, timeout,
  no reply, connection refused, unreachable, permission denied, tool unavailable,
  resolution failed, cancelled, internal error or not measured. Statistics use
  replies only; a target with no reply shows `-`, never `0 ms`.
- **Speed test**: `T` on Speed & Quality (or in Classic) runs the same speed test. While it runs, latency is
  sampled in phases (idle baseline, download, upload), each with its coverage
  (complete, partial, too few replies, cancelled, not measured). Host probes and the
  speed test do not overlap: the test refuses to start while a manual probe runs,
  and `Enter` does not start a probe while the test runs. After the transfer a
  recovery phase takes its own attempts; its coverage says how many replied, and
  the end of that window is never read as "recovered". The attempts of every phase
  reach the Network pages under their own run ids, so they never join a manual
  run's line, and they stay out of the target's statistics.
- **Modes**: `m` on Latency picks the mode of the next `Enter`. Manual is the
  default (60 attempts, one per second). Periodic sends one attempt every 300 s,
  up to 288 (a day of measuring; a pause does not count). Continuous sends one a
  second until `x`, at most two streams at once. A speed test pauses both and
  resumes them afterwards with the attempts they had left, under a new run number
  and without a line across the pause; `x` during the pause cancels them for good.
  Monitoring keeps two probe slots free (a manual run and the router ping), survives
  a single local tool error and stops after three in a row. Configuration never
  starts a mode, and nothing restarts after the app restarts.
- **Pause for a speed test**: a speed test stops the monitoring jobs and the header
  reads `PAUSED`; when the test ends, fails or is cancelled, the jobs that are still
  wanted start again with a new run id, so no line crosses the pause and the pause
  is never counted as loss. `x` during the pause forgets them.
- **Separation from polling**: probes run in their own threads and never touch the
  router session, so a probe cannot delay a router read and a router timeout cannot
  stall a probe.

## History, statistics and events

- The view keeps up to 4320 samples for each of 8 target and protocol streams.
  `w` cycles the window through 60 s, 5 min, 15 min and 1 h.
- Statistics per window: current, minimum, maximum, mean, P50, P95, P99, jitter
  (mean absolute difference of consecutive replies within one run) and loss.
- P95 is printed from 20 replies in the window and P99 from 100; below that the page
  prints `n<20` or `n<100`, because with fewer replies the nearest-rank value is the
  maximum.
- The header names the selected target's state: `READY` (nothing ran), `LIVE` (its
  probe runs), `MONITOR` (a periodic or continuous mode runs), `PAUSED` (monitoring
  waits for a speed test), `COMPLETED`, `CANCELLED`, `FAILED` (the probe could not run on this
  host), `PINNED` (a held sample) and `REPLAY`. Only `LIVE` is live.
- A probe delivers each sample without waiting for the screen. Samples the screen
  has not read wait in a queue of 256 plus a pending list of 256; a sample that finds
  both full is counted on Diagnostics as `not delivered N (local queue, not the network)`.
  A local drop is never packet loss.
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
- **Unicode line** draws the Latency, Overview and Correlation lines with thin Box
  Drawing characters; a run ends in a half line at its last sample, and a gap is
  never bridged. It works in any terminal with a Unicode font and is the default.
  `network_glyphs = "enhanced"` under `[app]` turns one-row steps into slanted
  corners with the Legacy Computing half diagonals (U+1FBA0..U+1FBA3); a font
  without them shows boxes, so it is a choice, never automatic. The ASCII graph
  style draws the plotted data with `- | + *` and friends only; panel borders,
  separators and status marks stay Unicode, so ASCII is a graph style, not an
  ASCII-only interface.
- **Scale.** An RTT line chart (Overview, Latency, the Correlation RTT lane, the
  Kitty image) uses one adaptive range: the top is the robust peak,
  `max(P95 x 1.25, P50 x 2)` from 20 replies (the largest reply below that), the
  floor sits under the fastest reply, both on a clean step with padding, and the
  span never falls under 30 % of the top so a quiet link is not magnified; a floor
  close to zero becomes zero. A spread of 129 to 187 ms draws on 120 to 200. A
  reply above the top is drawn as `^` at its column and stays exact in the
  selected-sample line; `f` scales to the largest reply instead. On Latency the
  top grows at once and shrinks only after the peak stayed under 55 % of it for
  10 s. Bar charts keep a zero baseline. Labelled guides sit at clean values and never repeat a value.
- **Throughput** on Speed & Quality is a line per direction on its own scale from
  zero. Each rate is placed at the time the speed thread measured its tick, not
  when the screen drew it, so a burst of ticks drained at once keeps its spacing
  and a drop from 120 to 20 Mbit/s shows where it happened. A counter or clock
  that goes back, a counter reset to zero among them, starts a new segment: the
  line is never drawn across it and no rate is invented for it.
- **Latency** draws, under its main plot, a two-row strip for every other target
  that already holds replies in the window, on the same time axis, labelled with
  protocol and target; when the main plot would drop under 12 rows the page says
  `N more targets` instead. No probe starts to fill a strip.
- **Correlation** shows, for the selected event, the selected stream's median reply,
  loss and reply count in the 60 s before and the 60 s after it (fewer than 3
  replies reads `insufficient`). The two windows sit side by side because they
  coincide in time with the event; that says nothing about cause.
- **Kitty RGBA** draws the Latency line as an anti-aliased 1.5 px RGBA polyline on
  a transparent background, on the same scale as the text labels, with an amber
  marker for a reply above it, with the cursor on a separate image layer so moving it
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
64 speed test phase spans per frame, marked `truncated` when a sample waiting to be
written was lost. Redaction hides every target host as `(target N)`, every
resolved address and every probe detail; the TCP port stays, because it names a
service, not a person. One target keeps one number for the whole file and two
targets never share one, so their streams stay apart in a replay. Redacting an
already redacted file keeps the numbers. A file written before this numbering
hides user targets as `(hidden)` in one stream; that merge cannot be undone.

A replay draws the recorded samples and starts no probe; `Enter`, `u` and `x` do
nothing there. Frames carry only what is new, so a frame without an appendix keeps
what the earlier ones delivered: the header reads `REPLAY recorded` (or
`recorded truncated` once a sample was lost), and `REPLAY not recorded` only when
no frame so far carried network data. `routwatch record` does not fill the
appendix, so its recordings replay the network pages as not recorded, while every
router panel replays as before.

`*` on Network Overview (or in Classic) starts an interactive recording: a new `tui-<time>.rwr` file
(0600, never overwritten) in the recordings directory, one frame per router read.
Every frame is masked as `--redact` masks a recording: the router snapshot through
the report redactor (IMEI, serial, MACs, SSIDs, client names and addresses, WAN and
router addresses, cell identity) and the appendix as above. Do not treat 0600 as a
licence to share an unmasked file; there is no unmasked interactive recording.
Only samples measured after the key press are recorded, the oldest first, at most
one appendix per frame; the rest waits for the next frame and is marked written
only once its frame is on disk, so a retry never writes a sample twice. A sample
the page evicts before its turn is counted, and the stop message names samples
still waiting. The header shows `REC`. A write error or the 64 MiB cap stops it
with a message. `*` again stops it, from any Network page. A replay refuses `*`, and nothing records on
its own.

Back: [README](../README.md) · [all docs](README.md)
