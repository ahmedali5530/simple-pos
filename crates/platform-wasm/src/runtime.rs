use crate::abi::{pack_ptr_len, unpack_ptr_len};
use crate::host::HostCallbacks;
use std::cell::{Cell, RefCell};
use std::path::Path;
use std::sync::Arc;
use thiserror::Error;
use wasmtime::{Caller, Engine, Linker, Module, Store};

#[derive(Debug, Error)]
pub enum SandboxInvokeError {
    #[error("{0}")]
    Guest(String),
    #[error("{0}")]
    Host(String),
    #[error("{0}")]
    Wasm(String),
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

thread_local! {
    static CURRENT_PURE: Cell<bool> = const { Cell::new(false) };
    static HOST_SLOT: RefCell<Option<(*const (), *const ())>> = const { RefCell::new(None) };
}

fn set_host(host: &dyn HostCallbacks) {
    let raw = host as *const dyn HostCallbacks;
    let parts = unsafe { std::mem::transmute::<_, (*const (), *const ())>(raw) };
    HOST_SLOT.with(|c| *c.borrow_mut() = Some(parts));
}

fn clear_host() {
    HOST_SLOT.with(|c| *c.borrow_mut() = None);
}

fn get_host() -> &'static dyn HostCallbacks {
    HOST_SLOT.with(|c| {
        let (data, vtable) = c.borrow().expect("sandbox host missing");
        unsafe {
            let raw = std::mem::transmute::<(*const (), *const ()), *const dyn HostCallbacks>((
                data, vtable,
            ));
            &*raw
        }
    })
}

pub struct SandboxModule {
    package_id: String,
    engine: Engine,
    module: Module,
}

struct WasmState {
    last_error: Option<String>,
}

