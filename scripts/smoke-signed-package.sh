#!/usr/bin/env bash
# Phase 11: Ed25519 sign/verify + stable content hash + extract keeps SIGNATURE.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

SECRET="$ROOT/fixtures/signing/dev.secret.hex"
TRUST="$ROOT/packages/trust/publisher_keys.json"

echo "== trust fixtures =="
test -f "$SECRET"
test -f "$TRUST"
export CHASKA_TRUST_KEYS="$TRUST"

echo "== unit: signing roundtrip =="
cargo test -p platform-runtime --lib signing --quiet

echo "== CLI sign + verify + stable hash =="
PKG_DIR="$ROOT/target/smoke-signed-pkg"
OUT1="$ROOT/packages/registry/smoke-demo-0.1.0.chaska"
OUT2="$ROOT/target/smoke-demo-second.chaska"
rm -rf "$PKG_DIR" "$OUT1" "$OUT2"
mkdir -p "$PKG_DIR/ui" "$ROOT/packages/registry"
cat >"$PKG_DIR/manifest.json" <<'JSON'
{
  "manifest_version": 3,
  "id": "smoke_demo",
  "name": "Smoke Demo",
  "version": "0.1.0",
  "kernel": "^1.0",
  "tier": "sandbox",
  "permissions": ["gift.read"],
  "entities": [],
  "hooks": [],
  "events": [],
  "package": { "ui": "ui/" }
}
JSON
echo '<!doctype html><title>smoke</title>' >"$PKG_DIR/ui/index.html"

cargo xtask plugins sign "$PKG_DIR" --secret "$SECRET" --out "$OUT1"
cargo xtask plugins sign "$PKG_DIR" --secret "$SECRET" --out "$OUT2"
cargo xtask plugins verify "$OUT1"

HASH1=$(python3 -c 'import json,zipfile,sys; print(json.loads(zipfile.ZipFile(sys.argv[1]).read("SIGNATURE"))["content_sha256"])' "$OUT1")
HASH2=$(python3 -c 'import json,zipfile,sys; print(json.loads(zipfile.ZipFile(sys.argv[1]).read("SIGNATURE"))["content_sha256"])' "$OUT2")
if [[ "$HASH1" != "$HASH2" ]]; then
  echo "expected stable unsigned content hash, got $HASH1 vs $HASH2" >&2
  exit 1
fi
echo "stable content_sha256=$HASH1"

rm -rf "$PKG_DIR" "$OUT2"
# Keep registry archive for optional manual install; CI cleans via not depending on it.
rm -f "$OUT1"

echo "Signed package smoke passed."
