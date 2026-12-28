# Keys

This file answers: what does each key do, and where does it work?

Letters are matched case-free (`v` and `V` are the same key) except where a
row names the capital (`P`, `T`, `W`, `F`, `S`, `R`, `D`): there the capital
is its own key. Every section prints the keys that work there in the status
bar, and `?` opens the help inside the tool: in the full view on what the page
in view answers and its keys, with what each figure means and this list a `→` or
two away, and `/` searches all of it.

Only the window on top takes a key: a text field, then a write in flight, a
confirmation, a write result, the settings, the `:` menu, a list it opened,
the help, the event feed and the radio details, and the screen itself last. Outside the full view
only the keys of the "any view" rows answer; a section key says `this key
needs the full view: V`.

`:` in the full view opens the menu of the section's commands, taken from the
same table: each row names its key, what it does, and `asks first` when a
review, a typed word or `y` comes before anything is sent or deleted. `Enter`
on a row, or the row's own key, closes the menu and presses that key, so a
command chosen there passes the same confirmations as one pressed directly.
The menu keeps the rows it opened with until it closes. From 80 columns the
status row names `: menu` before `q quit` on every tab, unless a message the
row cannot hold whole is on it.

The menu also opens the whole of a panel that shows a part: every day of the
LEDGER on Traffic (a month a page, newest first, with the month's total, and
`from MM-DD` on a month the ledger starts inside), the EVENTS / ERRORS of this
session or of the saved log on Dashboard (the file is read when it is chosen
and never written; a replay and a preview do not read it, and a log that
cannot be read says why, before any filter or search), and every KNOWN, NOT
CONNECTED device on Clients, each row reachable even when the router repeats
one. It lists GAPS on Traffic, every saved speed test (SPEED, where `Enter`
selects the test on the page), ACTIVITY on Diagnostics, ACTIVITY · this run on
Clients and the session's events on Device too, newest first.
The selection stays on its row when rows arrive or leave around it. A panel that hides rows
says so in its title, `34 of 118 · : opens`. A list asks nothing of the
router.

A command with three values or more opens a choice window from its menu row:
every value its key steps through, the one in force selected, and a line on
the selected one. Choosing presses the key until that value, so the key keeps
its effect, and on Bands it changes the draft only. The DNS pair (`d` on DNS)
and the restart word (`b` on Device) are typed in forms; no key opens a field
on the bottom row.

The tables below are generated from the key table in `src/keys.rs`, and the
test `docs_keys_md_is_the_table` fails when they differ, printing the block
to paste here.

<!-- keys:begin -->

### GLOBAL KEYS

| Key | Where | Action |
|---|---|---|
| `q` | every window; replay too | quit (logs out); a letter in a text field, refused while a write is in flight |
| `Ctrl+C` | every window; replay too | quit from any window, a text field too; during a write it says why it waits |
| `0..9 / Tab` | any view; replay too | jump to a section (0 is the tenth); Tab and Shift+Tab step; leaves gauges, lite and dense |
| `?` | any view; replay too | open this help on the page in view; All keys lists every key |
| `:` | any tab, full view; replay too | open the menu of this tab's commands; Enter or a command's key runs it |
| `i` | any view | open the event feed: the session log, newest first |
| `e` | any view | write a Markdown report of the last sample (SMS and Device keep e for their extras) |
| `v` | any view | cycle the view: full, gauges, lite, dense |
| `l` | any view | toggle lite and return to the view you came from |
| `r` | any view | read the router now |
| `P` | any view | pause or resume polling |
| `t` | any view | next colour theme |
| `[ / ]` | any view | refresh period in 0.5 s steps |
| `, S s` | any view | open the settings; S and s too where the section has no use for them |
| `Esc` | any view | stop the running speed test when no window is open |

### DASHBOARD (Tab 1)

| Key | Where | Action |
|---|---|---|
| `j k / ↑ ↓` | Dashboard | move the row under the cursor in the clients table |
| `Enter` | Dashboard | open that client in the Clients section |
| `s` | Dashboard | sort the clients table; the order is named in the notice |
| `f` | Dashboard | narrow the clients table to 5G, 2.4G or all |

