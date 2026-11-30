//! Phase 12: spec-first plugin builder (deterministic stub; pluggable LLM later).

use std::fs;
use std::path::{Path, PathBuf};

use platform_kernel::error::AppError;
use serde_json::{json, Value};

const DENYLIST: &[&str] = &[
    "users.write",
    "users.read",
    "fiscal.submit",
    "fiscal.write",
    "payments.settle",
    "payments.write",
    "platform.tokens.manage",
];

pub fn staging_dir() -> PathBuf {
    PathBuf::from("packages/staging")
}

pub fn context_schemas() -> Value {
    json!({
        "entities": [
            {
                "name": "note",
                "fields": [
                    { "name": "id", "type": "text" },
                    { "name": "text", "type": "text" }
                ]
            }
        ],
        "settings_schema": {
            "type": "object",
            "properties": {
                "label": { "type": "string", "title": "Label" }
            }
        },
        "allowed_permissions": [
            "sales.price_rules.apply",
            "gift.read",
            "gift.write",
            "catalog.read"
        ],
        "denylist": DENYLIST,
        "note": "Builder sees schemas only — never production rows."
    })
}

fn resolve_ids(
    goal: &str,
    id: Option<&str>,
    name: Option<&str>,
    code_hooks: bool,
) -> Result<(String, String), AppError> {
    let id = id
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "builder.draft".into());
    crate::plugin_schema::sanitize_plugin_ident(&id.replace('.', "_"))?;
    let name = name
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Builder draft".into());
    if code_hooks {
        return Err(AppError::BadRequest(
            "Code hooks require a separate sandbox package flow; prefer declarative recipes.".into(),
        ));
    }
    let _ = goal;
    Ok((id, name))
}

/// Fill common LLM omissions so serde/validate succeed (e.g. missing `label`).
pub fn normalize_manifest(mut manifest: Value) -> Value {
    let Some(obj) = manifest.as_object_mut() else {
        return manifest;
    };
    obj.entry("manifest_version").or_insert(json!(3));
    obj.entry("version").or_insert(json!("0.1.0"));
    obj.entry("kernel").or_insert(json!("^1.0"));
    obj.entry("tier").or_insert(json!("declarative"));
    obj.entry("on_failure").or_insert(json!("skip"));
    obj.entry("permissions").or_insert(json!(["sales.price_rules.apply"]));
    obj.entry("custom_fields").or_insert(json!([]));
    obj.entry("price_rules").or_insert(json!([]));
    obj.entry("print_templates").or_insert(json!([]));
    obj.entry("report_definitions").or_insert(json!([]));

    for key in ["price_rules", "custom_fields", "print_templates", "report_definitions"] {
        let Some(arr) = obj.get_mut(key).and_then(|v| v.as_array_mut()) else {
            continue;
        };
        for (index, item) in arr.iter_mut().enumerate() {
            let Some(row) = item.as_object_mut() else {
                continue;
            };
            let fallback = row
                .get("name")
                .and_then(|v| v.as_str())
                .or_else(|| row.get("id").and_then(|v| v.as_str()))
                .map(|s| s.to_string())
                .unwrap_or_else(|| format!("{key}_{index}"));
            if !row.contains_key("label")
                || row.get("label").and_then(|v| v.as_str()).unwrap_or("").trim().is_empty()
            {
                row.insert("label".into(), json!(fallback));
            }
            if key == "custom_fields" {
                row.entry("entity").or_insert(json!("items"));
                row.entry("type").or_insert(json!("text"));
                row.entry("required").or_insert(json!(false));
                if !row.contains_key("name") || row.get("name").and_then(|v| v.as_str()).unwrap_or("").is_empty()
                {
                    row.insert("name".into(), json!(fallback));
                }
            }
            if key == "price_rules" {
                row.entry("permission")
                    .or_insert(json!("sales.price_rules.apply"));
                row.entry("when").or_insert(json!({ "always": true }));
                if !row.contains_key("id")
                    || row.get("id").and_then(|v| v.as_str()).unwrap_or("").is_empty()
                {
                    row.insert("id".into(), json!(fallback));
                }
            }
            if key == "print_templates" || key == "report_definitions" {
                if !row.contains_key("id")
                    || row.get("id").and_then(|v| v.as_str()).unwrap_or("").is_empty()
                {
                    row.insert("id".into(), json!(fallback));
                }
            }
            if key == "print_templates" {
                row.entry("body").or_insert(json!(""));
            }
            if key == "report_definitions" {
                row.entry("description").or_insert(json!(""));
            }
        }
    }
    // Ensure declared price-rule permissions are listed on the package.
    let mut perms: Vec<String> = obj
        .get("permissions")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();
    if let Some(rules) = obj.get("price_rules").and_then(|v| v.as_array()) {
        for rule in rules {
            if let Some(p) = rule.get("permission").and_then(|v| v.as_str()) {
                if !perms.iter().any(|x| x == p) {
                    perms.push(p.to_string());
                }
            }
        }
    }
    obj.insert("permissions".into(), json!(perms));
    manifest
}

