#!/bin/sh
# Installs PS5 Presence for the current user. Run it from the unpacked folder.
set -e
cd "$(dirname "$0")"
data="${XDG_DATA_HOME:-$HOME/.local/share}"
bin="$HOME/.local/bin"
install -Dm755 ps5-presence "$bin/ps5-presence"
install -Dm755 ps5-presence-cli "$bin/ps5-presence-cli"
install -Dm644 ps5-presence.svg "$data/icons/hicolor/scalable/apps/ps5-presence.svg"
mkdir -p "$data/applications"
sed "s|^Exec=.*|Exec=\"$bin/ps5-presence\"|" ps5-presence.desktop > "$data/applications/ps5-presence.desktop"
echo "Installed. Open PS5 Presence from the application menu."
