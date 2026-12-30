#!/usr/bin/env bash
# Build the macOS release bundle and stage versioned artifacts under release/.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
export PATH="$HOME/.cargo/bin:$PATH"

if [[ ! -x src-tauri/resources/bin/mihomo ]]; then
  ./scripts/fetch-core.sh
fi
pnpm install --frozen-lockfile
pnpm build
pnpm tauri build

VERSION="$(node -p "require('./package.json').version")"
APP="src-tauri/target/release/bundle/macos/MP.app"
DMG="$(find src-tauri/target/release/bundle/dmg -maxdepth 1 -name 'MP_*_aarch64.dmg' | head -1)"
if [[ ! -d "$APP" || -z "$DMG" ]]; then
  echo "Release artifacts were not produced." >&2
  exit 1
fi

mkdir -p release
cp "$DMG" "release/MP-${VERSION}-macos-arm64.dmg"
rm -rf release/MP.app release/MP.zip
ditto -c -k --sequesterRsrc --keepParent "$APP" "release/MP-${VERSION}-macos-arm64.zip"
(
  cd release
  shasum -a 256 "MP-${VERSION}-macos-arm64.dmg" "MP-${VERSION}-macos-arm64.zip" > SHA256SUMS.txt
)
cat release/SHA256SUMS.txt
