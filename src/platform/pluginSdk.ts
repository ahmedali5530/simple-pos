import { request } from './http'

export type PluginSdkRequest = {
  id: string
  op: string
  args?: Record<string, unknown>
}

export type PluginSdkResponse = {
  id: string
  ok: boolean
  result?: unknown
  error?: string
}

const ALLOWED = new Set([
  'settings.get',
  'settings.put',
  'entities.list',
  'entities.get',
  'entities.upsert',
  'entities.delete',
  'kv.get',
  'kv.put',
  'kv.delete',
  'log',
])

/** Handle an allowlisted postMessage from a sandboxed plugin iframe. */
export async function handlePluginSdkMessage(
  pluginId: string,
  msg: PluginSdkRequest,
): Promise<PluginSdkResponse> {
  if (!ALLOWED.has(msg.op)) {
    return { id: msg.id, ok: false, error: `unsupported op ${msg.op}` }
  }
  try {
    const args = msg.args ?? {}
    switch (msg.op) {
      case 'log':
        console.debug(`[plugin:${pluginId}]`, args.level ?? 'info', args.message ?? '')
        return { id: msg.id, ok: true, result: null }
      case 'settings.get': {
        const result = await request(`/api/v1/platform/settings/${pluginId}`)
        return { id: msg.id, ok: true, result }
      }
      case 'settings.put': {
        await request(`/api/v1/platform/settings/${pluginId}`, {
          method: 'PUT',
          body: JSON.stringify(args.document ?? {}),
        })
        return { id: msg.id, ok: true, result: null }
      }
      case 'entities.list': {
        const entity = String(args.entity ?? '')
        const result = await request(
          `/api/v1/platform/entities/${pluginId}/${encodeURIComponent(entity)}`,
        )
        return { id: msg.id, ok: true, result }
      }
      case 'entities.get': {
        const entity = String(args.entity ?? '')
        const rowId = String(args.id ?? '')
        const result = await request(
          `/api/v1/platform/entities/${pluginId}/${encodeURIComponent(entity)}/${encodeURIComponent(rowId)}`,
        )
        return { id: msg.id, ok: true, result }
      }
      case 'entities.upsert': {
        const entity = String(args.entity ?? '')
        const result = await request(
          `/api/v1/platform/entities/${pluginId}/${encodeURIComponent(entity)}`,
          { method: 'PUT', body: JSON.stringify(args.document ?? {}) },
        )
        return { id: msg.id, ok: true, result }
      }
      case 'entities.delete': {
        const entity = String(args.entity ?? '')
        const rowId = String(args.id ?? '')
        await request(
          `/api/v1/platform/entities/${pluginId}/${encodeURIComponent(entity)}/${encodeURIComponent(rowId)}`,
          { method: 'DELETE' },
        )
        return { id: msg.id, ok: true, result: null }
      }
      case 'kv.get': {
        const key = String(args.key ?? '')
        const result = await request(
          `/api/v1/platform/kv/${pluginId}/${encodeURIComponent(key)}`,
        )
        return { id: msg.id, ok: true, result }
      }
      case 'kv.put': {
        const key = String(args.key ?? '')
        await request(`/api/v1/platform/kv/${pluginId}/${encodeURIComponent(key)}`, {
          method: 'PUT',
          body: JSON.stringify(args.value ?? null),
        })
        return { id: msg.id, ok: true, result: null }
      }
      case 'kv.delete': {
        const key = String(args.key ?? '')
        await request(`/api/v1/platform/kv/${pluginId}/${encodeURIComponent(key)}`, {
          method: 'DELETE',
        })
        return { id: msg.id, ok: true, result: null }
      }
      default:
        return { id: msg.id, ok: false, error: 'unreachable' }
    }
  } catch (error) {
    return {
      id: msg.id,
      ok: false,
      error: error instanceof Error ? error.message : 'request failed',
    }
  }
}
