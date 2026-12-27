# Headless

This file answers: how do I put routwatch in a status bar, and how do I read its
output from a script?

```sh
routwatch status --waybar
# {"text":"LTE ▄ -96dBm","tooltip":"Test Net (00101)\nLTE · ENDC off · 5 bars\n…","class":"fair","percentage":46}

routwatch snapshot --json
routwatch cells list --json       # the serving cells this machine read, newest first
routwatch doctor --json          # capabilities with state/reason/detail/next_check
routwatch dump --json            # every raw endpoint → routwatch-dump.json in $PWD
routwatch share                  # one file: capabilities, endpoint field names,
                                 # redacted snapshot - the ask-for-a-model document
```

Waybar module:

```jsonc
"custom/routwatch": {
  "exec": "routwatch status --waybar",
  "interval": 5,
  "return-type": "json",
  "on-click": "kitty -e routwatch"
}
```

Exit codes: `0` ok · `1` router or write failure (the real reason is printed) ·
`2` network/unreachable (the Waybar document still prints, `class: "offline"`) ·
`3` usage, credentials, config, or a local file the command cannot read.

The Waybar `class` is one of `good`, `fair`, `poor`, `unknown` (a live link the
firmware gives no RSRP for) or `offline` (no link). `status --json` reports
`dl_bps` and `ul_bps` in bits per second, and `clients_known` is false when the
firmware refused the host list instead of printing a fake zero. `clients` counts
the Wi-Fi list. `wifi_clients_missing` and `lan_clients_missing` are always
present: `true` means this frame carries no measured list for that source (its
latest read failed without a refusal, or, for the cable list, the frame holds
none), so `clients` is not a measured count (0, or the last list read). A refusal
is not missing: it stays in `clients_known`. `clients_source` names both lists
together: `complete` (every list the firmware exposes was read), `partial` (one
read, one missing), `missing` (none read, one or both missing) or `unsupported`
(both refused). A list that
answered empty is read: `clients: 0` with `clients_source: "complete"` is a
measured zero. The tooltip, `status` and the `e` report print `n/a` for a list
that was not read and `N held` for one that shows the last list read. `dl_rate_missing`
and `ul_rate_missing` are always present: `true` means the router left that
rate out or sent something that is not a number, and the matching `*_bps` then
holds `0` only to keep its numeric type, not a measured zero. The two
directions are judged on their own. The Waybar tooltip prints `n/a` for such a
rate; its structure is unchanged.

`cells list --json` (no network, no config) prints one array of the records the
catalog holds, newest `last_seen` first. The keys are fixed:

```json
[
  {
    "band": "B1",
    "pci": 481,
    "earfcn_dl": 100,
    "earfcn_ul": 18100,
    "tac": 516,
    "first_seen": 1763634127,
    "last_seen": 1763981580,
    "rows": 1438,
    "best_sinr": 9,
    "best_sinr_at": 1763979000,
    "earfcn_unknown": false
  }
]
```

`earfcn_dl`, `earfcn_ul`, `tac` and `best_sinr` are `null` when the firmware never
answered them, and `best_sinr_at` is `null` while `best_sinr` is. An entry with
`earfcn_unknown: true` is a cell whose ARFCN did not parse: `earfcn_dl` is `null`
there by construction, and the record is a separate cell, never a merge. A missing
file reads as `[]` with exit 0; a damaged one warns on stderr and prints the records
that still read. The text table prints the same set with `best_sinr` as `9 dB` and
both stamps in local ISO 8601.

`cells changes [--json] [--window SECS]` (no network, no config) prints the `cell` rows
of the observation log, newest first: the event id, the stamp, the tier, the outcome and
the detail the worker wrote. `--window` keeps only the rows whose `at_unix` falls inside
the last SECS counted back from the newest cell row (not from the clock, so an old log
still lists something). The keys are fixed, and `detail` is absent when the row had none:

```json
[
  {
    "id": "cell-1763981580",
    "at_unix": 1763981580,
    "at": "2026-11-24T08:13:00",
    "tier": "signal",
    "outcome": "changed",
    "detail": "earfcn_dl 100 pci 481 -> earfcn_dl 300 pci 395 band B3 tac 516 held 2"
  }
]
```

`compare --around ID [--window SECS] [--json]` (no network, no config, exit `3` when the
id is not in the log) compares one cell with itself on both sides of that event, 1800 s
each side by default. `segments` holds one entry per stretch of one cell, so a key change
inside the window splits it instead of comparing two cells; a side with fewer than 10 rows
or under half the window covered is `insufficient` and carries no delta. `class` is one of
`improved`, `degraded`, `within_noise`, `mixed`, `insufficient`, and `confidence` reuses the
advisor's words (`insufficient`, `low`, `medium`, `high`). `smear_ms` is the 95th
percentile of the gaps between the reads inside the window, and `null` when the window holds
fewer than two of them: a window cannot rank an order it never saw. `notes` and `missing`
are plain sentences, never a verdict:

