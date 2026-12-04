//! Tenant resolution for platform routes.
//!
//! Single-tenant deploys keep `TenantId::DEFAULT`. Set `CHASKA_TENANT_ID` (UUID) to
//! target another tenant for sync/install without baking DEFAULT into every handler.

use platform_kernel::context::TenantId;
use uuid::Uuid;

pub fn request_tenant() -> TenantId {
    if let Ok(raw) = std::env::var("CHASKA_TENANT_ID") {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            if let Ok(id) = Uuid::parse_str(trimmed) {
                return TenantId(id);
            }
            tracing::warn!(value = %trimmed, "CHASKA_TENANT_ID is not a UUID; using DEFAULT");
        }
    }
    TenantId::DEFAULT
}
