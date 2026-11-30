//! Reference Tier B gift guest (same logic as fixtures/wasm-gift).

use crate::host::HostCallbacks;
use crate::runtime::{SandboxGuest, SandboxInvokeError};
use serde_json::{json, Value};

pub struct NativeGiftGuest;

impl SandboxGuest for NativeGiftGuest {
    fn package_id(&self) -> &str {
        "gift"
    }

    fn adjust_bill(
        &self,
        host: &dyn HostCallbacks,
        draft_json: &str,
    ) -> Result<String, SandboxInvokeError> {
        host.log("debug", "gift adjust_bill");
        let draft: Value = serde_json::from_str(draft_json)
            .map_err(|e| SandboxInvokeError::Guest(format!("draft JSON: {e}")))?;
        let tenders = draft
            .get("tenders")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let mut adjustments = Vec::new();
        for (index, tender) in tenders.iter().enumerate() {
            let method = tender.get("method").and_then(|v| v.as_str()).unwrap_or("");
            if method != "gift.card" {
                continue;
            }
            let reference = tender
                .get("reference")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            if reference.is_empty() {
                adjustments.push(json!({
                    "kind": "block_sale",
                    "message": "Gift card tender needs a card code."
                }));
                break;
            }
            let normalized = reference.to_uppercase().replace([' ', '-'], "");
            if normalized != reference {
                adjustments.push(json!({
                    "kind": "set_tender_reference",
                    "tender_index": index,
                    "reference": normalized
                }));
            }
        }
        Ok(json!({ "adjustments": adjustments }).to_string())
    }

    fn handle_event(
        &self,
        host: &dyn HostCallbacks,
        event_type: &str,
        version: u16,
        payload_json: &str,
    ) -> Result<(), SandboxInvokeError> {
        if event_type != "sales.bill_posted" || version < 3 {
            return Ok(());
        }
        let payload: Value = serde_json::from_str(payload_json)
            .map_err(|e| SandboxInvokeError::Guest(format!("event JSON: {e}")))?;
        let bill_id = payload.get("bill_id").and_then(|v| v.as_i64()).unwrap_or(0);
        let bill_no = payload
            .get("bill_no")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let lines = payload
            .get("lines")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        for line in lines {
            let source = line.get("source").and_then(|v| v.as_str()).unwrap_or("");
            if source != "gift.issue" {
                continue;
            }
            let code = line
                .get("reference")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_uppercase()
                .replace([' ', '-'], "");
            if code.is_empty() {
                continue;
            }
            let amount = line.get("amount").and_then(|v| v.as_i64()).unwrap_or(0);
            if amount <= 0 {
                continue;
            }
            // Idempotent: skip if card already exists.
            if host.entity_get("gift_cards", &code).is_ok() {
                continue;
            }
            let card = json!({
                "id": code,
                "code": code,
                "balance": amount,
                "status": "active",
                "issue_bill_id": bill_id,
                "issue_bill_no": bill_no,
            });
            host.entity_upsert("gift_cards", &card.to_string())
                .map_err(SandboxInvokeError::Host)?;
            let ledger_id = format!("{code}:{bill_id}:issue");
            let ledger = json!({
                "id": ledger_id,
                "card_id": code,
                "kind": "issue",
                "amount": amount,
                "balance_after": amount,
                "bill_id": bill_id,
                "bill_no": bill_no,
            });
            host.entity_upsert("gift_ledger", &ledger.to_string())
                .map_err(SandboxInvokeError::Host)?;
        }
        Ok(())
    }

    fn tender_apply(
        &self,
        host: &dyn HostCallbacks,
        input_json: &str,
    ) -> Result<String, SandboxInvokeError> {
        let input: Value = serde_json::from_str(input_json)
            .map_err(|e| SandboxInvokeError::Guest(format!("tender JSON: {e}")))?;
        let method = input.get("method").and_then(|v| v.as_str()).unwrap_or("");
        if method != "gift.card" {
            return Ok(json!({ "handled": false }).to_string());
        }
        let code = input
            .get("reference")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_uppercase()
            .replace([' ', '-'], "");
        let amount = input.get("amount").and_then(|v| v.as_i64()).unwrap_or(0);
        let bill_id = input.get("bill_id").and_then(|v| v.as_i64()).unwrap_or(0);
        let bill_no = input
            .get("bill_no")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if code.is_empty() {
            return Err(SandboxInvokeError::Guest(
                "Gift card tender needs a card code.".into(),
            ));
        }
        if amount < 1 {
            return Err(SandboxInvokeError::Guest(
                "Gift tender amount must be at least 1.".into(),
            ));
        }
        let card_raw = host
            .entity_get("gift_cards", &code)
            .map_err(|_| SandboxInvokeError::Guest(format!("Unknown gift card {code}.")))?;
        let mut card: Value = serde_json::from_str(&card_raw)
            .map_err(|e| SandboxInvokeError::Guest(e.to_string()))?;
        let status = card.get("status").and_then(|v| v.as_str()).unwrap_or("");
        if status != "active" {
            return Err(SandboxInvokeError::Guest(
                "That gift card is not active.".into(),
            ));
        }
        let balance = card.get("balance").and_then(|v| v.as_i64()).unwrap_or(0);
        if balance < amount {
            return Err(SandboxInvokeError::Guest(format!(
                "Gift card balance is {balance}."
            )));
        }
        let next = balance - amount;
        card["balance"] = json!(next);
        host.entity_upsert("gift_cards", &card.to_string())
            .map_err(SandboxInvokeError::Host)?;
        let ledger_id = format!("{code}:{bill_id}:redeem");
        let ledger = json!({
            "id": ledger_id,
            "card_id": code,
            "kind": "redeem",
            "amount": amount,
            "balance_after": next,
            "bill_id": bill_id,
            "bill_no": bill_no,
        });
        host.entity_upsert("gift_ledger", &ledger.to_string())
            .map_err(SandboxInvokeError::Host)?;
        Ok(json!({ "handled": true, "balance_after": next }).to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::MemoryHost;

    #[test]
    fn blocks_empty_gift_tender() {
        let host = MemoryHost {
            pure: true,
            ..Default::default()
        };
        let draft = json!({
            "tenders": [{ "method": "gift.card", "amount": 100, "reference": "" }],
            "total": 100
        });
        let out = NativeGiftGuest
            .adjust_bill(&host, &draft.to_string())
            .unwrap();
        assert!(out.contains("block_sale"));
    }

    #[test]
    fn issues_and_redeems_card() {
        let host = MemoryHost::default();
        let event = json!({
            "bill_id": 1,
            "bill_no": "B-1",
            "lines": [{
                "source": "gift.issue",
                "reference": "abcd-1234",
                "amount": 500
            }]
        });
        NativeGiftGuest
            .handle_event(&host, "sales.bill_posted", 4, &event.to_string())
            .unwrap();
        let tender = json!({
            "method": "gift.card",
            "reference": "ABCD1234",
            "amount": 200,
            "bill_id": 2,
            "bill_no": "B-2"
        });
        let out = NativeGiftGuest
            .tender_apply(&host, &tender.to_string())
            .unwrap();
        assert!(out.contains("\"handled\":true"));
        let card = host.entity_get("gift_cards", "ABCD1234").unwrap();
        assert!(card.contains("300"));
    }
}
