#!/usr/bin/env bash
# Build the KWin effect plugin against the source tree of the running KWin.
# KWin ships no development headers on Arch/Manjaro, so the matching upstream
# release tarball is downloaded into ~/.cache and used for the headers.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ver="$(kwin_wayland --version 2>/dev/null | awk '{print $2}')"
if [[ -z "$ver" ]]; then
    echo "cannot detect KWin version (kwin_wayland --version)" >&2
    exit 1
fi
if [[ -f /usr/include/kwin/effect/effect.h ]]; then
    src="/usr/include/kwin"
else
    cache="${KWIN_SRC_CACHE:-$HOME/.cache/catcursor-kwin-effect}"
    src="$cache/kwin-$ver"
    if [[ ! -f "$src/src/effect/effect.h" ]]; then
        mkdir -p "$cache"
        echo "downloading KWin $ver source for headers..."
        curl -fsSL "https://download.kde.org/stable/plasma/$ver/kwin-$ver.tar.xz" -o "$cache/kwin-$ver.tar.xz"
        tar -xf "$cache/kwin-$ver.tar.xz" -C "$cache"
    fi
fi

cmake -S "$here" -B "$here/build" -G Ninja -DCMAKE_BUILD_TYPE=Release -DKWIN_SRC="$src"
ninja -C "$here/build"
echo "built: $here/build/kwin_effect_catcursor.so"
