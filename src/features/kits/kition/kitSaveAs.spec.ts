import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { KitConnection } from '@kition/sdk/host'
import { setCurrentLocale } from '@/i18n'

const unsaved = vi.hoisted(() => ({ paths: new Set<string>() }))
/** The data stored for each file: its document id and the generation committed last. */
const stored = vi.hoisted(() => new Map<string, { fileId: string | null; generation: number }>())

vi.mock('@/api/kits', () => ({ notifyKitFileChanged: vi.fn(), writeKitFile: vi.fn().mockResolvedValue(undefined) }))
vi.mock('./kitBridge', () => ({ openWithUnsavedEdits: (path: string) => unsaved.paths.has(path) }))
vi.mock('./untitledDocuments', () => ({ untitledDocumentSaved: vi.fn() }))
vi.mock('./kitionHost', () => ({
  readKitKdmState: vi.fn(async (path: string, _kitId: string, held?: { current?: unknown }) => {
    if (held) held.current = { ...(stored.get(path) ?? { fileId: null, generation: 0 }) }
    return null
  }),
}))

import { writeKitFile } from '@/api/kits'
import { readKitKdmState } from './kitionHost'
import { kitSaveAs } from './kitSaveAs'

function saveAs(chosen: string) {
  return kitSaveAs({ path: 'Notes/Plan.test', kitId: 'kit.test', untitledId: null, pick: async () => [chosen], revision: () => 0 })
}

/** An editor whose save writes `bytes` to the Save As destination, or writes nothing. */
function editor(save: () => Promise<void>) {
  return { save } as unknown as KitConnection
}

beforeEach(async () => {
  await setCurrentLocale('fr-FR')
  unsaved.paths.clear()
  stored.clear()
  vi.mocked(writeKitFile).mockClear()
  vi.mocked(readKitKdmState).mockClear()
})

afterEach(async () => {
  await setCurrentLocale('en-US')
  window.localStorage.clear()
})

describe('Save As from the File menu', () => {
  it('says in the interface language that the editor saved nothing', async () => {
    await expect(saveAs('Notes/Copy.test').menu(editor(async () => {}))).rejects.toThrow("L'éditeur n'a pas pu enregistrer le document.")
  })

  it('says in the interface language that the chosen file has another format', async () => {
    await expect(saveAs('Notes/Copy.pdf').menu(editor(async () => {}))).rejects.toThrow("Choisissez un fichier de l'espace de travail au même format.")
  })

  it('says in the interface language that the chosen file is open with unsaved edits', async () => {
    unsaved.paths.add('Notes/Open.test')
    const session = saveAs('Notes/Open.test')
    const save = async () => { await session.destination()!.write(new ArrayBuffer(4)) }
    await expect(session.menu(editor(save))).rejects.toThrow('Le fichier choisi est ouvert avec des modifications non enregistrées. Enregistrez-le ou fermez-le d\'abord.')
  })
})

describe('Save As over an existing file', () => {
  /** A session whose person chose to replace `target`. */
  function replacing(target: string, path = 'Notes/Plan.test', untitledId: string | null = null) {
    return kitSaveAs({ path, kitId: 'kit.test', untitledId, revision: () => 0, pick: async (request) => {
      if (request.mode === 'save') request.confirmReplacement?.(target)
      return [target]
    } })
  }

  it('replaces nothing when the comments of the chosen file changed after it was chosen', async () => {
    stored.set('Notes/Other.test', { fileId: 'other', generation: 4 })
    const session = replacing('Notes/Other.test')
    const save = async () => {
      stored.set('Notes/Other.test', { fileId: 'other', generation: 5 })
      await session.destination()!.write(new ArrayBuffer(4))
    }
    await expect(session.menu(editor(save))).rejects.toThrow("Les commentaires ou d'autres données du fichier choisi ont changé")
    expect(writeKitFile).not.toHaveBeenCalled()
    // Saved again, it goes over the file as it is now.
    const again = async () => { await session.destination()!.write(new ArrayBuffer(4)) }
    await expect(session.menu(editor(again))).resolves.toEqual({ path: 'Notes/Other.test' })
    expect(writeKitFile).toHaveBeenCalledTimes(1)
  })

  it('replaces nothing when the chosen file is another document by then', async () => {
    stored.set('Notes/Other.test', { fileId: 'other', generation: 1 })
    const session = replacing('Notes/Other.test')
    const save = async () => {
      stored.set('Notes/Other.test', { fileId: 'moved-here', generation: 1 })
      await session.destination()!.write(new ArrayBuffer(4))
    }
    await expect(session.menu(editor(save))).rejects.toThrow()
    expect(writeKitFile).not.toHaveBeenCalled()
  })

  it('replaces nothing when an untitled document takes the name of a file open with unsaved edits', async () => {
    unsaved.paths.add('New.test')
    const session = replacing('New.test', 'New.test', 'one')
    const save = async () => { await session.destination()!.write(new ArrayBuffer(4)) }
    await expect(session.menu(editor(save))).rejects.toThrow('Le fichier choisi est ouvert avec des modifications non enregistrées.')
    expect(writeKitFile).not.toHaveBeenCalled()
  })

  it("gives the kit's data write the data the chosen file had, also when an untitled document has its name", async () => {
    for (const [target, path, untitledId] of [['Notes/Other.test', 'Notes/Plan.test', null], ['New.test', 'New.test', 'one']] as const) {
      stored.set(target, { fileId: 'other', generation: 4 })
      const session = replacing(target, path, untitledId)
      let held: unknown
      await session.menu(editor(async () => {
        await session.destination()!.write(new ArrayBuffer(4))
        held = session.destination()!.held
      }))
      expect(held).toEqual({ current: { fileId: 'other', generation: 4 } })
    }
  })

  it('takes a file given an id meanwhile, with nothing stored under it, as unchanged', async () => {
    const session = replacing('Notes/Other.test')
    const save = async () => {
      stored.set('Notes/Other.test', { fileId: 'opened', generation: 0 })
      await session.destination()!.write(new ArrayBuffer(4))
    }
    await expect(session.menu(editor(save))).resolves.toEqual({ path: 'Notes/Other.test' })
  })

  it("replaces nothing when the chosen file's data does not read", async () => {
    vi.mocked(readKitKdmState).mockRejectedValueOnce(new Error('damaged'))
    const save = vi.fn()
    await expect(replacing('Notes/Other.test').menu(editor(save))).rejects.toThrow()
    expect(save).not.toHaveBeenCalled()
    expect(writeKitFile).not.toHaveBeenCalled()
  })

  it("holds nothing for a new file or for the document's own, which the editor read", async () => {
    for (const session of [saveAs('Notes/New.test'), replacing('Notes/Plan.test')]) {
      let held: unknown = 'unset'
      await session.menu(editor(async () => {
        await session.destination()!.write(new ArrayBuffer(4))
        held = session.destination()!.held
      }))
      expect(held).toBeUndefined()
    }
    expect(readKitKdmState).not.toHaveBeenCalled()
  })
})
