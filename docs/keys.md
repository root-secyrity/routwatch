# Keys

This file answers: what does each key do, and where does it work?

Letters are matched case-free (`v` and `V` are the same key) except where the
table names `Shift`. Every section prints the keys that work there in the status
bar, and `?` opens the same list inside the tool; this file is the long form.
The list is kept by hand. The tests that read it
(`the_help_lists_the_speed_key`, `the_renew_row_is_in_the_help_and_the_device_hint`
and the grouping tests named in `src/ui/help.rs`) check single rows and the
grouping, and the retired-key test in `src/main.rs` forbids the rows of a key the
handler no longer answers to, so a key added without a row here fails nothing.

## Getting around

| Key | Where | Action |
|---|---|---|
| `0`–`9` / `Tab` / `Shift+Tab` | everywhere | jump to a section (the tenth answers to `0`, the Align tab) · next · previous (from any view) |
| `j` `k` / `↑` `↓` | everywhere | move the selection: messages on SMS, bands on Bands, presets on DNS, the client row on the dashboard, clients elsewhere |
| `v` / `V` | everywhere | cycle view: full → gauges → lite → dense |
| `l` / `L` | everywhere | toggle lite, returning to the view you came from |
| `r` | everywhere | refresh now (`Shift+r` reads the extras on SMS/Device) |
| `[` / `]` | everywhere | refresh period ∓0.5 s, applied at once |
| `p` | everywhere except SMS | ping a host from this machine, not through the router |
| `P` | everywhere | pause / resume polling (capital P, from any section) |
| `q` / `Ctrl+C` | everywhere | quit; during a write both are refused, and `Ctrl+C` says "a write is in progress; wait for it to settle" |

## Overlays

| Key | Where | Action |
|---|---|---|
| `S` or `,` | everywhere; on Bands only `,` | settings: theme, view, refresh, budget and report identity (the graph style is shown there and set in the config); `w` saves, `Esc` closes |
| `-` / `+` | settings | traffic budget in 10 GiB steps |
| `t` `v` `[` `]` | settings | theme · view · refresh period, the same keys as outside; `Esc` or `S` closes |
| `i` | settings | report identity: `redacted` (the default) or `full`, what the next `e` report carries |
| `?` | everywhere | this help, grouped by section; a long description wraps onto the next line, and `j` `k` or `PageUp` / `PageDown` scroll it when the list is taller than the screen |
| `i` | everywhere | event feed: `j`/`k` read back, `Enter` opens the selected entry in full, `space` pauses, `Esc` or `i` closes (the detail box first, then the feed) |
| `d` | Align, Signal, Bands (full view) | radio details, read only, offered only when no prompt, review or staged SMS plan is open: the panels the tab leaves out at this size, the statistics of every window, this session's radio events, the samples by quality and where each field comes from; `j` `k` scroll, `d` or `Esc` closes. On Traffic, DNS and SMS `d` keeps its own meaning |
| `Esc` | everywhere | close whatever is open: help, settings, event feed, band confirm, open message |

While the radio details are open they own every key but `q`, so nothing typed there reaches
the router (`Tab` and the digits still change section, which closes the overlay). While the event feed is open it owns `j` `k` `space` `Enter` `Esc`, and while the help is
open it owns `j` `k` `PageUp` `PageDown`, so those keys stop moving the list
underneath until you close it. `?` opens the help on the keys of the section in view,
in the same order as the tab bar (Signal adds no section keys: `v`, `d` and `e` in its hint
are the global view, details and report keys, so `?` opens on the global keys); a section near the end opens with the rows above it filling the window,
and the first `k` moves from there. A section heading in
the help is drawn as a filled band rather than coloured text, because a terminal
theme can give the heading colour and the key colour the same value. On Clients and
on the dashboard's client table `s` sorts, so `Shift+S` (or `,`) is the way into settings
there. On Bands `s` and `Shift+S` both save the ticked merge, so `,` is the way in.

## Section keys

