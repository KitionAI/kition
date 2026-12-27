import { createKitFile as create, shareResources, type KitEngine } from '@kition/sdk/editor/engine'
import { putAsset } from '@/services/desktopClient/assetStore'
import { resolveKitResourcesURL } from '@/services/workspaceFiles'

/** An attachment as an engine lists it (`assets()`): `kition-asset:<sha256>` and its type. */
type NamedAsset = { asset: string; mime: string }

/** What a new document names and its file does not hold; an engine that keeps no attachments has no `assets`. */
async function namedAssets(engine: KitEngine): Promise<NamedAsset[]> {
  let listed: string
  try {
    listed = await engine.invoke<string>('assets')
  } catch (error) {
    if (error instanceof Error && error.message.includes('has no method assets')) return []
    throw error
  }
  return JSON.parse(listed) as NamedAsset[]
}

/**
 * Puts what a new document names in the workspace's asset store before its file is written: the
 * document's editor, which opens the file, has only the store to read them from (a scene's first cube
 * is a mesh kept there). One the store does not take fails the creation, and no file is made.
 */
async function keepAssets(engine: KitEngine) {
  for (const { asset, mime } of await namedAssets(engine)) {
    const bytes = new Uint8Array(await engine.invoke<Uint8Array>('assetBytes', asset))
    const hash = await putAsset(bytes.buffer, mime)
    if (asset !== `kition-asset:${hash}`) throw new Error(`the bytes of ${asset} are not in the new document`)
  }
}

/**
 * Makes a new file with a kit's engine, which reads the fonts it measures with where this Kition keeps
 * them, and keeps the attachments the file names in the workspace.
 */
export const createKitFile: typeof create = (host, manifest, path, size, prepare, creation) => {
  shareResources(resolveKitResourcesURL())
  return create(host, manifest, path, size, async (engine) => {
    await prepare?.(engine)
    await keepAssets(engine)
  }, creation)
}