### BANDS (Tab 2)

| Key | Where | Action |
|---|---|---|
| `space` | Bands | tick or untick the band under the cursor |
| `s` | Bands | save the ticked bands as a merge preset |
| `a` | Bands | review the ticked merge as a write; y sends it, n or Esc cancels |
| `u` | Bands | review the mask the last apply replaced; y writes it back |
| `j k / ↑ ↓` | Bands | move the cursor over the band list |
| `n` | Bands | load the next merge preset into the ticks |
| `x` | Bands | delete the selected merge preset; it asks with the name first, y deletes |
| `m` | Bands | cycle the network mode of the next apply |
| `o` | Bands | cycle the NR option of the next apply |
| `d` | Bands, Signal, Align; replay too | open the radio details, read only: every radio event, cell seen and band write it keeps |

### TRAFFIC (Tab 3)

| Key | Where | Action |
|---|---|---|
| `b` | Traffic | reset the budget baseline (asks first; the router counters stay) |

### NETWORK (Tab 4)

| Key | Where | Action |
|---|---|---|
| `T` | Network | in Classic: speed test through this host; it asks first and spends data |
| `p` | Network | in Classic: ping a host from this machine, chosen in a form |
| `← →` | Network; replay too | previous or next sub-page; leaves Classic |
| `c` | Network; replay too | leave Classic for the pages |
| `*` | Network | in Classic: start or stop an interactive recording; a preview or replay says it cannot |

### NETWORK · OVERVIEW

| Key | Where | Action |
|---|---|---|
| `Enter` | Network Overview | start the selected latency run |
| `c` | Network Overview; replay too | Classic: every page on one screen; c there leaves it |
| `*` | Network Overview | start or stop an interactive recording; a preview or replay says it cannot |

### NETWORK · LATENCY

| Key | Where | Action |
|---|---|---|
| `Enter` | Network Latency | start a probe run on the selected target |
| `x` | Network Latency, Diagnostics | cancel the running probe runs; says so when none runs |
| `j k / ↑ ↓` | Network Latency, Correlation; replay too | move the cursor one sample; the chart pins there |
| `End` | Network Latency, Correlation; replay too | back to the newest sample |
| `w` | Network Latency, Correlation, Diagnostics; replay too | next time window: 60 s, 5 min, 15 min, 1 h |
| `n` | Network Latency; replay too | next target with the same protocol |
| `o` | Network Latency; replay too | switch the target between ICMP and TCP port 443 |
| `u` | Network Latency | a form for a new run: the host, ICMP or TCP 443 and the mode; Enter starts it |
| `m` | Network Latency; replay too | mode of the next Enter: manual, periodic, continuous |
| `f` | Network Latency; replay too | scale to the largest reply instead of the robust range |

### NETWORK · SPEED

| Key | Where | Action |
|---|---|---|
| `T` | Network Speed | speed test through this host; it asks first and spends data |
| `p` | Network Speed | ping a host from this machine, not through the router, chosen in a form |
| `j k / ↑ ↓` | Network Speed; replay too | select an older or newer saved speed test |
| `End` | Network Speed; replay too | back to the newest saved speed test |
| `< >` | Network Speed; replay too | walk the intervals of the last run; past either end the inspector closes |
| `Esc` | Network Speed | says no speed test is running (Esc stops one that is) |

### NETWORK · TOPOLOGY MAP

| Key | Where | Action |
|---|---|---|
| `< >` | Network Topology MAP; replay too | select the nearest node in the previous or next layer |
| `j k / ↑ ↓` | Network Topology MAP; replay too | select the previous or next node |
| `Enter` | Network Topology MAP; replay too | open or close the inspector of the selected node |
| `space` | Network Topology MAP | open or close the selected group |
| `Backspace` | Network Topology MAP; replay too | select the parent of the selected node |
| `b` | Network Topology MAP, HOST, PATH; replay too | show or hide the evidence legend |
| `z` | Network Topology MAP, HOST, PATH; replay too | switch between MAP, HOST and PATH |

