//! OpenAI-compatible LLM client for the plugin builder draft step.

use platform_kernel::error::AppError;
use serde_json::{json, Value};
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct LlmConfig {
    pub base_url: String,
    pub api_key: Option<String>,
    pub model: String,
}

impl LlmConfig {
    /// `None` when LLM is disabled or URL unset.
    pub fn from_env() -> Option<Self> {
        let mode = std::env::var("CHASKA_BUILDER_LLM").unwrap_or_default();
        if mode.eq_ignore_ascii_case("off") || mode == "0" || mode.eq_ignore_ascii_case("false") {
            return None;
        }
        let base_url = std::env::var("CHASKA_BUILDER_LLM_URL").ok()?;
        let base_url = normalize_base_url(&base_url)?;
        let api_key = std::env::var("CHASKA_BUILDER_LLM_API_KEY")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let model = std::env::var("CHASKA_BUILDER_LLM_MODEL")
            .unwrap_or_else(|_| "gpt-4o-mini".into());
        Some(Self {
            base_url,
            api_key,
            model,
        })
    }

    /// Full chat-completions endpoint. Accepts either an API root
    /// (`https://api.openai.com/v1`) or a full path already ending in `/chat/completions`.
    pub fn chat_completions_url(&self) -> String {
        if self.base_url.ends_with("/chat/completions") {
            self.base_url.clone()
        } else {
            format!("{}/chat/completions", self.base_url)
        }
    }
}

fn normalize_base_url(raw: &str) -> Option<String> {
    let url = raw.trim().trim_end_matches('/').to_string();
    if url.is_empty() {
        None
    } else {
        Some(url)
    }
}

pub fn system_prompt(context: &Value) -> String {
    format!(
        r#"You are the Chaska POS plugin builder. Output ONLY a single JSON object with keys:
"manifest" (declarative package manifest v3) and "summary" (one plain-language sentence).

Hard rules:
- tier must be "declarative" (no wasm, no code hooks).
- manifest_version must be 3.
- permissions may only use sales.price_rules.apply, gift.read, gift.write, catalog.read — never users.*, fiscal.*, payments.settle, payments.write, or platform.tokens.manage.
- price_rules effects may only be {{"type":"percent_off_total","percent":1-100}}.
- Every price_rules[], custom_fields[], print_templates[], report_definitions[] item MUST include a non-empty "label" string (and "id" for rules/templates/reports, "name"+"entity"+"type" for custom_fields).
- custom_fields types: text|int|bool|money only; entity items for catalog extras.
- Prefer the smallest package that matches the operator goal.
- Do not invent HTTP routes, SQL, or Tier A screens.

Example price rule:
{{"id":"happy_hour","label":"Happy hour 10% off","when":{{"always":true}},"effect":{{"type":"percent_off_total","percent":10}},"permission":"sales.price_rules.apply"}}

Example custom field:
{{"entity":"items","name":"promo_tag","label":"Promo tag","type":"text","required":false}}

Builder context (schemas only, never live rows):
{context}
"#
    )
}

pub async fn complete_with_llm(
    config: &LlmConfig,
    goal: &str,
    id: &str,
    name: &str,
    context: &Value,
) -> Result<(Value, String), AppError> {
    let url = config.chat_completions_url();
    let user = json!({
        "goal": goal,
        "id": id,
        "name": name,
        "instruction": "Produce a declarative plugin manifest for this goal."
    });
    let body = json!({
        "model": config.model,
        "temperature": 0.2,
        "response_format": { "type": "json_object" },
        "messages": [
            { "role": "system", "content": system_prompt(context) },
            { "role": "user", "content": user.to_string() }
        ]
    });

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
        .build()
        .map_err(|e| AppError::BadRequest(format!("LLM client: {e}")))?;

    let mut req = client.post(&url).json(&body);
    if let Some(key) = &config.api_key {
        req = req.bearer_auth(key);
    }

    let response = req
        .send()
        .await
        .map_err(|e| AppError::BadRequest(format!("LLM request failed: {e}")))?;
    let status = response.status();
    let text = response
        .text()
        .await
        .map_err(|e| AppError::BadRequest(format!("LLM response body: {e}")))?;
    if !status.is_success() {
        return Err(AppError::BadRequest(format!(
            "LLM HTTP {status}: {}",
            text.chars().take(400).collect::<String>()
        )));
    }

    let envelope: Value = serde_json::from_str(&text)
        .map_err(|e| AppError::BadRequest(format!("LLM JSON envelope: {e}")))?;
    let content = envelope
        .pointer("/choices/0/message/content")
        .and_then(|v| v.as_str())
        .ok_or_else(|| AppError::BadRequest("LLM response missing message content".into()))?;

    parse_draft_json(content)
}

pub fn parse_draft_json(content: &str) -> Result<(Value, String), AppError> {
    let trimmed = content.trim();
    let json_slice = if let Some(start) = trimmed.find('{') {
        let end = trimmed
            .rfind('}')
            .ok_or_else(|| AppError::BadRequest("LLM content missing closing brace".into()))?;
        &trimmed[start..=end]
    } else {
        return Err(AppError::BadRequest("LLM content is not JSON".into()));
    };
    let value: Value = serde_json::from_str(json_slice)
        .map_err(|e| AppError::BadRequest(format!("LLM draft JSON: {e}")))?;
    let manifest = value
        .get("manifest")
        .cloned()
        .ok_or_else(|| AppError::BadRequest("LLM draft missing manifest".into()))?;
    let summary = value
        .get("summary")
        .and_then(|v| v.as_str())
        .unwrap_or("Declarative package draft.")
        .to_string();
    Ok((manifest, summary))
}

pub async fn repair_with_llm(
    config: &LlmConfig,
    goal: &str,
    previous: &Value,
    error: &str,
    context: &Value,
) -> Result<(Value, String), AppError> {
    let url = config.chat_completions_url();
    let body = json!({
        "model": config.model,
        "temperature": 0.1,
        "response_format": { "type": "json_object" },
        "messages": [
            { "role": "system", "content": system_prompt(context) },
            { "role": "user", "content": format!(
                "The previous draft failed validation: {error}\nGoal: {goal}\nPrevious JSON:\n{previous}\nReturn a corrected JSON object with manifest + summary."
            )}
        ]
    });
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
        .build()
        .map_err(|e| AppError::BadRequest(format!("LLM client: {e}")))?;
    let mut req = client.post(&url).json(&body);
    if let Some(key) = &config.api_key {
        req = req.bearer_auth(key);
    }
    let response = req
        .send()
        .await
        .map_err(|e| AppError::BadRequest(format!("LLM repair failed: {e}")))?;
    let status = response.status();
    let text = response
        .text()
        .await
        .map_err(|e| AppError::BadRequest(format!("LLM repair body: {e}")))?;
    if !status.is_success() {
        return Err(AppError::BadRequest(format!(
            "LLM repair HTTP {status}: {}",
            text.chars().take(400).collect::<String>()
        )));
    }
    let envelope: Value = serde_json::from_str(&text)
        .map_err(|e| AppError::BadRequest(format!("LLM repair envelope: {e}")))?;
    let content = envelope
        .pointer("/choices/0/message/content")
        .and_then(|v| v.as_str())
        .ok_or_else(|| AppError::BadRequest("LLM repair missing content".into()))?;
    parse_draft_json(content)
}
