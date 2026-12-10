#!/usr/bin/env bash
# Renders every corpus page with its scripts and reports their errors. Exits with an
# error when a page's scripts fail (each page checks its library did its work and
# reports with console.error when not). Run fetch.sh first.
set -euo pipefail
cd "$(dirname "$0")/../.."
OUT=.tmp/script-corpus
[ -d "$OUT/lib" ] || { echo "run tools/script-corpus/fetch.sh first" >&2; exit 2; }
cargo build --release --quiet -p a11y-pdf-cli
cp tools/script-corpus/pages/*.html "$OUT/lib/"
failed=0
for page in tools/script-corpus/pages/*.html; do
  name=$(basename "$page" .html)
  report=$(./target/release/a11y-pdf render --scripts --allow-inaccessible \
    "$OUT/lib/$name.html" -o "$OUT/$name.pdf" 2>&1 || true)
  errors=$(grep -A3 "script error" <<<"$report" || true)
  if [ -n "$errors" ]; then
    echo "FAIL $name"
    echo "$errors" | sed 's/^/  /'
    failed=1
  else
    echo "ok   $name ($OUT/$name.pdf)"
  fi
done
exit $failed
