//! Declarative packages: validate manifests and host-evaluate recipes (no foreign code).

mod package;
mod price;
mod validate;

pub use package::{
    CustomField, DeclarativePackage, FailurePolicy, PackageMeta, PriceRule, PriceRuleEffect,
    PriceRuleWhen, PrintTemplate, ReportDefinition, DECLARATIVE_PERMISSION_PRICE_RULES,
};
pub use price::{
    apply_price_rules, ApplyOutcome, BillDraftLine, PriceAdjustment, PriceRuleContext,
};
pub use validate::{validate_package, validate_package_value, ValidateError};
