# Changelog

Newest first. Each section lists what changed, in the words the release uses.
There is no 0.10.1: the number was skipped, so no tag, no release and no section
carries it.

## 0.16.0

**Contextual help: the keys come from one table, and `?` opens a help screen that answers for the
page in view, explains every figure and searches itself**

This release carries one merged pull request, #148 (Phase VI, Contextual Help & Interactive
Reference), and the release preparation.

### Added

- **The help is a screen under the tab bar**: the header, the tabs and the status row stay, and the
  body holds three sections that `←` and `→` step through. **This page** (full view, live session)
  says what the page answers, the steps of its main task, what an odd reading means, its keys
  and the numbers it shows. **Metrics** lists the radio, network and DNS figures and the states a
  page can show, and says for the selected one what it measures, its unit, how to read it, what
  a missing value means and where it shows, with its value now; a radio figure carries its class
  and a ruler. **All keys** lists every key by where it answers.
- **The limits in Metrics are read from the code**: the radio bands, the replies P95 and P99 need,
  and the DNS judgement limits. A changed limit changes the text. The radio bands are display
  bands of this tool, not a 3GPP rule, and the DNS limits are provisional; the help says both.
- **`Enter` on a number or a sign of This page opens its entry in Metrics.**
- **This page lists the Network pages on Classic and every Network page**: NETWORK PAGES names
  each page with a line on what it shows and marks the one in view; `Enter` on another opens it
  with the help still open on its This page. Nothing is measured or sent.
- **`/` searches the open help**: keys, Metrics entries, states, steps and signs, any case, each
  result named by its section. `↑`/`↓` move the result, `Enter` opens it, `Esc` returns to the row
  the search began on. Every letter goes to the field, `q` and digits included; the text is
  never kept.
- **`:` opens the menu of the section's commands** (full view, live and in a replay), built from
  the key table: each row names its key and what it does, and `asks first` marks a command that
  reviews or asks before anything is sent or deleted. `Enter`, or the command's own key, closes
  the menu and presses that key, through the same confirmations as a direct press. The menu
  keeps the rows it opened with until it closes. From 80 columns the status row names `: menu`
  before `q quit` on every tab, live and in a replay; `i events` gives way first, then the
  section's keys from the last. A message the row cannot hold whole takes the place of `: menu`
  while it shows.
- **The menu opens the whole of a panel that shows a part**: every day the usage ledger keeps
  (a month a page, newest first, with the month's total and its days read in full; a month the
  ledger starts inside says `from MM-DD` beside its name), this session's events or the saved
  event log (read when chosen, never written; a log that cannot be read says why, even under a
  filter or a search, and damaged rows are counted; `f` filters by level or kind, `/` searches, `Enter` shows a whole message,
  which scrolls), and every known device that is not
  connected (`/` searches, `c` copies the MAC). A panel that hides rows says how many in its
  title, `34 of 118 · : opens`. A list asks nothing of the router.
- **Forms review several fields before a button acts**: `↑`/`↓` move between the fields and the
  buttons, `←`/`→` change a choice or move the cursor, `Enter` presses the selected button (the
  first from a field), `Esc` closes with nothing used. A text field takes every letter, `q` and
  digits included, and the first letter typed in a field the form opened filled replaces its
  text, unless a key moved the cursor in it first. On a list of choices a letter or a digit
  starts a new entry on its typed line; `↑`/`↓` walk the list. A refusal is
  written under its field and the form stays open with the text kept.
- **`u` on Latency opens the run form**: Host, Protocol (ICMP or
  TCP 443) and Mode, filled from the target and mode in view, with a line on what the mode does,
  and Start, Select only and Cancel. Start takes the same path as the keys did (the host, `o`,
  `m`, then `Enter`). When the session already stores all the targets it keeps, the form
  names the target a new host replaces before anything changes.
- **TARGETS in the `:` menu of Latency, Correlation and Diagnostics** lists every stored target
  with its protocol and the median of its last run (`not measured` before one); `Enter` selects
  and starts, `space` only selects, a replay only selects, and `+ new host` opens the run form.
- **A choice window for the time window and the run mode**: `Enter` on `w` (Latency,
  Correlation, Diagnostics) or on Latency's `m` in the `:` menu lists every value, the one in
  force in brackets, with a line on what the selected one does. `Enter` uses it, `Esc` keeps the
  value in force. The letters `w` and `m` still step the value at once, in the menu and outside
  it. It works in a replay.
- **`n` on DNS opens the test name form**, as `Enter` on `measure DNS` or `set the test name` in
  the `:` menu does: `example.com`, the names measured or set in this session (newest first,
  four at most, kept for the session only) and a line to type another. `Measure` checks the name
  and measures with it, `Set name only` keeps it; a refusal (a preview, a speed test, a run in
  progress, a name that is not one) shows in the form and changes nothing. The form says the run
  sends at most 32 queries and writes nothing to the router. `m` still measures at once.
- **`p` opens the ping form**: `1.1.1.1` (the default), the hosts pinged in this session (four at
  most, kept for the session only; the form opens on the last one) and a line to type another, then `Ping`. The command, the
  check of the host and where the result shows are as they were; a refused host stays in the
  form under its line.
- **The settings are a window like the others** (`,` or `S`): Theme, View, Graph (read from the
  config file only), Refresh, Budget and Report, then Save. `↑`/`↓` move, `←`/`→` change the
  selected setting as its own key does, and `Enter` on Theme lists every theme to choose from.
  Every key they had keeps its effect, a change applies at once to this session, and only
  `Save` or `w` writes the file. Nothing on the router changes here.
- **A search is typed where its result is**: `/` in EVENTS, KNOWN and TARGETS on the list's head
  line, in the help on its heading, and on Clients on the DEVICES line. No other row moves, and
  the bar at the bottom keeps its line. A list names `Enter` and `Esc` on its own key line; on
  Clients they follow the field.
- **More choice windows from the `:` menu**: the client order and filter on Dashboard and
  Clients, the lane in focus and the event filter on Correlation, the Topology view, PATH's
  destination when more than one target of its protocol is stored, and on Bands the network
  mode, the NR option and the saved presets. Each lists every value its letter steps through,
  the one in force selected, with a line on what the selected one does; choosing presses the
  letter until it is reached, so the letter keeps its effect. With no preset loaded the presets
  window brackets none. On Bands this changes the draft
  only: `a` and its review stay the only way to send. The menu names the value in force of
  those rows and of Topology's legend, Align's strip scale, the SMS page and the marked count.
- **More whole lists in the `:` menu**: Traffic's GAPS, every saved speed test (SPEED, where
  `Enter` selects the test on the page), Diagnostics' ACTIVITY, Clients' ACTIVITY of this run,
  and the session's events on Device. Newest first, with the list window's movement and `/`;
  a rate a test never measured reads `-`, never 0, and a run that stopped early says partial.
  An empty list says what its panel says. The radio details window (`d`) already holds every
  radio event, cell seen and band write, and its menu row says so.
- **The DNS pair the router hands out is a form**: `d` on DNS, or `Enter` on the Custom row,
  opens Primary and Secondary, filled from the router, with Review and Cancel; a pair pasted
  into Primary fills both, split by a comma or a space. Review checks the pair (two IPv4
  addresses) and opens `set dns?`; only `y` with `--allow-write` writes, and the write is read
  back as before.
- **The restart word is a form**: `b` on Device opens a field that is empty every time, with
  Restart and Cancel. Only `REBOOT`, typed exactly, with `--allow-write` sends the restart;
  otherwise the form says why. No key opens a field on the bottom row any more.

### Changed

- **Only `y` sends a router write**: in the review of a band, DNS, renew or Wi-Fi write (the
  revert and the re-apply included) `Enter` does nothing and the review stays open, so a held
  or repeated `Enter` cannot write. The speed test and the budget reset still start on `Enter`.
- **A key acts on the page whose menu lists it**: `T` and `p` on Speed & Quality, `c` and `*` on
  Network Overview, `Enter` for a run on Overview and Latency, `n`, `o` and `u` on Latency, and the
  DNS writes (`d`, `z`, `D`) on the DNS tab; Classic keeps `T`, `p`, `c` and `*`. Pressed where it
  used to act, such a key only names its page (`ping: Network · Speed & Quality`). `Esc` still stops
  a speed test from anywhere and `*` a recording from every Network page. The menu's title names the page.
- **The full view's status row carries the section's commands**, then `: menu`, `q quit` and
  `? help`. The program's own keys (`e`, `v`, `l`, `r`, `P`, `t`, `,` and `i`) still answer
  everywhere and are listed in `?`; outside the full view the row names them as before.
- **Speed & Quality keeps the last ping**: `PING · this host` (from 100x28; a line in the legend's
  place below that) names the host, replies of sent, the loss and the mean, `running` while it
  runs, or why it failed, until the next `p`. It never takes the place of a figure the
  measurement panel shows. A host too long for its line is shortened with `…` and the figures
  after it stay whole.
- **The band review names what it sends**: `apply bands?` and PROPOSED CONFIGURATION name the
  mode as the Bands panel does (`Auto`, `4G only`, `5G NR`) and, with 5G NR, the NR option it
  carries (`2 (sa+nsa)`); it was `mode 08` with no option. Three or more consecutive bands read
  as a range (`B1-B63`), and a short terminal gives up the clients, the signal and the blank
  lines first, never the bands that are sent, the warning or the `y` line.
- **A narrow status row keeps a note and the section's first command whole**: the refresh
  interval gives way first, then the router address. Inside the Network tab a moved key names
  the page alone (`speed test: Speed & Quality`).
- **Windows take their size from the terminal**: a list takes 85% of the screen under the tab
  bar (at least 100 by 32, and LEDGER a whole month), the menu and the forms 60% of its width (at
  least 90 columns). A screen too small for that gives the window the whole area.
- **The `:` menu shows each command's value** (the time window, the mode, the lane, the sort,
  the filter, the DNS test name) in place of `run`, and explains the selected row from the help
  text, with `asks first` where the command asks before it sends. A window 90 columns wide or
  more puts the explanation beside the rows, behind a line and under the command's name, and a
  list row then keeps only its name and count; a narrower one puts it in two lines under them.
  A value too long for its row is cut there and read whole in the explanation. The menu and
  the forms keep their size while a count grows or an error shows, and a form keeps only the
  rows its longest refusal needs at that width. An hour reads `1 h` in these windows.
