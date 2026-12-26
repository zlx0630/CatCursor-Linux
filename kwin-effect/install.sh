#!/usr/bin/env bash
# Build the KWin effect plugin for the running KWin and install it system-wide
# (it has to live in KWin's plugin directory, so pkexec asks for the password).
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
"$here/build.sh"
plugin="$here/build/kwin_effect_catcursor_hide.so"
dest="/usr/lib/qt6/plugins/kwin/effects/plugins/kwin_effect_catcursor_hide.so"
pkexec /usr/bin/install -Dm755 "$plugin" "$dest"
echo "installed $dest"
echo "CatCursor loads it on demand over KWin's Effects D-Bus interface and"
echo "unloads nothing on exit - the effect stays loaded but only hides the"
echo "cursor while CatCursor's heartbeat file is fresh."
