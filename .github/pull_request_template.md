<!--
Thanks for the PR. Keep it to one logical change; the checklist below is what a
reviewer would ask about anyway.
-->

## What this changes

<!-- one paragraph. Link the issue if there is one. -->

## Why

<!-- the symptom, or the promise in docs/contracts.md this restores -->

## Checklist

- [ ] Ran `python3 scripts/check-changes.py` locally. Level and targets:

For FULL only, tick these after a local run. Otherwise delete these lines:

- [ ] `make fmt` and `make lint` clean (clippy, `-D warnings`)
- [ ] `make test` passes, and the test count in `CONTRIBUTING.md` still matches
- [ ] `make build` release binary under 10 MiB

Only a human can check these. Delete a line that does not apply, do not tick it:

- [ ] one logical change, conventional commit subject with a lowercase scope
- [ ] no real device data in a tracked file or a commit message (no SSID, MAC,
      IMEI, serial, WAN IP); real captures stay in untracked `DOCK/`
- [ ] a new field that can reach `share`, `dump` or `snapshot` is scrubbed, and
      the privacy guard that names it was extended (`docs/privacy.md`)
- [ ] a new router write is guarded (`a` then `y`, or `--allow-write`), honours
      `--dry-run`, and is verified by reading the device back
- [ ] nothing newer than Rust 1.88 is used: CI containers install a current
      rustup toolchain, so the MSRV is on you, not on CI
- [ ] a new dependency has its reason in the PR body, or there is none
- [ ] the UI degrades instead of breaking: no panic on a missing field, an empty
      list, or a 40-column terminal
- [ ] nothing assumes one desktop or one distro; anything desktop-specific is
      opt-in with a fallback and today's default unchanged
- [ ] if a promise in `docs/contracts.md` changed, the guard test that names it
      changed too
- [ ] a user-visible change is described in `README.md` or `docs/` in this same PR

## Tested against

<!-- router model + firmware, or "the synthetic snapshot in fixtures/" if no hardware was involved -->

## What still does not work

<!-- a known gap written here is better than one found later -->
