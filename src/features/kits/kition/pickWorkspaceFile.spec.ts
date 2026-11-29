import { afterEach, describe, expect, it, vi } from 'vitest'

const importWorkspaceFile = vi.fn(async ({ folder, filename }: { folder: string; filename: string }) => ({ imported_path: folder ? `${folder}/${filename}` : filename }))
vi.mock('@/services/desktop', async (original) => ({ ...(await original<typeof import('@/services/desktop')>()), importWorkspaceFile: (request: { folder: string; filename: string }) => importWorkspaceFile(request) }))

import { chosenPlaceRef, chosenPlaceToken, pickFromComputer, writeChosenPlace } from './pickWorkspaceFile'

afterEach(() => {
  delete window.kitionDesktop
  importWorkspaceFile.mockClear()
})

describe("a kit's pick in the system's dialog (KitFiles 1.2 FA6)", () => {
  it('answers workspace paths, copies files from outside in beside the document, and keeps places outside behind a token', async () => {
    const ChooseKitFiles = vi.fn(async ({ mode }: { mode: string }) => {
      if (mode === 'open') return { canceled: false, chosen: [{ workspace: 'in/a.pdf' }, { outside: '/home/test-user/Downloads/b.pdf' }, { outside: '/home/test-user/c.txt' }] }
      if (mode === 'save') return { canceled: false, chosen: [{ token: 't1', name: 'Out.pdf' }] }
      return { canceled: false, chosen: [{ refused: true }] }
    })
    window.kitionDesktop = { ChooseKitFiles } as never
    expect(await pickFromComputer('talks/Deck.pdf', { purpose: 'Insert', mode: 'open', accept: ['PDF'], multiple: true })).toEqual({ refs: ['in/a.pdf', 'talks/b.pdf'], refused: 1 })
    expect(ChooseKitFiles).toHaveBeenCalledWith({ mode: 'open', accept: ['pdf'], multiple: true, title: 'Insert' })
    expect(importWorkspaceFile).toHaveBeenCalledWith(expect.objectContaining({ folder: 'talks', filename: 'b.pdf', source_path: '/home/test-user/Downloads/b.pdf' }))
    const saved = await pickFromComputer('talks/Deck.pdf', { purpose: 'Save a copy', mode: 'save', accept: ['pdf'], suggestedName: 'Deck copy.pdf' })
    expect(saved).toEqual({ refs: [chosenPlaceRef('t1', 'Out.pdf')], refused: 0 })
    expect(chosenPlaceToken(saved.refs[0]!)).toBe('t1')
    expect(await pickFromComputer('Deck.pdf', { purpose: 'Batch', mode: 'folder', accept: [] })).toEqual({ refs: [], refused: 1 })
  })

  it('a chosen place is no workspace path, and is written through the desktop shell', async () => {
    expect(chosenPlaceRef('t', 'a.pdf').startsWith('.')).toBe(true)
    expect(chosenPlaceToken('in/a.pdf')).toBeNull()
    expect(chosenPlaceToken('.chosen/t/a/b.pdf')).toBeNull()
    const WriteChosenFile = vi.fn(async () => true)
    window.kitionDesktop = { WriteChosenFile } as never
    await writeChosenPlace('t', new Uint8Array([1]))
    expect(WriteChosenFile).toHaveBeenCalledWith('t', new Uint8Array([1]))
    WriteChosenFile.mockResolvedValueOnce(false)
    await expect(writeChosenPlace('t', new Uint8Array([1]))).rejects.toThrow()
  })
})