- **`u`, a host and `Enter` start the run** on Latency; the host
  used to be selected first and started by a second `Enter`.
- **Only the window on top takes a key**: a text field, a write in flight, a confirmation, a
  settled write result, the settings, the help, the event feed, the radio details, then the
  screen. Keys behind the help, the feed and the radio details no longer reach the tab (preset
  delete, dump, restart prompt, DNS writes, pause).
- **Outside the full view a tab key says "this key needs the full view: V"** instead of acting on
  a tab that is not drawn.
- **`Esc` closes the window on top before it stops a speed test**, and in a replay before it ends
  the replay. With the help open in a replay, `j`/`k` and the page keys scroll it.
- **The settings close on `,`, `S` and `Esc`**, and `q` quits from them. `Ctrl+C` quits from every
  window, a text field and a confirmation included, and is never typed into a field.
- **`j`/`k` move only a list the screen draws**: the sample cursor (`j`/`k`, `End`) on Latency and
  Correlation, `n` on Latency; `PgUp`/`PgDn` scroll the SMS reader on
  SMS only.
- **`x` on Bands asks before a merge preset is deleted**, naming it.
- **`z` is the DNS reset on the status bar** (`D` still works). Where the router hides its DNS
  setting, `d`, `z` and `D` say so and leave the bar.
- **`*` and `x` in a replay say why they do nothing.**
- **The status bar leads with the most specific keys**: a page's own, then its tab's, then the
  global ones. With the help open it starts with the way out and the sections.
- **The status bar, the help and `docs/keys.md` are built from one key table**, and tests hold every
  key the bar or the help names to the handler that answers it.

## 0.15.0

**DNS Intelligence: the DNS tab and `dns --measure` tell a slow resolver from a slow network,
with corrected DNS writes and a clean exit when the terminal closes**

This release carries four merged pull requests: #144 (Phase V, the DNS tab and
`dns --measure`), #141 (the `DnsStatus` flag in a DNS write), #143 (a session that kept a core
busy after its terminal closed) and #145 (exit code 0, the logout and the ledger when the
terminal closes), plus #142 (clippy 1.101) and the release preparation listed under Fixed.

### Added

