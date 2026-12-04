# Sandbox (WASM) packages

Tier B packages ship a **Wasmtime component** that implements world `plugin` from
[`wit/chaska-host.wit`](../../wit/chaska-host.wit) (`chaska:host@0.1.0`).

The host links WIT imports via the component model. Guests must be real `.wasm` components
(see `crates/guests/adjust-bill-gift`). A native stand-in (`NativeGiftGuest`) remains only as a
**deprecated fallback** when `plugin.wasm` is missing (logged at load).

## Install

```bash
cargo xtask plugins build-guest adjust-bill-gift   # writes fixtures/wasm-gift/plugin.wasm
cargo xtask plugins install-wasm path/to/pkg --force --enable
```

Layout:

```
packages/wasm/<id>/
  manifest.json    # tier: "sandbox", manifest_version: 3
  plugin.wasm      # component (required for production)
  SIGNATURE        # optional sidecar; required when CHASKA_REQUIRE_SIGNED_PACKAGES=1
  enabled.json     # optional grants sidecar
  ui/              # optional iframe assets
```

Admin upload: `POST /api/v1/platform/registry/upload` (multipart `.chaska`) → verify → extract
disabled → enable in Plugins with permission grants (hot sync, no API restart).

## Sandbox limits

| Limit | Behavior |
| --- | --- |
| Fuel | Default 5M instructions |
| Memory | Store max memory pages capped |
| Epoch / wall | Invoke aborts past deadline |
| Output | Guest result strings capped |
| Pure adjust-bill | Denies `settings.put`, entity writes, capabilities, http |

## Dual-run with Tier A gift

When sandbox package `gift` (or `wasm.gift`) is **enabled**:

- Host-owned handlers debit/issue via the DataAPI (`plugin_gift.entity_rows`, with legacy
  `plugin_entity_rows` fallback) even if Tier A gift is disabled.
- Tier A `plugin-gift` SQL tender/issue paths are skipped so cards are not double-debited.
- Gift HTTP/UI/settings stay reachable via `sandbox_bridges` (`["gift"]`).

## Hooks vs declarative rules

1. Declarative price rules (host data)
2. Sandbox `hooks.adjust-bill` (sandboxed code; pure — no I/O writes)
3. Persist bill / tenders / outbox

`adjust-bill` output schema: [`wit/adjust-bill.schema.json`](../../wit/adjust-bill.schema.json).
