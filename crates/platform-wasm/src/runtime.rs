//! Wasmtime **component** host for `chaska:host@0.1.0`.

use crate::host::HostCallbacks;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use thiserror::Error;
use wasmtime::component::{Component, Linker};
use wasmtime::{Config, Engine, Store, StoreLimits, StoreLimitsBuilder};

wasmtime::component::bindgen!({
    path: "../../wit",
    world: "plugin",
});

/// Default fuel for a single guest invoke.
pub const DEFAULT_FUEL: u64 = 5_000_000;
/// Max linear memory bytes a guest store may grow to (~16 MiB).
pub const DEFAULT_MEMORY_LIMIT_BYTES: usize = 16 * 1024 * 1024;
/// Cap on guest-returned string bytes (adjust-bill / events errors).
pub const DEFAULT_MAX_OUTPUT_BYTES: usize = 256 * 1024;
/// Wall-clock deadline for a single invoke.
pub const DEFAULT_WALL_DEADLINE: Duration = Duration::from_secs(2);

#[derive(Debug, Error)]
pub enum SandboxInvokeError {
    #[error("{0}")]
    Guest(String),
    #[error("{0}")]
    Host(String),
    #[error("{0}")]
    Wasm(String),
    #[error("sandbox fuel exhausted")]
    FuelExhausted,
    #[error("sandbox output exceeds {0} bytes")]
    OutputOverflow(usize),
    #[error("sandbox wall deadline exceeded")]
    DeadlineExceeded,
}

pub trait SandboxGuest: Send + Sync {
    fn package_id(&self) -> &str;
    fn adjust_bill(
        &self,
        host: &dyn HostCallbacks,
        draft_json: &str,
    ) -> Result<String, SandboxInvokeError>;
    fn handle_event(
        &self,
        host: &dyn HostCallbacks,
        event_type: &str,
        version: u16,
        payload_json: &str,
    ) -> Result<(), SandboxInvokeError>;
    fn tender_apply(
        &self,
        host: &dyn HostCallbacks,
        input_json: &str,
    ) -> Result<String, SandboxInvokeError> {
        let _ = (host, input_json);
        Ok(r#"{"handled":false}"#.into())
    }
}

pub struct SandboxRuntime {
    guests: Vec<Arc<dyn SandboxGuest>>,
}

impl SandboxRuntime {
    pub fn new(guests: Vec<Arc<dyn SandboxGuest>>) -> Self {
        Self { guests }
    }

    pub fn guests(&self) -> &[Arc<dyn SandboxGuest>] {
        &self.guests
    }

    pub fn get(&self, id: &str) -> Option<&Arc<dyn SandboxGuest>> {
        self.guests.iter().find(|g| g.package_id() == id)
    }

    pub fn adjust_bill_all(
        &self,
        host: &dyn HostCallbacks,
        draft_json: &str,
    ) -> Result<String, SandboxInvokeError> {
        let mut all = Vec::new();
        for guest in &self.guests {
            let raw = guest.adjust_bill(host, draft_json)?;
            let value: serde_json::Value = serde_json::from_str(&raw)
                .map_err(|e| SandboxInvokeError::Guest(format!("adjust-bill JSON: {e}")))?;
            if let Some(arr) = value.get("adjustments").and_then(|v| v.as_array()) {
                all.extend(arr.iter().cloned());
            }
        }
        Ok(serde_json::json!({ "adjustments": all }).to_string())
    }

    pub fn deliver_event(
        &self,
        host: &dyn HostCallbacks,
        event_type: &str,
        version: u16,
        payload_json: &str,
    ) -> Result<(), SandboxInvokeError> {
        for guest in &self.guests {
            guest.handle_event(host, event_type, version, payload_json)?;
        }
        Ok(())
    }
}

/// Store-scoped invoke state (replaces thread_local host slot).
/// Host is a fat pointer split so `Store<InvokeState>: 'static` while the borrow
/// only lives for the synchronous invoke.
pub struct InvokeState {
    host_data: *const (),
    host_vtable: *const (),
    pure: bool,
    output_used: usize,
    max_output: usize,
    started: Instant,
    wall_deadline: Duration,
    limits: StoreLimits,
}

impl InvokeState {
    fn from_host(
        host: &dyn HostCallbacks,
        pure: bool,
        max_output: usize,
        wall_deadline: Duration,
        limits: StoreLimits,
    ) -> Self {
        let raw = host as *const dyn HostCallbacks;
        let (host_data, host_vtable) =
            unsafe { std::mem::transmute::<_, (*const (), *const ())>(raw) };
        Self {
            host_data,
            host_vtable,
            pure,
            output_used: 0,
            max_output,
            started: Instant::now(),
            wall_deadline,
            limits,
        }
    }

    fn host(&self) -> &dyn HostCallbacks {
        // Safety: pointer is set for the duration of a single synchronous invoke.
        unsafe {
            let raw = std::mem::transmute::<(*const (), *const ()), *const dyn HostCallbacks>((
                self.host_data,
                self.host_vtable,
            ));
            &*raw
        }
    }

