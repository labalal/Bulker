#!/bin/sh
# Bulker installer: downloads the prebuilt binary for your OS/arch, verifies
# its SHA-256, installs it, and (best effort) installs runtime dependencies:
# yt-dlp, ffmpeg, aria2c, adb. gamdl is optional (--with-gamdl).
#
#   curl -fsSL https://raw.githubusercontent.com/labalal/Bulker/v1.0.0/install.sh | sh
#   ./install.sh [--system] [--no-deps] [--with-gamdl] [--version vX.Y.Z]
#
# Default install prefix is ~/.local (no sudo). --system installs to
# /usr/local/bin using sudo. End users do NOT need mise or Rust.
set -eu

REPO="labalal/Bulker"
VERSION="${BULKER_VERSION:-v1.0.0}"
PREFIX="$HOME/.local"
SYSTEM=0
DEPS=1
WITH_GAMDL=0

for arg in "$@"; do
  case "$arg" in
    --system) SYSTEM=1; PREFIX="/usr/local" ;;
    --no-deps) DEPS=0 ;;
    --with-gamdl) WITH_GAMDL=1 ;;
    --version) shift; VERSION="$1" ;;
    -h|--help)
      echo "usage: install.sh [--system] [--no-deps] [--with-gamdl] [--version TAG]"
      echo "  --system      install to /usr/local/bin (uses sudo)"
      echo "  --no-deps     skip dependency installation (binary only)"
      echo "  --with-gamdl  also install gamdl (Apple Music; needs uv or pipx)"
      exit 0 ;;
    *) echo "unknown option: $arg" >&2; exit 2 ;;
  esac
done

SUDO=""
if [ "$SYSTEM" = 1 ] && [ "$(id -u)" -ne 0 ]; then SUDO="sudo"; fi

# --- platform -------------------------------------------------------------
OS="$(uname -s)"
ARCH_RAW="$(uname -m)"
case "$OS" in
  Linux)  OS_SLUG="linux" ;;
  Darwin) OS_SLUG="macos" ;;
  *) echo "error: unsupported OS '$OS' (Linux/macOS only; build from source)" >&2; exit 1 ;;
esac
case "$ARCH_RAW" in
  x86_64|amd64) ARCH="x86_64" ;;
  arm64|aarch64) ARCH="arm64" ;;
  *) echo "error: unsupported architecture '$ARCH_RAW'" >&2; exit 1 ;;
esac
if [ "$OS_SLUG" = "macos" ] && [ "$ARCH" != "arm64" ]; then
  echo "error: no prebuilt macOS Intel binary for $VERSION; build from source (cargo build --release)" >&2
  exit 1
fi
# Release assets were named bulker-rs-* up to v1.0.0; renamed to bulker-* after.
case "$VERSION" in
  v1.0.0|v0.*) ASSET_PREFIX="bulker-rs" ;;
  *) ASSET_PREFIX="bulker" ;;
esac
ASSET="$ASSET_PREFIX-$OS_SLUG-$ARCH"
URL="https://github.com/$REPO/releases/download/$VERSION/$ASSET"

have() { command -v "$1" >/dev/null 2>&1; }
fetch() { # fetch URL DEST
  if have curl; then curl -fsSL "$1" -o "$2";
  elif have wget; then wget -q "$1" -O "$2";
  else echo "error: need curl or wget" >&2; exit 1; fi
}

# --- binary ---------------------------------------------------------------
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
echo "Downloading $ASSET ($VERSION)…"
fetch "$URL" "$TMP/bulker"
if fetch "$URL.sha256" "$TMP/$ASSET.sha256" 2>/dev/null; then
  if have sha256sum; then (cd "$TMP" && sha256sum -c "$ASSET.sha256" >/dev/null)
  elif have shasum; then (cd "$TMP" && shasum -a 256 -c "$ASSET.sha256" >/dev/null)
  else echo "warning: no sha256sum/shasum found, skipping checksum verification" >&2; fi
  echo "Checksum OK"
else
  echo "warning: no checksum file for $VERSION, skipping verification" >&2
