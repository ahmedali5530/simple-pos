# wasm-gift (Phase 8 proof)

Sale-critical gift path as a Tier B sandbox package (`id: gift`).

Guest logic lives in `platform-wasm::NativeGiftGuest` (and optionally a compiled
`plugin.wasm` with the same ABI). Install:

```bash
cargo xtask plugins install-wasm fixtures/wasm-gift --force --enable
```

When enabled, host-owned sandbox handlers use `plugin_entity_rows` for tender and
issue (Tier A SQL paths are skipped). Gift HTTP/UI stay available via the
`sandbox_bridges` manifest field even if Tier A gift is disabled.
