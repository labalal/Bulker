{
  description = "Bulker — cross-platform music downloader wrapper";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
  };

  outputs = { self, nixpkgs }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" "x86_64-darwin" "aarch64-darwin" ];
      forAll = f: nixpkgs.lib.genAttrs systems (system: f (import nixpkgs { inherit system; }));
    in {
      packages = forAll (pkgs:
        let
          bulker = pkgs.rustPlatform.buildRustPackage {
            pname = "bulker";
            version = "1.3.0-beta.2";
            src = ./.;
            cargoRoot = "rust";
            cargoDeps = pkgs.rustPlatform.importCargoLock {
              lockFile = ./rust/Cargo.lock;
            };
            nativeBuildInputs = [ pkgs.makeWrapper ];
            postInstall = ''
              wrapProgram $out/bin/bulker-rs \
                --prefix PATH : ${pkgs.lib.makeBinPath [
                  pkgs.yt-dlp
                  pkgs.ffmpeg
                  pkgs.aria2
                ]}
            '';
            meta = with pkgs.lib; {
              description = "Cross-platform music downloader wrapper (yt-dlp, gamdl + wrapper-v2, FLAC)";
              homepage = "https://github.com/labalal/Bulker";
              license = licenses.mit;
              mainProgram = "bulker-rs";
              platforms = platforms.unix;
            };
          };
        in {
          inherit bulker;
          default = bulker;
        });

      devShells = forAll (pkgs: {
        default = pkgs.mkShell {
          packages = with pkgs; [
            rustc
            cargo
            clippy
            rustfmt
            yt-dlp
            ffmpeg
            aria2
          ];
        };
      });

      formatter = forAll (pkgs: pkgs.nixfmt-rfc-style);
    };
}
