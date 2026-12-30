#!/usr/bin/env bash
# Fetch the exact mihomo binary, Wintun driver (Windows) and geodata baked into MP.
#
# Usage: ./scripts/fetch-core.sh [auto|macos-arm64|windows-x64]
# With no argument the target is detected: macOS arm64 -> macos-arm64,
# Windows (Git Bash/MSYS/Cygwin) -> windows-x64. Pass windows-x64 on macOS or
# Linux to prepare Windows release assets for cross-building.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DEST="$ROOT/src-tauri/resources"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

CORE_VERSION="1.19.36"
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

detect_target() {
  case "$(uname -s)-$(uname -m)" in
    Darwin-arm64) echo "macos-arm64" ;;
    MINGW*|MSYS*|CYGWIN*) echo "windows-x64" ;;
    *)
      echo "unsupported host $(uname -s)-$(uname -m); pass macos-arm64 or windows-x64" >&2
      return 1
      ;;
  esac
}

TARGET="${1:-auto}"
if [[ "$TARGET" == "auto" ]]; then
  TARGET="$(detect_target)"
fi

fetch_macos_arm64() {
  local url="https://github.com/MetaCubeX/mihomo/releases/download/v${CORE_VERSION}/mihomo-darwin-arm64-v${CORE_VERSION}.gz"
  local sha="ab7097e9c93227b6f60db8640b3a5057d87e6120ccaaced8f3a4f2381569618d"
  mkdir -p "$DEST/bin"
  curl -fsSL --retry 3 --max-time 300 -o "$TMP/mihomo.gz" "$url"
  gunzip -c "$TMP/mihomo.gz" > "$TMP/mihomo"
  verify "$TMP/mihomo" "$sha"
  install -m 755 "$TMP/mihomo" "$DEST/bin/mihomo"
}

fetch_windows_x64() {
  local core_url="https://github.com/MetaCubeX/mihomo/releases/download/v${CORE_VERSION}/mihomo-windows-amd64-v${CORE_VERSION}.zip"
  local core_zip_sha="be7d4d65be38412824e1e2b0a416ca05ddacaaf74153756b4f0b7285c678cde7"
  local core_exe_sha="f57bb7a7989c0a47aa48d397d0a7bd389e04780a1d2021afb34ad84da851d9aa"
  local wintun_url="https://www.wintun.net/builds/wintun-0.14.1.zip"
  local wintun_zip_sha="07c256185d6ee3652e09fa55c0b673e2624b565e02c4b9091c79ca7d2f24ef51"
  local wintun_dll_sha="e5da8447dc2c320edc0fc52fa01885c103de8c118481f683643cacc3220dafce"

  mkdir -p "$DEST/bin" "$TMP/core" "$TMP/wintun"
  curl -fsSL --retry 3 --max-time 300 -o "$TMP/mihomo-win.zip" "$core_url"
  verify "$TMP/mihomo-win.zip" "$core_zip_sha"
  unzip -q -o "$TMP/mihomo-win.zip" -d "$TMP/core"
  verify "$TMP/core/mihomo-windows-amd64.exe" "$core_exe_sha"
  install -m 755 "$TMP/core/mihomo-windows-amd64.exe" "$DEST/bin/mihomo.exe"

  curl -fsSL --retry 3 --max-time 300 -o "$TMP/wintun.zip" "$wintun_url"
  verify "$TMP/wintun.zip" "$wintun_zip_sha"
  unzip -q -o "$TMP/wintun.zip" -d "$TMP/wintun"
  verify "$TMP/wintun/wintun/bin/amd64/wintun.dll" "$wintun_dll_sha"
  install -m 644 "$TMP/wintun/wintun/bin/amd64/wintun.dll" "$DEST/bin/wintun.dll"
}

case "$TARGET" in
  macos-arm64) fetch_macos_arm64 ;;
  windows-x64) fetch_windows_x64 ;;
  *)
    echo "unknown target: $TARGET (expected macos-arm64 or windows-x64)" >&2
    exit 1
    ;;
esac

mkdir -p "$DEST/geo"
for index in "${!GEO_NAMES[@]}"; do
  name="${GEO_NAMES[$index]}"
  curl -fsSL --retry 3 --max-time 300 -o "$TMP/$name" "$GEO_BASE/$name"
  verify "$TMP/$name" "${GEO_SHAS[$index]}"
  install -m 644 "$TMP/$name" "$DEST/geo/$name"
done

if [[ "$(uname -s)" == "Darwin" && "$(uname -m)" == "x86_64" && "$TARGET" == "macos-arm64" ]]; then
  echo "Note: this script fetches the arm64 core; add an x86_64 build for Intel Macs." >&2
fi
echo "Core assets for $TARGET verified and installed under $DEST"
