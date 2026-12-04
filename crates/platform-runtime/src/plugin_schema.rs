//! Per-plugin Postgres schemas and dedicated DB roles (Phase 9).

use platform_kernel::error::AppError;
use serde_json::Value;
use sqlx::PgPool;

/// Sanitize a plugin id into a safe SQL identifier fragment (`[a-z0-9_]+`).
pub fn sanitize_plugin_ident(plugin_id: &str) -> Result<String, AppError> {
    let raw = plugin_id.trim().to_ascii_lowercase().replace(['.', '-'], "_");
    if raw.is_empty()
        || raw.len() > 48
        || !raw
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        || !raw
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_lowercase() || c == '_')
    {
        return Err(AppError::BadRequest(format!(
            "Invalid plugin id for schema: {plugin_id}"
        )));
    }
    Ok(raw)
}

pub fn schema_name(plugin_id: &str) -> Result<String, AppError> {
    Ok(format!("plugin_{}", sanitize_plugin_ident(plugin_id)?))
}

pub fn role_name(plugin_id: &str) -> Result<String, AppError> {
    Ok(format!("plugin_{}", sanitize_plugin_ident(plugin_id)?))
}

/// Assume the provisioned plugin role for guest-originated DataAPI work.
/// Prefer pairing with [`reset_role`]. `SET LOCAL ROLE` also clears on commit/rollback.
pub async fn assume_plugin_role(
    tx: &mut platform_kernel::context::TenantTx<'_>,
    plugin_id: &str,
) -> Result<(), AppError> {
    let role = role_name(plugin_id)?;
    sqlx::query(&format!("SET LOCAL ROLE {role}"))
        .execute(tx.conn())
        .await
        .map_err(|e| {
            AppError::BadRequest(format!(
                "failed to assume plugin role {role}: {e} (ensure platform_app is a member)"
            ))
        })?;
    Ok(())
}

pub async fn reset_role(tx: &mut platform_kernel::context::TenantTx<'_>) -> Result<(), AppError> {
    sqlx::query("RESET ROLE")
        .execute(tx.conn())
        .await
        .map_err(|e| AppError::BadRequest(format!("RESET ROLE failed: {e}")))?;
    Ok(())
}

