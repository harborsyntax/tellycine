#!/usr/bin/env bash
# Puts out/tellycine.ipk on the webos-builds branch, which only ever holds the latest test build, and
# prints the commit and checksum to install it with (tools/deploy.sh).
set -euo pipefail
cd "$(dirname "$0")/.."

source=$(git rev-parse --short HEAD)
[ -z "$(git status --porcelain .)" ] || source="$source with changes"
file=$(git hash-object -w out/tellycine.ipk)
tree=$(printf '100644 blob %s\ttellycine.ipk\n' "$file" | git mktree)
commit=$(git commit-tree "$tree" -m "webOS test build from $source")
git push --quiet --force origin "$commit:refs/heads/webos-builds"
echo "commit $commit"
echo "sha256 $(sha256sum out/tellycine.ipk | cut -d" " -f1)"
