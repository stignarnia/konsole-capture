#!/bin/sh
# Builds Konsole Capture and puts it in your app menu. "./install.sh remove" takes it out again,
# with your saved sessions.
set -e
cd "$(dirname "$0")"
bin="$HOME/.local/bin/konsole-capture"
app="$HOME/.local/share/applications/konsole-capture.desktop"
icon="$HOME/.local/share/icons/hicolor/scalable/apps/konsole-capture.svg"
data="${XDG_DATA_HOME:-$HOME/.local/share}/konsole-capture"
if [ "$1" = remove ]; then
  rm -f "$bin" "$app" "$icon" "$data/sessions.json" "$data/sessions.tmp"
  rm -f "${XDG_RUNTIME_DIR:-/tmp}"/konsole-capture-*
  if [ -d "$data" ]; then rmdir "$data"; fi
  echo "Konsole Capture and its saved sessions are removed."
else
  cargo build --release
  install -Dm755 target/release/konsole-capture "$bin"
  install -Dm644 assets/konsole-capture.svg "$icon"
  mkdir -p "$(dirname "$app")"
  cat > "$app" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Konsole Capture
Comment=Save Konsole windows and open them again
Exec=$bin
Icon=konsole-capture
Categories=Utility;
StartupWMClass=konsole-capture
DESKTOP
fi
command -v kbuildsycoca6 >/dev/null && kbuildsycoca6 >/dev/null 2>&1 || true
