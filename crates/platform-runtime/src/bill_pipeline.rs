//! Ordered POS bill adjustment pipeline (extension kit for declarative + sandbox).
//!
//! Stages (in order):
//! 1. `before_adjust` — reserved for future host filters (no-op today)
//! 2. `declarative` — Phase 7 price rules from enabled declarative packages
//! 3. `sandbox_adjust` — Phase 8 `adjust-bill` hooks
//! 4. `after_adjust` — reserved for future host filters (no-op today)
//!
//! After the sale commits, consumers use the async `sales.bill_posted` event (after-post).

use platform_kernel::context::TenantTx;
use platform_kernel::error::AppError;
use serde::{Deserialize, Serialize};

use crate::declarative;
use crate::sandbox::{self, AdjustmentApply, TenderDraft};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PipelineTender {
    pub method: String,
    pub amount: i32,
    pub reference: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PipelineLine {
    pub amount: i32,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub reference: Option<String>,
}

#[derive(Debug, Clone)]
pub struct BillAdjustInput {
    /// Per-line amounts before discounts (cents).
    pub line_amounts: Vec<i32>,
    /// Optional rich line metadata for sandbox drafts (source/reference).
    pub lines: Vec<PipelineLine>,
    /// Running total before pipeline (usually sum of line_amounts).
    pub total: i32,
    pub tenders: Vec<PipelineTender>,
}

#[derive(Debug, Clone)]
pub struct BillAdjustOutput {
    pub total: i32,
    pub tenders: Vec<PipelineTender>,
    /// Named stages that ran (for diagnostics / builder summaries).
    pub stages: Vec<&'static str>,
}

fn before_adjust(input: &BillAdjustInput) -> Result<(), AppError> {
    let _ = input;
    Ok(())
}

fn after_adjust(output: &BillAdjustOutput) -> Result<(), AppError> {
    let _ = output;
    Ok(())
}

/// Run the host bill-adjust pipeline used by POS before inserting the bill.
pub async fn run_adjust_pipeline(
    tx: &mut TenantTx<'_>,
    input: BillAdjustInput,
) -> Result<BillAdjustOutput, AppError> {
    before_adjust(&input)?;
    let mut stages = vec!["before_adjust"];

    let enabled = declarative::DeclarativeStore::list_enabled(tx).await?;
    let (mut total, _adjustments) =
        declarative::apply_enabled_price_rules(&enabled, &input.line_amounts)?;
    stages.push("declarative");

    let mut tenders = input.tenders;
    let sandbox_rows = sandbox::SandboxStore::list_enabled(tx).await?;
    if !sandbox_rows.is_empty() {
        let runtime = sandbox::SandboxStore::build_runtime(&sandbox_rows);
        let draft_lines: Vec<serde_json::Value> = if input.lines.is_empty() {
            input
                .line_amounts
                .iter()
                .map(|amount| serde_json::json!({ "amount": amount }))
                .collect()
        } else {
            input
                .lines
                .iter()
                .map(|line| {
                    serde_json::json!({
                        "amount": line.amount,
                        "source": line.source.clone().unwrap_or_default(),
                        "reference": line.reference.clone().unwrap_or_default(),
                    })
                })
                .collect()
        };
        let draft = serde_json::json!({
            "lines": draft_lines,
            "subtotal": input.line_amounts.iter().sum::<i32>(),
            "total": total,
            "tenders": tenders.iter().map(|t| serde_json::json!({
                "method": t.method,
                "amount": t.amount,
                "reference": t.reference.clone().unwrap_or_default(),
            })).collect::<Vec<_>>(),
        });
        let draft_text = draft.to_string();
        let raw = tokio::task::spawn_blocking(move || sandbox::run_adjust_bill(&runtime, &draft_text))
            .await
            .map_err(|e| AppError::BadRequest(format!("sandbox adjust join: {e}")))??;
        let view = sandbox::BillDraftView {
            lines: draft
                .get("lines")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default(),
            tenders: tenders
                .iter()
                .map(|t| TenderDraft {
                    method: t.method.clone(),
                    amount: t.amount,
                    reference: t.reference.clone().unwrap_or_default(),
                })
                .collect(),
            subtotal: input.line_amounts.iter().sum(),
            total,
        };
        match sandbox::apply_adjustments_json(&view, &raw).map_err(AppError::BadRequest)? {
            AdjustmentApply::Block { message } => {
                return Err(AppError::BadRequest(message));
            }
            AdjustmentApply::Ok {
                total: hooked_total,
                tenders: hooked_tenders,
            } => {
                total = hooked_total;
                for (index, hooked) in hooked_tenders.into_iter().enumerate() {
                    if let Some(input_tender) = tenders.get_mut(index) {
                        input_tender.reference = Some(hooked.reference);
                    }
                }
            }
        }
        stages.push("sandbox_adjust");
    }

    let output = BillAdjustOutput {
        total,
        tenders,
        stages: {
            stages.push("after_adjust");
            stages
        },
    };
    after_adjust(&output)?;
    Ok(output)
}
