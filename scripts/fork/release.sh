#!/usr/bin/env bash
# Build the fork as "Terax Fork.app" (identifier dev.terax.fork) with ad-hoc
# signing and package it as release/Terax-Fork-<version>-<arch>.dmg.
# The fork installs next to the stock Terax.app, never over it: `--install`
# copies it to /Applications and refuses to overwrite a bundle with another
# identifier.
set -euo pipefail

repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
# shellcheck source=/dev/null
source "$repo/scripts/fork/agent-env.sh"
cd "$repo"

install=0
for arg in "$@"; do
  case "$arg" in
    --install) install=1 ;;
    *) echo "unknown argument: $arg" >&2; exit 2 ;;
  esac
done

app_name="Terax Fork.app"
fork_id="dev.terax.fork"
bundle="$repo/src-tauri/target/release/bundle/macos/$app_name"

pnpm fork:build

[ -d "$bundle" ] || { echo "bundle not found: $bundle" >&2; exit 1; }

codesign --force --sign - "$bundle/Contents/MacOS/terax-cli"
codesign --force --sign - --entitlements "$repo/src-tauri/entitlements.plist" "$bundle"
codesign --verify --deep --strict "$bundle"

version="$(node -p "require('./package.json').version")"
out_dir="$repo/release"
dmg="$out_dir/Terax-Fork-$version-$(uname -m).dmg"
stage="$(mktemp -d)"
trap 'rm -rf "$stage"' EXIT
ditto "$bundle" "$stage/$app_name"
ln -s /Applications "$stage/Applications"
mkdir -p "$out_dir"
rm -f "$dmg"
hdiutil create -quiet -volname "Terax Fork" -srcfolder "$stage" -fs HFS+ -format UDZO "$dmg"

if [ "$install" -eq 1 ]; then
  dest="/Applications/$app_name"
  if [ -d "$dest" ]; then
    current_id="$(defaults read "$dest/Contents/Info.plist" CFBundleIdentifier 2>/dev/null || true)"
    if [ "$current_id" != "$fork_id" ]; then
      echo "refusing to overwrite $dest (identifier '$current_id', expected '$fork_id'); move it away first" >&2
      exit 1
    fi
  fi
  osascript -e "tell application id \"$fork_id\" to quit" >/dev/null 2>&1 || true
  pkill -f "$dest/Contents/MacOS/" 2>/dev/null || true
  rm -rf "$dest"
  ditto "$bundle" "$dest"
  echo "installed: $dest"
fi

echo "bundle: $bundle ($(du -sh "$bundle" | cut -f1))"
echo "dmg: $dmg ($(du -sh "$dmg" | cut -f1))"