### NETWORK · TOPOLOGY HOST

| Key | Where | Action |
|---|---|---|
| `j k / ↑ ↓` | Network Topology HOST; replay too | select the previous or next interface |
| `Enter` | Network Topology HOST; replay too | show the exact byte counters of the selected interface |
| `r` | Network Topology HOST | read this host's interfaces, routes and neighbours again (no router request) |
| `b` | Network Topology MAP, HOST, PATH; replay too | show or hide the evidence legend |
| `z` | Network Topology MAP, HOST, PATH; replay too | switch between MAP, HOST and PATH |

### NETWORK · TOPOLOGY PATH

| Key | Where | Action |
|---|---|---|
| `< >` | Network Topology PATH; replay too | select the previous or next path segment |
| `n` | Network Topology PATH; replay too | next destination |
| `g` | Network Topology PATH | run tracepath once to the selected target |
| `x` | Network Topology PATH | cancel the running tracepath; says so when none runs |
| `b` | Network Topology MAP, HOST, PATH; replay too | show or hide the evidence legend |
| `z` | Network Topology MAP, HOST, PATH; replay too | switch between MAP, HOST and PATH |

### NETWORK · CORRELATION

| Key | Where | Action |
|---|---|---|
| `< > PgUp/Dn` | Network Correlation; replay too | previous or next event; the window follows it |
| `m` | Network Correlation; replay too | next metric lane in focus |
| `f` | Network Correlation; replay too | next event filter |
| `j k / ↑ ↓` | Network Latency, Correlation; replay too | move the cursor one sample; the chart pins there |
| `End` | Network Latency, Correlation; replay too | back to the newest sample |
| `w` | Network Latency, Correlation, Diagnostics; replay too | next time window: 60 s, 5 min, 15 min, 1 h |

### NETWORK · DIAGNOSTICS

| Key | Where | Action |
|---|---|---|
| `x` | Network Latency, Diagnostics | cancel the running probe runs; says so when none runs |
| `a` | Network Diagnostics; replay too | swap the activity and the attempts list where both do not fit |
| `w` | Network Latency, Correlation, Diagnostics; replay too | next time window: 60 s, 5 min, 15 min, 1 h |

### CLIENTS (Tab 5)

| Key | Where | Action |
|---|---|---|
| `j k / ↑ ↓` | Clients | move the cursor over the clients |
| `/` | Clients | search name, IP or MAC (case-insensitive substring) |
| `f` | Clients | show all, Wi-Fi, LAN, 5G or 2.4G rows |
| `s` | Clients | sort by name, IP, band or time |
| `c` | Clients | copy the MAC (or the IP) of the selected client |
| `Esc` | Clients | clear the search and the filter |

### SMS (Tab 6)

| Key | Where | Action |
|---|---|---|
| `j k / ↑ ↓` | SMS | move the cursor over the inbox rows; it wraps at both ends |
| `Enter / o` | SMS | open the message under the cursor; opening never marks it read |
| `Esc` | SMS | close the open message |
| `PgUp / PgDn` | SMS | scroll the open message by eight lines |
| `space` | SMS | mark or unmark the row under the cursor |
| `a` | SMS | mark every row on the page; again clears them |
| `d` | SMS | delete the marked rows (or the one under the cursor); y confirms |
| `m` | SMS | mark the open message read on the device; only this key does |
| `n` | SMS | next inbox page of twenty |
| `p` | SMS | previous inbox page |
| `e / R` | SMS | read the inbox now; the SIM state and the data switch come with it |

### DEVICE (Tab 7)

| Key | Where | Action |
|---|---|---|
| `x` | Device | dump every endpoint to a JSON file |
| `b` | Device | restart the router: a form asks for REBOOT, typed exactly |
| `W` | Device | renew the WAN address, then y; the connection drops for a few seconds |
| `e / R` | Device | read the SIM state, the data switch and the Wi-Fi radios now |
| `f / F` | Device | switch the first or second Wi-Fi radio, then y; read back to verify |

