# Configuration

This file answers: what can `config.toml` hold, what does each key default to, and
which environment variables change the same things?

[install.md](install.md#configure) shows the file `--generate-config` writes. This
file is the reference for every key in it. Band presets are described in
[bands.md](bands.md), the colour themes in [themes.md](themes.md), and the
measured reasons behind a default in [limits.md](limits.md).

## Where the file lives

The file is `$XDG_CONFIG_HOME/routwatch/config.toml` (`~/.config/routwatch/config.toml`
when the variable is unset). `--config <PATH>` points every command at another file;
it takes the path of a file, and a directory is refused with a message that says so.

```sh
routwatch --generate-config               # writes the defaults, never overwrites
routwatch --config ./lab.toml status --json
```

`--generate-config` refuses to replace a file that already exists. It creates the
file at mode `0600` from the first byte, never `0644` followed by a `chmod`.

## Permissions

The file can hold a password, so routwatch refuses to load it when the group or
others hold any permission on it: any mode bit in `077` stops the command with
`<path> is mode 644; run chmod 600 <path> (it may hold a password)`. `0600` and
`0400` both load. A file that exists keeps this rule even for the commands that work
without one (below). Inside WSL2 the file must stay on the Linux filesystem, see
[platforms.md](platforms.md#windows).

Every write routwatch makes to the file (`w` in the settings overlay, saving or
deleting a band preset) rewrites the whole file at `0600` from the values it holds,
with the two header comment lines on top. Comments of your own and the order of the
keys are not kept. The `network_glyphs` line is carried over from the file as it was.

## Commands that need no file

These commands use the built-in defaults when the file does not exist: `preview`,
`replay`, `speedtest`, `history`, `cells`, `compare`, `budget`, `antenna`,
`incidents`, `report`, `ping`, `scan --dry-run`, `doctor` without `--live`,
`capabilities` without `--probe` and `config list`. Every command that logs in to
the router needs the file and exits `3` when it is missing.

## The keys

### `[router]`

The table is required, and so are `ip` and `username`.

| Key | Default written | Meaning |
|---|---|---|
| `ip` | `"192.168.8.1"` | the router's address; `ROUTWATCH_IP` replaces it |
| `username` | `"admin"` | the web UI user |
| `password` | `""` | optional; the last rung of the password ladder below |

### `[app]`

The table itself is optional: without it every key below takes its default. Once
the table is present, `refresh_ms`, `timeout_ms`, `theme`, `view`, `graph_style` and
`budget_gb` must all be in it, or the file fails to parse with `missing field`. The
other keys may be left out.

| Key | Default | Meaning |
|---|---|---|
| `refresh_ms` | `600` | the radio read period in milliseconds. The router thread never reads faster than every 500 ms; `[` and `]` change it by 500 ms within 500 to 10000 |
| `timeout_ms` | `3000` | the deadline of one router request, in milliseconds |
| `theme` | `"terminal"` | a palette name or `auto`, see [themes.md](themes.md). An unknown name here draws `dark`; `--theme` refuses one |
| `view` | `"full"` | `full`, `gauges`, `lite` or `dense`. An unknown name here draws `full`; `--view` refuses one |
| `graph_style` | `"braille"` | `braille` or `ascii`; `dots` and `bars` load as braille and say so once; anything else is an error. See [charts.md](charts.md) |
| `budget_gb` | `100` | the traffic budget per billing cycle, in GiB (x 1024³ bytes). `-` and `+` in the settings move it by 10 within 1 to 10000 |
| `report_identity` | `false` | `true` puts serial, IMEI, WAN IP and client identities in the `e` report; `i` in the settings toggles it, `--report-identity` sets it for one run |
| `presets` | absent | band merges as `[[app.presets]]` entries; absent means the built-in merges, `presets = []` means none. See [bands.md](bands.md) |
| `kitty_latency` | `false` | `true` draws the Network Latency chart as a Kitty RGBA image in a local Kitty window. See [charts.md](charts.md#kitty-images) |
| `kitty_bars` | `false` | `true` adds transparent gaps between the columns of block and braille charts in a local Kitty window |
| `network_glyphs` | `"portable"` | `portable` or `enhanced` (the Legacy Computing half diagonals on the Network lines). Any other value is an error |
| `verify_secs` | `20` | how long a router write is re-read before it is called a failure (the measured reason is in [limits.md](limits.md)) |

`network_glyphs` is read apart from the rest of the table, by every screen that draws
the Network tab: the live TUI, `preview` and `replay` read the same value, so one file
draws the same lines everywhere. An unknown value stops all three with a config error
instead of being ignored. `--graph ascii` still wins: the ASCII graph style draws the
Network lines in ASCII whatever this key says.

### `[app.speedtest]`

The speed test spends data, so every bound is clamped when it is used: a value out of
range is pulled to the nearest end, never refused. The CLI flags of
`routwatch speedtest` go through the same clamp.

| Key | Default | Clamp | Meaning |
|---|---|---|---|
| `duration_secs` | `8` | 1 to 30 | seconds the download runs; the byte cap can stop it earlier |
| `max_mb` | `60` | 5 to 500 | download cap in MB |
| `upload_mb` | `10` | 1 to 100 | upload size in MB |
| `download_only` | `false` | | skip the upload |
| `download_url` | `http://speed.cloudflare.com/__down?bytes={bytes}` | | plain HTTP only; `{bytes}` becomes `max_mb` x 1,000,000 |
| `upload_url` | `http://speed.cloudflare.com/__up` | | plain HTTP only |
| `ping_host` | `"1.1.1.1"` | | the host pinged before, during and after the transfer |

As with `[app]`, the table is optional, but once it is written every key except
`ping_host` must be in it.

## Environment

| Variable | Effect |
|---|---|
| `ROUTWATCH_IP` | replaces `[router] ip` when it is set and not blank, without editing the file. It is applied when a file is loaded, so it does nothing for a command running on the built-in defaults |
| `ROUTWATCH_PASSWORD` | the second rung of the password ladder |
| `ROUTWATCH_THEME_FILE` | a flat TOML colour file that the `auto` theme reads first, see [themes.md](themes.md) |
| `ROUTWATCH_DISABLE_SIGNAL_LOG` | set to anything: no signal log rows and no cells catalog; the event log keeps recording. See [limits.md](limits.md) |
| `ROUTWATCH_TIMING_LOG` | a file the live worker appends one line per scheduled read to. See [limits.md](limits.md) |
| `XDG_CONFIG_HOME`, `XDG_DATA_HOME` | where the config file and the data files live, see [troubleshooting.md](troubleshooting.md#where-routwatch-keeps-its-files) |

`ROUTWATCH_LIVE`, `ROUTWATCH_ENDURANCE_DIR`, `ROUTWATCH_ENDURANCE_SECS`,
`ROUTWATCH_FRAMES_DIR` and `ROUTWATCH_EXPECT_ICMP` are read only by tests and review
tools; they are not settings.

## The password ladder

The first rung that answers wins:

1. `--password-stdin`, a password piped on standard input;
2. `ROUTWATCH_PASSWORD`;
3. `secret-tool lookup service routwatch` (store it once with
   `secret-tool store --label=routwatch service routwatch`); a missing `secret-tool`
   skips the rung;
4. `password` in `config.toml`.

With none of them the command stops with
`no credentials (checked --password-stdin, env:ROUTWATCH_PASSWORD, secret-tool, config.toml)`,
and `routwatch doctor` names the rung it used.

Back: [README](../README.md) · [all docs](README.md)
