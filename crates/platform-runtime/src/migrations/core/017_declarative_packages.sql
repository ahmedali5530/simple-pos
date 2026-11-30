-- Phase 7: host-interpreted declarative packages (no foreign code).

CREATE TABLE IF NOT EXISTS declarative_packages (
    tenant_id uuid NOT NULL REFERENCES tenants (id),
    package_id TEXT NOT NULL,
    version TEXT NOT NULL,
    enabled BOOLEAN NOT NULL DEFAULT FALSE,
    granted_permissions JSONB NOT NULL DEFAULT '[]'::jsonb,
    manifest JSONB NOT NULL,
    installed_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (tenant_id, package_id)
);

ALTER TABLE declarative_packages ENABLE ROW LEVEL SECURITY;
ALTER TABLE declarative_packages FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation_restrictive ON declarative_packages;
DROP POLICY IF EXISTS tenant_isolation_permissive ON declarative_packages;
CREATE POLICY tenant_isolation_restrictive ON declarative_packages AS RESTRICTIVE FOR ALL TO PUBLIC
  USING (tenant_id = current_setting('app.tenant_id', true)::uuid)
  WITH CHECK (tenant_id = current_setting('app.tenant_id', true)::uuid);
CREATE POLICY tenant_isolation_permissive ON declarative_packages AS PERMISSIVE FOR ALL TO PUBLIC
  USING (tenant_id = current_setting('app.tenant_id', true)::uuid)
  WITH CHECK (tenant_id = current_setting('app.tenant_id', true)::uuid);