fn finalize_draft(manifest: Value, summary: String, source: &str) -> Result<Value, AppError> {
    let manifest = normalize_manifest(manifest);
    validate_permissions(&manifest)?;
    if let Err(err) = platform_declarative::validate_package_value(&manifest) {
        return Err(AppError::BadRequest(format!(
            "declarative validate: {err}"
        )));
    }
    Ok(json!({
        "manifest": manifest,
        "summary": summary,
        "tier": "declarative",
        "source": source
    }))
}

/// Deterministic stub when no LLM is configured.
pub fn complete_draft_stub(
    goal: &str,
    id: Option<&str>,
    name: Option<&str>,
    code_hooks: bool,
) -> Result<Value, AppError> {
    let (id, name) = resolve_ids(goal, id, name, code_hooks)?;
    let percent = if goal.to_ascii_lowercase().contains("20") {
        20
    } else if goal.to_ascii_lowercase().contains("15") {
        15
    } else {
        10
    };
    let manifest = json!({
        "manifest_version": 3,
        "id": id,
        "name": name,
        "version": "0.1.0",
        "kernel": "^1.0",
        "description": goal,
        "tier": "declarative",
        "permissions": ["sales.price_rules.apply"],
        "on_failure": "skip",
        "custom_fields": [{
            "entity": "items",
            "name": "builder_note",
            "label": "Builder note",
            "type": "text",
            "required": false
        }],
        "price_rules": [{
            "id": "builder_percent",
            "label": format!("{percent}% off (builder)"),
            "when": { "always": true },
            "effect": { "type": "percent_off_total", "percent": percent },
            "permission": "sales.price_rules.apply"
        }],
        "print_templates": [],
        "report_definitions": []
    });
    let summary = format!(
        "Creates declarative package `{id}` that applies a {percent}% off total price rule and adds an optional items.extras field `builder_note`."
    );
    finalize_draft(manifest, summary, "stub")
}

/// Production draft: OpenAI-compatible LLM when configured, otherwise the deterministic stub.
pub async fn complete_draft(
    goal: &str,
    id: Option<&str>,
    name: Option<&str>,
    code_hooks: bool,
) -> Result<Value, AppError> {
    let (id, name) = resolve_ids(goal, id, name, code_hooks)?;
    let Some(config) = crate::builder_llm::LlmConfig::from_env() else {
        return complete_draft_stub(goal, Some(&id), Some(&name), false);
    };
    let context = context_schemas();
    let (mut manifest, mut summary) =
        crate::builder_llm::complete_with_llm(&config, goal, &id, &name, &context).await?;
    // Prefer operator-supplied id/name when the model drifts.
    if let Some(obj) = manifest.as_object_mut() {
        obj.insert("id".into(), json!(id));
        obj.insert("name".into(), json!(name));
        obj.insert("description".into(), json!(goal));
        obj.insert("tier".into(), json!("declarative"));
        obj.insert("manifest_version".into(), json!(3));
    }
    match finalize_draft(manifest.clone(), summary.clone(), "llm") {
        Ok(ok) => Ok(ok),
        Err(err) => {
            let (repaired, repaired_summary) = crate::builder_llm::repair_with_llm(
                &config,
                goal,
                &json!({ "manifest": manifest, "summary": summary }),
                &err.to_string(),
                &context,
            )
            .await?;
            let mut repaired = repaired;
            if let Some(obj) = repaired.as_object_mut() {
                obj.insert("id".into(), json!(id));
                obj.insert("name".into(), json!(name));
                obj.insert("description".into(), json!(goal));
                obj.insert("tier".into(), json!("declarative"));
                obj.insert("manifest_version".into(), json!(3));
            }
            summary = repaired_summary;
            finalize_draft(repaired, summary, "llm")
        }
    }
}

