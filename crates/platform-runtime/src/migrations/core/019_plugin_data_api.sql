-- Phase 9: plugin KV store, schema registry, custom-field bag on catalog items.

CREATE TABLE IF NOT EXISTS plugin_kv (
    tenant_id uuid NOT NULL REFERENCES tenants (id),
    plugin_id TEXT NOT NULL,
    key TEXT NOT NULL,
    value JSONB NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (tenant_id, plugin_id, key)
);

CREATE INDEX IF NOT EXISTS plugin_kv_plugin_idx
  ON plugin_kv (tenant_id, plugin_id);

ALTER TABLE plugin_kv ENABLE ROW LEVEL SECURITY;
ALTER TABLE plugin_kv FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation_restrictive ON plugin_kv;
DROP POLICY IF EXISTS tenant_isolation_permissive ON plugin_kv;
CREATE POLICY tenant_isolation_restrictive ON plugin_kv AS RESTRICTIVE FOR ALL TO PUBLIC
  USING (tenant_id = current_setting('app.tenant_id', true)::uuid)
  WITH CHECK (tenant_id = current_setting('app.tenant_id', true)::uuid);
CREATE POLICY tenant_isolation_permissive ON plugin_kv AS PERMISSIVE FOR ALL TO PUBLIC
  USING (tenant_id = current_setting('app.tenant_id', true)::uuid)
  WITH CHECK (tenant_id = current_setting('app.tenant_id', true)::uuid);

CREATE TABLE IF NOT EXISTS plugin_data_schemas (
    plugin_id TEXT PRIMARY KEY,
    schema_name TEXT NOT NULL UNIQUE,
    role_name TEXT NOT NULL UNIQUE,
    entities JSONB NOT NULL DEFAULT '[]'::jsonb,
    provisioned_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

ALTER TABLE items ADD COLUMN IF NOT EXISTS extras JSONB NOT NULL DEFAULT '{}'::jsonb;
