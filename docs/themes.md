# Themes

This file answers: what palettes ship, and how does `auto` decide?

Eight, identical to the rest of the family and byte-for-byte the same palettes:
`dark`, `terminal` (default - follows your terminal palette), `ocean`,
`solarized`, `dracula`, `nord`, `sky`, `paper` (the last two paint their own panel
background). Aliases: `system`/`ansi` → `terminal`, `light`/`minimal` → `paper`.
Pick one with `--theme <name>` or cycle with `t` (from any section, and in the settings
overlay). An unknown name in `--theme` is refused; an unknown `theme` in `config.toml`
draws `dark` (see [configuration.md](configuration.md)).

`auto` is not a ninth palette: it follows whatever the running desktop publishes
and falls back to `terminal` when there is nothing to read. The ladder is
`$ROUTWATCH_THEME_FILE` → the running Ryoku desktop's `theme.name` +
`scheme.json` → an Omarchy `colors.toml` → `terminal`. The desktop that is
actually running wins, because a Ryoku box also carries an Omarchy-compatible copy
that can be stale. A derived palette is checked for 4.5:1 body contrast, its border, selected row and
inverse text fall back to the terminal palette rather than to the background, and a
magenta value is refused whatever key carried it: the rule is measured on the colour
(hue 285 to 345 degrees at a fifth of full saturation), not on the key name. The
shipped `dracula` palette keeps its own pink title, because the eight palettes are
copied from the family byte for byte and are not derived.

```sh
ROUTWATCH_THEME_FILE=~/mine.toml routwatch --theme auto
routwatch preview --tab bands --size 120x30 --ansi
```

Plots draw each series in one flat colour: the colour ramp of the retired `dots` and
`bars` styles is gone (the retired-graph-style bullet of [limits.md](limits.md)). How each
slot is measured against its surface is the colour bullet of the same file.

Back: [README](../README.md) · [all docs](README.md)
