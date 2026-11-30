<script lang="ts">
  import { request } from '../../../lib/api'
  import { toast, toastError } from '../../../lib/toast'
  import { Button, ConfirmDialog, Field, Input, Textarea } from '../../../lib/ui'

  type DraftRow = {
    id: string
    name: string
    version?: string
    description?: string
    status: 'staged' | 'installed'
    enabled?: boolean | null
    path?: string
  }

  let goal = $state('Always-on 10% off total for happy hour.')
  let id = $state('builder_happy')
  let name = $state('Builder happy hour')
  let summary = $state('')
  let manifest = $state('')
  let report = $state('')
  let busy = $state('')
  let drafts = $state<DraftRow[]>([])
  let pendingDiscard = $state<DraftRow | null>(null)

  async function refreshDrafts() {
    try {
      const body = await request<{ drafts?: DraftRow[] }>('/api/v1/platform/builder/drafts')
      drafts = body.drafts ?? []
    } catch {
      drafts = []
    }
  }

  $effect(() => {
    void refreshDrafts()
  })

  async function complete() {
    busy = 'complete'
    try {
      const body = await request<{ summary: string; manifest: unknown }>(
        '/api/v1/platform/builder/complete',
        {
          method: 'POST',
          body: JSON.stringify({ goal, id, name, code_hooks: false }),
        },
      )
      summary = body.summary
      manifest = JSON.stringify(body.manifest, null, 2)
      toast.success('Draft ready.')
    } catch (error) {
      toastError(error, 'Could not complete draft.')
    } finally {
      busy = ''
    }
  }

  async function stage() {
    busy = 'stage'
    try {
      const parsed = JSON.parse(manifest)
      if (typeof parsed.id === 'string' && parsed.id.trim()) id = parsed.id.trim()
      if (typeof parsed.name === 'string' && parsed.name.trim()) name = parsed.name.trim()
      if (typeof parsed.description === 'string') goal = parsed.description
      const body = await request<{ path: string }>('/api/v1/platform/builder/stage', {
        method: 'POST',
        body: JSON.stringify({ manifest: parsed }),
      })
      report = `Staged at ${body.path}`
      toast.success('Staged — you can leave and reload it later from Saved drafts.')
      await refreshDrafts()
    } catch (error) {
      toastError(error, 'Could not stage.')
    } finally {
      busy = ''
    }
  }

  async function dryRun() {
    busy = 'dry'
    try {
      const body = await request<unknown>('/api/v1/platform/builder/dry-run', {
        method: 'POST',
        body: JSON.stringify({ id }),
      })
      report = JSON.stringify(body, null, 2)
      toast.success('Dry-run finished.')
    } catch (error) {
      toastError(error, 'Dry-run failed.')
    } finally {
      busy = ''
    }
  }

  async function approve() {
    busy = 'approve'
    try {
      const body = await request<unknown>('/api/v1/platform/builder/approve', {
        method: 'POST',
        body: JSON.stringify({ id }),
      })
      report = JSON.stringify(body, null, 2)
      toast.success('Approved — still Off. Open Plugins and enable it.')
      window.dispatchEvent(new Event('plugins-changed'))
      await refreshDrafts()
    } catch (error) {
      toastError(error, 'Approve failed.')
    } finally {
      busy = ''
    }
  }

  async function rollback() {
    busy = 'rollback'
    try {
      const body = await request<unknown>('/api/v1/platform/builder/rollback', {
        method: 'POST',
        body: JSON.stringify({ id }),
      })
      report = JSON.stringify(body, null, 2)
      toast.success('Rolled back.')
      window.dispatchEvent(new Event('plugins-changed'))
      await refreshDrafts()
    } catch (error) {
      toastError(error, 'Rollback failed.')
    } finally {
      busy = ''
    }
  }

  async function openDraft(row: DraftRow) {
    busy = `open:${row.status}:${row.id}`
    try {
      const body = await request<{
        manifest: unknown
        summary: string
        goal?: string
        name?: string
        id: string
      }>(`/api/v1/platform/builder/drafts/${row.status}/${encodeURIComponent(row.id)}`)
      id = body.id
      name = body.name ?? row.name
      goal = typeof body.goal === 'string' ? body.goal : (row.description ?? goal)
      summary = body.summary
      manifest = JSON.stringify(body.manifest, null, 2)
      report = `Loaded ${row.status} draft ${row.id}`
      toast.success(`Loaded ${row.name}. Edit, then Stage again.`)
    } catch (error) {
      toastError(error, 'Could not load draft.')
    } finally {
      busy = ''
    }
  }

  function askDiscard(row: DraftRow) {
    pendingDiscard = row
  }

  async function confirmDiscard() {
    const row = pendingDiscard
    if (!row) return
    const label = row.status === 'staged' ? 'staged draft' : 'installed package'
    busy = `discard:${row.status}:${row.id}`
    try {
      await request(`/api/v1/platform/builder/drafts/${row.status}/${encodeURIComponent(row.id)}`, {
        method: 'DELETE',
      })
      toast.success(`Discarded ${label}.`)
      if (id === row.id) {
        summary = ''
        manifest = ''
        report = ''
      }
      pendingDiscard = null
      window.dispatchEvent(new Event('plugins-changed'))
      await refreshDrafts()
    } catch (error) {
      toastError(error, 'Could not discard.')
    } finally {
      busy = ''
    }
  }
