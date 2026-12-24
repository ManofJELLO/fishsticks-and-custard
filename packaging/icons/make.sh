#!/bin/sh
# Every picture of the icon, from the custard fish's drawing:
#   packaging/icons/make.sh            the app icon (Linux, macOS), Setup's pictures (Windows)
#                                      and custard-fish/preview.png
#   packaging/icons/make.sh ICONS      also docs/images/tray-icons.png, from `fscd --dump-icons ICONS`
# Needs resvg and ImageMagick. The SVGs themselves come from
# custard-fish/generate.py (run that first if the drawing changed).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
root=$here/../..
fish=$here/custard-fish
win=$root/packaging/windows
tmp=$(mktemp -d)
trap 'rm -r "$tmp"' EXIT

cp "$fish/custard-fish-color.svg" "$root/packaging/desktop/dev.fsc.FishsticksAndCustard.svg"

icons=${1:-}
set --
for size in 16 24 32 48 64 128 256; do
    # Without the scales and fin lines where they'd blur.
    case $size in 16|24|32) drawing=color-small ;; *) drawing=color ;; esac
    resvg -w $size "$fish/custard-fish-$drawing.svg" "$tmp/$size.png"
    set -- "$@" "$tmp/$size.png"
done
magick "$@" "$win/fsc.ico"

resvg -w 138 "$fish/custard-fish-color.svg" "$win/fsc.png"
resvg -w 264 "$fish/custard-fish-color.svg" "$tmp/side.png"
magick -size 328x628 xc:'#fbf3e4' "$tmp/side.png" -gravity center -composite -depth 8 "$win/fsc-side.png"
magick -size 328x628 xc:'#1d1916' "$tmp/side.png" -gravity center -composite -depth 8 "$win/fsc-side-dark.png"

font=$root/crates/fsc-app/fonts/0xProtoNerdFont-Regular.ttf
set --
for name in color mono-dark mono-light custard-dark custard-light; do
    case $name in *-light) bar='#1d1916' ink='#d8d4cf' ;; *) bar='#f2f0ec' ink='#333333' ;; esac
    resvg -w 300 "$fish/custard-fish-$name.svg" "$tmp/big.png"
    resvg -w 32 "$fish/custard-fish-$name-small.svg" "$tmp/32.png"
    resvg -w 22 "$fish/custard-fish-$name-small.svg" "$tmp/22.png"
    magick -size 340x420 "xc:$bar" "$tmp/big.png" -gravity north -geometry +0+15 -composite \
        "$tmp/32.png" -geometry -20+330 -composite "$tmp/22.png" -geometry +20+335 -composite \
        -font "$font" -pointsize 18 -fill "$ink" -annotate +0+380 "$name" "$tmp/preview-$name.png"
    set -- "$@" "$tmp/preview-$name.png"
done
magick "$@" +append -depth 8 "$fish/preview.png"

[ -n "$icons" ] || exit 0
cell() { # name, picture, label
    magick -size 156x136 xc:none \( "$icons/$2-64.png" \) -gravity north -geometry +0+16 -composite \
        -font "$font" -pointsize 16 -fill '#d8d4cf' -gravity north -annotate +0+88 "$3" "$tmp/cell-$1.png"
}
cell 1 custardfish-dark-idle ready
cell 2 custardfish-dark-rec recording
cell 3 custardfish-dark-muted 'wake muted'
# The black one, on a piece of light bar.
magick -size 156x136 xc:none -fill '#f2f0ec' -draw 'roundrectangle 34,12 121,83 10,10' \
    "$icons/custardfish-light-idle-64.png" -gravity north -geometry +0+16 -composite \
    -font "$font" -pointsize 16 -fill '#d8d4cf' -gravity north -annotate +0+88 'light bar' "$tmp/cell-4.png"
cell 5 custardfish-mono-dark-idle macOS
cell 6 fishbone-dark-idle fishbone
cell 7 fez-dark-idle fez
magick "$tmp/cell-1.png" "$tmp/cell-2.png" "$tmp/cell-3.png" "$tmp/cell-4.png" "$tmp/cell-5.png" "$tmp/cell-6.png" "$tmp/cell-7.png" \
    -background none +append "$tmp/row.png"
magick -size 1092x136 xc:none -fill '#1d1916' -draw 'roundrectangle 0,0 1091,135 16,16' "$tmp/row.png" -composite -depth 8 \
    "$root/docs/images/tray-icons.png"
