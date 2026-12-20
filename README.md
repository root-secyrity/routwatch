<p align="center">
  <h1 align="center">routwatch</h1>
  <p align="center"><strong>Huawei LTE/5G CPE manager in the terminal.</strong></p>
  <p align="center">
    <a href="https://crates.io/crates/routwatch"><img src="https://img.shields.io/crates/v/routwatch" alt="crates.io"></a>
    <img src="https://img.shields.io/badge/platform-Linux-blue" alt="Platform">
    <img src="https://img.shields.io/badge/license-MIT-green" alt="License">
    <img src="https://img.shields.io/badge/rust-1.88%2B-orange" alt="Rust">
  </p>
</p>

routwatch is the fourth member of the `syswatch` / `netwatch` / `diskwatch`
family: same config file shape, same themes, same keys. It talks to a Huawei
CPE (tested on the H122-373, WEBUI 11.0.2.21) over its own HTTP API and gives
you signal, traffic, clients, bands, DNS and device state in one screen - plus
a headless mode for Waybar and scripts. Its Network tab measures this host's own
path (ICMP and TCP latency, speed runs with loaded latency) and lines those
measurements up against the router's radio readings.

![routwatch dashboard](docs/screenshots/01-dashboard.png)

Every screenshot is synthetic and taken in a real Kitty window: the radio tabs
replay the synthetic recording `fixtures/legacy-recording-v0.12.jsonl`, the other
tabs show the frame `routwatch preview --ansi` renders from
`fixtures/sample-snapshot*.json`, and the Network frames come from a synthetic
recording, so device names, MACs, WAN address, targets and identifiers are
placeholders. The frames are indexed in
[`docs/screenshots/README.md`](docs/screenshots/README.md).

## Radio Intelligence

Align, Signal and Bands read one radio history and one cell identity, so the three
tabs agree on what the router reported and when.

| Align | Signal |
|---|---|
| ![Align tab: the verdict beside its evidence, the SINR history and the cells seen](docs/screenshots/more/10-align.png) | ![Signal tab: four reading cards over one synchronized five-minute history](docs/screenshots/more/09-signal.png) |
| **Bands** | |
| ![Bands tab: serving carrier, band matrix, configuration and write safety](docs/screenshots/02-bands.png) | |

- **One radio engine.** A cell is keyed by carrier and PCI everywhere (the band
  stands in for a missing carrier), and each read carries its frame time.
- **Statistics with their evidence.** Per figure and per window (30 s up to one hour,
  once the history covers it): current, minimum, maximum, P10, median and P90, with the
  reads counted against the reads the refresh promises. They are computed once per
  read, never per frame.
- **Radio events.** One list records each cell, carrier or band change, missed-read gap,
  out-of-range read and confirmed Align direction, once.
- **A verdict that waits.** Align reads `NOT COMPARABLE YET` until each 15 s window holds
  two finite reads at least 1 s apart; a gap longer than 5 s breaks the hold time.
- **Replay.** A recording plays through all three tabs, counts its reads against the
  pace it was taken at, and lists the cells it played without touching the live cell
  catalog.
- **Write safety.** Every TUI write needs `--allow-write`, `u` on Bands reviews before it
  writes back, and `d` opens a read-only details overlay that owns every key but `q`.

Missing data stays missing: a value no UE can report enters no computation, and a
silence is drawn as a gap of its own length. Limits are in [`docs/limits.md`](docs/limits.md).

## Network workspace

The Network tab opens a workspace of six pages, moved with `Left` and `Right`.
`c` returns to the Classic Network view at any time.

| Page | What it shows |
|---|---|
| Overview | the CELL and LINK panels, the last recorded speed test, host connectivity and the radio age |
| Latency | one target's ICMP or TCP samples as a time series, with min, max, mean, P50, P95, P99, jitter and loss |
| Speed & Quality | the saved speed runs, their throughput, and idle, download and upload latency per phase |
| Topology | a five-node logical path (LAN, CPE, cell, operator, WAN) beside this host's own route |
| Correlation | RTT stacked over RSRP, SINR, RSRQ, RSSI, jitter or no-reply, on one time axis with one cursor |
| Diagnostics | the probes in flight, a multi-target run, cancellation and a local-time event log |

