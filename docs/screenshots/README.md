# Screenshots

Ten frames, one per tab, rendered from the tracked fixtures with
`routwatch preview --ansi` and converted to PNG, so every device name, MAC,
IMEI and WAN address in them is a placeholder. No frame was taken from a real
router.

| File | Tab | Rendered at |
|---|---|---|
| [`01-dashboard.png`](01-dashboard.png) | Dashboard (1): signal, traffic, clients, events | 120x34 |
| [`02-bands.png`](02-bands.png) | Bands (2): the tick grid, the serving link, the write log | 120x34 |
| [`more/03-traffic.png`](more/03-traffic.png) | Traffic (3) | 120x34 |
| [`more/04-network.png`](more/04-network.png) | Network (4) | 120x34 |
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
