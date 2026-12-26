# routwatch documentation

`README.md` in the repository root is the short version: what routwatch is, one
install command, and the limits that matter before you start. Everything longer
lives here, one file per question, so you can read only the part you need.

## Start here

| If you want to | Read |
|---|---|
| install it, and write the config file | [`install.md`](install.md) |
| look up a config key, its default, or an environment variable | [`configuration.md`](configuration.md) |
| know whether your router or distribution is covered | [`platforms.md`](platforms.md) |
| find out why a command failed, or where the files are | [`troubleshooting.md`](troubleshooting.md) |

## Using routwatch

| If you want to | Read |
|---|---|
| look up a key while the TUI is open | [`keys.md`](keys.md) |
| know what a figure or a state on screen means | `?` in the TUI, then **Metrics** ([`keys.md`](keys.md#help)) |
| change bands, or save a band combination | [`bands.md`](bands.md) |
| put it in Waybar, or script against `--json` | [`headless.md`](headless.md) |
| record a session and play it back | [`recording.md`](recording.md) |
| change the colours | [`themes.md`](themes.md) |
| audit what the router exposes, and catch a change | [`privacy.md`](privacy.md) |

## Network and radio

| If you want to | Read |
|---|---|
| measure latency from this host, or read the Network pages and the Topology map | [`network.md`](network.md) |
| read the Bands, Signal and Align tabs, the radio history and `d` | [`radio.md`](radio.md) |
| know how a chart is drawn, and when Kitty draws an image | [`charts.md`](charts.md) |

## Reference

| If you want to | Read |
|---|---|
| know what does not work, and why | [`limits.md`](limits.md) |
| read the promises a change must keep, each with the test that fails when one breaks (machine-checked by `src/contracts.rs`) | [`contracts.md`](contracts.md) |
| find the module that does something, and the data path | [`architecture.md`](architecture.md) |

## Project

| Path | What it is |
|---|---|
| [`../CONTRIBUTING.md`](../CONTRIBUTING.md) | how to contribute, and the checks a change passes |
| [`credits.md`](credits.md) | whose work this is built on, and what exactly was reused |
| [`../NOTICE`](../NOTICE) | Third-party attribution and the reproduced MIT text, including HManagerPy, the Electron application routwatch replaces. |
| [`../CHANGELOG.md`](../CHANGELOG.md) | what changed in each release |
| [`../ROADMAP.md`](../ROADMAP.md) | what is planned next, with no date promised |
| [`diagrams/`](diagrams) | Five architecture maps (system, router communication, network engine, rendering, recording and replay) in English and Arabic, as interactive HTML plus PNG stills, generated from the source at a named commit. [`diagrams/README.md`](diagrams/README.md) says which map is which and which commit its evidence lines were taken from. |
| [`screenshots/`](screenshots) | Every tab and every Network page at 160x45 and 200x55, the Kitty and ASCII renderers, overlays, a compact terminal and the demo GIF, captured in Kitty from the real binary against a synthetic router in an isolated network lab, so every name, MAC, IMEI, target and address in them is a placeholder. [`screenshots/README.md`](screenshots/README.md) says which frame is which and how it was made. |

## Conventions in this folder

Each file starts by naming the question it answers, states what was measured
versus what is assumed, and links back to the README. No real device data
appears anywhere here: the fixtures are synthetic on purpose, and the
screenshots come from a synthetic router in an isolated network lab.

Back: [README](../README.md)