```json
{
  "event_id": "cell-1763981580",
  "event_kind": "cell",
  "event_at_unix": 1763981580,
  "event_detail": "earfcn_dl 100 pci 481 -> earfcn_dl 300 pci 395 band B3 tac 516 held 2",
  "window_secs": 600,
  "smear_ms": 120000,
  "segments": [
    {
      "cell": "earfcn_dl 100 pci 481",
      "before": {
        "rows": 10,
        "watched_secs": 600,
        "coverage": 1.0,
        "sinr_median": 10.0,
        "sinr_p10": 10.0,
        "rsrp_median": -100.0,
        "download_median_mbps": null,
        "speed_rows": 0
      },
      "after": {
        "rows": 10,
        "watched_secs": 600,
        "coverage": 1.0,
        "sinr_median": 15.0,
        "sinr_p10": 15.0,
        "rsrp_median": -100.0,
        "download_median_mbps": null,
        "speed_rows": 0
      },
      "sinr_delta_db": 5.0,
      "rsrp_delta_db": 0.0,
      "download_delta_mbps": null,
      "class": "improved",
      "confidence": "low"
    }
  ],
  "confidence": "low",
  "notes": [],
  "missing": ["speed: a side has fewer than two reads, so there is no difference"]
}
```

`routwatch budget [--json]` answers what this cycle has spent and how fast, from
the local ledger alone: no config file, no router session, exit `0` even when the
router is unreachable. `--json` prints the fixed keys:

```json
{
  "used_bytes": 2000000000,
  "budget_gb": 100,
  "budget_bytes": 107374182400,
  "percent": 1.862645149230957,
  "window_secs": 7200,
  "watched_secs": 7200,
  "coverage": "measured",
  "per_day_bytes": 24000000000,
  "days_left": 5,
  "over": false,
  "as_of": "2026-09-21 19:13",
  "budget_default": true
}
```

`per_day_bytes` and `days_left` are `null` when the ledger watched too little of
the window for a pace, `coverage` is one of `measured`, `thin` or `insufficient`,
and `budget_default` is true only when no config file was found, so a limit
nobody set never reads as a configured one. `budget_gb` is binary:
`budget_bytes` is `budget_gb` x 1024³.

Three keys appear only when they say something:

- `cycle_bytes` and `cycle_percent`: the ledger reads the router month counter
  from a baseline the program took mid-cycle (first start, a new router, a
  switch between counters). They carry the router's whole cycle and its share
  of the budget, uncapped.
- `cycle_ended`: `true` when the last sample belongs to a billing cycle that
  has ended since; every figure is then that cycle's, and no `cycle_bytes` is
  given for a cycle the ledger has not seen.

The verdict is one figure for every surface (the Traffic and Dashboard tabs,
this command in text and JSON, the 80% and 95% log rows): the whole cycle when
`cycle_bytes` is present, the bytes since the baseline otherwise. A baseline
set by hand (`b` in the TUI, the budget reset) is the user's own window and is
judged on its own figure. So `over` is `true` from 100% of that figure on,
`days_left` divides what is left of it by the pace, and `used_bytes` stays the
bytes since the baseline. `per_day_bytes` is bytes since the baseline over the
whole time since it, the time the program was not running included (the router
kept counting); `as_of` is the time the counter behind `used_bytes` was read,
which a failed month read no longer moves.

The key names and types are stable; the values above are computed as stated
here, and their meaning changed in this release (see `CHANGELOG.md`). A script
that read `over` as "past the budget since the last baseline" now reads the
cycle verdict. The text form prints the same figures as four lines, five with
the router month line and one more when the cycle has ended, and
`docs/limits.md` states where the cuts and the baseline come from.

