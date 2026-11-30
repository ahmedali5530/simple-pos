#!/usr/bin/env bash
# Phase 12: stage → dry-run → approve (disabled) → rollback.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

cleanup() {
  rm -rf "$ROOT/packages/staging/builder_happy" \
    "$ROOT/packages/staging/.backup/builder_happy" \
    "$ROOT/packages/declarative/builder_happy"
}
trap cleanup EXIT
cleanup

echo "== unit: builder (stub path; LLM needs CHASKA_BUILDER_LLM_URL) =="
# Ensure stub path even if a developer shell has LLM env set.
env -u CHASKA_BUILDER_LLM_URL -u CHASKA_BUILDER_LLM_API_KEY CHASKA_BUILDER_LLM=off \
  cargo test -p platform-runtime --lib builder --quiet

echo "Plugin builder smoke passed."