fn validate_permissions(manifest: &Value) -> Result<(), AppError> {
    let perms = manifest
        .get("permissions")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    for p in perms {
        let Some(name) = p.as_str() else { continue };
        if DENYLIST.iter().any(|d| *d == name) {
            return Err(AppError::BadRequest(format!(
                "permission `{name}` is first-party only and cannot be requested by the builder"
            )));
        }
    }
    Ok(())
}

/// List recoverable drafts: staged packages and installed declarative packages on disk.
pub fn list_drafts() -> Result<Value, AppError> {
    let mut drafts = Vec::new();
    drafts.extend(scan_package_dir(&staging_dir(), "staged")?);
    drafts.extend(scan_package_dir(
        &PathBuf::from("packages/declarative"),
        "installed",
    )?);
    drafts.sort_by(|a, b| {
        let aid = a.get("id").and_then(|v| v.as_str()).unwrap_or("");
        let bid = b.get("id").and_then(|v| v.as_str()).unwrap_or("");
        aid.cmp(bid)
    });
    Ok(json!({ "drafts": drafts }))
}

fn scan_package_dir(root: &Path, status: &str) -> Result<Vec<Value>, AppError> {
    let mut out = Vec::new();
    if !root.is_dir() {
        return Ok(out);
    }
    for entry in fs::read_dir(root).map_err(|e| AppError::BadRequest(e.to_string()))? {
        let entry = entry.map_err(|e| AppError::BadRequest(e.to_string()))?;
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let manifest_path = path.join("manifest.json");
        if !manifest_path.is_file() {
            continue;
        }
        let text = fs::read_to_string(&manifest_path)
            .map_err(|e| AppError::BadRequest(e.to_string()))?;
        let manifest: Value =
            serde_json::from_str(&text).map_err(|e| AppError::BadRequest(e.to_string()))?;
        let enabled = path
            .join("enabled.json")
            .is_file()
            .then(|| {
                fs::read_to_string(path.join("enabled.json"))
                    .ok()
                    .and_then(|t| serde_json::from_str::<Value>(&t).ok())
                    .and_then(|v| v.get("enabled").and_then(|e| e.as_bool()))
            })
            .flatten();
        out.push(json!({
            "id": manifest.get("id").and_then(|v| v.as_str()).unwrap_or(&name),
            "name": manifest.get("name").and_then(|v| v.as_str()).unwrap_or(&name),
            "version": manifest.get("version").and_then(|v| v.as_str()).unwrap_or(""),
            "description": manifest.get("description").and_then(|v| v.as_str()).unwrap_or(""),
            "status": status,
            "enabled": enabled,
            "path": path.display().to_string(),
        }));
    }
    Ok(out)
}

