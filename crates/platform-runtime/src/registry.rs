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
    let version = manifest
        .get("version")
        .and_then(|v| v.as_str())
        .unwrap_or("0.0.0");
    let tier = manifest
        .get("tier")
        .and_then(|v| v.as_str())
        .unwrap_or("sandbox");
    let dest = match tier {
        "declarative" => PathBuf::from("packages/declarative").join(&id),
        _ => crate::sandbox::SandboxStore::packages_dir().join(&id),
    };
    if dest.join("manifest.json").is_file() {
        if let Ok(existing) = fs::read_to_string(dest.join("manifest.json")) {
            if let Ok(existing_manifest) = serde_json::from_str::<Value>(&existing) {
                if let Some(installed) = existing_manifest.get("version").and_then(|v| v.as_str()) {
                    signing::reject_downgrade(installed, version)?;
                }
            }
        }
    }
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

/// Persist an uploaded `.chaska` into the registry directory and install it disabled.
pub async fn store_and_install_upload(bytes: &[u8], filename: &str) -> Result<Value, AppError> {
    let dir = registry_dir();
    fs::create_dir_all(&dir).map_err(|e| AppError::BadRequest(e.to_string()))?;
    let safe_name = Path::new(filename)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("upload.chaska");
    let name = if safe_name.ends_with(".chaska") {
        safe_name.to_string()
    } else {
        format!("{safe_name}.chaska")
    };
    let path = dir.join(&name);
    fs::write(&path, bytes).map_err(|e| AppError::BadRequest(e.to_string()))?;
    let manifest = install_archive(&path, false).await?;
    Ok(json!({
        "manifest": manifest,
        "registry_path": path.display().to_string(),
        "enabled": false,
    }))
}
