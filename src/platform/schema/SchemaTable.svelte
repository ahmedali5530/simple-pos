<script lang="ts">
  import type { JsonSchemaObject } from './types'

  interface Props {
    schema: JsonSchemaObject
    rows: Record<string, unknown>[]
    empty?: string
  }

  let { schema, rows, empty = 'No rows.' }: Props = $props()

  const columns = $derived(
    Object.entries(schema.properties ?? {}).map(([key, prop]) => ({
      key,
      label: prop.title ?? key,
    })),
  )
</script>

{#if rows.length === 0}
  <p class="hint">{empty}</p>
{:else}
  <div class="schema-table-wrap">
    <table class="schema-table">
      <thead>
        <tr>
          {#each columns as col (col.key)}
            <th>{col.label}</th>
          {/each}
        </tr>
      </thead>
      <tbody>
        {#each rows as row, index (index)}
          <tr>
            {#each columns as col (col.key)}
              <td>{row[col.key] == null ? '' : String(row[col.key])}</td>
            {/each}
          </tr>
        {/each}
      </tbody>
    </table>
  </div>
{/if}

<style>
  .schema-table-wrap {
    overflow: auto;
  }
  .schema-table {
    width: 100%;
    border-collapse: collapse;
    font-size: 0.9rem;
  }
  .schema-table th,
  .schema-table td {
    text-align: left;
    padding: 0.4rem 0.6rem;
    border-bottom: 1px solid color-mix(in oklab, CanvasText 12%, transparent);
  }
</style>
