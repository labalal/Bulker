# Bulker — clone-and-build install (no CMake: this is a Cargo project;
# this Makefile is the familiar `make && make install` front-end).
#
#   make            # build release binary (rust/target/release/bulker-rs)
#   make install    # install to $(PREFIX)/bin (default ~/.local/bin)
#   sudo make install PREFIX=/usr/local
#   make uninstall
#   make clean
#
# Runtime dependencies (yt-dlp, ffmpeg, aria2, adb; gamdl optional for
# Apple Music) are NOT built here — see docs/USER_GUIDE.md. Run
# `bulker-rs doctor` afterwards; it names anything missing.

CARGO  ?= cargo
PREFIX ?= $(HOME)/.local
BINDIR ?= $(PREFIX)/bin
MANIFEST := rust/Cargo.toml
BIN := rust/target/release/bulker-rs

.PHONY: all build install uninstall clean check test
all: build

build:
	$(CARGO) build --release --manifest-path $(MANIFEST)

install: build
	install -Dm755 $(BIN) $(DESTDIR)$(BINDIR)/bulker-rs
	@echo "Installed $(DESTDIR)$(BINDIR)/bulker-rs — run 'bulker-rs doctor' to verify your setup."

uninstall:
	rm -f $(DESTDIR)$(BINDIR)/bulker-rs

check:
	$(CARGO) check --manifest-path $(MANIFEST)

test:
	$(CARGO) test --manifest-path $(MANIFEST)

clean:
	$(CARGO) clean --manifest-path $(MANIFEST)
