# Extension points (slim core)

The shipping binary includes **core, catalog, pos, inventory, cash, printing, reports** (+ admin UI).
Hot-added **declarative** and **sandbox** packages extend that host without a redeploy. They cannot
add new first-party domains (payments settle, fiscal submit, user admin) or new Tier A screens
unless a later binary release adds slots/hooks.

## Bill pipeline (POS)

Single composition site: `platform_runtime::bill_pipeline::run_adjust_pipeline`, called from POS
billing before the bill row is inserted.

| Stage | Who runs | Failure |
| --- | --- | --- |
| `before_adjust` | Host filter hook (reserved; no-op today) | Block sale |
| `declarative` | Enabled declarative `price_rules` | Per package `on_failure` |
| `sandbox_adjust` | Enabled sandbox `adjust-bill` hooks | Block or skip per hook |
| `after_adjust` | Host filter hook (reserved; no-op today) | Block sale |
| after-post (async) | `sales.bill_posted` event consumers | Deferred; does not unwind the sale |

## Catalog

| Surface | Use |
| --- | --- |
| Events | `catalog.item_saved`, `catalog.item_removed` |
| Slot | `catalog.item-form` — Tier A / future UI packs |
| Custom fields | Declarative `custom_fields` → `items.extras` (shell SchemaForm) |

## POS UI slots

`pos.line-source`, `pos.line-detail`, `pos.item-options`, `pos.tender` — contributed by compiled Tier A
plugins (or future packs). Sandbox packages use iframe UI + DataAPI instead of shell slots.

## Declarative packages (primary LLM target)

Price rules, custom fields, print templates, report definitions. Install via registry/builder;
enable in Plugins with permission grants.

## Sandbox / WASM

Component-model guests export WIT `adjust-bill` / events; entities, settings, KV via host
imports (DataAPI). Gift-style tenders may ship as optional sandbox packages; Tier A
gift/payments/fiscal are **not** in the default product. Bill draft JSON includes **lines**
(not an empty stub). `before_adjust` / `after_adjust` remain reserved no-ops until product hooks land.

## Denylist (builder + policy)

Packages must not request: `users.*`, `fiscal.*`, `payments.settle` / `payments.write`,
`platform.tokens.manage`.