### DNS (Tab 8)

| Key | Where | Action |
|---|---|---|
| `m` | DNS | time this host's DNS server (at most 32 queries, sent only by this key) |
| `x` | DNS | stop the DNS measurement and keep the last result; says so when none runs |
| `n` | DNS | choose or type the name the measurement asks for, in a form that can measure with it |
| `j k / ↑ ↓` | DNS | move over the DNS presets |
| `Enter / a` | DNS | apply the selected preset as a write; the Custom row opens the form |
| `d` | DNS | a form for the DNS pair the router hands out: Review, then y |
| `z / D` | DNS | hand out the router's own DNS again, then y; D does the same |

### SIGNAL (Tab 9)

| Key | Where | Action |
|---|---|---|
| `d` | Bands, Signal, Align; replay too | open the radio details, read only: every radio event, cell seen and band write it keeps |

### ALIGN (Tab 0)

| Key | Where | Action |
|---|---|---|
| `d` | Bands, Signal, Align; replay too | open the radio details, read only: every radio event, cell seen and band write it keeps |
| `h` | Align | draw the strip against the window's own reads or the whole SINR range |

### SETTINGS (overlay)

| Key | Where | Action |
|---|---|---|
| `Esc , S` | settings | close the settings |
| `j k / ↑ ↓` | settings | move over the settings and Save |
| `← →` | settings | change the selected setting both ways, as its own key does |
| `Enter` | settings | every theme to choose from on Theme; save on Save, as w does |
| `t` | settings | next colour theme |
| `v` | settings | next view |
| `[ / ]` | settings | refresh period in 0.5 s steps |
| `- / +` | settings | traffic budget in 10 GiB steps |
| `i` | settings | include the device identity in the next report, or not |
| `w` | settings | save the settings to the config file |

### COMMAND MENU (overlay)

| Key | Where | Action |
|---|---|---|
| `Esc / :` | command menu; replay too | close the menu |
| `j k / ↑ ↓` | command menu; replay too | move over the menu's rows |
| `Enter` | command menu; replay too | open the selected list, or the window of a command that has one, or close the menu and press the selected command's key, as a direct press would |
| `a letter` | command menu; replay too | the key of a command runs it, as Enter on its row does; Tab and the digits do nothing here |

### LIST (overlay)

| Key | Where | Action |
|---|---|---|
| `Esc` | list; replay too | close the full text first, then the list |
| `j k / ↑ ↓` | list; replay too | move the selected row; a row that arrives does not move it |
| `j k / ↑ ↓` | list; replay too | scroll the full text a line |
| `Enter` | list; replay too | leave the full text for the list |
| `← →` | list; replay too | a newer or an older month of the ledger |
| `← →` | list; replay too | this session's log or the saved log; the file is read when it is chosen, never written |
| `f` | list; replay too | all, errors, warnings in this session; all, then each kind in the saved log |
| `/` | list; replay too | search the rows, any case; Enter keeps it, Esc puts the last one back |
| `Enter` | list | select the target and start its run; Enter on + new host opens the run form |
| `Enter space` | list; replay too | select the target the page reads |
| `space` | list | select the target without starting a run |
| `Enter` | list; replay too | the selected event's whole text; nothing on an empty list |
| `Enter` | list; replay too | select the test on the page and close the list |
| `c` | list; replay too | copy the MAC of the selected device, as c does in Clients |
| `PgUp / PgDn` | list; replay too | move the selection one window, or scroll the full text one |
| `Home / End` | list; replay too | the first or the last row |

### FORM (overlay)

| Key | Where | Action |
|---|---|---|
| `Esc` | form | close the form; nothing it holds is used |
| `↑ ↓` | form | move between the fields and the buttons |
| `j k` | form | move between the fields and the buttons, off a text field and a list of choices |
| `← →` | form | change the choice, move along the buttons, or move the cursor in a text field |
| `Enter` | form | press the selected button, or the first one from a field |
| `letters` | form | type into the field; on a list of choices a letter or a digit starts a new entry; q, the colon and digits are letters here |
| `Backspace` | form | delete the character before the cursor |

