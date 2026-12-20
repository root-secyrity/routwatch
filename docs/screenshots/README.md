# Screenshots

Every frame is a capture of the released binary drawn by Kitty in a headless
compositor, started with no user configuration, an 11 point font and a 9x20
pixel cell, so a frame of 120 columns is 1080 pixels wide. Every input is
synthetic, so every device name, MAC, IMEI and WAN address in them is a
placeholder. No frame was taken from a real router.

- **Align, Signal and Bands** come from the real TUI replaying
  `fixtures/legacy-recording-v0.12.jsonl`, so the cells seen, the radio events
  and the band history are filled.
- **Dashboard, Traffic, Clients, SMS, Device and DNS** show the frame
  `routwatch preview --ansi` renders from the tracked fixtures.
- **Network**: the Speed & Quality page from a local mock router serving the
  same placeholders with a speed history built from
  `fixtures/speed-history-sample.jsonl` plus one invented phase-aware run, and
  the other pages from a generated recording whose probe targets are
  `demo.test` names.

No probe, speed test or router read went over a real network, and no PNG
carries a metadata chunk.

| File | Tab | Size (columns x rows) |
|---|---|---|
| [`01-dashboard.png`](01-dashboard.png) | Dashboard (1): signal, traffic, clients, events | 120x40 |
| [`02-bands.png`](02-bands.png) | Bands (2): the serving carrier, the band matrix, the observed band history, the configuration and the write safety | 120x40 |
| [`more/03-traffic.png`](more/03-traffic.png) | Traffic (3) | 120x40 |
| [`more/04-network.png`](more/04-network.png) | Network (4), Overview page: CELL, LINK, the last recorded speed test, host connectivity | 120x34 |
| [`more/04-network-latency.png`](more/04-network-latency.png) | Network, Latency page drawn as a Kitty RGBA image (`app.kitty_latency = true`) | 120x40 |
| [`more/04-network-latency-pinned.png`](more/04-network-latency-pinned.png) | Network, Latency page with the cursor pinned on one sample | 120x40 |
| [`more/04-network-latency-unicode.png`](more/04-network-latency-unicode.png) | Network, Latency page with the Unicode line (the default; captured before the thin line) | 120x40 |
| [`more/04-network-speed-quality.png`](more/04-network-speed-quality.png) | Network, Speed & Quality page: saved runs, throughput, latency per phase | 120x40 |
| [`more/04-network-topology.png`](more/04-network-topology.png) | Network, Topology page: the logical path and this host's route | 120x40 |
| [`more/04-network-correlation.png`](more/04-network-correlation.png) | Network, Correlation page: RTT over the radio lanes, one cursor, the event strip | 120x40 |
| [`more/04-network-diagnostics.png`](more/04-network-diagnostics.png) | Network, Diagnostics page: operations and the event log | 120x40 |
| [`more/04-network-classic.png`](more/04-network-classic.png) | Network, Classic view (`c`) | 120x40 |
| [`more/05-clients.png`](more/05-clients.png) | Clients (5) | 120x40 |
| [`more/06-sms.png`](more/06-sms.png) | SMS (6) | 120x40 |
| [`more/07-device.png`](more/07-device.png) | Device (7), with its event log | 120x40 |
| [`more/08-dns.png`](more/08-dns.png) | DNS (8) | 120x40 |
| [`more/09-signal.png`](more/09-signal.png) | Signal (9): the four readings, the synchronized RF history, the RF context, the data integrity, the radio events | 120x40 |
| [`more/10-align.png`](more/10-align.png) | Align (0): the verdict and its evidence, the readings, the SINR history, stability, the serving cell, the cells seen | 120x40 |

The three radio frames are a replay paused partway through the recording, so
the header reads `Replay` and `offline`: nothing in them came from a live router.

[`demo.gif`](demo.gif) is a 27 second capture of one live session: the
dashboard, a band preset confirmed and verified by reading the router back, the
Signal and Align tabs, then `routwatch status --json`. It was recorded against a
local mock router that serves the same placeholder values as the fixtures
(`Test Net`, `00101`, `192.168.8.x`), at 1920x1080, and scaled to 1280x720 at
12 frames per second. It predates the 0.13.0 radio pages, so its Bands, Signal
and Align frames show the earlier layouts; the PNG frames above are current.

The frames are redrawn when a layout changes, from the commit that changed it,
and the sizes above are what the capture used, not a recommendation.