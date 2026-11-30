<script lang="ts">
  import { Button } from '../../lib/ui'
  import { request } from '../http'
  import { toast, toastError } from '../../lib/toast'
  import { location } from '../route.svelte'
  import SchemaForm from './SchemaForm.svelte'
  import type { JsonSchemaObject } from './types'

  let pluginId = $derived(
    location.path.replace(/^\/settings\/schema\//, '').split('/')[0] || '',
  )
  let schema = $state<JsonSchemaObject>({ type: 'object', properties: {} })
  let value = $state<Record<string, unknown>>({})
  let loading = $state(true)
  let saving = $state(false)

  $effect(() => {
    const id = pluginId
    if (!id) return
    loading = true
    Promise.all([
      request<Record<string, unknown>>(`/api/v1/platform/settings/${id}`),
      request<{
        available?: { id: string; settings_schema?: JsonSchemaObject }[]
        sandbox_available?: { id: string; settings_schema?: JsonSchemaObject }[]
      }>('/api/v1/platform/manifest'),
    ])
      .then(([settings, manifest]) => {
        value = settings ?? {}
        const fromTierA = manifest.available?.find((row) => row.id === id)?.settings_schema
        const fromSandbox = manifest.sandbox_available?.find((row) => row.id === id)
          ?.settings_schema
        schema = fromTierA ?? fromSandbox ?? { type: 'object', properties: {} }
      })
      .catch((error: unknown) => toastError(error, 'Could not load settings.'))
      .finally(() => {
        loading = false
      })
  })

  async function save() {
    if (!pluginId) return
    saving = true
    try {
      await request(`/api/v1/platform/settings/${pluginId}`, {
        method: 'PUT',
        body: JSON.stringify(value),
      })
      toast.success('Settings saved.')
    } catch (error) {
      toastError(error, 'Could not save settings.')
    } finally {
      saving = false
    }
  }
</script>

<section class="place">
  <h2>{pluginId || 'Schema'} settings</h2>
  <p class="hint">Schema-driven settings rendered by the shell (Phase 10).</p>
  {#if !pluginId}
    <p class="hint">Open <code>/settings/schema/&#123;pluginId&#125;</code> (from Plugins for sandbox packages).</p>
  {:else if loading}
    <p class="hint">Loading…</p>
  {:else}
    <SchemaForm {schema} bind:value />
    <div class="sheet-actions">
      <Button disabled={saving} onclick={save}>
        {saving ? 'Saving…' : 'Save'}
      </Button>
    </div>
  {/if}
</section>
