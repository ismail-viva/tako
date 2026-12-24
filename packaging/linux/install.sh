#!/bin/sh
# Installs Tako for your own user, in ~/.local. No root needed.
#   ./install.sh              installs, or updates what is there
#   ./install.sh --uninstall  removes it (your tasks and settings stay in ~/.local/share/tako)
set -eu

here=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
data=${XDG_DATA_HOME:-"$HOME/.local/share"}
lib="$HOME/.local/lib/tako"
bin="$HOME/.local/bin"
icon="$data/icons/hicolor/512x512/apps/tako.png"
entry="$data/applications/tako.desktop"

# takod keeps running when the window is closed, and an update needs the new one.
if [ -x "$lib/tako" ]; then
    "$lib/tako" daemon stop || true
fi

if [ "${1:-}" = "--uninstall" ]; then
    rm -f "$bin/tako" "$bin/tako-app" "$icon" "$entry"
    rm -f "${XDG_CONFIG_HOME:-"$HOME/.config"}/autostart/tako.desktop"
    rm -rf "$lib"
    echo "Tako is removed. Your tasks and settings are still in $data/tako"
    exit 0
fi

mkdir -p "$lib" "$bin" "$(dirname "$icon")" "$(dirname "$entry")"
for program in tako-app takod tako; do
    install -m 755 "$here/bin/$program" "$lib/$program"
done
install -m 644 "$here/LICENSE" "$here/THIRD-PARTY.txt" "$lib/"
ln -sf "$lib/tako" "$bin/tako"
ln -sf "$lib/tako-app" "$bin/tako-app"
install -m 644 "$here/tako.png" "$icon"
# The launcher may not have ~/.local/bin on its PATH. Tako writes this file again itself.
sed "s|^Exec=tako-app|Exec=\"$lib/tako-app\"|" "$here/tako.desktop" >"$entry"

if ldd "$lib/tako-app" 2>/dev/null | grep -q 'not found'; then
    echo "Tako is installed, but these system libraries are missing:"
    ldd "$lib/tako-app" | grep 'not found'
    exit 1
fi
echo "Tako is installed. Open it from your launcher, or run $bin/tako-app"
