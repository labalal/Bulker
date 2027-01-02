#!/bin/sh
# Bulker installer for Linux/macOS. Downloads the prebuilt binary, verifies
# SHA-256, installs it, and tries to install required runtime tools
# (yt-dlp, ffmpeg). aria2, adb and gamdl are optional.
#
#   curl -fsSL https://raw.githubusercontent.com/labalal/Bulker/main/install.sh | sh
#   ./install.sh [--system] [--no-deps] [--with-gamdl] [--version vX.Y.Z]
#
# Windows: use install.ps1 in PowerShell.
set -eu

REPO="labalal/Bulker"
VERSION="${BULKER_VERSION:-v1.3.0-beta.1}"
PREFIX="$HOME/.local"
SYSTEM=0
DEPS=1
WITH_GAMDL=0

while [ $# -gt 0 ]; do
  case "$1" in
    --system) SYSTEM=1; PREFIX="/usr/local" ;;
    --no-deps) DEPS=0 ;;
    --with-gamdl) WITH_GAMDL=1 ;;
    --version) shift; VERSION="${1:-}" ;;
    -h|--help)
      echo "usage: install.sh [--system] [--no-deps] [--with-gamdl] [--version TAG]"
      exit 0 ;;
    *) echo "unknown option: $1" >&2; exit 2 ;;
  esac
  shift
done

SUDO=""
if [ "$SYSTEM" = 1 ] && [ "$(id -u)" -ne 0 ]; then SUDO="sudo"; fi

OS="$(uname -s)"
ARCH_RAW="$(uname -m)"
case "$OS" in
  Linux)  OS_SLUG="linux" ;;
  Darwin) OS_SLUG="macos" ;;
  *) echo "error: unsupported OS '$OS' (use install.ps1 on Windows, or build from source)" >&2; exit 1 ;;
esac
case "$ARCH_RAW" in
  x86_64|amd64) ARCH="x86_64" ;;
  arm64|aarch64) ARCH="arm64" ;;
  *) echo "error: unsupported architecture '$ARCH_RAW'" >&2; exit 1 ;;
esac
if [ "$OS_SLUG" = "macos" ] && [ "$ARCH" != "arm64" ]; then
  echo "error: no prebuilt macOS Intel binary for $VERSION; build from source" >&2
  exit 1
fi
ASSET="bulker-rs-$OS_SLUG-$ARCH"
URL="https://github.com/$REPO/releases/download/$VERSION/$ASSET"

have() { command -v "$1" >/dev/null 2>&1; }
fetch() {
  if have curl; then curl -fsSL "$1" -o "$2"
  elif have wget; then wget -q "$1" -O "$2"
  else echo "error: need curl or wget" >&2; exit 1; fi
}

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
echo "Downloading $ASSET ($VERSION)…"
fetch "$URL" "$TMP/$ASSET"
if fetch "$URL.sha256" "$TMP/$ASSET.sha256" 2>/dev/null; then
  if have sha256sum; then (cd "$TMP" && sha256sum -c "$ASSET.sha256" >/dev/null)
  elif have shasum; then (cd "$TMP" && shasum -a 256 -c "$ASSET.sha256" >/dev/null)
  else echo "warning: no sha256 tool found, skipping checksum" >&2; fi
  echo "Checksum OK"
else
  echo "warning: no checksum file for $VERSION, skipping verification" >&2
fi
mkdir -p "$PREFIX/bin"
$SUDO install -m 0755 "$TMP/$ASSET" "$PREFIX/bin/bulker-rs"
echo "Installed: $PREFIX/bin/bulker-rs"
case ":$PATH:" in
  *":$PREFIX/bin:"*) ;;
  *) echo "note: $PREFIX/bin is not on your PATH. Add it: export PATH=\"$PREFIX/bin:\$PATH\"" ;;
esac

if [ "$DEPS" = 1 ]; then
  echo "Checking required tools (yt-dlp, ffmpeg)…"
  need_pm=0
  have yt-dlp || need_pm=1
  have ffmpeg || need_pm=1
  if [ "$need_pm" = 1 ]; then
    if [ "$OS_SLUG" = macos ] && have brew; then
      brew install yt-dlp ffmpeg
    elif have pacman; then
      $SUDO pacman -S --needed --noconfirm yt-dlp ffmpeg
    elif have apt-get; then
      $SUDO apt-get update -qq && $SUDO apt-get install -y yt-dlp ffmpeg
    elif have dnf; then
      $SUDO dnf install -y yt-dlp ffmpeg
    elif have apk; then $SUDO apk add yt-dlp ffmpeg
    else echo "warning: install yt-dlp and ffmpeg manually" >&2; fi
  fi
  if ! have yt-dlp; then
    echo "Installing yt-dlp via uv/pipx…"
    have uv && uv tool install yt-dlp || \
    have pipx && pipx install yt-dlp || \
    echo "error: install yt-dlp manually: https://github.com/yt-dlp/yt-dlp#installation" >&2
  fi
  if [ "$WITH_GAMDL" = 1 ] && ! have gamdl; then
    echo "Installing gamdl[widevine] (Apple Music) via uv/pipx…"
    have uv && uv tool install 'gamdl[widevine]' || \
    have pipx && pipx install 'gamdl[widevine]' || \
    echo "warning: could not install gamdl" >&2
  fi
fi

echo ""
echo "Done. Next:"
echo "  bulker-rs setup      # guided walkthrough"
echo "  bulker-rs doctor     # check setup"
echo "  bulker-rs            # menu"
