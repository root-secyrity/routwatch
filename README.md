<h1 align="center">routwatch</h1>

<p align="center"><strong>A Huawei LTE/5G CPE manager for the terminal.</strong><br>
Signal, bands, traffic, clients, SMS, DNS and device state from the router's own API,<br>
plus latency, speed and path measurements taken from the computer you run it on.</p>

<p align="center">
  <a href="https://github.com/root-secyrity/routwatch/actions/workflows/ci.yml"><img src="https://github.com/root-secyrity/routwatch/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI"></a>
  <a href="https://github.com/root-secyrity/routwatch/releases/latest"><img src="https://img.shields.io/github/v/release/root-secyrity/routwatch" alt="Latest release"></a>
  <a href="https://crates.io/crates/routwatch"><img src="https://img.shields.io/crates/v/routwatch" alt="crates.io"></a>
  <img src="https://img.shields.io/badge/MSRV-1.88-orange" alt="MSRV 1.88">
  <img src="https://img.shields.io/badge/platform-Linux-blue" alt="Platform: Linux">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-green" alt="License: MIT"></a>
</p>

<p align="center"><strong>English</strong> · <a href="README.ar.md">العربية</a></p>

<p align="center">
  <img src="docs/screenshots/demo.gif" alt="routwatch: dashboard, Network latency, topology, correlation, a live speed test with separate download and upload charts, then Signal, Align and Bands" width="100%">
</p>

<details>
<summary><strong>Contents</strong></summary>

