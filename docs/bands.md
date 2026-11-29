# Bands, with merge presets

This file answers: how do I tick bands, and how do I keep a combination I use a
lot?

Select several bands (`space`), save the combination as a preset (`s`), and cycle
the ready-made ones with `n`. Nothing is sent until `a` and `y`.

The grid is grouped `low` / `mid` / `high` by frequency, so dropping every low
band is visible before it costs you range; the band the radio is on is
underlined, and the panel says when your tick already equals the device.

![routwatch bands](screenshots/02-bands.png)

A tall panel also names the link's own numbers (MHz, bandwidth, TM, PCI), the
secondary DL carrier when one is up, the last apply with its verdict, and the NR
band when the firmware reports one. When the tick set leaves out the band
carrying the link, the panel says so before `a`, and `u` puts the previous mask
back in the tick list without sending anything.

Presets live in `~/.config/routwatch/config.toml` (`[[app.presets]]`). No
`presets` key means the five built-ins; `presets = []` means you deleted them and
mean it.

`routwatch scan` uses the same write path for a different question: which set is
fastest here. It applies each set, waits for an address, runs one speed test, and
returns to the starting mask at the end or on `Ctrl-C`. It ranks by measurement,
never by a guess from the numbers, and a failed set is reported and skipped rather
than ending the run.

A band change drops the link for 10 to 30 seconds. The UI says so before the
write goes out, because the terminal you are typing in may be on that link.

Both the scan and a watched write cut the link and spend data. `--dry-run`
prints the set list with the time and data ceilings and sends nothing, and
`--settle` is a cap on the wait for an address, not a duration that is always
waited out.

`--watch` holds the session open after the write lands and reads the link every
five seconds, and the TUI keeps the same offer in its status bar. The `u` it
offers there is not the `u` of the tick grid: in a watched write it sends the
four values the device carried before the apply back to the router, forced,
while in the grid `u` only puts the previous mask back in the tick list and
sends nothing.

A band write can answer with an undefined code even when it lands. How the tool
reads the verdict in that case is the second bullet of [limits.md](limits.md).

Back: [README](../README.md) · [all docs](README.md)
