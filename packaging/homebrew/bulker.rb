# Homebrew formula (binary distribution — no Rust toolchain needed at install).
# Canonical copy lives in the tap: https://github.com/labalal/homebrew-bulker
#   brew tap labalal/bulker && brew install bulker
class Bulker < Formula
  desc "Terminal music downloader: Apple Music via gamdl (AAC/ALAC), YouTube via yt-dlp, adb push to phone"
  homepage "https://github.com/labalal/Bulker"
  version "1.2.0-beta.4"
  license "MIT"

  if OS.mac? && Hardware::CPU.arm?
    url "https://github.com/labalal/Bulker/releases/download/v1.2.0-beta.4/bulker-rs-macos-arm64"
    sha256 "fddf2fee0dffd985536a2bc4fdec7f26be25ae2a1dd948a999bb19b70e13321e"
  elsif OS.linux? && Hardware::CPU.intel?
    url "https://github.com/labalal/Bulker/releases/download/v1.2.0-beta.4/bulker-rs-linux-x86_64"
    sha256 "445b91dfeafa48514c7d012db203ab13fcb2b7d3e67574aae3b88a7a6ee6eee1"
  else
    odie "No prebuilt Bulker binary for this OS/arch — build from source: https://github.com/labalal/Bulker#install"
  end

  depends_on "ffmpeg"
  depends_on "aria2"
  depends_on "yt-dlp"
  depends_on "android-platform-tools"

  def install
    bin.install Dir["bulker-rs-*"].first => "bulker-rs"
  end

  def caveats
    <<~EOS
      Setup (5 minutes):
        1. Apple Music (optional):  brew install gamdl   # or: uv tool install "gamdl[widevine]"
                                    gamdl auth           # follow the wizard (AAC works with token/cookies;
                                                         # ALAC lossless additionally needs wrapper-v2 in Docker)
        2. YouTube Music:           sign in at music.youtube.com in Firefox (or Chrome/Safari), then:
                                    echo 'export YT_COOKIES_FROM_BROWSER=firefox' >> ~/.zshrc  # or ~/.bashrc
                                      (alternative: cookies.txt — see Bulker README "YouTube Music auth")
        3. Run:                     bulker-rs            # TUI menu
                                    bulker-rs music      # paste-URL download loop
                                    bulker-rs push       # send music to your phone (USB, android-platform-tools)
    EOS
  end

  test do
    assert_match "usage:", shell_output("#{bin}/bulker-rs not-a-command 2>&1", 2)
  end
end
