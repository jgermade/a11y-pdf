#!/bin/sh
# Fetches the parts of the Web Platform Tests the runner uses, at a pinned commit, into
# the given directory (default: .tmp/wpt at the repository root): a shallow, sparse,
# blob-filtered clone, so only those directories are downloaded.
set -eu
COMMIT=7901dcf61875fb2ace4a3cd4e3729c66fc9df06f
DIR=${1:-"$(dirname "$0")/../../.tmp/wpt"}
DIRS="css/css-page css/css-break css/css-content css/css-multicol css/css-shadow shadow-dom css/reference css/support common fonts images resources"

mkdir -p "$DIR"
cd "$DIR"
if [ ! -d .git ]; then
    git init -q
    git remote add origin https://github.com/web-platform-tests/wpt.git
fi
git sparse-checkout set $DIRS
git fetch -q --depth 1 --filter=blob:none origin "$COMMIT"
git checkout -q --detach FETCH_HEAD
echo "wpt-runner: WPT $COMMIT in $(pwd)"
