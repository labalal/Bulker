# Homebrew formula (binary distribution — no Rust toolchain needed at install).
# Canonical copy lives in the tap: https://github.com/labalal/homebrew-bulker
#   brew tap labalal/bulker && brew install bulker
class Bulker < Formula
  desc "Terminal music downloader: Apple Music via gamdl (AAC/ALAC), YouTube via yt-dlp, adb push to phone"
  homepage "https://github.com/labalal/Bulker"
  version "1.0.0"
  license "MIT"

  if OS.mac? && Hardware::CPU.arm?
    url "https://github.com/labalal/Bulker/releases/download/v1.0.0/bulker-rs-macos-arm64"
    sha256 "583b7d11b8a1fc47e5e92c2a2b0d8ff18452771fb72c77ecbb092b3471c00bf6"
  elsif OS.linux? && Hardware::CPU.intel?
    url "https://github.com/labalal/Bulker/releases/download/v1.0.0/bulker-rs-linux-x86_64"
    sha256 "433c4dff703d67f6461ae5759094785c18c0e3aec920f34daf2113e5c045e1a7"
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
