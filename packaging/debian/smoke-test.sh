#!/bin/bash
# Check an installed package starts and draws its popup: start a headless Sway,
# then fscd on it, show the popup and wait for FSC_SHOT's picture of it. Run
# by .github/workflows/deb.yml in a fresh Debian or Ubuntu container, as a
# normal user inside dbus-run-session:
#
#   dbus-run-session -- packaging/debian/smoke-test.sh /path/to/popup.png
set -euo pipefail

shot=$1
rm -f "$shot"
XDG_RUNTIME_DIR=$(mktemp -d /tmp/rt.XXXXXX)
export XDG_RUNTIME_DIR
chmod 700 "$XDG_RUNTIME_DIR"
logs=$(mktemp -d /tmp/logs.XXXXXX)

# No GPU, screen or input devices in the container.
cfg="$logs/sway.conf"
echo 'output HEADLESS-1 resolution 1920x1080' > "$cfg"
WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1 sway -c "$cfg" > "$logs/sway.log" 2>&1 &
sway=$!

socket=""
for _ in $(seq 50); do
    socket=$(find "$XDG_RUNTIME_DIR" -maxdepth 1 -type s -name 'wayland-*' -printf '%f\n' | head -1)
    [ -n "$socket" ] && break
    sleep 0.2
done
if [ -z "$socket" ]; then
    echo "Sway didn't start:" >&2
    cat "$logs/sway.log" >&2
    exit 1
fi
export WAYLAND_DISPLAY=$socket QT_QPA_PLATFORM=wayland

status=0
FSC_SHOT=$shot fscd > "$logs/fscd.out" 2>&1 &
fscd=$!
up=""
for _ in $(seq 60); do
    if ! kill -0 "$fscd" 2>/dev/null; then
        echo "fscd exited at start" >&2
        status=1
        break
    fi
    if fsc status > /dev/null 2>&1; then
        up=1
        break
    fi
    sleep 0.5
done
if [ -n "$up" ]; then
    fsc show
    for _ in $(seq 40); do
        [ -s "$shot" ] && break
        sleep 0.5
    done
    if [ -s "$shot" ]; then
        echo "popup drawn: $(stat -c %s "$shot") bytes"
    else
        echo "the popup was never drawn (no $shot)" >&2
        status=1
    fi
    fsc quit > /dev/null 2>&1 || true
elif [ "$status" = 0 ]; then
    echo "fscd never answered fsc status" >&2
    status=1
fi
for _ in $(seq 20); do
    kill -0 "$fscd" 2>/dev/null || break
    sleep 0.5
done
kill "$fscd" 2>/dev/null || true
kill "$sway" 2>/dev/null || true

echo "--- fscd output"
cat "$logs/fscd.out"
log="${XDG_STATE_HOME:-$HOME/.local/state}/fsc/fscd.log"
echo "--- $log"
cat "$log" 2>/dev/null || { echo "(no log)"; status=1; }
# No GPU here, so whisper is on the CPU: with the package's code for this
# processor (every runner has AVX2), or it's about five times slower.
if [ "$(uname -m)" = x86_64 ] && ! grep -q "its CPU code uses .*AVX2" "$logs/fscd.out" "$log" 2>/dev/null; then
    echo "whisper isn't using the CPU code for this processor" >&2
    status=1
fi
# A QML module the package should have pulled in, missing.
if grep -h "module .* is not installed" "$logs/fscd.out" "$log" 2>/dev/null; then
    echo "a QML module is missing from the package's dependencies" >&2
    status=1
fi
exit "$status"