    fn check_deadline(&self) -> Result<(), SandboxInvokeError> {
        if self.started.elapsed() > self.wall_deadline {
            return Err(SandboxInvokeError::DeadlineExceeded);
        }
        Ok(())
    }

    fn account_output(&mut self, nbytes: usize) -> Result<(), SandboxInvokeError> {
        self.output_used = self.output_used.saturating_add(nbytes);
        if self.output_used > self.max_output {
            return Err(SandboxInvokeError::OutputOverflow(self.max_output));
        }
        Ok(())
    }
}

// Pointer is only dereferenced on the calling thread during invoke.
unsafe impl Send for InvokeState {}

impl chaska::host::log::Host for InvokeState {
    fn log(&mut self, level: chaska::host::log::Level, message: String) {
        if self.check_deadline().is_err() {
            return;
        }
        let level = match level {
            chaska::host::log::Level::Debug => "debug",
            chaska::host::log::Level::Info => "info",
            chaska::host::log::Level::Warn => "warn",
            chaska::host::log::Level::Error => "error",
        };
        self.host().log(level, &message);
    }
}

impl chaska::host::settings::Host for InvokeState {
    fn get(&mut self) -> Result<String, String> {
        self.check_deadline().map_err(|e| e.to_string())?;
        if self.pure {
            return Err("settings.get disabled in pure adjust-bill".into());
        }
        self.host().settings_get()
    }

    fn put(&mut self, document: String) -> Result<(), String> {
        self.check_deadline().map_err(|e| e.to_string())?;
        if self.pure {
            return Err("settings.put disabled in pure adjust-bill".into());
        }
        self.host().settings_put(&document)
    }
}

impl chaska::host::capabilities::Host for InvokeState {
    fn invoke(&mut self, id: String, input: String) -> Result<String, String> {
        self.check_deadline().map_err(|e| e.to_string())?;
        if self.pure {
            return Err("capabilities disabled in pure adjust-bill".into());
        }
        let _ = (id, input);
        Err("capabilities.invoke is not allowlisted for this package".into())
    }
}

impl chaska::host::entities::Host for InvokeState {
    fn list_entities(&mut self, entity: String, query: String) -> Result<String, String> {
        self.check_deadline().map_err(|e| e.to_string())?;
        if self.pure {
            return Err("entities disabled in pure adjust-bill".into());
        }
        self.host().entity_list(&entity, &query)
    }

    fn get_entity(&mut self, entity: String, id: String) -> Result<String, String> {
        self.check_deadline().map_err(|e| e.to_string())?;
        if self.pure {
            return Err("entities disabled in pure adjust-bill".into());
        }
        self.host().entity_get(&entity, &id)
    }

    fn upsert_entity(&mut self, entity: String, document: String) -> Result<String, String> {
        self.check_deadline().map_err(|e| e.to_string())?;
        if self.pure {
            return Err("entities disabled in pure adjust-bill".into());
        }
        self.host().entity_upsert(&entity, &document)
    }

    fn delete_entity(&mut self, entity: String, id: String) -> Result<(), String> {
        self.check_deadline().map_err(|e| e.to_string())?;
        if self.pure {
            return Err("entities disabled in pure adjust-bill".into());
        }
        self.host().entity_delete(&entity, &id)
    }
}

impl chaska::host::http::Host for InvokeState {
    fn fetch(
        &mut self,
        method: String,
        url: String,
        headers: String,
        body: String,
    ) -> Result<String, String> {
        self.check_deadline().map_err(|e| e.to_string())?;
        if self.pure {
            return Err("http disabled in pure adjust-bill".into());
        }
        let _ = (method, url, headers, body);
        Err("http.fetch is not allowlisted for this package".into())
    }
}

pub struct SandboxLimits {
    pub fuel: u64,
    pub memory_limit_bytes: usize,
    pub max_output_bytes: usize,
    pub wall_deadline: Duration,
}

impl Default for SandboxLimits {
    fn default() -> Self {
        Self {
            fuel: DEFAULT_FUEL,
            memory_limit_bytes: DEFAULT_MEMORY_LIMIT_BYTES,
            max_output_bytes: DEFAULT_MAX_OUTPUT_BYTES,
            wall_deadline: DEFAULT_WALL_DEADLINE,
        }
    }
}

pub struct SandboxModule {
    package_id: String,
    engine: Engine,
    component: Component,
    limits: SandboxLimits,
}

impl SandboxModule {
    pub fn from_bytes(
        package_id: impl Into<String>,
        bytes: &[u8],
    ) -> Result<Self, SandboxInvokeError> {
        Self::from_bytes_with_limits(package_id, bytes, SandboxLimits::default())
    }

    pub fn from_bytes_with_limits(
        package_id: impl Into<String>,
        bytes: &[u8],
        limits: SandboxLimits,
    ) -> Result<Self, SandboxInvokeError> {
        let mut config = Config::new();
        config.consume_fuel(true);
        config.wasm_component_model(true);
        config.epoch_interruption(true);
        let engine =
            Engine::new(&config).map_err(|e| SandboxInvokeError::Wasm(format!("engine: {e}")))?;
        let component = Component::new(&engine, bytes)
            .map_err(|e| SandboxInvokeError::Wasm(format!("compile component: {e}")))?;
        Ok(Self {
            package_id: package_id.into(),
            engine,
            component,
            limits,
        })
    }