Identity never leaves by accident: `snapshot --json --redact` replaces serial,
IMEI, the router's MAC, WAN IP, the operator name and
the serving cell identity (cell id and tower id with `(hidden)`, and the TAC with
`null`, since it is numeric) with `(hidden)` and client names with `(client N)`.
The router's address (`router` and `dns.lan_ip`) and the DNS resolvers become
`(address N)`, numbered on one list, so a router that hands out its own address
still reads as automatic DNS and two typed servers still read as manual.
The MACs and addresses of Wi-Fi clients, cable hosts and known hosts become
`(mac N)` and `(ip N)`: one number per distinct value in that output, so five
devices stay five, and one device listed both by Wi-Fi and by cable stays one.
The numbers start again in every output and lead back to no address.
`dump --redact` does the same to
the raw XML
(keeping every tag name and the document's shape, and hiding the value of every
element or attribute whose name is an identity word: wifi keys and passwords,
`*ssid` and `*ipaddress` spellings, every name carrying `macaddr`, the SIM and
operator fields, the SMS sender, body and service centre, the DNS
resolvers, and the serving cell family `cell_id`, `enodeb_id`, `tac` and
`nei_cellid`), and `snapshot --raw --redact` is refused outright
rather than pretending to be safe.
The radio shape survives the flag by decision: PCI, EARFCN, band and the
bandwidths stay, because they do not resolve to a tower address on their own and
no parser can be written without them. A reader who already knows the area and
the operator can still narrow the sector from them.
`--redact` also covers `status`, `record`, `replay` and `preview`, so the same flag
covers every command that prints a snapshot or a frame. In `dns --measure` every server
becomes `(address N)`, every name `(name)` and the software text `(hidden)`. `sms list` and
`sms read` honour it too: the sender becomes `(sender N)`, one number per
distinct sender, and the body `(hidden)`, in text and in `--json`. `device`
hides the serial, the IMEI, both WAN addresses and the router's MAC, and
`incidents list --json`, `incidents show` and `report --incident` print every
log row as `(hidden)`, whether the flag comes before the subcommand or after
`report`. The live TUI does not mask: it shows the router you are looking at.
`routwatch share` writes the whole ask-for-a-model document - capabilities,
endpoint field names, redacted snapshot - as `0600` in the current directory, and the
directory it has to create is `0700` (one that already exists keeps its own mode,
and a parent created above it follows the umask).
`dump` follows the same rule for its output (json or text): `0600` inside a
`0700` directory, and an existing file is replaced only with `--force`.

`routwatch speedtest` measures the path from this machine through the CPE, in
plain HTTP: it is not the router measuring its own WAN link, and it spends data
(60 MB down and 10 MB up with the default bounds) that also counts in the
router's month total. It needs no router session, so it works on a machine that
never logged in. `--dry-run` prints the plan and sends nothing, `--json` prints
that same plan there and the result otherwise, `--download-only` skips the
upload, `--max-mb`, `--upload-mb` and `--seconds` change the bounds (clamped the
same way the TUI clamps them), and a real run needs `--allow-data`, which exits
`3` without it.

A run that succeeds is appended to `$XDG_DATA_HOME/routwatch/speed-history.jsonl`
(`0600`, the newest two hundred kept) with `source = "cli"`; the row carries no
ping figures, because the CLI does not ping and a saved row must describe what
was measured. `--no-save` leaves that run out of the file, and
`speedtest --history` lists the saved rows without touching the network or the
file, so it works offline and needs no `--allow-data`; with `--json` it prints
the rows in the shape the file holds instead of the text table.

The inbox has a headless form too, and reading it writes nothing: no read
receipt, no POST.

```sh
routwatch sms list                 # inbox, page by page, full text per row
routwatch sms list --folder draft --json --limit 50
routwatch sms read 4001            # the body on stdout, uncut
routwatch sms delete 4001 --allow-write --yes
routwatch sms delete --all --allow-write        # prints the plan, sends nothing
```

A delete needs indexes or `--all`: an empty list is refused rather than read as
"the whole inbox", and the plan is printed even with `--yes`, so the rows about
to go are on screen in every case.

The Wi-Fi radios have a headless form as well. A list is a read; a switch needs
`--allow-write` (exit `3` without it, before any connection), and `--dry-run`
prints the exact body after one read and sends nothing:

```sh
routwatch wifi                          # one line per radio, by index
routwatch wifi --json                   # {"radios":[{"index":"0","id":"…","enabled":true}, …]}
routwatch wifi --radio 1 --off --dry-run
routwatch wifi --radio 1 --off --allow-write    # verified by reading the list back
```

Incidents and the document built from one need no router session at all:

```sh
routwatch incidents list              # id, window, rows, confidence, no cause
routwatch incidents show wan-1795139583
routwatch report --incident wan-1795139583 --redact   # a pasteable document
```

What the firmware answers, what it refuses and what the logs support are three
separate records, and none of them changes the device:

```sh
routwatch capabilities --json            # the matrix, as recorded
routwatch capabilities --probe           # read it once, on one session
routwatch config snapshot                # fingerprints, never values
routwatch config diff                    # two reads: added, removed, changed, visibility-changed
routwatch bands advise --window 86400    # served bands, and what is missing
routwatch bands advise --scans scan.json # set advice, only from a measured scan
```