- **`dns --measure` times the DNS server this host uses (#144)**: ten queries for one name, ten for
  random names and, when a config file names it, ten to the router, with the known servers and
  the server's software. It opens no router session, sends nothing without the flag, and
  prints text or `--json`. `--redact` hides its servers and names.
- **The DNS tab says whether a delay comes from DNS or from the network (#144)**: `m` measures, `x`
  stops and `n` sets the test name. The verdict compares new names with an outside Latency
  target, names its confidence and its reason, and says nothing about the network without such
  a target: it then names the keys that set one. The tab draws where the time goes, a chart
  per group, the figures and every attempt. Nothing is sent before `m`, and a DNS run and a
  speed test never overlap.

### Changed

- **The DNS tab keeps its presets in the ROUTER DNS panel (#144)**, one row each. Where the firmware
  hides the setting the list is folded, the status line leaves its keys out, and `j`, `k`,
  `Enter` and `a` say so.
- **The published crate's size limit is 1.25 MiB (#144)**: the CI guard on the `.crate` moved
  from 1 MiB for the DNS feature. It is a CI setting, not a change in what the binary does.

### Fixed

- **A DNS write sends `DnsStatus` with the servers (#141)**: `0` for two typed servers and `1` for
  a reset, as the H122-373 web UI does, instead of the value the router reported. A firmware
  that reads the flag could keep its own address. A router whose document has no `DnsStatus`
  gets none, and `dns --dry-run` prints the value in the body. This is unverified on a real
  device: the H122-373 hides the setting, and a write there is still refused before it is sent.
- **A half-applied DNS write is sent again (#141)**: "already active" needs the two addresses and
  `DnsStatus`. When the addresses land and the flag does not, the result is a success that
  warns the setting may not survive a restart.
- **A self-closing DNS element is replaced in place (#141)**, so the body never names a field twice.
- **A terminal that closes between two input reads ends the session (#143)**: the live screen and
  `replay` could keep a core busy and ignore SIGTERM when the hangup came just before the
  event library read the input. They now leave as on any closed terminal, with the logout and
  the usage ledger. A session whose stdin is not the terminal is not covered.
- **A closed terminal ends the session with exit code 0 (#145)**: the live screen and `replay`
  exited 101 when their window closed, because the closing line and the terminal library's
  cursor restore wrote to the terminal that had gone. A draw that fails because the window
  closed also leaves through the ordinary exit now, so the logout and the last ledger write
  still happen; a draw that fails on a terminal that is still there is reported as an error
  after that exit.
- **`cargo test --release` passes again**, which is what the Arch recipes run in `check()`:
  the two pre-draw hangup tests need a window that exists in debug builds only, so a release
  build skips them and names the reason.

## 0.14.0

**Adaptive operations tabs, one chart engine with router reads that never turn a gap into zero,
and the complete Network workspace: Overview, Latency, Speed & Quality, Topology MAP, HOST and
PATH, Correlation and Diagnostics**

This release carries three merged pull requests: #136 (adaptive Dashboard, Traffic, Clients,
SMS and Device tabs, a budget that names its source and shows the router month past a fresh
baseline, and binary units in the TUI), #137 (one chart engine, router polling by tier and data
integrity) and #138 (Phase IV, Network Evolution), plus the release preparation listed under
Changed.

**Unified charts and Network** share adaptive guides and time labels. Network keeps
timeout markers clear of timestamps and counts repeated device identities once per list.
Overview uses spare space for the selected RTT trend or router traffic when available.
DNS remains unchanged.

**Network monitoring and recording**: `m` on Latency picks manual, periodic (300 s) or
continuous runs, which keep two probe slots free, survive a single local tool error and
pause for a speed test (the pause breaks the line and is never counted as loss); a resumed
periodic run keeps the attempts it had left, and `x` cancels a paused run. `*` records the
Network tab to a 0600 file masked as `--redact` masks a recording, with every target as a
stable `(target N)` so streams stay apart, only samples measured after the key press, and each
sample written once; replay rebuilds phase marks across frames, also when a mark's first
sample comes in a later frame than the mark, and keeps reading `recorded`
through frames that carry nothing new. Speed-test latency attempts reach Correlation in their
own run ids and stay out of the target's statistics, and live throughput is placed at the time
the speed thread measured it. Latency draws other measured targets as strips, Correlation
compares 60 s before and after the selected event, and Overview opens with a headline of
figures and their sources.

**Network measurements** keep their cadence and say where they stand:

- A probe never waits for the screen. A slow frame used to hold the next attempt back,
  so the history showed a gap that was not on the network. Samples the screen cannot
  take yet wait in a bounded queue; any it never takes are shown on the Diagnostics
  inspector as `not delivered N (local queue, not the network)`, never as packet loss.
- The Latency header names the state of the selected target: `READY`, `LIVE` only while
  its probe runs, then `COMPLETED`, `CANCELLED` or `FAILED`; `PINNED` on a held sample and
  `REPLAY` in a replay. It no longer says `LIVE` in a replay or after a run ended.
- P95 is shown from 20 replies and P99 from 100 (`n<20`, `n<100` below that), because a
  shorter window's percentile is its maximum under another name. A positive value too
  small for two decimals prints `<0.01`, not `0.00`.
- Diagnostics counts history rows evicted, duplicate samples and samples with no stream
  left to hold them.

**Network charts** share one set of renderers:

- Latency, the Overview trend and Correlation draw a thin connected line that ends in
  a half line at a run's last sample and never bridges a gap. `network_glyphs =
  "enhanced"` under `[app]` adds slanted corners for fonts with the Legacy Computing
  half diagonals; the default stays portable Box Drawing.
- RTT charts (Overview, Latency, the Correlation RTT lane, the Kitty image) share one
  adaptive range: the top is the largest reply under the robust cap (from 20 replies),
  the floor sits under the fastest reply, and the span never falls under 30 % of the
  top, so a 129 to 187 ms link draws on 120 to 200 instead of 0 to 200. A reply above
  the top is marked `^`; `f` switches to the full range. On Latency the top grows at
  once and shrinks only after a 10 s hold. Guide labels never repeat a value.
- Speed & Quality draws download and upload as two line charts, each on its own scale
  and its own phase time, with the meter's running average (bytes over time) as a
  dotted second line; side by side from 110 columns, stacked below. Phase latency is a
  bar per phase against idle, and saved tests a download and an upload bar per run, a
  run without an upload showing `-`, never a zero bar.
- One figure per direction for every page: `now` while its transfer runs, `run avg`
  once it ended, `result` (the transfer's own bytes over its window, the saved figure)
  with the sampled average beside it, `partial result` when cut, and
  `failed: sampled avg` when the run failed. Recovery is its own phase: neither
  direction reads live while the recovery pings run. A title too wide for its chart
  drops whole figures, the peak first, and keeps the shared `Mbps`.
- A byte counter or clock that goes back, a reset to zero among them, starts a new
  segment: the line is not drawn across it and no rate is invented for it.
- The Kitty Latency image (`kitty_latency = true`) is a 1.5 px RGBA polyline on the
  same range as the text labels, floor included; it is re-sent when the range changes.

**Network Topology** shows what this host knows, with the evidence for each link:

- MAP draws this host, its interfaces, gateways and neighbours, the managed CPE with
  its radio, operator and client lists, and the measured targets. The CPE is placed
  under a gateway only when the addresses match, and then as a logical link.
- HOST lists the interfaces with state, MTU, addresses, routes, cumulative counters,
  rates and errors, with receive and transmit bars; a counter reset shows `reset`.
- PATH lays out the ordered logical relationships from source to target and marks
  what was not observed, names every other destination with its protocol and port,
  and wraps long evidence; `g` runs `tracepath` once on request.
- MAP steps between layers with `<` `>` and opens an inspector with `Enter`; HOST
  shows detail beside routes and neighbours with RX and TX in one row, and `r` re-reads
  the host tables.
- Diagnostics folds equal consecutive outcomes of one run, target and port into one
  activity line `first-last ... x N`; every attempt stays in the list.
- Host tables are re-read every 5 s on the Network tab instead of once at startup.

### Added

- `ROUTWATCH_TIMING_LOG=<file>` writes one line per scheduled router read (tier, stage,
  endpoints, lateness, duration, result class) to a private, size-bounded file. Off by
  default; `docs/limits.md` states what each line holds and what it never holds.
- Set `kitty_bars = true` under `[app]` to separate chart columns and stacked
  trends in a local Kitty session. This works independently of `kitty_latency`.
  Full and Gauges keep their existing time buckets. Continuous meters keep
  their fill. ASCII, remote terminals and plain previews keep the text renderer.

- **Adaptive layouts**: Dashboard (1), Traffic (3), Clients (5), SMS (6) and Device (7) size
  each panel from what it holds and the space the terminal gives. A larger terminal gives the
  extra rows and columns to charts and real rows, and a wider or taller step keeps every panel
  the smaller frame drew, with three named trades stated in `docs/limits.md`.
- **Dashboard**: metric rows print current, min, p50, p95 and max with their sample count, over
  the time the reads span (each sample keeps the time it was read); latency reads the Network tab's measurement or says it was not measured; the device
  count is the Network tab's count; `Enter` opens Clients on the selected device; the radio
  panel is the signal map with the SINR and RSRP history.
- **Traffic**: the router month, the router total, the session and the local ledger stay four
  separate figures with their sources; the cycle panel names its coverage; an unwatched day
  reads as unwatched, not as zero; the pace waits for three watched days.
- **Clients**: Wi-Fi and cable devices are one selectable list with an inspector, `/` searches
  name, IP or MAC, `f` shows all, Wi-Fi, LAN, 5G or 2.4G rows, and `Esc` clears both. A known,
  not connected list shows the router's inactive hosts in a live session.
- **SMS**: senders and storage panels, a reader that grows with the terminal, and empty,
  loading and error states that read differently. Wrapping counts terminal cells and keeps the
  message text as sent.
- **Device**: capability rows, freshness rows and a bounded read-time history for the live
  session.

### Fixed

- A slow-tier stage whose read failed and kept the last value (`wlan/host-list`,
  `lan/HostInfo`, the month counter, the band catalog) is no longer treated as a measured
  read: its duration stays out of the scheduler's p95 and the timing log calls it `held`.
  A transient band-catalog failure keeps the last catalog instead of blanking it.
- Client arrivals, departures and last-seen times are dated from the read of each device's
  own list, not from the moment the frame was published.
- A Refresh between two stages of a slow tier drops the half-read copy; a held refresh key
  no longer restarts the client and device tiers for ever.
- At long refresh intervals a radio period runs up to three slow stages when their
  measured duration fits before the next radio read, so the client and device tiers are not
  starved at 10 s.
- A month counter the router did not send no longer sets a usage baseline of 0 or books
  the whole month as used on the next read; a missing session counter prints `n/a`.
  `snapshot --json` carries `traffic.session_missing` and `quota.month_missing` only when
  set, and `status --json` shows `quota.month_missing` inside its `quota` object the same
  way; its top-level keys and numeric types are unchanged. A manual budget reset is refused
  while the counter the ledger counts was not read, and while the month counter on screen is
  the last sound figure held after its latest read failed.
- `status --json` adds `wifi_clients_missing`, `lan_clients_missing` and `clients_source`
  (`complete`, `partial`, `missing`, `unsupported`); `clients` and `clients_known` keep their
  meaning. A client list whose read failed prints `n/a` (or `N held` when the last list is
  kept) in `status`, the Waybar tooltip, the `e` report and the device tallies, never a
  count of 0; a list read empty still reads 0.
- `replay --json` and recordings carry an `unread` list on a frame whose read could not
  answer a list; older recordings load unchanged.
- **A missing rate is no longer a measured zero**: when the router leaves out the download or
  upload rate, or sends one that is not a number, that direction is recorded as a gap. Charts
  draw nothing there, NOW reads `n/a`, and AVG, PEAK and the percentiles skip it; the other
  direction is unaffected. A read missing a lifetime total moves no usage baseline and books no
  traffic, so it cannot look like a counter reset, and its lifetime totals read `n/a`.
- **A mid-cycle baseline no longer hides the router month**: when the ledger reads the router
  month counter and the program took its baseline mid-cycle (first start, a source or router
  change), Traffic showed `budget 0 B/100 GiB 0%` while the router counted 119 GiB. The budget
  now compares the router month with the limit, prints the percentage uncapped (Traffic rounds
  it down) and the amount over, names its source, and keeps the figure since the baseline on its own
  row. A baseline set by hand with `b` stays the user's own window. `routwatch budget` adds a
  router month line and `--json` adds `cycle_bytes` and `cycle_percent`, only in that case.
- **A held month counter no longer slows the budget pace**: when the month counter read failed
  and later samples held the last figure, `routwatch budget`, the Traffic tab and the threshold
  log divided that figure by a window that kept growing, so `per_day_bytes` fell and
  `days_left` rose while no new byte was counted. The pace now ends at the counter's own read
  time; the JSON keys are unchanged.
- **One budget verdict everywhere**: Traffic, the Dashboard, `routwatch budget` (text and
  `--json`) and the 80% and 95% log rows judge the same figure, so `over` is `true` at 119 of
  100 GiB on the router month, and 100% is over. A budget of 0 writes no log row.
- **A failed month read is not a new reading**: the held counter keeps the time it was read,
  so `as_of` no longer moves on a failed read. A ledger whose last cycle has ended says so
  (`cycle_ended` in `--json`).
- **The pace divides by the whole window**: bytes since the baseline are divided by the time
  since it, not by the watched part, which overstated the pace when the ledger missed time.
- **Binary units in the TUI and the budget text**: values computed with 1024 read `KiB`, `MiB`,
  `GiB`, `TiB`, not `GB`. `routwatch budget` prints `GiB` with two decimals, rounding an
  amount and its share down alike and never capping the share
  (`router month 119.00 GiB (119.00%)`).
  `budget_gb` keeps its meaning (x 1024³ bytes); the `--json` keys and their units, the
  `status` text and the Waybar tooltip do not change.
- **A failed read keeps the last good data**: a busy host list keeps the last clients, a busy
  month read keeps the last quota, and an unknown quota at startup keeps the router month
  ledger.
- **ENDC alone never reads as an NR leg** on the Dashboard.
- **A client with no band is not a 2.4 GHz client**: the Clients summary, its `f` filters and
  the Dashboard filters read the band from GHz or MHz text the same way, and count a client
  the router sent no band for as `band not sent`. A cable list not read yet reads `LAN not
  read`, not `LAN 0`.
- **The Dashboard plots by read time**: the signal map, THROUGHPUT and the radio history place
  each sample by the time it was read, so a late read leaves a gap and the window title is the
  time it covers at any refresh period.
- **One stale rule**: the header and every FRESHNESS row call an answer stale after three
  periods, a period counted as no less than two seconds.
- **Wide glyphs keep the frame width**: `preview` and `preview --ansi` printed the blank cell
  behind each emoji or CJK character, so those rows were longer than the frame.
- **Long client names keep the column separator**, and the inspector title ends with `…`
  instead of being cut at the border.
- **A replay says what a recording does not keep**: read times, client reads and write keys
  print `not recorded` or nothing instead of `not read yet` or `session live`.
- **The selected SMS row stays readable**: its date, length and direction were drawn in the dim
  colour over the selection fill; every glyph on the cursor row now takes the theme's
  foreground, in every theme.
- **The budget log row names coverage as the budget does**: `measured`, `thin` or
  `insufficient`, the words of `routwatch budget` and the Traffic panel.

- **`network_glyphs` reaches every screen**: the live TUI and `preview` ignored
  `network_glyphs` under `[app]` and drew the portable lines whatever the file said, while
  `replay` read it. All three now read the same value, and an unknown value stops each of them
  with a config error.
- `record --help` names the default file as `<unix-time>.rwr` and says `--keep` prunes once,
  when a `--count` run ends; the behaviour is unchanged.

### Security

- **`--redact` hides the router's LAN address**: `snapshot --json --redact`, `dump --redact`,
  `record --redact`, `replay --redact`, `preview --redact`, `share` and the redacted report
  printed the router's address in `router` and `dns.lan_ip`. Both now become `(address N)` on the same list as the
  DNS resolvers, so the redacted DNS block still reads manual or automatic as the router set it.
- **The redacted report hides what the redacted snapshot hides**: its raw section is built from
  the redacted snapshot, so the operator name, the serving cell, known hosts and the resolvers no
  longer reach a report written without identity.
- **`--redact` keeps devices apart**: MACs and addresses of clients, cable hosts and known
  hosts become numbered tokens (`(mac N)`, `(ip N)`) instead of one shared `(hidden)`, so a
  redacted frame counts five devices as five and keeps the known list (before, every MAC
  collapsed into one device and the known list vanished).
- **`preview --redact`, `sms list --redact` and `sms read --redact` hide SMS senders and
  bodies**: senders become `(sender N)`, bodies `(hidden)`, in text and JSON. These two `sms`
  commands ignored the flag before.
- **`device --redact` hides the serial, the IMEI, the WAN addresses and the router's MAC**, in
  text and `--json`; it printed them before.
- **`dump --redact` hides the operator a status document repeats** (`CurrentPlmnName`,
  `CurrentPlmnCode`), as `snapshot --json --redact` already did.
- **`incidents list --json` and `incidents show` honour `--redact`**: every log row prints as
  `(hidden)`, as `report --incident` already did, because a row can carry an address.
- **`preview --redact` hides the router address everywhere**: the status row reads `router
  (hidden)`, and the Network LINK `lan` row, the Network PATH `CPE` hop and the Dense view's
  CONNECTION line read `(hidden)`, on every tab, Network page and view. The plain preview is
  unchanged.

### Performance

- The Dashboard builds its device rows once a frame instead of four times; with 128 devices
  at 80x24 a TestBackend draw went from 330 to 219 µs median.
- **The Network pages cost more per frame** (release build, 60 draws per cell, before and after
  #138): every measured cell was slower at P50; the worst were Latency at 4320 samples, P50 289
  to 747 µs and P95 362 to 1300 µs, and Overview at 4320 samples, P50 374 to 738 µs. No measured
  frame reached 2 ms.
- A 30-minute synthetic replay soak (#136) measured 0.32 % of one core before and 0.55 % after
  on average. Long-run memory stability is not claimed.

### Changed

- **The published crate is an allowlist**: it ships the source, the files its tests read,
  `docs/contracts.md`, `README.md`, `LICENSE` and `NOTICE`, and stays under 1 MiB. Its own tests
  pass from the unpacked `.crate`, and CI checks that on every full run.
- CI adds a non-required `msrv` job that builds and tests on the `rust-version` of
  `Cargo.toml`.
- The release workflow titles a new release `Routwatch vX.Y.Z` instead of the bare tag.
- Network tests take probe permits from a pool per page, so tests running in parallel no longer
  starve each other; the binary keeps one process-wide pool.
- The documentation is reorganised: a new README with an Arabic edition (`README.ar.md`),
  `ROADMAP.md`, new guides (`docs/configuration.md`, `docs/radio.md`, `docs/recording.md`,
  `docs/charts.md`, `docs/architecture.md`, `docs/troubleshooting.md`), five architecture maps in
  English and Arabic (`docs/diagrams/`), and screenshots and a demo recaptured from the real
  binary in Kitty against a synthetic router (`docs/screenshots/`).

### Compatibility

- **`routwatch status --json` gains `dl_rate_missing` and `ul_rate_missing`** (always present,
  booleans). `dl_bps` and `ul_bps` keep their names and numeric type; a missing rate prints
  `0` there with its flag set to `true`. Recordings write the matching `Traffic` flags only
  when set, so older recordings read as before.
- No new dependency, no new router read on the default cadence, no change to the Waybar
  module, and no breaking change to the recording format (three optional `Traffic` keys,
  written only when set): known hosts are not recorded, so a replay has no known list.
- **`routwatch budget --json` keeps its keys and types, not all of its values**: `over` is the
  verdict above; `days_left` divides what is left of that figure by the pace; `per_day_bytes`
  divides the bytes since the baseline by the whole time since it, not the watched part;
  `as_of` is the time the counter was read, not the time of the last sample. Three optional
  keys may appear (`cycle_bytes`, `cycle_percent`, `cycle_ended`). The text form gains the
  router month line and, past 100%, an `over by` amount. `docs/headless.md` states each value.
- `routwatch sms list`, `sms read`, `device` and `incidents` change their output only under
  `--redact`.
- Old Dashboard radio details moved to the tab that owns them (Bands, Signal, Device,
  Traffic); the uplink frequency in MHz is no longer printed.
- Dashboard THROUGHPUT scales download and upload each to its own peak and says so in its
  title, so the two bar heights are not compared with each other; the time axis is still the
  one the signal map uses.
- On the five redesigned tabs the status line gives the tab's whole key list precedence over
  `i events`, which shows only when both fit. Bands, Network, Signal, Align and DNS keep the
  0.13.0 status line.
- **MSRV stays 1.88**: the build of every target and the full test suite pass on the official
  Rust 1.88.0 toolchain.
- No new dependency in 0.14.0: the `[dependencies]` of `Cargo.toml` and `Cargo.lock` are
  unchanged apart from the crate's own version. The unsafe count is unchanged.
- `worker::Ev` keeps exactly its released variants.

### Known limitations

- #136 was tested read-only on a Huawei H122-373 (no router configuration changed). The #137
  changes were watched by the maintainer on the same model for more than an hour, without an
  instrumented acceptance. Network Evolution (#138) was validated through automated tests,
  synthetic recordings, an isolated network lab and endurance testing. Formal real-router
  acceptance and real-world speed-test validation remain outstanding.
- A missing connect time still prints a 0 session duration, and the Traffic COUNTERS table
  prints `-` where other views print `n/a` for a missing counter.
- Correlation shows what happened at the same time, never a cause, and Topology is a logical
  drawing, not a traceroute.
- An invalid `network_glyphs` value now stops the live TUI and `preview` as it stops `replay`.

## 0.13.0

**Radio Intelligence Foundation: one radio history and one cell identity behind Align, Signal
and Bands, every TUI write needs `--allow-write`, `u` asks before it writes back, and the Align
verdict waits for evidence**

No 0.12.1 was published: its write gate and Align fixes ship here, in the sections below.

### Security

- **The TUI write gate now holds for every write**: in 0.12.0 the Bands `a` and `u` keys, the
  DNS apply, preset and reset keys and the Device restart prompt reached the router without
  `--allow-write`, although the help and `docs/keys.md` promised otherwise. The TUI now refuses
  them with `writes are off: start with --allow-write`, and the router thread refuses any write
  command on its own when the session was started without the flag. Every worker command is
  classified as read or write, and a new command cannot compile without that classification.
  Reads stay available without the flag. **Behaviour change**: a session that wrote without
  `--allow-write` in 0.12.0 must now be started with it.
- **`u` reviews before it writes back**: in 0.12.0 `u` on the Bands tab sent the saved mask to
  the router at once, forced, with no confirmation. It now restores the draft, opens a
  `restore bands?` review with the current mask, the mask it restores and the band difference,
  and writes only on `y`. `n` or `Esc` sends nothing and keeps the undo point.
- **`routwatch dns --set` and `--reset` refuse before they connect**: without `--allow-write`
  (and without `--dry-run`) the command now stops before it logs in, like every other CLI write.

### Fixed

- **The Align verdict waits for evidence**: each 15 s window needs two finite reads at least
  1 s apart before it sets a direction or a peak; until then the tab reads `NOT COMPARABLE YET`.
  The 3.6 dB deadband is unchanged. These floors are operational, not a field calibration.
- **Gaps are not held time**: a stretch longer than 5000 ms without a read breaks the hold time
  and disqualifies a peak window; exactly 5000 ms still joins. Above a 5 s refresh the tab shows
  no hold time and no peak.
- **The same PCI on another carrier is another cell**: Align keys the serving cell by carrier
  and PCI, with the band standing in for a missing carrier, the way the cell catalog does. A
  read without SINR that names another cell withdraws the old verdict and peak, and the title
  names the new cell with its own PCI instead of the previous one. Until the new cell sends a
  SINR read, the tab shows no average, window or read count carried over from the old cell.
- **Replay moves the Align tab**: replayed reads carry the recording's frame time, and the view
  is rebuilt on each new read instead of staying on the first frame.
- **Non-finite readings are not readings**: a signal figure that parses to infinity or NaN is
  dropped, and a sweep CSV (`preview --align-fixture`) refuses such a row with its line number.
- **A value no UE can report enters no computation**: RSRP, RSRQ and SINR outside the union of
  the LTE and NR reporting ranges (ETSI TS 136 133 and TS 138 133, V19.6.0) are counted in the
  radio sample and kept out of the Align engine, the signal graphs, the cell catalog's best SINR,
  the band advice medians, the `compare` verdict and the speed-test context, and a sweep CSV
  refuses such a row with its line number. The snapshot and the signal log still show what the
  firmware sent. `docs/limits.md` lists the reporting, observed, accepted and classification ranges.
- **A partial NR reading is kept**: any one NR field with a value now keeps the NR block, so a
  firmware that sends only an NR uplink MCS or frequency no longer loses it. Empty NR tags still
  mean no NR block. A block with no NR RSRP, RSRQ, SINR or band reads `no NR figure in this
  read` on the dashboard, the Signal tab and `routwatch status`.
- **The Signal graphs draw on real time**: the RSRP, RSRQ and SINR graphs read the timestamped
  radio history instead of a list of values spaced by the refresh, so
  a silence draws as a blank of its own length and the title states the time the graphs actually
  hold. The dashboard tiles are unchanged.
- **`--view` names every view**: the help and the usage error list `full, gauges, lite, dense`;
  `gauges` was accepted but missing from both.
- **Shell completion offers the values it knows**: zsh completes `preview --size`, and fish
  offers the `--size`, `--theme` and `bands --mode` values after a space as well as after `=`.
- **The key reference matches the key handlers**: on Bands `s` and `Shift+S` both save the ticked
  merge, so `,` is the way into settings there; the settings row names the report identity
  toggle `i` and no longer offers a graph control; Bands `a` and the DNS keys refuse on `y`
  rather than at the key when writes are off; replay answers `d`; the help names `m` on the
  Network Correlation page.

### Performance

- **The Align engine no longer rescans its ring for every read**: the peak and the hold time
  locate each 15 s window by bisection, and a test checks on random segments (stalls, jitter,
  repeated instants) that the bisected window holds exactly the reads a full scan admits. On the
  bundled benchmark a 480-read ring takes a median 82 us instead of 430 us, with 5 allocations
  instead of 12.
- **The radio tabs cost more to draw on a large terminal, and this release accepts it**: the
  structured pages draw more panels, so the bundled benchmark (`examples/radio_bench.rs`, release
  build, one desktop host) puts the median frame at 683 us for Align, 901 us for Signal and 516 us
  for Bands at 200x55, against 354, 697 and 310 us before the round. The round's budget of 10%
  over the previous draw holds only for Align at 120x40 and Signal at 120x40 and 160x45. Every
  frame stays under 1 ms, and a frame is drawn on a read, a key press or the one second pulse,
  while the shortest refresh period is 500 ms.

### Added

- **Exact frequencies**: when the firmware reports a frequency in kHz, `snapshot --json` also
  carries `dl_khz` and `ul_khz`, so a 100 kHz raster step such as 1812.5 MHz is not cut to
  1812. `dl_mhz` and `ul_mhz` are unchanged.
- **One cell and carrier identity for every radio view**: the radio samples carry the downlink
  ARFCN, and the catalog, the event watcher and the radio views key a cell by one rule
  (carrier and PCI, the band standing in for a missing carrier). A blank band is no longer a key.
- **Shared radio statistics**: the radio history keeps, per figure (LTE and NR apart) and per
  window of 30 s, 2, 5 and 15 minutes and one hour once the history covers it, the current value,
  minimum, maximum, P10, median and P90, the read count against the reads the refresh promises,
  and the missed reads. They are computed at most once per new read, never per frame. A replay
  counts reads and missed reads against the pace the recording was taken at (the median spacing
  of its frames), not against the refresh in the config that plays it; a pace longer than one day
  is held to one day, so a frame with a wild stamp cannot overflow the read counts, and a
  refresh written by hand into the config cannot overflow the ages and windows a frame derives
  from it.
- **Radio events**: one list, held in memory for the session or the loaded recording, records each
  edge once: a cell, carrier or band change, a missed-read gap (stamped when the reads resume), a
  read with a value outside the accept range, and a confirmed Align direction. Replaying the same
  recording gives the same list. An ENDC flag that flips on its own is not an event. A cell
  change here is a new carrier or PCI; the Network correlation keeps marking a change of the
  reported cell id, so a handover can show on one timeline and not the other. A read that lacks a
  field the previous one had (a carrier, a PCI) is no change: only a field known on both sides
  that moved makes an edge.
- **A read-only radio details overlay on `d`**: on Align, Signal and Bands, `d` opens the rest
  of what the tab leaves out (the cells seen, the presets, the band mask and the write log, the
  speed panel, the statistics of every window, the radio events, the reads per quality class and
  the router fields each figure comes from). While it is open it owns every key but `q`, so
  nothing typed there reaches the router. It opens in the full view only, never over a prompt, a
  write review or a staged SMS plan, and the status bar offers `d details` only where it opens.
  Traffic, DNS and SMS keep their own `d`.
- **A replay lists the cells it has played**: the CELLS SEEN panel of a replay is built in memory
  from the frames played so far. It neither reads nor writes the live cell catalog.
- **One quality scale**: the good, fair and poor cuts of RSRP, RSRQ, SINR and RSSI live in one
  module that the theme paints and the advisor and antenna class read; no colour changes.

### Changed

- **The Align tab is laid out as one structured page at every size**: the verdict sits in a thick
  box beside the evidence it rests on (reads and cover against the rule, same cell, gaps, the age
  of the newest read), then one card each for SINR, RSRP and RSRQ, the SINR history of the two
  windows, the signal's spread over the last 30 s beside the serving cell, and the cells seen.
  A short terminal drops whole zones in a fixed order, the cells first; the page no longer splits
  into two columns on a wide terminal.
- **The Signal tab is laid out as one structured page at every size**: one card each for SINR,
  RSRP, RSRQ and RSSI with the 5-minute median, then the four figures on one five-minute time
  axis (the lowest read in each column, a coverage row that marks missed-read silences, and the
  radio events above it), then the serving carrier as the router reports it, the data integrity
  of the window and the radio events. The Gauges view keeps the dials and graphs, and the speed
  panel moves to the radio details overlay.
- **The Bands tab is laid out monitor first, control last**: the serving carrier and the NR and
  carrier aggregation report, a band matrix with one row per source (supported, allowed, draft,
  seen this session, serving), the band history, then the current and proposed configuration and
  the write safety under a rule that says everything below writes. The presets, the mask and the
  write log move to the radio details overlay on `d`; every key keeps its meaning. On a tall
  terminal the band history takes only the rows it fills, thickening each band strip up to three
  rows, and the serving carrier gives its EARFCN its own line.
- **Every screenshot is a capture of this release in a real Kitty window**, from synthetic
  inputs only; `docs/screenshots/README.md` lists how each frame was taken and at what size.

### Compatibility

- MSRV stays 1.88: the release build and the full test suite pass on the official Rust 1.88.0
  toolchain.
- The Radio Intelligence work adds no dependency. The lockfile carries the updates already on
  `main` from #133: `serde`, `serde_core` and `serde_derive` 1.0.229 to 1.0.230, `ureq` 3.5.2 to
  3.6.0 and `ureq-proto` 0.7.1 to 0.7.2. The dependency list in `Cargo.toml` is unchanged since
  0.12.0.
- Config files, speed history, recordings and sweep CSV
  files from 0.12.0 load unchanged; the sweep CSV may now carry `band` and `earfcn` in columns 5
  and 6 and reads them when present. A synthetic recording in the 0.12 format
  (`fixtures/legacy-recording-v0.12.jsonl`) replays through all three radio tabs in the tests.
- The redesigned Align, Signal and Bands tabs were manually tested by the maintainer on a real
  Huawei router. Automated regression testing relies on synthetic fixtures and recordings.
  Broader validation across router models and firmware versions remains limited.

## 0.12.0

**Network Intelligence: a host-side measurement engine and a six-page Network workspace**

### Added

- **Network workspace**: the Network tab gains six pages (Overview, Latency, Speed & Quality,
  Topology, Correlation, Diagnostics), moved with `Left` and `Right`. The single-page layout
  stays available as Classic behind `c`. See `docs/network.md`.
- **Host measurement engine**: ICMP (system `ping`) and TCP connect probes from this machine,
  started only by `Enter`, cancelled by `x`, on several targets at once (`u` adds a host, `n`
  picks the target, `o` the protocol). Each run and sample carries an id, a deadline and a
  bounded slot, and every attempt ends as a named outcome instead of a number.
- **Latency statistics**: current, minimum, maximum, mean, P50, P95, P99, jitter and loss per
  window (`w`: 60 s, 5 min, 15 min, 1 h), with a cursor that pins one sample and prints its
  exact values.
- **Loaded latency**: a speed test now samples latency per phase (idle baseline, download,
  upload) with its coverage, saved beside the run. Older runs keep their combined loaded mean.
- **Correlation**: RTT beside RSRP, SINR, RSRQ, RSSI, jitter and no-reply on one time axis,
  each with its own scale, plus an event strip for cell, band and network type changes, latency
  spikes, no-reply bursts, gaps, stale radio, probe failures and speed test phases.
- **Logical topology** (LAN, CPE, cell, operator, WAN) and a **Diagnostics** page with the
  probes in flight and a local-time event log.
- **Kitty RGBA chart**: with `kitty_latency = true` under `[app]`, the Latency chart is drawn
  as an anti-aliased RGBA image in a local Kitty window, with the cursor on its own layer. It
  is off by default; every other terminal, and Kitty without the key, draws the Unicode Solid
  line.
- **Recording appendix**: a recording frame can carry the network samples and speed test phase
  spans, redacted like the rest of the frame, and a replay draws them without probing.

### Changed

- **ENDC is shown as reported**: the header prints the router's ENDC flag on every page, and
  the LINK panel prints it as `on (reported)` or `off (reported)` with the NR leg called
  `NR connection unknown` unless the router also sends an NR metric. The Signal tab note reads
  `NR leg unverified`.
- **The Overview SPEED card is the last recorded test**: titled `SPEED · LAST RECORDED TEST`, it
  shows that run's throughput, idle and per-phase P50, the phase coverage, its age and
  `record, not live`, instead of an unlabelled pair of run means.
- **Network times read as a local clock** (`HH:MM:SS.mmm`) and ages as `850 ms`, `1.0 s` or
  `2h ago`, never as raw Unix milliseconds; the replay header prints the frame's local time.
- The Network section retains the newest 200 speed runs; Classic still lists the newest ten.

### Fixed

- **A hung `ping` command is stopped**: `routwatch ping` ends with exit 2 when the system
  `ping` never finishes, and a target starting with `-` exits 3.
- **The speed test watchdog covers name resolution**: each request carries a total timeout
  that includes resolving and connecting, so a stalled resolver cannot outlive the run budget.
- **Buffered keys and resizes are not lost**: live and replay input read every event already
  queued by the terminal, including while a replay is paused.

### Security

- **serde_json 1.0.154 to 1.0.157**, the only dependency change; a contract test pins the
  speed history rows, the snapshot keys and the exit codes across it. No new dependency, no new
  privilege, and writes stay behind `a` then `y` or `--allow-write` as before.

### Compatibility

- MSRV stays 1.88. Config files, speed history and recordings from 0.11.x load unchanged; the
  new fields are optional and the Kitty key defaults to off.

### Known limitations

- ENDC on does not prove an active NR leg; DNS cancellation stops the wait, not the system
  resolver; the recovery phase is never measured; `routwatch record` does not capture network
  samples, so its recordings replay them as `Not recorded`; Topology is not a traceroute and
  Correlation is not causation. Details: `docs/limits.md`, section Network measurements.

## 0.11.3

**A LINK · PHY panel on the Signal tab, PUCCH transmit power, and full-width LTE gauges in the
NR bars state**

- **LINK · PHY panel and PUCCH power**: the Signal tab gains a LINK · PHY panel showing MCS,
  CQI and UE TX power over their spec domains, with the LTE and NR legs laid out side by side
  on NSA. `Signal` gains `pucch_dbm`, read beside PUSCH from the firmware's `<txpower>` tag and
  exposed in `snapshot --json`. The panel yields to the signal graphs when the screen cannot
  spare the rows.
- **Half-block bars**: PHY bars draw as a filled lower half block over a bottom-eighth floor, so
  stacked rows keep a gap. Index bars (MCS, CQI) take the theme accent, power bars take the
  theme value colour, and a label names every bar.
- **SIGNAL panel in the NR bars state**: when ENDC is on and the firmware sends no `nr` fields,
  the LTE gauges now take the full panel width instead of leaving half the panel empty, and the
  Signal tab spaces its bandwidth unit (`20 MHz` instead of `20MHz`).

## 0.11.2

**Wired hosts on the Clients tab, a PATH panel on the Network tab, and an Arch package named routwatch**

- **Wired hosts are listed**: the Clients tab reads `lan/HostInfo` beside the Wi-Fi list and
  shows the active Ethernet hosts in a `WIRED · N` panel under `WI-FI · N`, which still draws
  when the Wi-Fi list is refused. A refused read marks the list unsupported; a transient error
  keeps the last list. `snapshot --json` gains `wired_hosts`, and `--redact`, `share` and the
  report hide wired names, IPs and MACs. The Dashboard, `status --json` and `--waybar` keep the
  Wi-Fi count.
- **The Network tab draws the path**: a PATH panel (clients, CPE, serving cell, operator,
  internet) sits under the live test panel, now titled `TEST · this host`, and the speed history
  moves above it. The LINK row counts each host once by MAC across both lists. With saved speed
  runs, the history shows fewer of them when PATH needs the rows.
- **The Arch package is `routwatch`**: the release asset is built from `PKGBUILD.release` and
  conflicts with `routwatch-git`, so `pacman -U` offers to remove an installed `routwatch-git`.
  A VCS build keeps its `.rNNN.hash` version, and the release recipe fetches its crates before
  the frozen build.

## 0.11.1

**Clearer readings, tall tabs that end on their content, and help that opens where you are**

- **Speed plot directions use the tool's arrows**: the SPEED plot labels download with ↓ and
  upload with ↑, because ▲ and ▼ mean a rising or falling trend elsewhere in the tool.
- **The cell row says bandwidth**: the Network tab's CELL row named its MHz values "bands".
- **A short dashboard keeps SINR**: the RADIO panel and the signal map drop RSRQ first and
  keep RSRP and SINR, as `docs/limits.md` already said.
- **A fixture preview never reads the real usage ledger**: `preview --fixture` shows an empty
  ledger, and the new `--usage-fixture <FILE>` loads a saved one strictly. A live preview still
  reads the real ledger.
- **Tall tabs end on their content**: the Clients, Device, DNS and Network boxes no longer
  stretch over blank rows, the tall Align tab names the cell on its first box instead of
  drawing a frame around the boxes, the Traffic tab shows the resolver in one `dns` row instead
  of a second DNS panel, and the wide Bands tab gives its spare rows to the preset list.
- **A retired config value goes to the events log**: `graph_style = "dots"` no longer puts a
  notice in the status bar, where it pushed the key hints off a 120-column screen.
- **SIM state 257 reads `ready (257)`**: measured on an H122-373; every other code stays raw.
  JSON output is unchanged.
- **Bit rates use `kbps`**: the kilo prefix is lowercase in the TUI, the waybar tooltip and the
  human tables of `speedtest --log` and `scan`.
- **`?` opens the help on the tab in view**: the help sections follow the tab-bar order, and
  the Signal tab opens on the global keys.

## 0.11.0

**Switch a Wi-Fi radio from the terminal, and download routwatch for arm64, Debian and Fedora**

- **arm64, .deb and .rpm downloads with build attestations**: each release carries a static
  musl binary, a .deb and an .rpm for x86_64 and aarch64, each with a `.sha256`, all built by
  the release workflow and checked with `gh attestation verify <file> --repo
  root-secyrity/routwatch`. CI builds and installs the packages on every pull request.
- **Every command flag has a help line**: `--dry-run`, `--allow-write`, `--json` and
  the rest now say what they do in `routwatch <command> --help`.
- **The key and command lists are complete**: `a` applies a DNS preset, the settings
  overlay keys and the replay keys (`space`, `.`, `q`) are in `docs/keys.md`, and
  `docs/headless.md` carries one example for every command.
- **Switch a Wi-Fi radio on or off**: `routwatch wifi` lists the radios by index and
  `wifi --radio N --on|--off --allow-write` switches one; on the Device tab `f` and
  `Shift+F` do the same through the confirm panel. The write echoes the router's own
  document with one flag changed and is verified by reading the radio list back;
  `--dry-run` prints the body and sends nothing.
- **Cell lock is named as unavailable**: the Device tab and the Align context say
  "not offered by this firmware" when the router reports `lock_freq_switch=0`, as the
  H122-373 does.
- **The SINR chip is a neutral grey**: the dashboard's SINR identity was a violet that
  read as a state of its own beside the blue RSRP and cyan RSRQ chips.

## 0.10.6

**The Align tab boxes its zones, fills its width, and keeps a ledger of the cells it has read**

- **A tall Align panel separates its zones**: from 28 inner rows every titled zone gets one more
  row; from 80 columns each zone sits in its own bordered box with its title on the top border,
  and a short two-column body draws a rule in its gap column. Rows no zone asked for raise the
  SINR strip by up to 4 rows.
- **The strip fills its box**: its columns of data are spread across the whole width of the box,
  the axis starts at `└─30 s`, and each read value sits under the moment it was read, the newest
  on the last ink column.
- **Facing columns end on the same row**: boxed columns in the two-column layout run to the panel
  bottom instead of leaving blank rows under the shorter one.
- **A CELL LEDGER box lists the cells on file**: under the strip in the two-column layout, one row
  per cell with when it was first seen, its read count and how long ago its best SINR was read.
  Each new read is folded in as it arrives, without a restart.
- **The HOLD BAND axis runs across its zone**: its span is sized to the room left after the
  indent and the two edge labels, and kept odd so a centred move still lands on the centre tick.
- **A test run leaves no temporary directory behind**: the CLI test that writes a config file
  removes its directory when it ends.

## 0.10.5

**Every fix from the November 2026 audit, tested on live hardware**

- **A closed terminal no longer leaves the process spinning on a core**: the screen
  loop and the replay loop detect a hung-up PTY via poll and exit instead of sleeping
  in a tight loop. A second signal forces an immediate exit with terminal restoration.
- **A zero traffic counter is not a reset**: a sample whose total is zero no longer
  drops the baseline or injects a full-day bucket into the usage ledger.
- **Theme colours reach the dashboard**: state colours (good/fair/poor) and identity
  chips now come from the active palette instead of hardcoded constants, and every
  derived slot falls back to the terminal palette instead of collapsing onto the
  background. A magenta value in a user theme file is refused by hue, not by key name.
- **Contrast is measured on every slot of every palette**: three named floors (4.5 for
  body text, 3.0 for semantic slots, 1.5 for structural slots) replace the single
  threshold that skipped entire palettes. The test counts what it measured and fails
  when a palette becomes unmeasured.
- **Dashboard panels split at the width where both columns are readable**: the
  two-column threshold, the radio range threshold and the stats field width are
  measured by ascending scan, and each names a constant. The radio range row prints
  its unit (dBm, dB). The small-terminal notice has a long and a short form, and
  neither is printed truncated.
- **A corrupt UTF-8 byte costs one row, not the file**: all three log readers share a
  lossy line reader. The dead second read in the events module is removed.
- **An existing log file is tightened to 0600 on every append**, not only on creation.
  The event log lock and the usage ledger lock get the same treatment.
- **DNS write events name the action without leaking the addresses**: the stored row
  says `DNS: set 2 servers` in both the success and error paths.
- **Serving cell identity is hidden in redacted output**: `--redact` and `share` now
  strip the serving cell fields that the router reports alongside signal readings.

## 0.10.4

**The Align tab reads as zones with titles, and no log message is cut in half**

- **The Align tab is drawn as titled zones**: the verdict, the hold band, the last 30 s, the
  radio readings and the cells this machine has seen each carry a title that says what the zone
  is for, the gauge sits under the verdict number it plots, and from 130 columns up the body
  splits into two columns instead of leaving most of a tall terminal blank. A title is the first
  thing dropped when the panel is short.
- **The strip says what it draws**: it is capped at one column per second of its window, prints
  two axis numbers with the range in its title, marks a second it had no read with its own glyph
  instead of carrying the last value forward as ink, names a flat window in words, and says in
  the title when the poll is slower than a column. `h` flips it between the window scale and the
  whole SINR range.
- **No log message is cut in half**: the dashboard events panel and the Bands write log take the
  body width when the bottom band can afford it, the newest entry wraps inside its own row budget
  instead of losing its tail, and `Enter` on the event feed opens the selected entry in a box that
  prints all of it.
- **The running build names itself**: the header carries the version after the brand from 70
  columns up, and the help overlay title carries it too.
- **The README is the page a newcomer needs**: every fact it carried now lives in the file that
  owns it under `docs/`, the ten frames are redrawn from this tree with a new one for the Align
  tab, `docs/screenshots/README.md` indexes them, and the four architecture and sequence maps are
  re-aimed at this tree and name the Align surfaces.
- **The packaging recipes read their own version**: the `routwatch-git` recipe derives its seed
  from the manifest beside it, the generated `.SRCINFO` is no longer tracked, and
  `scripts/publish.sh check` witnesses both recipes and names the tree as it is.
- **A stand-in router drains a request before it answers**: the CLI suite closed a socket with
  request bytes still unread, which the kernel turns into a reset, so a session test failed in CI
  with `read body: io: Peer disconnected` on a machine loaded enough to split the request into two
  segments.

## 0.10.3

**`--redact` covers every family the router sends, and the recording survives a torn byte**

- **The redacted snapshot hides the DHCP resolvers it carries**: the report printed `dns.primary`
  and `dns.secondary` beside a hidden serial, so a shared snapshot named the operator's resolvers.
  Both are hidden now; `lan_ip` stays, because the same document prints the router's own address
  as `router` and hiding one while showing the other would contradict itself.
- **The scrubber knows the operator, SIM, SMS and DNS families, in elements and attributes**:
  `Mccmnc`, `plmn`, `Sca`, `phone_number`, `wan_dns_address`, `wan_ipv6_dns_address`,
  `PrimaryIPv6Dns`, `SecondaryIPv6Dns` and the radio MAC pair are hidden by name, underscores are
  stripped before the lookup so `wan_dns_address` matches `WanDNSAddress`, and a MAC carried as an
  attribute is masked too. The close tag is matched in any case, so `</Imei>` and `</imei >` no
  longer leave the value in the open.
- **`replay --json --redact` redacts**: the json arm printed and returned before the flag was read,
  so the output was byte-identical to the unredacted one. It now masks the frames it prints.
- **The flag's help and the documents state what it covers**: "Hide serial, IMEI, MACs, WAN IP and
  client names in every command that prints router data", and `docs/headless.md` names the rule the
  scrubber enforces instead of a field count that was never true.
- **One undecodable byte costs one frame, not the recording**: the reader failed the whole file on a
  line it could not decode, which turned a torn tail into an empty replay. It skips the line and
  keeps the frames around it.
- **Pruning writes a sibling and renames it**: the prune truncated the only copy, so a kill between
  the truncate and the rewrite left zero bytes. It writes a `0600` sibling first.
- **`sms delete` refuses a bare run and prints its plan**: `sms delete --allow-write --yes` deleted
  the whole inbox with no plan and no index. It now needs an index or `--all`, and every deleting
  path prints what it is about to delete before it connects.
- **SIGTERM and SIGHUP put the terminal back**: raw mode was restored only on a normal exit or a
  panic, so a systemd stop or a closed window left the tty without echo, canonical mode or signals.
- **`StartDay` is read the way the ledger reads it**: a router reporting 29 to 31 was clamped to 1 in
  the parse and to 28 in the ledger; both say 28 now. 900 and 901 both read `connected` (901 is
  connected with the WAN up), which is the word the event counter already treated as up, and a code
  that does not fit 16 bits lands on `unknown` instead of wrapping into a code that does.
- **A counter that went backwards inside the window is a hole, not a measurement**: the interval's
  bytes vanished and the projection counted the time as watched. The gap is recorded, and when the
  cap is reached the two oldest gaps fold into one instead of the oldest being dropped.
- **The gap percentile is nearest rank**: the floor index returned the widest gap for any window of
  20 or fewer, which is how a 1 000 000 ms smear was reported for a 60 000 ms one.
- **The first speedtest read counts toward the rate**: its bytes were counted while its transfer time
  was left out of the divisor, and `speedtest --history --json` printed the same table as the text
  run.
- **A tooltip without the LTE RSRP prints a dash**: an absent reading showed `0 dBm`, which is a
  value. A negative ping bloat floors at zero instead of being printed as negative.
- **File errors are usage errors, not config errors**: a missing recording, an unreadable history
  file and a `--config` path that is a directory now exit 3 with the file named, and
  `--config <dir>` no longer advises `chmod 600` on a directory.
- **The offline command set is the one the help promises**: `doctor`, `ping`, `incidents`, `report`,
  `config list` and `capabilities` need no `config.toml`, while every command that logs in still
  refuses a missing or loose config before it connects.
- **`preview --size` has a ceiling**: `9999x9999` asked for 4.8 GB and aborted the process; anything
  above 512x256 is refused with the reason.
- **A cited guard must carry `#[test]`**: `docs/contracts.md` resolves a row only when the function
  it names in `src/` carries the attribute, so a doc comment cannot pass as a guard.
- **Comments state the rule, not the round**: five device facts name the firmware (`H122-373`) and
  the capture date, duplicated test docs are gone, and `CONTRIBUTING.md` carries the rule the next
  comment is judged by.

## 0.10.2

**The Align tab names what it cannot compare, and leads with one reading**

- **A window with nothing to compare against says so instead of inventing a direction**:
  the engine returned `steady` whenever the previous 15 s window was empty, so the first
  fifteen seconds of every session, and the whole tab on a fresh start, claimed a hold
  nobody had measured. It now returns `NOT COMPARABLE YET`, and the tab prints the average,
  says no 15 s window exists before it, and counts the seconds of reads it still needs.
  The arrow follows the direction, so it is absent in that state rather than a mark.
- **The words name the action**: `IMPROVING` and `DEGRADING` past the 3.6 dB deadband,
  `HOLD HERE` inside it, `NOT COMPARABLE YET` when there is no comparison. The deadband,
  the 15 s window and the peak rule are unchanged.
- **The tab reads as two columns, and the number carries its unit**: `▲ IMPROVING  4.7 dB`
  on the left and the fact that explains it on the right (`over 15 s · 7 reads`,
  `SINR average · poor`, `hold band ±3.6 dB`, `peak this session 5.0 dB · 12 s ago`),
  each reading printed with its own unit. The four-row direction block and the five rows of
  block digits are gone; the state is one row and one rule. The footer names its three
  groups in the sketch's words: `RSRP -96 dBm · enough` (the advisor's own fair threshold),
  `RSRQ -8 dB · cell load`, `TM[4] · CQI 14`, and it drops below 100 columns or under 20
  rows. The 30 s strip draws eight levels of blocks scaled to its own window, with `30 s`
  at its left edge and `┤ now` at its right, and it stays blocks under either graph style.
- **Two designed captures hold the engine**: `fixtures/align-sweep.csv` (a ramp, a plateau,
  a fall and a cell change) turns the arrow on rows 21 to 26 and 45 to 50 and resets the
  peak; `fixtures/stationary.csv` (200 reads, 1.202 dB spread) never turns it, reading
  `NOT COMPARABLE YET` on its first four rows and `HOLD HERE` on the other 196. Both are
  synthetic; the shape of a real sweep is still unmeasured.

## 0.10.0

**The log remembers the cells, ranks its own smear, and a tenth tab reads the average**

- **Two events are ordered by their own stamps, and the smear ranks only a reading against
  a change**: the incident caveat and `compare` used the signal smear to refuse an order
  between two events, which are two rows the log already stamped. A pair inside the same
  second now says so instead (the log records whole seconds), the smear ranks a reading
  against a change only, and `bands advise` prints "smear not measurable" rather than
  `0 ms` when its window holds fewer than two reads, with `smear_ms` `null` in its JSON.
- **The drift guard counts sampled minutes, not a span**: today must hold six hours of
  distinct sampled minutes on the judged cell, so a day with two reads seven hours apart
  is two minutes of coverage and the guard stays collecting. It names the span beside the
  samples instead of trusting the gap between the first and last row.
- **A tenth tab, Align, reads the average instead of one sample**: `0` opens it. The big
  number is the 15 s moving average of the SINR reads, in its state colour, with an arrow
  that moves only past 3.6 dB (three measured standard deviations of the spread on this
  link), the session peak with the cell it was reached in (cleared when the PCI changes and
  said so on screen), a one row strip of the last 30 s whose right edge is the newest read,
  RSRP as a constraint, RSRQ as cell load, and TM and CQI as context. Nothing on it claims
  to be instant or real-time: the measured cadence is 939 ms at the median and 1748 ms at
  the 95th percentile, so a window holds reads, not seconds. No sweep shape is claimed.
- **The incident smear is ranked inside its window, and a pause cannot widen it**: the
  figure `compare` and `bands advise` quote is now the 95th percentile of the gaps between
  the reads inside their own window, taken from a sorted copy, instead of the widest gap in
  the log read in file order. A log whose rows were not stamped in order no longer reports
  a smear of hours, and a window with fewer than two reads reports no smear rather than a
  number the rows do not support.
- **The observation log records a serving-cell change**: one `cell` row when the key
  changes, held over two reads, with the key before and after, the band and the TAC the
  read reported, and no verdict on the signal. It opens no incident and no cause, and
  `ROUTWATCH_DISABLE_SIGNAL_LOG=1` does not mute it: the switch keeps a file small, it does
  not lose the timeline. `routwatch cells changes [--json] [--window SECS]` prints them.
- **`routwatch compare --around ID` puts one cell beside itself**: two windows of 1800 s
  from the local signal, speed and event logs, with the median and the 10th percentile, a
  class past three measured standard deviations of noise, `insufficient` instead of a delta
  when a side has under 10 rows or under half its window covered, and the download
  difference only when both sides hold two speed reads. A key change inside the window
  splits it, so two cells are never held against each other, and nothing is read from MCS.

- **`routwatch budget [--json]`**: what this cycle spent, the limit, the pace the
  ledger measured and how much of the window that pace was divided by, read from
  the local ledger alone: no config file, no router session. With no config the
  100 GB default is labelled a default (`budget_default`), so it cannot pass for a
  configured limit. The Traffic panel prints the same two figures when the screen
  has the room for them and keeps its reset row when it does not.
- **The budget crossing is reported at 80% and 95%**: one `budget` row per
  crossing, once per cycle, with the bytes, the limit and the coverage; the flags
  are persisted so a restart does not repeat a row, and every restart of the
  baseline clears them. The pace is projected from the watched part of the window
  and says so (`measured`, `thin`, `insufficient`) instead of dividing by a window
  that was partly unobserved.
- **A weak CQI is marked where the CQI is already printed**: `CQI 6 weak` and
  below, the number alone from 7, on all three lines that carry a CQI. The label
  is a reading, never a cause.
- **A transmission-mode change is a row in the observation log**: the TUI worker
  writes it once the new value has been read twice in a row, and a read that names
  a different cell resets the baseline instead of reporting one.
- **`ROUTWATCH_DISABLE_SIGNAL_LOG=1` now silences the cells catalog too**: one
  switch for both background records of the same read.
- **`scripts/gate-isolation.sh` holds one run at a time**: concurrent runs shared
  the data homes and the fingerprints, so a second run now exits with one line and
  the lock carries its owner's pid. Part C no longer exits 0 with a skipped line
  while the app is live; a skip must be asked for with
  `ROUTWATCH_ISOLATION_ALLOW_LIVE=1`.
- **`routwatch cells list`**: the serving cells this machine has read, newest first,
  from `$XDG_DATA_HOME/routwatch/cells.json` (`0600`). A cell is keyed by downlink
  ARFCN and PCI; a sample whose ARFCN did not parse becomes its own `earfcn_unknown`
  record instead of a merge, and PCI alone is never a key. The store is capped at 64
  cells, drops the least recently seen, is rewritten once a minute and immediately
  when a cell is new, and carries no ranking, no best cell and no throughput
  comparison: `--json` prints the records, `docs/headless.md` states the shape.
  `docs/limits.md` states the key rule, the cap, the write cadence and why a
  comparison is not offered yet.

## 0.9.3

**The signal log remembers the cell, and the guard reads it back** (#74)

- A signal row is v2: it carries the downlink and uplink earfcn as numbers and the
  transmission mode. `DL:100 UL:18100` is parsed once, on the way in; a malformed
  half writes `null` rather than a guess. A v1 row still reads with those fields
  empty, and a row from a newer version is refused with one warning.
- The log keeps three days instead of one (4320 rows, one a minute), because the
  guard needs two complete previous days to have a baseline. Measured 2026-11-22:
  trimming 4380 rows took 131 ms and turned 813 KB into 802 KB. A trim keeps each
  row's own version, so a v1 row stays v1 instead of being relabelled v2.
- **The drift guard**: the signal tab draws one line when today's best SINR on the
  serving cell is 4 dB or more below the median of the previous days' best, and one
  line while it is still collecting. It draws nothing otherwise, and writes one
  observation event per alert, never one per check. A pci change inside one earfcn
  is reported as another cell and kept out of the drift number.
- **`routwatch antenna worth`**: one class per cell from the saved log,
  signal-limited, interference-limited, not-signal-limited or insufficient, using
  the same cuts as the gauges. RSRQ is shown and kept out of the class, and a saved
  speed run is shown beside it, not inside it: three runs at one position and
  constant RSRP moved x1.69 (measured 2026-11-22), so throughput cannot place the
  lever. No purchase advice and no causal claim.
- The two CLI readers of the signal log now print the note the TUI already showed
  when rows are skipped: damaged lines, and rows written by a newer routwatch. A
  skipped row is a reported row, not a quietly shorter log.
- A write to the signal log tries the sidecar lock three times, 5 ms apart, before
  it gives up on the sample: a holder that lasts milliseconds is not the same thing
  as another routwatch trimming the log, and the wait stays under 10 ms.
- **`Shift+W` renews the WAN address from the Device section**: the same write the
  CLI already had (`routwatch ip renew`), behind the same confirm, whose rows print
  the address now and whose warning says the connection drops for a few seconds and
  the ISP may keep the lease. With writing off, or with no sample yet, the key says
  why instead of opening a confirm that cannot compare anything.
- **The dashboard answers the four keys its own panels advertise**: its hint and the
  clients panel footer promised `j`/`k`, `enter opens a client`, `s sort` and
  `f filter`, and none of the four had an arm on that section (lowercase `s` opened
  the settings overlay, `f` and `Enter` did nothing). `Enter` now opens the row in
  the Clients section with that client still selected, `s` sorts and names the order
  (this footer does not print the active key), `f` narrows the table to one band, and
  `j`/`k` move the dashboard's own cursor. `Shift+S` and `,` still open settings.
- **The `?` overlay is grouped by section, and it scrolls**: the keys are filed under
  headings (GLOBAL KEYS, SETTINGS, then one per section that answers a key of its own,
  through DNS), and a window shorter than the list names the lines it shows
  (`rows 1-15 of 45`), so the last sections are reached by scrolling rather than by
  resizing the terminal. `j` `k` and `PgUp`/`PgDn` move the
  window while it is open, so they no longer move the selection behind it; `?` and
  `Esc` still close it, and opening starts at the top. A heading whose rows all fell
  outside the window is not drawn.
- **A long help description is wrapped, and a section is a band**: a description that
  did not fit the panel used to be cut and ended in an ellipsis, so the longest rows
  (the SMS keys, the dashboard row, `W renew`, the settings `i`) lost their ending. The
  text now continues on the next line, indented under the description column, and the
  panel is measured in the lines the rows actually draw rather than in their number: at
  120 columns the whole list needs 56 rows and anything shorter scrolls, exactly as
  before. A section heading is now a filled bar (the label drawn on the title colour)
  because two palette slots can resolve to one colour, which made the headings look
  like the key column on a terminal theme. The keys column is still cut, which is why
  `Enter / s / f` shows an ellipsis.

## 0.9.2

**Sessions are closed on every exit path** (#69)

- Every command now closes its router session on the way out, including the error
  paths. The client logs in on a flag and `Drop` posts the logout while the flag is
  still set, so a read that fails with `?` no longer leaves a session behind. The
  firmware keeps ten sessions at once and refuses the eleventh with `108003`
  (measured 2026-11-22: the eleventh consecutive `status --json` failed, the
  sessions freed themselves 259 s later); twenty consecutive runs after the fix all
  succeeded, where the eleventh used to fail for minutes. Automation such as cron and
  monitoring is the part that felt this.
- Seven permanent tests hold it: a failed read still logs out, an early return logs
  out, a manual logout is not doubled by `Drop`, a client that never logged in never
  logs out, twenty sequential binary runs never exhaust the sessions, a dropped
  client logs out on the error path, and no `process::exit` or `panic = "abort"` can
  bypass the guard.

**The tab bar names the view only** (#69)

- The `full/braille` indicator is gone. The view (`full`, `gauges`, `lite`,
  `dense`) is a real axis toggled by `v` and stays; the renderer name beside it was
  half of a choice that no longer exists, left over from retiring the second
  renderer. A test fails if the bar names a renderer again.

**Measured values have a colour of their own** (#70)

- Neutral measurements (durations, byte totals, message counters) are drawn in one
  `value` colour per palette, as a whole value and never digit by digit. State
  colours outrank it, identifiers are never split, and the words stay the same, so a
  terminal without colour loses nothing.
- Five permanent tests hold it: a measurement uses the value colour, a semantic cell
  keeps its state colour, an identifier is one colour, a tab number keeps the tab bar
  colour, and the frame reads the same without the value colour.

**Input responsiveness** (#67)

- A key press is drawn in the pass that reads it instead of waiting for the one
  second pulse that keeps the age text moving. Measured over a PTY, key to first
  byte fell from p50 400 ms at 120x34 and a 600 ms refresh (p95 601 ms; p50
  802 ms and p95 1002 ms at a 2000 ms refresh) to p50 0.3-0.5 ms and p95 1.5 ms
  at both 120x34 and 240x60.
- The loop drains every key already waiting before it draws, so a burst of ten
  keys costs one frame, and an idle loop still blocks on the poll instead of
  spinning.
- Five permanent tests hold it: a batch is drained before one draw, a state
  changing key owes a frame without a pulse, a silent worker does not block
  input, a tab switch does not clear the terminal, and browsing a list sends
  nothing to the worker.

**Instant boot and a lighter frame** (#68)

- The first frame is drawn before the process reads the usage ledger, the
  history ring or the incident list, so the screen answers at once; those reads
  are 2.8 ms in total and now happen behind a painted frame. A panel with no
  data yet says "collecting the first sample…" and every field stays `-` until a
  value arrives, so nothing is guessed.
- The redundant clear-all at startup is gone. `Terminal::clear` asks for the
  cursor position first, and a terminal that never answers that query costs
  crossterm's 2 s timeout before the first frame (measured over a PTY, 2026-11-22);
  on the alternate screen the first draw paints every cell anyway.
- The client tab caches the display order and rebuilds it only when the client
  list or the sort changes. The row loop used to re-sort the list once per row.
  With 40 clients a 120x34 frame dropped from p50 608 us to 228 us and a 240x60
  frame from p50 1018 us to 469 us, flat in the number of clients.
- Five permanent tests hold this: the cached order is reused between draws and
  rebuilt when the client list or the sort changes, the boot frame is drawn
  before the first disk read, a panel with no data says it is collecting, and an
  empty field is a dash and never a number.

## 0.9.1

**Polling in tiers**

- `device/signal`, `monitoring/status` and `monitoring/traffic-statistics` are read
  on the refresh interval, `wlan/host-list` every 30 s, and the other ten endpoints
  every 60 s, each group on its own deadline. One collection thread, and the first
  frame is still one full collect. The default `refresh_ms` is 600.
- The header shows one age per group (`signal 0.6s · clients 12s · device 41s`) when
  there is room for it, and the UI repaints on a snapshot or a key press, at least
  once a second, instead of on a fixed tick.
- The history ring takes one sample per radio read, not one per arriving snapshot,
  so a clients or device tick no longer duplicates the signal point.
- `stale` keeps a floor of two seconds whatever the refresh interval, because the
  firmware itself stalls near 1.6 s on `device/signal`.

**Observation**

- `$XDG_DATA_HOME/routwatch/events.jsonl` (0600, append only) records write results,
  IP renew results, WAN loss and return, tier read failures, and signal poor entry
  and exit. It is an observation log, never a trial journal.
- `privacy --save`, `--diff` and `--watch` compare four checks (TR-069, DNS,
  firewall, admin password) against a 0600 baseline and report a drift only after two
  reads agree. A refusal is never a change, and `unknown` is never folded into `off`.
  `--diff` exits 1 on a drift.
- The clients tab shows the selected client's detail in a pane under the table, read
  from the 30 s tier. A column the firmware does not report is shown as
  `not reported`, never invented.
- `incidents list`, `incidents show <id>` and `report --incident <id> [--redact]`
  derive windows from the logs; confidence is the count of agreeing rows.
- Two events are ordered only if the signal log brackets both of them and the widest
  gap between those samples is narrower than the distance between the events. The
  incident prints the gap it used, and when the log does not bracket both moments the
  order is `unknown` and no cause is named.

**Closure**

- Every test that can reach a persistent log writes inside its own temporary data
  home, and `scripts/gate-isolation.sh` proves it three ways: the suite runs against a
  sentinel directory of marker logs, which must come back byte-identical; against an
  empty directory, which must stay empty; and against the user's real directory, which
  must not move. The sentinel check alone can miss a leak, because the signal log
  writes at most one row a minute and a leaking test that finds a recent marker writes
  nothing.
- The smear an incident measures now comes from the samples around its own window,
  not from the widest gap in the whole log: a night of silence no longer mutes the
  next day.
- `tests/cli.rs` and its fixture are published, so a clean clone runs the same suite
  the counter reports. `tests/fixtures/snapshot_fixed.json` was rebuilt from synthetic
  values, because the earlier file carried real device data.

**Capabilities, config and advice**

- `capabilities [--json] [--probe]` records, per endpoint, whether this firmware
  answered, refused it with a code, did not serve it (404) or was never tested, keyed
  by the firmware string and the measurement moment, at
  `$XDG_DATA_HOME/routwatch/capabilities.json` (0600). A refusal is recorded, not read
  as absence, and an untested endpoint never hides a feature.
- `config snapshot`, `config diff [--against latest|<file>]` and `config list` keep
  field names and salted fingerprints only, never a value, in
  `$XDG_DATA_HOME/routwatch/config-snapshots/` (files 0600, directory 0700, the newest
  20 kept). A change needs two agreeing reads, an endpoint that stops answering reads
  as `visibility-changed`, a firmware difference between the two snapshots suppresses
  the field alarms, and there is no restore.
- `bands advise [--json] [--window <secs>] [--min-rows N] [--scans <file>]` ranks what
  the logs support. The log records the served band, not the configured set, so set
  advice comes only from `scan --json` results and the two are never mixed. Four
  confidence levels, a reading inside the derived smear stays unattributed, and a
  correlation is printed as an association. It writes nothing, needs no router, and
  switches nothing.

## 0.9.0

The first release with the dashboard, bands, traffic, clients, SMS, device, DNS and
signal tabs, the headless `snapshot` / `status` / `dump` / `doctor` commands, and the
plugin-free theme set. See the release notes on GitHub for the full list.
