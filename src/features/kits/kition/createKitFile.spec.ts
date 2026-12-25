import { expect, it, vi } from 'vitest'

const engine = vi.hoisted(() => ({ asked: [] as unknown[][] }))
vi.mock('@kition/sdk/editor/engine', () => ({
  shareResources: (url: string) => engine.asked.push(['share', url]),
  createKitFile: async (...made: unknown[]) => void engine.asked.push(made),
}))

import { createKitFile } from './createKitFile'

it('makes a new file with the fonts this Kition keeps', async () => {
  const host = { read: vi.fn(), stamp: vi.fn(), write: vi.fn() }
  const manifest = { kitId: 'kit.memo', dir: 'memo-ui/engine', module: 'memo', documentClass: 'MemoFile', locked: true }
  await createKitFile(host, manifest, 'notes/a.memo', { width: 10, height: 20 }, undefined, 'blank')
  expect(engine.asked).toEqual([
    ['share', `${window.location.origin}/kits/resources/`],
    [host, manifest, 'notes/a.memo', { width: 10, height: 20 }, undefined, 'blank'],
  ])
})
