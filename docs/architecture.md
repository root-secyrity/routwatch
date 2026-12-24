# Architecture

This file answers: which module does what, and which path does a router reading take
from the firmware to a cell on the screen?

It is a map for a reader who is about to change the code. The promises a change must
keep are in [contracts.md](contracts.md), the measured behaviour in
[limits.md](limits.md), and the contributor workflow in
[`../CONTRIBUTING.md`](../CONTRIBUTING.md).

## Diagrams

Each map exists in English (`.en.html`, `.en.png`) and Arabic (`.html`, `.png`); the
HTML is interactive and the PNG is a still. [`diagrams/README.md`](diagrams/README.md)
names the commit each map was drawn from.

| Map | English | Arabic |
|---|---|---|
| the whole system | [HTML](diagrams/routwatch-system.en.html) · [PNG](diagrams/routwatch-system.en.png) | [HTML](diagrams/routwatch-system.html) · [PNG](diagrams/routwatch-system.png) |
| talking to the router | [HTML](diagrams/routwatch-router-communication.en.html) · [PNG](diagrams/routwatch-router-communication.en.png) | [HTML](diagrams/routwatch-router-communication.html) · [PNG](diagrams/routwatch-router-communication.png) |
| the host-side network engine | [HTML](diagrams/routwatch-network-engine.en.html) · [PNG](diagrams/routwatch-network-engine.en.png) | [HTML](diagrams/routwatch-network-engine.html) · [PNG](diagrams/routwatch-network-engine.png) |
| rendering a frame | [HTML](diagrams/routwatch-rendering.en.html) · [PNG](diagrams/routwatch-rendering.en.png) | [HTML](diagrams/routwatch-rendering.html) · [PNG](diagrams/routwatch-rendering.png) |
| recording and replay | [HTML](diagrams/routwatch-recording-replay.en.html) · [PNG](diagrams/routwatch-recording-replay.en.png) | [HTML](diagrams/routwatch-recording-replay.html) · [PNG](diagrams/routwatch-recording-replay.png) |

## The data path

```text
Huawei CPE (HTTP API, XML)
   │  router::client   one session: CSRF token, cookies, login, logout on drop
   │  router::parse    XML -> typed fields (xml, model)
   ▼
worker (the router thread)   reads in tiers, one queue, writes gated
   │  Ev::Snapshot, Ev::Session, Ev::Write, Ev::Extras, ...   (channel)
   ▼
main loop (UI thread)        drains events without blocking, handles keys
   │  App::on_snapshot       radio history, usage ledger, logs, cells
   ▼
app::App (state, no I/O)  ──  network::view (host measurements, separate threads)
   │
   ▼
ui (ratatui)   header, tab bar, tab body, status line, overlays
   └─ ui::chart / ui::plot glyphs, ui::kitty images in a local Kitty
```

- **One router session.** `worker` owns the only `HuaweiClient`. It reads in three
  tiers: radio (signal, status, traffic) on the refresh period, clients
  (`wlan/host-list`, `lan/HostInfo`) every 30 s, and the static documents every 60 s.
  A lost session backs off 2, 5, 10 and 20 s before it signs in again. A write command
  is refused there too when the session was not started with `--allow-write`.
- **A non-blocking UI.** The main loop reads the worker's channel with `try_recv`, so a
  slow router never holds a key; the numbers are in [limits.md](limits.md).
- **Host measurements stay apart.** `network` runs `ping`, TCP connects and `tracepath`
  from this host in threads of their own, never through the router session; the two
  sources meet only on screen and in the correlation. See [network.md](network.md).
- **The same library for every surface.** The headless commands (`snapshot`, `status`,
  `doctor`, ...) and `preview` build the same `Snapshot` and `App` the TUI draws, so a
  render test can draw a frame from a fixture.

## Module map

| Area | Modules | Role |
|---|---|---|
| entry | `main` | command line, config loading, the TUI and replay loops, key handling |
| router | `router::client`, `router::endpoints`, `router::parse`, `router::bands`, `xml`, `error` | the HTTP client, the endpoint map and capability probe, parsing, band masks, firmware error codes |
| state | `app`, `model`, `config`, `theme` | the TUI state and its transitions, the snapshot types, the config file, the palettes |
| router thread | `worker`, `write`, `preflight`, `watch` | tiered reads, the write path verified by read-back, both sides of a pending write, the watch after a band write |
| host network | `network::engine`, `probe`, `host`, `dns`, `stats`, `store`, `view`, `topology`, `radio`, `speed` | probe jobs and bounded processes, procfs and sysfs tables, the DNS servers of this host, a run that times one and its verdict, latency statistics, bounded histories, the Network view state, the logical topology, the shared radio history and events, speed-test phases |
| analysis | `radio`, `align`, `compare`, `advisor`, `antenna`, `incidents` | quality classes and radio events, the Align engine, cell comparison, band advice, the antenna judgement, incident windows |
| records on disk | `usage`, `signal_history`, `events`, `cells`, `history`, `record`, `report`, `capabilities`, `config_snapshot`, `privacy_drift`, `output` | the usage ledger, the minute signal log, the observation log, the cells catalog, saved speed runs, recordings, reports, the capability matrix, config fingerprints, the privacy baseline, private file creation |
| headless | `headless`, `privacy`, `scrub`, `share`, `scan`, `speedtest`, `client_detail`, `completion` | the one-shot commands and their JSON, redaction, the band scan, the speed test, shell completion |
| drawing | `ui` (`mod`, `tabs`, `dash`, `adapt`, `tiles`, `usage_view`, `hosts_view`, `inbox_view`, `device_view`, `dns_view`, `network`, `topology`, `help`, `widgets`) | frame composition and every tab body |
| plotting | `ui::chart`, `ui::plot`, `ui::kitty` | see [charts.md](charts.md) |
| tests only | `mock_cpe`, `contracts`, `test_env` | a fake CPE inside the test binary, the check that keeps `contracts.md` honest, data-directory isolation |

Where each of the records on disk lives is listed in
[troubleshooting.md](troubleshooting.md#where-routwatch-keeps-its-files).

Back: [README](../README.md) · [all docs](README.md)
