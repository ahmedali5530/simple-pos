# wasm-gift (Tier B proof)

Sale-critical gift path as a Tier B sandbox package (`id: gift`).

Guest is a WIT component from `crates/guests/adjust-bill-gift`:

```bash
cargo xtask plugins build-guest adjust-bill-gift   # → fixtures/wasm-gift/plugin.wasm
cargo xtask plugins install-wasm fixtures/wasm-gift --force --enable
```

`NativeGiftGuest` remains only as a deprecated fallback when `plugin.wasm` is missing.

When enabled, host-owned sandbox handlers use the DataAPI entity store for tender and
issue (Tier A SQL paths are skipped). Gift HTTP/UI stay available via the
`sandbox_bridges` manifest field even if Tier A gift is disabled.
