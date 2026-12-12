# Homebrew formula. Publish by creating a tap repo (github.com/labalal/homebrew-bulker),
# copying this file to Formula/bulker.rb, then users install with:
#   brew tap labalal/bulker && brew install bulker
# (Submission to homebrew-core itself goes through Homebrew's new-formula review.)
class Bulker < Formula
  desc "Terminal music downloader: Apple Music via gamdl (AAC/ALAC), YouTube via yt-dlp, adb push"
  homepage "https://github.com/labalal/Bulker"
  url "https://github.com/labalal/Bulker/archive/refs/tags/v1.2.0-beta.4.tar.gz"
  sha256 "SKIP" # fill in: shasum -a 256 of the tag tarball
  license "MIT"

  depends_on "rust" => :build
  depends_on "yt-dlp"
  depends_on "ffmpeg"
  depends_on "aria2"
  depends_on "android-platform-tools"

  def install
    system "cargo", "build", "--release", "--manifest-path", "rust/Cargo.toml"
    bin.install "rust/target/release/bulker-rs"
  end

  test do
    assert_match "usage:", shell_output("#{bin}/bulker-rs not-a-command 2>&1", 2)
  end
end
