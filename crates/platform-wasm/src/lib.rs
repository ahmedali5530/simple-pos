//! Tier B host for `chaska:host@0.1.0`.
//!
//! Guests are core Wasm modules exporting a JSON ABI that mirrors the frozen WIT:
//! - `chaska_alloc` / `chaska_dealloc`
//! - `chaska_adjust_bill(ptr, len) -> i64` (packed ptr<<32|len)
//! - `chaska_handle_event(type_ptr, type_len, version, payload_ptr, payload_len) -> i64`
//! - `chaska_tender_apply(ptr, len) -> i64` (optional; gift debit)
//!
//! Host imports live in module `chaska_host`.

mod abi;
mod adjust;
mod host;
mod native_gift;
mod runtime;

pub use adjust::{apply_adjustments_json, AdjustmentApply, BillDraftView, TenderDraft};
pub use host::{HostCallbacks, MemoryHost, PureMode};
pub use native_gift::NativeGiftGuest;
pub use runtime::{SandboxGuest, SandboxInvokeError, SandboxModule, SandboxRuntime};