/// Create schema + entity_rows table + NOLOGIN role for a sandbox/plugin package.
/// Safe to call repeatedly. Requires admin/owner pool.
pub async fn provision(
    admin: &PgPool,
    plugin_id: &str,
    entities: &[Value],
) -> Result<(), AppError> {
    let schema = schema_name(plugin_id)?;
    let role = role_name(plugin_id)?;
    let entities_json = serde_json::to_value(entities).unwrap_or_else(|_| Value::Array(vec![]));

    let mut tx = admin.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(crate::plugins::BOOT_STATE_LOCK)
        .execute(&mut *tx)
        .await?;

    // Schema + document table (host-owned; plugins never ship SQL).
    sqlx::query(&format!("CREATE SCHEMA IF NOT EXISTS {schema}"))
        .execute(&mut *tx)
        .await?;
    sqlx::query(&format!(
        r#"
        CREATE TABLE IF NOT EXISTS {schema}.entity_rows (
            tenant_id uuid NOT NULL REFERENCES public.tenants (id),
            entity TEXT NOT NULL,
            id TEXT NOT NULL,
            document JSONB NOT NULL,
            updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
            PRIMARY KEY (tenant_id, entity, id)
        )
        "#
    ))
    .execute(&mut *tx)
    .await?;
    sqlx::query(&format!(
        "CREATE INDEX IF NOT EXISTS {schema}_entity_idx ON {schema}.entity_rows (tenant_id, entity)"
    ))
    .execute(&mut *tx)
    .await?;
    sqlx::query(&format!(
        "ALTER TABLE {schema}.entity_rows ENABLE ROW LEVEL SECURITY"
    ))
    .execute(&mut *tx)
    .await?;
    sqlx::query(&format!(
        "ALTER TABLE {schema}.entity_rows FORCE ROW LEVEL SECURITY"
    ))
    .execute(&mut *tx)
    .await?;
    sqlx::query(&format!(
        "DROP POLICY IF EXISTS tenant_isolation_restrictive ON {schema}.entity_rows"
    ))
    .execute(&mut *tx)
    .await?;
    sqlx::query(&format!(
        "DROP POLICY IF EXISTS tenant_isolation_permissive ON {schema}.entity_rows"
    ))
    .execute(&mut *tx)
    .await?;
    sqlx::query(&format!(
        r#"
        CREATE POLICY tenant_isolation_restrictive ON {schema}.entity_rows
          AS RESTRICTIVE FOR ALL TO PUBLIC
          USING (tenant_id = current_setting('app.tenant_id', true)::uuid)
          WITH CHECK (tenant_id = current_setting('app.tenant_id', true)::uuid)
        "#
    ))
    .execute(&mut *tx)
    .await?;
    sqlx::query(&format!(
        r#"
        CREATE POLICY tenant_isolation_permissive ON {schema}.entity_rows
          AS PERMISSIVE FOR ALL TO PUBLIC
          USING (tenant_id = current_setting('app.tenant_id', true)::uuid)
          WITH CHECK (tenant_id = current_setting('app.tenant_id', true)::uuid)
        "#
    ))
    .execute(&mut *tx)
    .await?;

    sqlx::query(&format!(
        r#"
        DO $$
        BEGIN
          IF NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = '{role}') THEN
            CREATE ROLE {role} NOLOGIN NOSUPERUSER NOBYPASSRLS NOCREATEROLE;
          END IF;
        END $$;
        "#
    ))
    .execute(&mut *tx)
    .await?;
    sqlx::query(&format!(
        "ALTER ROLE {role} SET statement_timeout = '2000'"
    ))
    .execute(&mut *tx)
    .await?;
    sqlx::query(&format!(
        "GRANT USAGE ON SCHEMA {schema} TO {role}, platform_app"
    ))
    .execute(&mut *tx)
    .await?;
    sqlx::query(&format!(
        "GRANT SELECT, INSERT, UPDATE, DELETE ON {schema}.entity_rows TO {role}, platform_app"
    ))
    .execute(&mut *tx)
    .await?;
    // Allow platform_app to SET ROLE into the plugin role for scoped invokes.
    sqlx::query(&format!("GRANT {role} TO platform_app"))
        .execute(&mut *tx)
        .await
        .ok(); // may fail if not running as role owner; non-fatal in shared-admin boots

    // Copy legacy public.plugin_entity_rows into the new schema (idempotent upsert).
    sqlx::query(&format!(
        r#"
        INSERT INTO {schema}.entity_rows (tenant_id, entity, id, document, updated_at)
        SELECT tenant_id, entity, id, document, updated_at
        FROM public.plugin_entity_rows
        WHERE plugin_id = $1
        ON CONFLICT (tenant_id, entity, id) DO UPDATE
        SET document = EXCLUDED.document, updated_at = EXCLUDED.updated_at
        "#
    ))
    .bind(plugin_id)
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        r#"
        INSERT INTO plugin_data_schemas (plugin_id, schema_name, role_name, entities, updated_at)
        VALUES ($1, $2, $3, $4, now())
        ON CONFLICT (plugin_id) DO UPDATE
        SET schema_name = EXCLUDED.schema_name,
            role_name = EXCLUDED.role_name,
            entities = EXCLUDED.entities,
            updated_at = now()
        "#,
    )
    .bind(plugin_id)
    .bind(&schema)
    .bind(&role)
    .bind(&entities_json)
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_plugin_ids() {
        assert_eq!(sanitize_plugin_ident("gift").unwrap(), "gift");
        assert_eq!(
            sanitize_plugin_ident("loyalty.points").unwrap(),
            "loyalty_points"
        );
        assert!(sanitize_plugin_ident("").is_err());
        assert!(sanitize_plugin_ident("Bad Id!").is_err());
    }
}
