#!/bin/bash
# Build the CPU code a release ships (see CMakeLists.txt) into OUTDIR. On
# anything but x86-64 there's none, and OUTDIR stays empty.
#
#   packaging/cpu-code/build.sh OUTDIR
set -euo pipefail

mkdir -p "$1"
out=$(cd "$1" && pwd)
cd "$(dirname "$0")/../.."
[ "$(uname -m)" = x86_64 ] || exit 0

# whisper.cpp as the whisper-rs-sys crate has it: where cargo put the crate.
host=$(rustc -vV | sed -n 's/^host: //p')
crate=$(cargo metadata --locked --format-version 1 --filter-platform "$host" |
    grep -o '"manifest_path":"[^"]*/whisper-rs-sys-[^"/]*/Cargo.toml"' | head -1 | cut -d'"' -f4)
[ -n "$crate" ] || { echo "no whisper-rs-sys in cargo metadata" >&2; exit 1; }

build=$(mktemp -d)
trap 'rm -r "$build"' EXIT
cmake -S packaging/cpu-code -B "$build" -DWHISPER="$(dirname "$crate")/whisper.cpp" -DCMAKE_BUILD_TYPE=Release
cmake --build "$build" --parallel "${CMAKE_BUILD_PARALLEL_LEVEL:-4}"
install -m644 "$build"/out/libggml-*.so "$out/"
ls -l "$out"
