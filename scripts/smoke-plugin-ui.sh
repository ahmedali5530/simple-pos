#!/usr/bin/env bash
# Phase 10: schema UI assets + sandboxed plugin UI install proof.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

FIXTURE="$ROOT/fixtures/wasm-gift"
INSTALLED="$ROOT/packages/wasm/gift"
SDK="$ROOT/packages/plugin-sdk/chaska-ui.js"

cleanup() {
  rm -rf "$INSTALLED"
}
trap cleanup EXIT

echo "== prerequisites =="
test -f "$SDK"
test -f "$ROOT/src/platform/schema/SchemaForm.svelte"
test -f "$ROOT/src/platform/schema/SchemaTable.svelte"
test -f "$ROOT/src/platform/PluginFrame.svelte"
test -f "$ROOT/src/platform/pluginSdk.ts"
test -f "$FIXTURE/ui/index.html"
grep -q 'ChaskaUI' "$FIXTURE/ui/index.html"
grep -q 'settings.get' "$SDK"
grep -q 'entities.list' "$SDK"

echo "== install-wasm copies ui/ =="
cargo xtask plugins install-wasm "$FIXTURE" --force --enable
test -f "$INSTALLED/ui/index.html"
test -f "$INSTALLED/manifest.json"
grep -q 'settings_schema' "$INSTALLED/manifest.json"
grep -q '"ui"' "$INSTALLED/manifest.json"

echo "== SDK allowlist surface =="
grep -q "settings.get" "$ROOT/src/platform/pluginSdk.ts"
grep -q "entities.upsert" "$ROOT/src/platform/pluginSdk.ts"
grep -q "kv.delete" "$ROOT/src/platform/pluginSdk.ts"
grep -q "unsupported op" "$ROOT/src/platform/pluginSdk.ts"

echo "Plugin UI smoke passed."
