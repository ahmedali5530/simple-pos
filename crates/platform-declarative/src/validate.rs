use crate::package::{DeclarativePackage, PriceRuleEffect};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ValidateError {
    #[error("{0}")]
    Message(String),
}

impl ValidateError {
    fn msg(text: impl Into<String>) -> Self {
        Self::Message(text.into())
    }
}

/// Validate a parsed package (structural rules beyond serde).
pub fn validate_package(pkg: &DeclarativePackage) -> Result<(), ValidateError> {
    if pkg.manifest_version != 3 {
        return Err(ValidateError::msg(
            "manifest_version must be 3 for declarative packages",
        ));
    }
    if pkg.tier != "declarative" {
        return Err(ValidateError::msg(
            "tier must be \"declarative\" (no wasm / no code hooks)",
        ));
    }
    if pkg.id.is_empty() || pkg.id.len() > 64 {
        return Err(ValidateError::msg("id is required and must be ≤ 64 chars"));
    }
    if !pkg
        .id
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '.')
        || !pkg
            .id
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_lowercase())
    {
        return Err(ValidateError::msg(
            "id must look like a plugin id (e.g. happy.hour)",
        ));
    }
    if pkg.name.trim().is_empty() {
        return Err(ValidateError::msg("name is required"));
    }
    if pkg.version.trim().is_empty() {
        return Err(ValidateError::msg("version is required"));
    }

    for rule in &pkg.price_rules {
        if rule.id.trim().is_empty() {
            return Err(ValidateError::msg("price_rules[].id is required"));
        }
        if !pkg.permissions.iter().any(|p| p == &rule.permission) {
            return Err(ValidateError::msg(format!(
                "price rule `{}` permission `{}` is not in package.permissions",
                rule.id, rule.permission
            )));
        }
        match rule.effect {
            PriceRuleEffect::PercentOffTotal { percent } if (1..=100).contains(&percent) => {}
            PriceRuleEffect::PercentOffTotal { percent } => {
                return Err(ValidateError::msg(format!(
                    "price rule `{}` percent {percent} must be 1..=100",
                    rule.id
                )));
            }
        }
        if !rule.when.always
            && rule.when.days_of_week.is_empty()
            && rule.when.min_subtotal.is_none()
        {
            return Err(ValidateError::msg(format!(
                "price rule `{}` needs a when clause (always, days_of_week, or min_subtotal)",
                rule.id
            )));
        }
        for day in &rule.when.days_of_week {
            if *day > 6 {
                return Err(ValidateError::msg(format!(
                    "price rule `{}` days_of_week entries must be 0..=6",
                    rule.id
                )));
            }
        }
    }

    for field in &pkg.custom_fields {
        match field.field_type.as_str() {
            "text" | "int" | "bool" | "money" => {}
            other => {
                return Err(ValidateError::msg(format!(
                    "custom field `{}` has unsupported type `{other}`",
                    field.name
                )));
            }
        }
    }

    Ok(())
}

pub fn validate_package_value(
    value: &serde_json::Value,
) -> Result<DeclarativePackage, ValidateError> {
    let pkg: DeclarativePackage = serde_json::from_value(value.clone())
        .map_err(|err| ValidateError::msg(format!("manifest JSON: {err}")))?;
    validate_package(&pkg)?;
    Ok(pkg)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn accepts_happy_hour_shape() {
        let value = json!({
            "manifest_version": 3,
            "id": "happy.hour",
            "name": "Happy hour",
            "version": "1.0.0",
            "kernel": "^1.0",
            "tier": "declarative",
            "permissions": ["sales.price_rules.apply"],
            "price_rules": [{
                "id": "always_ten",
                "label": "10% off",
                "when": { "always": true },
                "effect": { "type": "percent_off_total", "percent": 10 }
            }]
        });
        validate_package_value(&value).expect("valid");
    }

    #[test]
    fn rejects_sandbox_tier() {
        let value = json!({
            "manifest_version": 3,
            "id": "x",
            "name": "X",
            "version": "1.0.0",
            "kernel": "^1.0",
            "tier": "sandbox",
            "permissions": []
        });
        assert!(validate_package_value(&value).is_err());
    }

    #[test]
    fn rejects_rule_without_permission() {
        let value = json!({
            "manifest_version": 3,
            "id": "happy.hour",
            "name": "Happy hour",
            "version": "1.0.0",
            "kernel": "^1.0",
            "tier": "declarative",
            "permissions": [],
            "price_rules": [{
                "id": "always_ten",
                "label": "10% off",
                "when": { "always": true },
                "effect": { "type": "percent_off_total", "percent": 10 }
            }]
        });
        assert!(validate_package_value(&value).is_err());
    }
}
