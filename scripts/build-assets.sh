#!/usr/bin/env bash
# Build the release assets of one architecture into dist/:
#
#   routwatch-<arch>-linux-musl   static binary (links nothing)
#   routwatch-<deb-arch>.deb      Debian and Ubuntu package of that binary
#   routwatch-<arch>.rpm          Fedora and openSUSE package of that binary
#
# plus one <file>.sha256 per asset. release.yml runs it on a tag and ci.yml on
# every pull request, so a packaging step that breaks shows up before a tag
# depends on it. The names carry no version: GitHub only redirects
# releases/latest/download/<name> when <name> is fixed.
#
#   scripts/build-assets.sh x86_64|aarch64
#
# Needs: a Rust toolchain with the <arch>-unknown-linux-musl target, musl-gcc,
# cargo-deb and cargo-generate-rpm. It builds natively: run it on a host of the
# same architecture.
set -euo pipefail

arch="${1:-}"
case "$arch" in
x86_64) deb_arch=amd64 ;;
aarch64) deb_arch=arm64 ;;
*)
	echo "usage: $0 x86_64|aarch64" >&2
	exit 64
	;;
esac
triple="$arch-unknown-linux-musl"
cd "$(dirname "${BASH_SOURCE[0]}")/.."

cargo build --release --locked --target "$triple"
out="target/$triple/release"
bin="$out/routwatch"
"$bin" --version
# renders with no config file at all (load_or_default)
"$bin" preview --tab bands --fixture fixtures/sample-snapshot.json \
	--config /nonexistent/config.toml --size 100x20 | grep -qi "band matrix"

# The packages install completions printed by the binary itself, so they cannot
# drift from the flags it accepts. Both packagers map target/release/ in the
# Cargo.toml asset lists to target/<triple>/release/ when given --target.
mkdir -p "$out/completions"
"$bin" --completion bash >"$out/completions/routwatch"
"$bin" --completion zsh >"$out/completions/_routwatch"
"$bin" --completion fish >"$out/completions/routwatch.fish"

mkdir -p dist
cargo deb --no-build --target "$triple" --output "dist/routwatch-$deb_arch.deb"
cargo generate-rpm --target "$triple" --output "dist/routwatch-$arch.rpm"
cp "$bin" "dist/routwatch-$arch-linux-musl"

cd dist
for f in "routwatch-$arch-linux-musl" "routwatch-$deb_arch.deb" "routwatch-$arch.rpm"; do
	sha256sum "$f" >"$f.sha256"
done
ls -l