| Key | Where | Action |
|---|---|---|
| `h` | Align | strip scale: the window's own two reads, or the whole SINR range |
| `space` | Bands | tick a band (in the event feed, the same key pauses) |
| `a` then `y` | Bands | apply the ticked merge · `y` confirms, `n` or `Esc` cancels |
| `u` then `y` | Bands | put the mask the last apply replaced back in the tick list and open a review of the revert; `y` writes it back, `n` or `Esc` sends nothing and keeps the undo point (says so when there is nothing to undo) |
| `n` `s` `x` | Bands | next merge preset · save the ticked merge · delete it |
| `m` `o` | Bands | network mode · NR option |
| `j` `k` | SMS | move the cursor over the inbox rows; it wraps at both ends |
| `Enter` / `o` | SMS | open the message under the cursor in the reader below; `Esc` closes it, and opening never marks it read |
| `PageDown` / `PageUp` | SMS | scroll the open message by eight lines |
| `space` | SMS | mark or unmark the row under the cursor |
| `a` | SMS | mark every row on the page; pressing it again clears them |
| `n` / `p` | SMS | next / previous page of twenty; the title shows `21-40 of 45` |
| `d` then `y` | SMS | delete the marked rows (or the one under the cursor); `y` confirms, `n` or `Esc` cancels |
| `m` then `y` | SMS | mark the open message read on the device; this key only, never the open itself |
| `d` `z` | Traffic / DNS | type DNS servers · back to DHCP (`Shift+d` also resets) |
| `b` | Traffic | reset the budget baseline (asks first; the day table and the router counters stay) |
| `m` `x` | DNS | time the DNS server of this host (about 30 queries, sent only by this key) · stop the run and keep the last result; leaving the tab does not stop it, and it never overlaps a speed test |
| `n` | DNS | type the domain name the measurement asks for, for this session |
| `j` `k` `Enter` / `a` | DNS | choose a preset · apply it (then `y`); a router that hides its DNS setting has no preset list: the status line leaves these keys out, and pressing one says so |
| `t` | everywhere | next colour theme (nine: eight palettes plus `auto`, which follows your desktop) |
| `T` | Network | speed test through this host (asks first; spends data, and the run is saved locally) |
| `s` `c` | Clients | sort by name/ip/band/time · copy the MAC (Wi-Fi and LAN rows alike) |
| `/` `f` `Esc` | Clients | search name, IP or MAC (case-insensitive substring, no Unicode normalisation) · show all, Wi-Fi, LAN, 5G or 2.4G rows · clear the search and the filter |
| `j` `k` `Enter` | Dashboard | move the row under the cursor in the clients table · open that client in the Clients section |
| `s` `f` | Dashboard | sort the same table (the order is named in the notice) · narrow it to 5G, 2.4G or all |
| `e` | SMS / Device | read the extras: inbox, SIM, data switch |
| `e` | every other section | write a Markdown report to `~/.local/share/routwatch/reports/` |
| `x` `b` | Device | dump every endpoint to JSON · restart the router (type `REBOOT`) |
| `Shift+W` | Device | renew the WAN address: the confirm names the address now, then `y`; the connection drops for a few seconds and the ISP may keep the lease |
| `f` `Shift+F` | Device | switch the first / second Wi-Fi radio on or off, then `y`; the radio list is read back to verify (`press R` first if the radios were not read) |
| `i` | settings overlay | switch the report between `redacted` (default) and `full` |

The event feed is a window over the session log (up to 200 lines, newest at the
top) and its selection is counted from the newest, so a line arriving while you
read cannot slide the text out from under you; moving pauses the feed, because
following would undo your scroll on the next poll. A message wider than the box
wraps there instead of ending at the border, and `Enter` opens the selected entry
in a box of its own that prints the level, the age and the whole text. The header names the session
state (`● live`, `● recovering #3 8s`, `● disconnected`), `paused`, the age of
the last sample (`stale 45s`) and, while a scan runs, the endpoint being read
(`✓ plmn 3/10`); on a narrow terminal the state is the last thing dropped.

The write keys (`a` and `u` on Bands, `d`, `z`, `Shift+d`, `Enter` and `a` on Traffic/DNS,
`b`, `Shift+W`, `f` and `Shift+F` on Device, `d` and `m` on SMS) are the only ones that change
the router; `b` on Traffic only moves the local budget baseline, which is why it asks for a `y`
but dials nothing. All of them stay off unless the TUI is started with `--allow-write`;
without it nothing is sent. `f`, `Shift+F` and `Shift+W` on Device and `d` and `m` on SMS answer
`writes are off: start with --allow-write` at the key, and `u` on Bands gives the tick list back
with the same words. The others still open their prompt, so the review can be read, and the `y`
(or the typed confirmation for `b` on Device) closes it with that answer. The
router thread holds the same rule on its own, so a write command that reaches it from a
session without the flag is refused there too. The three
rules that guard them are in the README's Safety list; what can go wrong during a
write is in [limits.md](limits.md).