| Latency, Kitty RGBA | Latency, pinned sample |
|---|---|
| ![Network Latency page drawn as a Kitty RGBA line chart](docs/screenshots/more/04-network-latency.png) | ![Network Latency page with the cursor pinned on one sample](docs/screenshots/more/04-network-latency-pinned.png) |
| **Correlation** | **Speed & Quality** |
| ![Network Correlation page with synchronised RTT and radio lanes](docs/screenshots/more/04-network-correlation.png) | ![Network Speed & Quality page with phase latency](docs/screenshots/more/04-network-speed-quality.png) |

- **Measured from this host.** Probes run in their own engine, apart from the router
  poll: they open no router session, start only when you press `Enter`, and `x`
  cancels them. Each run has an id, a deadline and a bounded slot, so a late reply
  is dropped instead of drawn.
- **Missing stays missing.** A timeout, a refused port or an unrecorded value is
  drawn as a gap or named in words, never as zero, and a chart never bridges a gap.
- **Rendering.** Every page draws with ratatui text cells, and the charts use a
  thin Unicode line that keeps the terminal's own background
  (`app.network_glyphs = "enhanced"` adds slanted corners for fonts that have them).
  In Kitty, the Latency chart can be drawn as an anti-aliased RGBA line by setting
  `app.kitty_latency = true`, and `app.kitty_bars = true` draws transparent gaps
  between chart columns; both are off by default and nothing else needs them.
- **No new dependencies.** The workspace is built on the crates routwatch already
  used.

