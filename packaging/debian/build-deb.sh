#!/bin/bash
# Make the .deb from a finished release build (cargo build --release -p fsc-app
# -p fsc-cli), on the Debian or Ubuntu release it is for: the libraries it
# links are looked up in the packages installed there.
#
#   packaging/debian/build-deb.sh SUFFIX OUTDIR
#
# SUFFIX names the release in the version (0.16.7-1+debian13), so each
# release's package has its own file name. Built by .github/workflows/deb.yml.
set -euo pipefail

suffix=$1
out=$2
root=$(cd "$(dirname "$0")/../.." && pwd)
pkg=custard-fish
ver=$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -1)
debver="$ver-1+$suffix"
arch=$(dpkg --print-architecture)
target=${CARGO_TARGET_DIR:-$root/target}

work=$(mktemp -d)
stage="$work/$pkg"
share="$stage/usr/share"
install -Dm755 "$target/release/fscd" "$target/release/fsc" -t "$stage/usr/bin/"
# whisper's CPU code for several kinds of processor; fscd picks one.
"$root/packaging/cpu-code/build.sh" "$work/cpu-code"
for lib in "$work"/cpu-code/*.so; do
    [ -e "$lib" ] || continue # not on arm
    strip --strip-unneeded "$lib"
    install -Dm644 "$lib" -t "$stage/usr/lib/$pkg/"
done
install -Dm644 "$root/LICENSE" "$share/doc/$pkg/copyright"
install -Dm644 "$root/THIRD-PARTY.md" "$share/doc/$pkg/THIRD-PARTY.md"
install -Dm644 "$root/README.md" -t "$share/doc/$pkg/"
install -Dm644 "$root/packaging/config.example.toml" -t "$share/$pkg/"
install -Dm644 "$root/packaging/hyprland/fsc.lua" -t "$share/$pkg/hyprland/"
install -Dm644 "$root/packaging/desktop/dev.fsc.FishsticksAndCustard.desktop" -t "$share/applications/"
install -Dm644 "$root/packaging/desktop/dev.fsc.FishsticksAndCustard.svg" -t "$share/icons/hicolor/scalable/apps/"

# The shared libraries the programs link, as package dependencies (dpkg-shlibdeps
# only runs beside a debian/control).
mkdir -p "$work/debian"
printf 'Source: %s\n\nPackage: %s\nArchitecture: any\n' "$pkg" "$pkg" > "$work/debian/control"
shlibs=$(cd "$work" && dpkg-shlibdeps -O "$stage/usr/bin/fscd" "$stage/usr/bin/fsc" | sed -n 's/^shlibs:Depends=//p')
[ -n "$shlibs" ] || { echo "dpkg-shlibdeps found no libraries" >&2; exit 1; }
rm -r "$work/debian"

# What Qt loads at run time rather than linking: the Wayland platform plugin,
# the QML modules the popup and tray import (qml/*.qml), layer-shell-qt's for
# the popup on Hyprland, Sway, niri, KDE and COSMIC, and espeak-ng's phoneme
# data for the voices.
runtime="qt6-wayland, qml6-module-qtquick, qml6-module-qtquick-window, qml6-module-qtquick-controls,
 qml6-module-qtquick-layouts, qml6-module-qtquick-effects, qml6-module-qt-labs-platform,
 qml6-module-org-kde-layershell, espeak-ng-data"

mkdir -p "$stage/DEBIAN"
cat > "$stage/DEBIAN/control" <<EOF
Package: $pkg
Version: $debver
Architecture: $arch
Maintainer: ManofJELLO <4743336+ManofJELLO@users.noreply.github.com>
Installed-Size: $(du -sk --exclude=DEBIAN "$stage" | cut -f1)
Depends: $shlibs,
 $runtime
Breaks: fishsticks-and-custard (<< $ver-1)
Replaces: fishsticks-and-custard (<< $ver-1)
Recommends: mesa-vulkan-drivers, libnotify-bin, wl-clipboard, wtype, xdg-utils
Suggests: grim, slurp, fonts-noto-cjk, fonts-noto-core
Section: utils
Priority: optional
Homepage: https://github.com/ManofJELLO/custard-fish
Description: Voice desktop assistant for Wayland desktops
 Custard Fish puts an AI agent (Claude Code, Codex, Antigravity or
 OpenCode) behind a wake word, a push-to-talk key and a tray icon. Speech
 recognition and the voice run on this computer.
 .
 Install an agent and sign in to it, then run "fsc fetch-models" for the speech
 models and "fsc setup-keys" for the keyboard shortcuts.
EOF

cat > "$stage/DEBIAN/postinst" <<'EOF'
#!/bin/sh
set -e
if [ "$1" = configure ]; then
    if [ -z "$2" ]; then
        cat <<'MSG'
Custard Fish installed. If you had it as Fishsticks & Custard, everything is as
you left it: only restart it (fsc quit; fscd &). Both wake phrases work.
Else, to finish setting up (as your user):
  1. Install and sign in to an agent: the Claude Code CLI (`claude`) by default,
     or Codex, Antigravity or OpenCode (see "Choosing an agent" in the README).
  2. Download the speech models (~1 GB):  fsc fetch-models
     and check them:                        fscd --self-test
  3. Bind the keys and start it at login (each asks first):
                                            fsc setup-keys
                                            fsc autostart on
  4. Optional settings: /usr/share/custard-fish/config.example.toml
     -> ~/.config/fsc/config.toml
MSG
    else
        echo "Custard Fish updated. Restart it to use the new version: fsc quit; fscd &"
        echo "New models may be needed after some updates: fsc fetch-models"
    fi
fi
EOF
chmod 755 "$stage/DEBIAN/postinst"

mkdir -p "$out"
# Not the usual name_version_arch.deb: GitHub renames release assets with a
# "+" in them, and the apt index must name the file as it is served.
deb="$out/${pkg}_${ver}-1_${suffix}_${arch}.deb"
dpkg-deb --build --root-owner-group "$stage" "$deb"

# An empty package by the name it had up to 0.31, that brings in this one: so
# apt upgrade moves those who have that.
old=fishsticks-and-custard
mkdir -p "$work/$old/DEBIAN" "$work/$old/usr/share/doc/$old"
cp "$root/LICENSE" "$work/$old/usr/share/doc/$old/copyright"
cat > "$work/$old/DEBIAN/control" <<EOF
Package: $old
Version: $debver
Architecture: all
Maintainer: ManofJELLO <4743336+ManofJELLO@users.noreply.github.com>
Depends: $pkg (>= $ver-1)
Section: oldlibs
Priority: optional
Homepage: https://github.com/ManofJELLO/custard-fish
Description: Custard Fish by its old name (transitional package)
 Fishsticks & Custard is called Custard Fish now. This package only installs
 custard-fish, and can be removed.
EOF
dpkg-deb --build --root-owner-group "$work/$old" "$out/${old}_${ver}-1_${suffix}_all.deb"
rm -r "$work"
dpkg-deb --info "$deb"
dpkg-deb --contents "$deb"
