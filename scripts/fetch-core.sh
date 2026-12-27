#!/usr/bin/env bash
# Fetch the exact mihomo binary and geodata baked into MyProxy.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DEST="$ROOT/src-tauri/resources"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

CORE_VERSION="1.19.36"
CORE_URL="https://github.com/MetaCubeX/mihomo/releases/download/v${CORE_VERSION}/mihomo-darwin-arm64-v${CORE_VERSION}.gz"
CORE_SHA="ab7097e9c93227b6f60db8640b3a5057d87e6120ccaaced8f3a4f2381569618d"
GEO_BASE="https://github.com/MetaCubeX/meta-rules-dat/releases/download/latest"

declare -a GEO_NAMES=(country.mmdb geoip.metadb geosite.dat)
declare -a GEO_SHAS=(
  fded1433834a974a398e7c8f2841246df152badbbb69264e4c14b24b98a63a66
  b81c3e34f5eda4d2c079bb21393bee87e6375c92f090d910709660af250aa503
  1539862baf6ba6116a7021f47cc1966da4df3f8422f38fb7d17791e81b7a2cd6
)

sha256_of() {
  if command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$1" | awk '{print $1}'
  else
    sha256sum "$1" | awk '{print $1}'
  fi
}

verify() {
  local file="$1" expected="$2"
  local actual
  actual="$(sha256_of "$file")"
  if [[ "$actual" != "$expected" ]]; then
    printf 'checksum mismatch for %s\n  expected %s\n  actual   %s\n' "$file" "$expected" "$actual" >&2
    return 1
  fi
}

mkdir -p "$DEST/bin" "$DEST/geo"
curl -fsSL --retry 3 --max-time 300 -o "$TMP/mihomo.gz" "$CORE_URL"
gunzip -c "$TMP/mihomo.gz" > "$TMP/mihomo"
verify "$TMP/mihomo" "$CORE_SHA"
install -m 755 "$TMP/mihomo" "$DEST/bin/mihomo"

for index in "${!GEO_NAMES[@]}"; do
  name="${GEO_NAMES[$index]}"
  curl -fsSL --retry 3 --max-time 300 -o "$TMP/$name" "$GEO_BASE/$name"
  verify "$TMP/$name" "${GEO_SHAS[$index]}"
  install -m 644 "$TMP/$name" "$DEST/geo/$name"
done

if [[ "$(uname -s)" == "Darwin" && "$(uname -m)" == "x86_64" ]]; then
  echo "Note: this script fetches the arm64 core; add an x86_64 build for Intel Macs." >&2
fi
echo "Core assets verified and installed under $DEST"
