# Package signing and registry (Phase 11)

Tier B / declarative distribution uses signed `.chaska` archives. Tier A `plugin.package.json` checksums remain the operator-trust path for statically linked plugins.

## Archive format

A `.chaska` file is a zip containing:

1. Package tree (`manifest.json`, optional `plugin.wasm`, optional `ui/`, …)
2. Detached `SIGNATURE` JSON (Ed25519 over the **canonical unsigned zip** of sorted file entries)

```json
{
  "kid": "dev",
  "alg": "ed25519",
  "signature_hex": "…",
  "content_sha256": "…",
  "package_id": "gift",
  "package_version": "0.1.0",
  "permissions_sha256": "…"
}
```

`content_sha256` is SHA-256 of the unsigned payload zip (stored compression, files sorted by relative path). Verification rebuilds that payload from archive contents (excluding `SIGNATURE`) and checks both the digest and the Ed25519 signature against the trust store.

**Metadata:** `package_id`, `package_version`, and `permissions_sha256` (SHA-256 of canonical
manifest `permissions`) are attested in `SIGNATURE` and must match the extracted manifest.
Unknown `kid` values are rejected. Optional no-downgrade: reject install when archive version
is lower than the already-installed DB/disk version.

**Require signed:** set `CHASKA_REQUIRE_SIGNED_PACKAGES=1` (production). Unsigned packages and
missing `SIGNATURE` sidecars then fail verify/install. Dev/CI may leave the flag unset;
`fixtures/signing/dev.secret.hex` is **dev-only** and must not be used as a production key.

## Trust store

- Default path: `packages/trust/publisher_keys.json`
- Override: `CHASKA_TRUST_KEYS`
- Dev fixture: `fixtures/signing/` (`dev.secret.hex` + mirrored keys)

```bash
cargo xtask plugins gen-key fixtures/signing
cargo xtask plugins sign <package-dir> --secret fixtures/signing/dev.secret.hex --out packages/registry/<id>.chaska
cargo xtask plugins verify packages/registry/<id>.chaska
```

## Verify points

| Step | Behavior |
| --- | --- |
| Registry install | `verify_archive` before extract |
| `install-wasm` | If source dir has `SIGNATURE`, verify before copy |
| Boot sync | `verify_installed_dir` on extracted packages; bad sig → force `enabled=false` |

Extracted installs keep the `SIGNATURE` sidecar for load-time checks.

## Local registry

- Directory: `packages/registry/` (or `CHASKA_REGISTRY_DIR`)
- `GET /api/v1/platform/registry` — list verifiable `.chaska` archives
- `POST /api/v1/platform/registry/install` `{ id, version }` — extract disabled (`granted_permissions: []`)
- `POST /api/v1/platform/registry/upload` — multipart `.chaska` upload → verify → store → install disabled

Plugin Admin shows the registry picker and an Android-style confirm when enabling adds new permissions (declarative + sandbox).

## Reproducible builds

1. Lockfiles (`Cargo.lock`, frontend lockfile) pin toolchains and deps.
2. `cargo xtask plugins package` / `sign` produce a stable unsigned payload hash for identical trees.
3. CI smoke (`scripts/smoke-signed-package.sh`) signs, verifies, and asserts the unsigned content hash is stable across two consecutive packs of the same fixture.

Signing is required for Tier B / declarative registry packages; Tier A stays checksum + operator deploy.