- [Why routwatch](#why-routwatch)
- [The ten tabs](#the-ten-tabs)
- [Screenshots](#screenshots)
- [Network Evolution](#network-evolution)
- [Radio Intelligence](#radio-intelligence)
- [Install](#install)
- [Quick start](#quick-start)
- [Without the TUI](#without-the-tui)
- [Keys](#keys)
- [Rendering: Unicode, Kitty and ASCII](#rendering-unicode-kitty-and-ascii)
- [Privacy and write safety](#privacy-and-write-safety)
- [Compatibility and known limits](#compatibility-and-known-limits)
- [Architecture maps](#architecture-maps)
- [Documentation](#documentation)
- [Roadmap](#roadmap)
- [Contributing, credits and license](#contributing-credits-and-license)

</details>

## Why routwatch

- **One screen for the whole CPE.** Radio, carrier and band, throughput, clients, SMS,
  DNS and device health, read from the router's HTTP API and refreshed by tier.
- **Measurements from your side of the link.** ICMP and TCP latency, speed runs with
  latency per phase, host routes and a logical path, all taken from this computer and
  lined up in time with the router's radio readings.
- **Honest numbers.** A value the router did not send, a timeout or an unrecorded
  sample stays missing and is drawn as a gap or named in words, never as zero.
- **Guarded writes.** Reads are free. Every write (bands, DNS, Wi-Fi, SMS, restart)
  needs `--allow-write`, asks for confirmation and is verified by reading the router back.
- **Small and portable.** One static binary, no daemon, no account and no telemetry.
  Unicode by default, Kitty graphics when you ask for them, an ASCII graph style when you
  need it.

It belongs to the `syswatch` / `netwatch` / `diskwatch` family: the same config shape,
the same themes and the same keys.

## The ten tabs

| Key | Tab | What it shows |
|---|---|---|
| `1` | Dashboard | the head line, metric rows with min, p50, p95 and max over their sample count, devices, events, counters, throughput and the signal map with its history |
| `2` | Bands | the serving carrier, the band matrix, the observed band history, the current and proposed configuration and the write safety |
| `3` | Traffic | router month, router total, session and local ledger as named figures, the budget and its source, daily usage, gaps and the cycle's coverage |
| `4` | Network | six pages measured from this host: Overview, Latency, Speed & Quality, Topology, Correlation, Diagnostics |
| `5` | Clients | Wi-Fi and cable devices in one list with an inspector, search, filters, presence per read and the known hosts that are not connected |
| `6` | SMS | the inbox, senders, storage and a reader that grows with the window |
| `7` | Device | identity, connectivity, the capability of every endpoint, the freshness of each read and the read times of this session |
| `8` | DNS | whether a delay comes from DNS or from the network, measured only on `m`: the verdict, this host's servers, where the time goes, a chart per group, and the router's own DNS setting with presets and the guarded write row |
| `9` | Signal | four reading cards over one synchronized history, RF context, data integrity and radio events |
| `0` | Align | an antenna alignment verdict beside its evidence, the SINR history, stability, the serving cell and the cells seen |

Panels lay themselves out from what they hold and the size of the terminal: a larger
window shows more rows and a longer history instead of wider empty boxes.

## Screenshots

Every frame below is the real application drawn by Kitty at 160 columns by 45 rows,
running against a synthetic router in an isolated network lab. No real router, device
or address appears in any of them. How they were made:
[`docs/screenshots/README.md`](docs/screenshots/README.md).

| Dashboard | Network: Latency |
|---|---|
| ![Dashboard: metric rows, devices, counters, throughput and the signal map](docs/screenshots/standard/01-dashboard.png) | ![Network Latency: one target on its own scale, other targets as strips, the inspector and the reply distribution](docs/screenshots/standard/04-network-latency.png) |
| **Network: Speed & Quality** | **Network: Topology MAP** |
| ![Speed & Quality: separate download and upload charts, latency per phase and the saved tests](docs/screenshots/standard/04-network-speed-quality.png) | ![Topology MAP: host, interfaces, gateways, router, access and operator with an evidence tag on every link](docs/screenshots/standard/04-network-topology-map.png) |
| **Network: Correlation** | **Signal** |
| ![Correlation: a cell change selected, with RTT, SINR, jitter and RSRP lanes over the 60 s around it on one cursor](docs/screenshots/standard/04-network-correlation.png) | ![Signal: four reading cards over one synchronized history](docs/screenshots/standard/09-signal.png) |
| **Align** | **Traffic** |
| ![Align: the verdict and its evidence, the SINR history and the cells seen](docs/screenshots/standard/10-align.png) | ![Traffic: router month, ledger, budget and daily usage](docs/screenshots/standard/03-traffic.png) |

<details>
<summary><strong>More screenshots</strong>: every tab and Network page, the 200x55 layout, Kitty and ASCII renderers, overlays and a small terminal</summary>

| Bands | Clients |
|---|---|
| ![Bands](docs/screenshots/standard/02-bands.png) | ![Clients](docs/screenshots/standard/05-clients.png) |
| **SMS** | **Device** |
| ![SMS with a message open](docs/screenshots/standard/06-sms.png) | ![Device](docs/screenshots/standard/07-device.png) |
| **DNS** | **Network: Overview** |
| ![DNS](docs/screenshots/standard/08-dns.png) | ![Network Overview](docs/screenshots/standard/04-network-overview.png) |
| **Network: Latency, pinned sample** | **Network: Diagnostics** |
| ![Latency with the cursor pinned on one sample](docs/screenshots/standard/04-network-latency-pinned.png) | ![Diagnostics](docs/screenshots/standard/04-network-diagnostics.png) |
| **Network: Topology HOST** | **Network: Topology PATH** |
| ![Topology HOST](docs/screenshots/standard/04-network-topology-host.png) | ![Topology PATH](docs/screenshots/standard/04-network-topology-path.png) |
| **Kitty RGBA latency** (`kitty_latency = true`) | **ASCII graph style** (`--graph ascii`) |
| ![Latency drawn as a Kitty RGBA image](docs/screenshots/renderers/kitty-latency.png) | ![Latency in the ASCII graph style](docs/screenshots/renderers/ascii-latency.png) |
| **Detailed layout, 200x55** | **Compact terminal, 100x30** |
| ![Dashboard at 200x55](docs/screenshots/detailed/01-dashboard.png) | ![Dashboard at 100x30](docs/screenshots/compact/dashboard.png) |
| **Help screen** (`?`) | **Write review, writes off** |
| ![Help screen](docs/screenshots/states/help.png) | ![Bands write review without --allow-write](docs/screenshots/states/bands-write-review.png) |

The full index, with every file and the size it was captured at, is in
[`docs/screenshots/README.md`](docs/screenshots/README.md).

</details>

## Network Evolution

The Network tab measures **this host's own path through the CPE**. Probes run in their
own engine, apart from the router poll: they open no router session, start only when you
press `Enter`, and `x` cancels them.

| Page | What it answers |
|---|---|
| Overview | RTT, jitter, loss and the newest download and upload with their source, fifteen-minute trends, the radio and router state, the latest events |
| Latency | each target on its own scale over one time window, missed replies as marks under the line, statistics (P50, P95, P99, jitter, loss), a pinned-sample inspector and the reply distribution |
| Speed & Quality | a live speed test as separate **download** and **upload** charts, each on its own scale, latency per phase (idle, download, upload, recovery) and the saved tests |
| Topology | **MAP**: host, interfaces, gateways, router, access and operator with evidence tags; **HOST**: interfaces, routes, neighbours and rates from `/proc` and `/sys`; **PATH**: the logical path to the target and an optional `tracepath` |
| Correlation | events first, then RTT, SINR, throughput, jitter, RSRP and RSRQ around the selected event on one cursor, with the 60 s before and after |
| Diagnostics | targets, probe slots, interfaces and router API state, attempts by outcome, percentiles and the activity log |

- **Modes**: manual (60 attempts), periodic (one attempt every 300 s) or continuous (one a
  second until `x`); monitoring pauses for a speed test and never counts the pause as loss.
- **Evidence, not guesses**: every topology link says whether it was observed, reported by
  the router, measured, inferred or unverified, and Correlation shows what happened at the
  same time, never what caused it.
- **Recording**: `*` on Network Overview records the Network tab to a redacted `.rwr` file that `routwatch
  replay` plays back without probing.

Details: [`docs/network.md`](docs/network.md) · keys: [`docs/keys.md`](docs/keys.md#network-tab-4).

## Radio Intelligence

Bands, Signal and Align read **one radio history and one cell identity**, so the three tabs
agree on what the router reported and when.

- A cell is keyed by carrier and PCI everywhere, and each read carries its own frame time.
- Statistics per window (30 s up to one hour, once the history covers it): current,
  minimum, maximum, P10, median and P90, with the reads counted against the reads the
  refresh promises.
- One event list records each cell, carrier or band change, missed-read gap, out-of-range
  read and confirmed Align direction, once.
- Align says `NOT COMPARABLE YET` until each window holds enough evidence; `d` opens a
  read-only radio details overlay.

Details: [`docs/radio.md`](docs/radio.md) · [`docs/bands.md`](docs/bands.md).

## Install

| Route | Command |
|---|---|
| Arch package, no build | `curl -LO https://github.com/root-secyrity/routwatch/releases/download/v0.15.0/routwatch-0.15.0-1-x86_64.pkg.tar.zst && sudo pacman -U routwatch-0.15.0-1-x86_64.pkg.tar.zst` |
| Static musl binary | [x86_64](https://github.com/root-secyrity/routwatch/releases/latest/download/routwatch-x86_64-linux-musl) or [aarch64](https://github.com/root-secyrity/routwatch/releases/latest/download/routwatch-aarch64-linux-musl): links nothing, runs on Arch, Debian, Ubuntu, Fedora, Alpine, Raspberry Pi OS |
| Debian / Ubuntu package | `curl -LO https://github.com/root-secyrity/routwatch/releases/latest/download/routwatch-amd64.deb && sudo apt install ./routwatch-amd64.deb` (`routwatch-arm64.deb` on arm64) |
| Fedora package | `curl -LO https://github.com/root-secyrity/routwatch/releases/latest/download/routwatch-x86_64.rpm && sudo dnf install ./routwatch-x86_64.rpm` (`routwatch-aarch64.rpm` on arm64) |
| Any distro, from crates.io | `cargo install routwatch --locked` (needs Rust 1.88+) |
| Any distro, from source | `git clone https://github.com/root-secyrity/routwatch.git && cd routwatch && sudo make install` |
| Windows 10/11, via WSL2 | install the static binary inside WSL ([details](docs/platforms.md#windows)) |

The Arch package is unsigned, so download the file before handing it to `pacman`.
Attestations, checksums, completions and the build notes: [`docs/install.md`](docs/install.md).

## Quick start

```sh
routwatch --generate-config            # writes ~/.config/routwatch/config.toml at mode 0600
$EDITOR ~/.config/routwatch/config.toml
routwatch                              # read-only TUI
routwatch --allow-write                # the same TUI with the write keys enabled
```

Press `?` for what the page you are on answers and its keys, and `,` for the settings overlay. The
password can come from `--password-stdin`, `ROUTWATCH_PASSWORD`, `secret-tool` or the
config file. Every key of the config file: [`docs/configuration.md`](docs/configuration.md).

## Without the TUI

```sh
routwatch status --waybar              # a Waybar custom-module payload
routwatch snapshot --json --redact     # one sample as JSON, identities hidden
routwatch doctor --live --json         # reachability, login and endpoint capabilities
routwatch speedtest --allow-data       # a download and upload test from this host
routwatch record --interval 2          # sample the router into a .rwr recording
routwatch replay session.rwr           # play a recording in the TUI, no router needed
routwatch share --redact               # one document for a "support my model" issue
```

`bands`, `dns`, `sms`, `device`, `wifi`, `budget`, `history`, `cells`, `incidents`,
`report`, `capabilities`, `config` and `privacy` answer on stdout too, most of them
without a router session. Every command, flag, exit code and `--redact` rule:
[`docs/headless.md`](docs/headless.md). Recording and replay:
[`docs/recording.md`](docs/recording.md).

## Keys

| Key | Action |
|---|---|
| `1`-`9`, `0`, `Tab`, `Shift+Tab` | switch tab |
| `?` | help: this page, what each figure means, every key; `/` searches it |
| `:` | the section's commands with their values; `Enter` opens a choice, a whole list or a form |
| `,` or `S` | settings: theme, view, refresh, budget, report identity |
| `i` | event feed |
| `v` / `t` | cycle the view (full, gauges, lite, dense) / the colour theme |
| `r`, `[` / `]`, `P` | refresh now, refresh period, pause polling |
| `Left` `Right` | Network pages |
| `Enter`, `x`, `u`, `o`, `m`, `w` | Network Latency: start a probe, cancel, add a host, ICMP or TCP, mode, time window |
| `T`, `p` | Network Speed & Quality: speed test (asks first), ping a host |
| `z` | Topology: MAP, HOST, PATH |
| `d` | radio details on Bands, Signal and Align |
| `q` | quit |

The complete list for every tab: [`docs/keys.md`](docs/keys.md).

## Rendering: Unicode, Kitty and ASCII

| Renderer | How to get it | Where it applies |
|---|---|---|
| Unicode (default) | nothing to set | every terminal with a Unicode font: thin box-drawing lines, braille and block charts |
| Kitty RGBA | `kitty_latency = true` and `kitty_bars = true` under `[app]` | a local Kitty window only (no SSH, tmux or screen); anything else falls back to Unicode |
| ASCII graph style | `--graph ascii` or `graph_style = "ascii"` | the plotted data uses ASCII characters; borders stay Unicode |

The theme never paints a background, so a transparent terminal stays transparent. Nine
themes ship (`t` cycles them); [`docs/themes.md`](docs/themes.md) and
[`docs/charts.md`](docs/charts.md) have the details.

## Privacy and write safety

- **Read-only by default.** The TUI starts with every write key off; `--allow-write`
  enables them, and the router thread refuses a write on its own without it.
- **Confirm, then verify.** A write shows what it will send, waits for `y`, sends it, then
  reads the router back field by field, so a silent revert is visible. `--dry-run`
  prints the exact payload and sends nothing.
- **Redaction.** `--redact` hides the serial, IMEI, MACs, WAN address and client names in
  every command that prints router data. Interactive recordings are always redacted, and
  `e` reports are redacted unless you choose `full` in the settings.
- **Private files.** The config file must be mode 0600 before a router command runs;
  recordings, shares and reports are written 0600.
- **Nothing leaves the machine** except the requests to your own router and the probes
  and speed tests you start.

[`docs/privacy.md`](docs/privacy.md) covers the privacy audit, and
[`docs/contracts.md`](docs/contracts.md) lists every promise with the test that holds it.

## Compatibility and known limits

| Router | Firmware | What was verified |
|---|---|---|
| Huawei H122-373 | software 11.0.2.21 (WebUI 11.0.2.1) | every tab, the bands write path with its read-back, the refusal of a DNS write (this firmware hides the LAN DHCP DNS setting), the headless commands, the report export |
| any other Huawei CPE | - | **untested**: the read path probes every endpoint and names the ones a firmware refuses |

Runs on Linux (x86_64 and aarch64; static musl, `.deb`, `.rpm`, Arch) and inside WSL2.
If you run it on another model, a
[model report](https://github.com/root-secyrity/routwatch/issues/new?template=model_report.yml)
with `routwatch share --redact` turns your router into a mock profile and a test.

<details>
<summary><strong>Known limits</strong></summary>

- Some firmware sends empty 5G fields: the panel names what arrived instead of inventing
  dBm, and `ENDC on` means the router reports EN-DC, not that an NR leg is proven up.
- The router is polled; nothing can be fresher than one read, and a killed process cannot
  close its router session.
- The speed test measures this host's path through the CPE, not the router's WAN link,
  and it spends data.
- Topology is a logical drawing, not a traceroute; Correlation is timing, never cause.
- `routwatch record` keeps router frames only, so its recordings replay the Network pages
  as not recorded; the interactive `*` recording keeps them.
- Incidents never name a cause, and the cells catalog never ranks cells.

Each line, with what was measured and on which firmware:
[`docs/limits.md`](docs/limits.md). Fixes for common problems:
[`docs/troubleshooting.md`](docs/troubleshooting.md).

</details>

## Architecture maps

Five maps generated with Archify from the source, in English and Arabic. Each is an
interactive HTML file that opens offline, with a PNG preview.

| Map | English | Arabic |
|---|---|---|
| System architecture | [![System architecture](docs/diagrams/routwatch-system.en.png)](docs/diagrams/routwatch-system.en.html) | [![البنية العامة](docs/diagrams/routwatch-system.png)](docs/diagrams/routwatch-system.html) |
| Router communication | [![Router communication](docs/diagrams/routwatch-router-communication.en.png)](docs/diagrams/routwatch-router-communication.en.html) | [![الاتصال بالراوتر](docs/diagrams/routwatch-router-communication.png)](docs/diagrams/routwatch-router-communication.html) |
| Network measurement engine | [![Network measurement engine](docs/diagrams/routwatch-network-engine.en.png)](docs/diagrams/routwatch-network-engine.en.html) | [![محرك القياس](docs/diagrams/routwatch-network-engine.png)](docs/diagrams/routwatch-network-engine.html) |
| Rendering architecture | [![Rendering architecture](docs/diagrams/routwatch-rendering.en.png)](docs/diagrams/routwatch-rendering.en.html) | [![بنية الرسم](docs/diagrams/routwatch-rendering.png)](docs/diagrams/routwatch-rendering.html) |
| Recording and replay | [![Recording and replay](docs/diagrams/routwatch-recording-replay.en.png)](docs/diagrams/routwatch-recording-replay.en.html) | [![التسجيل والإعادة](docs/diagrams/routwatch-recording-replay.png)](docs/diagrams/routwatch-recording-replay.html) |

Which commit the maps describe: [`docs/diagrams/README.md`](docs/diagrams/README.md).
A written tour of the modules: [`docs/architecture.md`](docs/architecture.md).

## Documentation

| If you want to | Read |
|---|---|
| install it | [`docs/install.md`](docs/install.md) · [`docs/platforms.md`](docs/platforms.md) |
| configure it | [`docs/configuration.md`](docs/configuration.md) · [`docs/themes.md`](docs/themes.md) |
| look up a key | [`docs/keys.md`](docs/keys.md) |
| read the Network pages | [`docs/network.md`](docs/network.md) |
| understand the radio tabs, or change bands | [`docs/radio.md`](docs/radio.md) · [`docs/bands.md`](docs/bands.md) |
| record a session and replay it | [`docs/recording.md`](docs/recording.md) |
| know how charts and renderers work | [`docs/charts.md`](docs/charts.md) |
| script it, or put it in Waybar | [`docs/headless.md`](docs/headless.md) |
| audit what the router exposes | [`docs/privacy.md`](docs/privacy.md) |
| fix a problem | [`docs/troubleshooting.md`](docs/troubleshooting.md) · [`docs/limits.md`](docs/limits.md) |
| read the code | [`docs/architecture.md`](docs/architecture.md) · [`docs/contracts.md`](docs/contracts.md) |

The index of every document: [`docs/README.md`](docs/README.md).

## Roadmap

Phase V, DNS Intelligence, shipped in v0.15.0: the DNS tab and `dns --measure` time the
resolver this host uses and tell a slow resolver from a slow network.

Planned directions, with no date or version number promised:

- **Phase VI: Contextual Help & Interactive Reference**: help for each tab and Network
  page, searchable, with metric explanations and the steps of each page's main task,
  offline in the terminal. Explanatory drawings of the charts are deferred.
- **Phase VII: Mouse Interaction & Interactive Charts**: optional mouse support for tabs,
  rows, chart samples and topology nodes, with every action kept on the keyboard.

The full roadmap: [`ROADMAP.md`](ROADMAP.md). Every release: [`CHANGELOG.md`](CHANGELOG.md).

## Contributing, credits and license

Run `python3 scripts/check-changes.py` from the repository root for the checks your diff
needs; the levels, the test counts and the CI matrix are in
[`CONTRIBUTING.md`](CONTRIBUTING.md), and [`docs/contracts.md`](docs/contracts.md) lists
the promises a change must keep, machine-checked by `src/contracts.rs`.

routwatch follows three MIT tools by
[Matt Hartley (matthart1983)](https://github.com/matthart1983):
[netwatch](https://github.com/matthart1983/netwatch),
[syswatch](https://github.com/matthart1983/syswatch) and
[diskwatch](https://github.com/matthart1983/diskwatch), for the config shape, the theme
palettes and the `doctor --json` schema. The feature set and the router knowledge come from
**HManagerPy 2.1.0**, written by RoOt-SeC. The full attribution is in [`NOTICE`](NOTICE)
and [`docs/credits.md`](docs/credits.md).

MIT: see [LICENSE](LICENSE) and [NOTICE](NOTICE).
