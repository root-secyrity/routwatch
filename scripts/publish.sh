#!/usr/bin/env bash
# Publish routwatch to GitHub.
#
#   ./scripts/publish.sh public     # create the repo as public and push
#   ./scripts/publish.sh private    # same, private
#   ./scripts/publish.sh check      # only report what is missing
#
# Refuses to push a dirty tree or a failing build. `gh auth login` must have
# been run once; the script never asks for credentials itself.
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$repo_root"

mode="${1:-check}"
case "$mode" in
public | private | check) ;;
*)
	echo "usage: $0 [public|private|check]" >&2
	exit 64
	;;
esac

fail() {
	echo "✗ $*" >&2
	exit 1
}

# A document cannot fail a test, so it rots: the install row once downloaded
# 0.2.3 and installed 0.2.1, a 404 for anyone who copied it. Every version and
# every release file the README names is compared with what the release actually
# carries. Two accepted values, because a release PR names the next version
# before its tag exists: the newest tag, or the version in Cargo.toml.
# docs/install.md repeats the install row, so it is checked the same way.
# Set README_FILE to point the check at a fixture.
check_readme_versions() {
	local readme="${README_FILE:-README.md}"
	local pkg recipe vcs slug tag newest assets v name f installed installed_base bad=0
	local files=("$readme")

	pkg="$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)"
	[[ -f "$readme" ]] || fail "$readme not found"
	# A fixture stands in for the README alone; the real run also reads the
	# page the README links to, which cannot be forgotten without a red check.
	if [[ -z "${README_FILE:-}" && -f docs/install.md ]]; then
		files+=(docs/install.md)
	fi

	# One number, four witnesses. The recipe, the README, the tag and the
	# installed package all have to name what Cargo.toml carries: a tree at
	# 0.4.1 that ships a README installing 0.2.5 is a false public claim, and
	# accepting "the coming release" as equal is how that passed for a day.
	recipe="$(grep -m1 '^pkgver=' packaging/PKGBUILD.release 2>/dev/null | cut -d= -f2)"
	if [[ "$recipe" != "$pkg" ]]; then
		echo "✗ packaging/PKGBUILD.release says pkgver=$recipe, Cargo.toml says $pkg" >&2
		bad=1
	fi
	# The VCS recipe carries its own seed, read from the manifest beside it, and
	# a copy parsed away from the tree falls back to 0.0.0. Either way it has to
	# resolve to the same number: a reader of packaging/ installs what it says.
	vcs="$(bash -c 'source "$1" >/dev/null 2>&1; printf %s "${pkgver:-0.0.0}"' _ packaging/PKGBUILD)"
	if [[ "$vcs" != "$pkg" ]]; then
		echo "✗ packaging/PKGBUILD resolves pkgver=$vcs, Cargo.toml says $pkg" >&2
		bad=1
	fi

	for f in "${files[@]}"; do
		while read -r v; do
			[[ -n "$v" ]] || continue
			if [[ "$v" != "$pkg" ]]; then
				echo "✗ $f installs v$v; the tree carries $pkg" >&2
				bad=1
			fi
		done < <(grep -oE '/releases/download/v[0-9]+\.[0-9]+\.[0-9]+' "$f" | sed 's#.*/v##' | sort -u)
	done

	# A version nobody tagged cannot be reproduced, whatever the files say.
	if ! git rev-parse -q --verify "refs/tags/v$pkg" >/dev/null; then
		echo "✗ v$pkg is not tagged; cut the tag before publishing" >&2
		bad=1
	fi
	installed="$(pacman -Q routwatch 2>/dev/null | awk '{print $2}')"
	installed_base="${installed%%-*}"
	if [[ "$installed_base" =~ ^(.+)\.r[0-9]+\.[[:xdigit:]]+$ ]]; then
		installed_base="${BASH_REMATCH[1]}"
	fi
	if [[ -n "$installed" && "$installed_base" != "$pkg" ]]; then
		echo "✗ pacman has routwatch $installed; the tree carries $pkg" >&2
		bad=1
	fi
	[[ "$bad" -eq 0 ]] || fail "Cargo.toml, both recipes, README, the tag and the installed package disagree"

	if ! slug="$(gh repo view --json nameWithOwner --jq .nameWithOwner 2>/dev/null)" || [[ -z "$slug" ]]; then
		echo "! skipped: release asset names (no GitHub access)"
		return 0
	fi
	if ! tag="$(gh release view --repo "$slug" --json tagName --jq .tagName 2>/dev/null)" || [[ -z "$tag" ]]; then
		echo "! skipped: release asset names (no release in $slug yet)"
		return 0
	fi
	newest="${tag#v}"
	if [[ "$newest" != "$pkg" ]]; then
		echo "✗ the newest release is $tag; the tree carries $pkg" >&2
		bad=1
	fi
	assets="$(gh release view "$tag" --repo "$slug" --json assets --jq '.assets[].name' 2>/dev/null || true)"

	for f in "${files[@]}"; do
		while read -r name; do
			[[ -n "$name" ]] || continue
			if grep -qxF "$name" <<<"$assets"; then
				continue
			fi
			echo "✗ $f names $name, which $tag does not publish" >&2
			bad=1
		done < <(grep -oE 'routwatch(-git)?-[0-9][0-9A-Za-z._-]*\.pkg\.tar\.zst(\.sha256)?|routwatch-(x86_64|aarch64)-linux-musl(\.sha256)?|routwatch-(amd64|arm64)\.deb(\.sha256)?|routwatch-(x86_64|aarch64)\.rpm(\.sha256)?' "$f" | sort -u)
	done

	[[ "$bad" -eq 0 ]] || fail "the docs, the release assets and the tree disagree"
	echo "version $pkg agrees in Cargo.toml, both recipes, the docs, $tag and pacman base ${installed_base:-not installed} (installed ${installed:-none})"
}
check_readme_versions

