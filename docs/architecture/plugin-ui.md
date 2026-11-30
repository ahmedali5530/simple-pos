# Plugin UI tiers (Phase 10)

The shell never injects plugin JavaScript into its own context. UI is either **trusted schema rendering** or a **sandboxed iframe**.

## Tier A — SchemaForm / SchemaTable

Shell components under `src/platform/schema/`:

| Component | Role |
| --- | --- |
| `SchemaForm.svelte` | JSON Schema → inputs (string / number / boolean) |
| `SchemaTable.svelte` | JSON Schema columns + row list |
| `SchemaSettingsPage.svelte` | Route `/settings/schema/{pluginId}` — load/save `GET\|PUT /api/v1/platform/settings/{pluginId}` |

Wiring:

- Platform settings use Tier A / sandbox `settings_schema` from `/api/v1/platform/manifest`.
- Catalog items render declarative `custom_fields` for entity `items` into `ItemForm.extras` via `SchemaForm`.
- Manifest `ui.settings_pages` with `schema: "settings"` points operators at the shell settings page.

## Tier B — Sandboxed iframe

`PluginFrame.svelte` hosts `sandbox="allow-scripts"` (no `allow-same-origin`) iframes at:

```
/plugin-ui/{plugin_id}/index.html
```

Assets are served from `packages/wasm/{id}/ui/` with CSP:

```
default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; frame-ancestors 'self'
```

Guest helper: `packages/plugin-sdk/chaska-ui.js` (also at `/plugin-sdk/chaska-ui.js`).

Host bridge: `src/platform/pluginSdk.ts` — allowlisted `postMessage` ops only:

- `settings.get` / `settings.put`
- `entities.list` / `get` / `upsert` / `delete`
- `kv.get` / `put` / `delete`
- `log`

Unknown methods are rejected. Opaque iframe origins (`"null"`) are accepted when `event.source` matches the frame.

Shell mounts the frame from **Settings → Sandbox UI** (`/settings/plugin-ui/{id}`) and from Plugin Admin links when `has_ui` is true.

## Install

`cargo xtask plugins install-wasm <dir>` copies an optional `ui/` tree next to `manifest.json` / `plugin.wasm`.

## Proof

`fixtures/wasm-gift/ui/` + `scripts/smoke-plugin-ui.sh`.

Out of scope: rewriting existing Tier A Svelte plugins into iframes; POS tender slots stay Tier A.
