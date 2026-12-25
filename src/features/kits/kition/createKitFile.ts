import { createKitFile as create, shareResources } from '@kition/sdk/editor/engine'
import { resolveKitResourcesURL } from '@/services/workspaceFiles'

/** Makes a new file with a kit's engine, which reads the fonts it measures with where this Kition keeps them. */
export const createKitFile: typeof create = (...made) => {
  shareResources(resolveKitResourcesURL())
  return create(...made)
}
