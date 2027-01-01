#!/usr/bin/env bash
# Installs the latest TidyDeps.
#
#   curl -fsSL https://github.com/rohit-ludbe/tidydeps-rust/releases/latest/download/install.sh | bash
#
# macOS: TidyDeps.app into /Applications. Linux: the program into ~/.local/bin, with a
# menu entry and icon, no root needed. Both get a `tidydeps` command for the terminal
# where possible.
#
# The Mac app is signed ad hoc but not notarized by Apple. A download made with curl
# isn't quarantined, so Gatekeeper doesn't block it; the xattr step below also
# clears the flag if an earlier browser download left one behind.
set -euo pipefail

install_linux() {
  case "$(uname -m)" in
    x86_64 | amd64) ;;
    *) echo "TidyDeps for Linux is built for x86-64 only for now." >&2; exit 1 ;;
  esac
  local url="${TIDYDEPS_URL:-https://github.com/rohit-ludbe/tidydeps-rust/releases/latest/download/TidyDeps-linux-x86_64.tar.gz}"
  local bin="${TIDYDEPS_BIN:-$HOME/.local/bin}"
  local share="${XDG_DATA_HOME:-$HOME/.local/share}"
  local tmp; tmp="$(mktemp -d)"
  trap 'rm -rf "$tmp"' EXIT

  echo "Downloading TidyDeps..."
  curl -fL --progress-bar -o "$tmp/td.tar.gz" "$url"
  tar -xzf "$tmp/td.tar.gz" -C "$tmp"
  if [ ! -f "$tmp/TidyDeps/tidydeps" ]; then
    echo "The download didn't contain the tidydeps program." >&2
    exit 1
  fi
  mkdir -p "$bin" "$share/applications" "$share/icons/hicolor/256x256/apps"
  # Rename into place, so a running copy keeps working until it restarts.
  install -m 755 "$tmp/TidyDeps/tidydeps" "$bin/.tidydeps.new" && mv -f "$bin/.tidydeps.new" "$bin/tidydeps"
  install -m 644 "$tmp/TidyDeps/icon.png" "$share/icons/hicolor/256x256/apps/tidydeps.png"
  sed "s#^Exec=tidydeps#Exec=$bin/tidydeps#" "$tmp/TidyDeps/tidydeps.desktop" > "$share/applications/tidydeps.desktop"
  command -v update-desktop-database >/dev/null && update-desktop-database "$share/applications" 2>/dev/null || true

  echo "Installed $bin/tidydeps"
  echo "Open TidyDeps from your app menu, or run: tidydeps"
  case ":$PATH:" in
    *":$bin:"*) ;;
    *) echo "Note: $bin isn't on your PATH. Add it to use the tidydeps command." ;;
  esac
  exit 0
}

# Everything runs from main(), called on the last line: if the download is cut off
# halfway through `curl | bash`, bash never runs a half-written command.
main() {
case "$(uname -s)" in
  Darwin) ;;
  Linux) install_linux ;;
  *) echo "This installer is for macOS and Linux. Get the Windows app at https://github.com/rohit-ludbe/tidydeps-rust/releases/latest" >&2; exit 1 ;;
esac

URL="${TIDYDEPS_URL:-https://github.com/rohit-ludbe/tidydeps-rust/releases/latest/download/TidyDeps-macos.zip}"
DEST="${TIDYDEPS_DEST:-/Applications}"
APP="$DEST/TidyDeps.app"

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

echo "Downloading TidyDeps..."
curl -fL --progress-bar -o "$TMP/TidyDeps-macos.zip" "$URL"

echo "Unpacking..."
ditto -x -k "$TMP/TidyDeps-macos.zip" "$TMP/out"
if [ ! -d "$TMP/out/TidyDeps.app" ]; then
  echo "The download didn't contain TidyDeps.app." >&2
  exit 1
fi

# Use sudo only if this user can't write to the destination.
SUDO=""
if [ ! -w "$DEST" ] || { [ -e "$APP" ] && [ ! -w "$APP" ]; }; then
  echo "Administrator access is needed to write to $DEST."
  SUDO="sudo"
fi

# Quit a running copy so it can be replaced.
osascript -e 'tell application id "com.tidydeps.app" to quit' >/dev/null 2>&1 || true

$SUDO rm -rf "$APP"
$SUDO ditto "$TMP/out/TidyDeps.app" "$APP"
$SUDO xattr -dr com.apple.quarantine "$APP" 2>/dev/null || true

# A `tidydeps` command for the terminal, if /usr/local/bin is writable without a password.
if [ -d /usr/local/bin ] && [ -w /usr/local/bin ]; then
  ln -sf "$APP/Contents/MacOS/tidydeps" /usr/local/bin/tidydeps && echo "Terminal command: tidydeps --help"
else
  echo "Terminal command: alias tidydeps=\"$APP/Contents/MacOS/tidydeps\""
fi

echo "Installed $APP"
echo "Open it from Launchpad or Spotlight, or run: open \"$APP\""
}

main "$@"
