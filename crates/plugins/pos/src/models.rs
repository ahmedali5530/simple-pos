use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct SectionChoice {
    pub id: i32,
    pub name: String,
    pub short_name: String,
    pub kind: String,
    pub accent: String,
    pub show_on_pos: bool,
    pub pos_order: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct Category {
    pub id: i32,
    pub name: String,
    pub sort_order: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct ItemVariant {
    pub id: i32,
    pub item_id: i32,
    pub name: String,
    pub rate: i32,
    pub units: i32,
    pub barcode: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PosItem {
    pub id: i32,
    pub section_id: i32,
    pub category_id: i32,
    pub category_name: String,
    pub barcode: Option<String>,
    pub name: String,
    pub rate: i32,
    pub cost: i64,
    pub stock: i32,
    pub portion: String,
    pub group_name: Option<String>,
    pub signature: bool,
    pub prompt: String,
    pub base_rate: Option<i32>,
    pub scale: i32,
    pub image_url: Option<String>,
    pub variants: Vec<ItemVariant>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PosSection {
    pub id: i32,
    pub name: String,
    pub short_name: String,
    pub kind: String,
    pub accent: String,
    pub items: Vec<PosItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BarcodeRule {
    pub prefix: String,
    pub mode: String,
    pub scale: i32,
}

impl BarcodeRule {
    pub fn defaults() -> Vec<Self> {
        vec![
            Self {
                prefix: "21".into(),
                mode: "weight".into(),
                scale: 1000,
            },
            Self {
                prefix: "22".into(),
                mode: "price".into(),
                scale: 1,
            },
        ]
    }

    pub fn checked(self) -> Result<Self, String> {
        if self.prefix.is_empty()
            || self.prefix.len() > 4
            || !self.prefix.chars().all(|ch| ch.is_ascii_digit())
        {
            return Err("barcode prefix must be 1 to 4 digits".into());
        }
        if self.mode != "weight" && self.mode != "price" {
            return Err("barcode mode must be weight or price".into());
        }
        if self.scale < 1 {
            return Err("barcode scale must be at least 1".into());
        }
        if 12 - self.prefix.len() <= 5 {
            return Err("barcode prefix leaves no room for an item code".into());
        }
        Ok(self)
    }
}

fn default_bill_prefix() -> String {
    "BILL".into()
}

/// POS-owned till settings (bill numbering and barcode scale rules).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PosSettings {
    #[serde(default = "default_bill_prefix")]
    pub bill_prefix: String,
    #[serde(default)]
    pub barcode_rules: Vec<BarcodeRule>,
}

/// Profile + till settings used while posting bills and building the POS snapshot.
#[derive(Debug, Clone)]
pub struct TillShop {
    pub name: String,
    pub currency: String,
    pub locale: String,
    pub bill_prefix: String,
    pub barcode_rules: Vec<BarcodeRule>,
}

impl TillShop {
    pub fn fallback() -> Self {
        Self {
            name: "Shop".into(),
            currency: "PKR".into(),
            locale: "en-PK".into(),
            bill_prefix: "BILL".into(),
            barcode_rules: BarcodeRule::defaults(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PosPriceRule {
    pub package_id: String,
    pub id: String,
    pub label: String,
    pub percent_off_total: Option<u8>,
    pub always: bool,
    pub days_of_week: Vec<u8>,
    pub min_subtotal: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PosSnapshot {
    pub shop_name: String,
    pub bill_prefix: String,
    pub currency: String,
    pub locale: String,
    pub barcode_rules: Vec<BarcodeRule>,
    pub sections: Vec<PosSection>,
    pub all_sections: Vec<SectionChoice>,
    pub categories: Vec<Category>,
    pub last_section_id: Option<i32>,
    /// Host-evaluated Phase 7 declarative price rules (empty when none enabled).
    #[serde(default)]
    pub price_rules: Vec<PosPriceRule>,
}

#[derive(Debug, Deserialize)]
pub struct PosSettingsForm {
    #[serde(default = "default_bill_prefix")]
    pub bill_prefix: String,
    #[serde(default)]
    pub barcode_rules: Vec<BarcodeRule>,
}

#[derive(Debug, Deserialize)]
pub struct SectionLayout {
    pub id: i32,
    pub show_on_pos: bool,
}

#[derive(Debug, Deserialize)]
pub struct SetSectionsRequest {
    pub sections: Vec<SectionLayout>,
}

#[derive(Debug, Deserialize)]
pub struct SetFocusRequest {
    pub section_id: i32,
}

#[derive(Debug, Serialize)]
pub struct PosFocus {
    pub last_section_id: i32,
}

#[derive(Debug, Deserialize)]
pub struct BillLineInput {
    pub item_id: i32,
    pub variant_id: Option<i32>,
    pub rate: i32,
    pub qty: i32,
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub entry: Option<String>,
    /// Plugin-owned line source. Defaults to `catalog.product`.
    #[serde(default)]
    pub source: Option<String>,
    /// Plugin-owned reference, e.g. a device id or job number.
    #[serde(default)]
    pub reference: Option<String>,
    /// Plugin-owned JSON detail. POS stores it and never interprets it.
    #[serde(default)]
    pub details: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TenderInput {
    pub method: String,
    pub amount: i32,
    #[serde(default)]
    pub reference: Option<String>,
    #[serde(default)]
    pub details: Option<serde_json::Value>,
}

#[derive(Debug, Deserialize)]
pub struct PostBillRequest {
    pub section_id: i32,
    pub lines: Vec<BillLineInput>,
    #[serde(default)]
    pub customer: Option<String>,
    /// How the bill is paid. Empty means a single cash tender for the total.
    #[serde(default)]
    pub tenders: Vec<TenderInput>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct PostedBill {
    pub bill_no: String,
    pub total: i32,
    pub pos: PosSnapshot,
}
