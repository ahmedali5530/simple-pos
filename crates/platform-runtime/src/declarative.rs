//! Load and enable Phase 7 declarative packages from disk + `declarative_packages`.

use platform_declarative::{
    apply_price_rules, validate_package, ApplyOutcome, BillDraftLine, DeclarativePackage,
    FailurePolicy, PriceAdjustment, PriceRuleContext,
};
use platform_kernel::context::{Actor, TenantId, TenantTx};
use platform_kernel::error::AppError;
use serde_json::Value;
use sqlx::PgPool;
use std::fs;
use std::path::{Path, PathBuf};

pub use platform_declarative::DECLARATIVE_PERMISSION_PRICE_RULES;

#[derive(Debug, Clone)]
pub struct EnabledDeclarative {
    pub package: DeclarativePackage,
    pub granted_permissions: Vec<String>,
}

pub struct DeclarativeStore;

impl DeclarativeStore {
    pub fn packages_dir() -> PathBuf {
        if let Ok(dir) = std::env::var("CHASKA_DECLARATIVE_DIR") {
            return PathBuf::from(dir);
        }
        PathBuf::from("packages/declarative")
    }

    /// Upsert every on-disk package for the tenant (does not change enabled/grants).
    pub async fn sync_from_disk(pool: &PgPool, tenant_id: TenantId) -> Result<usize, AppError> {
        let dir = Self::packages_dir();
        if !dir.is_dir() {
            return Ok(0);
        }
        let mut count = 0;
        let mut entries = fs::read_dir(&dir).map_err(|err| {
            AppError::BadRequest(format!("Could not read {}: {err}", dir.display()))
        })?;
        while let Some(entry) = entries.next().transpose().map_err(|err| {
            AppError::BadRequest(format!("Could not read {}: {err}", dir.display()))
        })? {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let manifest_path = path.join("manifest.json");
            if !manifest_path.is_file() {
                continue;
            }
            let pkg = load_manifest_file(&manifest_path)?;
            let signature_ok = match crate::signing::verify_installed_dir(&path) {
                Ok(_) => true,
                Err(err) => {
                    eprintln!(
                        "declarative package `{}` signature check failed; disabling: {err}",
                        pkg.id
                    );
                    false
                }
            };
            let (mut disk_enabled, disk_grants) = read_enabled_sidecar(&path);
            if !signature_ok {
                disk_enabled = Some(false);
            }
            let mut tx = TenantTx::begin_with(pool, tenant_id, Actor::system(), false).await?;
            // Fresh install takes disk enablement; updates refresh manifest and only
            // adopt enabled.json when present.
            if disk_enabled.is_some() {
                sqlx::query(
                    r#"
                    INSERT INTO declarative_packages (
                        tenant_id, package_id, version, enabled, granted_permissions, manifest, updated_at
                    )
                    VALUES ($1, $2, $3, $4, $5, $6, now())
                    ON CONFLICT (tenant_id, package_id) DO UPDATE
                    SET version = EXCLUDED.version,
                        manifest = EXCLUDED.manifest,
                        enabled = EXCLUDED.enabled,
                        granted_permissions = EXCLUDED.granted_permissions,
                        updated_at = now()
                    "#,
                )
                .bind(tenant_id.as_uuid())
                .bind(&pkg.id)
                .bind(&pkg.version)
                .bind(disk_enabled.unwrap_or(false))
                .bind(serde_json::to_value(&disk_grants).unwrap_or_else(|_| Value::Array(vec![])))
                .bind(serde_json::to_value(&pkg).map_err(|err| {
                    AppError::BadRequest(format!("Could not serialize package: {err}"))
                })?)
                .execute(tx.conn())
                .await?;
            } else {
                sqlx::query(
                    r#"
                    INSERT INTO declarative_packages (
                        tenant_id, package_id, version, enabled, granted_permissions, manifest, updated_at
                    )
                    VALUES ($1, $2, $3, FALSE, '[]'::jsonb, $4, now())
                    ON CONFLICT (tenant_id, package_id) DO UPDATE
                    SET version = EXCLUDED.version,
                        manifest = EXCLUDED.manifest,
                        updated_at = now()
                    "#,
                )
                .bind(tenant_id.as_uuid())
                .bind(&pkg.id)
                .bind(&pkg.version)
                .bind(serde_json::to_value(&pkg).map_err(|err| {
                    AppError::BadRequest(format!("Could not serialize package: {err}"))
                })?)
                .execute(tx.conn())
                .await?;
            }
            tx.commit().await?;
            count += 1;
        }
        Ok(count)
    }

    pub async fn list(tx: &mut TenantTx<'_>) -> Result<Vec<(EnabledDeclarative, bool)>, AppError> {
        let rows: Vec<(String, bool, Value, Value)> = sqlx::query_as(
            r#"
            SELECT package_id, enabled, granted_permissions, manifest
            FROM declarative_packages
            ORDER BY package_id
            "#,
        )
        .fetch_all(tx.conn())
        .await?;
        let mut out = Vec::new();
        for (_id, enabled, grants, manifest) in rows {
            let package: DeclarativePackage = serde_json::from_value(manifest).map_err(|err| {
                AppError::BadRequest(format!("Stored declarative manifest is invalid: {err}"))
            })?;
            let granted_permissions: Vec<String> =
                serde_json::from_value(grants).unwrap_or_default();
            out.push((
                EnabledDeclarative {
                    package,
                    granted_permissions,
                },
                enabled,
            ));
        }
        Ok(out)
    }

