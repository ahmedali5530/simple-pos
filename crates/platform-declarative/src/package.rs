use serde::{Deserialize, Serialize};

/// Permission required to run host price-rule interpreters.
pub const DECLARATIVE_PERMISSION_PRICE_RULES: &str = "sales.price_rules.apply";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum FailurePolicy {
    #[default]
    Skip,
    BlockSale,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeclarativePackage {
    pub manifest_version: u32,
    pub id: String,
    pub name: String,
    pub version: String,
    pub kernel: String,
    #[serde(default)]
    pub description: String,
    pub tier: String,
    #[serde(default)]
    pub permissions: Vec<String>,
    #[serde(default)]
    pub on_failure: FailurePolicy,
    #[serde(default)]
    pub custom_fields: Vec<CustomField>,
    #[serde(default)]
    pub price_rules: Vec<PriceRule>,
    #[serde(default)]
    pub print_templates: Vec<PrintTemplate>,
    #[serde(default)]
    pub report_definitions: Vec<ReportDefinition>,
    #[serde(default)]
    pub package: Option<PackageMeta>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PackageMeta {
    #[serde(default)]
    pub checksum: Option<String>,
    #[serde(default)]
    pub assets: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomField {
    pub entity: String,
    pub name: String,
    pub label: String,
    #[serde(rename = "type")]
    pub field_type: String,
    #[serde(default)]
    pub required: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PriceRule {
    pub id: String,
    pub label: String,
    pub when: PriceRuleWhen,
    pub effect: PriceRuleEffect,
    #[serde(default = "default_price_permission")]
    pub permission: String,
}

fn default_price_permission() -> String {
    DECLARATIVE_PERMISSION_PRICE_RULES.to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PriceRuleWhen {
    #[serde(default)]
    pub always: bool,
    #[serde(default)]
    pub days_of_week: Vec<u8>,
    #[serde(default)]
    pub min_subtotal: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PriceRuleEffect {
    PercentOffTotal { percent: u8 },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrintTemplate {
    pub id: String,
    pub label: String,
    pub body: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReportDefinition {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub description: String,
}
