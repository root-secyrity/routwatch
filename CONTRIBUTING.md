# Contributing to routwatch

Thanks for taking a look. routwatch talks to one family of routers (Huawei
LTE/5G CPE) over their web API, so the bar for a change is simple: does it work
against real hardware, and does it fail politely when it doesn't.

## If you own a cellular router nobody has tested

You do not need to write code, and you do not need to send anything that
identifies you. Two commands, both safe to paste into a public issue:

```sh
routwatch share      # one file: which endpoints answer, the field names they
                     # use, and a snapshot with serial, IMEI, MACs, WAN IP and
                     # client names already replaced
```

If you would rather look at the pieces yourself, the same information comes from
`routwatch doctor --json` (capability map) and `routwatch snapshot --json --redact`
(parsed values). For a vendor we have never seen, `routwatch dump --redact` adds
the raw XML with every tag name kept and the identity values replaced.

Open a **model report** with both. That is enough to write a parser and a mock
profile for your model: the report becomes a `Profile` in `src/mock_cpe.rs` plus
a real test, so your router ends up covered by CI even though no build machine
can reach it. Then check the next release against your hardware and say what is
still wrong - that second report is worth as much as the first.

Please do not attach screenshots of the interface, or `snapshot --raw` output:
those carry IMEI, serial, SSID and WAN IP in the clear, and this repository must
never hold them. `snapshot --raw --redact` is refused by design - the flag cannot
protect a raw dump - so use `dump --redact` when you need the raw shapes.

## Before you open a pull request

- Open an issue first if the change touches a promise in `docs/contracts.md`,
  adds or changes a router endpoint, or moves something in the UI. Those are
  the things other changes are built on.
- Typos, docs and small fixes can go straight to a PR.
- The checklist in `.github/pull_request_template.md` is the reference for what a
  reviewer will ask. It separates what CI proves from what only you can: the
  second half is where a change is usually lost, so read it before you write
  code, not after.

## Build and test locally

The minimum supported Rust version is **1.88** (`rust-version` in `Cargo.toml`).
Distro toolchains on Debian 12 and Ubuntu 22.04 are older than that, which is
why CI installs rustup inside containers.

```sh
make build   # cargo build --release --locked
make test    # cargo test --locked
make lint    # cargo clippy --all-targets --locked -- -D warnings
make fmt     # cargo fmt --all --check
```

Run `python3 scripts/check-changes.py` at the root (Python 3.11+). Add `--list`
to see the selection without running checks. Local comparison includes commits
since the merge base with `origin/main`, staged and unstaged edits and non-ignored
new files. CI compares the tested merge to the PR base or a push to its previous
commit. Both sides of renames count. The highest level wins and targets combine.

- NONE: no local changes, including work confined to ignored notes.
- LIGHT: project Markdown pages and documentation images or diagrams. Check
  local inline links, text and nonempty assets. External URLs are not fetched.
- TARGETED: `docs/contracts.md` runs contract tests, `.prowl/config.toml` is
  parsed, and known packaging and release scripts get shell syntax checks.
  Local script and packaging changes also require Arch `makepkg` and the
  maintainer's `scripts/publish.sh check`. Asset script edits run CI asset jobs.
- FULL: Rust, tests, dependencies, release bumps, CI, the selector itself,
  unknown paths or uncertain history. Run all four commands above plus routing
  tests. An empty CI diff is FULL, never NONE.

CI keeps text and crate contents checks (packaging without a Rust build) and
reports the reason when a distro build is unnecessary. On FULL, CI checks the
release binary stays under 10 MiB and builds the same source in five containers
(debian 12, ubuntu 22.04, ubuntu 24.04, fedora 41, alpine 3.20) to catch a libc
or toolchain surprise early.

`make test` currently runs 1372 unit + 120 binary + 174 CLI tests (the CLI files are
published; the unit tests read `fixtures/`). That number is a promise:
change it here, in the same PR that changes the count. It counts what passed:
the library target lists seven more than it runs: `src/speedtest.rs` carries
one `#[ignore]`d live test, `src/worker.rs` two wall-clock scheduler runs and the
active endurance soak, `src/record.rs` the recording endurance run, and
`src/ui/topology.rs` the review frame writer and the frame timings
(`cargo test --lib -- --ignored <name>` runs one), and `tests/live_probe.rs`
carries nine, so the CLI figure excludes them. A release build (`cargo test --release`, which
the Arch recipes run in `check()`) also skips the two pre-draw hangup tests in
`tests/pty_hangup.rs`, whose window exists in debug builds only: 1664 pass there and 18 are
ignored.

One test suite at a time: two concurrent runs share the `target/` directory and the
data home a suite settles on, which is why `scripts/gate-isolation.sh` says so at
its top. Run them in sequence when you gate a round.

## What CI cannot check

- **An untracked file that would ship to crates.io.** The `Crate contents` step checks
  `cargo package --list` against an allowlist, but a CI checkout holds only tracked files.
  Before `cargo publish`, run `cargo package --list` on your own tree and read it.
- **No real device data in any tracked file** - no SSID, MAC, IMEI, serial or WAN
  IP, not in code, not in a comment, not in a commit message. The snapshots in
  `fixtures/` are synthetic on purpose; use them instead of your own router.
- **`DOCK/` is local-only, and so is everything in `tests/` that `.gitignore`
  does not name**: the CLI and live test files and their synthetic fixture are
  tracked, captures are not. If your change needs a capture from your own
  router, keep it there untracked and describe in the PR what it showed.
- **The test count in `CONTRIBUTING.md` is a promise** - if you add or remove a
  test, update the number in the same PR.
- **`docs/contracts.md` is machine-checked.** Adding a contract means adding the
  guard test that names it; renaming one breaks the build by design.

## Style

- rustfmt defaults, no exceptions - there is no `rustfmt.toml`.
- No new dependency for something the standard library already does. A new crate
  needs its reason in the PR body.
- Errors are for humans: say what failed, on which path, and what still works.
- The UI must degrade, not break: no panic on a missing field, an empty list, or
  a 40-column terminal.
- No em dash (U+2014) in prose, comments or commit messages: use a comma, a colon
  or a single hyphen. CI checks for it.
- A commit hash cited in a markdown file must be reachable from the branch, so a
  reader who clones the repository can resolve it. A hash from a pre-squash
  branch lives in the author's clone only. CI checks for it.

## Comments

A comment states what the code must do or why the hardware needs it. It does not narrate the
sequence that produced it ("used to", "before this", "the old tests"): the diff and the history
already carry that.

- Do not write a count the code already holds ("seven tab bodies"). If the code holds it, leave
  it unnamed; if a number has to appear in prose, a test asserts it.
- A claim about a device names the firmware and the date it was measured, or it is called
  unverified in that word.
- One note per fact, and the fact lives in the production comment: a test doc says what no other
  comment says, or it is absent. If the same sentence would sit above four different fields,
  write it once at module level or drop it.
- Do not sweep comments wholesale. In this repository a "why" comment is often the only public
  record of a firmware behaviour, because the build log and the real captures are not tracked.

## Commits and branches

Conventional commits with a lowercase scope: `fix(doctor): ...`, `feat(cli): ...`,
`docs(install): ...`. One logical change per PR, and no unrelated reformatting
mixed into a fix.

## Reporting a bug

Use the issue template. `routwatch doctor --json` is the single most useful thing
to attach: it names every capability as ready/degraded/failed with the reason, and
it never prints a password, serial, IMEI or SSID.

## Security

Please do not open a public issue for a vulnerability - see `SECURITY.md`.
