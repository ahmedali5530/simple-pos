#!/usr/bin/env bash
# Phase 8: install sandbox gift package and exercise native guest + hooks.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

FIXTURE="$ROOT/fixtures/wasm-gift"
INSTALLED="$ROOT/packages/wasm/gift"

cleanup() {
  rm -rf "$INSTALLED"
}
trap cleanup EXIT

echo "== build gift component guest =="
rustup target add wasm32-unknown-unknown >/dev/null
cargo xtask plugins build-guest adjust-bill-gift
test -f "$FIXTURE/plugin.wasm"

echo "== unit: platform-wasm gift guest + hostile =="
cargo test -p platform-wasm --quiet
cargo test -p platform-wasm --test hostile_sandbox --quiet

echo "== install-wasm fixture (real plugin.wasm) =="
cargo xtask plugins install-wasm "$FIXTURE" --force --enable
test -f "$INSTALLED/manifest.json"
test -f "$INSTALLED/plugin.wasm"
test -f "$INSTALLED/enabled.json"
grep -q '"tier": "sandbox"' "$INSTALLED/manifest.json"

echo "== reject non-sandbox tier =="
BAD="$ROOT/target/wasm-bad"
mkdir -p "$BAD"
cat >"$BAD/manifest.json" <<'JSON'
{
  "manifest_version": 3,
  "id": "bad",
  "name": "Bad",
  "version": "1.0.0",
  "kernel": "^1.0",
  "tier": "declarative",
  "permissions": []
}
JSON
if cargo xtask plugins install-wasm "$BAD" --force >/tmp/chaska-wasm-bad.out 2>&1; then
  echo "expected install-wasm to reject declarative tier" >&2
  cat /tmp/chaska-wasm-bad.out >&2
  exit 1
fi

if [[ -n "${DATABASE_URL:-}" ]]; then
  echo "== migrate + sync sandbox packages =="
  export CHASKA_WASM_DIR="$ROOT/packages/wasm"
  cargo run -q -p shop-api -- --migrate-only
  if command -v psql >/dev/null 2>&1; then
    enabled="$(psql "$DATABASE_URL" -Atc "
      SELECT enabled::text FROM sandbox_packages
      WHERE package_id = 'gift'
        AND tenant_id = '00000000-0000-4000-8000-000000000001'
    ")"
    if [[ "$enabled" != "t" && "$enabled" != "true" ]]; then
      echo "expected gift sandbox enabled, got: ${enabled:-<missing>}" >&2
      exit 1
    fi
    echo "sandbox_packages.gift enabled=true"
  fi
fi

echo "== remove-wasm =="
cargo xtask plugins remove-wasm gift
test ! -d "$INSTALLED"
# reinstall for trap cleanup path
cargo xtask plugins install-wasm "$FIXTURE" --force --enable

echo "Sandbox gift smoke passed."