### CHOICE (overlay)

| Key | Where | Action |
|---|---|---|
| `Esc` | choice; replay too | close the window; the value in force stays |
| `j k / ↑ ↓` | choice; replay too | move over the values; the line below says what the selected one does |
| `Enter` | choice; replay too | use the selected value, as pressing the command's key until it is reached |

### HELP (overlay)

| Key | Where | Action |
|---|---|---|
| `? / Esc` | help; replay too | close the help |
| `← →` | help; replay too | step through This page, Metrics and All keys; This page only in the full view |
| `j k / ↑ ↓` | help; replay too | move the selected row; in Metrics, read on through a long explanation first |
| `PgUp / PgDn` | help; replay too | move the selection one window |
| `/` | help; replay too | search the help: keys, metrics, states and steps |
| `Enter` | help | on a number or a sign of This page, open its entry in Metrics; on a Network page, open that page with its help |
| `0..9 / Tab` | help, event feed, radio details; replay too | switch section with the window open; the help follows, the radio details close off a radio tab |

### EVENT FEED (overlay)

| Key | Where | Action |
|---|---|---|
| `i / Esc` | event feed | close the entry box first, then the feed |
| `Enter` | event feed | open or close the selected entry in full |
| `space` | event feed | pause or follow the feed |
| `j k / ↑ ↓` | event feed | move through the log; moving pauses the feed |

### RADIO DETAILS (overlay)

| Key | Where | Action |
|---|---|---|
| `d / Esc` | radio details; replay too | close the radio details |
| `j k / ↑ ↓` | radio details; replay too | scroll the details |

### CONFIRMATION (overlay)

| Key | Where | Action |
|---|---|---|
| `y / Enter` | confirmation | start the speed test |
| `y / Enter` | confirmation | send the reviewed write; it is read back to verify |
| `y / Enter` | confirmation | reset the budget baseline |
| `y` | confirmation | delete or mark the planned messages |
| `y` | confirmation | delete the named merge preset |
| `n / Esc` | confirmation | cancel; nothing is sent or deleted |

### WRITE RESULT (overlay)

| Key | Where | Action |
|---|---|---|
| `Enter / Esc` | write result | dismiss the write result; space does the same |
| `u` | write result | review the mask the last apply replaced; y writes it back |

### WRITE IN FLIGHT (overlay)

| Key | Where | Action |
|---|---|---|
| `Ctrl+C` | write in flight | says the write is in progress; nothing quits until it settles |

### TEXT FIELD (overlay)

| Key | Where | Action |
|---|---|---|
| `letters` | text field; replay too | type into the field; q and digits are letters here |
| `Backspace` | text field; replay too | delete the last character |
| `Enter` | text field; replay too | use the value; in a help search, open the result |
| `Esc` | text field; replay too | close the field; a help search returns to its row |
| `↑ ↓` | text field; replay too | move the selected result of a help search |

### REPLAY

| Key | Where | Action |
|---|---|---|
| `space` | replay | pause or resume the replay |
| `.` | replay | one frame forward while paused |
| `Esc` | replay | end the replay when no window is open |

<!-- keys:end -->

## Notes

**Writes.** The write keys (`a` and `u` on Bands, `d`, `z`, `D`, `Enter` and `a` on DNS, `b`, `W`, `f` and `F` on Device, `d` and `m` on SMS) are the only ones that change the
router; `b` on Traffic only moves the local budget baseline, which is why it asks for a `y` but
dials nothing, and `x` on Bands only edits the config file, after naming the preset. All of
them stay off unless the TUI is started with `--allow-write`; without it nothing is sent. `f`,
`F` and `W` on Device and `d` and `m` on SMS answer `writes are off: start with --allow-write`
at the key, and `u` on Bands gives the tick list back with the same words. The others still
open their prompt, so the review can be read, and the `y` (or the typed confirmation for `b`
on Device) closes it with that answer. The router thread holds the same rule on its own, so a
write command that reaches it from a session without the flag is refused there too. The rules
that guard them are in the README's Safety list; what can go wrong during a write is in
[limits.md](limits.md).

