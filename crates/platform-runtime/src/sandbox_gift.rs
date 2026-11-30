//! Host-owned sandbox gift sale handlers (independent of Tier A gift enablement).

use std::sync::Arc;

use async_trait::async_trait;
use platform_kernel::context::TenantTx;
use platform_kernel::error::AppError;
use platform_kernel::event::{EventEnvelope, EventHandler};
use platform_kernel::Registrar;
use sales_contract::{register_tender_apply, SaleTender, TenderApply, TenderApplyContext};

use crate::sandbox::{run_gift_bill_posted, run_gift_tender_apply, SandboxStore};

pub struct SandboxGiftTenderApply;

#[async_trait]
impl TenderApply for SandboxGiftTenderApply {
    async fn apply(
        &self,
        tx: &mut TenantTx<'_>,
        ctx: &TenderApplyContext<'_>,
        tender: &SaleTender,
    ) -> Result<bool, AppError> {
        if tender.method != "gift.card" {
            return Ok(false);
        }
        if !SandboxStore::gift_sandbox_enabled(tx).await? {
            return Ok(false);
        }
        let input = serde_json::json!({
            "method": tender.method,
            "amount": tender.amount,
            "reference": tender.reference,
            "bill_id": ctx.bill_id,
            "bill_no": ctx.bill_no,
        });
        let out = run_gift_tender_apply(tx, tx.tenant_id, &input.to_string()).await?;
        let handled = serde_json::from_str::<serde_json::Value>(&out)
            .ok()
            .and_then(|v| v.get("handled")?.as_bool())
            .unwrap_or(false);
        Ok(handled)
    }
}

pub struct SandboxGiftIssueCards;

#[async_trait]
impl EventHandler for SandboxGiftIssueCards {
    fn event_type(&self) -> &str {
        "sales.bill_posted"
    }

    fn subscriber_id(&self) -> &str {
        "sandbox_gift_issue_cards"
    }

    // Ungated: runs even when Tier A gift is disabled.
    fn owner_plugin(&self) -> Option<&str> {
        None
    }

    async fn handle(
        &self,
        tx: &mut TenantTx<'_>,
        envelope: &EventEnvelope,
    ) -> Result<(), AppError> {
        if envelope.version < 3 {
            return Ok(());
        }
        if !SandboxStore::gift_sandbox_enabled(tx).await? {
            return Ok(());
        }
        run_gift_bill_posted(tx, tx.tenant_id, &envelope.payload.to_string()).await
    }
}

/// Register host-owned tender + event handlers after Tier A plugins.
pub fn register(registrar: &mut Registrar) {
    register_tender_apply(registrar, Arc::new(SandboxGiftTenderApply));
    registrar.on_event(Arc::new(SandboxGiftIssueCards));
}
