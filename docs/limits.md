# Limits (stated, not hidden)

This file answers: what is known not to work, what looks broken but is not, and
why each one is stated instead of hidden.

- **The dashboard window is fixed at 240 seconds**: every column the width
  leaves becomes a cell, so the cell span adapts instead (3.4s at 80 columns,
  3s at 120, 1.5s at 200), the window never does, and the ruler prints `-240s`
  even when the record holds ten seconds. A short record sits at the right edge
  instead of being stretched over the plot, and the legend prints the span the
  columns actually have.
- **A cell is its worst sample, not its average**: RSRP, RSRQ and SINR take the
  lowest reading in the cell, throughput takes the peak. Averaging hides the
  dip the map exists to show.
- **A blank cell means no sample**: it is not coloured good, not filled from a
  neighbour and not interpolated.
- **The store holds 240 seconds**: five series of 480 samples (19.2 KB in
  memory), sized for the 500ms poll floor. A slower poll keeps more seconds than
  the window shows; a faster one cannot, and the cell widens.
- **The map statistics column is the first thing a narrow terminal loses**: the
  three metric rows stay, then RSRQ, then SINR, and the ruler stays last. The
  insight line (`worst ... · SINR < 0 for 41s · 3 dips`) needs ten filled cells
  and is dropped, not guessed, below that.
- **The client table has no RSSI or rate column**: this firmware's client list
  carries name, IP, MAC, frequency, SSID and connection time, and the model
  stores exactly those. A column the router never reports is removed, not
  printed as `-`.
- **An Arabic client name may reorder inside its column**: cells are laid out in
  logical order and the terminal handles direction, the same limit as the SMS
  list. The Clients tab detail shows the full name.
- **`s` sorts on the Dashboard and on Clients**: on Bands it saves the ticked merge, on
  every other tab it opens the settings panel, and `,` opens settings everywhere; the
  key table is [keys.md](keys.md).
- **SMS**: reading the inbox works on H122-373 when the request carries
  `Ascending` (it did not before). A firmware that still answers `100005` is
  reporting a format error; the tab says the request was rejected, not that SMS
  is blocked.
- **Deleting and marking read are verified on H122-373**: both paths were used on
  the device (2026-11-19; the inbox went from 8 messages to 3, and a delete is
  accepted only when the re-read no longer lists the index). A firmware that
  refuses the path answers `100003` or `100002`; that is reported as
  "unsupported" with its code, never as "deleted", and the keys stay visible so
  the answer is readable.
- **A bulk delete is one request per index and can fail halfway**: each index is
  posted on its own, the first refusal that means "this firmware does not take it"
  stops the loop, and the rows it never reached are listed as "not attempted".
  The verdict comes from re-reading the inbox, not from the POST answer, so the
  summary reads `deleted 5 of 7 · 2 failed (index 12: unsupported (100003) ·
  index 19: still present)` and the command exits non-zero. The lines never reach
  the device in one request, so a dropped link leaves the rest untouched.
- **Opening a message writes nothing**: the reader is client-side, and it does
  not send a read receipt. Marking read is a separate key (`m`) behind the same
  write gate, then verified by re-reading `Smstat`.
- **`BoxType` beyond the inbox is unverified**: `--folder inbox` sends `BoxType
  1`, which the H122-373 accepts; outbox (`2`) and draft (`3`) follow Huawei's
  numbering and were not measured, so the CLI says so instead of implying three
  tested folders.
- **The TUI cannot reorder Arabic**: cells are laid out in logical order, so a
  right-to-left body inside the panel can appear reversed on a terminal without
  bidi. `routwatch sms read <index>` prints the body untouched, and the terminal
  handles the direction.
- **`100003` carries two meanings on the H122-373**: Huawei's table names it
  `ERROR_NO_RIGHT`, and this firmware also answers it for paths it does not serve
  (measured 2026-11-10: 45 candidate NR paths, every one of them 100003, in a
  logged-in session). routwatch keeps the state unsupported and prints "the
  firmware refused this request (100003 ERROR_NO_RIGHT)" instead of naming a
  cause; telling a session refusal from a missing path needs a measurement the two
  do not share.
- **`100002` is not a busy router**: Huawei's table names it `ERROR_NOT_SUPPORT`
  and it is reported as unsupported. `100004` (`ERROR_BUSY`) is the one reported
  as busy, unverified on this firmware: no probed path has answered it.
- **Band writes can answer `100006` after they land**: on H122-373 the radio
  accepts the payload and the POST still returns an undefined code. The verdict
  comes from reading `net/net-mode` back, never from the code; routwatch waits
  one grace period and then says what the device reports. A `100006` with no
  change behind it is reported as a failure.
- **5G per-field metrics can be empty**: on some firmware the `nrrsrp`, `nrrsrq`
  and `nrsinr` readings stay blank even with ENDC active, while `SignalIconNr`
  (0–5 bars) and the ENDC flag keep arriving. The signal panel then shows the bars
  and says which `nr` fields did arrive (`nrearfcn`, bandwidths, rank, BLER, CQI,
  TX power) rather than inventing dBm; it switches to the full gauges the moment
  any one of `nrrsrp`, `nrrsrq` or `nrsinr` carries a value. When the signal
  panel is wide enough for two legs (a 120-column terminal is, a 100-column one is
  not), the LTE anchor's gauges stay in view instead of the NR view hiding them:
  beside the NR gauges or the list of NR fields in even halves, and with the bars
  alone the bars sit on the LTE heading, which gives the LTE gauges the full width.
- **A partial NR reading is kept**: any one NR tag with a value (an uplink MCS or
  an uplink frequency is enough) keeps the `nr` block, and every tag the firmware
  left empty stays empty. A read whose NR tags are all empty, as in the H122-373
  capture the parser tests pin, still has no NR block.
- **The radio history keeps NR RSRP and NR SINR, not NR RSRQ**: the snapshot and the NR gauges
  show an NR RSRQ the firmware sends, but the timestamped radio history the
  shared statistics, the events and the charts read holds the LTE RSRP, RSRQ, SINR and RSSI and
  the NR RSRP and SINR only, so no window statistic or chart exists for NR RSRQ.
- **A frequency keeps its 100 kHz step**: `dl_mhz` and `ul_mhz` stay whole MHz, and
  when the firmware sends kHz (`1812500kHz`) the snapshot also carries `dl_khz` and
  `ul_khz` with the exact value. A frequency sent without a unit has no kHz field.
- **Four ranges, four jobs**: a SINR, RSRP or RSRQ value is judged against these,
  and they are not interchangeable.
  1. *Reporting range of the standard*, the widest value a UE can signal:
     LTE RSRP -156 to -44 dBm, RSRQ -34 to 2.5 dB (extended range), RS-SINR -23 to
     40 dB (ETSI TS 136 133 V19.6.0, clauses 9.1.4, 9.1.7, 9.1.17.1); NR SS-RSRP
     -156 to -31 dBm (L3), SS-RSRQ -43 to 20 dB, SS-SINR -23 to 40 dB (ETSI TS 138 133
     V19.6.0, clauses 10.1.6, 10.1.11.1, 10.1.16.1). RSSI has no reporting range on a
     licensed carrier, so routwatch applies none to it.
  2. *What the reference router sent*: on the H122-373 (11.0.2.21), 4320 minute rows
     from 2026-11-21 to 2026-12-15 spanned RSRP -113 to -95 dBm, RSRQ -14 to -3 dB and
     SINR -5 to 10 dB, all LTE.
  3. *What routwatch accepts* (`RADIO_ACCEPT_RANGE`): the union of both reporting
     ranges, RSRP -156 to -31 dBm, RSRQ -43 to 20 dB, SINR -23 to 40 dB, so no value a
     UE may report is refused. A value outside is counted in the radio sample
     (`out_of_range`) and enters no average, peak, median, chart, `compare` verdict or
     speed-test context, and a sweep CSV refuses it with its line number; the snapshot
     and the signal log still show what the firmware sent.
  4. *Classification bounds*, the good, fair and poor cuts of the gauges: RSRP -80 and
     -100 dBm, RSRQ -10 and -15 dB, SINR 20 and 10 dB, RSSI -75 and -95 dBm. These are
     display bands, not limits, and say nothing about whether a value is valid. They
     live in one place (`src/radio.rs`), which the theme paints, the Signal gauges
     and the help's Metrics section draw, and the advisor and the antenna class read.
- **LINK · PHY bars show a spec domain, not a verdict**: the Signal tab draws MCS
  over 0 to 28, CQI over 0 to 15 and UE transmit power over -40 to 23 dBm (power
  class 3) for each leg it has, when the screen leaves the signal graphs their
  rows. Every bar of the panel has one width and starts at one of two columns.
  Index bars (MCS, CQI) use the accent colour and transmit
  power bars the palette's value colour; the empty part of a bar is a thin floor
  in the dim colour, and the label names every bar, so the colour adds nothing a
  reader needs.
  With NSA and an NR PHY value, each leg takes a column with one row per metric,
  which makes the panel taller; when the graphs cannot spare the rows it shows the
  LTE leg alone. A value outside its domain prints its number with no bar: an
  uplink MCS of 29 to 31 is a redundancy version, not a higher modulation. PUCCH
  power is read from the same `<txpower>` text as PUSCH (H122-373 on 11.0.2.21,
  captured 2026-10-21 and 2026-11-22); on firmware that sends another shape it
  shows `-`.
