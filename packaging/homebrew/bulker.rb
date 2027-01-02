# Homebrew formula (binary distribution — no Rust toolchain needed).
# Canonical tap: https://github.com/labalal/homebrew-bulker
#   brew tap labalal/bulker && brew install bulker
#
# After pushing tag v1.3.0-beta.2 and the release workflow finishes, replace the two
# sha256 values with the uploaded .sha256 files before pushing the tap.
class Bulker < Formula
  desc "Music downloader wrapper: yt-dlp, gamdl + wrapper-v2, FLAC, adb push"
  homepage "https://github.com/labalal/Bulker"
  version "1.3.0-beta.2"
  license "MIT"

  if OS.mac? && Hardware::CPU.arm?
    url "https://github.com/labalal/Bulker/releases/download/v1.3.0-beta.2/bulker-rs-macos-arm64"
    sha256 "2381f51d5aa5e914583774c9f6f9b079ffd401539c0f2129ca8249bef70bfe15"
  elsif OS.linux? && Hardware::CPU.intel?
    url "https://github.com/labalal/Bulker/releases/download/v1.3.0-beta.2/bulker-rs-linux-x86_64"
    sha256 "958c9d0bd97f30ac602ca973d89901d5d291c66462990d634626cd685f6d5240"
  else
    odie "No prebuilt Bulker binary for this OS/arch — build from source: https://github.com/labalal/Bulker#install"
  end

  depends_on "ffmpeg"
  depends_on "yt-dlp"

  def install
    bin.install Dir["bulker-rs-*"].first => "bulker-rs"
  end

  def caveats
    <<~EOS
      Guided setup:
        bulker-rs setup      # browser cookies, Apple wrapper walkthrough, quality
        bulker-rs doctor     # check tools and auth

      Optional tools:
        brew install aria2                 # faster 16-connection downloads
        Docker Desktop / docker compose    # wrapper-v2 for Apple Hi-Res Lossless
        brew install android-platform-tools # adb push to phone
        gamdl (external)                   # Apple Music: uv tool install "gamdl[widevine]"
    EOS
  end

  test do
    assert_match "usage:", shell_output("#{bin}/bulker-rs not-a-command 2>&1", 2)
  end
end