How each page is measured, what the engine bounds and what a recording keeps:
[`docs/network.md`](docs/network.md). The keys: [`docs/keys.md`](docs/keys.md#network).

## Operations tabs

Dashboard, Traffic, Clients, SMS and Device lay their panels out from what they
hold and the size of the terminal, so a larger window shows more rows and longer
history instead of wider empty boxes.

| Tab | What it shows |
|---|---|
| Dashboard | one head line, metric rows with min, p50, p95, max and their sample count over the measured time of the reads, devices, events, counters, throughput and the signal map with its history |
| Traffic | the router month, router total, session and local ledger as four named figures, the budget with its source, daily usage, gaps and the cycle's coverage |
| Clients | Wi-Fi and cable devices in one list with an inspector, `/` search, an `f` filter, presence per client read and the router's known, not connected hosts |
| SMS | the inbox list, senders, storage and a reader that grows with the window |
| Device | identity, connectivity, capabilities, freshness of each read and the read times of this session |

- **The budget names its source.** When the router month counter exists it is the
  figure compared with `budget_gb`, past a baseline taken mid-cycle too; the
  percentage is printed uncapped and the amount over the limit is printed with it.
- **Binary units.** Byte figures in the TUI and the `routwatch budget` text read
  `KiB`, `MiB`, `GiB` and `TiB` (powers of 1024); the `status` text, the JSON keys
  and the Waybar module keep their text.
- **Nothing invented.** No CPU, memory or temperature figure, no per-client traffic,
  and a value a recording does not keep reads `not recorded` in a replay.

Where each figure comes from and the layout trades: [`docs/limits.md`](docs/limits.md).
The keys: [`docs/keys.md`](docs/keys.md).

## Install

| Route | Command |
|---|---|
| Arch package, no build | `curl -LO https://github.com/root-secyrity/routwatch/releases/download/v0.13.0/routwatch-0.13.0-1-x86_64.pkg.tar.zst && sudo pacman -U routwatch-0.13.0-1-x86_64.pkg.tar.zst` |
| Static musl binary | [x86_64](https://github.com/root-secyrity/routwatch/releases/latest/download/routwatch-x86_64-linux-musl) or [aarch64](https://github.com/root-secyrity/routwatch/releases/latest/download/routwatch-aarch64-linux-musl) - links nothing, runs on Arch, Debian, Ubuntu, Fedora, Alpine, Raspberry Pi OS |
| Debian / Ubuntu package | `curl -LO https://github.com/root-secyrity/routwatch/releases/latest/download/routwatch-amd64.deb && sudo apt install ./routwatch-amd64.deb` (`routwatch-arm64.deb` on arm64) |
| Fedora package | `curl -LO https://github.com/root-secyrity/routwatch/releases/latest/download/routwatch-x86_64.rpm && sudo dnf install ./routwatch-x86_64.rpm` (`routwatch-aarch64.rpm` on arm64) |
| Any distro, from crates.io | `cargo install routwatch --locked` - builds into `~/.cargo/bin`, needs Rust 1.88+ |
| Any distro, from source | `git clone https://github.com/root-secyrity/routwatch.git && cd routwatch && sudo make install` |
| Windows 10/11, via WSL2 | no separate build: install the static binary inside WSL ([details](docs/platforms.md#windows)) |

The Arch package is unsigned, so download the file before handing it to `pacman`
(passing a URL makes it look for a `.sig` that does not exist).
[`docs/install.md`](docs/install.md) has the rest: the musl build script, the
completions, the MSRV 1.88 floor and the glibc notes.

## Run it

```sh
routwatch --generate-config    # ~/.config/routwatch/config.toml at 0600
$EDITOR ~/.config/routwatch/config.toml
routwatch
```

Then `?` for the keys and `,` for the settings overlay. Reads are free; writes
need `a` then `y` (see [Safety](#safety)).

It polls the router, because this firmware has no push channel, so the screen
can never be fresher than one read. How the reads are grouped, what is written
to the event log, how a key is drawn, how a session is closed and what each
measured tail was are all stated with their numbers in
[`docs/limits.md`](docs/limits.md).

## Does it work with my router?

| Router | WebUI / firmware | What was verified |
|---|---|---|
| Huawei H122-373 | 11.0.2.21 | every section, the bands and DNS write path with its read-back, the headless commands, the report export |
| any other Huawei CPE | - | **untested** |

An untested model is not a refusal: the read path probes every endpoint and names
the ones the firmware refuses, so a panel says what is missing instead of
guessing, and the write path prints both sides before it sends anything. If you run
it on another model, open a
[model report](https://github.com/root-secyrity/routwatch/issues/new?template=model_report.yml)
with `routwatch doctor --json`; it becomes a mock profile and a test, so your
router ends up covered by CI. Distributions and optional helpers are listed in
[`docs/platforms.md`](docs/platforms.md).

## Visual maps

Two maps of the codebase, in English and Arabic: one for the architecture, one
for a fetch cycle and the two verified writes it can carry (a band mask, an SMS
delete). Both are generated with Archify from the source at
commit `f237e380fbfee04e3c99b0118bd1f43a193c8a72`, and every claim drawn inside the HTML carries the source line it
came from. They predate the shared radio module of 0.13.0, so the radio history,
statistics and events are not drawn in them.

| Arabic | English |
|---|---|
| [![routwatch architecture map](docs/diagrams/routwatch-architecture.png)](docs/diagrams/routwatch-architecture.html) | [![routwatch architecture map](docs/diagrams/routwatch-architecture.en.png)](docs/diagrams/routwatch-architecture.en.html) |
| [![routwatch sequence map](docs/diagrams/routwatch-sequence.png)](docs/diagrams/routwatch-sequence.html) | [![routwatch sequence map](docs/diagrams/routwatch-sequence.en.png)](docs/diagrams/routwatch-sequence.en.html) |

The HTML files are interactive and open locally: download the file and open it in
a browser, with no server, no install and no account. [`docs/diagrams/`](docs/diagrams)
lists all eight files.

## Documentation

Everything longer than this page lives in [`docs/`](docs/README.md), one file per
question.

| If you want to | Read |
|---|---|
| install it, and write the config file | [`docs/install.md`](docs/install.md) |
| know whether your router or distribution is covered | [`docs/platforms.md`](docs/platforms.md) |
| look up a key while the TUI is open | [`docs/keys.md`](docs/keys.md) |
| measure latency from this host, or read the Network pages | [`docs/network.md`](docs/network.md) |
| change bands, or save a band combination | [`docs/bands.md`](docs/bands.md) |
| put it in Waybar, or script against `--json` | [`docs/headless.md`](docs/headless.md) |
| change the colours | [`docs/themes.md`](docs/themes.md) |
| know what does not work, and why | [`docs/limits.md`](docs/limits.md) |
| audit what the router exposes, and catch a change | [`docs/privacy.md`](docs/privacy.md) |
| know who wrote what | [`docs/credits.md`](docs/credits.md) · [`NOTICE`](NOTICE) |
| contribute, or read the promises a change must keep | [`CONTRIBUTING.md`](CONTRIBUTING.md) · [`docs/contracts.md`](docs/contracts.md) |

## Safety

- Reads are free; **writes are confirmed** and verified by reading the router back
  (`mask verified`), so a silent revert is visible.
- Band/DNS/Wi-Fi/restart changes need the in-TUI `y` confirmation, or
  `--allow-write` on the CLI. `--dry-run` prints the exact payload and sends nothing.
- Pressing `d` (or `m`) opens a confirmation panel that lists the indexes it will
  touch and warns that a deleted message cannot be recovered; `y` sends, `n` or
  `Esc` cancels without a POST.
- The TUI itself starts read-only: `routwatch --allow-write` is what opens the write
  keys (Bands `a` and `u`, DNS apply and reset, Device `b`, `W renew` and `f`/`F` Wi-Fi, SMS `d`
  and `m`). Without it those keys answer `writes are off: start with --allow-write` and send
  nothing, and the router thread refuses any write command on its own as well.

What a write costs on the link, and what was measured on a real device, are in
[`docs/bands.md`](docs/bands.md) and [`docs/limits.md`](docs/limits.md).

## Without the TUI

`routwatch status --waybar` feeds a status bar, and `snapshot`, `cells`,
`incidents`, `report`, `capabilities`, `config`, `bands advise`, `sms`,
`speedtest`, `budget`, `history` and `wifi` answer on stdout, most without a router
session. Every command with an example, and every flag, exit code and `--redact`
rule: [`docs/headless.md`](docs/headless.md).

## What it does not do

Each line is something a firmware or a terminal actually did, not a wish list.

- 5G per-field metrics can be empty on some firmware: the panel shows the bars
  and names the fields that arrived rather than inventing dBm.
  [`docs/limits.md`](docs/limits.md)
- No incident names a cause, and confidence is a count of agreeing rows, never a
  probability. [`docs/limits.md`](docs/limits.md)
- The cells catalog is a store: it never ranks cells and never compares
  throughput across them. [`docs/limits.md`](docs/limits.md)
- The speed test measures this host's path through the CPE, not the router's WAN
  link, and it spends data. [`docs/limits.md`](docs/limits.md)
- The Align tab is a reading, not a sweep: what a rotating antenna does to the
  average is unmeasured. [`docs/limits.md`](docs/limits.md)
- A killed process cannot close its router session, and this firmware holds ten
  at once. [`docs/limits.md`](docs/limits.md)
- ENDC on means the router reports EN-DC, not that an NR leg is up: with the `nr`
  fields empty the Network pages say `NR connection unknown`.
  [`docs/limits.md`](docs/limits.md#network-measurements)
- The Topology page is a logical drawing, not a traceroute, and the Correlation
  page shows what happened at the same time, never what caused it.
  [`docs/network.md`](docs/network.md)
- `routwatch record` keeps the router frames only, so its recordings replay the
  Network measurements as `Not recorded`; DNS cancellation stops the wait, not the
  system resolver. [`docs/limits.md`](docs/limits.md#network-measurements)

## Development

Run `python3 scripts/check-changes.py` from the repository root for checks selected
from your diff. The levels, test count and CI matrix are in
[`CONTRIBUTING.md`](CONTRIBUTING.md). `docs/contracts.md` lists the promises a
future change could quietly break, each with the test that fails when it is
broken; the table is machine-checked by `src/contracts.rs`.

## Credits and prior art

routwatch follows three MIT tools by
[Matt Hartley (matthart1983)](https://github.com/matthart1983) -
[netwatch](https://github.com/matthart1983/netwatch),
[syswatch](https://github.com/matthart1983/syswatch) and
[diskwatch](https://github.com/matthart1983/diskwatch) - for the config shape,
the theme palettes and the `doctor --json` schema. The feature set and the router
knowledge come from **HManagerPy 2.1.0**, written by RoOt-SeC. The full
attribution, including the reproduced MIT text, is in [`NOTICE`](NOTICE) and
[`docs/credits.md`](docs/credits.md).

## License

MIT - see [LICENSE](LICENSE) and [NOTICE](NOTICE).
