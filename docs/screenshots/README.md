# Screenshots

The tab frames are rendered from the tracked fixtures with
`routwatch preview --ansi`, so every
device name, MAC, IMEI and WAN address in them is a placeholder. No frame was
taken from a real router.

The Network frames are a separate set, because the Kitty image and the live
cursor exist only in a running terminal. They were captured from Kitty in a
headless compositor, started with no user configuration, an 11 point font and a
9x20 pixel cell, from three synthetic sources: the Overview from `preview --ansi`
over the tracked fixtures, the Speed & Quality page from a local mock router
serving the same placeholders with a speed history built from
`fixtures/speed-history-sample.jsonl` plus one invented phase-aware run, and the
other pages from a generated recording whose probe targets are `demo.test`
names. No probe, speed test or router read went over a real network, and every
PNG is stripped of its metadata chunks.

| File | Tab | Rendered at |
|---|---|---|
| [`01-dashboard.png`](01-dashboard.png) | Dashboard (1): signal, traffic, clients, events | 120x34 |
| [`02-bands.png`](02-bands.png) | Bands (2): the serving carrier, the band matrix, the configuration and the write safety | 120x34 |
| [`more/03-traffic.png`](more/03-traffic.png) | Traffic (3) | 120x34 |
| [`more/04-network.png`](more/04-network.png) | Network (4), Overview page: CELL, LINK, the last recorded speed test, host connectivity | 120x33 |
| [`more/04-network-latency.png`](more/04-network-latency.png) | Network, Latency page drawn as a Kitty RGBA image (`app.kitty_latency = true`) | 120x40 |
| [`more/04-network-latency-pinned.png`](more/04-network-latency-pinned.png) | Network, Latency page with the cursor pinned on one sample | 120x40 |
| [`more/04-network-latency-unicode.png`](more/04-network-latency-unicode.png) | Network, Latency page with the Unicode Solid line (the default) | 120x40 |
| [`more/04-network-speed-quality.png`](more/04-network-speed-quality.png) | Network, Speed & Quality page: saved runs, throughput, latency per phase | 120x40 |
| [`more/04-network-topology.png`](more/04-network-topology.png) | Network, Topology page: the logical path and this host's route | 120x40 |
| [`more/04-network-correlation.png`](more/04-network-correlation.png) | Network, Correlation page: RTT over the radio lanes, one cursor, the event strip | 120x40 |
| [`more/04-network-diagnostics.png`](more/04-network-diagnostics.png) | Network, Diagnostics page: operations and the event log | 120x40 |
| [`more/04-network-classic.png`](more/04-network-classic.png) | Network, Classic view (`c`) | 120x40 |
| [`more/05-clients.png`](more/05-clients.png) | Clients (5) | 120x34 |
| [`more/06-sms.png`](more/06-sms.png) | SMS (6) | 120x34 |
| [`more/07-device.png`](more/07-device.png) | Device (7), with its event log | 120x34 |
| [`more/08-dns.png`](more/08-dns.png) | DNS (8) | 120x34 |
| [`more/09-signal.png`](more/09-signal.png) | Signal (9) | 120x34 |
| [`more/10-align.png`](more/10-align.png) | Align (10): the verdict, the hold band, the 30 s strip | 130x34 |

The Align frame is the one exception to the common size: the tab draws its body
in two columns from 130 columns up, so a 120 column capture would show the
single column layout instead. The `CELLS SEEN` zone in it is empty because a
preview run reads no cells catalog, and the catalog only fills as a running
instance records the cells it has seen.

[`demo.gif`](demo.gif) is a 27 second capture of one live session: the
dashboard, a band preset confirmed and verified by reading the router back, the
Signal and Align tabs, then `routwatch status --json`. It was recorded against a
local mock router that serves the same placeholder values as the fixtures
(`Test Net`, `00101`, `192.168.8.x`), at 1920x1080, and scaled to 1280x720 at
12 frames per second.

The frames are redrawn when a layout changes, from the commit that changed it,
and the sizes above are what the capture used, not a recommendation.
