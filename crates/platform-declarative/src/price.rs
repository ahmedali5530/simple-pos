use crate::package::{
    DeclarativePackage, FailurePolicy, PriceRule, PriceRuleEffect, PriceRuleWhen,
};
use chrono::{Datelike, Weekday};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BillDraftLine {
    pub amount: i32,
}

#[derive(Debug, Clone)]
pub struct PriceRuleContext {
    pub weekday: Weekday,
    /// When set, only rules whose permission is in this set may run.
    pub granted_permissions: Vec<String>,
}

impl PriceRuleContext {
    pub fn now_with_grants(granted: Vec<String>) -> Self {
        Self {
            weekday: chrono::Local::now().weekday(),
            granted_permissions: granted,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PriceAdjustment {
    pub rule_id: String,
    pub package_id: String,
    pub label: String,
    pub discount: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApplyOutcome {
    Ok {
        total: i32,
        adjustments: Vec<PriceAdjustment>,
    },
    /// Package asked to block the sale (on_failure = block_sale).
    Block { message: String },
}

/// Apply enabled packages' price rules to a subtotal derived from draft lines.
///
/// Line amounts are left unchanged; the returned total is after discounts.
/// Integer discount is floor(subtotal * percent / 100), capped so total ≥ 1 when subtotal ≥ 1.
pub fn apply_price_rules(
    packages: &[(&DeclarativePackage, &[String])],
    lines: &[BillDraftLine],
    ctx: &PriceRuleContext,
) -> ApplyOutcome {
    let subtotal: i32 = lines.iter().map(|line| line.amount).sum();
    if subtotal <= 0 {
        return ApplyOutcome::Ok {
            total: subtotal,
            adjustments: Vec::new(),
        };
    }

    let mut total = subtotal;
    let mut adjustments = Vec::new();

    for (pkg, granted) in packages {
        // Empty grants = package enabled without permission approval; skip recipes.
        if granted.is_empty() {
            continue;
        }
        for rule in &pkg.price_rules {
            if !granted.iter().any(|g| g == &rule.permission) {
                continue;
            }
            if !ctx.granted_permissions.is_empty()
                && !ctx
                    .granted_permissions
                    .iter()
                    .any(|g| g == &rule.permission)
            {
                // Global actor grants (optional); empty means rely on package grants only.
                continue;
            }
            match try_apply_rule(pkg, rule, total, ctx) {
                Ok(None) => {}
                Ok(Some(adj)) => {
                    let next = total.saturating_sub(adj.discount);
                    // Keep a payable bill when we started with a positive subtotal.
                    total = next.max(1);
                    adjustments.push(adj);
                }
                Err(message) => match pkg.on_failure {
                    FailurePolicy::Skip => {}
                    FailurePolicy::BlockSale => {
                        return ApplyOutcome::Block { message };
                    }
                },
            }
        }
    }

    ApplyOutcome::Ok { total, adjustments }
}

fn try_apply_rule(
    pkg: &DeclarativePackage,
    rule: &PriceRule,
    current_total: i32,
    ctx: &PriceRuleContext,
) -> Result<Option<PriceAdjustment>, String> {
    if !when_matches(&rule.when, current_total, ctx) {
        return Ok(None);
    }
    match rule.effect {
        PriceRuleEffect::PercentOffTotal { percent } => {
            if percent == 0 || percent > 100 {
                return Err(format!("invalid percent on rule {}", rule.id));
            }
            let discount = (i64::from(current_total) * i64::from(percent) / 100) as i32;
            if discount <= 0 {
                return Ok(None);
            }
            Ok(Some(PriceAdjustment {
                rule_id: rule.id.clone(),
                package_id: pkg.id.clone(),
                label: rule.label.clone(),
                discount,
            }))
        }
    }
}

fn when_matches(when: &PriceRuleWhen, subtotal: i32, ctx: &PriceRuleContext) -> bool {
    if when.always {
        return when.min_subtotal.map(|min| subtotal >= min).unwrap_or(true);
    }
    let day_ok = if when.days_of_week.is_empty() {
        true
    } else {
        let num = weekday_num(ctx.weekday);
        when.days_of_week.contains(&num)
    };
    let min_ok = when.min_subtotal.map(|min| subtotal >= min).unwrap_or(true);
    day_ok && min_ok && (!when.days_of_week.is_empty() || when.min_subtotal.is_some())
}

fn weekday_num(day: Weekday) -> u8 {
    match day {
        Weekday::Mon => 0,
        Weekday::Tue => 1,
        Weekday::Wed => 2,
        Weekday::Thu => 3,
        Weekday::Fri => 4,
        Weekday::Sat => 5,
        Weekday::Sun => 6,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::package::{FailurePolicy, PriceRuleEffect, PriceRuleWhen};
    use chrono::Weekday;

    fn pkg_with_rule(percent: u8) -> DeclarativePackage {
        DeclarativePackage {
            manifest_version: 3,
            id: "happy.hour".into(),
            name: "Happy hour".into(),
            version: "1.0.0".into(),
            kernel: "^1.0".into(),
            description: String::new(),
            tier: "declarative".into(),
            permissions: vec![crate::DECLARATIVE_PERMISSION_PRICE_RULES.into()],
            on_failure: FailurePolicy::Skip,
            custom_fields: vec![],
            price_rules: vec![PriceRule {
                id: "ten".into(),
                label: "10% off".into(),
                when: PriceRuleWhen {
                    always: true,
                    ..Default::default()
                },
                effect: PriceRuleEffect::PercentOffTotal { percent },
                permission: crate::DECLARATIVE_PERMISSION_PRICE_RULES.into(),
            }],
            print_templates: vec![],
            report_definitions: vec![],
            package: None,
        }
    }

    #[test]
    fn ten_percent_off_total() {
        let pkg = pkg_with_rule(10);
        let grants = pkg.permissions.clone();
        let ctx = PriceRuleContext {
            weekday: Weekday::Mon,
            granted_permissions: vec![],
        };
        let lines = vec![
            BillDraftLine { amount: 1000 },
            BillDraftLine { amount: 500 },
        ];
        match apply_price_rules(&[(&pkg, grants.as_slice())], &lines, &ctx) {
            ApplyOutcome::Ok { total, adjustments } => {
                assert_eq!(total, 1350);
                assert_eq!(adjustments.len(), 1);
                assert_eq!(adjustments[0].discount, 150);
            }
            other => panic!("unexpected {other:?}"),
        }
    }
}
