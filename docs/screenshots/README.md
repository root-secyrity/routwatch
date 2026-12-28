# Screenshots

Every frame here but `08-dns` and the help, list, choice, form and band review frames in
`states/` is the real routwatch 0.14.0 binary (built from this tree,
release profile) drawn by Kitty 0.51.1 in a private headless Weston compositor. Kitty ran
with no user configuration: JetBrainsMono Nerd Font Mono at 11 points, a 9x20 pixel cell, no
padding, an opaque `#0B0F15` background and the default `terminal` theme, so the colours
are routwatch's own over Kitty's default palette. A frame of 160 columns is 1440 pixels
wide.

## Where the data comes from

No frame was taken from a real router, a real network or a real computer's interfaces.
routwatch ran live, unchanged, inside an isolated network lab built from Linux network
namespaces, with nothing routed to the outside:

- **The router** is a small mock of the Huawei HTTP API at `192.168.8.1`. Its radio
  values, traffic counters and clients are invented and move with the clock; the
  identifiers are placeholders (`Test Net`, PLMN `00101`, serial `TESTSERIAL0001`, IMEI
  `000000000000000`, MACs `02:00:00:...`, WAN `203.0.113.43`). Every write is refused,
  so no frame shows a write that happened.
- **The link** is shaped with `netem` (delay, jitter, rate and a little loss) to stand in
  for an LTE path. A scripted radio dip (SINR and RSRP fall for a minute while latency
  rises and throughput drops) and a later cell change (PCI 481 to 302 on the same band)
  give Correlation and Diagnostics real events to show.
- **The probe targets** are `edge.demo.test`, `cdn.demo.test` and the router, resolved
  from a lab hosts file to documentation addresses (`198.51.100.0/24`, `192.0.2.0/24`).
  The latency, loss, speed tests, `tracepath` hops and host tables are what routwatch
  really measured inside the lab.
- **The host** is `demo-host` with the interfaces `enp3s0` and `wlp2s0`; the HOST and MAP
  views read the lab's `/proc` and `/sys`, not the capture machine's.
- **The saved state** (the month ledger, the budget, the saved speed tests) was created
  in a private home directory for the capture.

`08-dns` is newer than the other frames: it comes from the development tree that became 0.15.0,
before the version number moved, so its header still reads v0.14.0. It was taken with the
same Kitty setup, in a namespace that holds only a loopback interface. The mock router and
a small DNS server at `192.0.2.53` answer there, and the lookup times are delays that server adds.

The help, list, choice, form and band review frames in `states/` were taken with the same Kitty
setup and the same mock router, in a namespace that holds only a loopback interface, so no
probe ran in them. `help`, `help-metrics`, `choice`, `list-speed`, `form-dns` and
`bands-write-review` come from the development tree that followed 0.15.0, so their header reads
v0.15.0. `help-network` (Network Overview, its keys and its page list) and `help-search` (`/` on
the help, the term typed on its title line) come from the tree released as 0.16.0 and read
v0.16.0.

The DNS tab lists the public resolver presets that ship in routwatch; they are part of
the program, not of any network. Every frame was read back with OCR and checked for
addresses outside the ranges above.

## Files

| Folder | Size (columns x rows) | What it holds |
|---|---|---|
| [`standard/`](standard) | 160x45 | one frame per tab and per Network view: the set the README uses |
| [`detailed/`](detailed) | 200x55 | the same tabs and Network views in a larger terminal, where panels show more rows and longer history |
| [`renderers/`](renderers) | 160x45 | `kitty-*` (Dashboard, Latency, Traffic) with `kitty_latency` and `kitty_bars` on, the Latency line drawn as a Kitty RGBA image; `ascii-*` (Dashboard, Latency, Signal, Traffic): `--graph ascii` |
| [`compact/`](compact) | 100x30 | the compact layouts of a small terminal |
| [`states/`](states) | 160x45 | overlays and guarded states: the help (`?`) on This page, on Metrics, searching (`/`, the term on the help's title line) and on a Network page with its page list, the event feed (`i`), radio details (`d`), a band write reviewed in a read-only session (mode and NR option named), a choice window from the `:` menu (Correlation's event filter), the whole SPEED list, and the form for the DNS pair the router hands out |

| Frame | Tab or view |
|---|---|
| `01-dashboard` | Dashboard (1): metric rows, devices, events, counters, throughput, the signal map |
| `02-bands` | Bands (2): serving carrier, band matrix, band history, configuration, write safety |
| `03-traffic` | Traffic (3): router month and total, ledger, budget, daily usage |
| `04-network-overview` | Network (4), Overview |
| `04-network-latency` | Network, Latency: three targets, the inspector, the reply distribution |
| `04-network-latency-pinned` | Network, Latency with the cursor pinned on one sample |
| `04-network-speed-quality` | Network, Speed & Quality: separate download and upload charts, latency per phase, saved tests |
| `04-network-topology-map` | Network, Topology MAP |
| `04-network-topology-host` | Network, Topology HOST |
| `04-network-topology-path` | Network, Topology PATH with a finished `tracepath` |
| `04-network-correlation` | Network, Correlation with a cell change selected and the 60 s window around it |
| `04-network-diagnostics` | Network, Diagnostics |
| `04-network-classic` | Network, Classic view (`c`), 160x45 only |
| `05-clients` | Clients (5) |
| `06-sms` | SMS (6) with a message open in the reader |
| `07-device` | Device (7) |
| `08-dns` | DNS (8) after one measurement, with no outside Latency target, so nothing is judged |
| `09-signal` | Signal (9) |
| `10-align` | Align (0) |

The Kitty frames were taken with routwatch and Kitty in the same lab namespace, because
routwatch only draws images after it has proved it runs directly in a local Kitty window.

## The demo

[`demo.gif`](demo.gif) is one live session in the same lab, captured at 1440x900 and five
frames a second, played at 1.5 times real speed and scaled to 1280 pixels wide: the
Dashboard, Network Latency, Topology and Correlation, a speed test drawing its download
and upload charts, then Signal, Align and Bands.

The frames are redrawn when a layout changes, and the sizes above are what the capture
used, not a recommendation.
