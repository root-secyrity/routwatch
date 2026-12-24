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

The full history of every release is in [`CHANGELOG.md`](CHANGELOG.md).

## Planned directions

No date and no release number is attached to any of these. Each one starts with a
read-only study, and its scope is fixed before the first line of code.

### Phase V: DNS Intelligence

Today routwatch reads the DNS servers the router advertises, compares them with the
ones the live link reports in the privacy audit, and changes them through a guarded,
verified write on firmware that exposes the setting. It does not measure DNS itself.
This phase answers one question: is the delay in DNS or in the network?

- the resolvers this host is configured with, IPv4 and IPv6;
- how long the resolver in use takes, for a repeated name and for new names, which
  separates the local part from what lies beyond the resolver;
- the same lookup sent to the router, where the router is not the resolver in use;
- a verdict beside the network latency, given only from a target outside the local network.

Changing DNS through APN profiles, comparing public providers, DoH and DoT are out of
scope. A resolver such as pfSense or Pi-hole is measured from outside, never logged in to.

Constraints carried into the phase: no new dependency without a decision, no measurement
started on its own, no external resolver contacted by tests, query names synthetic or
chosen by the user, only the last run kept, in memory, and redaction covering every new
field.

### Phase VI: Contextual Help & Interactive Reference

A help system that belongs to the screen you are on, instead of one global key list:

- help for every tab, and for every Network sub-page, opened with `?`;
- a searchable reference of keys, metrics and states;
- explanations of each metric (what it measures, its unit, what a missing value means);
- worked examples and small explanatory drawings of the charts;
- terminal-native and fully offline.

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
