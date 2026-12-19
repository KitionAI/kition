import { beforeAll, describe, expect, it, vi } from 'vitest'
import type { KitEngineRequest, KitEngineResponse } from './kitEngine'
import type { KitModuleManifest } from './kitModule'

const saved: (string | undefined)[] = []

/** A document whose `save` records the name it was given, as a kit's wasm `save(name)` picks the format from it. */
function fakeDocument() {
  return {
    width: 4,
    height: 2,
    revision: 1n,
    dirty: false,
    inspect: () => '{}',
    save: (name?: string) => {
      saved.push(name)
      return new Uint8Array([1])
    },
    free: () => {},
  }
}

vi.mock('./kitModule', () => ({
  loadKitModule: async () => ({}),
  openKitModuleDocument: () => fakeDocument(),
  createKitModuleDocument: () => fakeDocument(),
  kitModuleCommands: () => [],
}))

const manifest: KitModuleManifest = { kitId: 'kit.sheet', dir: 'sheet', module: 'kition_sheet_kit', documentClass: 'SheetDocument' }
const answers: KitEngineResponse[] = []
const scope: { onmessage: ((event: MessageEvent) => void) | null; postMessage: (response: KitEngineResponse) => void } = {
  onmessage: null,
  postMessage: (response) => {
    answers.push(response)
  },
}

let next = 0
async function send(request: KitEngineRequest) {
  const id = ++next
  scope.onmessage!({ data: { id, request } } as MessageEvent)
  await vi.waitFor(() => expect(answers.some((answer) => answer.id === id)).toBe(true))
  return answers.find((answer) => answer.id === id)!
}

beforeAll(async () => {
  vi.stubGlobal('self', scope)
  await import('./kitEngine.worker')
})

describe('kit engine worker', () => {
  it('saves a new document under its file name, so the kit writes the format of its extension', async () => {
    expect(await send({ method: 'create', manifest, name: 'Untitled sheet 2.ksheet', width: 800, height: 600, lent: null, creation: 'blank' })).toMatchObject({ ok: true })
    expect(await send({ method: 'save' })).toMatchObject({ ok: true })
    expect(saved).toEqual(['Untitled sheet 2.ksheet'])
  })

  it('saves an opened document under the name it was opened with', async () => {
    saved.length = 0
    expect(await send({ method: 'open', manifest, name: 'Budget.xlsx', bytes: new ArrayBuffer(1), lent: null, kdmState: null })).toMatchObject({ ok: true })
    expect(await send({ method: 'save' })).toMatchObject({ ok: true })
    expect(saved).toEqual(['Budget.xlsx'])
  })
})
