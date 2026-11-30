<script lang="ts">
  import { request } from '../../../lib/api'
  import { toastError } from '../../../lib/toast'
  import { location } from '../../../platform/route.svelte'
  import PluginFrame from '../../../platform/PluginFrame.svelte'

  let pluginId = $derived(
    location.path.replace(/^\/settings\/plugin-ui\/?/, '').split('/')[0] ||
      new URLSearchParams(location.search || '').get('id') ||
      '',
  )
  let packages = $state<{ id: string; name: string; has_ui?: boolean; enabled: boolean }[]>([])

  $effect(() => {
    request<{ sandbox_available?: typeof packages }>('/api/v1/platform/manifest')
      .then((body) => {
        packages = (body.sandbox_available ?? []).filter((row) => row.has_ui || row.enabled)
      })
      .catch((error: unknown) => toastError(error, 'Could not load sandbox packages.'))
  })

  const selected = $derived(pluginId || packages.find((p) => p.has_ui)?.id || packages[0]?.id || '')
</script>

<section class="place">
  <h2>Sandbox plugin UI</h2>
  <p class="hint">
    Iframe-hosted UI from <code>packages/wasm/&lt;id&gt;/ui/</code>. Plugin code never enters the shell
    JS context.
  </p>
  {#if packages.length}
    <label class="field">
      Package
      <select
        class="input"
        value={selected}
        onchange={(event) => {
          const id = (event.currentTarget as HTMLSelectElement).value
          history.replaceState(null, '', `/settings/plugin-ui/${id}`)
          location.path = `/settings/plugin-ui/${id}`
        }}
      >
        {#each packages as pkg (pkg.id)}
          <option value={pkg.id}>{pkg.name} ({pkg.id})</option>
        {/each}
      </select>
    </label>
  {/if}
  {#if selected}
    <PluginFrame pluginId={selected} title={`${selected} UI`} />
  {:else}
    <p class="hint">No sandbox package with UI is installed.</p>
  {/if}
</section>
