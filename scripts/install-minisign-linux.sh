#!/usr/bin/env bash
set -euo pipefail

sudo apt-get update
if LC_ALL=C apt-cache policy minisign | awk '$1 == "Candidate:" && $2 != "(none)" { found = 1 } END { exit !found }'; then
    sudo apt-get install -y minisign
    exit 0
fi

version=0.12
sha256=796dce1376f9bcb1a19ece729c075c47054364355fe0c0c1ebe5104d508c7db0
staging=$(mktemp -d)
trap 'rm -rf "$staging"' EXIT
archive="$staging/minisign.tar.gz"
prefix="$RUNNER_TEMP/minisign-$version"

curl --fail --silent --show-error --location --retry 3 \
    "https://github.com/jedisct1/minisign/archive/refs/tags/$version.tar.gz" \
    --output "$archive"
printf '%s  %s\n' "$sha256" "$archive" | sha256sum --check

sudo apt-get install -y build-essential cmake libsodium-dev pkg-config
tar -xzf "$archive" -C "$staging"
cmake -S "$staging/minisign-$version" -B "$staging/build" -DCMAKE_BUILD_TYPE=Release
cmake --build "$staging/build" --parallel 2
cmake --install "$staging/build" --prefix "$prefix"
test -x "$prefix/bin/minisign"
printf '%s/bin\n' "$prefix" >> "$GITHUB_PATH"
