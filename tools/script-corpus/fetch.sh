#!/usr/bin/env bash
# Fetches the JavaScript libraries the corpus pages use, at pinned versions, into
# .tmp/script-corpus/lib (with npm, from the npm registry).
set -euo pipefail
cd "$(dirname "$0")/../.."
LIB=.tmp/script-corpus/lib
PACKAGES=(
  katex@0.19.1
  marked@18.4.1
  d3@7.9.2
  @highlightjs/cdn-assets@11.12.0
)
rm -rf "$LIB" && mkdir -p "$LIB"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
for p in "${PACKAGES[@]}"; do
  (cd "$tmp" && npm pack --silent "$p" >/dev/null)
done
for t in "$tmp"/*.tgz; do
  mkdir -p "$tmp/x" && tar -xzf "$t" -C "$tmp/x"
  case "$(basename "$t")" in
    katex-*) cp "$tmp/x/package/dist/katex.min.js" "$tmp/x/package/dist/katex.min.css" "$LIB/"
             cp -r "$tmp/x/package/dist/fonts" "$LIB/" ;;
    marked-*) cp "$tmp/x/package/lib/marked.umd.js" "$LIB/" ;;
    d3-*) cp "$tmp/x/package/dist/d3.min.js" "$LIB/" ;;
    highlightjs-cdn-assets-*) cp "$tmp/x/package/highlight.min.js" "$tmp/x/package/styles/github.min.css" "$LIB/" ;;
  esac
  rm -rf "$tmp/x"
done
ls "$LIB"
