<script lang="ts">
  import { request } from '../../../lib/api'
  import { toast, toastError } from '../../../lib/toast'
  import { Button, ConfirmDialog, Field, Input, Switch } from '../../../lib/ui'

  interface SwitchConsent {
    title: string
    body: string
    acknowledge?: boolean
  }

  interface PluginRow {
    id: string
    name: string
    version: string
    description?: string
    enabled: boolean
    consents?: {
      enable?: SwitchConsent | null
      disable?: SwitchConsent | null
    }
  }

  interface DeclarativeRow {
    id: string
    name: string
    version: string
    description?: string
    enabled: boolean
    permissions?: string[]
    granted_permissions?: string[]
    has_ui?: boolean
    settings_schema?: Record<string, unknown>
  }

  let plugins = $state<PluginRow[]>([])
  let declarative = $state<DeclarativeRow[]>([])
  let sandbox = $state<DeclarativeRow[]>([])
  let query = $state('')
  let tokenName = $state('')
  let tokenResult = $state('')
  let pending = $state('')
  let prompt = $state<{ plugin: PluginRow; enabled: boolean; consent: SwitchConsent } | null>(null)
  let accepted = $state(false)
  let permissionPrompt = $state<{
    kind: 'decl' | 'sandbox'
    pkg: DeclarativeRow
    permissions: string[]
  } | null>(null)

  const visible = $derived.by(() => {
    const needle = query.trim().toLowerCase()
    if (!needle) return plugins
    return plugins.filter((plugin) =>
      [plugin.name, plugin.id, plugin.description ?? ''].some((part) =>
        part.toLowerCase().includes(needle),
      ),
    )
  })

  const visibleDecl = $derived.by(() => {
    const needle = query.trim().toLowerCase()
    if (!needle) return declarative
    return declarative.filter((pkg) =>
      [pkg.name, pkg.id, pkg.description ?? ''].some((part) =>
        part.toLowerCase().includes(needle),
      ),
    )
  })

  const visibleSandbox = $derived.by(() => {
    const needle = query.trim().toLowerCase()
    if (!needle) return sandbox
    return sandbox.filter((pkg) =>
      [pkg.name, pkg.id, pkg.description ?? ''].some((part) =>
        part.toLowerCase().includes(needle),
      ),
    )
  })

  $effect(() => {
    request<{
      available?: PluginRow[]
      declarative_available?: DeclarativeRow[]
      sandbox_available?: DeclarativeRow[]
    }>('/api/v1/platform/manifest')
      .then((body) => {
        plugins = body.available ?? []
        declarative = body.declarative_available ?? []
        sandbox = body.sandbox_available ?? []
      })
      .catch((error: unknown) => {
        toastError(error, 'Could not load plugins.')
      })
  })

  function consentFor(plugin: PluginRow, enabled: boolean) {
    const consent = enabled ? plugin.consents?.enable : plugin.consents?.disable
    return consent?.title && consent.body ? consent : null
  }

  function toggle(plugin: PluginRow) {
    const enabled = !plugin.enabled
    const consent = consentFor(plugin, enabled)
    if (consent) {
      accepted = false
      prompt = { plugin, enabled, consent }
      return
    }
    apply(plugin, enabled)
  }

  function dismiss() {
    prompt = null
    accepted = false
  }

  async function confirm() {
    const current = prompt
    if (!current) return
    if (current.consent.acknowledge && !accepted) return
    prompt = null
    accepted = false
    await apply(current.plugin, current.enabled)
  }

  async function apply(plugin: PluginRow, enabled: boolean) {
    pending = plugin.id
    try {
      await request(`/api/v1/platform/plugins/${plugin.id}`, {
        method: 'PUT',
        body: JSON.stringify({ enabled }),
      })
      plugin.enabled = enabled
      window.dispatchEvent(new Event('plugins-changed'))
      toast.success(enabled ? `${plugin.name} is on.` : `${plugin.name} is off.`)
    } catch (error) {
      toastError(error, 'Could not update the plugin.')
    } finally {
      pending = ''
    }
  }

  function permissionsToGrant(pkg: DeclarativeRow) {
    const current = new Set(pkg.granted_permissions ?? [])
    return (pkg.permissions ?? []).filter((p) => !current.has(p))
  }

  function toggleDecl(pkg: DeclarativeRow) {
    const enabled = !pkg.enabled
    if (enabled) {
      const added = permissionsToGrant(pkg)
      if (added.length) {
        permissionPrompt = { kind: 'decl', pkg, permissions: added }
        return
      }
    }
    void applyDecl(pkg, enabled)
  }

  function toggleSandbox(pkg: DeclarativeRow) {
    const enabled = !pkg.enabled
    if (enabled) {
      const added = permissionsToGrant(pkg)
      if (added.length) {
        permissionPrompt = { kind: 'sandbox', pkg, permissions: added }
        return
      }
    }
    void applySandbox(pkg, enabled)
  }

  async function confirmPermissions() {
    const current = permissionPrompt
    if (!current) return
    permissionPrompt = null
    if (current.kind === 'decl') await applyDecl(current.pkg, true)
    else await applySandbox(current.pkg, true)
  }

  async function applyDecl(pkg: DeclarativeRow, enabled: boolean) {
    pending = `decl:${pkg.id}`
    try {
      await request(`/api/v1/platform/declarative/${pkg.id}`, {
        method: 'PUT',
        body: JSON.stringify({
          enabled,
          granted_permissions: enabled ? (pkg.permissions ?? []) : [],
        }),
      })
      pkg.enabled = enabled
      pkg.granted_permissions = enabled ? (pkg.permissions ?? []) : []
      window.dispatchEvent(new Event('plugins-changed'))
      toast.success(enabled ? `${pkg.name} is on.` : `${pkg.name} is off.`)
    } catch (error) {
      toastError(error, 'Could not update the package.')
    } finally {
      pending = ''
    }
  }

  async function applySandbox(pkg: DeclarativeRow, enabled: boolean) {
    pending = `sandbox:${pkg.id}`
    try {
      await request(`/api/v1/platform/sandbox/${pkg.id}`, {
        method: 'PUT',
        body: JSON.stringify({
          enabled,
          granted_permissions: enabled ? (pkg.permissions ?? []) : [],
        }),
      })
      pkg.enabled = enabled
      pkg.granted_permissions = enabled ? (pkg.permissions ?? []) : []
      window.dispatchEvent(new Event('plugins-changed'))
      toast.success(enabled ? `${pkg.name} is on.` : `${pkg.name} is off.`)
    } catch (error) {
      toastError(error, 'Could not update the sandbox package.')
    } finally {
      pending = ''
    }
  }

  let registry = $state<{ id?: string; version?: string; path?: string }[]>([])
  let registryBusy = $state('')

  async function loadRegistry() {
    try {
      const body = await request<{ packages?: typeof registry }>('/api/v1/platform/registry')
      registry = body.packages ?? []
    } catch {
      registry = []
    }
  }

  $effect(() => {
    void loadRegistry()
  })

  async function installFromRegistry(row: { id?: string; version?: string }) {
    if (!row.id || !row.version) return
    registryBusy = `${row.id}@${row.version}`
    try {
      await request('/api/v1/platform/registry/install', {
        method: 'POST',
        body: JSON.stringify({ id: row.id, version: row.version }),
      })
      toast.success(`Installed ${row.id}@${row.version} (disabled until you grant permissions).`)
      window.dispatchEvent(new Event('plugins-changed'))
    } catch (error) {
      toastError(error, 'Registry install failed.')
    } finally {
      registryBusy = ''
    }
  }

  let uploadBusy = $state(false)

  async function uploadChaska(event: Event) {
    const input = event.currentTarget as HTMLInputElement
    const file = input.files?.[0]
    if (!file) return
    uploadBusy = true
    try {
      const body = new FormData()
      body.append('file', file, file.name)
      const result = await request<{ upload?: { manifest?: { id?: string; version?: string } } }>(
        '/api/v1/platform/registry/upload',
        { method: 'POST', body },
      )
      const id = result.upload?.manifest?.id ?? file.name
      toast.success(`Uploaded ${id} (disabled — grant permissions, then turn On).`)
      await loadRegistry()
      window.dispatchEvent(new Event('plugins-changed'))
    } catch (error) {
      toastError(error, 'Upload failed.')
    } finally {
      uploadBusy = false
      input.value = ''
    }
  }

  async function createToken() {
    if (!tokenName.trim()) {
      toast.error('Enter a token name.')
      return
    }
    try {
      const result = await request<{ token: string; id: number }>('/api/v1/platform/tokens', {
        method: 'POST',
        body: JSON.stringify({
          name: tokenName.trim(),
          permissions: ['catalog.read', 'inventory.read', 'pos.read', 'reports.read', 'cash.read'],
          allow_destructive: false,
        }),
      })
      tokenResult = result.token
      toast.success('Token created. Copy it now; it will not be shown again.')
    } catch (error) {
      toastError(error, 'Could not create token.')
    }
  }
