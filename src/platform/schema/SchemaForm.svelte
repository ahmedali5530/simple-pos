<script lang="ts">
  import { Field, Input, Switch } from '../../lib/ui'
  import type { JsonSchemaObject } from './types'

  interface Props {
    schema: JsonSchemaObject
    value?: Record<string, unknown>
    onChange?: (next: Record<string, unknown>) => void
    disabled?: boolean
  }

  let { schema, value = $bindable({}), onChange, disabled = false }: Props = $props()

  const properties = $derived(schema.properties ?? {})
  const required = $derived(new Set(schema.required ?? []))
  const entries = $derived(
    Object.entries(properties).sort(([a], [b]) => a.localeCompare(b)),
  )

  function setField(name: string, next: unknown) {
    value = { ...value, [name]: next }
    onChange?.(value)
  }

  function asString(name: string) {
    const raw = value[name]
    return raw == null ? '' : String(raw)
  }

  function asBool(name: string) {
    return Boolean(value[name])
  }
</script>

<div class="schema-form" data-schema-form>
  {#each entries as [name, prop] (name)}
    {@const label = prop.title ?? name}
    {@const type = prop.type ?? 'string'}
    {#if type === 'boolean' || type === 'bool'}
      <Switch
        label={required.has(name) ? `${label} *` : label}
        checked={asBool(name)}
        onchange={(checked) => {
          if (!disabled) setField(name, checked)
        }}
      />
    {:else if type === 'number' || type === 'integer' || type === 'int' || type === 'money'}
      <Field label={required.has(name) ? `${label} *` : label} hint={prop.description ?? ''}>
        <Input
          inputmode="numeric"
          {disabled}
          value={asString(name)}
          oninput={(event) => {
            if (disabled) return
            const raw = (event.currentTarget as HTMLInputElement).value
            if (raw.trim() === '') {
              setField(name, undefined)
              return
            }
            const n = Number(raw)
            setField(name, Number.isFinite(n) ? n : raw)
          }}
        />
      </Field>
    {:else}
      <Field label={required.has(name) ? `${label} *` : label} hint={prop.description ?? ''}>
        <Input
          {disabled}
          value={asString(name)}
          oninput={(event) => {
            if (!disabled) setField(name, (event.currentTarget as HTMLInputElement).value)
          }}
        />
      </Field>
    {/if}
  {/each}
  {#if entries.length === 0}
    <p class="hint">No fields in this schema.</p>
  {/if}
</div>
