import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { KitConnection } from '@kition/sdk/host'
import { setCurrentLocale } from '@/i18n'

const unsaved = vi.hoisted(() => ({ paths: new Set<string>() }))

vi.mock('@/api/kits', () => ({ notifyKitFileChanged: vi.fn(), writeKitFile: vi.fn().mockResolvedValue(undefined) }))
vi.mock('./kitBridge', () => ({ openWithUnsavedEdits: (path: string) => unsaved.paths.has(path) }))
vi.mock('./untitledDocuments', () => ({ untitledDocumentSaved: vi.fn() }))

import { kitSaveAs } from './kitSaveAs'

function saveAs(chosen: string) {
  return kitSaveAs({ path: 'Notes/Plan.test', untitledId: null, pick: async () => [chosen], revision: () => 0 })
}

/** An editor whose save writes `bytes` to the Save As destination, or writes nothing. */
function editor(save: () => Promise<void>) {
  return { save } as unknown as KitConnection
}

beforeEach(async () => {
  await setCurrentLocale('fr-FR')
  unsaved.paths.clear()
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
