#!/usr/bin/env bash
# Phase 7: validate, install, and exercise a declarative package (no foreign code).
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

FIXTURE="$ROOT/fixtures/declarative-happy-hour"
BAD="$ROOT/target/declarative-bad-manifest"
INSTALLED="$ROOT/packages/declarative/happy.hour"

cleanup() {
  rm -rf "$BAD" "$INSTALLED"
}
trap cleanup EXIT

echo "== validate fixture via install-decl =="
cargo xtask plugins install-decl "$FIXTURE" --force --enable
test -f "$INSTALLED/manifest.json"
test -f "$INSTALLED/enabled.json"
grep -q '"tier": "declarative"' "$INSTALLED/manifest.json"
grep -q 'sales.price_rules.apply' "$INSTALLED/enabled.json"

echo "== reject bad package =="
mkdir -p "$BAD"
cat >"$BAD/manifest.json" <<'JSON'
{
  "manifest_version": 3,
  "id": "bad.pkg",
  "name": "Bad",
  "version": "1.0.0",
  "kernel": "^1.0",
  "tier": "sandbox",
  "permissions": []
}
JSON
if cargo xtask plugins install-decl "$BAD" --force >/tmp/chaska-decl-bad.out 2>&1; then
  echo "expected install-decl to reject sandbox tier" >&2
  cat /tmp/chaska-decl-bad.out >&2
  exit 1
fi
grep -qi 'declarative\|tier\|invalid' /tmp/chaska-decl-bad.out

echo "== unit: price rule interpreter =="
cargo test -p platform-declarative --quiet

echo "== remove-decl =="
cargo xtask plugins remove-decl happy.hour
test ! -d "$INSTALLED"

# Re-install for optional DB sync proof when DATABASE_URL is set.
cargo xtask plugins install-decl "$FIXTURE" --force --enable

if [[ -n "${DATABASE_URL:-}" ]]; then
  echo "== migrate + sync declarative packages =="
  export CHASKA_DECLARATIVE_DIR="$ROOT/packages/declarative"
  cargo run -q -p shop-api -- --migrate-only
  if command -v psql >/dev/null 2>&1; then
    enabled="$(psql "$DATABASE_URL" -Atc "
      SELECT enabled::text
      FROM declarative_packages
      WHERE package_id = 'happy.hour'
        AND tenant_id = '00000000-0000-4000-8000-000000000001'
    ")"
    if [[ "$enabled" != "t" && "$enabled" != "true" ]]; then
      echo "expected happy.hour enabled after sync, got: ${enabled:-<missing>}" >&2
      exit 1
    fi
    echo "declarative_packages.happy.hour enabled=true"
  else
    echo "psql not available; skipped DB row assert"
  fi
fi

echo "Declarative package smoke passed."