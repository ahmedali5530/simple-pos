<script lang="ts">
  import { onMount } from 'svelte'
  import { handlePluginSdkMessage, type PluginSdkRequest } from './pluginSdk'

  interface Props {
    pluginId: string
    title?: string
  }

  let { pluginId, title = 'Plugin UI' }: Props = $props()
  let frame = $state<HTMLIFrameElement | null>(null)

  const src = $derived(`/plugin-ui/${encodeURIComponent(pluginId)}/index.html`)

  onMount(() => {
    function onMessage(event: MessageEvent) {
      if (event.source !== frame?.contentWindow) return
      // allow-scripts without allow-same-origin → opaque origin ("null")
      if (event.origin !== window.location.origin && event.origin !== 'null') return
      const data = event.data as PluginSdkRequest | null
      if (!data || typeof data !== 'object' || typeof data.id !== 'string' || typeof data.op !== 'string') {
        return
      }
      void handlePluginSdkMessage(pluginId, data).then((response) => {
        // Opaque sandboxed frames cannot be addressed by a concrete origin.
        frame?.contentWindow?.postMessage(response, '*')
      })
    }
    window.addEventListener('message', onMessage)
    return () => window.removeEventListener('message', onMessage)
  })
</script>

<iframe
  bind:this={frame}
  class="plugin-frame"
  title={title}
  src={src}
  sandbox="allow-scripts"
  referrerpolicy="no-referrer"
></iframe>

<style>
  .plugin-frame {
    width: 100%;
    min-height: 28rem;
    border: 1px solid color-mix(in oklab, CanvasText 14%, transparent);
    border-radius: 0.5rem;
    background: Canvas;
  }
</style>
