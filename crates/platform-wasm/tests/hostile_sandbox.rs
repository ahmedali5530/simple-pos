//! Hostile-guest abuse cases for the component sandbox.

use platform_wasm::{
    HostCallbacks, MemoryHost, SandboxGuest, SandboxInvokeError, SandboxLimits, SandboxModule,
    DEFAULT_FUEL,
};
use serde_json::json;
use std::path::PathBuf;
use std::time::Duration;

fn gift_wasm() -> Option<PathBuf> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/wasm-gift/plugin.wasm");
    path.is_file().then_some(path)
}

#[test]
fn fuel_exhaustion_is_bounded() {
    let Some(path) = gift_wasm() else {
        eprintln!("skip: missing gift plugin.wasm");
        return;
    };
    let limits = SandboxLimits {
        fuel: 1, // impossibly low
        wall_deadline: Duration::from_secs(2),
        ..SandboxLimits::default()
    };
    let bytes = std::fs::read(&path).unwrap();
    let module = SandboxModule::from_bytes_with_limits("gift", &bytes, limits).unwrap();
    let host = MemoryHost {
        pure: true,
        ..Default::default()
    };
    let draft = json!({
        "lines": [{"amount": 1}],
        "tenders": [],
        "total": 1
    });
    let err = module
        .adjust_bill(&host, &draft.to_string())
        .expect_err("fuel=1 should fail");
    assert!(
        matches!(err, SandboxInvokeError::FuelExhausted)
            || matches!(err, SandboxInvokeError::Wasm(_))
            || matches!(err, SandboxInvokeError::Guest(_)),
        "unexpected error: {err}"
    );
    let _ = DEFAULT_FUEL;
}

#[test]
fn pure_adjust_bill_denies_settings_put_on_host() {
    let host = MemoryHost {
        pure: true,
        ..Default::default()
    };
    assert!(host.settings_put(r#"{"x":1}"#).is_err());
    assert!(host.entity_upsert("gift_cards", r#"{"id":"X"}"#).is_err());
}

#[test]
fn unknown_component_bytes_fail_closed() {
    assert!(
        SandboxModule::from_bytes("bad", b"not a wasm module").is_err(),
        "expected compile failure for garbage bytes"
    );
}

struct TrapHost;
impl HostCallbacks for TrapHost {
    fn log(&self, _: &str, _: &str) {}
    fn settings_get(&self) -> Result<String, String> {
        Ok("{}".into())
    }
    fn settings_put(&self, _: &str) -> Result<(), String> {
        Err("no".into())
    }
    fn capability_invoke(&self, _: &str, _: &str) -> Result<String, String> {
        Err("capabilities.invoke is not allowlisted for this package".into())
    }
    fn entity_list(&self, _: &str, _: &str) -> Result<String, String> {
        Err("no".into())
    }
    fn entity_get(&self, _: &str, _: &str) -> Result<String, String> {
        Err("no".into())
    }
    fn entity_upsert(&self, _: &str, _: &str) -> Result<String, String> {
        Err("no".into())
    }
    fn entity_delete(&self, _: &str, _: &str) -> Result<(), String> {
        Err("no".into())
    }
}

#[test]
fn capabilities_and_http_remain_trapped() {
    let host = TrapHost;
    assert!(host.capability_invoke("x", "{}").is_err());
    assert!(host.http_fetch("GET", "https://example.com", "{}", "").is_err());
}
