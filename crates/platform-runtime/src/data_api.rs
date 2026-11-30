//! Host-owned plugin data API (Phase 9): entities, settings, KV — no raw SQL from plugins.

use platform_kernel::context::{TenantId, TenantTx};
use platform_kernel::error::AppError;
use serde_json::{json, Value};

use crate::settings;

/// Resolve the entity_rows relation for a plugin (schema table if provisioned).
async fn entity_table(tx: &mut TenantTx<'_>, plugin_id: &str) -> Result<String, AppError> {
    let schema: Option<String> =
        sqlx::query_scalar("SELECT schema_name FROM plugin_data_schemas WHERE plugin_id = $1")
            .bind(plugin_id)
            .fetch_optional(tx.conn())
            .await?;
    if let Some(schema) = schema {
        return Ok(format!("{schema}.entity_rows"));
    }
    // Fallback to the Phase 8 shared table until provision runs.
    Ok("public.plugin_entity_rows".into())
}

fn uses_shared_table(table: &str) -> bool {
    table.contains("plugin_entity_rows")
}

/// Validate a document against an optional entity field list from the manifest.
pub fn validate_entity_document(fields: &[Value], document: &Value) -> Result<(), AppError> {
    let id = document
        .get("id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| AppError::BadRequest("entity document needs string id".into()))?;
    if id.is_empty() || id.len() > 128 {
        return Err(AppError::BadRequest(
            "entity id must be 1..=128 characters".into(),
        ));
    }
    for field in fields {
        let name = field
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        if name.is_empty() || name == "id" {
            continue;
        }
        let required = field
            .get("required")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let typ = field.get("type").and_then(|v| v.as_str()).unwrap_or("text");
        match document.get(name) {
            None if required => {
                return Err(AppError::BadRequest(format!(
                    "entity field `{name}` is required"
                )));
            }
            None => {}
            Some(v) => match typ {
                "int" | "money" if !v.is_i64() && !v.is_u64() => {
                    return Err(AppError::BadRequest(format!(
                        "entity field `{name}` must be an integer"
                    )));
                }
                "bool" if !v.is_boolean() => {
                    return Err(AppError::BadRequest(format!(
                        "entity field `{name}` must be a boolean"
                    )));
                }
                "text" if !v.is_string() => {
                    return Err(AppError::BadRequest(format!(
                        "entity field `{name}` must be text"
                    )));
                }
                _ => {}
            },
        }
    }
    Ok(())
}

/// Light JSON Schema subset check for plugin settings (`type: object` + properties/required).
pub fn validate_settings_document(schema: &Value, document: &Value) -> Result<(), AppError> {
    if !document.is_object() {
        return Err(AppError::BadRequest(
            "settings document must be a JSON object".into(),
        ));
    }
    if schema.is_null() || schema.as_object().map(|o| o.is_empty()).unwrap_or(true) {
        return Ok(());
    }
    let typ = schema.get("type").and_then(|v| v.as_str()).unwrap_or("object");
    if typ != "object" {
        return Ok(());
    }
    let required = schema
        .get("required")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    for key in required {
        let Some(name) = key.as_str() else { continue };
        if document.get(name).is_none() {
            return Err(AppError::BadRequest(format!(
                "settings field `{name}` is required"
            )));
        }
    }
    let Some(props) = schema.get("properties").and_then(|v| v.as_object()) else {
        return Ok(());
    };
    let Some(obj) = document.as_object() else {
        return Ok(());
    };
    for (name, value) in obj {
        let Some(prop) = props.get(name) else {
            continue;
        };
        let Some(expected) = prop.get("type").and_then(|v| v.as_str()) else {
            continue;
        };
        let ok = match expected {
            "string" => value.is_string(),
            "number" | "integer" => value.is_number(),
            "boolean" => value.is_boolean(),
            "object" => value.is_object(),
            "array" => value.is_array(),
            _ => true,
        };
        if !ok {
            return Err(AppError::BadRequest(format!(
                "settings field `{name}` must be {expected}"
            )));
        }
        if let Some(min) = prop.get("minimum").and_then(|v| v.as_f64()) {
            if let Some(n) = value.as_f64() {
                if n < min {
                    return Err(AppError::BadRequest(format!(
                        "settings field `{name}` must be >= {min}"
                    )));
                }
            }
        }
    }
    Ok(())
}

pub struct EntityStore;

impl EntityStore {
    pub async fn list(
        tx: &mut TenantTx<'_>,
        plugin_id: &str,
        entity: &str,
        _query: &str,
    ) -> Result<Vec<Value>, AppError> {
        let table = entity_table(tx, plugin_id).await?;
        let rows: Vec<(Value,)> = if uses_shared_table(&table) {
            sqlx::query_as(
                r#"
                SELECT document FROM public.plugin_entity_rows
                WHERE plugin_id = $1 AND entity = $2
                ORDER BY id
                "#,
            )
            .bind(plugin_id)
            .bind(entity)
            .fetch_all(tx.conn())
            .await?
        } else {
            let sql = format!(
                "SELECT document FROM {table} WHERE entity = $1 ORDER BY id"
            );
            sqlx::query_as(&sql)
                .bind(entity)
                .fetch_all(tx.conn())
                .await?
        };
        Ok(rows.into_iter().map(|r| r.0).collect())
    }

    pub async fn get(
        tx: &mut TenantTx<'_>,
        plugin_id: &str,
        entity: &str,
        id: &str,
    ) -> Result<Option<Value>, AppError> {
        let table = entity_table(tx, plugin_id).await?;
        let row: Option<(Value,)> = if uses_shared_table(&table) {
            sqlx::query_as(
                r#"
                SELECT document FROM public.plugin_entity_rows
                WHERE plugin_id = $1 AND entity = $2 AND id = $3
                "#,
            )
            .bind(plugin_id)
            .bind(entity)
            .bind(id)
            .fetch_optional(tx.conn())
            .await?
        } else {
            let sql = format!("SELECT document FROM {table} WHERE entity = $1 AND id = $2");
            sqlx::query_as(&sql)
                .bind(entity)
                .bind(id)
                .fetch_optional(tx.conn())
                .await?
        };
        Ok(row.map(|r| r.0))
    }

    pub async fn upsert(
        tx: &mut TenantTx<'_>,
        tenant_id: TenantId,
        plugin_id: &str,
        entity: &str,
        document: &Value,
        fields: &[Value],
    ) -> Result<Value, AppError> {
        validate_entity_document(fields, document)?;
        let id = document
            .get("id")
            .and_then(|v| v.as_str())
            .expect("validated")
            .to_string();
        let table = entity_table(tx, plugin_id).await?;
        if uses_shared_table(&table) {
            sqlx::query(
                r#"
                INSERT INTO public.plugin_entity_rows
                    (tenant_id, plugin_id, entity, id, document, updated_at)
                VALUES ($1, $2, $3, $4, $5, now())
                ON CONFLICT (tenant_id, plugin_id, entity, id) DO UPDATE
                SET document = EXCLUDED.document, updated_at = now()
                "#,
            )
            .bind(tenant_id.as_uuid())
            .bind(plugin_id)
            .bind(entity)
            .bind(&id)
            .bind(document)
            .execute(tx.conn())
            .await?;
        } else {
            let sql = format!(
                r#"
                INSERT INTO {table} (tenant_id, entity, id, document, updated_at)
                VALUES ($1, $2, $3, $4, now())
                ON CONFLICT (tenant_id, entity, id) DO UPDATE
                SET document = EXCLUDED.document, updated_at = now()
                "#
            );
            sqlx::query(&sql)
                .bind(tenant_id.as_uuid())
                .bind(entity)
                .bind(&id)
                .bind(document)
                .execute(tx.conn())
                .await?;
        }
        Ok(document.clone())
    }

    pub async fn delete(
        tx: &mut TenantTx<'_>,
        plugin_id: &str,
        entity: &str,
        id: &str,
    ) -> Result<(), AppError> {
        let table = entity_table(tx, plugin_id).await?;
        if uses_shared_table(&table) {
            sqlx::query(
                r#"
                DELETE FROM public.plugin_entity_rows
                WHERE plugin_id = $1 AND entity = $2 AND id = $3
                "#,
            )
            .bind(plugin_id)
            .bind(entity)
            .bind(id)
            .execute(tx.conn())
            .await?;
        } else {
            let sql = format!("DELETE FROM {table} WHERE entity = $1 AND id = $2");
            sqlx::query(&sql)
                .bind(entity)
                .bind(id)
                .execute(tx.conn())
                .await?;
        }
        Ok(())
    }

    /// Load every row for a plugin into a MemoryHost-compatible map.
    pub async fn load_all(
        tx: &mut TenantTx<'_>,
        plugin_id: &str,
    ) -> Result<Vec<(String, String, Value)>, AppError> {
        let table = entity_table(tx, plugin_id).await?;
        if uses_shared_table(&table) {
            let rows = sqlx::query_as(
                r#"
                SELECT entity, id, document FROM public.plugin_entity_rows
                WHERE plugin_id = $1
                "#,
            )
            .bind(plugin_id)
            .fetch_all(tx.conn())
            .await?;
            Ok(rows)
        } else {
            let sql = format!("SELECT entity, id, document FROM {table}");
            let rows = sqlx::query_as(&sql).fetch_all(tx.conn()).await?;
            Ok(rows)
        }
    }
}

pub struct KvStore;

impl KvStore {
    pub async fn get(
        tx: &mut TenantTx<'_>,
        plugin_id: &str,
        key: &str,
    ) -> Result<Option<Value>, AppError> {
        let row: Option<(Value,)> = sqlx::query_as(
            "SELECT value FROM plugin_kv WHERE plugin_id = $1 AND key = $2",
        )
        .bind(plugin_id)
        .bind(key)
        .fetch_optional(tx.conn())
        .await?;
        Ok(row.map(|r| r.0))
    }

    pub async fn put(
        tx: &mut TenantTx<'_>,
        tenant_id: TenantId,
        plugin_id: &str,
        key: &str,
        value: &Value,
    ) -> Result<(), AppError> {
        if key.is_empty() || key.len() > 128 {
            return Err(AppError::BadRequest(
                "KV key must be 1..=128 characters".into(),
            ));
        }
        sqlx::query(
            r#"
            INSERT INTO plugin_kv (tenant_id, plugin_id, key, value, updated_at)
            VALUES ($1, $2, $3, $4, now())
            ON CONFLICT (tenant_id, plugin_id, key) DO UPDATE
            SET value = EXCLUDED.value, updated_at = now()
            "#,
        )
        .bind(tenant_id.as_uuid())
        .bind(plugin_id)
        .bind(key)
        .bind(value)
        .execute(tx.conn())
        .await?;
        Ok(())
    }

    pub async fn delete(
        tx: &mut TenantTx<'_>,
        plugin_id: &str,
        key: &str,
    ) -> Result<(), AppError> {
        sqlx::query("DELETE FROM plugin_kv WHERE plugin_id = $1 AND key = $2")
            .bind(plugin_id)
            .bind(key)
            .execute(tx.conn())
            .await?;
        Ok(())
    }
}

/// Settings load/save with optional JSON Schema subset validation.
pub async fn load_settings(tx: &mut TenantTx<'_>, plugin_id: &str) -> Result<Value, AppError> {
    settings::load(tx, plugin_id).await
}

pub async fn save_settings(
    tx: &mut TenantTx<'_>,
    plugin_id: &str,
    schema: Option<&Value>,
    document: &Value,
) -> Result<(), AppError> {
    if let Some(schema) = schema {
        validate_settings_document(schema, document)?;
    } else {
        validate_settings_document(&json!({}), document)?;
    }
    settings::save(tx, plugin_id, document).await
}

/// Known core entities that accept declarative custom fields into a JSONB bag.
pub fn core_entity_supports_extras(entity: &str) -> bool {
    matches!(entity, "item" | "items" | "catalog.item" | "catalog.items")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_missing_entity_id() {
        let err = validate_entity_document(&[], &json!({ "balance": 1 })).unwrap_err();
        assert!(err.to_string().contains("id"));
    }

    #[test]
    fn validates_settings_required() {
        let schema = json!({
            "type": "object",
            "required": ["points_per_currency_unit"],
            "properties": {
                "points_per_currency_unit": { "type": "number", "minimum": 0 }
            }
        });
        assert!(validate_settings_document(&schema, &json!({})).is_err());
        assert!(validate_settings_document(
            &schema,
            &json!({ "points_per_currency_unit": 1.5 })
        )
        .is_ok());
        assert!(validate_settings_document(
            &schema,
            &json!({ "points_per_currency_unit": -1 })
        )
        .is_err());
    }

    #[test]
    fn schema_name_helper() {
        assert_eq!(
            crate::plugin_schema::schema_name("gift").unwrap(),
            "plugin_gift"
        );
    }
}