**The event feed** is a window over the session log (up to 200 lines, newest at the top) and
its selection is counted from the newest, so a line arriving while you read cannot slide the
text out from under you; moving pauses the feed, because following would undo your scroll on
the next poll. `Enter` opens the selected entry in a box of its own that prints the level, the
age and the whole text.

<a id="help"></a>
**The help** is a screen under the tab bar: the header, the tabs and the status row stay
drawn, and polling and measurements go on underneath. Nothing in it sends a request. It has
three sections, and `←` `→` step through them and wrap:

- **This page** says what the page in view answers and lists the keys that answer there; on the
  Network pages (Topology as its MAP, HOST and PATH views), DNS, Align and Bands it adds the
  steps of the page's main task and what a strange reading means. NUMBERS HERE lists the figures
  the page shows, and `Enter` on one of them, or on a sign Metrics explains, opens its entry.
  On Classic and every Network page, NETWORK PAGES lists the Network pages with a line on each,
  the page in view marked `you are here`; `Enter` on another one opens that page and keeps the
  help open on its This page, without measuring anything.
  It is offered in the full view of a live session only.
- **Metrics** lists the radio figures (SINR, RSRP, RSRQ, RSSI), the network figures (RTT, P50,
  P95, P99, jitter, loss), the DNS figures (repeated name, new names, confidence) and the states
  a page can show (`-`, stale, refused, unverified, timeout, not delivered). The selected entry
  says what it measures, its unit, how to read it, what a missing value means and where it
  shows, with its value now: a radio figure carries its class and a ruler, and a missing one
  prints `-` and why. Every limit in these sentences is read from the code that judges by it:
  the radio bands are display bands of this tool, not a 3GPP rule, and the DNS limits are
  provisional. From 100 columns the list sits left and the explanation right; narrower, the
  explanation sits under the selected row. An explanation taller than its window is read on
  with `j`, `↓` or `PgDn` before the selection moves.
- **All keys** is this list, opened on the section in view.

`?` opens This page in the full view and All keys elsewhere; outside the full view and in a
replay a line says what works there. From 100 columns the blocks sit in two columns and every
key prints its full text. `j` `k` move a selected row and the window follows it; the last line
counts the rows out of view. A section heading is its label on the heading colour, the tab
number dim, then a thin rule (`-` in ASCII); the fill sits behind the label alone, because a
terminal theme can give the heading colour and the key colour the same value.

**Search.** `/` with the help open searches it: any part of a key, a Metrics entry and its
explanation, a state, a step or a sign, in any case, and each result names its section. `↑`
`↓` move the result, `Enter` opens it where it lives and `Esc` returns to the row the search
began on. Every letter goes to the field, `q` and the digits included; `Ctrl+C` still quits.
The text goes when the field closes and is never written anywhere. `/` on Clients keeps its own
search.

**Settings.** `,` opens them on every tab, and `S` and `s` do too where the tab has no use for
them: on Clients and on the dashboard's client table `s` sorts, and on Bands `s` and `S` both
save the ticked merge, so the help lists the three as one row.

**Replay.** `routwatch replay <file.rwr>` draws a recording frame by frame, with no router
behind it. Only the rows marked "replay" answer there, through the same windows: with the help
open, `j` `k` move in it, `/` searches it and `Esc` closes it, and `Esc` on the bare screen ends the replay. The
keys that start or cancel a probe and every write key stay silent.

The Kitty RGBA latency chart is a setting, not a key: `kitty_latency = true` under `[app]`.
Without it, or outside a local Kitty window, the same chart draws as a Unicode line.

Back: [README](../README.md) · [all docs](README.md)
