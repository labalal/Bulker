# Maintainer: Bulker contributors
# Canonical packaging repo (GitHub mirror): https://github.com/labalal/aur-bulker
# Publish to AUR (needs your AUR account with an SSH key registered):
#   git clone https://github.com/labalal/aur-bulker && cd aur-bulker
#   makepkg --printsrcinfo > .SRCINFO && git add . && git commit -m "v1.0.0"
#   git remote add aur ssh://aur@aur.archlinux.org/bulker.git
#   git push aur HEAD:master        # first push creates the AUR package
pkgname=bulker
pkgver=1.0.0
pkgrel=1
pkgdesc="Terminal music downloader: Apple Music via gamdl (AAC/ALAC), YouTube via yt-dlp, adb push"
arch=('x86_64' 'aarch64')
url="https://github.com/labalal/Bulker"
license=('MIT')
depends=('ffmpeg' 'aria2' 'yt-dlp' 'android-tools')
makedepends=('cargo')
optdepends=('gamdl: Apple Music downloads (install via uv tool install "gamdl[widevine]")'
            'bun: faster YouTube extraction in yt-dlp')
source=("$pkgname-$pkgver.tar.gz::https://github.com/labalal/Bulker/archive/refs/tags/v$pkgver.tar.gz")
sha256sums=('cd9b126dff1d019eb2bd240b0c217ae5a4b2d8befd2e3c0cf43e5f1c19cdc89c')

build() {
  cd "$srcdir/Bulker-$pkgver"
  # Strip GCC -flto tokens from makepkg CFLAGS/CXXFLAGS/LDFLAGS: if the
  # user's makepkg.conf enables -flto=auto there, the cc crate compiles
  # the bundled sqlite3/mimalloc C code to slim LTO bytecode objects
  # that the final rustc link (lld/BFD, no GCC LTO plugin) cannot read,
  # failing with undefined mi_*/sqlite3_* symbols. Verified on Arch
  # makepkg; plain cargo/rustup and release CI do not set -flto.
  # (Rust-side LTO from Cargo.toml is unaffected.)
  export CFLAGS="$(echo "$CFLAGS" | sed 's/-flto[^ ]*//g')"
  export CXXFLAGS="$(echo "$CXXFLAGS" | sed 's/-flto[^ ]*//g')"
  export LDFLAGS="$(echo "$LDFLAGS" | sed 's/-flto[^ ]*//g')"
  cargo build --release --manifest-path rust/Cargo.toml
}

package() {
  cd "$srcdir/Bulker-$pkgver"
  install -Dm755 rust/target/release/bulker-rs "$pkgdir/usr/bin/bulker-rs"
  install -Dm644 README.md "$pkgdir/usr/share/doc/$pkgname/README.md"
}
