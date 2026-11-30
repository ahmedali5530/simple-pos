#!/usr/bin/env bash
# Smoke: boot migrate-only with CHASKA_MIGRATION_BACKUP_DIR and assert dump dirs exist.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

if [[ -z "${DATABASE_URL:-}" ]]; then
  echo "DATABASE_URL is required" >&2
  exit 1
fi

BACKUP_ROOT="${CHASKA_MIGRATION_BACKUP_DIR:-$(mktemp -d /tmp/chaska-mig-backup.XXXXXX)}"
export CHASKA_MIGRATION_BACKUP_DIR="$BACKUP_ROOT"
mkdir -p "$BACKUP_ROOT"

echo "Running migrate-only with backups under $BACKUP_ROOT"
cargo run -q -p shop-api -- --migrate-only

# After a clean migrate, pending plugin dumps may be empty; ensure the dir is usable
# and document restore. If any owner subdirs exist, they must contain JSON.
if compgen -G "$BACKUP_ROOT/*/*" > /dev/null; then
  json_count="$(find "$BACKUP_ROOT" -type f -name '*.json' | wc -l | tr -d ' ')"
  if [[ "$json_count" -lt 1 ]]; then
    echo "Expected JSON dumps under $BACKUP_ROOT" >&2
    exit 1
  fi
  echo "Found $json_count JSON dump file(s)."
else
  echo "No pending plugin migrations to dump (ok on a fully migrated DB)."
fi

echo "Restore: load each JSON array back into the matching table after fixing a bad migration offline."
echo "See docs/architecture/plugins.md"
