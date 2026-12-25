#!/bin/sh
# Builds Konsole Capture, puts it in your app menu and adds the Sessions panel to Konsole.
# "./install.sh remove" takes it all out again, with your saved sessions.
set -e
cd "$(dirname "$0")"
bin="$HOME/.local/bin/konsole-capture"
app="$HOME/.local/share/applications/konsole-capture.desktop"
icons="$HOME/.local/share/icons/hicolor/scalable/apps"
# No dash: for "konsole-capture", icon themes without it would show their "konsole" instead.
icon="$icons/konsolecapture.svg"
old_icon="$icons/konsole-capture.svg"
data="${XDG_DATA_HOME:-$HOME/.local/share}/konsole-capture"
plugins="$HOME/.local/lib/qt6/plugins"
panel="$plugins/konsoleplugins/konsole_captureplugin.so"
env="${XDG_CONFIG_HOME:-$HOME/.config}/environment.d/konsole-capture.conf"

# Konsole doesn't install the headers a plugin needs, so they come from its source code.
build_panel() {
  for tool in konsole cmake curl sha256sum tar; do
    command -v $tool >/dev/null || { echo "$tool isn't installed"; return 1; }
  done
  version="$(QT_QPA_PLATFORM=offscreen konsole --version | awk '{print $2}')"
  name="konsole-$version"
  if [ ! -d "target/$name" ]; then
    mkdir -p target/fetch
    for place in stable Attic; do
      url="https://download.kde.org/$place/release-service/$version/src/$name.tar.xz"
      if curl -fsSL -o "target/fetch/$name.tar.xz" "$url" &&
        curl -fsSL -o "target/fetch/$name.sha256" "$url.sha256"; then break; fi
    done
    (cd target/fetch && sha256sum --quiet -c "$name.sha256") || return 1
    tar -xf "target/fetch/$name.tar.xz" -C target/fetch || return 1
    mv "target/fetch/$name" "target/$name" || return 1
    rm -r target/fetch
  fi
  cmake -S panel -B target/panel -DCMAKE_BUILD_TYPE=Release \
    -DKONSOLE_SOURCE="$PWD/target/$name" -DKONSOLE_VERSION="$version" >/dev/null &&
    cmake --build target/panel
}

if [ "$1" = remove ]; then
  rm -f "$bin" "$app" "$icon" "$old_icon" "$panel" "$env" "$data/sessions.json" "$data/sessions.tmp"
  rm -f "${XDG_RUNTIME_DIR:-/tmp}"/konsole-capture-*
  if [ -d "$data" ]; then rmdir "$data"; fi
  echo "Konsole Capture and its saved sessions are removed."
else
  cargo build --release
  install -Dm755 target/release/konsole-capture "$bin"
  install -Dm644 assets/konsole-capture.svg "$icon"
  rm -f "$old_icon"
  mkdir -p "$(dirname "$app")"
  cat > "$app" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Konsole Capture
Comment=Save Konsole windows and open them again
Exec=$bin
Icon=konsolecapture
Categories=Utility;
StartupWMClass=konsole-capture
DESKTOP
  if build_panel; then
    install -Dm755 target/panel/konsole_captureplugin.so "$panel"
    case ":$QT_PLUGIN_PATH:" in
      *":$plugins:"*) echo "The panel is in Konsole windows you open from now on: Ctrl+Shift+F3." ;;
      *)
        # Qt doesn't look in the home folder unless told to.
        mkdir -p "$(dirname "$env")"
        echo "QT_PLUGIN_PATH=$plugins\${QT_PLUGIN_PATH:+:\$QT_PLUGIN_PATH}" > "$env"
        echo "The panel will be in Konsole after you log in again: Ctrl+Shift+F3."
        ;;
    esac
  else
    echo "The app is installed, but the panel inside Konsole couldn't be built."
  fi
fi
command -v kbuildsycoca6 >/dev/null && kbuildsycoca6 >/dev/null 2>&1 || true
