# Bands, with merge presets

This file answers: how do I tick bands, and how do I keep a combination I use a
lot?

Select several bands (`space`), save the combination as a preset (`s`), and cycle
the ready-made ones with `n`. Nothing is sent until `a` and `y`.

The grid is grouped `low` / `mid` / `high` by frequency, so dropping every low
band is visible before it costs you range; the band the radio is on is
underlined, and the panel says when your tick already equals the device.

![routwatch bands](screenshots/standard/02-bands.png)

The page reads top down: the serving carrier with the link's own numbers (MHz,
bandwidth, TM, PCI), the secondary DL carrier when one is up and the NR band when
the firmware reports one, then a matrix with one row per source (supported,
allowed, draft, seen, serving), and below a rule that says everything under it
writes, the current and the proposed configuration and the write safety. When the
tick set leaves out the band carrying the link, the proposal says so before `a`.
`u` puts the mask the last apply replaced back in the tick list and opens a
review of the revert; only `y` writes it. `d` opens the presets, the mask and the
write log of the session.

`m` steps the network mode of the next apply (`Auto`, `4G only`, `5G NR`), `o` the
NR option, which is sent with 5G NR only, and `n` loads the next preset into the
ticks. In the `:` menu, `Enter` on each of them opens a window with every value,
and choosing one changes the draft only. The NR option is shown as its code with
the word `--option` accepts for it: `0 (nsa)`, `1 (sa)`, `2 (sa+nsa)`; what each
does on a given firmware is not measured here. The `apply bands?` review names the
mode, the NR option when the write carries one, and the bands before and after, three
or more consecutive ones as a range (`B1-B63`). On a short terminal it drops the
clients and signal rows first; the bands sent, the warning and `y` always show.

Presets live in `~/.config/routwatch/config.toml` (`[[app.presets]]`). No
`presets` key means the built-in merges (`default_presets()` in `src/config.rs`); `presets = []` means you deleted them and
mean it.

`routwatch scan` uses the same write path for a different question: which set is
fastest here. It applies each set, waits for an address, runs one speed test, and
returns to the starting mask at the end or on `Ctrl-C`. It ranks by measurement,
never by a guess from the numbers, and a failed set is reported and skipped rather
than ending the run.

A band change drops the link for 10 to 30 seconds (the figure the confirmation
prints; no dated measurement backs it in this tree, so it is unverified). The UI says so
before the write goes out, because the terminal you are typing in may be on that link.

Both the scan and a watched write cut the link and spend data. `--dry-run`
prints the set list with the time and data ceilings and sends nothing, and
`--settle` is a cap on the wait for an address, not a duration that is always
waited out.

`--watch` holds the session open after the write lands and reads the link every
five seconds, and the TUI keeps the same offer in its status bar. The `u` it
offers there is not the `u` of the tick grid: in a watched write it sends the
four values the device carried before the apply back to the router, forced,
while in the grid `u` opens a review of the revert and sends nothing until `y`.

A band write can answer with an undefined code even when it lands. How the tool
reads the verdict in that case is the `100006` bullet of [limits.md](limits.md).

Back: [README](../README.md) · [all docs](README.md)