</script>

<section class="place">
  <h2>Plugin builder</h2>
  <p class="hint">
    Draft → Stage (saved on disk) → Dry-run → <strong>Approve</strong> → Plugins → On. Leave anytime:
    staged and installed packages reappear under <strong>Saved drafts</strong> so you can edit or
    discard them. LLM drafts when <code>CHASKA_BUILDER_LLM_URL</code> is set.
  </p>

  <h3>Saved drafts</h3>
  {#if drafts.length === 0}
    <p class="hint">No staged or installed builder packages yet.</p>
  {:else}
    <ul class="plugin-list">
      {#each drafts as row (`${row.status}:${row.id}`)}
        <li>
          <div class="plugin-copy">
            <div class="flex gap-5 items-center">
              <strong>{row.name}</strong>
              <span class="hint mt-0">
                {row.id} · {row.status}{#if row.status === 'installed'}
                  · {row.enabled ? 'On' : 'Off'}
                {/if}
              </span>
            </div>
            {#if row.description}
              <p class="hint">{row.description}</p>
            {/if}
          </div>
          <div class="sheet-actions">
            <Button
              size="sm"
              variant="secondary"
              disabled={!!busy}
              onclick={() => openDraft(row)}
            >
              Open
            </Button>
            <Button
              size="sm"
              variant="ghost"
              disabled={!!busy}
              onclick={() => askDiscard(row)}
            >
              Discard
            </Button>
          </div>
        </li>
      {/each}
    </ul>
  {/if}

  {#if pendingDiscard}
    <ConfirmDialog
      title={pendingDiscard.status === 'installed' ? 'Remove package?' : 'Discard draft?'}
      message={pendingDiscard.status === 'installed'
        ? `Remove installed package “${pendingDiscard.name}” from disk and Plugins? This cannot be undone.`
        : `Discard staged draft “${pendingDiscard.name}”?`}
      confirmLabel={pendingDiscard.status === 'installed' ? 'Remove' : 'Discard'}
      danger
      busy={busy.startsWith('discard:')}
      onCancel={() => {
        if (!busy.startsWith('discard:')) pendingDiscard = null
      }}
      onConfirm={() => void confirmDiscard()}
    />
  {/if}

  <h3>Editor</h3>
  <Field label="Goal"><Textarea bind:value={goal} rows={3} /></Field>
  <Field label="Package id"><Input bind:value={id} /></Field>
  <Field label="Name"><Input bind:value={name} /></Field>
  <div class="sheet-actions">
    <Button disabled={!!busy} onclick={complete}>Draft from goal</Button>
    <Button variant="secondary" disabled={!!busy || !manifest} onclick={stage}>Stage</Button>
    <Button variant="secondary" disabled={!!busy} onclick={dryRun}>Dry-run</Button>
    <Button variant="secondary" disabled={!!busy} onclick={approve}>Approve</Button>
    <Button variant="ghost" disabled={!!busy} onclick={rollback}>Rollback</Button>
  </div>
  {#if summary}
    <p class="hint"><strong>Summary:</strong> {summary}</p>
  {/if}
  {#if manifest}
    <Field label="Manifest"><Textarea bind:value={manifest} rows={16} /></Field>
  {/if}
  {#if report}
    <pre class="hint">{report}</pre>
  {/if}
</section>