The rest of the commands, one line each. `routwatch <command> --help` lists every
flag; the writes among them (`dns --set`/`--reset`, `restart`, `ip renew`, `scan`)
need `--allow-write`, and `dns` and `restart` print the body with `--dry-run`:

```sh
routwatch device --json                   # SIM, mobile-data switch, device fields
routwatch privacy --json                  # remote management, DNS sources, firewall, admin surface
routwatch privacy --save                  # baseline; later: privacy --diff
routwatch dns                             # the servers the router advertises
routwatch dns --set 1.1.1.1,9.9.9.9 --dry-run
routwatch dns --reset --allow-write       # the router answers DNS itself
routwatch dns --measure                   # time this host's DNS server, no router session
routwatch restart --dry-run
routwatch ip renew --allow-write          # new WAN address, watched until it returns
routwatch scan --set 1,3 --set 20,28 --dry-run   # see docs/bands.md
routwatch cells changes --json            # logged cell changes, no network
routwatch compare --around <ID>           # one cell before and after that change
routwatch antenna worth --json            # from the saved logs, no network
routwatch history --signal --limit 50     # saved signal rows, no network
routwatch record --count 30               # 30 frames into recordings/<unix-time>.rwr
                                          # router frames only: no Network samples
routwatch replay <file.rwr> --speed 8     # keys: docs/keys.md#replay
routwatch ping 1.1.1.1 --count 5          # from this machine, not the router
                                          # a target starting with '-' exits 3; a ping
                                          # that never finishes is stopped, exit 2
routwatch preview --tab bands --size 100x30   # one frame, no TTY needed
```

`dns --measure` runs on this machine, like `ping`, and sends at most 32 queries. It
measures the first server of `/etc/resolv.conf`, or the server behind the stub of
systemd-resolved, one query at a time:

1. one warm-up query for the test name, reported and in no figure;
2. ten more for the same name, then ten for random names under it;
3. ten random names of the router, when a config file names it and it is another
   server; otherwise `router_skipped` says why not;
4. one question for the server's software (`version.bind`); most servers refuse, which
   reads `not disclosed`.

`--name <NAME>` replaces `example.com`. The flags that write are refused. Exit `0`
means that the server answered at least once, `2` that it never did (the report still
prints), `3` a refused name or no known server.

```json
{
  "v": 1,
  "verdict": {
    "verdict": "figures_only",
    "confidence": null,
    "reason": null,
    "network": {"state": "none"},
    "beyond_ms": 20.3,
    "router": null
  },
  "name": "example.com",
  "resolvers": {
    "servers": [
      {"address": "192.0.2.1", "kind": "gateway", "stub": false,
       "measured": true, "source": "/etc/resolv.conf"}
    ],
    "problems": []
  },
  "warm_up": {"name": "example.com", "at_unix_ms": 1800000000000, "outcome": "reply",
              "ms": 21.4, "tcp": false},
  "repeated": {
    "answers": 10,
    "outcomes": {"reply": 10},
    "stats": {"median_ms": 1.1, "min_ms": 0.9, "max_ms": 2.0, "p25_ms": 1.0, "p75_ms": 1.3},
    "queries": []
  },
  "new_names": {},
  "new_names_look_cached": false,
  "router_address": null,
  "router": null,
  "router_skipped": "no config file names a router",
  "software": {"outcome": "refused", "text": null}
}
```

`queries` holds ten entries shaped like `warm_up`; `new_names` and `router` are shaped
like `repeated`. `outcome` is one of `reply`, `nxdomain`, `servfail`, `refused`,
`timeout`, `port_closed`, `unreachable`, `bad_reply`, `cancelled`, `not_sent` and
`local_error`. Only `reply` and `nxdomain` carry `ms`. `stats` is `null` below five
answers, and `new_names_look_cached` is `null` when either group has no median. `kind`
is one of `local`, `router`, `gateway`, `link_local`, `private` and `public`.
`at_unix_ms` is when a query was sent, `null` when it never was.

`verdict.verdict` is one of `no_answer`, `errors_only`, `not_enough`, `name_missing` and
`figures_only`: the command keeps no Latency history, so `network.state` is always `none`
and it never judges slow or fine. The DNS tab has that history and adds `both_fine`,
`dns_slow`, `network_slow` and `both_slow`. `beyond_ms` is the median of the new names less
that of the repeated one, an estimate, and `null` when it would mislead. `router` is
`resolver_faster`, `router_faster`, `no_clear_difference` or `null` without a comparison.

If you are publishing the output of `dump` somewhere else, prefer
`dump --redact` over editing a raw file by hand; see
[`../CONTRIBUTING.md`](../CONTRIBUTING.md) for what a public issue may contain.

Back: [README](../README.md) · [all docs](README.md)
