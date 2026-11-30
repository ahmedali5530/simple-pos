use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BillDraftView {
    #[serde(default)]
    pub lines: Vec<Value>,
    #[serde(default)]
    pub tenders: Vec<TenderDraft>,
    #[serde(default)]
    pub subtotal: i32,
    #[serde(default)]
    pub total: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct TenderDraft {
    #[serde(default)]
    pub method: String,
    #[serde(default)]
    pub amount: i32,
    #[serde(default)]
    pub reference: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdjustmentBatch {
    #[serde(default)]
    pub adjustments: Vec<Adjustment>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Adjustment {
    PercentOffTotal {
        percent: u8,
    },
    SetTenderReference {
        tender_index: usize,
        reference: String,
    },
    BlockSale {
        message: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdjustmentApply {
    Ok {
        total: i32,
        tenders: Vec<TenderDraft>,
    },
    Block {
        message: String,
    },
}

pub fn apply_adjustments_json(draft: &BillDraftView, raw: &str) -> Result<AdjustmentApply, String> {
    let batch: AdjustmentBatch =
        serde_json::from_str(raw).map_err(|err| format!("invalid adjust-bill JSON: {err}"))?;
    apply_adjustments(draft, &batch.adjustments)
}

pub fn apply_adjustments(
    draft: &BillDraftView,
    adjustments: &[Adjustment],
) -> Result<AdjustmentApply, String> {
    let mut total = if draft.total > 0 {
        draft.total
    } else {
        draft.subtotal
    };
    let mut tenders = draft.tenders.clone();
    for adj in adjustments {
        match adj {
            Adjustment::BlockSale { message } => {
                return Ok(AdjustmentApply::Block {
                    message: message.clone(),
                });
            }
            Adjustment::PercentOffTotal { percent } => {
                if *percent == 0 || *percent > 100 {
                    return Err(format!("invalid percent {percent}"));
                }
                let discount = (i64::from(total) * i64::from(*percent) / 100) as i32;
                total = (total - discount).max(1);
            }
            Adjustment::SetTenderReference {
                tender_index,
                reference,
            } => {
                if let Some(tender) = tenders.get_mut(*tender_index) {
                    tender.reference = reference.clone();
                }
            }
        }
    }
    Ok(AdjustmentApply::Ok { total, tenders })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_sale() {
        let draft = BillDraftView {
            total: 100,
            ..Default::default()
        };
        let out = apply_adjustments(
            &draft,
            &[Adjustment::BlockSale {
                message: "bad".into(),
            }],
        )
        .unwrap();
        assert!(matches!(out, AdjustmentApply::Block { .. }));
    }
}

impl Default for BillDraftView {
    fn default() -> Self {
        Self {
            lines: vec![],
            tenders: vec![],
            subtotal: 0,
            total: 0,
        }
    }
}