# makepkg validates the downloaded tarball against sha256sums, so a recipe that
# pins another tag's digest cannot be built while every version string above
# still agrees. The digest is derived here instead of trusted: GitHub's archive
# of a tag is byte-identical to `git archive --format=tar --prefix=<repo>-<ver>/`
# piped through GNU `gzip -cn` (git 2.56.1, gzip 1.15, measured 2026-12-03 on
# v0.10.4, v0.10.5 and v0.10.6). Another compressor or level gives another
# digest, so without GNU gzip there is no verdict. A tag cannot pin its own
# digest, since the archive holds this very line: the pin lands after the tag,
# so only `check` refuses, and the push modes warn rather than block the tag.
# Set RELEASE_RECIPE to point the check at a fixture.
check_release_digest() {
	local recipe="${RELEASE_RECIPE:-packaging/PKGBUILD.release}"
	local url ver pin have msg gz

	url="$(grep -m1 '^url=' "$recipe" 2>/dev/null | cut -d'"' -f2 || true)"
	ver="$(grep -m1 '^pkgver=' "$recipe" 2>/dev/null | cut -d= -f2 || true)"
	pin="$(grep -m1 '^sha256sums=' "$recipe" 2>/dev/null | grep -oE '[0-9a-f]{64}' | head -n1 || true)"
	if [[ -z "$url" || -z "$ver" || -z "$pin" ]]; then
		fail "$recipe carries no url=, no pkgver= or no sha256sums= digest"
	fi
	if ! git rev-parse -q --verify "refs/tags/v$ver" >/dev/null; then
		echo "! skipped: archive digest (v$ver is not tagged yet)"
		return 0
	fi
	gz="$(gzip --version 2>/dev/null | head -n1 || true)"
	if [[ "$gz" != "gzip "* ]]; then
		echo "! skipped: archive digest (needs GNU gzip to reproduce GitHub's tarball)"
		return 0
	fi

	have="$(git archive --format=tar --prefix="${url##*/}-$ver/" "v$ver" | gzip -cn | sha256sum | cut -d' ' -f1)"
	if [[ "$pin" != "$have" ]]; then
		msg="$recipe pins $pin, but the v$ver archive hashes to $have; run updpkgsums and land the pin commit"
		[[ "$mode" == check ]] && fail "$msg"
		echo "! $msg"
		return 0
	fi
	echo "✓ $recipe pins the digest of the v$ver archive"
}
check_release_digest

# The header promises a dirty tree is refused, so the state is measured once and
# both modes report what it says instead of a fixed ✓.
dirty="$(git status --porcelain)"
dirty_n="$(printf '%s\n' "$dirty" | grep -c . || true)"

if [[ "$mode" == check ]]; then
	echo "✓ gh authenticated as: $(gh api user --jq .login)"
	if [[ "$dirty_n" -eq 0 ]]; then
		echo "✓ tree clean at $(git rev-parse --short HEAD) ($(git describe --tags --always))"
	else
		echo "! tree has $dirty_n uncommitted path(s) at $(git rev-parse --short HEAD) ($(git describe --tags --always))"
	fi
	remote="$(git remote get-url origin 2>/dev/null || echo "none yet")"
	echo "✓ origin: $remote"
	echo "→ ./scripts/publish.sh public|private"
	exit 0
fi

[[ "$dirty_n" -eq 0 ]] || fail "the tree has $dirty_n uncommitted path(s); commit before publishing"

echo "→ cargo test --locked"
cargo test --locked >/dev/null
echo "→ cargo clippy --all-targets --locked"
cargo clippy --all-targets --locked -- -D warnings >/dev/null

if ! git remote get-url origin >/dev/null 2>&1; then
	gh repo create "$(basename "$repo_root")" "--$mode" --source=. --remote=origin
fi

git push -u origin HEAD
git push --tags
echo "✓ published: $(gh repo view --json url --jq .url)"
