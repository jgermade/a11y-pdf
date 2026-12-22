#!/usr/bin/env bash
# Builds the WebAssembly module (crates/a11y-pdf-check-wasm) into this package. Needs the
# wasm32-unknown-unknown target.
set -euo pipefail
cd "$(dirname "$0")"
ROOT=../..
PROFILE=${PROFILE:-wasm-release}
cargo build --quiet --locked --manifest-path "$ROOT/Cargo.toml" --profile "$PROFILE" \
  --target wasm32-unknown-unknown -p a11y-pdf-check-wasm
cp "$ROOT/target/wasm32-unknown-unknown/$PROFILE/a11y_pdf_check_wasm.wasm" a11y_pdf_checker.wasm
echo "a11y_pdf_checker.wasm: $(stat -c %s a11y_pdf_checker.wasm) bytes, $(gzip -9 -c a11y_pdf_checker.wasm | wc -c) gzipped"
