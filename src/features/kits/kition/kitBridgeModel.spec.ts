import { describe, expect, it, vi } from 'vitest'

import { designKit } from '@kition/sdk/script/kits/design'
import { layoutKit } from '@kition/sdk/script/kits/layout'
import type { KitConnection } from '@kition/sdk/host'
import { bridgeModel, kitSchema, registerPackageSchema } from './kitBridgeModel'

/** A kit connection whose object model records what Kition asked it. */
function connection(capabilities: string[]) {
  const describe = vi.fn(async (_schema?: object) => ({ kit: 'kit.design' }))
  const batch = vi.fn(async (_params: unknown) => ({ refs: {}, results: [], loaded: [] }))
  return { connection: { capabilities, model: { describe, batch } } as unknown as KitConnection, describe, batch }
}

// Case: regressions/issue-bridge-model-schema.
describe('bridgeModel', () => {
  it('registers the mounted package schema once and retries a mismatched package', async () => {
    const id = 'kit.fixture'
    const schema = { kit: id, root: 'Fixture', schemaVersion: 2 }
    const request = vi.spyOn(globalThis, 'fetch')
      .mockResolvedValueOnce(Response.json({ ...schema, kit: 'kit.other' }))
      .mockResolvedValueOnce(Response.json(schema))
    try {
      await expect(registerPackageSchema(id, 'fixture-ui')).rejects.toThrow('wrong kit')
      expect(await kitSchema(id)).toBeUndefined()
      await Promise.all([registerPackageSchema(id, 'fixture-ui'), registerPackageSchema(id, 'fixture-ui')])
      expect(request).toHaveBeenCalledTimes(2)
      expect(request).toHaveBeenLastCalledWith('/kits/fixture-ui/model/schema.json', { credentials: 'omit', cache: 'no-store' })
      const kit = connection(['model'])
      await bridgeModel(kit.connection, id)!.describe()
      expect(kit.describe).toHaveBeenCalledWith(schema)
    } finally {
      request.mockRestore()
    }
  })

  // Case: regressions/issue-agent-layout-schema.
  it('supplies the Layout schema to agent queries and batches', async () => {
    const kit = connection(['model'])
    const model = bridgeModel(kit.connection, 'kit.layout')!
    await model.describe()
    await model.batch({ ops: [], load: [{ target: 'root' }] })
    expect(kit.describe.mock.calls[0]![0]).toBe(layoutKit.schema)
    expect(kit.describe.mock.calls[0]![0]).toMatchObject({ kit: 'kit.layout', root: 'Layout' })
    expect(kit.batch.mock.calls[0]![0]).toMatchObject({ schema: { kit: 'kit.layout', root: 'Layout' } })
  })

  it("sends the kit's registered schema with the agent's describe and batch, which a kit whose engine does not describe its own needs (Design, Vector)", async () => {
    const kit = connection(['model'])
    const model = bridgeModel(kit.connection, 'kit.design')!
    await model.describe()
    await model.batch({ ops: [], load: [{ target: 'root' }] })
    const [described] = kit.describe.mock.calls[0]!
    expect(described).toBe(designKit.schema)
    expect(described).toMatchObject({ kit: 'kit.design', root: 'Design' })
    expect(kit.batch.mock.calls[0]![0]).toMatchObject({ ops: [], load: [{ target: 'root' }], schema: { kit: 'kit.design', root: 'Design' } })
  })

  it("sends no schema for a kit Kition has none registered for, and keeps the agent's draft", async () => {
    const kit = connection(['model', 'draft', 'draft-model'])
    const model = bridgeModel(kit.connection, 'kit.unknown')!
    expect(model.onDraft).toBe(true)
    await model.describe()
    await model.batch({ ops: [], load: [] }, { draft: true })
    expect(kit.describe.mock.calls[0]![0]).toBeUndefined()
    expect(kit.batch.mock.calls[0]![0]).toEqual({ ops: [], load: [], draft: true })
  })

  it('offers no object model for a kit that lists none', () => {
    expect(bridgeModel(connection([]).connection, 'kit.design')).toBeUndefined()
  })
})
