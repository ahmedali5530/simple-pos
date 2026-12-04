# Host WIT surface

Language-neutral host API for Tier B (sandboxed) plugins. Tier A Rust plugins keep today’s
traits and providers; this document is the wire surface so both tiers share meaning.

Status: **`chaska:host@0.1.0`**. Source of truth: [`wit/chaska-host.wit`](../../wit/chaska-host.wit).
Breaking changes require a new package version. Runtime: [`platform-wasm`](../../crates/platform-wasm)
(+ [wasm-packages.md](wasm-packages.md)).

## Implementation status

| Layer | Status |
| --- | --- |
| WIT file | Frozen contract |
| Host load path | **Wasmtime component model** + `wit-bindgen` / `wasmtime::component::bindgen!` |
| Guest proof | Rust crate `crates/guests/adjust-bill-gift` → `plugin.wasm` component |
| Legacy core Module ptr/len ABI | Removed after migration; fixtures must ship components |
| `capabilities.invoke` / `http.fetch` | Linked as **explicit traps** until allowlisted |

## Goals

- No ambient authority: a component only gets functions the host imports into it.
- Same product concepts as today: events, capabilities, settings, typed data access.
- Pure sale hooks stay side-effect free and time-bounded (fuel, memory, epoch/deadline, output caps).

## Package sketch (WIT)

See [`wit/chaska-host.wit`](../../wit/chaska-host.wit). World `plugin` imports `log`, `settings`,
`capabilities`, `entities`, `http` and exports `events` + `hooks`.

## Hook policy

- Input: bill draft (lines, tenders, totals) as JSON.
- Output: adjustments only (discounts, tax lines, loyalty points) — not arbitrary mutations.
- Failure policy per hook: `skip` or `block-sale`, declared in the manifest.
- Pure `adjust-bill`: host denies `settings.put`, entity writes, capabilities, and http.

## Related

- [wasm-packages.md](wasm-packages.md) — install layout and dual-run gift
- [plugin-data-api.md](plugin-data-api.md) — entities / settings / roles
- [extension-points.md](extension-points.md) — bill pipeline composition
