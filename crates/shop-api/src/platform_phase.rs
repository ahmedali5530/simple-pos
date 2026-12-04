//! Phase 10–12 HTTP handlers (plugin UI, entities, registry, builder).

use axum::{
    extract::{Multipart, Path, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use platform_kernel::error::AppError;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::tenant::request_tenant;
use crate::{lift_platform, ApiError, AppState};

pub async fn get_plugin_ui_asset(
    Path((plugin_id, path)): Path<(String, String)>,
) -> Result<Response, ApiError> {
    let safe_id = sanitize_id(&plugin_id)?;
    let safe_path = sanitize_rel_path(&path)?;
    let root = platform_runtime::sandbox::SandboxStore::packages_dir().join(&safe_id).join("ui");
    let file = root.join(&safe_path);
    if !file.starts_with(&root) || !file.is_file() {
        return Err(ApiError(AppError::NotFound("UI asset not found.".into())));
    }
    let bytes = std::fs::read(&file).map_err(|e| ApiError(AppError::BadRequest(e.to_string())))?;
    let ctype = content_type(&safe_path);
    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(ctype));
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(
            "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; frame-ancestors 'self'",
        ),
    );
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-store"),
    );
    Ok((StatusCode::OK, headers, bytes).into_response())
}

pub async fn get_plugin_sdk_js() -> Result<Response, ApiError> {
    let path = std::path::Path::new("packages/plugin-sdk/chaska-ui.js");
    let bytes = std::fs::read(path).map_err(|_| {
        ApiError(AppError::NotFound(
            "plugin SDK not found (packages/plugin-sdk/chaska-ui.js).".into(),
        ))
    })?;
    let mut headers = HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/javascript; charset=utf-8"),
    );
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=60"),
    );
    Ok((StatusCode::OK, headers, bytes).into_response())
}

