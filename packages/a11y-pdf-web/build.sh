#!/usr/bin/env bash
# Builds the WebAssembly module (crates/a11y-pdf-wasm) into this package and copies the
# Noto fonts next to it. Needs the wasm32-unknown-unknown target and clang.
set -euo pipefail
cd "$(dirname "$0")"
ROOT=../..
PROFILE=${PROFILE:-wasm-release}
cargo build --quiet --locked --manifest-path "$ROOT/Cargo.toml" --profile "$PROFILE" \
  --target wasm32-unknown-unknown -p a11y-pdf-wasm
cp "$ROOT/target/wasm32-unknown-unknown/$PROFILE/a11y_pdf_wasm.wasm" a11y_pdf.wasm
mkdir -p fonts
cp "$ROOT"/crates/a11y-pdf-fonts/fonts/noto/*.ttf "$ROOT"/crates/a11y-pdf-fonts/fonts/noto/OFL.txt fonts/
echo "a11y_pdf.wasm: $(stat -c %s a11y_pdf.wasm) bytes, $(gzip -9 -c a11y_pdf.wasm | wc -c) gzipped"
