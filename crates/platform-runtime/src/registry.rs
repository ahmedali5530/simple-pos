//! Phase 11 local package registry.

use std::fs;
use std::path::{Path, PathBuf};

use platform_kernel::error::AppError;
use serde_json::{json, Value};

use crate::signing;

pub fn registry_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("CHASKA_REGISTRY_DIR") {
        return PathBuf::from(dir);
    }
    PathBuf::from("packages/registry")
}

pub fn find_archive(id: &str, version: &str) -> Result<PathBuf, AppError> {
    let path = registry_dir().join(format!("{id}-{version}.chaska"));
    if path.is_file() {
        return Ok(path);
    }
    // Also accept `{id}.chaska` when version matches manifest.
    let fallback = registry_dir().join(format!("{id}.chaska"));
    if fallback.is_file() {
        let (manifest, _) = signing::verify_archive(&fallback)?;
        let ver = manifest
            .get("version")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if ver == version {
            return Ok(fallback);
        }
    }
    Err(AppError::NotFound(format!(
        "registry package {id}@{version} not found"
    )))
}

/// Install a verified archive into packages/wasm or packages/declarative (enabled=false).
pub async fn install_archive(path: &Path, enable: bool) -> Result<Value, AppError> {
    let (manifest, _) = signing::verify_archive(path)?;
    let id = manifest
        .get("id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| AppError::BadRequest("manifest needs id".into()))?
        .to_string();
    let tier = manifest
        .get("tier")
        .and_then(|v| v.as_str())
        .unwrap_or("sandbox");
    let dest = match tier {
        "declarative" => PathBuf::from("packages/declarative").join(&id),
        _ => crate::sandbox::SandboxStore::packages_dir().join(&id),
    };
    signing::extract_verified(path, &dest)?;
    let grants = json!({
        "enabled": enable,
        "granted_permissions": [],
    });
    fs::write(
        dest.join("enabled.json"),
        serde_json::to_vec_pretty(&grants).map_err(|e| AppError::BadRequest(e.to_string()))?,
    )
    .map_err(|e| AppError::BadRequest(e.to_string()))?;
    Ok(manifest)
}
