# Radio intelligence

This file answers: what do the Bands, Signal and Align tabs share, how long is the
radio history, which statistics and events come out of it, and what does `d` show?

Each tab's own page has its home elsewhere: the Bands page and its write path in
[bands.md](bands.md), the Align and Signal layouts and their measured limits in
[limits.md](limits.md), the keys in [keys.md](keys.md). This file is the part the
three tabs have in common.

## The three tabs

| Tab | Key | Question it answers |
|---|---|---|
| Bands | `2` | which bands the device supports, allows and serves, and what a write would change |
| Signal | `9` | how the link reads now and over the last minutes: the gauges, the link and PHY figures, the history and its coverage |
| Align | `0` | whether the antenna is getting better or worse: a 15 s SINR average, its direction against the previous window, the hold time and the session peak |

The Signal tab is also the `gauges` view (`v`).

## One radio history

Every radio read (signal, status and traffic, on the refresh period) adds one sample
to one shared history, and the three tabs, the radio details and the Network
correlation all read that same history. It keeps up to 4320 samples, oldest first; a
sample that arrives out of order is put in its place, and a second sample at the same
instant replaces the first.

- A sample carries the LTE RSRP, RSRQ, SINR and RSSI and the NR RSRP and SINR, plus
  the cell identity (band, downlink ARFCN, PCI). A field the read did not carry stays
  empty; nothing is defaulted to zero. NR RSRQ is shown live but not kept in the
  history (see [limits.md](limits.md)).
- A value outside the accept range (`RADIO_ACCEPT_RANGE`, the union of the LTE and NR
  reporting ranges) is counted as refused and enters no figure; the snapshot still
  shows what the firmware sent. The four ranges and the good, fair and poor bounds are
  stated once, in [limits.md](limits.md).
- A cell is its downlink ARFCN and PCI, with the band standing in for a missing
  carrier, never a PCI alone. A read that lost its ARFCN or band is not a new cell.
- A silence longer than one and a half poll periods is a missed read. In a replay the
  poll period is the recording's own pace, see [recording.md](recording.md).

The history is memory only and starts empty with every session. What survives a
restart is the minute signal log and the cells catalog, described in
[limits.md](limits.md) and [headless.md](headless.md).

## Statistics

The statistics are computed once per new sample over five windows that all end at the
newest read: 30 s, 2 min, 5 min, 15 min and 1 h. A window the history does not yet
reach back over is marked as shorter than the window.

For each window: the reads it holds against the reads the poll period promises over
the covered part, the missed-read silences and the longest one, and the values the
accept range refused. For each figure: now, minimum, P10, P50, P90, maximum and the
number of reads that carried it. Percentiles use the nearest-rank rule, so P50 of an
even count is the lower middle. No figure is a time average: every number counts
reads.

## Events

An event is one edge between two consecutive samples, so a recording gives the same
list however often it is played:

| Event | When |
|---|---|
| cell changed | another PCI inside one carrier and one band |
| carrier changed | another downlink ARFCN inside one band |
| band changed | another band |
| measurement gap | a missed read, stamped at the read that ended the silence |
| invalid readings | a read carried a refused value after one that did not |
| improving / degrading | the Align engine reached a confirmed direction |

Only identity, silence and validity make an event. The ENDC flag never does: it says
the anchor offers NR, not that an NR leg carries data. Interference and load are not
events, because no reading this firmware sends can tell them apart from a weak link.
The Network correlation keeps its own event list, keyed by the reported cell id, so a
handover can show on one timeline and not on the other.

## The radio details overlay (`d`)

`d` on Align, Signal or Bands, in the full view, opens a read-only overlay when no
prompt, confirmation, help, settings, event feed or staged SMS plan is open. It covers
the tab bar and the body and leaves the header, so the router stays named. `j` `k`
scroll it, `d` or `Esc` closes it, and nothing typed there reaches the router. It also
opens in a replay.

It prints, top down:

1. what the tab leaves out at this size: on Align the cells on file (`CELLS SEEN`), on
   Bands the presets, the band mask, this session's write log and an RSRP strip;
2. `RADIO STATISTICS`, one block per window as above;
3. `RADIO EVENTS`, this session's or this recording's events, newest first;
4. `SAMPLES BY QUALITY`, the reads of SINR, RSRP, RSRQ and RSSI counted as good, fair
   and poor, with the reads that carried none (reads, not time);
5. `FIELD SOURCES`, the endpoint each figure comes from (`/api/device/signal`,
   `/api/monitoring/status`, and on Bands `/api/net/net-mode` and
   `/api/net/net-mode-list`).

Back: [README](../README.md) · [all docs](README.md)
