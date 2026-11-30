# Manifest v3 (draft)

JSON package manifest for Tier B (sandboxed) plugins and future declarative packages.
Tier A continues to use Rust `PluginManifest` v1/v2 compiled into the binary.

Status: **v3 shape frozen for 0.1.0** alongside `chaska:host@0.1.0`.
- Phase 7: `tier: "declarative"` — [declarative-packages.md](declarative-packages.md)
- Phase 8: `tier: "sandbox"` — [wasm-packages.md](wasm-packages.md) + `package.wasm`

## Sketch

```json
{
  "manifest_version": 3,
  "id": "loyalty.points",
  "name": "Loyalty points",
  "version": "1.0.0",
  "kernel": "^1.0",
  "description": "Earn and redeem points on bill post.",
  "tier": "sandbox",
  "permissions": ["catalog.items.read", "loyalty.points.write"],
  "events": [
    { "type": "sales.bill_posted", "version": 4 }
  ],
  "capabilities": [
    {
      "id": "loyalty.balance",
      "kind": "query",
      "permission": "loyalty.points.read",
      "effect": "read",
      "input_schema": { "type": "object", "properties": { "customer": { "type": "string" } } },
      "output_schema": { "type": "object" }
    }
  ],
  "entities": [
    {
      "name": "point_ledger",
      "fields": [
        { "name": "customer", "type": "text", "indexed": true },
        { "name": "delta", "type": "int" },
        { "name": "bill_no", "type": "text" }
      ]
    }
  ],
  "settings_schema": {
    "type": "object",
    "properties": {
      "points_per_currency_unit": { "type": "number", "minimum": 0 }
    }
  },
  "hooks": [
    {
      "id": "loyalty.adjust",
      "kind": "adjust_bill",
      "on_failure": "skip",
      "cpu_ms": 25
    }
  ],
  "http_allowlist": [],
  "ui": {
    "settings_pages": [{ "id": "loyalty", "label": "Loyalty", "schema": "settings" }],
    "report_pages": [],
    "slots": []
  },
  "package": {
    "wasm": "plugin.wasm",
    "ui": "ui/",
    "checksum": "sha256-…"
  }
}
```

## Rules

- `permissions` used in code/capabilities must be a subset of `permissions` requested.
- `http_allowlist` empty means no egress; host rejects undeclared hosts.
- `entities` are created by the host in a per-plugin schema; the plugin never ships SQL migrations.
- An update that adds permissions requires a fresh operator approval (Phase 11).
- Declarative-only packages (Phase 7) set `tier: "declarative"`, omit `package.wasm` / `hooks[]`,
  and use recipe sections (`custom_fields`, `price_rules`, `print_templates`, `report_definitions`).
- `hooks[]` with `kind: adjust_bill` is **Phase 8 only** (sandboxed code). Do not put executable
  hooks in a declarative package.

## Relation to today’s manifests

| Rust / UI today | Manifest v3 |
| --- | --- |
| `PluginManifest` fields | top-level id/name/version/permissions/nav |
| `Capability` on registrar | `capabilities[]` + JSON Schema |
| `events_consumed` | `events[]` |
| `settings_pages` / `report_pages` | `ui.*` |
| `plugin.package.json` checksum | `package.checksum` |