    pub async fn list_enabled(tx: &mut TenantTx<'_>) -> Result<Vec<EnabledDeclarative>, AppError> {
        Ok(Self::list(tx)
            .await?
            .into_iter()
            .filter_map(|(pkg, enabled)| enabled.then_some(pkg))
            .collect())
    }

    pub async fn delete_package(
        tx: &mut TenantTx<'_>,
        tenant_id: TenantId,
        package_id: &str,
    ) -> Result<(), AppError> {
        let updated = sqlx::query(
            r#"
            DELETE FROM declarative_packages
            WHERE tenant_id = $1 AND package_id = $2
            "#,
        )
        .bind(tenant_id.as_uuid())
        .bind(package_id)
        .execute(tx.conn())
        .await?
        .rows_affected();
        if updated == 0 {
            return Err(AppError::NotFound(format!(
                "Declarative package `{package_id}` is not installed."
            )));
        }
        Ok(())
    }

    pub async fn set_enabled(
        tx: &mut TenantTx<'_>,
        tenant_id: TenantId,
        package_id: &str,
        enabled: bool,
        granted_permissions: &[String],
    ) -> Result<(), AppError> {
        let grants = serde_json::to_value(granted_permissions).map_err(|err| {
            AppError::BadRequest(format!("Could not serialize permissions: {err}"))
        })?;
        let updated = sqlx::query(
            r#"
            UPDATE declarative_packages
            SET enabled = $3,
                granted_permissions = $4,
                updated_at = now()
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
                "Declarative package `{package_id}` is not installed."
            )));
        }
        Ok(())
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

pub fn load_manifest_file(path: &Path) -> Result<DeclarativePackage, AppError> {
    let text = fs::read_to_string(path)
        .map_err(|err| AppError::BadRequest(format!("Could not read {}: {err}", path.display())))?;
    let value: Value = serde_json::from_str(&text).map_err(|err| {
        AppError::BadRequest(format!("Invalid JSON in {}: {err}", path.display()))
    })?;
    let pkg = platform_declarative::validate_package_value(&value)
        .map_err(|err| AppError::BadRequest(err.to_string()))?;
    validate_package(&pkg).map_err(|err| AppError::BadRequest(err.to_string()))?;
    Ok(pkg)
}

/// Apply enabled declarative price rules; respects package `on_failure`.
pub fn apply_enabled_price_rules(
    enabled: &[EnabledDeclarative],
    line_amounts: &[i32],
) -> Result<(i32, Vec<PriceAdjustment>), AppError> {
    let lines: Vec<BillDraftLine> = line_amounts
        .iter()
        .map(|amount| BillDraftLine { amount: *amount })
        .collect();
    let packages: Vec<(&DeclarativePackage, &[String])> = enabled
        .iter()
        .map(|e| (&e.package, e.granted_permissions.as_slice()))
        .collect();
    let ctx = PriceRuleContext::now_with_grants(Vec::new());
    match apply_price_rules(&packages, &lines, &ctx) {
        ApplyOutcome::Ok { total, adjustments } => Ok((total, adjustments)),
        ApplyOutcome::Block { message } => Err(AppError::BadRequest(message)),
    }
}

/// Preview helpers for API/UI without a DB row set.
pub fn compose_manifest_extras(enabled: &[EnabledDeclarative]) -> Value {
    let mut custom_fields = Vec::new();
    let mut price_rules = Vec::new();
    let mut print_templates = Vec::new();
    let mut report_definitions = Vec::new();
    let mut packages = Vec::new();
    for entry in enabled {
        let pkg = &entry.package;
        packages.push(serde_json::json!({
            "id": pkg.id,
            "name": pkg.name,
            "version": pkg.version,
            "description": pkg.description,
            "on_failure": pkg.on_failure,
            "permissions": entry.granted_permissions,
        }));
        for field in &pkg.custom_fields {
            custom_fields.push(serde_json::json!({
                "package_id": pkg.id,
                "entity": field.entity,
                "name": field.name,
                "label": field.label,
                "type": field.field_type,
                "required": field.required,
            }));
        }
        for rule in &pkg.price_rules {
            price_rules.push(serde_json::json!({
                "package_id": pkg.id,
                "id": rule.id,
                "label": rule.label,
                "when": rule.when,
                "effect": rule.effect,
                "permission": rule.permission,
            }));
        }
        for template in &pkg.print_templates {
            print_templates.push(serde_json::json!({
                "package_id": pkg.id,
                "id": template.id,
                "label": template.label,
                "body": template.body,
            }));
        }
        for report in &pkg.report_definitions {
            report_definitions.push(serde_json::json!({
                "package_id": pkg.id,
                "id": report.id,
                "label": report.label,
                "description": report.description,
            }));
        }
    }
    serde_json::json!({
        "packages": packages,
        "custom_fields": custom_fields,
        "price_rules": price_rules,
        "print_templates": print_templates,
        "report_definitions": report_definitions,
    })
}

pub fn failure_policy_label(policy: FailurePolicy) -> &'static str {
    match policy {
        FailurePolicy::Skip => "skip",
        FailurePolicy::BlockSale => "block_sale",
    }
}
