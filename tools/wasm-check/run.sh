#!/usr/bin/env bash
# Builds the wasm module (scripts included), renders the check pages (and the script
# corpus, when fetched) on Node, renders them natively with the same dependency
# features, and checks the PDFs are byte for byte the same. Prints sizes and times.
# Needs clang (QuickJS is C) and Node.
set -euo pipefail
cd "$(dirname "$0")/../.."
OUT=.tmp/wasm-check
PROFILE=${PROFILE:-wasm-release}
cargo build --quiet --locked --profile "$PROFILE" --target wasm32-unknown-unknown -p wasm-check
WASM=target/wasm32-unknown-unknown/$PROFILE/wasm_check.wasm
pages=(tools/wasm-check/pages/*.html)
if [ -d .tmp/script-corpus/lib ]; then
  cp tools/script-corpus/pages/*.html .tmp/script-corpus/lib/
  pages+=(.tmp/script-corpus/lib/*.html)
fi
echo "module: $(stat -c %s "$WASM") bytes, $(gzip -9 -c "$WASM" | wc -c) gzipped"
echo "--- wasm"
node tools/wasm-check/run.mjs "$WASM" "$OUT/wasm" "${pages[@]}"
echo "--- native"
cargo run --quiet --locked --release -p wasm-check --example native -- "$OUT/native" "${pages[@]}"
failed=0
for page in "${pages[@]}"; do
  name=$(basename "$page" .html)
  # deep.html goes past the wasm32 depth limit (256, 512 natively): it differs.
  [ "$name" = deep ] && continue
  if ! cmp -s "$OUT/wasm/$name.pdf" "$OUT/native/$name.pdf"; then
    echo "DIFFERENT $name"
    failed=1
  fi
done
[ $failed = 0 ] && echo "wasm and native PDFs are the same"
exit $failed
