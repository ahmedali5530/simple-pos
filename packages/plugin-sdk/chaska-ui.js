/** Guest helper for sandboxed plugin UI (Phase 10). Load from the shell origin. */
;(function (global) {
  const pending = new Map()
  let seq = 0

  global.addEventListener('message', function (event) {
    const data = event.data
    if (!data || typeof data !== 'object' || typeof data.id !== 'string') return
    const wait = pending.get(data.id)
    if (!wait) return
    pending.delete(data.id)
    if (data.ok) wait.resolve(data.result)
    else wait.reject(new Error(data.error || 'request failed'))
  })

  function call(op, args) {
    return new Promise(function (resolve, reject) {
      const id = 'req-' + ++seq
      pending.set(id, { resolve: resolve, reject: reject })
      // Opaque iframe origin cannot target the parent with a concrete origin.
      global.parent.postMessage({ id: id, op: op, args: args || {} }, '*')
    })
  }

  global.ChaskaUI = {
    settings: {
      get: function () {
        return call('settings.get')
      },
      put: function (document) {
        return call('settings.put', { document: document })
      },
    },
    entities: {
      list: function (entity, query) {
        return call('entities.list', { entity: entity, query: query || '' })
      },
      get: function (entity, id) {
        return call('entities.get', { entity: entity, id: id })
      },
      upsert: function (entity, document) {
        return call('entities.upsert', { entity: entity, document: document })
      },
      delete: function (entity, id) {
        return call('entities.delete', { entity: entity, id: id })
      },
    },
    kv: {
      get: function (key) {
        return call('kv.get', { key: key })
      },
      put: function (key, value) {
        return call('kv.put', { key: key, value: value })
      },
      delete: function (key) {
        return call('kv.delete', { key: key })
      },
    },
    log: function (level, message) {
      return call('log', { level: level, message: message })
    },
  }
})(window)