impl SandboxModule {
    pub fn from_bytes(
        package_id: impl Into<String>,
        bytes: &[u8],
    ) -> Result<Self, SandboxInvokeError> {
        let mut config = wasmtime::Config::new();
        config.consume_fuel(true);
        let engine =
            Engine::new(&config).map_err(|e| SandboxInvokeError::Wasm(format!("engine: {e}")))?;
        let module = Module::new(&engine, bytes)
            .map_err(|e| SandboxInvokeError::Wasm(format!("compile: {e}")))?;
        Ok(Self {
            package_id: package_id.into(),
            engine,
            module,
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

    fn with_instance<R>(
        &self,
        host: &dyn HostCallbacks,
        pure: bool,
        f: impl FnOnce(&mut Store<WasmState>, &wasmtime::Instance) -> Result<R, SandboxInvokeError>,
    ) -> Result<R, SandboxInvokeError> {
        set_host(host);
        CURRENT_PURE.with(|c| c.set(pure));
        let result = (|| {
            let mut linker = Linker::new(&self.engine);
            define_imports(&mut linker)?;
            let mut store = Store::new(&self.engine, WasmState { last_error: None });
            store
                .set_fuel(5_000_000)
                .map_err(|e| SandboxInvokeError::Wasm(e.to_string()))?;
            let instance = linker
                .instantiate(&mut store, &self.module)
                .map_err(|e| SandboxInvokeError::Wasm(format!("instantiate: {e}")))?;
            f(&mut store, &instance)
        })();
        clear_host();
        result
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
        self.with_instance(host, true, |store, instance| {
            call_guest_string(store, instance, "chaska_adjust_bill", draft_json)
        })
    }

    fn handle_event(
        &self,
        host: &dyn HostCallbacks,
        event_type: &str,
        version: u16,
        payload_json: &str,
    ) -> Result<(), SandboxInvokeError> {
        self.with_instance(host, false, |store, instance| {
            call_guest_event(store, instance, event_type, version, payload_json)
        })
    }

    fn tender_apply(
        &self,
        host: &dyn HostCallbacks,
        input_json: &str,
    ) -> Result<String, SandboxInvokeError> {
        self.with_instance(host, false, |store, instance| {
            if instance
                .get_func(&mut *store, "chaska_tender_apply")
                .is_none()
            {
                return Ok(r#"{"handled":false}"#.into());
            }
            call_guest_string(store, instance, "chaska_tender_apply", input_json)
        })
    }
}

fn define_imports(linker: &mut Linker<WasmState>) -> Result<(), SandboxInvokeError> {
    linker
        .func_wrap(
            "chaska_host",
            "log",
            |mut caller: Caller<'_, WasmState>, level: i32, ptr: i32, len: i32| {
                let msg = read_guest_str(&mut caller, ptr, len).unwrap_or_default();
                let level = match level {
                    0 => "debug",
                    1 => "info",
                    2 => "warn",
                    _ => "error",
                };
                get_host().log(level, &msg);
            },
        )
        .map_err(|e| SandboxInvokeError::Wasm(e.to_string()))?;

    linker
        .func_wrap(
            "chaska_host",
            "entity_get",
            |mut caller: Caller<'_, WasmState>,
             eptr: i32,
             elen: i32,
             iptr: i32,
             ilen: i32|
             -> i64 {
                if CURRENT_PURE.with(|c| c.get()) {
                    caller.data_mut().last_error =
                        Some("entities disabled in pure adjust-bill".into());
                    return 0;
                }
                let entity = read_guest_str(&mut caller, eptr, elen).unwrap_or_default();
                let id = read_guest_str(&mut caller, iptr, ilen).unwrap_or_default();
                match get_host().entity_get(&entity, &id) {
                    Ok(doc) => write_guest_str(&mut caller, &doc).unwrap_or(0),
                    Err(err) => {
                        caller.data_mut().last_error = Some(err);
                        0
                    }
                }
            },
        )
        .map_err(|e| SandboxInvokeError::Wasm(e.to_string()))?;

    linker
        .func_wrap(
            "chaska_host",
            "entity_upsert",
            |mut caller: Caller<'_, WasmState>,
             eptr: i32,
             elen: i32,
             dptr: i32,
             dlen: i32|
             -> i64 {
                if CURRENT_PURE.with(|c| c.get()) {
                    caller.data_mut().last_error =
                        Some("entities disabled in pure adjust-bill".into());
                    return 0;
                }
                let entity = read_guest_str(&mut caller, eptr, elen).unwrap_or_default();
                let doc = read_guest_str(&mut caller, dptr, dlen).unwrap_or_default();
                match get_host().entity_upsert(&entity, &doc) {
                    Ok(out) => write_guest_str(&mut caller, &out).unwrap_or(0),
                    Err(err) => {
                        caller.data_mut().last_error = Some(err);
                        0
                    }
                }
            },
        )
        .map_err(|e| SandboxInvokeError::Wasm(e.to_string()))?;

    linker
        .func_wrap(
            "chaska_host",
            "entity_list",
            |mut caller: Caller<'_, WasmState>,
             eptr: i32,
             elen: i32,
             qptr: i32,
             qlen: i32|
             -> i64 {
                if CURRENT_PURE.with(|c| c.get()) {
                    caller.data_mut().last_error =
                        Some("entities disabled in pure adjust-bill".into());
                    return 0;
                }
                let entity = read_guest_str(&mut caller, eptr, elen).unwrap_or_default();
                let query = read_guest_str(&mut caller, qptr, qlen).unwrap_or_default();
                match get_host().entity_list(&entity, &query) {
                    Ok(out) => write_guest_str(&mut caller, &out).unwrap_or(0),
                    Err(err) => {
                        caller.data_mut().last_error = Some(err);
                        0
                    }
                }
            },
        )
        .map_err(|e| SandboxInvokeError::Wasm(e.to_string()))?;

    linker
        .func_wrap(
            "chaska_host",
            "entity_delete",
            |mut caller: Caller<'_, WasmState>,
             eptr: i32,
             elen: i32,
             iptr: i32,
             ilen: i32|
             -> i32 {
                if CURRENT_PURE.with(|c| c.get()) {
                    caller.data_mut().last_error =
                        Some("entities disabled in pure adjust-bill".into());
                    return 1;
                }
                let entity = read_guest_str(&mut caller, eptr, elen).unwrap_or_default();
                let id = read_guest_str(&mut caller, iptr, ilen).unwrap_or_default();
                match get_host().entity_delete(&entity, &id) {
                    Ok(()) => 0,
                    Err(err) => {
                        caller.data_mut().last_error = Some(err);
                        1
                    }
                }
            },
        )
        .map_err(|e| SandboxInvokeError::Wasm(e.to_string()))?;

    linker
        .func_wrap(
            "chaska_host",
            "settings_get",
            |mut caller: Caller<'_, WasmState>| -> i64 {
                match get_host().settings_get() {
                    Ok(doc) => write_guest_str(&mut caller, &doc).unwrap_or(0),
                    Err(err) => {
                        caller.data_mut().last_error = Some(err);
                        0
                    }
                }
            },
        )
        .map_err(|e| SandboxInvokeError::Wasm(e.to_string()))?;

    linker
        .func_wrap(
            "chaska_host",
            "settings_put",
            |mut caller: Caller<'_, WasmState>, dptr: i32, dlen: i32| -> i32 {
                let doc = read_guest_str(&mut caller, dptr, dlen).unwrap_or_default();
                match get_host().settings_put(&doc) {
                    Ok(()) => 0,
                    Err(err) => {
                        caller.data_mut().last_error = Some(err);
                        1
                    }
                }
            },
        )
        .map_err(|e| SandboxInvokeError::Wasm(e.to_string()))?;

    Ok(())
}

fn read_guest_str(
    caller: &mut Caller<'_, WasmState>,
    ptr: i32,
    len: i32,
) -> Result<String, String> {
    if ptr < 0 || len < 0 {
        return Err("bad ptr/len".into());
    }
    let mem = caller
        .get_export("memory")
        .and_then(|e| e.into_memory())
        .ok_or_else(|| "missing memory".to_string())?;
    let data = mem.data(&*caller);
    let start = ptr as usize;
    let end = start
        .checked_add(len as usize)
        .ok_or_else(|| "overflow".to_string())?;
    let slice = data
        .get(start..end)
        .ok_or_else(|| "out of bounds".to_string())?;
    String::from_utf8(slice.to_vec()).map_err(|e| e.to_string())
}

fn write_guest_str(caller: &mut Caller<'_, WasmState>, text: &str) -> Result<i64, String> {
    let alloc = caller
        .get_export("chaska_alloc")
        .and_then(|e| e.into_func())
        .ok_or_else(|| "missing chaska_alloc".to_string())?;
    let mut result = [wasmtime::Val::I32(0)];
    alloc
        .call(
            &mut *caller,
            &[wasmtime::Val::I32(text.len() as i32)],
            &mut result,
        )
        .map_err(|e| e.to_string())?;
    let ptr = result[0].unwrap_i32();
    let mem = caller
        .get_export("memory")
        .and_then(|e| e.into_memory())
        .ok_or_else(|| "missing memory".to_string())?;
    let data = mem.data_mut(&mut *caller);
    let start = ptr as usize;
    let end = start + text.len();
    data.get_mut(start..end)
        .ok_or_else(|| "out of bounds".to_string())?
        .copy_from_slice(text.as_bytes());
    Ok(pack_ptr_len(ptr as u32, text.len() as u32))
}

fn call_guest_string(
    store: &mut Store<WasmState>,
    instance: &wasmtime::Instance,
    export: &str,
    input: &str,
) -> Result<String, SandboxInvokeError> {
    let alloc = instance
        .get_typed_func::<i32, i32>(&mut *store, "chaska_alloc")
        .map_err(|e| SandboxInvokeError::Wasm(e.to_string()))?;
    let ptr = alloc
        .call(&mut *store, input.len() as i32)
        .map_err(|e| SandboxInvokeError::Wasm(e.to_string()))?;
    let memory = instance
        .get_memory(&mut *store, "memory")
        .ok_or_else(|| SandboxInvokeError::Wasm("missing memory".into()))?;
    memory
        .write(&mut *store, ptr as usize, input.as_bytes())
        .map_err(|e| SandboxInvokeError::Wasm(e.to_string()))?;
    let func = instance
        .get_typed_func::<(i32, i32), i64>(&mut *store, export)
        .map_err(|e| SandboxInvokeError::Wasm(format!("{export}: {e}")))?;
    let packed = func
        .call(&mut *store, (ptr, input.len() as i32))
        .map_err(|e| SandboxInvokeError::Wasm(e.to_string()))?;
    if packed == 0 {
        if let Some(err) = store.data().last_error.clone() {
            return Err(SandboxInvokeError::Guest(err));
        }
        return Err(SandboxInvokeError::Guest("guest returned empty".into()));
    }
    let (out_ptr, out_len) = unpack_ptr_len(packed);
    let mut buf = vec![0u8; out_len as usize];
    memory
        .read(&mut *store, out_ptr as usize, &mut buf)
        .map_err(|e| SandboxInvokeError::Wasm(e.to_string()))?;
    String::from_utf8(buf).map_err(|e| SandboxInvokeError::Wasm(e.to_string()))
}

fn call_guest_event(
    store: &mut Store<WasmState>,
    instance: &wasmtime::Instance,
    event_type: &str,
    version: u16,
    payload: &str,
) -> Result<(), SandboxInvokeError> {
    let alloc = instance
        .get_typed_func::<i32, i32>(&mut *store, "chaska_alloc")
        .map_err(|e| SandboxInvokeError::Wasm(e.to_string()))?;
    let memory = instance
        .get_memory(&mut *store, "memory")
        .ok_or_else(|| SandboxInvokeError::Wasm("missing memory".into()))?;
    let write =
        |store: &mut Store<WasmState>, text: &str| -> Result<(i32, i32), SandboxInvokeError> {
            let ptr = alloc
                .call(&mut *store, text.len() as i32)
                .map_err(|e| SandboxInvokeError::Wasm(e.to_string()))?;
            memory
                .write(&mut *store, ptr as usize, text.as_bytes())
                .map_err(|e| SandboxInvokeError::Wasm(e.to_string()))?;
            Ok((ptr, text.len() as i32))
        };
    let (tptr, tlen) = write(store, event_type)?;
    let (pptr, plen) = write(store, payload)?;
    let func = instance
        .get_typed_func::<(i32, i32, i32, i32, i32), i32>(&mut *store, "chaska_handle_event")
        .map_err(|e| SandboxInvokeError::Wasm(e.to_string()))?;
    let status = func
        .call(&mut *store, (tptr, tlen, i32::from(version), pptr, plen))
        .map_err(|e| SandboxInvokeError::Wasm(e.to_string()))?;
    if status != 0 {
        if let Some(err) = store.data().last_error.clone() {
            return Err(SandboxInvokeError::Guest(err));
        }
        return Err(SandboxInvokeError::Guest("handle_event failed".into()));
    }
    Ok(())
}