- **A weak CQI is a reading, not a cause**: the signal panel prints `CQI 6 weak`
  and below, the number alone at 7 and above, and `-` when the firmware sends
  none (127 means none and is dropped at parse). The cut is a fixed 6 and is not
  tuned per model: both sides carry the number, so a wrong cut would mislabel a
  value but never hide it, and the label never states why the value is low.
- **The budget counts from a baseline, and says where its number came from**: the
  bar compares your `budget_gb` against traffic measured since the baseline
  (`b` moves it, and it moves itself at the start of each billing cycle read from
  `monitoring/start_date`). When the firmware answers
  `monitoring/month_statistics`, the number is the router's own month counter;
  otherwise it is the lifetime counters, so it survives a reboot but not a
  counter clear. The per-day ledger behind the usage table only counts while
  routwatch runs, a gap over five minutes or a counter that went backwards is
  marked as a hole rather than spread, and the
  panel prints how many days it covers.
- **A baseline the program takes mid-cycle does not hide the router month**: the
  first start, a switch between the lifetime and the month counter and a new
  router all move the baseline to the counter as it stands, so the figure since
  the baseline starts at 0 B while the router month counter already holds the
  cycle. When the source is the month counter and the baseline is not its zero,
  the verdict is judged on the router month: Traffic, the dashboard, the 80% and
  95% log rows and `routwatch budget` (text and `--json`, `over` included) give
  one answer, name the source (`router month, whole cycle` in the TUI, a
  `router month ... the whole cycle` line in `routwatch budget`), print the
  percent uncapped and rounded down with the amount over (`119%`,
  `19.00 GiB over` in the TUI), and keep the figure since the baseline on its own
  row. The bar stops at 100%; the text does not, and 100% is already over. A
  baseline set by hand (`b`) is your own window: it is judged on its own figure
  and no cycle figure replaces it until the next cycle. With the lifetime
  counters there is no cycle figure to compare, so only the figure since the
  baseline is shown. `budget --json` gains `cycle_bytes` and `cycle_percent` only
  in that case, and `cycle_ended` when the last sample's cycle is over.
- **A failed month read is not a new reading**: the counter is held on screen,
  with the time it was read, so the ledger's `as_of` and the report do not date
  the held figure as fresh.
- **`budget_gb` is binary**: the value is multiplied by 1024³ and always was, so
  `100` is 100 GiB (107,374,182,400 bytes). The TUI prints `KiB`, `MiB`, `GiB`,
  `TiB` for the same 1024-based figures it printed as `KB`...`TB` before, and the
  `routwatch budget` text prints `GiB` with two decimals, the amount and its
  share both rounded down and the share never capped, so a 100 GiB budget reads
  the same number twice; the Traffic tab rounds a byte figure to the nearest
  hundredth, so the two can differ by 0.01 GiB. The `status` text, the
  JSON keys and the Waybar tooltip keep their `GB` words so scripts reading them
  see no change. Rates stay decimal bits (`Mbps`).
- **The budget report is arithmetic over the ledger, and says how much of the
  window was watched**: `routwatch budget` reads `$XDG_DATA_HOME/routwatch/usage.json`
  once, opens no router session and needs no config file; with no config the
  100 GiB default is printed as a default so it cannot pass for a configured
  limit. The pace divides the bytes used since the baseline by the whole window
  since it: the counters are the router's, and the router keeps counting while
  this machine sleeps, so a gap hides watching, not traffic. The window clipped
  by the gaps the ledger marked is the watched time, so coverage is stated rather
  than assumed: `measured` at nine tenths of
  the window, `thin` from half, `insufficient` below that and for a zero window.
  There are two waits, on purpose: `routwatch budget` prints no pace under
  `insufficient` or under ten watched minutes (it is asked for a number and says
  how thin it is), and the Traffic tab waits for three watched days before it
  prints a pace or a run-out date (it is on screen all day, where a first-hour
  pace would read as a forecast). The Traffic panel prints the same two facts,
  and only on a screen tall enough to keep its reset row.
- **A crossing is reported once per cycle**: the observation log gains one
  `budget` row when the budget's figure (the one the verdict above is judged on)
  first reaches 80% of `budget_gb` and one at 95%,
  with the bytes used, the limit and the coverage in the row. Both flags are
  persisted, so a restart does not repeat a crossing it already reported, and
  every path that moves the baseline (reset, cycle rollover, source change,
  counter clear) clears them so the next cycle can report again. A preview frame
  and a one-shot command write no such row: they carry no ledger path and are
  read-only by design.
- **The pace baseline survives a restart but not a downgrade**: the source total
  the last sample read is persisted with the rest of the ledger and refreshed on
  the same cycle as the sample time, so after a crash the first read works from a
  baseline one cycle old and its `used` figure can be stale by that much. An
  older build loads the same file, does not know the field and drops it on its
  next save, so going back to 0.9.3 and forward again restarts the pace from a
  zero baseline. The contract version stays 1 on purpose: the file must keep
  reading in both directions, and a lost baseline is the stated cost of that.
- **Reports are redacted unless you ask**: `e` writes `0600` Markdown in a `0700`
  directory, with every field `snapshot --json --redact` hides hidden (IMEI,
  serial, WAN IP, MACs, SSIDs, the router's LAN address and the DNS resolvers among
  them), because these files get pasted in public. `report_identity`, `--report-identity`
  or `i` in the settings overlay writes the full version, and a report never
  overwrites another.
  The month counters are traffic totals, not identities, so they survive
  redaction on purpose.
- **`auto` theme is best-effort**: it reads the running desktop's published colours
  and falls back to `terminal`. The default is still `terminal`, so no machine
  changes appearance unasked.
- **Dashboard panels**: METRICS, DEVICES and EVENTS are placed first; SIGNAL MAP,
  THROUGHPUT, COUNTERS and FRESHNESS join as rows and columns allow. A taller
  terminal never lists fewer devices, and the map and THROUGHPUT share one
  time axis wherever both are drawn.
- **Small terminals**: the frame degrades in a fixed order instead of clipping. The
  tab bar disappears entirely below 12 rows (measured: 100x11 has none), and
  becomes the position and `Tab next` (`1/N Dash · Tab next`, N the number of tabs)
  below 85 columns; below 60 columns the status line keeps one fact plus the keys,
  below 34 only the keys; the
  dashboard is one column under 130 columns, two from 130 and three from 200,
  and sheds its optional panels first; below 24x6 the frame names the minimum it
  needs instead of drawing.
  A tab that cannot draw itself says so in the room it has: the notice names the
  tab and the key that leaves it when it has 39 cells to print in, and shortens
  to `too small - press V` below that rather than ending mid word.
- **A retired graph style loads as braille**: `dots` and `bars` drew braille
  cells with a colour ramp, and the ramp assumed a dark terminal on the six themes
  whose background is `Reset`. Both names now resolve to braille, the series is
  one flat colour, and the file or script that named one is told once
  (`graph dots retired; braille`) instead of failing. A value this build
  never drew is refused with the two it takes, braille or ascii.
- **One renderer draws every plot**: `ui::chart` owns the braille area, the
  mirrored pair and the axis. `ui::widgets` no longer carries `spark` or
  `spark_scaled`; a panel that wants a trend calls `chart::spark_auto` (auto
  ceiling) or `chart::spark_lines_scaled` (a fixed, possibly negative domain such
  as RSRP).
- **A sample is one cell wide**: the mirrored plot is right aligned at one
  braille cell per sample and never stretched, so the bars keep their width as
  the session fills. A history longer than the panel is bucketed per cell with
  the maximum of that bucket, so a spike never widens a bar. A panel too narrow
  for three ticks prints only the window start and `now`.
- **A trend fills the rows it is given**: `chart::spark_lines` draws a braille
  plot of whatever height the caller passes, so a three-row slot in the speed
  panel uses three rows instead of clamping to one and leaving two empty.
- **The DNS write rewrites the whole DHCP document**: `/api/dhcp/settings` is a
  whole-document endpoint, so routwatch reads it immediately before writing and
  echoes every field back, changing only `PrimaryDns`, `SecondaryDns` and `DnsStatus`. A
  setting changed from the web UI in the same second is overwritten. `dns --reset`
  writes the router's own LAN address into both slots, which is how the box
  reports itself at rest; the panel calls that state `router as resolver`, not
  "automatic", because the router answering DNS is what `DnsStatus` means here.
  `DnsStatus` is sent as `0` with two typed servers and `1` when the router answers, the
  pair the H122-373 web UI sends (`js/dhcp.js`, read 2026-12-24). A document without the
  element gets none. The read-back judges the two addresses: when they land and
  `DnsStatus` does not, the result is a success that opens with `may not survive a
  restart`, and the other value is never tried. The H122-373 hides this setting, so the
  behaviour is guarded by the mock tests in `src/write.rs` and unverified on a real device.

