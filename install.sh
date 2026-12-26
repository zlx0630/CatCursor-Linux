#!/usr/bin/env bash
# Build and install CatCursor (Linux port) into ~/.local (override with PREFIX).
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
prefix="${PREFIX:-$HOME/.local}"

cmake -S "$here" -B "$here/build" -G Ninja -DCMAKE_BUILD_TYPE=Release
ninja -C "$here/build"

install -Dm755 "$here/build/catcursor" "$prefix/bin/catcursor"
install -Dm644 "$here/dist/io.github.catcursor.desktop" \
    "$prefix/share/applications/io.github.catcursor.desktop"
install -Dm644 "$here/icons/AppIcon.png" \
    "$prefix/share/icons/hicolor/256x256/apps/io.github.catcursor.png"
update-desktop-database "$prefix/share/applications" >/dev/null 2>&1 || true
gtk-update-icon-cache -f -t "$prefix/share/icons/hicolor" >/dev/null 2>&1 || true

if [[ "${1:-}" == "--autostart" ]]; then
    mkdir -p "$HOME/.config/autostart"
    cp "$prefix/share/applications/io.github.catcursor.desktop" "$HOME/.config/autostart/"
    echo "autostart enabled"
fi

echo "installed to $prefix/bin/catcursor"
readable=0
for d in /dev/input/event*; do [[ -r "$d" ]] && readable=1 && break; done
if [[ $readable -eq 0 ]]; then
    echo
    echo "note: /dev/input is not readable, so clicks and wheel will not animate."
    echo "      install dist/70-catcursor-input.rules (see README.md) or join the input group."
fi
if [[ ! -e /usr/lib/qt6/plugins/kwin/effects/plugins/kwin_effect_catcursor_hide.so ]]; then
    echo
    echo "note: the optional KWin cursor-hide effect is not installed."
    echo "      kwin-effect/install.sh hides the system arrow while CatCursor runs."
fi
