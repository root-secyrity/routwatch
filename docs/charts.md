# Charts

This file answers: how does routwatch draw a chart, what do the graph styles change,
how does a chart tell "nothing was measured" from "zero was measured", and when does
Kitty draw an image instead of text?

What each Network page plots is in [network.md](network.md#rendering); the limits of
each panel are in [limits.md](limits.md). This file is the drawing rules they share.

## Two renderers, one time axis

- `ui::chart` draws every braille plot outside the Network pages: the dashboard map and
  throughput, the Traffic rates, the trends in the panels, the mirrored download and
  upload pair. It holds the braille area, the mirrored pair, the guides and the axis.
- `ui::plot` draws the Network lines: a connected thin line, the same line with
  half-diagonal corners, spaced bars, a filled area from zero, and the Kitty polyline.
- The Align strip and the Signal history are block charts with their own rules, stated
  in [limits.md](limits.md); the graph style does not change them, except that the
  Signal history uses single-width glyphs under `ascii`.

Both renderers place a sample with the same column map, so two panels drawn over the
same window put one moment in one column.

## Graph styles

`graph_style` in the config and `--graph` on the command line take two values:

| Value | Draws |
|---|---|
| `braille` (default; `btop` is an alias) | one braille cell holds two samples side by side and four levels |
| `ascii` (`text` is an alias) | single-width glyphs for a font that draws braille or blocks wider than one cell |

`dots` and `bars` were earlier renderers. A file or a script that still names one
loads as braille and is told once (`graph dots retired; braille`); any other value is
refused with the two it takes. Under `ascii` the levels are ` . : - = + * # %`, a
measured zero is `_`, and the guides are `+ | -` instead of `┼ ┆ ┄`. Panel borders,
separators and status marks stay Unicode under either style.

The Network lines have a separate setting, `network_glyphs`, see
[configuration.md](configuration.md): `portable` draws thin Box Drawing characters
that every terminal font has; `enhanced` adds the Legacy Computing half diagonals
(U+1FBA0..U+1FBA3), which a font without them shows as boxes.

## Missing data is not zero

- A column that no sample reached stays blank. It is not drawn as a floor, not filled
  from a neighbour and not interpolated.
- A measured zero is drawn: a dot on the floor in a braille plot, `_` under `ascii`, a
  floor dot in a bar plot. A positive value is never drawn smaller than one level, so
  neither disappears.
- A radio read stands for the poll interval it closes. A silence longer than one and a
  half cadences is a missed read and stays blank, so a 30 s outage draws as 30 s of
  nothing.
- A Network line breaks at a gap, a missing reply and a new run; it is never drawn
  across them. A value above the scale is drawn as `^` at its column.
- Several samples in one column: a throughput column keeps the largest (a one second
  stall or spike must not vanish into an average), a quality column (RSRP, RSRQ, SINR)
  keeps the smallest, because the dip is what the chart is for.

## Scales

- A zero-based scale (throughput, counts) tops out at the next clean step above the
  peak plus a tenth: steps of 1, 1.2, 1.5, 2, 2.5, 3, 4, 5, 6 and 8 per decade, so a
  peak of 120 tops out at 150, not 200.
- Its labelled guides sit at four equal intervals when each is a clean number, else
  three, five or two; a label such as 37.5 never appears.
- A signed metric (SINR, RSRP, RSRQ) is scaled to clean multiples around its data; a
  constant series gets a band of a fifth of its magnitude (at least 1) so it still has
  a height.
- The RTT range, and the rule that lets a live chart's top grow at once but shrink
  only after a hold, are in [network.md](network.md#rendering).
- Vertical guides appear from 16 columns (the middle), and the quarters from 40;
  horizontal guides from 3 rows, and the quarters from 8.

## Kitty images

Two settings, both off by default, let Kitty draw pixels where the text grid would
draw glyphs:

- `kitty_latency = true` draws the Network Latency chart as an RGBA image (full view,
  not Classic); [network.md](network.md#rendering) describes the image itself.
- `kitty_bars = true` re-draws the block and braille cells of registered charts as
  images with transparent gaps, so two equal neighbours never merge into one block.
  It needs a cell of at least 4 x 6 pixels and at most 128 charts on the screen.

Either one is used only in a local Kitty window. All of these must hold, checked once
at start:

1. `TERM` is `xterm-kitty`;
2. none of `SSH_CONNECTION`, `SSH_CLIENT`, `SSH_TTY`, `TMUX` or `STY` is set;
3. standard input and standard output are the same `/dev/pts` terminal;
4. `KITTY_PID` names a running process whose executable is `kitty`, and that process
   holds this terminal (read from its `/proc/<pid>/fdinfo`, at most 512 entries and
   50 ms).

Nothing is queried from the terminal: the cell size comes from the window size the
terminal reports through the ioctl, and a window larger than 4,000,000 pixels is not
drawn as an image. One image is at most 600,000 pixels; a larger plot is rasterised
smaller and scaled by Kitty. No image is drawn while help, settings, the event feed,
the radio details, a prompt, a confirmation or a write is on screen, nor under the
`ascii` style. A failed write to the terminal turns images off for the rest of the
session, and every image is deleted when routwatch closes. Anything else draws the
text chart.

Back: [README](../README.md) · [all docs](README.md)