</script>

<section class="place">
  <h2>Plugins</h2>
  <p class="hint">Turn a plugin off without deleting its data. A plugin stays off while something else still needs it.</p>
  <Input
    type="search"
    placeholder="Search plugins"
    aria-label="Search plugins"
    bind:value={query}
    class="mt-3 mb-5"
  />
  <ul class="plugin-list">
    {#each visible as plugin (plugin.id)}
      <li>
        <div class="plugin-copy">
          <div class="flex gap-5 items-center">
            <strong>{plugin.name}</strong>
            <span class="hint mt-0">{plugin.id} · v{plugin.version}</span>
          </div>
          {#if plugin.description}
            <p class="hint">{plugin.description}</p>
          {/if}
        </div>
        <Button variant={plugin.enabled ? 'primary' : 'secondary'} size="sm" disabled={pending === plugin.id} onclick={() => toggle(plugin)}>
          {plugin.enabled ? 'On' : 'Off'}
        </Button>
      </li>
    {:else}
      <li class="empty">
        <p class="hint">{query.trim() ? 'No plugins match that search.' : 'No plugins available.'}</p>
      </li>
    {/each}
  </ul>

  <h2>Declarative packages</h2>
  <p class="hint">
    Data-only packages (price rules, fields, templates). Install with
    <code>cargo xtask plugins install-decl</code> — no code runs.
  </p>
  <ul class="plugin-list">
    {#each visibleDecl as pkg (pkg.id)}
      <li>
        <div class="plugin-copy">
          <div class="flex gap-5 items-center">
            <strong>{pkg.name}</strong>
            <span class="hint mt-0">{pkg.id} · v{pkg.version}</span>
          </div>
          {#if pkg.description}
            <p class="hint">{pkg.description}</p>
          {/if}
          {#if pkg.permissions?.length}
            <p class="hint">Permissions: {pkg.permissions.join(', ')}</p>
          {/if}
        </div>
        <Button
          variant={pkg.enabled ? 'primary' : 'secondary'}
          size="sm"
          disabled={pending === `decl:${pkg.id}`}
          onclick={() => toggleDecl(pkg)}
        >
          {pkg.enabled ? 'On' : 'Off'}
        </Button>
      </li>
    {:else}
      <li class="empty">
        <p class="hint">
          {query.trim()
            ? 'No declarative packages match that search.'
            : 'No declarative packages installed.'}
        </p>
      </li>
    {/each}
  </ul>

  <h2>Sandbox packages</h2>
  <p class="hint">
    Tier B WASM/native guests (<code>cargo xtask plugins install-wasm</code>). Sale hooks and
    sandboxed UI run here via the host bill pipeline and iframe SDK.
  </p>
  <ul class="plugin-list">
    {#each visibleSandbox as pkg (pkg.id)}
      <li>
        <div class="plugin-copy">
          <div class="flex gap-5 items-center">
            <strong>{pkg.name}</strong>
            <span class="hint mt-0">{pkg.id} · v{pkg.version}</span>
          </div>
          {#if pkg.description}
            <p class="hint">{pkg.description}</p>
          {/if}
          <p class="hint">
            {#if pkg.has_ui}
              <a href={`/settings/plugin-ui/${pkg.id}`}>Open UI</a>
              {' · '}
            {/if}
            <a href={`/settings/schema/${pkg.id}`}>Schema settings</a>
          </p>
        </div>
        <Button
          variant={pkg.enabled ? 'primary' : 'secondary'}
          size="sm"
          disabled={pending === `sandbox:${pkg.id}`}
          onclick={() => toggleSandbox(pkg)}
        >
          {pkg.enabled ? 'On' : 'Off'}
        </Button>
      </li>
    {:else}
      <li class="empty">
        <p class="hint">
          {query.trim()
            ? 'No sandbox packages match that search.'
            : 'No sandbox packages installed.'}
        </p>
      </li>
    {/each}
  </ul>

  <h2>Package registry</h2>
  <p class="hint">
    Signed <code>.chaska</code> archives under <code>packages/registry/</code>. Upload or install
    leaves the package disabled until permissions are granted (no API restart).
  </p>
  <div class="sheet-actions">
    <label class="hint">
      Upload <code>.chaska</code>
      <input
        type="file"
        accept=".chaska,application/zip"
        disabled={uploadBusy}
        onchange={uploadChaska}
      />
    </label>
  </div>
  <ul class="plugin-list">
    {#each registry as row (row.path ?? `${row.id}@${row.version}`)}
      <li>
        <div class="plugin-copy">
          <strong>{row.id}</strong>
          <span class="hint mt-0">v{row.version}</span>
        </div>
        <Button
          size="sm"
          variant="secondary"
          disabled={registryBusy === `${row.id}@${row.version}`}
          onclick={() => installFromRegistry(row)}
        >
          Install
        </Button>
      </li>
    {:else}
      <li class="empty"><p class="hint">No signed packages in the registry yet.</p></li>
    {/each}
  </ul>

  <h2>API tokens</h2>
  <p class="hint">Tokens for AI agents and integrations. Destructive capabilities stay off by default.</p>
  <Field label="Name"><Input bind:value={tokenName} /></Field>
  <div class="sheet-actions">
    <Button onclick={createToken}>Create token</Button>
  </div>
  {#if tokenResult}
    <p class="hint"><code>{tokenResult}</code></p>
  {/if}
</section>

{#if prompt}
  <div
    class="sheet-backdrop"
    role="presentation"
    onclick={dismiss}
    onkeydown={(event) => {
      if (event.key === 'Escape') dismiss()
    }}
  >
    <div
      class="sheet"
      role="dialog"
      aria-modal="true"
      aria-labelledby="plugin-consent-title"
      tabindex="-1"
      onclick={(event) => event.stopPropagation()}
      onkeydown={(event) => event.stopPropagation()}
    >
      <h2 id="plugin-consent-title">{prompt.consent.title}</h2>
      <p class="hint">{prompt.consent.body}</p>
      {#if prompt.consent.acknowledge}
        <Switch bind:checked={accepted} label="I understand and agree" />
      {/if}
      <div class="sheet-actions">
        <Button variant="secondary" onclick={dismiss}>Cancel</Button>
        <Button disabled={prompt.consent.acknowledge && !accepted} onclick={confirm}>
          {prompt.enabled ? 'Turn on' : 'Turn off'}
        </Button>
      </div>
    </div>
  </div>
{/if}

{#if permissionPrompt}
  <ConfirmDialog
    title={`Grant permissions for ${permissionPrompt.pkg.name}?`}
    message={`This package needs new access: ${permissionPrompt.permissions.join(', ')}. Grant these before turning it on.`}
    confirmLabel="Grant and turn on"
    busy={pending.startsWith('decl:') || pending.startsWith('sandbox:')}
    onCancel={() => {
      if (!pending) permissionPrompt = null
    }}
    onConfirm={() => void confirmPermissions()}
  />
{/if}
