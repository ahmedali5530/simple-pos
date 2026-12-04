//! Phase 8 sandbox package registry + entity rows.

use platform_kernel::context::{Actor, TenantId, TenantTx};
use platform_kernel::error::AppError;
use platform_wasm::{MemoryHost, NativeGiftGuest, SandboxGuest, SandboxModule, SandboxRuntime};
use serde_json::Value;
use sqlx::PgPool;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Debug, Clone)]
pub struct SandboxPackageRow {
    pub package_id: String,
    pub version: String,
    pub enabled: bool,
    pub granted_permissions: Vec<String>,
    pub manifest: Value,
    pub wasm_path: String,
}

pub struct SandboxStore;

impl SandboxStore {
    pub fn packages_dir() -> PathBuf {
        if let Ok(dir) = std::env::var("CHASKA_WASM_DIR") {
            return PathBuf::from(dir);
        }
        PathBuf::from("packages/wasm")
    }

    pub async fn sync_from_disk(pool: &PgPool, tenant_id: TenantId) -> Result<usize, AppError> {
        let dir = Self::packages_dir();
        if !dir.is_dir() {
            return Ok(0);
        }
        let mut count = 0;
        for entry in fs::read_dir(&dir)
            .map_err(|e| AppError::BadRequest(format!("Could not read {}: {e}", dir.display())))?
        {
            let entry = entry.map_err(|e| {
                AppError::BadRequest(format!("Could not read {}: {e}", dir.display()))
            })?;
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let manifest_path = path.join("manifest.json");
            if !manifest_path.is_file() {
                continue;
            }
            let text = fs::read_to_string(&manifest_path).map_err(|e| {
                AppError::BadRequest(format!("Could not read {}: {e}", manifest_path.display()))
            })?;
            let manifest: Value = serde_json::from_str(&text)
                .map_err(|e| AppError::BadRequest(format!("Invalid sandbox manifest: {e}")))?;
            let id = manifest
                .get("id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| AppError::BadRequest("sandbox manifest needs id".into()))?
                .to_string();
            let version = manifest
                .get("version")
                .and_then(|v| v.as_str())
                .unwrap_or("0.1.0")
                .to_string();
            let tier = manifest.get("tier").and_then(|v| v.as_str()).unwrap_or("");
            if tier != "sandbox" {
                return Err(AppError::BadRequest(format!(
                    "package {id} tier must be sandbox"
                )));
            }
            // Phase 11: fail-closed when a SIGNATURE sidecar is present but invalid.
            let signature_ok = match crate::signing::verify_installed_dir(&path) {
                Ok(_) => true,
                Err(err) => {
                    eprintln!(
                        "sandbox package `{id}` signature check failed; disabling: {err}"
                    );
                    false
                }
            };
            let wasm_path = path.join("plugin.wasm");
            let (mut disk_enabled, disk_grants) = read_enabled_sidecar(&path);
            if !signature_ok {
                disk_enabled = Some(false);
            }
            let mut tx = TenantTx::begin_with(pool, tenant_id, Actor::system(), false).await?;
            if disk_enabled.is_some() {
                sqlx::query(
                    r#"
                    INSERT INTO sandbox_packages (
                        tenant_id, package_id, version, enabled, granted_permissions, manifest, wasm_path, updated_at
                    )
                    VALUES ($1, $2, $3, $4, $5, $6, $7, now())
                    ON CONFLICT (tenant_id, package_id) DO UPDATE
                    SET version = EXCLUDED.version,
                        manifest = EXCLUDED.manifest,
                        wasm_path = EXCLUDED.wasm_path,
                        enabled = EXCLUDED.enabled,
                        granted_permissions = EXCLUDED.granted_permissions,
                        updated_at = now()
                    "#,
                )
                .bind(tenant_id.as_uuid())
                .bind(&id)
                .bind(&version)
                .bind(disk_enabled.unwrap_or(false))
                .bind(serde_json::to_value(&disk_grants).unwrap_or_else(|_| Value::Array(vec![])))
                .bind(&manifest)
                .bind(wasm_path.to_string_lossy().as_ref())
                .execute(tx.conn())
                .await?;
            } else {
                sqlx::query(
                    r#"
                    INSERT INTO sandbox_packages (
                        tenant_id, package_id, version, enabled, granted_permissions, manifest, wasm_path, updated_at
                    )
                    VALUES ($1, $2, $3, FALSE, '[]'::jsonb, $4, $5, now())
                    ON CONFLICT (tenant_id, package_id) DO UPDATE
                    SET version = EXCLUDED.version,
                        manifest = EXCLUDED.manifest,
                        wasm_path = EXCLUDED.wasm_path,
                        updated_at = now()
                    "#,
                )
                .bind(tenant_id.as_uuid())
                .bind(&id)
                .bind(&version)
                .bind(&manifest)
                .bind(wasm_path.to_string_lossy().as_ref())
                .execute(tx.conn())
                .await?;
            }
            tx.commit().await?;
            count += 1;
        }
        Ok(count)
    }

    pub async fn list(tx: &mut TenantTx<'_>) -> Result<Vec<SandboxPackageRow>, AppError> {
        let rows: Vec<(String, String, bool, Value, Value, String)> = sqlx::query_as(
            r#"
            SELECT package_id, version, enabled, granted_permissions, manifest, wasm_path
            FROM sandbox_packages
            ORDER BY package_id
            "#,
        )
        .fetch_all(tx.conn())
        .await?;
        Ok(rows
            .into_iter()
            .map(
                |(package_id, version, enabled, grants, manifest, wasm_path)| SandboxPackageRow {
                    package_id,
                    version,
                    enabled,
                    granted_permissions: serde_json::from_value(grants).unwrap_or_default(),
                    manifest,
                    wasm_path,
                },
            )
            .collect())
    }

    pub async fn list_enabled(tx: &mut TenantTx<'_>) -> Result<Vec<SandboxPackageRow>, AppError> {
        Ok(Self::list(tx)
            .await?
            .into_iter()
            .filter(|row| row.enabled)
            .collect())
    }

    pub async fn set_enabled(
        tx: &mut TenantTx<'_>,
        tenant_id: TenantId,
        package_id: &str,
        enabled: bool,
        granted_permissions: &[String],
    ) -> Result<(), AppError> {
        let grants = serde_json::to_value(granted_permissions)
            .map_err(|e| AppError::BadRequest(format!("Could not serialize permissions: {e}")))?;
        let updated = sqlx::query(
            r#"
            UPDATE sandbox_packages
            SET enabled = $3, granted_permissions = $4, updated_at = now()
            WHERE tenant_id = $1 AND package_id = $2
            "#,
        )
        .bind(tenant_id.as_uuid())
        .bind(package_id)
        .bind(enabled)
        .bind(grants)
        .execute(tx.conn())
        .await?
        .rows_affected();
        if updated == 0 {
            return Err(AppError::NotFound(format!(
                "Sandbox package `{package_id}` is not installed."
            )));
        }
        Ok(())
    }

    pub async fn gift_sandbox_enabled(tx: &mut TenantTx<'_>) -> Result<bool, AppError> {
        Ok(Self::list_enabled(tx)
            .await?
            .iter()
            .any(|row| row.package_id == "gift" || row.package_id == "wasm.gift"))
    }

    /// Tier A plugin ids whose HTTP/UI should stay reachable while a matching
    /// sandbox package owns the sale path (Phase 8 dual-run).
    pub async fn ui_bridge_plugins(tx: &mut TenantTx<'_>) -> Result<Vec<String>, AppError> {
        if Self::gift_sandbox_enabled(tx).await? {
            Ok(vec!["gift".into()])
        } else {
            Ok(Vec::new())
        }
    }

    /// Provision Phase 9 schemas/roles for every installed sandbox package (admin pool).
    pub async fn provision_data_schemas(admin: &PgPool) -> Result<usize, AppError> {
        let mut tx = TenantTx::begin_with(admin, TenantId::DEFAULT, Actor::system(), true).await?;
        let listed = Self::list(&mut tx).await?;
        tx.commit().await?;
        let mut count = 0;
        for row in listed {
            let entities = row
                .manifest
                .get("entities")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            crate::plugin_schema::provision(admin, &row.package_id, &entities).await?;
            count += 1;
        }
        Ok(count)
    }

    pub async fn gift_card_document(
        tx: &mut TenantTx<'_>,
        code: &str,
    ) -> Result<Option<Value>, AppError> {
        crate::data_api::EntityStore::get(tx, "gift", "gift_cards", code).await
    }

    pub async fn upsert_gift_card_document(
        tx: &mut TenantTx<'_>,
        tenant_id: TenantId,
        code: &str,
        document: &Value,
    ) -> Result<(), AppError> {
        let _ = code;
        crate::data_api::EntityStore::upsert(tx, tenant_id, "gift", "gift_cards", document, &[])
            .await?;
        Ok(())
    }

    pub fn build_runtime(enabled: &[SandboxPackageRow]) -> SandboxRuntime {
        let mut guests: Vec<Arc<dyn SandboxGuest>> = Vec::new();
        for row in enabled {
            if Path::new(&row.wasm_path).is_file() {
                match SandboxModule::load(&row.package_id, Path::new(&row.wasm_path)) {
                    Ok(module) => {
                        guests.push(Arc::new(module));
                        continue;
                    }
                    Err(err) => {
                        tracing::warn!(
                            error = %err,
                            package = %row.package_id,
                            "failed to load sandbox component"
                        );
                    }
                }
            }
            // Deprecated native stand-in when gift wasm is missing.
            if row.package_id == "gift" || row.package_id == "wasm.gift" {
                tracing::warn!(
                    package = %row.package_id,
                    "NativeGiftGuest fallback in use; ship plugin.wasm component instead"
                );
                guests.push(Arc::new(NativeGiftGuest));
            }
        }
        SandboxRuntime::new(guests)
    }
}

fn read_enabled_sidecar(package_dir: &Path) -> (Option<bool>, Vec<String>) {
    let path = package_dir.join("enabled.json");
    let Ok(text) = fs::read_to_string(path) else {
        return (None, Vec::new());
    };
    let Ok(value) = serde_json::from_str::<Value>(&text) else {
        return (None, Vec::new());
    };
    let enabled = value.get("enabled").and_then(|v| v.as_bool());
    let grants = value
        .get("granted_permissions")
        .and_then(|v| serde_json::from_value::<Vec<String>>(v.clone()).ok())
        .unwrap_or_default();
    (enabled, grants)
}

pub async fn load_entities_into_host(
    tx: &mut TenantTx<'_>,
    plugin_id: &str,
    host: &MemoryHost,
) -> Result<(), AppError> {
    crate::plugin_schema::assume_plugin_role(tx, plugin_id).await?;
    let result = async {
        let rows = crate::data_api::EntityStore::load_all(tx, plugin_id).await?;
        let mut map = host
            .entities
            .lock()
            .map_err(|e| AppError::BadRequest(e.to_string()))?;
        map.clear();
        for (entity, id, document) in rows {
            map.insert((entity, id), document);
        }
        Ok(())
    }
    .await;
    let _ = crate::plugin_schema::reset_role(tx).await;
    result
}

pub async fn persist_entities_from_host(
    tx: &mut TenantTx<'_>,
    tenant_id: TenantId,
    plugin_id: &str,
    host: &MemoryHost,
) -> Result<(), AppError> {
    crate::plugin_schema::assume_plugin_role(tx, plugin_id).await?;
    let result = async {
        let map = host
            .entities
            .lock()
            .map_err(|e| AppError::BadRequest(e.to_string()))?
            .clone();
        let existing = crate::data_api::EntityStore::load_all(tx, plugin_id).await?;
        let keep: std::collections::HashSet<(String, String)> = map
            .keys()
            .map(|(e, id)| (e.clone(), id.clone()))
            .collect();
        for (entity, id, _) in existing {
            if !keep.contains(&(entity.clone(), id.clone())) {
                crate::data_api::EntityStore::delete(tx, plugin_id, &entity, &id).await?;
            }
        }
        for ((entity, _id), document) in map {
            crate::data_api::EntityStore::upsert(tx, tenant_id, plugin_id, &entity, &document, &[])
                .await?;
        }
        Ok(())
    }
    .await;
    let _ = crate::plugin_schema::reset_role(tx).await;
    result
}

pub fn run_adjust_bill(runtime: &SandboxRuntime, draft_json: &str) -> Result<String, AppError> {
    let host = MemoryHost {
        pure: true,
        ..Default::default()
    };
    runtime
        .adjust_bill_all(&host, draft_json)
        .map_err(|e| AppError::BadRequest(e.to_string()))
}

pub async fn run_gift_tender_apply(
    tx: &mut TenantTx<'_>,
    tenant_id: TenantId,
    input_json: &str,
) -> Result<String, AppError> {
    let host = MemoryHost::default();
    load_entities_into_host(tx, "gift", &host).await?;
    let guest = NativeGiftGuest;
    let out = guest
        .tender_apply(&host, input_json)
        .map_err(|e| AppError::BadRequest(e.to_string()))?;
    persist_entities_from_host(tx, tenant_id, "gift", &host).await?;
    Ok(out)
}

pub async fn run_gift_bill_posted(
    tx: &mut TenantTx<'_>,
    tenant_id: TenantId,
    payload_json: &str,
) -> Result<(), AppError> {
    let host = MemoryHost::default();
    load_entities_into_host(tx, "gift", &host).await?;
    let enabled = SandboxStore::list_enabled(tx).await.unwrap_or_default();
    let runtime = SandboxStore::build_runtime(&enabled);
    if let Some(guest) = runtime.get("gift").or_else(|| runtime.get("wasm.gift")) {
        guest
            .handle_event(&host, "sales.bill_posted", 4, payload_json)
            .map_err(|e| AppError::BadRequest(e.to_string()))?;
    } else {
        NativeGiftGuest
            .handle_event(&host, "sales.bill_posted", 4, payload_json)
            .map_err(|e| AppError::BadRequest(e.to_string()))?;
    }
    persist_entities_from_host(tx, tenant_id, "gift", &host).await?;
    Ok(())
}

pub use platform_wasm::{apply_adjustments_json, AdjustmentApply, BillDraftView, TenderDraft};