    pub fn load(
        package_id: impl Into<String>,
        wasm_path: &Path,
    ) -> Result<Self, SandboxInvokeError> {
        let bytes = std::fs::read(wasm_path)
            .map_err(|e| SandboxInvokeError::Wasm(format!("read {}: {e}", wasm_path.display())))?;
        Self::from_bytes(package_id, &bytes)
    }

    fn with_store<R>(
        &self,
        host: &dyn HostCallbacks,
        pure: bool,
        f: impl FnOnce(&mut Store<InvokeState>, &Plugin) -> Result<R, SandboxInvokeError>,
    ) -> Result<R, SandboxInvokeError> {
        let store_limits = StoreLimitsBuilder::new()
            .memory_size(self.limits.memory_limit_bytes)
            .build();
        let state = InvokeState::from_host(
            host,
            pure,
            self.limits.max_output_bytes,
            self.limits.wall_deadline,
            store_limits,
        );
        let mut store = Store::new(&self.engine, state);
        store.limiter(|s| &mut s.limits);
        store
            .set_fuel(self.limits.fuel)
            .map_err(|e| SandboxInvokeError::Wasm(e.to_string()))?;
        store.set_epoch_deadline(1);

        let mut linker = Linker::new(&self.engine);
        Plugin::add_to_linker(&mut linker, |s| s)
            .map_err(|e| SandboxInvokeError::Wasm(format!("linker: {e}")))?;

        let plugin = Plugin::instantiate(&mut store, &self.component, &linker)
            .map_err(|e| SandboxInvokeError::Wasm(format!("instantiate: {e}")))?;

        let result = f(&mut store, &plugin);
        // Drop store before host borrow ends.
        drop(store);
        result
    }

    fn map_trap(err: wasmtime::Error) -> SandboxInvokeError {
        let msg = err.to_string();
        if msg.contains("fuel") || msg.contains("all fuel") {
            return SandboxInvokeError::FuelExhausted;
        }
        if msg.contains("epoch") {
            return SandboxInvokeError::DeadlineExceeded;
        }
        SandboxInvokeError::Wasm(msg)
    }
}

impl SandboxGuest for SandboxModule {
    fn package_id(&self) -> &str {
        &self.package_id
    }

    fn adjust_bill(
        &self,
        host: &dyn HostCallbacks,
        draft_json: &str,
    ) -> Result<String, SandboxInvokeError> {
        self.with_store(host, true, |store, plugin| {
            let result = plugin
                .chaska_host_hooks()
                .call_adjust_bill(&mut *store, draft_json)
                .map_err(Self::map_trap)?;
            match result {
                Ok(out) => {
                    store
                        .data_mut()
                        .account_output(out.len())
                        .map_err(|e| e)?;
                    Ok(out)
                }
                Err(err) => Err(SandboxInvokeError::Guest(err)),
            }
        })
    }

    fn handle_event(
        &self,
        host: &dyn HostCallbacks,
        event_type: &str,
        version: u16,
        payload_json: &str,
    ) -> Result<(), SandboxInvokeError> {
        self.with_store(host, false, |store, plugin| {
            let result = plugin
                .chaska_host_events()
                .call_handle(&mut *store, event_type, version, payload_json)
                .map_err(Self::map_trap)?;
            match result {
                Ok(()) => Ok(()),
                Err(err) => Err(SandboxInvokeError::Guest(err)),
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::MemoryHost;
    use serde_json::json;
    use std::path::PathBuf;

    fn gift_wasm() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/wasm-gift/plugin.wasm")
    }

    #[test]
    fn component_adjust_bill_blocks_empty_gift_tender() {
        let path = gift_wasm();
        if !path.is_file() {
            eprintln!("skip: missing {}", path.display());
            return;
        }
        let module = SandboxModule::load("gift", &path).expect("load component");
        let host = MemoryHost {
            pure: true,
            ..Default::default()
        };
        let draft = json!({
            "lines": [{"amount": 100}],
            "tenders": [{ "method": "gift.card", "amount": 100, "reference": "" }],
            "total": 100
        });
        let out = module.adjust_bill(&host, &draft.to_string()).unwrap();
        assert!(out.contains("block_sale"), "{out}");
    }

    #[test]
    fn pure_mode_rejects_settings_put_via_host() {
        let host = MemoryHost {
            pure: true,
            ..Default::default()
        };
        assert!(host.settings_put("{}").is_err());
    }

    #[test]
    fn output_cap_errors_when_exceeded() {
        let mut state = InvokeState::from_host(
            &MemoryHost::default(),
            true,
            8,
            Duration::from_secs(1),
            StoreLimitsBuilder::new().memory_size(1024 * 1024).build(),
        );
        assert!(state.account_output(4).is_ok());
        assert!(matches!(
            state.account_output(8),
            Err(SandboxInvokeError::OutputOverflow(8))
        ));
    }
}
