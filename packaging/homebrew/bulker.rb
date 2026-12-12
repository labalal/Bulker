# Homebrew formula (binary distribution — no Rust toolchain needed at install).
# Canonical copy lives in the tap: https://github.com/labalal/homebrew-bulker
#   brew tap labalal/bulker && brew install bulker
class Bulker < Formula
  desc "Terminal music downloader: Apple Music via gamdl (AAC/ALAC), YouTube via yt-dlp, adb push to phone"
  homepage "https://github.com/labalal/Bulker"
  version "1.2.0-beta.5"
  license "MIT"

  if OS.mac? && Hardware::CPU.arm?
    url "https://github.com/labalal/Bulker/releases/download/v1.2.0-beta.5/bulker-rs-macos-arm64"
    sha256 "6dc5c230ae078f43757bec75c8f39e4d9751db3470cec27e6ae1c17d665ce06b"
  elsif OS.linux? && Hardware::CPU.intel?
    url "https://github.com/labalal/Bulker/releases/download/v1.2.0-beta.5/bulker-rs-linux-x86_64"
    sha256 "2da35bb6c4a82c5a9974c5dc90e8607cf5948362db8f593cb7c65276efa8622d"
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
                                      (or easiest: install the Bulker browser extension, run
                                       bulker-rs bridge, click "Send cookies / Send Apple token")
        3. Check everything:        bulker-rs doctor     # names any broken part + its fix
        4. Run:                     bulker-rs            # TUI menu
                                    bulker-rs music      # paste-URL download loop
                                    bulker-rs push       # send music to your phone (USB, android-platform-tools)
    EOS
  end

  test do
    assert_match "usage:", shell_output("#{bin}/bulker-rs not-a-command 2>&1", 2)
  end
end
