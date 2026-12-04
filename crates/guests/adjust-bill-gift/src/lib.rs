//! Gift sandbox guest: `hooks.adjust-bill` + `events.handle` for `chaska:host@0.1.0`.
#![allow(clippy::all)]

wit_bindgen::generate!({
    world: "plugin",
    path: "../../../wit",
});

struct GiftGuest;

export!(GiftGuest);

impl exports::chaska::host::events::Guest for GiftGuest {
    fn handle(event_type: String, version: u16, payload: String) -> Result<(), String> {
        if event_type != "sales.bill_posted" || version < 3 {
            return Ok(());
        }
        let payload: serde_json::Value =
            serde_json::from_str(&payload).map_err(|e| format!("event JSON: {e}"))?;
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
            if chaska::host::entities::get_entity("gift_cards", &code).is_ok() {
                continue;
            }
            let card = serde_json::json!({
                "id": code,
                "code": code,
                "balance": amount,
                "status": "active",
                "issue_bill_id": bill_id,
                "issue_bill_no": bill_no,
            });
            chaska::host::entities::upsert_entity("gift_cards", &card.to_string())?;
            let ledger_id = format!("{code}:{bill_id}:issue");
            let ledger = serde_json::json!({
                "id": ledger_id,
                "card_id": code,
                "kind": "issue",
                "amount": amount,
                "balance_after": amount,
                "bill_id": bill_id,
                "bill_no": bill_no,
            });
            chaska::host::entities::upsert_entity("gift_ledger", &ledger.to_string())?;
        }
        Ok(())
    }
}

impl exports::chaska::host::hooks::Guest for GiftGuest {
    fn adjust_bill(draft: String) -> Result<String, String> {
        chaska::host::log::log(chaska::host::log::Level::Debug, "gift adjust_bill");
        let draft: serde_json::Value =
            serde_json::from_str(&draft).map_err(|e| format!("draft JSON: {e}"))?;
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
                adjustments.push(serde_json::json!({
                    "kind": "block_sale",
                    "message": "Gift card tender needs a card code."
                }));
                break;
            }
            let normalized = reference.to_uppercase().replace([' ', '-'], "");
            if normalized != reference {
                adjustments.push(serde_json::json!({
                    "kind": "set_tender_reference",
                    "tender_index": index,
                    "reference": normalized
                }));
            }
        }
        Ok(serde_json::json!({ "adjustments": adjustments }).to_string())
    }
}
