# Releasing, branches, CI, packaging

## Branch workflow

Recommended model (same on GitHub and Codeberg):

```
main      stable releases, protected
  ^
  | release PR (dev -> main), then tag vX.Y.Z
dev       integration branch, protected
  ^
  | PR (feat/* -> dev)
feat/*    short-lived feature work
fix/*     short-lived bug fixes
```

- Start feature branches from `dev`, not `main`.
- Prefer `feat/<name>` consistently (do not mix `feature/` and `feat/`).
- Both remotes should mirror `main` and `dev`:
  `git push origin dev && git push codeberg dev`.
- CI runs on push to `main`, `dev`, `feat/**`, `feature/**`, `fix/**`, and on
  PRs to `main`/`dev`.
- Release workflow runs only for tags `v*`; it builds Linux x86_64, Windows
  x86_64, and macOS arm64.

### Current branch cleanup

| Branch | State | Action |
|--------|-------|--------|
| `main` | has merged audit/ALAC work | keep |
| `origin/dev`, `codeberg/dev` | older than `main` | reset `dev` to `main`, then use it |
| `feat/system-design-audit` | merged into `main` | delete |
| `feature/provider-settings-tabs` | unmerged experimental branch (~3.5k lines) | port nothing else; close/delete after review |
| `revamp` | old beta branch | archive/delete after confirming tags exist |
| `feat/redesign-audio` | this redesign (same `rust/` crate) | test on Nix, then PR to `dev` |

Note: `origin/dev` is currently 41 commits behind `origin/main`. A PR from
`feat/redesign-audio` into `dev` will include the newer `main` work. If you
want a small PR, first fast-forward `dev` to `main` (or merge `main` into
`dev`), then open the PR. Test the feature branch directly if you do not want
to touch `dev` yet.

## CI jobs

- GitHub: `.github/workflows/ci.yml`
  - `cargo fmt --manifest-path rust/Cargo.toml --check`
  - `cargo clippy --manifest-path rust/Cargo.toml --all-targets -- -D warnings`
  - `cargo test --manifest-path rust/Cargo.toml`
  - release build on Ubuntu and Windows
- Codeberg/Forgejo: `.forgejo/workflows/ci.yml` mirrors lint/test/build on
  Linux. Codeberg has no hosted Windows runner by default; Windows is covered
  by GitHub CI.
- Release: `.github/workflows/rust.yml` on tag `v*` uploads
  `bulker-rs-linux-x86_64`, `bulker-rs-windows-x86_64.exe`,
  `bulker-rs-macos-arm64`, checksums, `install.sh`, and `install.ps1`.

## Release steps

1. Merge all feature branches into `dev` (`dev` is the integration/release
   branch; `main` simply follows it).
2. Update version in `rust/Cargo.toml`, `packaging/`, `flake.nix`, installers.
3. Tag and push:

   ```sh
   git tag v1.3.0-beta.1
   git push origin dev v1.3.0-beta.1
   git push codeberg dev
   ```

4. Wait for the GitHub release workflow.
5. Download the `.sha256` files from the release.

## AUR

- Checked on 2026-12-30: AUR package name `bulker` is free
  (`resultcount: 0`).
- AUR hosts PKGBUILDs, not binary uploads. A source package is the normal
  form; a binary package must be named `bulker-bin` and follow AUR binary
  packaging rules.
- Do not bundle Apple proprietary packages, wrapper-v2 images, DRM code, or
  user credentials.
- After tagging `v1.3.0-beta.1`, run `updpkgsums` in the AUR repo to replace `SKIP`,
  regenerate `.SRCINFO`:

  ```sh
  cd packaging/aur
  updpkgsums
  makepkg --printsrcinfo > .SRCINFO
  ```

- First publish (name free):

  ```sh
  git clone ssh://aur@aur.archlinux.org/bulker.git
  cp packaging/aur/PKGBUILD packaging/aur/.SRCINFO bulker/
  cd bulker
  git add PKGBUILD .SRCINFO
  git commit -m "Initial import: bulker 1.3.0beta1"
  git push origin master
  ```

- If you use `labalal/aur-bulker` as the GitHub mirror, push the updated files
  there too.

## Homebrew tap

- Tap repo: `https://github.com/labalal/homebrew-bulker`.
- After release, copy `packaging/homebrew/bulker.rb` and replace both SHA-256
  placeholders with the release `.sha256` values.
- Test locally:

  ```sh
  brew style --fix packaging/homebrew/bulker.rb
  brew install --build-from-source ./packaging/homebrew/bulker.rb
  ```

## Nix flake

- `flake.nix` builds the `rust/` crate with `cargoRoot = "rust"` and
  `importCargoLock` using `rust/Cargo.lock` (no manual `cargoHash`).
- Runtime tools `yt-dlp`, `ffmpeg`, and `aria2` are wrapped onto PATH.
- Build and test:

  ```sh
  nix flake check
  nix build .#default
  ./result/bin/bulker-rs doctor
  ```

- If `importCargoLock` complains on an older nixpkgs, update the
  `nixpkgs.url` input to a recent `nixos-unstable`.
- Update `version` in `flake.nix` and packaging files for each release.
