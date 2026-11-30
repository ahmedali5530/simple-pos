# Declarative packages (Phase 7)

Operator- or AI-authored packages that ship **data only** — no Rust crate, no `.wasm`, no
executed plugin code. The host validates the package and interprets recipes itself.

Status: implemented for the minimal surface below. Code hooks remain Phase 8.

## Tier split

| Kind | Phase | Who runs it |
| --- | --- | --- |
| Declarative price rules, custom field defs, print templates, report defs | 7 | Host interpreters |
| Pure sale hooks (`adjust-bill` WASM/WIT) that rewrite a live draft | 8 | Sandboxed component |
| Async reactions after a sale | today | Domain events (`sales.bill_posted`) |

A declarative **price rule** is data (`when` + `effect`) evaluated by the host. A Phase 8
**hook** is code with a CPU deadline. Do not conflate them: rules cannot call out or loop;
hooks can fail with `skip` / `block-sale` and are sandboxed.

## Package layout

```
packages/declarative/<id>/
  manifest.json          # tier: "declarative", manifest_version: 3
  assets/                # optional templates, report JSON
```

JSON Schema: [`schemas/declarative-package.v1.json`](../../schemas/declarative-package.v1.json).

Install (no code exec):

```bash
cargo xtask plugins install-decl fixtures/declarative-happy-hour
cargo xtask plugins install-decl path/to/pkg --enable   # grant permissions + enable
```

Packages land under `packages/declarative/<id>/`. Runtime syncs manifests into
`declarative_packages` and only applies recipes when `enabled` and permissions were granted.

## Recipe kinds

- **custom_fields** — field defs for host entities. Phase 9 stores values on
  `items.extras` for entity `items` (Phase 10 UI still pending).
- **price_rules** — host-evaluated adjustments on bill draft / post (e.g. `percent_off_total`).
- **print_templates** — named ESC/POS or text bodies listed for the printing host.
- **report_definitions** — named report page stubs listed for the shell/report host.

Failure policy: package-level `on_failure` of `skip` (default) or `block_sale`, same vocabulary
as Phase 8 hooks.

## Permissions

Packages declare `permissions` (e.g. `sales.price_rules.apply`). Enable stores
`granted_permissions`. The host refuses to run a recipe whose required permission was not
granted at enable time.
