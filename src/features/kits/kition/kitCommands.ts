import { KitEngine, shareResources, type KitCommand } from '@kition/sdk/editor/engine'
import type { KitCatalogEntry } from '@/lib/kitCatalog'
import { resolveKitResourcesURL } from '@/services/workspaceFiles'

export type { KitCommand }

/** The document size of a kit that names none (`creates[].size`): the commands do not depend on it. */
const ANY_SIZE = { width: 800, height: 600 }

/**
 * The commands a kit offers an agent, as its engine in this build lists them: its program, which has
 * the engine's version, lists the same. The engine runs in a worker on an empty document that is
 * never written.
 */
export async function kitCommands(kit: KitCatalogEntry): Promise<KitCommand[]> {
  shareResources(resolveKitResourcesURL())
  const create = kit.creates[0]
  const { width, height } = create?.size ?? ANY_SIZE
  const engine = await KitEngine.create(kit.engine, `commands.${create?.extension ?? kit.edits[0] ?? kit.name}`, width, height)
  try {
    return await engine.agentCommands()
  } finally {
    engine.dispose()
  }
}