/// Load a staged or installed draft manifest for editing in the builder UI.
pub fn load_draft(id: &str, source: &str) -> Result<Value, AppError> {
    let dir = match source {
        "installed" => PathBuf::from("packages/declarative").join(id),
        _ => staging_dir().join(id),
    };
    let path = dir.join("manifest.json");
    let text = fs::read_to_string(&path).map_err(|_| {
        AppError::NotFound(format!("draft `{id}` ({source}) not found"))
    })?;
    let manifest: Value =
        serde_json::from_str(&text).map_err(|e| AppError::BadRequest(e.to_string()))?;
    let summary = format!(
        "Loaded {} draft `{}` for editing. Stage again after changes, then dry-run / approve.",
        source, id
    );
    Ok(json!({
        "id": id,
        "source": source,
        "manifest": manifest,
        "summary": summary,
        "goal": manifest.get("description").cloned().unwrap_or(json!("")),
        "name": manifest.get("name").cloned().unwrap_or(json!(id)),
    }))
}

/// Delete a staged draft (and its staging backup). Does not touch installed packages.
pub fn discard_staged(id: &str) -> Result<Value, AppError> {
    let dir = staging_dir().join(id);
    let backup = staging_dir().join(".backup").join(id);
    let mut removed = Vec::new();
    if dir.is_dir() {
        fs::remove_dir_all(&dir).map_err(|e| AppError::BadRequest(e.to_string()))?;
        removed.push("staged");
    }
    if backup.is_dir() {
        fs::remove_dir_all(&backup).map_err(|e| AppError::BadRequest(e.to_string()))?;
        removed.push("backup");
    }
    if removed.is_empty() {
        return Err(AppError::NotFound(format!("staged draft `{id}` not found")));
    }
    Ok(json!({ "id": id, "discarded": removed }))
}

/// Remove an installed declarative package from disk (caller should sync/delete DB row).
pub fn discard_installed(id: &str) -> Result<Value, AppError> {
    let dir = PathBuf::from("packages/declarative").join(id);
    if !dir.is_dir() {
        return Err(AppError::NotFound(format!(
            "installed package `{id}` not found"
        )));
    }
    fs::remove_dir_all(&dir).map_err(|e| AppError::BadRequest(e.to_string()))?;
    Ok(json!({ "id": id, "discarded": ["installed"] }))
}

