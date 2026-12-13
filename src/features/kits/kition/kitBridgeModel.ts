import type { KitConnection, ModelBatchParams } from '@kition/sdk/host'
import type { BridgeEditor } from './kitBridge'

const registrations = new Map<string, Promise<void>>()

/** Scripts, agent calls and draft review share the schema shipped with the mounted engine. */
export function registerPackageSchema(kitId: string, dir: string): Promise<void> {
  const url = `/kits/${dir}/model/schema.json`
  const key = `${kitId}:${url}`
  const existing = registrations.get(key)
  if (existing) return existing
  const loading = (async () => {
    // Register the package last, after the SDK's generated descriptors have loaded.
    const [response, { registerKit }] = await Promise.all([
      fetch(url, { credentials: 'omit', cache: 'no-store' }),
      import('@kition/sdk/script'),
      import('@kition/sdk/script/kits'),
    ])
    if (!response.ok) throw new Error(`${kitId}: cannot load ${url} (HTTP ${response.status})`)
    const schema = await response.json()
    if (schema?.kit !== kitId) throw new Error(`${kitId}: wrong kit in ${url}`)
    registerKit({ id: kitId, schema })
  })().catch((error) => {
    registrations.delete(key)
    throw error
  })
  registrations.set(key, loading)
  return loading
}

/**
 * The kit's KDM schema registered with `@kition/sdk/script`, which a kit whose
 * engine does not describe its own schema needs to answer the object model and to compare and
 * merge a draft; `undefined` for a kit Kition has none registered for.
 */
export async function kitSchema(kitId: string) {
  const [{ kitDescriptor }] = await Promise.all([import('@kition/sdk/script'), import('@kition/sdk/script/kits')])
  return kitDescriptor(kitId)?.schema
}

/**
 * The kit's object model for the agent's query and batch tools (Kit UI protocol section 7a), when
 * it lists `model`, with the kit's registered schema. Only a kit that also lists `draft-model`
 * runs them on the agent's draft.
 */
export function bridgeModel(connection: KitConnection, kitId: string): BridgeEditor['model'] {
  if (!connection.capabilities.includes('model')) return undefined
  return {
    // A draft has the document's schema.
    describe: async () => connection.model.describe(await kitSchema(kitId)),
    batch: async (request, options) => {
      const schema = await kitSchema(kitId)
      const params: ModelBatchParams = { ...request, ...(schema ? { schema } : {}), ...(options?.draft ? { draft: true } : {}) }
      return (await connection.model.batch(params)) as Record<string, unknown>
    },
    onDraft: connection.capabilities.includes('draft') && connection.capabilities.includes('draft-model'),
  }
}
