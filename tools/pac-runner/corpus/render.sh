#!/bin/sh
# Renders every HTML file of corpus/renderer to PDF with the a11y-pdf renderer, as
# <name>.a11y-pdf.pdf in the output directory, and checks each PDF with the checker.
# Usage: tools/pac-runner/corpus/render.sh OUT_DIR
set -eu
OUT=${1:?usage: render.sh OUT_DIR}
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/../../.." && pwd)
cargo build --release --locked -q -p a11y-pdf-cli --manifest-path "$ROOT/Cargo.toml"
BIN="$ROOT/target/release/a11y-pdf"
mkdir -p "$OUT"
status=0
for html in "$HERE"/renderer/*.html; do
    name=$(basename "$html" .html)
    pdf="$OUT/$name.a11y-pdf.pdf"
    if "$BIN" render "$html" -o "$pdf" >/dev/null 2>&1 && "$BIN" check "$pdf" >/dev/null 2>&1; then
        echo "ok    $name.a11y-pdf.pdf"
    else
        echo "FAIL  $name.a11y-pdf.pdf"
        status=1
    fi
done
# The form again, with fillable fields.
pdf="$OUT/forms-fillable.a11y-pdf.pdf"
if "$BIN" render "$HERE/renderer/forms.html" --fillable-forms -o "$pdf" >/dev/null 2>&1 &&
    "$BIN" check "$pdf" >/dev/null 2>&1; then
    echo "ok    forms-fillable.a11y-pdf.pdf"
else
    echo "FAIL  forms-fillable.a11y-pdf.pdf"
    status=1
fi
exit $status