fi
mkdir -p "$PREFIX/bin"
$SUDO install -m 0755 "$TMP/bulker" "$PREFIX/bin/bulker"
echo "Installed: $PREFIX/bin/bulker"
case ":$PATH:" in
  *":$PREFIX/bin:"*) ;;
  *) echo "note: $PREFIX/bin is not on your PATH. Add it, e.g.: export PATH=\"$PREFIX/bin:\$PATH\"" ;;
esac

# --- dependencies -----------------------------------------------------------
if [ "$DEPS" = 1 ]; then
  echo "Checking dependencies…"
  pm_install() { # pm_install PKG...
    if [ "$OS_SLUG" = macos ]; then brew install "$@";
    elif have pacman; then $SUDO pacman -S --needed --noconfirm "$@";
    elif have apt-get; then $SUDO apt-get update -qq && $SUDO apt-get install -y "$@";
    elif have dnf; then $SUDO dnf install -y "$@";
    elif have apk; then $SUDO apk add "$@";
    else echo "warning: no supported package manager found; install manually: $*" >&2; return 1; fi
  }
  need_pm=0
  have yt-dlp  || need_pm=1
  have ffmpeg  || need_pm=1
  have aria2c  || need_pm=1
  have adb     || need_pm=1
  if [ "$need_pm" = 1 ]; then
    set -- ffmpeg aria2
    [ "$OS_SLUG" = macos ] && set -- "$@" android-platform-tools yt-dlp
    [ "$OS_SLUG" = linux ] && have pacman && set -- "$@" android-tools yt-dlp
    [ "$OS_SLUG" = linux ] && have apt-get && set -- "$@" android-tools
    echo "Installing system packages: $*"
    pm_install "$@" || echo "warning: package install partially failed; see above" >&2
  fi
  if ! have yt-dlp; then
    echo "Installing yt-dlp via uv/pipx…"
    have uv   && uv tool install yt-dlp || \
    have pipx && pipx install yt-dlp || \
    python3 -m pip install --user yt-dlp || \
    echo "error: could not install yt-dlp; install it manually: https://github.com/yt-dlp/yt-dlp#installation" >&2
  fi
  if [ "$WITH_GAMDL" = 1 ] && ! have gamdl; then
    echo "Installing gamdl[widevine] (Apple Music) via uv/pipx…"
    have uv   && uv tool install 'gamdl[widevine]' || \
    have pipx && pipx install 'gamdl[widevine]' || \
    python3 -m pip install --user 'gamdl[widevine]' || \
    echo "warning: could not install gamdl; see https://github.com/glomatico/gamdl" >&2
  fi
  have bun || echo "note: bun not found (optional; speeds up YouTube extraction). Install: brew install bun / pacman -S bun / curl -fsSL https://bun.sh/install | bash"
  missing=""
  for c in yt-dlp ffmpeg aria2c adb; do have "$c" || missing="$missing $c"; done
  if [ -n "$missing" ]; then
    echo "error: still missing:$missing" >&2
    echo "Install them with your package manager, e.g.:" >&2
    echo "  Arch:  sudo pacman -S yt-dlp ffmpeg aria2 android-tools" >&2
    echo "  Debian/Ubuntu: sudo apt install yt-dlp ffmpeg aria2 android-tools" >&2
    echo "  Fedora: sudo dnf install yt-dlp ffmpeg aria2 android-tools" >&2
    echo "  macOS: brew install yt-dlp ffmpeg aria2 android-platform-tools" >&2
    exit 1
  fi
  echo "All dependencies present."
fi

echo ""
echo "Post-install check (bulker doctor):"
"$PREFIX/bin/bulker" doctor || true
echo ""
echo "Done. Run: bulker            # TUI menu"
echo "           bulker music      # download loop (Apple via gamdl, rest via yt-dlp)"
echo "           bulker push       # send music to your phone over adb"
[ "$WITH_GAMDL" = 0 ] && echo "Apple Music later? re-run with --with-gamdl, then: gamdl auth"