## Network

The Network section (`4`) opens on its sub-pages, and its keys answer in the full view. What
each page shows and how a probe runs is in [network.md](network.md).

| Key | Where | Action |
|---|---|---|
| `Left` `Right` | Network | previous / next sub-page: Overview, Latency, Speed & Quality, Topology, Correlation, Diagnostics (leaves Classic) |
| `c` | Network | toggle Classic, the single-page layout |
| `Enter` | Overview, Latency, Correlation, Diagnostics | start a probe run on the selected target (not during a speed test, not in a replay; a preview says it never measures) |
| `x` | Network | cancel the running probe runs; with nothing running, Latency and Diagnostics say so |
| `z` | Network Topology | switch MAP, HOST and PATH |
| `Up` `Down` / `k` `j` | Network Topology | select a node (MAP) or an interface (HOST) |
| `<` `>` | Network Topology MAP | select the nearest node in the previous / next layer |
| `Enter` | Network Topology MAP · HOST | open or close the inspector of the selected node · the exact byte counters of the selected interface |
| `Space` | Network Topology MAP | open or close a group (in a replay Space still pauses) |
| `Backspace` | Network Topology MAP | select the parent node |
| `r` | Network Topology HOST | read this host's interfaces, routes and neighbours again (no router request) |
| `b` | Network Topology | evidence legend |
| `g` · `x` | Network Topology PATH | run `tracepath` once to the selected target · cancel it |
| `<` `>` | Network Topology PATH | select the previous / next path segment |
| `n` | Network Topology PATH | next destination |
| `f` | Network Latency | scale to the largest reply instead of the robust range, and back |
| `m` | Network Latency | mode of the next Enter: manual (60 attempts, 1 s), periodic (one attempt every 300 s, up to 288), continuous (one a second until `x`, at most 2 streams); monitoring keeps two probe slots free and pauses for a speed test |
| `*` | Network | start or stop an interactive recording (`tui-<time>.rwr`, 0600, in the recordings directory); the header shows REC; never in a replay or preview |
| `n` | Latency, Correlation, Diagnostics | next target with the same protocol |
| `o` | Latency, Correlation, Diagnostics | switch the target between ICMP and TCP port 443 |
| `u` | Latency, Correlation, Diagnostics | type a new host to probe |
| `Up` `Down` / `k` `j` | Latency, Correlation, Diagnostics | move the cursor one sample back or forward; the chart pins at that sample |
| `End` | Latency, Correlation, Diagnostics | back to Live |
| `w` | Latency, Correlation, Diagnostics | next time window: 60 s, 5 min, 15 min, 1 h |
| `m` | Correlation | next metric lane in focus |
| `<` `>` · PgUp PgDn | Correlation | previous / next event; the window follows it, `End` leaves it |
| `f` | Correlation | next event filter |
| `a` | Diagnostics | swap the activity and the attempts list where both do not fit |
| `<` `>` | Speed & Quality | walk the intervals of the last run; past either end the inspector closes |
| `Esc` | Speed & Quality | cancel the running speed test |
| `Up` `Down` / `k` `j` · `End` | Speed & Quality | select an older saved run · back to the newest |

The Kitty RGBA latency chart is a setting, not a key: `kitty_latency = true` under
`[app]`. Without it, or outside a local Kitty window, the same chart draws as a
Unicode line.

## Replay

`routwatch replay <file.rwr>` draws a recording frame by frame, with no router
behind it. Only these keys answer there:

| Key | Action |
|---|---|
| `space` | pause / resume |
| `.` | one frame forward while paused |
| `q` / `Esc` | quit |

The section keys (`Tab`, the digits), `?`, `d` for the radio details and the Network
navigation keys above also answer, except the ones that start or cancel a probe.

Back: [README](../README.md) · [all docs](README.md)
