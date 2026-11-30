-- Phase 8: sandbox WASM packages + thin host entity rows.

CREATE TABLE IF NOT EXISTS sandbox_packages (
    tenant_id uuid NOT NULL REFERENCES tenants (id),
    package_id TEXT NOT NULL,
    version TEXT NOT NULL,
    enabled BOOLEAN NOT NULL DEFAULT FALSE,
    granted_permissions JSONB NOT NULL DEFAULT '[]'::jsonb,
    manifest JSONB NOT NULL,
    wasm_path TEXT NOT NULL DEFAULT '',
    installed_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (tenant_id, package_id)
);

ALTER TABLE sandbox_packages ENABLE ROW LEVEL SECURITY;
ALTER TABLE sandbox_packages FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation_restrictive ON sandbox_packages;
DROP POLICY IF EXISTS tenant_isolation_permissive ON sandbox_packages;
CREATE POLICY tenant_isolation_restrictive ON sandbox_packages AS RESTRICTIVE FOR ALL TO PUBLIC
  USING (tenant_id = current_setting('app.tenant_id', true)::uuid)
  WITH CHECK (tenant_id = current_setting('app.tenant_id', true)::uuid);
CREATE POLICY tenant_isolation_permissive ON sandbox_packages AS PERMISSIVE FOR ALL TO PUBLIC
  USING (tenant_id = current_setting('app.tenant_id', true)::uuid)
  WITH CHECK (tenant_id = current_setting('app.tenant_id', true)::uuid);

CREATE TABLE IF NOT EXISTS plugin_entity_rows (
    tenant_id uuid NOT NULL REFERENCES tenants (id),
    plugin_id TEXT NOT NULL,
    entity TEXT NOT NULL,
    id TEXT NOT NULL,
    document JSONB NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (tenant_id, plugin_id, entity, id)
);

CREATE INDEX IF NOT EXISTS plugin_entity_rows_plugin_entity_idx
  ON plugin_entity_rows (tenant_id, plugin_id, entity);

ALTER TABLE plugin_entity_rows ENABLE ROW LEVEL SECURITY;
ALTER TABLE plugin_entity_rows FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation_restrictive ON plugin_entity_rows;
DROP POLICY IF EXISTS tenant_isolation_permissive ON plugin_entity_rows;
CREATE POLICY tenant_isolation_restrictive ON plugin_entity_rows AS RESTRICTIVE FOR ALL TO PUBLIC
  USING (tenant_id = current_setting('app.tenant_id', true)::uuid)
  WITH CHECK (tenant_id = current_setting('app.tenant_id', true)::uuid);
CREATE POLICY tenant_isolation_permissive ON plugin_entity_rows AS PERMISSIVE FOR ALL TO PUBLIC
  USING (tenant_id = current_setting('app.tenant_id', true)::uuid)
  WITH CHECK (tenant_id = current_setting('app.tenant_id', true)::uuid);
