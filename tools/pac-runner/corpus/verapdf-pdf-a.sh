#!/bin/sh
# Renders the renderer corpus (tools/pac-runner/corpus/renderer) at every PDF/A level and
# validates the files with veraPDF, in Docker: against their level, and those of level a
# against PDF/UA-1 too.
# Usage: tools/pac-runner/corpus/verapdf-pdf-a.sh OUT_DIR
set -eu
OUT=${1:?usage: verapdf-pdf-a.sh OUT_DIR}
IMAGE=${VERAPDF_IMAGE:-verapdf/cli:v1.30.4}
ROOT=$(cd "$(dirname "$0")/../../.." && pwd)
CORPUS="$ROOT/tools/pac-runner/corpus/renderer"
cargo build --release --locked -q -p a11y-pdf-cli --manifest-path "$ROOT/Cargo.toml"
BIN="$ROOT/target/release/a11y-pdf"
mkdir -p "$OUT"
OUT=$(cd "$OUT" && pwd)
status=0

# validate DIR FLAVOUR: prints a PASS or FAIL line per file, with the failed rules.
validate() {
    docker run --rm -v "$OUT/$1:/data:ro" "$IMAGE" \
        --format text -v --flavour "$2" --recurse /data || true
}

# expect DIR FLAVOUR: every file of the directory must pass.
expect() {
    report=$(validate "$1" "$2")
    files=$(find "$OUT/$1" -name '*.pdf' | wc -l)
    passed=$(printf '%s\n' "$report" | grep -c '^PASS ' || true)
    echo "$1 as $2: $passed of $files pass"
    if [ "$files" -eq 0 ] || [ "$passed" -ne "$files" ]; then
        printf '%s\n' "$report" | grep -v '^PASS ' || true
        status=1
    fi
}

for level in 2a 2b 2u 3a 3b 3u; do
    rm -rf "${OUT:?}/$level"
    mkdir "$OUT/$level"
    for html in "$CORPUS"/*.html; do
        "$BIN" render "$html" --pdf-a "$level" --date 2026-12-22 \
            -o "$OUT/$level/$(basename "$html" .html).pdf"
    done
    # Attachments, which PDF/A-3 allows.
    case $level in
    3*)
        "$BIN" render "$CORPUS/text.html" --pdf-a "$level" --date 2026-12-22 \
            --attach "$CORPUS/text.html=The source of this document" \
            -o "$OUT/$level/with-attachment.pdf"
        ;;
    esac
    "$BIN" render "$CORPUS/forms.html" --pdf-a "$level" --date 2026-12-22 \
        --fillable-forms -o "$OUT/$level/forms-fillable.pdf"
    expect "$level" "$level"
done
expect 2a ua1
expect 3a ua1

# A file that is not PDF/A must fail, or the lines above prove nothing.
rm -rf "$OUT/none"
mkdir "$OUT/none"
"$BIN" render "$CORPUS/text.html" -o "$OUT/none/text.pdf"
if ! validate none 2a | grep -q '^FAIL '; then
    echo "veraPDF did not reject a file that is not PDF/A"
    status=1
fi
exit $status
