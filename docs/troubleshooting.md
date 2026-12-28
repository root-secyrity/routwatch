# Troubleshooting and FAQ

This file answers: why did a command fail, what does a firmware code mean, why does a
feature not show, and where are routwatch's files?

Each answer names the check to run and links to the file that owns the fact. What
was measured on the reference router, and when, is in [limits.md](limits.md).

## Start with `doctor`

```sh
routwatch doctor --json          # no config needed, no router contacted
routwatch doctor --live --json   # reachability, login and every endpoint
```

Each row is `ready`, `degraded` or `failed`, with the firmware's own reason and a
`next_check`. `doctor --live` contacts the router; without `--live` it reads nothing
from it. Exit codes are listed in [headless.md](headless.md): `1` a router or write
failure, `2` the network, `3` usage, credentials or config.

## Login fails

| Message | Cause and fix |
|---|---|
| `no credentials (checked --password-stdin, env:ROUTWATCH_PASSWORD, secret-tool, config.toml)` | no rung of the password ladder answered; see [configuration.md](configuration.md#the-password-ladder) |
| `authentication failed: wrong username (code 108001)` | `[router] username` |
| `authentication failed: wrong password (code 108002)` | the password a rung supplied; `doctor` names the rung |
| `authentication failed: wrong username or password (code 108006)` | either of the two |
| `authentication failed: a session is already open; retry in a moment (code 108003)` | the firmware holds a limited number of sessions; wait for an idle one to expire and retry (the measured numbers are in [limits.md](limits.md)) |
| `authentication failed: too many login attempts; wait before retrying (code 108007)` | stop retrying for a while |
| `network: ...` (exit 2) | the router did not answer at `[router] ip` (or `ROUTWATCH_IP`); routwatch reports this as a network failure, not as a password problem |

Every routwatch run logs out when it ends, including on an error path, so one run
never holds a session after it exits; a dead network makes that logout a silent
no-op.

## Firmware codes

The firmware answers a refused request with a numeric code. routwatch keeps the code
in the message and does not guess a cause beyond what was measured.

| Code | Huawei name | Reported as | What to do |
|---|---|---|---|
| `100002` | `ERROR_NOT_SUPPORT` | unsupported: `the firmware does not serve this request (100002 ERROR_NOT_SUPPORT)` | nothing: this firmware lacks the path; it is not a busy router |
| `100003` | `ERROR_NO_RIGHT` | unsupported: `the firmware refused this request (100003 ERROR_NO_RIGHT)` | on the H122-373 this code also means "path not served"; see the `100003` bullet of [limits.md](limits.md) |
| `100004` | `ERROR_BUSY` | busy: `router busy (100004 ERROR_BUSY)` | retry later; no probed path has answered it on the reference firmware (unverified there) |
| `100005` | `ERROR_FORMAT_ERROR` | invalid: `invalid request or session (100005)` | a request the firmware could not parse, not a refusal; on SMS see the SMS bullet of [limits.md](limits.md) |
| `125002` | none published | invalid: `invalid request or session (125002)` | the firmware did not accept the request or its session; the TUI drops the session and signs in again (below) |

`125003` is treated like `125002`, and any other code is printed as
`unknown router error (<code>)`. All of these exit `1`. A band write that answers
`100006` after it landed is a separate case, explained in
[limits.md](limits.md).

In the TUI an invalid, denied, HTTP or network failure drops the session: the header
reads `recovering` with the attempt number, and the next login is tried after 2, 5, 10
and then 20 s.

## Writes do nothing

`writes are off: start with --allow-write` means the session was started read-only.
Every router write in the TUI needs `--allow-write`, and the headless writes need
`--allow-write` (and `--yes` for an SMS delete). See [keys.md](keys.md) and
[headless.md](headless.md).

## Kitty images do not show

`kitty_latency` and `kitty_bars` are off by default and only take effect in a local
Kitty window: `TERM=xterm-kitty`, no SSH, tmux or screen variables, and a `KITTY_PID`
that owns this terminal. An overlay, a prompt, the `ascii` graph style or a write in
progress hides them for that frame. The whole checklist is in
[charts.md](charts.md#kitty-images). The text chart is drawn instead, so nothing is
lost.

## `ping` or `tracepath` is missing

- Without `ping`, the Network ICMP probes report `tool unavailable` instead of a
  figure, `p` (Speed & Quality) and `routwatch ping` say `cannot run ping: ...` (the command adds the
  package to install), and `doctor --json` reports the `helpers`
  capability as `degraded` (`ping missing` in its detail).
- Without `tracepath`, the Topology PATH run (`g`) says `tracepath is not installed`;
  nothing else needs it. `doctor` does not check it.
- TCP probes (`o` on Latency) need no tool.

The package names per distribution are in [platforms.md](platforms.md).

## The terminal is too small

Below 24 x 6 the frame names the size it needs instead of drawing. Above that the
frame sheds parts in a fixed order (the tab bar below 12 rows, panels before
clipping); the thresholds are the small-terminal bullet of [limits.md](limits.md).
`routwatch preview --size 80x24 --fixture fixtures/sample-snapshot.json` shows a size
without a router.

## The config file is refused

`<path> is mode 644; run chmod 600 <path> (it may hold a password)` means the group or
others hold a permission on the file. Run the `chmod` it prints. Under WSL2 keep the
file inside the Linux filesystem, because a file under `/mnt/c` cannot be made
private; see [platforms.md](platforms.md#windows). The rules are in
[configuration.md](configuration.md#permissions).

## Where routwatch keeps its files

| Path | What |
|---|---|
| `$XDG_CONFIG_HOME/routwatch/config.toml` | the config, `0600` |
| `$XDG_DATA_HOME/routwatch/usage.json` | the usage ledger and budget baseline (with `usage.lock`) |
| `$XDG_DATA_HOME/routwatch/signal-history.jsonl` | the minute signal log |
| `$XDG_DATA_HOME/routwatch/events.jsonl` | the observation log |
| `$XDG_DATA_HOME/routwatch/cells.json` | the cells catalog |
| `$XDG_DATA_HOME/routwatch/speed-history.jsonl` | saved speed runs (with `speed-history.jsonl.lock`) |
| `$XDG_DATA_HOME/routwatch/capabilities.json` | the capability matrix |
| `$XDG_DATA_HOME/routwatch/config-snapshots/` and `config-salt` | config fingerprints and their salt |
| `$XDG_DATA_HOME/routwatch/privacy-baseline.json` | the privacy baseline |
| `$XDG_DATA_HOME/routwatch/recordings/` | recordings, see [recording.md](recording.md) |
| `$XDG_DATA_HOME/routwatch/reports/` | `e` reports |
| `$XDG_DATA_HOME/routwatch/dump-<unix-time>.json` | `x` on the Device tab |
| the current directory | `routwatch-dump.json` (`dump --json`) and `routwatch-share-<unix-time>.md` (`share`) |

`$XDG_CONFIG_HOME` defaults to `~/.config` and `$XDG_DATA_HOME` to `~/.local/share`.
Nothing is written under `$XDG_STATE_HOME` or `$XDG_CACHE_HOME`. The logs and the
cells catalog read a missing file as empty, so deleting one loses that record and
nothing else.

Back: [README](../README.md) · [all docs](README.md)