- **A firmware without the DHCP DNS row is refused, never attempted**: the live
  H122-373 answers `dhcpsdns_display=0` on `/api/dhcp/feature-switch` and silently
  drops `DnsStatus`, `PrimaryDns` and `SecondaryDns` from an otherwise accepted
  document. That was observed for v0.4.5; the record does not say whether `DnsStatus=0`
  was tried, so it describes that write, not every possible one. routwatch reads that
  flag before writing and stops with "nothing was sent"; the snapshot carries
  `editable: false`, so the DNS tab, the dashboard panel and the confirm modal say
  the setting is absent instead of offering it, and `d` opens no form there. Where the
  setting is offered, the TUI takes the pair in a form (Primary and Secondary, prefilled
  from the router): Review checks two IPv4 addresses and opens the confirm modal, and only
  `y` with `--allow-write` sends it. A router that does not answer the
  endpoint at all is still attempted: a missing flag is not a no.
- **A Wi-Fi radio write echoes the whole switch document**: `wlan/status-switch-settings`
  lists every radio by `index` and a TR-098 `ID`, never by band, so the CLI, the
  Device rows and the keys name a radio by its index and do not guess which band it
  serves. The write sends the document back with one `wifienable` changed, refuses a
  document it cannot read exactly, and is verified by re-reading the radio list.
  On the reference H122-373 (11.0.2.21, 2026-12-04) radio 1 was switched off and
  back on from Ethernet: each POST was accepted and the first read-back already
  showed the new state, with no restart element in the body. The body shape and the
  read-back are guarded by the mock tests in `src/write.rs` and `tests/wifi.rs`.
  Switching a radio off drops its Wi-Fi clients, and switching off the only radio
  that is on drops all of them; how long a client takes to rejoin is unverified.
- **The guest network has no switch**: `wlan/multi-basic-settings` answers on the
  H122-373 with its key fields empty, so echoing that document could write an empty
  key. Nothing writes it until a device test shows the key survives.
- **Cell lock is not offered on the reference firmware**: on H122-373 (11.0.2.21,
  2026-12-04) `net/net-feature-switch` reports `lock_freq_switch=0` and every lock
  path tried answered `100003` inside an admin session, so routwatch has no lock
  write. The Device tab and the Align context say "not offered by this firmware"
  when the flag reads `0`, and nothing when the firmware does not answer.
- **The Align tab reads the extras**: its first visit reads the same extras as the
  SMS and Device tabs (SIM, data switch, inbox, radios, the cell lock flag), which
  includes one inbox request.
- **No router-side throughput endpoint**: the H122-373 (HUAWEI 5G CPE Pro 2) WebUI
  `6.0`, whose `/js` bundles are dated 2024-04-02, carries no speed or bandwidth
  test (checked 2026-11-15: the four bundles mention only Wi-Fi channel width and
  VOIP speed dial, and `/api/device/information` is still `100003` from a bridge
  without a session). The speed test is host-side by necessity: it measures the
  path through this machine, never the WAN link on its own.

- **The privacy audit is read-only and says so where it cannot answer**: `privacy`
  issues `GET` calls only (`the_audit_never_posts` holds it) and prints the code a
  refusal carried instead of reading silence as "off". TR-069 is not exposed on
  the H122-373 (WEBUI 11.0.2.21, measured 2026-11-17: `ntwk/tr069`,
  `device/tr069` and `security/tr069` all answered 100003), so the report declares
  that and the DNS check names both sources, because the server DHCP advertises
  and the server the link reports are different facts. Whether the web UI needs a
  password over WLAN is not a field this firmware exposes: the check prints
  `unknown` rather than a pass.

- **A privacy drift needs two reads, and a baseline you saved**: `privacy --diff`
  compares the live audit with `$XDG_DATA_HOME/routwatch/privacy-baseline.json`
  (0600, written by `privacy --save`). A check counts as drifted only when two
  reads agree on the new value: one read of a document this firmware answers from
  a flaky tail is a rumour, not evidence. A refusal is never a change, and
  `unknown` is never folded into `off`; a check that is missing from a read says
  nothing. `--diff` exits 1 when it reports a drift, so a script can act on it.

- **An incident is a window, never a cause**: `incidents` derives windows from
  the observation log, the signal log and the speed history, all read from
  `$XDG_DATA_HOME/routwatch/`. It reads no clock and writes nothing, so the same
  logs always give the same list. Confidence is the count of rows that agree
  (1 low, 2 to 3 medium, 4 or more high), not a probability.

- **The ordering limit is derived from the samples around the incident**: two
  events can be ordered only if the signal log brackets both of them, and only if
  the widest gap between those samples is narrower than the distance between the
  events. The incident prints that gap as the smear it used, so the number moves
  when the cadence moves: at the radio tier's measured cadence it lands near a
  second, and at the one-row-a-minute fallback it runs to a minute. When the log
  does not bracket both moments, the order is `unknown` and no cause is named.

- **An incident reads the logs as they are**: a missing log is an empty log, not
  an error, and a recovered fault is a row but never an incident. `report
  --incident <id>` prints the window and its rows; `--redact` (before the
  subcommand or after `report`) hides every detail line there and in `incidents
  list --json` and `incidents show`, because an error string can carry a host or
  an address.

- **The dashboard names an incident the same way the CLI does**: the `EVENTS /
  ERRORS` panel shows the newest incidents as an id, a row count, a confidence
  and `no cause`, so the frame never claims more than `incidents list` would.

- **`privacy --watch` holds one session and does not re-login**: it reads the same
  audit every N seconds (10 at the smallest) and prints a line when a drift
  settles. A router reboot or an expired session shows up as `unknown` rows, which
  are not drift, so a watch left running reports nothing rather than inventing a
  change. Restart it after a reboot. It reads only; no privacy setting is written
  by any of these flags.

- **The watch is a read, and the revert is a question**: `--watch` holds the
  session open for the requested seconds and reads `monitoring/status` every five
  seconds; it writes nothing on its own, and the window ending leaves the mask as
  applied. The revert is offered once after a minute of no state and no address,
  and taken only on a `y`, because the tool cannot tell a band it dropped from an
  ISP that went away. A session the radio restart dropped is signed in again once.
- **The speed test measures this host, not the router**: the transfer runs from
  this machine through the CPE, so the number includes the local Wi-Fi or LAN
  segment, and it is a single plain-HTTP stream rather than the sum of every
  flow. A window shorter than three seconds is printed as a ramp-limited
  estimate, because TCP has not reached its rate yet. The endpoints are third
  party (`speed.cloudflare.com` by default), so they see this host's address, and
  the bytes are counted by the router's own month counter: the usage panel moves
  by the test size (60 MB down + 10 MB up with the default bounds). Router polls
  can time out while the link is saturated; `P` pauses them, and a poll that fails
  during a test is backoff, not a gap in the history.

- **An unmeasured field stays empty in a saved run**: the loaded ping competes with
  the transfer it is measuring, so the rate it sits beside is a floor, not a
  ceiling. The `SPEED` panel lists that loaded ping next to the ping measured
  before the transfer started, so the bufferbloat the load itself adds is
  readable beside the rate instead of being left to the reader to infer. A run
  that spent bytes and then failed is saved with `status: partial`
  and marked `*` in the panel: the numbers are real, the window is short. A row
  from the CLI has no ping columns (`-`), and no row is written for a run that
  spent nothing. The panel shows ten rows and the file keeps two hundred; at
  `100x30` all ten fit, and at `80x24` it says `4 of 10` rather than pretending.

- **`scan` ranks this host's path, not the link**: the speed test runs from the
  machine routwatch sits on, through the CPE, so a VPN or a second interface in that
  path measures itself. The run refuses to start when the default route and the
  router's interface differ, and `--ignore-route` is the explicit way past that
  check. One measurement per set is also one sample: a set that wins once has won
  once, and the tables say `measured`, not `best`.

- `[app].verify_secs` (default 20): how long a band or DNS write is re-read before it
  is called a failure. The H122-373 publishes the new mask after its radio restarts,
  and one read at 1.5 s measured a landed switch as a failure.

- **A renew that keeps the same address is not a failure**: `ip renew` reads the
  address, drops the data connection, brings it back and watches. The ISP may hand
  the same lease back, and that is reported as unchanged with exit 0. The address
  itself never enters the events log. Measured on the reference H122-373 (device
  string `WL1H122M`, firmware 11.0.2.21(H329SP1C7002)), 2026-11-23: five runs with
  `--allow-write`, the link down and back in 2 to 4 seconds each, the same address
  back in all five. `LinkDown` and `NoAddress` are still covered by the mock only.

- **The signal log can stop without a word**: every command that collects appends at
  most one row a minute to `$XDG_DATA_HOME/routwatch/signal-history.jsonl`, and a write
  that fails never fails the command the user asked for. The common cause is the
  sidecar lock being held by another routwatch, which is why a gap in the log is read as
  "no sample", not as "the link was down". The lock is tried three times, 5 ms apart,
  before the sample is skipped: a trim takes 131 ms and is not chased, while a holder
  that lasts only milliseconds is gone by the second attempt.
  `ROUTWATCH_DISABLE_SIGNAL_LOG=1` turns the log off for scripts that read every second,
  and turns the cells catalog off with it: both are background records of the same read,
  so one switch silences both.

