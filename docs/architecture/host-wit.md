# Host WIT surface (draft)

Language-neutral host API for Tier B (sandboxed) plugins. Tier A Rust plugins keep today’s
traits and providers; this document is the target wire surface so both tiers share meaning.

Status: **frozen at `chaska:host@0.1.0`**. Source of truth: [`wit/chaska-host.wit`](../../wit/chaska-host.wit).
Breaking changes require a new package version. Runtime: [`platform-wasm`](../../crates/platform-wasm)
(+ [wasm-packages.md](wasm-packages.md)).

## Goals

- No ambient authority: a component only gets functions the host imports into it.
- Same product concepts as today: events, capabilities, settings, typed data access.
- Pure sale hooks stay side-effect free and time-bounded.

## Package sketch (WIT)

```wit
package chaska:host@0.1.0;

interface log {
  enum level { debug, info, warn, error }
  log: func(level: level, message: string);
}

interface settings {
  /// Plugin-scoped settings document (JSON text).
  get: func() -> result<string, string>;
  put: func(document: string) -> result<_, string>;
}

interface events {
  /// Deliver a domain event the plugin subscribed to in its manifest.
  /// `type` is e.g. `sales.bill_posted`; `payload` is JSON text.
  handle: func(type: string, version: u16, payload: string) -> result<_, string>;
}

interface capabilities {
  /// Invoke a host capability the plugin was granted.
  invoke: func(id: string, input: string) -> result<string, string>;
}

interface entities {
  /// CRUD against host-owned tables for entities declared in the manifest.
  /// Never raw SQL. `document` / results are JSON text.
  list: func(entity: string, query: string) -> result<string, string>;
  get: func(entity: string, id: string) -> result<string, string>;
  upsert: func(entity: string, document: string) -> result<string, string>;
  delete: func(entity: string, id: string) -> result<_, string>;
}

interface http {
  /// Allowlisted egress only (host proxy enforces manifest hosts).
  fetch: func(method: string, url: string, headers: string, body: string) -> result<string, string>;
}

interface hooks {
  /// Pure bill adjustment: draft JSON in, adjustments JSON out.
  /// Host enforces CPU fuel / wall deadline and forbids I/O inside the call.
  adjust-bill: func(draft: string) -> result<string, string>;
}

world plugin {
  import log;
  import settings;
  import capabilities;
  import entities;
  import http;
  export events;
  export hooks;
}
```

## Hook policy

Phase 8 **code** hooks (not Phase 7 declarative rules):

- Input: bill draft (lines, tenders, totals) as JSON.
- Output: adjustments only (discounts, tax lines, loyalty points) — not arbitrary mutations.
- Failure policy per hook: `skip` or `block-sale`, declared in the manifest.
- Auto-disable a hook that exceeds a failure budget.
- Async side effects stay on `events`, not inside `adjust-bill`.

Host-evaluated [declarative price rules](declarative-packages.md) still cover simple
percent-off without foreign code; they run **before** sandboxed `adjust-bill` hooks.

Adjustments JSON: [`wit/adjust-bill.schema.json`](../../wit/adjust-bill.schema.json).

## Caps (host-enforced)

- Memory and fuel (or epoch deadline) per call.
- Max output bytes.
- No filesystem; network only through `http` + allowlist.
- Secrets in a per-plugin store, never plain settings.

## Mapping from today’s Rust surface

| Today (Tier A) | WIT |
| --- | --- |
| Domain events / outbox subscribers | `events.handle` |
| `CapabilityGateway::invoke` | `capabilities.invoke` |
| `plugin_settings` | `settings` |
| Provider traits / SQL in plugin crates | `entities` (host-owned Phase 9 DataAPI / per-plugin schema) |
| Deferred interceptors | `hooks.adjust-bill` |
