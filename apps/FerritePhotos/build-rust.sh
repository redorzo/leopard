#!/bin/bash
# Compile le client Rust Ferrite pour iPhone, simulateur et Mac, puis assemble
# FerriteKit.xcframework utilisé par le projet Xcode.
set -euo pipefail
cd "$(dirname "$0")/../.."
ROOT="$PWD"
OUT="$ROOT/apps/FerritePhotos/FerriteKit.xcframework"
export CARGO_TARGET_DIR="$ROOT/target-apple"
export IPHONEOS_DEPLOYMENT_TARGET=17.0
export MACOSX_DEPLOYMENT_TARGET=14.0

# Les cibles iOS viennent de rustup : on force son cargo ET son rustc (un Rust
# installé par Homebrew passerait sinon devant, sans bibliothèque standard iOS).
CARGO="cargo"
if command -v rustup >/dev/null; then
  CARGO="$(rustup which cargo --toolchain stable)"
  export RUSTC="$(rustup which rustc --toolchain stable)"
fi

TARGETS=(aarch64-apple-ios aarch64-apple-ios-sim aarch64-apple-darwin)
for t in "${TARGETS[@]}"; do
  echo "▸ ferrite-ffi pour $t"
  $CARGO build -p ferrite-ffi --profile apple --target "$t"
done

rm -rf "$OUT"
ARGS=()
for t in "${TARGETS[@]}"; do
  ARGS+=(-library "$CARGO_TARGET_DIR/$t/apple/libferrite_ffi.a" -headers "$ROOT/crates/ferrite-ffi/include")
done
xcodebuild -create-xcframework "${ARGS[@]}" -output "$OUT"
echo "✔ $OUT"