- **The read timing log is off unless asked for**: `ROUTWATCH_TIMING_LOG=<file>` makes the
  live worker append one line per scheduled read: milliseconds since the worker started,
  the tier, the stage, the endpoint names, the deadline, how late the read began, how long
  it took, the p95 of that stage's failed reads (`fail_p95_ms`, 0 when none) and a result
  class (`ok`, `held`, `deferred`, `refused`, `busy`, `network`, `http`, `auth`, `parse`,
  `error`). `held` is a stage whose read failed and kept the last value on screen. It carries no response body, address, token, credential or
  device identifier. The file is created with mode 0600 in a directory that must already
  exist. Once it reaches 4 MiB the next line first moves it to `<file>.1` (replacing the
  previous one), so the two files hold at most 8 MiB plus one line. Unset or empty,
  nothing is opened or written.

- **An unreadable traffic counter is shown, not trusted**: a missing download or upload rate
  reads `n/a` and sets `dl_rate_missing` or `ul_rate_missing` in `status --json`, and a
  missing lifetime total reads `n/a`. An unreadable session counter reads `n/a` in the
  TUI, `status` and the Waybar tooltip, while `status --json` keeps `session_dl_bytes` and
  `session_ul_bytes` numeric with 0 and has no flag for them. An unreadable month counter
  reads "counter not read" in Traffic until a figure has been read; after that the last sound
  figure stays on screen and in the budget, held: a manual budget reset is refused until
  the next month read answers. `status --json` then carries
  `quota.month_missing: true` with placeholder month figures. None of these move a usage
  baseline or a router-switch baseline, book traffic, or allow a manual budget reset.
- **The slow tiers are read in stages**: the client list and the device details are each
  split into a few reads that start right after a radio read. A second or third stage joins
  the same radio period only when its measured p95 plus 500 ms still ends before the next
  radio read, so a slow answer does not delay the next signal read on its measured history.
  A stage with no answered history waits for the next period. A failed stage's duration is
  not used for that judgement. At the longest refresh (10 s) the cadence is still coarse: a
  synthetic model of the scheduler puts the client list at most about 51 s apart and the
  device details about 70 s apart (DOCK evidence, not measured on a router).
- **A Refresh restarts a half-read tier once**: a Refresh drops a client or device tier
  read before it, so nothing read earlier merges into the answer. Further presses change
  nothing until both slow tiers have started a read after it (at most one device cadence),
  so a held key cannot restart them for ever.
- **A failed client list keeps its read time**: each device is dated by the read of its
  own list (Wi-Fi or cable). A list that failed keeps the previous read time, and the
  read counts as unknown for its devices.
- **Recordings name the lists a read could not answer**: a frame carries an `unread` list
  when one was missing, so `replay --json` tells a failed client read from an empty one. A
  recording made before this field replays every list as answered. Replay does not feed
  the client presence ledger, so the replay TUI shows no presence history either way.

- **The signal log keeps three days and trims itself by rewriting**: the cap is 4320
  rows, one row a minute, because the drift guard compares today against two complete
  previous days. A trim rewrites the file through a 0600 temp file and a rename;
  measured 2026-11-22 on this machine, trimming 4380 rows to 4320 took 131 ms and
  turned 813 KB into 802 KB, once a minute at most while the log is over its cap. A
  trim keeps each row's own version: a v1 row stays v1 and keeps its `None` fields.

- **A row states the contract it was written with**: rows are v2 and carry the
  downlink and uplink earfcn as numbers plus the transmission mode. A v1 row still
  reads, with those fields `None`: a legacy row is dated, not damaged, and a reader
  that needs the cell key skips it rather than inventing one. A row from a newer
  version is refused with one warning, printed by the TUI and by `history --signal`
  and `antenna worth` alike, so a skipped row is never a silently shorter log.

- **The drift guard cannot judge before two complete v2 days**: it compares
  today's best SINR on one cell against the median of the previous days' best,
  and it needs at least 60 rows a day, so a day the router was off is skipped with
  a note. Today must hold six hours of sampled minutes: each distinct minute of that
  cell counts once, never the span between its first and last row, because a day with
  two reads seven hours apart is two minutes of coverage. Below that it is still
  collecting and says so, naming the span beside the samples, in place of a verdict.
  The alert threshold is 4 dB: three days of this H122-373 measured a daily spread of
  3 dB (2026-11-22, 80.55 h on one cell, SINR std
  1.20 dB), and an alert that fires inside weather is an alert nobody reads. Rows
  without an earfcn and a pci are v1 rows: they are counted and never judged. A
  pci change inside one earfcn is another cell, so it is reported as a change and
  kept out of the drift number.

- **The antenna judgement reads the link, not the shopping list**: `routwatch
  antenna worth` prints one class per cell from the saved log: signal-limited
  (RSRP below -100 dBm, the gauges' poor cut), interference-limited (RSRP fair or
  better and SINR below 10 dB, the gauges' fair cut), not-signal-limited (both
  fair or better) or insufficient (under 30 rows). RSRQ is shown and kept out of
  the class, because cell load moves it and no antenna does. Throughput is not
  used to classify: three speed runs at one position and constant RSRP -96.0 dB
  moved x1.69 on 2026-11-22, so one row cannot place a lever. The command writes
  nothing and needs no router.

- **The observation log records changes, not attempts**: band and DNS writes,
  IP renewals, the WAN going down and coming back, a tier read that failed, and
  the signal crossing into poor or out of it are appended to
  `$XDG_DATA_HOME/routwatch/events.jsonl` (0600, one row per line, 2000 rows kept
  by compaction). Each row is stamped with the moment its tier's state was
  observed, never with the clock of the write, and a link that stays poor for an
  hour writes one row. A refused or busy read is a row; a retry that succeeded is
  not. The address a renew produced is deliberately not a field: the log is not a
  place a WAN IP may live.
  A transmission-mode change on a cell that stayed is a row too, and only the
  TUI worker writes it: the row is a comparison with the previous read, and a
  one-shot `status` or `snapshot` keeps no previous read. The new value must be
  read twice in a row before it counts, and a read that names a different cell
  resets the baseline instead of reporting one.

- **The screen is polled, never pushed**: measured 2026-11-19 on the H122-373
  (WEBUI 11.0.2.21), seven stream candidates (`websocket`, `ws`, `events`,
  `webserver/events`, `notification`, `sse`, `event-stream`) all answered
  `100003 ERROR_NO_RIGHT`, and `user/state-login` serves a document, not a
  stream. Polling is the ceiling: no screen can be fresher than one read.
