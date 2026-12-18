#!/usr/bin/env bash
# Validate the actual distributables, including an ARM64 scan under QEMU.
set -euo pipefail
cd "$(dirname "$0")/.."
version=$(python3 -c 'import tomllib; print(tomllib.load(open("crates/dtree/Cargo.toml", "rb"))["package"]["version"])')
cd "${CARGO_TARGET_DIR:-target}/tui-release/$version"
sha256sum --check SHA256SUMS
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
mkdir "$work/fixture" "$work/home"
printf 'one file' > "$work/fixture/sample.txt"
export HOME="$work/home" XDG_CONFIG_HOME="$work/home/config" XDG_CACHE_HOME="$work/home/cache" XDG_STATE_HOME="$work/home/state"
for arch in x86_64 aarch64; do
    name="dtree-$version-linux-$arch"
    tar -xzf "$name.tar.gz" -C "$work"
    test -s "$work/$name/LICENSE"
    test -s "$work/$name/docs/explorer.md"
    bin="$work/$name/dtree"
    test -x "$bin"
    runner=()
    if [[ $(uname -m) != "$arch" ]]; then
        runner=("$(command -v "qemu-$arch-static" || command -v "qemu-$arch")")
    fi
    test "$("${runner[@]}" "$bin" --version)" = "dtree $version"
    "${runner[@]}" "$bin" --fresh --mode memory --json "$work/fixture" | python3 -c '
import sys, json
root = json.load(sys.stdin)["tree"]
assert root["files"] == 1 and root["apparent_bytes"] == 8, "unexpected directory totals"
'
    echo "$arch: version and isolated scan passed"
done
