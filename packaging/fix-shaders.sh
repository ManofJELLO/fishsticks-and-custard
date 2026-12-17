#!/usr/bin/env bash
# glslc 2026.5 (Vulkan SDK 1.4.370) refuses a shader that sets the same mode
# twice, and whisper.cpp's set_rows shaders include rte.glsl, which sets one,
# twice. The link then fails on missing set_rows_*_rte symbols. Have cargo's
# copy of whisper.cpp include it once. Run it after `cargo fetch`, before
# building; again is fine. To be dropped once whisper-rs has a newer whisper.cpp.
set -euo pipefail
shopt -s nullglob
for f in "${CARGO_HOME:-$HOME/.cargo}"/registry/src/*/whisper-rs-sys-*/whisper.cpp/ggml/src/ggml-vulkan/vulkan-shaders/rte.glsl; do
  grep -q RTE_GLSL "$f" && continue
  { printf '#ifndef RTE_GLSL\n#define RTE_GLSL\n'; cat "$f"; printf '\n#endif // RTE_GLSL\n'; } > "$f.new"
  mv "$f.new" "$f"
  echo "included once from now on: $f"
done
