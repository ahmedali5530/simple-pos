# Sandbox (WASM) packages (Phase 8)

Tier B packages ship a Component Model–shaped guest that talks to the frozen host
surface [`wit/chaska-host.wit`](../../wit/chaska-host.wit) (`chaska:host@0.1.0`).

The runtime loads a core Wasm module that implements the same operations via a
stable JSON ABI (see `platform-wasm`); the WIT file is the contract of record.

## Install

```bash
cargo xtask plugins install-wasm path/to/pkg --force --enable
```

Layout:

```
packages/wasm/<id>/
  manifest.json    # tier: "sandbox", manifest_version: 3
  plugin.wasm
  enabled.json     # optional grants sidecar
```

## Dual-run with Tier A gift

When sandbox package `gift` (or `wasm.gift`) is **enabled**:

- Host-owned handlers debit/issue via the Phase 9 DataAPI (`plugin_gift.entity_rows`,
  with legacy `plugin_entity_rows` fallback) even if Tier A gift is disabled.
- Tier A `plugin-gift` SQL tender/issue paths are skipped so cards are not
  double-debited.
- Gift HTTP/UI/settings stay reachable: the platform exposes a `sandbox_bridges`
  list (`["gift"]`) so till redeem and settings work without turning Tier A gift
  back on. Card lookup/issue/void read and write the entity store while sandbox
  gift is on.

## Hooks vs declarative rules

1. Phase 7 declarative price rules (host data)
2. Phase 8 `hooks.adjust-bill` (sandboxed code, no I/O)
3. Persist bill / tenders / outbox

`adjust-bill` output schema: [`wit/adjust-bill.schema.json`](../../wit/adjust-bill.schema.json).
