#!/usr/bin/env bash
# Deterministic local checks that do not need admin rights or a subscription.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
export PATH="$HOME/.cargo/bin:$PATH"

echo "== frontend typecheck + production build =="
pnpm build
grep -q '"noUnusedLocals": true' tsconfig.json

echo "== Rust unit tests =="
(cd src-tauri && cargo test --lib)

echo "== bundled core =="
"$ROOT/src-tauri/resources/bin/mihomo" -v

echo "All local checks passed."
