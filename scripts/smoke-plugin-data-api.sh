#!/usr/bin/env bash
# Phase 9: DataAPI unit tests + schema provision smoke after wasm install.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

FIXTURE="$ROOT/fixtures/wasm-gift"
INSTALLED="$ROOT/packages/wasm/gift"

cleanup() {
  rm -rf "$INSTALLED"
}
trap cleanup EXIT

echo "== unit: data_api + plugin_schema =="
cargo test -p platform-runtime --lib data_api --quiet
cargo test -p platform-runtime --lib plugin_schema --quiet
cargo test -p platform-wasm --lib --quiet

echo "== install-wasm + migrate provision =="
cargo xtask plugins install-wasm "$FIXTURE" --force --enable
test -f "$INSTALLED/manifest.json"

if [[ -n "${DATABASE_URL:-}" ]]; then
  export CHASKA_WASM_DIR="$ROOT/packages/wasm"
  cargo run -q -p shop-api -- --migrate-only
  if command -v psql >/dev/null 2>&1; then
    schema="$(psql "$DATABASE_URL" -Atc "
      SELECT schema_name FROM plugin_data_schemas WHERE plugin_id = 'gift'
    ")"
    if [[ "$schema" != "plugin_gift" ]]; then
      echo "expected plugin_data_schemas.gift → plugin_gift, got: ${schema:-<missing>}" >&2
      exit 1
    fi
    exists="$(psql "$DATABASE_URL" -Atc "
      SELECT to_regclass('plugin_gift.entity_rows') IS NOT NULL
    ")"
    if [[ "$exists" != "t" ]]; then
      echo "expected plugin_gift.entity_rows to exist" >&2
      exit 1
    fi
    role="$(psql "$DATABASE_URL" -Atc "
      SELECT 1 FROM pg_roles WHERE rolname = 'plugin_gift'
    ")"
    if [[ "$role" != "1" ]]; then
      echo "expected role plugin_gift" >&2
      exit 1
    fi
    extras="$(psql "$DATABASE_URL" -Atc "
      SELECT 1 FROM information_schema.columns
      WHERE table_name = 'items' AND column_name = 'extras'
    ")"
    if [[ "$extras" != "1" ]]; then
      echo "expected items.extras column" >&2
      exit 1
    fi
    echo "plugin_gift schema + role + items.extras ok"
  fi
fi

echo "== remove-wasm =="
cargo xtask plugins remove-wasm gift
test ! -d "$INSTALLED"
cargo xtask plugins install-wasm "$FIXTURE" --force --enable

echo "Plugin data API smoke passed."
