#!/usr/bin/env bash
# Build stock RustDesk (Flutter desktop) from source on Linux x86_64 (Ubuntu/Debian).
#
# Mirrors RustDesk's CI job `build-rustdesk-linux` (.github/workflows/flutter-build.yml)
# and the bridge job (bridge.yml). See docs/BUILD_NOTES.md.
# Builds in its own checkout ($SRC_DIR, git-ignored), never in vendor/.
#
# STATUS: deferred. The controller is Windows-only for now (2026-11-27). Written from CI and never run.
#
# Usage: scripts/build-rustdesk.sh [--skip-apt] [--skip-vcpkg] [--skip-bridge]
set -euo pipefail

REPO="${REPO:-https://github.com/rustdesk/rustdesk}"
COMMIT="${COMMIT:-104ef2a86505ba4988dd7dca040aa92de49ab139}"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
SRC_DIR="${SRC_DIR:-$ROOT/build/rustdesk}"
DEV_ROOT="${DEV_ROOT:-$HOME/dev}"
RUST_TOOLCHAIN="${RUST_TOOLCHAIN:-1.75}"
FLUTTER_VERSION="${FLUTTER_VERSION:-3.24.5}"
VCPKG_COMMIT="${VCPKG_COMMIT:-9e593bb18ea69cc5095e012465dcd675a822ed0d}"
FEATURES="${FEATURES:-hwcodec,flutter,unix-file-copy-paste}"   # CI adds drm,drm-wake (needs libdrmtap)
SKIP_APT=0; SKIP_VCPKG=0; SKIP_BRIDGE=0
for a in "$@"; do case "$a" in
  --skip-apt) SKIP_APT=1;; --skip-vcpkg) SKIP_VCPKG=1;; --skip-bridge) SKIP_BRIDGE=1;;
  *) echo "unknown arg: $a" >&2; exit 2;; esac; done
step() { printf '\n==> %s\n' "$*"; }

if [ "$SKIP_APT" = 0 ]; then
  step "apt packages (from flutter-build.yml; clang/llvm unversioned for newer Ubuntu)"
  sudo apt-get update -y
  sudo apt-get install -y build-essential clang cmake curl gcc git g++ \
    libayatana-appindicator3-dev libasound2-dev libclang-dev libgstreamer1.0-dev \
    libgstreamer-plugins-base1.0-dev libgtk-3-dev libpulse-dev libva-dev libxcb-randr0-dev \
    libxcb-shape0-dev libxcb-xfixes0-dev libxdo-dev libxfixes-dev llvm-dev nasm ninja-build \
    pkg-config python3 rpm unzip wget xz-utils libssl-dev zip
fi

step "Rust $RUST_TOOLCHAIN"
command -v rustup >/dev/null || { curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal; }
# shellcheck disable=SC1091
. "$HOME/.cargo/env"
rustup toolchain install "$RUST_TOOLCHAIN" --profile minimal
export RUSTUP_TOOLCHAIN="$RUST_TOOLCHAIN"

step "Flutter $FLUTTER_VERSION"
mkdir -p "$DEV_ROOT"
if [ ! -x "$DEV_ROOT/flutter/bin/flutter" ]; then
  git clone --depth 1 --branch "$FLUTTER_VERSION" https://github.com/flutter/flutter.git "$DEV_ROOT/flutter"
fi
export PATH="$DEV_ROOT/flutter/bin:$HOME/.cargo/bin:$PATH"
flutter config --no-analytics --enable-linux-desktop >/dev/null
flutter --version

step "vcpkg @ $VCPKG_COMMIT"
export VCPKG_ROOT="${VCPKG_ROOT:-$DEV_ROOT/vcpkg}"
[ -d "$VCPKG_ROOT/.git" ] || git clone https://github.com/microsoft/vcpkg.git "$VCPKG_ROOT"
git -C "$VCPKG_ROOT" fetch --quiet origin "$VCPKG_COMMIT"
git -C "$VCPKG_ROOT" checkout --quiet "$VCPKG_COMMIT"
[ -x "$VCPKG_ROOT/vcpkg" ] || "$VCPKG_ROOT/bootstrap-vcpkg.sh" -disableMetrics

step "Source $REPO @ $COMMIT -> $SRC_DIR"
mkdir -p "$SRC_DIR"
if [ ! -d "$SRC_DIR/.git" ]; then git -C "$SRC_DIR" init -q; git -C "$SRC_DIR" remote add origin "$REPO"; fi
if [ "$(git -C "$SRC_DIR" rev-parse HEAD 2>/dev/null || true)" != "$COMMIT" ]; then
  git -C "$SRC_DIR" fetch --depth 1 origin "$COMMIT"
  git -C "$SRC_DIR" checkout -q --force "$COMMIT"
fi
git -C "$SRC_DIR" submodule update --init --recursive --depth 1
cd "$SRC_DIR"

if [ "$SKIP_VCPKG" = 0 ]; then
  step "vcpkg install (x64-linux)"
  "$VCPKG_ROOT/vcpkg" install --triplet x64-linux --x-install-root="$VCPKG_ROOT/installed"
fi

if [ "$SKIP_BRIDGE" = 0 ]; then
  step "flutter_rust_bridge codegen 1.80.1"
  cargo install --list | grep -q 'cargo-expand v1.0.95' || cargo install cargo-expand --version 1.0.95 --locked
  cargo install --list | grep -q 'flutter_rust_bridge_codegen v1.80.1' || \
    cargo install flutter_rust_bridge_codegen --version 1.80.1 --features uuid --locked
  (cd flutter && flutter pub get)
  flutter_rust_bridge_codegen --rust-input ./src/flutter_ffi.rs \
    --dart-output ./flutter/lib/generated_bridge.dart \
    --c-output ./flutter/macos/Runner/bridge_generated.h
fi

step "cargo build --lib --features $FEATURES"
# CI builds a cdylib only on Linux (flutter-build.yml:1992-1995). This changes the build
# checkout, not vendor/.
sed -i 's/crate-type = \["cdylib", "staticlib", "rlib"\]/crate-type = ["cdylib"]/' Cargo.toml
cargo build --locked --lib --features "$FEATURES" --release

step "build.py --flutter --skip-cargo"
python3 ./build.py --flutter --skip-cargo

OUT="$SRC_DIR/flutter/build/linux/x64/release/bundle/rustdesk"
[ -x "$OUT" ] || { echo "build finished but $OUT is missing" >&2; exit 1; }
echo "Built: $OUT"