pub async fn list_plugin_entities(
    State(state): State<AppState>,
    Path((plugin_id, entity)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let tenant_id = request_tenant();
    let mut tx = platform_kernel::context::TenantTx::begin_with(
        &state.pool,
        tenant_id,
        platform_kernel::context::Actor::system(),
        true,
    )
    .await
    .map_err(|err| ApiError(lift_platform(err)))?;
    let rows =
        platform_runtime::data_api::EntityStore::list(&mut tx, &plugin_id, &entity, "")
            .await
            .map_err(|err| ApiError(lift_platform(err)))?;
    tx.commit()
        .await
        .map_err(|err| ApiError(lift_platform(err)))?;
    Ok(Json(Value::Array(rows)))
}

pub async fn get_plugin_entity(
    State(state): State<AppState>,
    Path((plugin_id, entity, id)): Path<(String, String, String)>,
) -> Result<Json<Value>, ApiError> {
    let tenant_id = request_tenant();
    let mut tx = platform_kernel::context::TenantTx::begin_with(
        &state.pool,
        tenant_id,
        platform_kernel::context::Actor::system(),
        true,
    )
    .await
    .map_err(|err| ApiError(lift_platform(err)))?;
    let row = platform_runtime::data_api::EntityStore::get(&mut tx, &plugin_id, &entity, &id)
        .await
        .map_err(|err| ApiError(lift_platform(err)))?
        .ok_or_else(|| ApiError(AppError::NotFound(format!("{entity}/{id} not found"))))?;
    tx.commit()
        .await
        .map_err(|err| ApiError(lift_platform(err)))?;
    Ok(Json(row))
}

pub async fn upsert_plugin_entity(
    State(state): State<AppState>,
    Path((plugin_id, entity)): Path<(String, String)>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let tenant_id = request_tenant();
    let mut tx = platform_kernel::context::TenantTx::begin_with(
        &state.pool,
        tenant_id,
        platform_kernel::context::Actor::system(),
        false,
    )
    .await
    .map_err(|err| ApiError(lift_platform(err)))?;
    let saved = platform_runtime::data_api::EntityStore::upsert(
        &mut tx,
        tenant_id,
        &plugin_id,
        &entity,
        &body,
        &[],
    )
    .await
    .map_err(|err| ApiError(lift_platform(err)))?;
    tx.commit()
        .await
        .map_err(|err| ApiError(lift_platform(err)))?;
    Ok(Json(saved))
}

pub async fn delete_plugin_entity(
    State(state): State<AppState>,
    Path((plugin_id, entity, id)): Path<(String, String, String)>,
) -> Result<StatusCode, ApiError> {
    let tenant_id = request_tenant();
    let mut tx = platform_kernel::context::TenantTx::begin_with(
        &state.pool,
        tenant_id,
        platform_kernel::context::Actor::system(),
        false,
    )
    .await
    .map_err(|err| ApiError(lift_platform(err)))?;
    platform_runtime::data_api::EntityStore::delete(&mut tx, &plugin_id, &entity, &id)
        .await
        .map_err(|err| ApiError(lift_platform(err)))?;
    tx.commit()
        .await
        .map_err(|err| ApiError(lift_platform(err)))?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn get_platform_registry() -> Result<Json<Value>, ApiError> {
    let dir = platform_runtime::registry::registry_dir();
    let mut packages = Vec::new();
    if dir.is_dir() {
        for entry in std::fs::read_dir(&dir).map_err(|e| ApiError(AppError::BadRequest(e.to_string())))? {
            let entry = entry.map_err(|e| ApiError(AppError::BadRequest(e.to_string())))?;
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("chaska") {
                continue;
            }
            if let Ok(meta) = platform_runtime::signing::inspect_archive(&path) {
                packages.push(meta);
            }
        }
    }
    Ok(Json(json!({ "packages": packages })))
}

#[derive(Deserialize)]
pub struct RegistryInstall {
    pub id: String,
    pub version: String,
}

pub async fn post_platform_registry_install(
    State(state): State<AppState>,
    Json(body): Json<RegistryInstall>,
) -> Result<Json<Value>, ApiError> {
    let path = platform_runtime::registry::find_archive(&body.id, &body.version).map_err(|e| {
        ApiError(lift_platform(e))
    })?;
    let installed = platform_runtime::registry::install_archive(&path, false)
        .await
        .map_err(|e| ApiError(lift_platform(e)))?;
    if let Some(platform) = &state.platform {
        let entities = installed
            .get("entities")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let id = installed
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap_or(&body.id);
        let _ = platform_runtime::plugin_schema::provision(
            &platform.migration_pool,
            id,
            &entities,
        )
        .await;
    }
    let tenant_id = request_tenant();
    let _ = platform_runtime::sandbox::SandboxStore::sync_from_disk(&state.pool, tenant_id).await;
    let _ =
        platform_runtime::declarative::DeclarativeStore::sync_from_disk(&state.pool, tenant_id)
            .await;
    Ok(Json(json!({ "installed": installed, "enabled": false })))
}

pub async fn post_platform_registry_upload(
    State(state): State<AppState>,
    mut multipart: Multipart,
) -> Result<Json<Value>, ApiError> {
    let mut filename = "upload.chaska".to_string();
    let mut bytes: Option<Vec<u8>> = None;
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| ApiError(AppError::BadRequest(e.to_string())))?
    {
        let name = field.name().unwrap_or("").to_string();
        if name == "file" || name == "package" || name.is_empty() {
            if let Some(fname) = field.file_name().map(|s| s.to_string()) {
                filename = fname;
            }
            bytes = Some(
                field
                    .bytes()
                    .await
                    .map_err(|e| ApiError(AppError::BadRequest(e.to_string())))?
                    .to_vec(),
            );
        }
    }
    let bytes = bytes.ok_or_else(|| {
        ApiError(AppError::BadRequest(
            "multipart field `file` with a .chaska archive is required".into(),
        ))
    })?;
    if bytes.len() > 32 * 1024 * 1024 {
        return Err(ApiError(AppError::BadRequest(
            "upload exceeds 32 MiB limit".into(),
        )));
    }
    let result = platform_runtime::registry::store_and_install_upload(&bytes, &filename)
        .await
        .map_err(|e| ApiError(lift_platform(e)))?;
    if let Some(platform) = &state.platform {
        if let Some(manifest) = result.get("manifest") {
            let entities = manifest
                .get("entities")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            let id = manifest
                .get("id")
                .and_then(|v| v.as_str())
                .unwrap_or("upload");
            let _ = platform_runtime::plugin_schema::provision(
                &platform.migration_pool,
                id,
                &entities,
            )
            .await;
        }
    }
    let tenant_id = request_tenant();
    let synced_sandbox =
        platform_runtime::sandbox::SandboxStore::sync_from_disk(&state.pool, tenant_id)
            .await
            .map_err(|e| ApiError(lift_platform(e)))?;
    let synced_decl =
        platform_runtime::declarative::DeclarativeStore::sync_from_disk(&state.pool, tenant_id)
            .await
            .map_err(|e| ApiError(lift_platform(e)))?;
    Ok(Json(json!({
        "upload": result,
        "synced_sandbox": synced_sandbox,
        "synced_declarative": synced_decl,
        "enabled": false,
        "next": "Open Plugins → grant permissions → On",
    })))
}

pub async fn get_builder_context() -> Result<Json<Value>, ApiError> {
    Ok(Json(platform_runtime::builder::context_schemas()))
}

pub async fn get_builder_drafts() -> Result<Json<Value>, ApiError> {
    platform_runtime::builder::list_drafts()
        .map(Json)
        .map_err(|e| ApiError(lift_platform(e)))
}

pub async fn get_builder_draft(
    Path((source, id)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let source = match source.as_str() {
        "staged" | "installed" => source.as_str(),
        _ => {
            return Err(ApiError(AppError::BadRequest(
                "source must be staged or installed".into(),
            )))
        }
    };
    platform_runtime::builder::load_draft(&id, source)
        .map(Json)
        .map_err(|e| ApiError(lift_platform(e)))
}

pub async fn delete_builder_draft(
    State(state): State<crate::AppState>,
    Path((source, id)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    match source.as_str() {
        "staged" => platform_runtime::builder::discard_staged(&id)
            .map(Json)
            .map_err(|e| ApiError(lift_platform(e))),
        "installed" => {
            let discarded = platform_runtime::builder::discard_installed(&id)
                .map_err(|e| ApiError(lift_platform(e)))?;
            let tenant_id = request_tenant();
            let mut tx = platform_kernel::context::TenantTx::begin_with(
                &state.pool,
                tenant_id,
                platform_kernel::context::Actor::system(),
                false,
            )
            .await
            .map_err(|e| ApiError(lift_platform(e)))?;
            // Ignore NotFound if never synced to DB.
            let _ = platform_runtime::declarative::DeclarativeStore::delete_package(
                &mut tx,
                tenant_id,
                &id,
            )
            .await;
            tx.commit()
                .await
                .map_err(|e| ApiError(lift_platform(e)))?;
            Ok(Json(discarded))
        }
        _ => Err(ApiError(AppError::BadRequest(
            "source must be staged or installed".into(),
        ))),
    }
}

#[derive(Deserialize)]
pub struct BuilderComplete {
    pub goal: String,
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub code_hooks: bool,
}

pub async fn post_builder_complete(
    Json(body): Json<BuilderComplete>,
) -> Result<Json<Value>, ApiError> {
    platform_runtime::builder::complete_draft(
        &body.goal,
        body.id.as_deref(),
        body.name.as_deref(),
        body.code_hooks,
    )
    .await
    .map(Json)
    .map_err(|e| ApiError(lift_platform(e)))
}

#[derive(Deserialize)]
pub struct BuilderStage {
    pub manifest: Value,
}

pub async fn post_builder_stage(
    Json(body): Json<BuilderStage>,
) -> Result<Json<Value>, ApiError> {
    platform_runtime::builder::stage_draft(&body.manifest)
        .map(Json)
        .map_err(|e| ApiError(lift_platform(e)))
}

#[derive(Deserialize)]
pub struct BuilderId {
    pub id: String,
}

pub async fn post_builder_dry_run(
    Json(body): Json<BuilderId>,
) -> Result<Json<Value>, ApiError> {
    platform_runtime::builder::dry_run(&body.id)
        .map(Json)
        .map_err(|e| ApiError(lift_platform(e)))
}

pub async fn post_builder_approve(
    State(state): State<crate::AppState>,
    Json(body): Json<BuilderId>,
) -> Result<Json<Value>, ApiError> {
    let mut installed = platform_runtime::builder::approve(&body.id)
        .await
        .map_err(|e| ApiError(lift_platform(e)))?;
    // Sync disk → DB so Plugins lists the package without an API restart.
    let tenant_id = request_tenant();
    let synced = platform_runtime::declarative::DeclarativeStore::sync_from_disk(
        &state.pool,
        tenant_id,
    )
    .await
    .map_err(|e| ApiError(lift_platform(e)))?;
    let sandbox_synced = platform_runtime::sandbox::SandboxStore::sync_from_disk(
        &state.pool,
        tenant_id,
    )
    .await
    .map_err(|e| ApiError(lift_platform(e)))?;
    if let Some(obj) = installed.as_object_mut() {
        obj.insert("synced_declarative".into(), json!(synced));
        obj.insert("synced_sandbox".into(), json!(sandbox_synced));
        obj.insert(
            "next".into(),
            json!("Open Settings → Plugins → Declarative packages and turn it On."),
        );
    }
    Ok(Json(installed))
}

pub async fn post_builder_rollback(
    Json(body): Json<BuilderId>,
) -> Result<Json<Value>, ApiError> {
    platform_runtime::builder::rollback(&body.id)
        .map(Json)
        .map_err(|e| ApiError(lift_platform(e)))
}

fn sanitize_id(id: &str) -> Result<String, ApiError> {
    platform_runtime::plugin_schema::sanitize_plugin_ident(id)
        .map_err(|e| ApiError(lift_platform(e)))
}

fn sanitize_rel_path(path: &str) -> Result<String, ApiError> {
    let path = path.trim_start_matches('/');
    if path.is_empty()
        || path.contains("..")
        || path.starts_with('/')
        || std::path::Path::new(path).is_absolute()
    {
        return Err(ApiError(AppError::BadRequest("invalid UI path".into())));
    }
    Ok(path.to_string())
}

fn content_type(path: &str) -> &'static str {
    match std::path::Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
    {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "application/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("json") => "application/json",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        _ => "application/octet-stream",
    }
}
