#!/usr/bin/env bash
# Compile the popup's shader (crates/fsc-app/shaders/neu.frag, HyprCustard's,
# for its styles' soft shapes) into neu.frag.qsb, which is committed so that
# building needs no qsb. Run it after changing or re-copying neu.frag, from
# HyprCustard's crates/custard-gui/shaders.
set -euo pipefail
cd "$(dirname "$0")/../../crates/fsc-app/shaders"
qsb=$(command -v qsb || echo /usr/lib/qt6/bin/qsb)
"$qsb" --glsl "100 es,120,150" --hlsl 50 --msl 12 -o neu.frag.qsb neu.frag
echo "wrote crates/fsc-app/shaders/neu.frag.qsb"
