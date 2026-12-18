#!/usr/bin/env bash
# Build both static Linux packages. Run from a checkout, not a downloaded archive.
set -euo pipefail
cd "$(dirname "$0")/.."
version=$(python3 -c 'import tomllib; print(tomllib.load(open("crates/dtree/Cargo.toml", "rb"))["package"]["version"])')
if [[ ${GITHUB_REF_TYPE:-} == tag && $GITHUB_REF_NAME != "tui-v$version" ]]; then
    echo "Expected tag tui-v$version" >&2
    exit 1
fi
host=$(rustc -vV | awk '/^host:/{print $2}')
linker="$(rustc --print sysroot)/lib/rustlib/$host/bin/rust-lld"
export CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER="$linker"
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER="$linker"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$PWD=/src --remap-path-prefix=$HOME=/builder -Cstrip=symbols"
cargo build --locked --release -p dtree --target x86_64-unknown-linux-musl --target aarch64-unknown-linux-musl
out="$CARGO_TARGET_DIR/tui-release/$version"
mkdir -p "$out"
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
for arch in x86_64 aarch64; do
    name="dtree-$version-linux-$arch"
    mkdir -p "$work/$name/docs" "$work/$name/assets/tui"
    install -m755 "$CARGO_TARGET_DIR/$arch-unknown-linux-musl/release/dtree" "$work/$name/dtree"
    install -m644 LICENSE README.md "$work/$name/"
    install -m644 docs/explorer.md docs/tui-release.md "$work/$name/docs/"
    install -m644 assets/tui/*.png "$work/$name/assets/tui/"
    tar --sort=name --mtime=@0 --owner=0 --group=0 --numeric-owner -C "$work" -cf - "$name" | gzip -n > "$out/$name.tar.gz"
done
(cd "$out" && sha256sum "dtree-$version-linux-"{aarch64,x86_64}.tar.gz >SHA256SUMS)
printf 'Packages: %s\n' "$out"
