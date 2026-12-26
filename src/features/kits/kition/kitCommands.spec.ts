import { afterEach, describe, expect, it, vi } from 'vitest'
import type { KitCatalogEntry } from '@/lib/kitCatalog'

const engine = vi.hoisted(() => ({ create: vi.fn(), shareResources: vi.fn() }))
vi.mock('@kition/sdk/editor/engine', () => ({ KitEngine: { create: engine.create }, shareResources: engine.shareResources }))
vi.mock('@/services/workspaceFiles', () => ({ resolveKitResourcesURL: () => '/kit-resources/' }))

import { kitCommands } from './kitCommands'

const kit = {
  name: 'alpha',
  edits: ['alp'],
  creates: [{ id: 'alpha', extension: 'alp', baseName: 'Untitled', size: { width: 640, height: 480 } }],
  engine: { kitId: 'kit.alpha', dir: 'alpha-ui/engine', module: 'kit', documentClass: 'Alpha' },
} as unknown as KitCatalogEntry

afterEach(() => vi.clearAllMocks())

describe('the commands of a kit', () => {
  it("are what its engine lists for an agent, on an empty document that is let go", async () => {
    const commands = [{ id: 'text.insert' }]
    const open = { agentCommands: vi.fn(async () => commands), dispose: vi.fn() }
    engine.create.mockResolvedValue(open)
    await expect(kitCommands(kit)).resolves.toBe(commands)
    expect(engine.create).toHaveBeenCalledWith(kit.engine, 'commands.alp', 640, 480)
    expect(engine.shareResources).toHaveBeenCalledWith('/kit-resources/')
    expect(open.dispose).toHaveBeenCalledTimes(1)
  })

  it('let the engine go when it cannot list them', async () => {
    const open = { agentCommands: vi.fn(async () => { throw new Error('stopped') }), dispose: vi.fn() }
    engine.create.mockResolvedValue(open)
    await expect(kitCommands({ ...kit, creates: [] })).rejects.toThrow('stopped')
    expect(engine.create).toHaveBeenCalledWith(kit.engine, 'commands.alp', 800, 600)
    expect(open.dispose).toHaveBeenCalledTimes(1)
  })
})
