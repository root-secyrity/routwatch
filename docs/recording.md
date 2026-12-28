# Recording and replay

This file answers: how do I record a session, what is in a `.rwr` file, how is it
pruned and masked, and what does a replay show?

The network appendix, the interactive `*` recording on Network Overview and what a
replay draws on the Network pages are described in
[network.md](network.md#record-and-replay); the replay keys are in
[keys.md](keys.md#replay). This file covers the file itself and the two commands.

## Two recorders

| | `routwatch record` | `*` on Network Overview |
|---|---|---|
| started by | the command | the key, in a live TUI only (never in a replay or a preview) |
| frames | one router snapshot every `--interval` seconds (2 by default, at least 1) plus the time the read took | one per router read of the session |
| Network samples | none: its recordings replay the Network pages as not recorded | an appendix per frame |
| masking | only with `--redact` | always masked, there is no unmasked interactive recording |
| file | `--out`, or `recordings/<unix-time>.rwr` | `recordings/tui-<unix-time>.rwr`, never overwritten |
| stops | after `--count` frames, on Ctrl-C, or after three failed reads in a row (exit 2) | `*` again, a write error, or 64 MiB |

The recordings directory is `$XDG_DATA_HOME/routwatch/recordings/`
(`~/.local/share/routwatch/recordings/`). It is created `0700` when it does not exist,
and a recording file is `0600`; `record` tightens an existing file to `0600` on every
append, because a frame can hold a client list.

```sh
routwatch record --count 30                    # 30 frames, then prune and stop
routwatch record --interval 5 --keep 12h --redact
routwatch replay ~/.local/share/routwatch/recordings/1795139583.rwr --speed 8
routwatch replay session.rwr --json --redact   # the frames, masked, as JSON
```

## The `.rwr` format

A recording is JSON Lines: one frame per line, readable with `jq`, `grep` or an editor.

- A frame is `{"at": <unix seconds>, "snapshot": {...}}`, the same snapshot
  `snapshot --json` prints.
- `network` (optional, versioned): the appendix of Network samples and speed-test
  phase spans the interactive recorder writes. A frame without one, or with a version
  this build cannot read, still loads its snapshot and replays its Network data as not
  recorded.
- `unread` (optional): the client lists the read could not answer, written only when
  one was missing, so a replay tells a failed client read from an empty list. A
  recording made before the key existed replays every list as answered.
- An appendix that does not fit one line continues on lines of its own that carry no
  snapshot and name their frame's `at`; loading folds them into that frame, and a line
  whose frame is not the one just read is dropped rather than attached elsewhere.
- A line that does not parse is skipped, so a tail cut off by a killed recorder does
  not make the file unreadable. A file with no frame at all is refused (exit 3).

## Pruning

`--keep` (default `30d`; `12h`, `90m`, `45s` or a bare number of seconds) drops the
frames older than that, counted from the moment of pruning. `record` prunes once,
after the loop ends: when a `--count` run is complete it rewrites the file through a
`0600` temporary file and a rename, so a kill during the rewrite leaves the old file
whole, and prints how many frames it kept. A run stopped with Ctrl-C ends before that
step and leaves its file unpruned. The interactive recorder never prunes.

## Masking

`--redact` on `record` masks each frame as `snapshot --json --redact` masks a
snapshot before it is written; the fields it hides are listed in
[headless.md](headless.md). `--redact` on `replay` masks the frames on screen and in
`--json`, and numbers the Network targets once for the whole file, so a file recorded
unmasked can still be shown masked. The interactive recorder masks every frame and
every appendix before it reaches the disk.

## Replay

`routwatch replay <file>` draws the recording in the same screen as a live session,
with no router behind it and no probe started. `--speed` (default 4) is how many
frames are drawn per second of wall time.

The radio views judge gaps, coverage and read counts at the recording's own pace: the
median spacing between frames, so one long pause does not set it, held to at most one
day, and the config's refresh when fewer than two frames advance the clock. Each read
keeps the recorded frame's time, so the Align windows measure the recording, not the
playback speed. A replay lists only the cells of the frames played so far, built in
memory: it neither reads nor writes the live cells catalog. Read times, client
presence and known hosts are not recorded, so a replay prints `not recorded` there.

Back: [README](../README.md) · [all docs](README.md)
