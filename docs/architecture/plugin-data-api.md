# Plugin data API

Host-owned persistence for plugins. Guests never run raw SQL.

## Surfaces

| API | Storage | Notes |
| --- | --- | --- |
| **Entities** | Per-plugin schema `plugin_<id>.entity_rows` (document JSONB) | Declared in manifest `entities[]`. Fallback: `public.plugin_entity_rows`. |
| **Settings** | `plugin_settings` | Optional `settings_schema` validated on PUT. |
| **KV** | `plugin_kv` | `GET/PUT/DELETE /api/v1/platform/kv/{plugin_id}/{key}`. |
| **Custom fields** | `items.extras` JSONB | Declarative `custom_fields` for entity `items`. |

## Per-plugin schema + role

On sandbox install/sync/enable the host provisions:

- Schema `plugin_<sanitized_id>`
- Table `entity_rows` with tenant RLS
- Role `plugin_<sanitized_id>` (`NOLOGIN`, `statement_timeout=2s`, grants only on that schema)
- Registry row in `plugin_data_schemas`

**Guest-originated** entity/settings ops run under `SET LOCAL ROLE` to that plugin role so
`statement_timeout` and grants apply. Host admin HTTP paths stay on `platform_app`.
RLS + role together are the isolation boundary.

## WIT mapping

`chaska:host@0.1.0` `entities` / `settings` imports are wired in `platform-wasm`. Pure
`adjust-bill` denies entity writes and `settings.put` (reads may still be denied in pure mode).
