#!/bin/bash
# Exports a pristine copy of an app-lab enabled revision, so a benchmark measures that
# revision (not whatever else is being edited in the working tree):
#
#   export-tree.sh DEST [REV]        REV defaults to HEAD
#
# The repository is read-only. DEST must not exist yet.
set -euo pipefail
dest="${1:?usage: export-tree.sh DEST [REV]}"
rev="${2:-HEAD}"
repo="$(cd "$(dirname "$0")/../.." && pwd)"
[ -e "$dest" ] && { echo "$dest already exists" >&2; exit 1; }
# Use the revision's own hooks and Vite config for both pre-cutover and Solid measurements.
if git -C "$repo" cat-file -e "$rev:web/src/features/bench/driver.ts" 2>/dev/null; then
  frontend=web
elif git -C "$repo" cat-file -e "$rev:src/bench/driver.ts" 2>/dev/null; then
  frontend=.
else
  echo "$rev does not contain app-lab instrumentation" >&2
  exit 1
fi
mkdir -p "$dest"
git -C "$repo" archive "$rev" | tar -x -C "$dest"
if cmp -s "$repo/pnpm-lock.yaml" "$dest/pnpm-lock.yaml" && [ -d "$repo/node_modules" ]; then
  ln -s "$repo/node_modules" "$dest/node_modules"
  if [ "$frontend" = web ] && [ -d "$repo/web/node_modules" ]; then
    ln -s "$repo/web/node_modules" "$dest/web/node_modules"
  fi
else
  echo "Install the exported revision's dependencies with pnpm install --frozen-lockfile in $dest."
fi
echo "exported $rev to $dest"