- **The client inspector is the 30 s client read, not a faster one**: the pane
  under the client table shows the six fields `wlan/host-list` carries (name, IP,
  MAC, band, SSID, time associated), the age of that read, and names the columns
  this firmware does not send (per-client traffic, per-client signal, per-client
  uptime) instead of printing a zero. No per-client detail endpoint exists on the
  H122-373 (`PROBE` carries none and the WebUI's host list is one document), so an
  inspector cannot be fresher than the tier: measured 2026-11-19, `wlan/host-list`
  p50 1191 ms, p95 2297 ms, and the pane says how old its data is.

- **Wired hosts come from a second document**: `wlan/host-list` lists Wi-Fi
  clients only, so the client tier also reads `lan/HostInfo` and keeps the rows
  with `Active` 1 and `InterfaceType` Ethernet. Two samples on the H122-373,
  2026-12-06: 533 ms and 583 ms (two reads, so no percentile is claimed). The
  dashboard client count stays the Wi-Fi count; the Network tab names both.
- **Reads are grouped by how fast this firmware answers them**: signal, status
  and traffic on the refresh period, `wlan/host-list` and `lan/HostInfo` every
  30 s, and the ten
  static documents (device, net-mode, DHCP, SMS count, month counters) every
  60 s. Measured 2026-11-19: `wlan/host-list` p50 1191 ms, p95 2297 ms, the
  worst observed gap 2860 ms - a slower cadence does not shorten that gap, it
  makes it fall half as often, so the client panel can be up to about three
  seconds behind and often is.
- **The signal read is bimodal on this firmware**: 60 reads measured p50 457 ms
  and p95 1575 ms, with nine over 800 ms, clustered near 450 ms or near
  1500 ms. A single screen cannot promise better than that tail, whatever the
  timer says.
- **A slow read delays the next poll and never stacks**: there is one collection
  thread, and a tick that overruns its deadline is not replayed, so a 1.6 s read
  at a 600 ms period means one sample per 1.6 s, not a burst of catching up.
  The default period is 600 ms for that reason: a 30 s soak at 500 ms carried
  132 reads with no busy code and no re-login.
- **Window counts and gaps are measured on answer times**: each radio read is
  stamped when the router answered it, and the next read is scheduled from the
  start of the previous one. A read that answers slowly therefore leaves a
  longer silence before its own stamp without any read being skipped: the
  Signal COVERAGE line can say 100 % and still list gaps (an answer-to-answer
  silence over 1.5 periods). For the same reason a trailing window can hold one
  read more than the period promises, when the oldest read in it answered more
  slowly than the newest: the Traffic RATE table then prints `151/150`, an
  observed count, and the Signal line prints the larger of the two as both
  figures (`151/151`). Neither count is clamped or padded.
- **The frame is redrawn on a change, not on a timer alone**: a snapshot event or
  a key press asks for a frame, and a one second pulse keeps the age text moving
  when nothing else arrives. Repainting identical cells at the poll rate was pure
  terminal work.
- **A key press draws in the pass that reads it, and a burst costs one frame**:
  the loop drains every event already waiting, marks the app dirty once, and
  draws before it sleeps again. Measured 2026-11-22 over a PTY on 120x34 and
  240x60: key to first byte p50 0.3-0.5 ms, p95 1.5 ms, against p50 400 ms and
  p95 601 ms at 120x34 with a 600 ms refresh before the drain landed (p50
  802 ms, p95 1002 ms at a 2000 ms refresh). The one second pulse is for the
  age text and never releases a key.
- **Keys do not wait for the snapshot**: the collection channel is read with
  `try_recv`, so a silent or slow worker never holds input, and the 30 s client
  read is a data delay, not a keyboard delay.
- **Browsing a list is memory only**: `j`/`k` move a cursor over rows that are
  already in the snapshot. No request and no file read happens in a key handler;
  the two disk touches on the UI thread (incidents every 60 s, the usage ledger
  every 30 s) are timers, not keys.
- **The first frame goes out before the startup reads**: the frame is drawn as
  soon as the terminal is set up, then the usage ledger, the history ring and the
  incident list are read (measured 2026-11-22 on a full ledger: 32 us, 123 us and
  2.65 ms, 2.8 ms in all), and only then does the loop start. A panel with no
  snapshot yet says "collecting the first sample…" and keeps every field as `-`
  until data arrives, so nothing on screen is invented. Measured over a PTY at
  120x34: the first key after launch went from 951 ms to 0.3 ms with a 0.4 s
  settle, because the key no longer queues behind the boot path.
- **There is no clear-all at startup**: `Terminal::clear` asks the terminal for
  its cursor position before it clears, and a bare PTY never answers that query,
  so the call costs crossterm's 2 s read timeout before the first frame.
  Measured 2026-11-22: a raw clear-all escape 0.0 ms, `Terminal::clear` 2000 ms,
  and the whole boot 0.9 ms once it was dropped. The call was redundant anyway,
  because the first draw on a fresh alternate screen paints every cell. A real
  terminal answers the query at once, so the 2 s is an artefact of a terminal
  with no responder; a resize still clears, where the buffers really are stale.
- **The client order is derived once per change, not per frame**: the tab keeps
  a cached order of client indices keyed by a fingerprint of the client list and
  the active sort, so `j`/`k` and a redraw reuse it. The row loop used to call
  `selected_client()` per row, which re-sorted the whole list per row. Measured
  2026-11-22 with 40 clients on a release build: a 120x34 frame fell from p50
  608 us to 228 us and a 240x60 frame from p50 1018 us to 469 us, and the cost
  no longer grows with the number of clients.
- **The periodic UI work is two small timers and nothing else**: the incident
  list is re-read and re-derived every 60 s (measured 2.4 ms, twice, at 60.1 s
  and 120.1 s) and the usage ledger is written every 30 s when it is dirty
  (measured p50 0.5 ms, p95 0.7 ms, max 1.9 ms on 31 day buckets). A 156 s window
  at 120x34 and a 600 ms refresh carried 240 key samples with p99 1.0 ms and max
  1.05 ms after the first key, so no spike lands on a key press. There is no
  disk thread: a second thread would buy 2.4 ms every 60 s and cost a thread.
- **Every timing number here was measured inside a PTY**: the probe owns the
  pty, sets its size, and reads the bytes the app writes. It cannot see a
  compositor or a transparent terminal, so nothing here describes the owner's
  own desktop; whether the screen feels immediate there is his call after he
  installs the build.
- **A wide terminal costs bytes, not milliseconds**: a full repaint measured
  6.5 KB at 120x34 and 12.2 KB at 240x60, and key to first byte was the same at
  both sizes, so the write itself is not what a slow terminal makes you feel.
- **The age is shown per group**: `signal 0.6s · clients 12s · device 41s` in the
  header, because one age for the whole screen could not say which read was late.
  Narrow terminals fall back to the single age of the last full snapshot.
- **The signal log row is stamped at the radio read**: the row written to
  `$XDG_DATA_HOME/routwatch/signal-history.jsonl` carries the moment the signal
  endpoint answered, not the moment the whole snapshot was assembled, so a slow
  client list never shifts the logged sample by seconds.
- **The tests never write your data directory.** Every test that can reach a
  persistent log points `XDG_DATA_HOME` at its own scratch directory and removes it
  on drop, so a plain `cargo test --locked` leaves `$XDG_DATA_HOME/routwatch/`
  byte-identical and creates nothing there. `scripts/gate-isolation.sh` proves it:
  a run against a sentinel directory of marker logs (which must not move), a run
  against an empty directory (which must stay empty), and, when the TUI is not
  running, a run against the real directory. The sentinel check alone can miss a
  leak, because the signal log writes at most one row a minute.

- **The capability matrix records what this firmware answered**: one state per
  endpoint, `answered`, `refused` with the firmware's code, `not served` (a 404) or
  `untested`, keyed by the firmware string and the moment it was measured. A refusal
  is recorded, never folded into "this firmware lacks the feature", and an `untested`
  endpoint never hides a feature: the matrix is a record, not a permission system.
- **A config snapshot keeps field names and salted fingerprints, never a value**:
  `wlan/basic-settings#WifiKey` is recorded by name and its presence, and the digest
  needs both the salt file (`$XDG_DATA_HOME/routwatch/config-salt`, 0600) and the
  value to be useful, which is what makes the fingerprint change detection and not
  storage. A changed secret reads as presence only. There is no restore command.
- **A config change needs two reads that agree, and a firmware difference mutes the
  rest**: `config diff` reads every endpoint twice, and a field the two reads disagree
  on is printed as `unsettled` rather than reported. An endpoint that answered before
  and refuses now is one `visibility-changed` row, not a removal. When the two
  snapshots were taken on different firmware versions the field rows are suppressed
  and the version difference is the finding.
- **Band advice is per served band, except what came from a scan**: the signal log
  records the band that was served, not the set that was configured, so the served
  ranking says so and set advice comes only from `scan --json` results passed with
  `--scans`. The two rankings are never mixed, a reading inside the derived smear is
  not attributed to either band, and a figure beside a band is associated with it,
  never caused by it. The derived smear is the 95th percentile gap between the samples
  inside the window, not the widest gap in the log: a pause of hours is absence of
  observation, and letting it mute the day would hide every real change. A window with
  fewer than two reads has no smear, and `smear_ms` is then `null` with the window line
  saying so, because a zero there would read as an order the rows never settled.
- **Band advice has four confidence levels and no write path**: `insufficient`, `low`,
  `medium`, `high`, from the rows and the measured scans, and the weakest link sets the
  whole advice. `bands advise` prints the command that would add evidence, switches
  nothing, writes no log and needs no router (an unreachable router narrows the advice
  instead of stopping it).

- **A run closes its router session on every exit path**: the client carries a
  login flag, `Drop` posts the logout while the flag is still set, and the manual
  `logout` clears the flag so nothing is sent twice. A `?`, an early return and an
  error path therefore all close the session. Drop is best effort: it sends one
  request with a 2 s deadline and ignores the answer, so on a dead network it is a
  silent no-op, which is the only failure mode it has. Measured on H122-373, software
  11.0.2.21, 2026-11-22: the firmware holds ten sessions at once and refuses the next
  login with `108003`. From an idle start the eleventh consecutive `status --json` was
  refused; in a run where a probe already held one session, the tenth. The release
  time differed between the two runs: the sessions freed themselves 259 s after the
  last read in the first, and after 90 to 150 s in the second, so no single idle
  timeout is claimed. Twenty consecutive runs after the fix
  all succeeded. Drop is skipped by `std::process::exit` and by `panic = "abort"`:
  no exit site sits inside a live client's scope and no profile sets `abort`, and a
  test fails if either changes.
- **A measured value has a colour, and colour never carries the meaning**: neutral
  measurements (durations, byte totals, message counters) are drawn in the palette's
  `value` slot as one whole value. A state keeps its state colour (good/fair/poor,
  connection state, errors and warnings), an identifier (`B1`, `n78`, an IMEI, a tab
  number) keeps the body colour in one piece, and every fact is stated in words, so a
  reader without colour loses nothing. `terminal` defers the slot to the user's
  palette and no setting exists for it yet. Each slot of every shipped palette is
  measured against the surface it is drawn on, against three stated floors: 4.5:1 for
  body text and readings, 3.0:1 for a colour that carries meaning beside a word, and
  1.5:1 for structure the eye follows rather than reads (a border, the fill of the
  selected row). A slot the terminal owns has no channels to read, so it gets no
  verdict at all rather than a false one, and the count of unmeasurable slots per
  palette is itself asserted.

- **The cells catalog stores, it does not judge**: `$XDG_DATA_HOME/routwatch/cells.json`
  holds one record per serving cell that a radio read has seen, and `routwatch cells
  list` prints them ordered by `last_seen`, newest first. That order is chronological,
  not a ranking: there is no best cell, no quality score and no throughput comparison.
  `ROUTWATCH_DISABLE_SIGNAL_LOG=1` stops the catalog as well, so a script that mutes the
  minute log leaves no cell file either.
  Measured over 80.55 hours: two serving cells, one read 1438 times and the other twice,
  and the PCI changed inside that window. A second cell with a five minute window did
  not occur, so the per-cell comparison has no measurement behind it and is not offered;
  the round that adds it needs its own measured baseline.
- **A cell is keyed by downlink ARFCN and PCI, never by PCI alone**: two carriers can
  serve different frequencies with the same PCI, so PCI by itself names no cell. When
  the earfcn text did not parse (or the firmware stayed silent), the record is keyed by
  band and PCI and carries `earfcn_unknown`: it never merges into a keyed record and two
  keyed records never merge into it. A test refuses the PCI-only key so the path cannot
  come back.
- **The catalog holds 64 cells and drops the least recently seen**: above that the
  record with the oldest `last_seen` is evicted, and the list prints a tail line when the
  stored set is at the cap. A cell that appears once and never again therefore leaves
  before a cell the machine keeps reading, which is the intended order: this is a record
  of what was served, not a survey.
- **The catalog is written once a minute, and immediately when a cell is new**: a save
  happens on the first radio read of each minute (the same pulse that writes a signal
  row) and on the first appearance of a cell, so ten reads inside one minute cost one
  write, not ten. The catalog counts its own writes, and a test pins ten samples to one
  write.
- **A sample with no signal figure records no cell**: when RSRP, RSRQ and SINR all
  arrive empty the firmware answered no measurement, which is the offline path, so
  nothing is written even if a PCI and a band arrived.
- **`best_sinr` is a whole dB**: the record keeps `i32` because that is the shape this
  round was specified with, while the signal log keeps the fraction. Reading a cell's
  best SINR from the catalog therefore loses the decimal that the log still has.
- **A cell change is a row, and it is context, not a fault**: when the serving cell key
  changes, the worker writes one `cell` row to the observation log with the key before,
  the key after, the band and the TAC the read reported, and `held 2`, because the new
  key must be read twice in a row before it counts. The first read of a cell is a
  baseline, not a change, and the row is the same key rule as the catalog: downlink
  ARFCN and PCI, or band and PCI when the ARFCN did not parse, never PCI alone. The row
  says which cell was being served and when; it names no cause, opens no incident and
  carries no RSRP or SINR verdict, and a cell change that lands with a transmission-mode
  change writes the cell row only. `routwatch cells changes` prints the rows.
- **The signal-log switch does not silence the event log**: `ROUTWATCH_DISABLE_SIGNAL_LOG=1`
  stops the minute signal log and the cells catalog. The observation log keeps recording,
  because it is the record of what happened, not a measurement series, and a switch meant
  to keep a file small is not a licence to lose the timeline. A test sets the variable and
  shows the cell row still written.
- **`compare` compares one cell with itself**: `routwatch compare --around ID` takes an
  event id and two windows of 1800 s, and every stretch between the event is compared with
  its own other side, never across two cells: a key change inside the window splits it, and
  the two halves of a split are not held against each other. A cost, not a promise.
- **A thin side is insufficient, not zero**: a side with fewer than 10 rows, or whose rows
  cover less than half the window (a row is one 60 s sample, so coverage is
  `rows * 60 / window`), prints `insufficient` with no delta at all. Coverage of exactly
  0.5 counts as enough.
- **The noise thresholds are three measured standard deviations**: SINR moves by 3.6 dB
  (3 x 1.202 dB) and RSRP by 0.7 dB (3 x 0.223 dB) before a step is called real, and a
  smaller move is `within noise`. Both spreads were measured on 2026-11-22 over 14.4
  minutes of a still link on the H122-373 (200 samples, `routwatch record --interval 2`),
  and they are declared once, in `src/compare.rs`. The median and the 10th percentile are printed,
  never the mean, because one bad sample should not move a verdict. A SINR rise with an
  RSRP fall is `mixed`, with no single verdict.
- **Download is compared only when both sides have two reads**: one speed row per side
  states no difference, and the transfer is never inferred from MCS (r -0.161 over the same
  still link, so MCS and SINR did not move together). Two events are ordered by their own
  stamps, and the smear never enters that pair: it ranks a reading against a change, and
  applying it to two events refused an order the log already holds. Two events inside the
  same second print that their order is not resolved, because the log records whole
  seconds and the pairs share the one stamp it kept. The smear itself is the 95th
  percentile of the gaps between the reads inside the compared window, taken from a
  sorted copy of it: a pause of hours outside the window cannot enter, and one lost
  read inside it cannot widen the figure to a day. A window with fewer than two reads has
  no smear at all, and the note then says the order cannot be resolved instead of printing
  a gap.
- **The Align tab averages reads, not time**: the 15 s window holds the radio reads that
  arrived in it, so a slower poll means fewer reads in the same window and a poll slower
  than 15 s leaves it empty rather than repeating the last value. The measured cadence on
  the H122-373 is 939 ms at the median and 1748 ms at the 95th percentile, so a window
  usually holds between eight and sixteen reads. The window is 15 s with its upper bound
  excluded, so its read count is arithmetic from the window and the refresh rather than a
  measurement: 8 reads at a 2000 ms refresh and 25 at 600 ms. The right edge of the strip
  is the newest read, never the wall clock, and the tab prints no "instant" or "real-time"
  figure because no reading is one.
- **The Align page is one column of boxed zones, read top down**: the verdict beside the
  measurement evidence it rests on, the SINR, RSRP and RSRQ cards, the SINR history of the
  two windows, the signal stability beside the serving cell, and the cells on file. Each
  zone is its own box with its title on the top border, and the verdict alone wears a
  thick border, because it is the one box whose content is a decision. The layout is the
  same at every width: a wider terminal widens the boxes and never adds a second column.
- **A short Align page drops whole zones, cells first**: when the body cannot hold every
  zone at its least, the cells on file go first, then the stability row, then the cards.
  The verdict and the history are never dropped, and the history takes every row the other
  zones leave, so a taller terminal buys a taller chart rather than blank rows. A zone that
  does not fit is not drawn at all: the tab never draws half a gauge or a box with no
  rows. A body under 60 columns or 12 rows says the terminal is too small instead.
- **CELLS SEEN lists the cells on file, not a ranking**: one row per cell, newest first,
  with its band, PCI, EARFCN, best SINR and when it was last seen; from 84 inner columns
  it also says when the cell was first seen and how many reads the store holds. The row of
  the serving cell is marked. When the cells do not fit, the last row says how many more
  are on file, and an empty store says the catalog fills as reads arrive. The store is
  memory read once at start-up, never while a frame is drawn, so the rows can be older
  than the session and no keystroke costs a file read. A replay lists only the cells of the
  frames played so far, built in memory from the recording: it neither reads nor writes the
  live catalog, and `preview` shows an empty list.
- **The build is named in the header from 70 columns up, and on the help's top line always**:
  a support question starts with which build is running, and a screenshot of the header
  answers it without a command. The header keeps the 34 columns it reserves for its left
  side: the version grows the brand's span and the detail beside it is given that much
  less room, so a narrow terminal drops the version and keeps the session state.
- **A long message is wrapped where it can be, cut only with a mark, and never clipped
  in silence**: in the dashboard's events pane, the Bands write log and the Device log,
  the newest entry takes up to three rows inside its panel's own row budget, so the panel
  never loses the footer that says what it is, and every older entry keeps one row with
  the ellipsis that says it was cut. The event feed cuts nothing at all: an entry wraps
  inside the box, and `Enter` opens the selected one in a detail box that prints the
  level, the age and the whole text. Each budget is the panel's inner width less the
  prefix that row actually prints, so no row is charged for cells it never uses, and the
  wrap counts display cells, which is why a message of wide glyphs stays inside its panel.
- **The dashboard's events pane takes the body width when the bottom band can afford it**:
  at 13 rows or more the band splits into a clients pane of at least 6 rows above an events
  panel of at least 7, both as wide as the body, so a message reads across the whole
  terminal instead of a side column of about a third of it. Under 13 rows the band keeps
  the side by side split, because a clients pane squeezed into 6 rows of a short terminal
  would lose the rows the events panel gained.
- **The Bands write log lives in the radio details, not on the page**: `d` opens it under the
  presets and the mask, as wide as the screen, so the router's own verdict reads on one row.
  A log longer than the screen is reached by scrolling the overlay, never cut, and its last row
  is always the footer that says it is memory only. The keys row of the write safety names `d`
  at every size, and a safety panel with room also counts the entries, so a write that happened
  is never out of sight.
- **The Bands page reads top down, monitor before control**: the serving carrier and what the
  router says about NR and a second carrier, the band matrix, the band history when the body has
  rows for it, then a rule that says everything below writes, the current and the proposed
  configuration side by side, and the write safety last. The matrix gives each band one column
  and one row per source (supported, allowed, draft, seen, serving), so an allowed band is never
  drawn as a carrier and a band a read carried is never drawn as allowed. The history takes only
  the rows the other zones leave and is gone below its floor; rows it has to spare list the
  band and carrier changes of the session, newest first, and say so when there was none, then
  thicken each band strip up to three rows. It takes no row past what it fills: on a tall
  terminal with few bands and changes, the rest stays blank under the write safety rather than
  inside a box. The serving cell gives its EARFCN its own line when the panel has a fourth
  row. A shorter terminal then drops the
  monitor whole, then the matrix, and a squeezed matrix keeps its class, band and allowed rows.

![routwatch align](screenshots/standard/10-align.png)

- **The Align tab's arrow moves only past the measured noise**: a rise of more than
  3.6 dB against the previous 15 s window reads `IMPROVING`, a fall of more than 3.6 dB
  reads `DEGRADING`, the same three-sigma bar `compare` uses. Inside that band the word is
  `HOLD HERE`, drawn as a dash rather than a slope. Each of the two windows needs two reads
  at least one second apart before it counts (`ALIGN_MIN_READS`, `ALIGN_MIN_COVER_MS`), an
  operational floor and not a field calibration: one read is a value, not an average. A
  window short of that reads `NOT COMPARABLE YET` with no arrow, and the tab says how many
  seconds of reads it still needs instead of inventing a direction. A SINR that is not a
  finite number is not a read. The peak is the best rolling 15 s average of the current
  serving cell taken from a window that meets the same floor, not a record. The serving
  cell is keyed the way the cell catalog keys it, carrier and PCI, with the band standing
  in for a missing carrier, so the same PCI on another carrier is another cell; a change
  clears the peak and says so on screen. A read without a SINR that names another cell
  retires the old verdict at once: the title names the new cell and the verdict waits for
  its first reads, so an old direction never stands under a new cell's name.
- **A stretch of more than 5 s without a read breaks the hold time and the peak**: the
  hold time counts only reads joined by stretches of at most `HELD_GAP_MAX_MS` (5000 ms,
  three reads at the 1748 ms p95 radio interval measured on the H122-373 firmware on
  2026-11-12), and a window holding a longer stretch is not a peak. A stretch of exactly
  5000 ms still joins. The refresh can be set up to 10 s, and above 5 s every stretch
  breaks: the tab can still show a direction but no hold time and no peak, and at 10 s a
  15 s window often holds one read, so the direction is often `NOT COMPARABLE YET`. This
  limit answers when evidence stops being continuous; how long the strip carries a read
  before drawing a gap (three poll intervals, below) is a separate question, and neither
  value is derived from the other.
- **A replayed recording keeps its own time on the Align tab**: each read is stamped with
  the recorded frame's time, so the windows measure the recording and not how fast it is
  played back.
- **A replay is judged at the recording's own pace**: `routwatch record` writes a frame every
  `--interval` seconds (2 by default) plus the time the read took, stamped in whole seconds.
  A replay takes the median spacing of its frames as the poll period, so the read counts,
  missed-read gaps and data integrity of Align and Signal measure the recording and not the
  refresh of the config that plays it. One long pause does not set the pace, a recording
  whose frames never advance the clock keeps the config's refresh, and a pace longer than one
  day is held to one day, so a frame with a wild stamp cannot set a period no arithmetic holds.
- **A refresh change re-judges the gaps already in the history**: whether a stretch between two
  reads is a missed read is decided against the refresh in force when the view is drawn, not
  the one in force when the reads arrived. Changing the refresh in the settings during a session
  can therefore add or remove a gap in minutes already shown, and the read counts against the
  expected reads change with it.
- **The Align strip is blocks on its own window scale, not the graph style**: the last
  30 s are drawn as block glyphs, one glyph per two time slots of that
  window and the higher read of the two. The strip's height is the SINR HISTORY box less
  its time axis and its row of raw reads, and that box takes the rows the other zones
  leave; the rows are one bar chart that tall: eight levels per row on the same slots
  and the same window, so a taller panel buys vertical resolution and never a second slice
  of time. A window whose readings move less than 0.2 dB draws one level instead of
  amplifying noise into a curve. The strip stays blocks under either `graph_style` value,
  because the plots above it are scaled to a value and this one is not.
- **The Signal history is blocks on one five-minute time axis, drawn outside `ui::chart`**:
  each column holds the lowest read whose time falls in it, so a dip shorter than a column
  survives and a peak can hide inside one. A column with no read inside covered history
  holds the read before it; a column inside a missed-read silence stays empty and the
  coverage row under the bands marks it. Each band is scaled to the range its reads cover,
  widened to a minimum span per reading, and prints that
  range at its two ends, so equal heights in two bands are not equal values. Under the
  `ascii` graph style the bands, the coverage row and the event markers use single-width
  glyphs. The coverage counter reads `N of M reads`, where M never falls below N: a run of
  reads faster than the cadence is not reported as more than whole coverage.
- **The strip samples its window into 30 data columns at most, one per second**: finer
  columns would be columns no poll can fill: the fastest refresh the session runs at is
  600 ms and the default soak above uses 2 s, so at 150 columns a column would stand for
  219 ms and most of them would repeat the value held before them. The share of repeated
  columns is unverified. A box wider than that spreads the same columns across its cells,
  each column drawn as a run of equal glyphs, so the ink always reaches ` ┤ now` and the
  newest column is always the last cell; the width buys legibility, never a finer slice of
  time. The raw reads under the strip sit on the same grid: each value ends on the cell of
  the column its moment was drawn in, the newest marked `*` on the last cell, so a value
  that collides with a newer one is left out rather than moved.
- **The strip names the scale its ink is drawn against**: the default scale is the
  smallest and largest read inside the window, so a one dB ramp and a ten dB ramp draw
  the same height and a small move is readable at all. From two ink rows up the block
  prints the high read at its top and the low read at its floor, repeats the pair in the
  zone's title, and spends one row on a time axis marking the start of the window, its
  middle and the newest read. `h` on the Align tab flips the scale to the whole SINR
  range, -10 to 30 dB, the band `SINR_RANGE` names, which answers the other question,
  where those reads sit in that band; the notice says which scale is drawn. A block of one
  row has no vertical scale to name, so it keeps the window's two ends in time on the ink
  row itself and spends no row on an axis. When the session polls slower than a column is
  wide, the title says the refresh and the seconds a column stands for, because otherwise
  the repetition between columns reads as a signal that held steady. The note is added
  only while the title fits, so a narrow column keeps the scale and loses the poll.
- **A window with no range is named, not drawn**: reads that span less than
  0.2 dB across the half minute have no shape, and a bar at half the block's
  height would claim a level the reads never reached, so the strip prints the
  value in words with the window's right end still marked, and the title says
  flat instead of an arrow between two equal numbers. A narrow panel drops the
  tolerance clause before the value, so the row is never clipped.
- **A read is held forward for three poll intervals, then the strip says it is missing**:
  the bound is derived from the refresh the session is running at, with a floor of two
  seconds, so a fast refresh cannot turn one late answer into a gap. Past it the floor row
  carries a mark of its own instead of repeating a stale value, because unbroken ink
  across an outage would say the aim is holding while the modem answered nothing. Air
  above a bar stays blank, so a mark can never be read as a value below that row's scale.
  `fixtures/align-gap.csv` is synthetic and holds a twelve second outage inside the
  window, because every other tracked sweep answers on a fixed step.
- **CQI is marked weak at six or below**: those indices are QPSK and low-order 16QAM on the
  LTE table. The firmware's 127, which means the metric is absent, is dropped by the parser
  before the screen sees it, so the word `weak` always means a measured low index.
- **What a rotating antenna does to the average is unmeasured**: no sweep was recorded on
  this link, so the tab shows the average and its direction and labels no shape as a sweep.
  A sweep reading would need its own round and its own figures. What is measured is the
  engine's response to a designed one: `fixtures/align-sweep.csv` holds 60 reads at 4 s
  intervals, flat at 2.0 dB, a 1 dB per 4 s ramp that reaches 12.0 dB at 96 s, then a
  plateau and a fall, then a cell change on the last ten reads. A test holds the arrow to
  rows 21 to 26 and 45 to 50, and the peak to 12.0 dB before the change and 2.0 dB on the
  new cell after it. The still side is designed as well: `fixtures/stationary.csv` holds
  200 reads at 4 s spacing whose SINR swings 1.202 dB around 2.0 dB, and a test holds the
  tab to `NOT COMPARABLE YET` on the first five rows and `HOLD HERE` on the other 195, with
  no arrow turned anywhere in the file. Both files are synthetic, built for the engine and
  not captured from a device. That proves the arithmetic, the deadband crossing, the reset
  and the directionless window; the shape of a real sweep, with the firmware's own update
  lag, is still what the field round has to measure.

## Dashboard, Traffic, Clients, SMS and Device layouts

- **A panel is admitted by priority, not kept by memory**: each of these tabs sizes
  its panels from what they hold and the space the terminal gives, every frame.
  A taller or wider step never drops a panel the smaller frame drew, with three named
  trades: under 130 columns the dashboard may give the freshness, counters or
  throughput panel's place to another of the three when one more fits; on a short
  terminal the step from 199 to 200 columns gives FRESHNESS's rows to SIGNAL MAP
  and THROUGHPUT; and Traffic at 105 columns may show the gaps panel instead of
  the ledger when the rows hold only one of them (gaps outrank the ledger). These
  are tests (`a_wider_step_keeps_every_panel`, `a_taller_step_keeps_every_panel`,
  `the_step_onto_three_columns_trades_only_freshness`), and a taller dashboard
  never lists fewer devices (`a_taller_dashboard_never_lists_fewer_devices`).
  There is no hysteresis: a resize that crosses a threshold and comes back lands
  on the same frame.
- **The dashboard no longer carries the radio details**: band and PCI sit in its
  head line, the radio panel is the signal map with its SINR/RSRP history, and the
  rest moved to the tab that owns it: frequency, bandwidth, TM, TAC and NR bars to
  Bands (2), EARFCN and RSSI to Signal (9), WAN address and uptime to Device (7),
  the session and total counters and the DNS row to Traffic (3), and the 5G/NR
  line to the radio details overlay on `d`. The uplink frequency in MHz is
  not printed anywhere; Bands shows the uplink EARFCN it comes from.
- **Read times exist only for a live session**: the Device tab's read-time panel
  and the freshness rows time the reads this run made. A recording keeps snapshots
  and Network data, not read times, client reads or known hosts, so a replay prints
  `not recorded` in those places instead of a zero or `not read yet`, claims no
  live session and lists no write key.
- **Known hosts are read, never recorded**: the inactive entries of `lan/HostInfo`
  fill the Clients tab's known list in a live session and are skipped when a
  snapshot is written, so a recording cannot carry a list of past devices.
- **A cable client and a Wi-Fi client fill different columns**: the firmware's
  host list gives a cable row its link speed and its address source (DHCP or
  static) but no connected time, and gives a Wi-Fi row its band, SSID and
  connected time but no address source; the missing cell prints `-`, never a
  guess. Neither list sends per-client traffic or signal, and the inspector says so.
- **The TUI ignores `--redact`**: the local screen shows what the router sent.
  `preview`, `replay`, `snapshot --json`, `dump`, `share`, `device`, `sms list`,
  `sms read`, `incidents` and `report` honour the flag; a redacted preview hides
  SMS senders and bodies as well, and prints no router address: the status row
  reads `router (hidden)`, and the Network LINK `lan` row, the Network PATH `CPE`
  hop and the Dense view's CONNECTION line read `(hidden)`; the DNS tab and the
  Traffic DNS summary print the LAN address and the resolvers as `(address N)`
  and read manual or automatic as the plain frame does. `privacy`,
  `doctor --live` and `dns` print the
  DNS resolvers even under `--redact`: those three commands exist to show the
  resolver in use, and the flag's promise names serial, IMEI, MACs, WAN IP and
  client names, not resolvers. `dns --measure` is the exception: its report is made to
  be shared, so the flag hides its servers, names and software text.

## Network measurements

What the Network sub-pages measure is in [network.md](network.md); these are its
stated edges.

- **ENDC on does not prove an NR leg**: the ENDC flag is shown as the router
  reports it, `on (reported)`. On the H122-373 (11.0.2.21, measured 2026-12-14) the
  router answered `endc` true with every `nr` field empty, so the LINK row names the
  NR connection `unknown` until the router sends an NR metric, and an ENDC change
  never produces a correlation event.
- **`dns --measure` times one server, and its split is an estimate**: the repeated name
  shows this network and the server's cache; what the new names take beyond it is an
  estimate of the lookup behind the server. A server can build the answer for a random
  name from its own cache (RFC 8198; Unbound calls it `aggressive-nsec`). When the
  median of the new names is less than 2 ms above that of the repeated one,
  `new_names_look_cached` says so, and another `--name` may help. A close or very fast
  lookup looks the same.
- **The DNS verdict is provisional**: DNS is called slow above a median of 150 ms for new
  names and above twice the network, the network above 150 ms. The limits rest on one
  measurement of one mobile network (2026-12-25). `HIGH` needs 8 answers of 10 in both
  groups and the same verdict at both quartiles; `LOW` always names its first reason, and
  under 5 answers nothing is judged. RSRP and SINR stand beside the verdict and are never
  named as a cause.
- **The network side of the verdict needs an outside target**: it is the median of 5 or more
  Latency replies from a public address, within 15 minutes of the run. The default Latency
  target is the gateway, which behind another router measures the local network only, so the
  tab then says `local reading only` and judges nothing. Probes inside a speed test do not
  count. A public IPv6 address inside the local network cannot be told from an outside one.
  `dns --measure` keeps no Latency history and always prints figures without a judgement.
- **A server that denies every name is not healthy**: when the test name itself does not
  exist for the server, the figures stay and the verdict says so instead of judging them.
- **The router comparison is careful**: a side is called faster only when the ranges from P25
  to P75 do not touch, and there is no comparison when the new names look cached.
- **The measured DNS server is read from files**: it is the first one of
  `/etc/resolv.conf`, or, when that is the stub of systemd-resolved, the first one of
  `/run/systemd/resolve/resolv.conf`. If that file does not help, the stub itself is
  measured. The system can prefer another server for a link, the C library uses at most
  three and can rotate them, and a browser can use its own, so the list names what is
  configured and not what each program asks.
- **The router is asked for DNS only when that says something new**: not when it is the
  server in use, when no config file names it, or when the config holds a host name. Its
  IPv6 address is not known here, so the router can still stand in the list as a
  gateway. A gateway that redirects port 53 answers in the router's place, and the
  report cannot tell.
- **DNS cancellation is logical**: cancelling a run stops routwatch waiting for a
  hostname and ignores the answer; the system resolver call may still finish in the
  background. Only one resolver call runs at a time, and a second one is reported
  as not measured instead of queued.
- **The recovery phase is a few idle attempts, not a verdict**: after the transfer a
  speed test sends its own recovery attempts, and their coverage says how many replied;
  the end of that window is never read as "recovered". A run cancelled during the
  transfer skips recovery, and the phase is then listed as `not measured`, never with a
  figure.
- **An older speed run keeps one loaded mean**: runs saved before the phases
  existed hold a single loaded ping that mixes download and upload. It is shown as
  `Legacy loaded` and never split between the two.
- **Overview names the source of every speed figure**: DOWN and UP say `live` only
  for the transfer that is running, `run`, `result` or `partial` for the current run,
  and `saved` for the newest saved test outside a run; the STATE card names the saved
  test. No figure is a mean over runs. The Speed & Quality page holds the older runs.
- **`routwatch record` does not capture network samples**: a frame has room for
  them, but the headless recorder writes router snapshots only, so its recordings
  replay the network pages as `Not recorded`. A replay never starts a probe.
- **Topology is logical, not a traceroute**: every node and link carries its evidence
  (this host's tables, the router's API, a probe, or an inference), and hops exist only
  after an explicit `tracepath` run on PATH; the links between hops are never observed.
  [network.md](network.md) describes MAP, HOST and PATH.
- **Correlation is timing, not cause**: lanes and events share one time axis; a
  spike next to a cell change says they were close in time, nothing more.
- **Kitty RGBA is opt-in and local only**: it needs `kitty_latency = true` and a
  local Kitty window; SSH, tmux and screen fall back to the Unicode line. Neither SSH
  nor tmux sessions were tested against a real remote host; the fallback was checked
  in simulated environments. That the image and the text share one range (floor and
  top) is held by a raster test, not by a look at a live Kitty window: unverified there.
- **A speed `result` is the transfer's own figure**: the bytes over the window the
  transfer measured. The sampled average beside it comes from the progress ticks and
  can differ from it by the bytes after the last tick; both are labelled.
- **ARM64 was checked under QEMU**: the aarch64 musl build passed the test suite in
  user-mode emulation, not on physical ARM hardware.
- **The `ascii` graph style covers plotted data only**: borders, separators and
  status marks stay Unicode, so a terminal without any Unicode font is not served.
- **Network recordings made before target numbering** hide every user target as
  `(hidden)`, which merges their streams in a replay; that cannot be undone.
- **Some tests need a router or the internet**: they are ignored by default and run
  only on request (`ROUTWATCH_LIVE=1` for the router), so CI does not exercise them.

The write path itself is a promise, not a limitation, and it is kept by a test:
reads are free, writes are confirmed and read back. The three rules are in the
README's Safety list, and the guard that enforces them is in
[`contracts.md`](contracts.md).

Back: [README](../README.md) · [all docs](README.md)
