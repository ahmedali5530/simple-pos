//! Tier B Wasmtime **component** host for `chaska:host@0.1.0`.
//!
//! Guests are WIT components implementing world `plugin` (see `wit/chaska-host.wit`).
//! Host imports: log, settings, entities; `capabilities` / `http` trap until allowlisted.

mod adjust;
mod host;
mod native_gift;
mod runtime;

pub use adjust::{apply_adjustments_json, AdjustmentApply, BillDraftView, TenderDraft};
pub use host::{HostCallbacks, MemoryHost, PureMode};
pub use native_gift::NativeGiftGuest;
pub use runtime::{
    SandboxGuest, SandboxInvokeError, SandboxLimits, SandboxModule, SandboxRuntime, DEFAULT_FUEL,
    DEFAULT_MAX_OUTPUT_BYTES, DEFAULT_MEMORY_LIMIT_BYTES, DEFAULT_WALL_DEADLINE,
};
