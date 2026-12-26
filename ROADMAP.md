# Roadmap

This file answers: what routwatch already does, and which directions come after it. The
planned phases carry no date and no version number; they are directions, not promises.

[English](ROADMAP.md) · [العربية](README.ar.md#خارطة-الطريق)

## Delivered

| Release | Theme | What it brought |
|---|---|---|
| v0.12.0 | Network Intelligence | a host-side measurement engine (ICMP and TCP probes, speed runs with loaded latency) and the six-page Network workspace, lined up against the router's radio readings |
| v0.13.0 | Radio Intelligence Foundation | one radio history and one cell identity shared by Bands, Signal and Align; statistics per window, radio events, the read-only details overlay |
| v0.14.0 | Operations and Network Evolution | adaptive Dashboard, Traffic, Clients, SMS and Device tabs ([#136](https://github.com/root-secyrity/routwatch/pull/136)); one chart engine, router polling by tier and data integrity, so a missing value is never drawn as zero ([#137](https://github.com/root-secyrity/routwatch/pull/137)); the complete Network workspace with Overview, Latency, Speed & Quality, Topology MAP, HOST and PATH, Correlation and Diagnostics, manual, periodic and continuous probe modes and an interactive redacted recording ([#138](https://github.com/root-secyrity/routwatch/pull/138)) |
| v0.15.0 | DNS Intelligence | the DNS tab and `dns --measure`: the resolver this host uses, timed for a repeated name and for new names, the same lookup sent to the router, and a verdict beside a Latency reading from outside the local network that says whether a delay is in DNS or in the network ([#144](https://github.com/root-secyrity/routwatch/pull/144)); DNS writes that send their `DnsStatus` flag ([#141](https://github.com/root-secyrity/routwatch/pull/141)); a clean exit when the terminal closes ([#143](https://github.com/root-secyrity/routwatch/pull/143), [#145](https://github.com/root-secyrity/routwatch/pull/145)) |

The full history of every release is in [`CHANGELOG.md`](CHANGELOG.md).

## Planned directions

No date and no release number is attached to any of these. Each one starts with a
read-only study, and its scope is fixed before the first line of code.

### Phase VI: Contextual Help & Interactive Reference

A help system that belongs to the screen you are on, instead of one global key list:

- help for every tab, and for every Network sub-page, opened with `?`;
- a searchable reference of keys, metrics and states;
- explanations of each metric (what it measures, its unit, what a missing value means);
- worked examples: the steps of each page's main task;
- terminal-native and fully offline.

Small explanatory drawings of the charts are deferred: they are not part of this phase.

### Phase VII: Mouse Interaction & Interactive Charts

Optional mouse support that never replaces the keyboard:

- clicking tabs and Network sub-pages;
- scrolling and selecting rows;
- inspecting chart samples by pointing at them;
- navigating Topology nodes, with contextual hints;
- every action keeps its keyboard equivalent, and the mouse stays off unless enabled.

## Principles that do not change

- Reads are free; every write is confirmed and verified by reading the router back.
- A value that was not measured stays missing: no chart draws a gap as zero.
- Unicode is the default renderer, Kitty RGBA is opt-in, and the ASCII graph style keeps
  working.
- No real device data in the repository, the screenshots or the recordings.
- Small footprint: no runtime service, no new dependency without a reason, MSRV 1.88.

Back: [README](README.md) · [all docs](docs/README.md)