pub fn stage_draft(manifest: &Value) -> Result<Value, AppError> {
    validate_permissions(manifest)?;
    let id = manifest
        .get("id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| AppError::BadRequest("manifest needs id".into()))?;
    let dir = staging_dir().join(id);
    if dir.exists() {
        let backup = staging_dir().join(".backup").join(id);
        fs::create_dir_all(backup.parent().unwrap())
            .map_err(|e| AppError::BadRequest(e.to_string()))?;
        if backup.exists() {
            fs::remove_dir_all(&backup).map_err(|e| AppError::BadRequest(e.to_string()))?;
        }
        fs::rename(&dir, &backup).map_err(|e| AppError::BadRequest(e.to_string()))?;
    }
    fs::create_dir_all(&dir).map_err(|e| AppError::BadRequest(e.to_string()))?;
    fs::write(
        dir.join("manifest.json"),
        serde_json::to_vec_pretty(manifest).map_err(|e| AppError::BadRequest(e.to_string()))?,
    )
    .map_err(|e| AppError::BadRequest(e.to_string()))?;
    Ok(json!({ "id": id, "path": dir.display().to_string(), "staged": true }))
}

pub fn dry_run(id: &str) -> Result<Value, AppError> {
    let dir = staging_dir().join(id);
    let path = dir.join("manifest.json");
    let text = fs::read_to_string(&path).map_err(|_| {
        AppError::NotFound(format!("staged package `{id}` not found"))
    })?;
    let manifest: Value =
        serde_json::from_str(&text).map_err(|e| AppError::BadRequest(e.to_string()))?;
    validate_permissions(&manifest)?;
    let tier = manifest.get("tier").and_then(|v| v.as_str()).unwrap_or("");
    let mut checks = vec![json!({"check": "manifest_json", "ok": true})];
    if tier == "declarative" {
        match platform_declarative::validate_package(
            &serde_json::from_value(manifest.clone())
                .map_err(|e| AppError::BadRequest(e.to_string()))?,
        ) {
            Ok(()) => checks.push(json!({"check": "declarative_validate", "ok": true})),
            Err(err) => {
                return Ok(json!({
                    "id": id,
                    "ok": false,
                    "checks": checks,
                    "error": err.to_string()
                }));
            }
        }
    }
    Ok(json!({ "id": id, "ok": true, "checks": checks, "enabled": false }))
}

pub async fn approve(id: &str) -> Result<Value, AppError> {
    let report = dry_run(id)?;
    if report.get("ok") != Some(&json!(true)) {
        return Err(AppError::BadRequest(
            report
                .get("error")
                .and_then(|v| v.as_str())
                .unwrap_or("dry-run failed")
                .to_string(),
        ));
    }
    let src = staging_dir().join(id);
    let text = fs::read_to_string(src.join("manifest.json"))
        .map_err(|e| AppError::BadRequest(e.to_string()))?;
    let manifest: Value =
        serde_json::from_str(&text).map_err(|e| AppError::BadRequest(e.to_string()))?;
    let tier = manifest
        .get("tier")
        .and_then(|v| v.as_str())
        .unwrap_or("declarative");
    let dest = match tier {
        "sandbox" => crate::sandbox::SandboxStore::packages_dir().join(id),
        _ => PathBuf::from("packages/declarative").join(id),
    };
    if dest.exists() {
        fs::remove_dir_all(&dest).map_err(|e| AppError::BadRequest(e.to_string()))?;
    }
    copy_dir(&src, &dest)?;
    // Install disabled until operator grants permissions.
    fs::write(
        dest.join("enabled.json"),
        serde_json::to_vec_pretty(&json!({
            "enabled": false,
            "granted_permissions": []
        }))
        .unwrap(),
    )
    .map_err(|e| AppError::BadRequest(e.to_string()))?;
    // Also drop a copy into the local registry as an unsigned folder marker.
    let reg = crate::registry::registry_dir();
    fs::create_dir_all(&reg).map_err(|e| AppError::BadRequest(e.to_string()))?;
    Ok(json!({
        "id": id,
        "approved": true,
        "enabled": false,
        "path": dest.display().to_string()
    }))
}

pub fn rollback(id: &str) -> Result<Value, AppError> {
    let backup = staging_dir().join(".backup").join(id);
    let staged = staging_dir().join(id);
    if backup.is_dir() {
        if staged.exists() {
            fs::remove_dir_all(&staged).map_err(|e| AppError::BadRequest(e.to_string()))?;
        }
        fs::rename(&backup, &staged).map_err(|e| AppError::BadRequest(e.to_string()))?;
        return Ok(json!({ "id": id, "rolled_back": true, "restored": "staging" }));
    }
    // Disable installed declarative/sandbox package if present.
    for root in [
        PathBuf::from("packages/declarative").join(id),
        crate::sandbox::SandboxStore::packages_dir().join(id),
    ] {
        let enabled = root.join("enabled.json");
        if enabled.is_file() {
            fs::write(
                &enabled,
                serde_json::to_vec_pretty(&json!({
                    "enabled": false,
                    "granted_permissions": []
                }))
                .unwrap(),
            )
            .map_err(|e| AppError::BadRequest(e.to_string()))?;
            return Ok(json!({ "id": id, "rolled_back": true, "disabled": root.display().to_string() }));
        }
    }
    Err(AppError::NotFound(format!(
        "nothing to roll back for `{id}`"
    )))
}

fn copy_dir(src: &Path, dest: &Path) -> Result<(), AppError> {
    fs::create_dir_all(dest).map_err(|e| AppError::BadRequest(e.to_string()))?;
    for entry in fs::read_dir(src).map_err(|e| AppError::BadRequest(e.to_string()))? {
        let entry = entry.map_err(|e| AppError::BadRequest(e.to_string()))?;
        let from = entry.path();
        let to = dest.join(entry.file_name());
        if from.is_dir() {
            copy_dir(&from, &to)?;
        } else {
            fs::copy(&from, &to).map_err(|e| AppError::BadRequest(e.to_string()))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_fills_missing_labels() {
        let raw = json!({
            "manifest_version": 3,
            "id": "promo",
            "name": "Promo",
            "version": "0.1.0",
            "kernel": "^1.0",
            "tier": "declarative",
            "permissions": ["sales.price_rules.apply"],
            "price_rules": [{
                "id": "ten_off",
                "when": { "always": true },
                "effect": { "type": "percent_off_total", "percent": 10 }
            }],
            "custom_fields": [{
                "entity": "items",
                "name": "note",
                "type": "text"
            }]
        });
        let normalized = normalize_manifest(raw);
        assert_eq!(
            normalized["price_rules"][0]["label"].as_str(),
            Some("ten_off")
        );
        assert_eq!(normalized["custom_fields"][0]["label"].as_str(), Some("note"));
        platform_declarative::validate_package_value(&normalized).unwrap();
    }

    #[test]
    fn denylist_blocks_fiscal() {
        let draft =
            complete_draft_stub("apply fiscal.submit", Some("bad_fiscal"), None, false).unwrap();
        let mut manifest = draft.get("manifest").cloned().unwrap();
        manifest
            .as_object_mut()
            .unwrap()
            .insert("permissions".into(), json!(["fiscal.submit"]));
        let err = validate_permissions(&manifest).unwrap_err();
        assert!(err.to_string().contains("fiscal.submit"));
    }

    #[test]
    fn complete_draft_stub_is_declarative() {
        let draft = complete_draft_stub(
            "Always-on 10% off total for happy hour.",
            Some("builder_happy"),
            Some("Builder happy hour"),
            false,
        )
        .unwrap();
        assert_eq!(draft.get("tier").and_then(|v| v.as_str()), Some("declarative"));
        assert_eq!(draft.get("source").and_then(|v| v.as_str()), Some("stub"));
        let manifest = draft.get("manifest").unwrap();
        assert_eq!(
            manifest.get("tier").and_then(|v| v.as_str()),
            Some("declarative")
        );
    }

    #[tokio::test]
    async fn smoke_stage_approve_rollback() {
        let id = "builder_happy";
        let _ = fs::remove_dir_all(staging_dir().join(id));
        let _ = fs::remove_dir_all(staging_dir().join(".backup").join(id));
        let _ = fs::remove_dir_all(PathBuf::from("packages/declarative").join(id));

        let draft = complete_draft_stub(
            "Always-on 10% off total for happy hour.",
            Some(id),
            Some("Builder happy hour"),
            false,
        )
        .unwrap();
        let manifest = draft.get("manifest").cloned().unwrap();
        stage_draft(&manifest).unwrap();
        assert!(staging_dir().join(id).join("manifest.json").is_file());

        // Second stage creates backup of first.
        let mut v2 = manifest.clone();
        v2.as_object_mut()
            .unwrap()
            .insert("description".into(), json!("v2"));
        stage_draft(&v2).unwrap();
        assert!(staging_dir().join(".backup").join(id).is_dir());

        let report = dry_run(id).unwrap();
        assert_eq!(report.get("ok"), Some(&json!(true)));

        let approved = approve(id).await.unwrap();
        assert_eq!(approved.get("enabled"), Some(&json!(false)));
        let installed = PathBuf::from("packages/declarative").join(id);
        assert!(installed.join("manifest.json").is_file());
        let enabled: Value =
            serde_json::from_str(&fs::read_to_string(installed.join("enabled.json")).unwrap())
                .unwrap();
        assert_eq!(enabled.get("enabled"), Some(&json!(false)));

        let rolled = rollback(id).unwrap();
        assert_eq!(rolled.get("rolled_back"), Some(&json!(true)));
        assert!(staging_dir().join(id).join("manifest.json").is_file());

        let _ = fs::remove_dir_all(staging_dir().join(id));
        let _ = fs::remove_dir_all(installed);
    }
}
