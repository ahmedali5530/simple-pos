# Plugin builder (production)

Spec-first builder under **Settings → Plugin builder** (`/settings/builder`). Runs on the live
shop-api. Prefers **declarative** recipes; never auto-enables installs.

**Sandbox codegen (emit `.wasm` / WIT guests from the builder) is deferred** until Tier B host
hardening (component ABI, limits, signing, upload install) is complete. The LLM/stub path today
produces declarative manifests only.

## Draft sources

1. **LLM** — when `CHASKA_BUILDER_LLM_URL` is set (and `CHASKA_BUILDER_LLM` is not `off`),
   `POST /api/v1/platform/builder/complete` calls an OpenAI-compatible
   `{base}/chat/completions` endpoint. Optional `CHASKA_BUILDER_LLM_API_KEY` and
   `CHASKA_BUILDER_LLM_MODEL` (default `gpt-4o-mini`). Invalid drafts get one repair retry.
2. **Stub** — when LLM is unset/disabled, a deterministic local template still produces a
   declarative draft so the pipeline works offline/CI.

Response includes `source: "llm" | "stub"`.

## Flow

1. **Draft** — goal + id/name → manifest v3 JSON + summary
2. **Stage** — `packages/staging/{id}/` (previous → `.backup/`). Survives leaving the builder screen.
3. **Dry-run** — validate manifest + declarative rules
4. **Approve** — install under `packages/declarative/{id}/` with `enabled=false`
5. **Enable** — Plugins admin + permission re-approval
6. **Rollback** — restore staging backup or disable install

### Saved drafts

`GET /api/v1/platform/builder/drafts` lists staged + installed packages.
`GET/DELETE .../drafts/{staged|installed}/{id}` loads a draft back into the editor or discards it
(installed discard removes disk + DB row). Edit → Stage again → Dry-run → Approve.

## Capability ceiling

Hot-plug only works for packages that use the slim host extension surface
([extension-points.md](extension-points.md)): declarative price rules/fields/templates and
sandbox hooks the binary already knows. New Tier A screens or first-party fiscal/payments/user
admin require a product release.

## Policy gate

Denylist: `users.*`, `fiscal.*`, `payments.settle` / `payments.write`, `platform.tokens.manage`.

`GET /api/v1/platform/builder/context` returns schemas only — never production rows.

## Proof

`scripts/smoke-plugin-builder.sh` exercises the stub path (LLM optional / manual when keyed).
