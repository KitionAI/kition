import { describe, expect, it, vi } from 'vitest'
import type { WorkspaceDocumentTreeItem } from '@/services/desktop'
import type { OnboardingPack } from './onboardingManifest'
import {
  firstRunFolders,
  importOnboardingPack,
  onboardingPackFolder,
  onboardingPackImported,
  workspacePathSet,
  type PackImportDeps,
} from './onboardingPacks'

const manifest = { folder: 'Getting Started' }

const pack: OnboardingPack = {
  id: 'sample',
  name: 'Sample',
  summary: 'A sample project.',
  folder: 'Sample',
  files: [
    { asset: 'project/Brief.md', filename: 'Brief.md' },
    { asset: 'project/Budget.xlsx', filename: 'Budget.xlsx' },
    { asset: 'project/Poster.psd', filename: 'Poster.psd' },
  ],
}

function folder(path: string, children: WorkspaceDocumentTreeItem[] = []): WorkspaceDocumentTreeItem {
  return { path, name: path.split('/').pop() || path, type: 'folder', children }
}

function file(path: string): WorkspaceDocumentTreeItem {
  return { path, name: path.split('/').pop() || path, type: 'file' }
}

function makeDeps(): PackImportDeps & { importFile: ReturnType<typeof vi.fn> } {
  return {
    fetchBinary: vi.fn(async (url: string) => new TextEncoder().encode(url)),
    importFile: vi.fn(async () => {}),
  }
}

describe('onboardingPackFolder and onboardingPackImported', () => {
  it('puts a pack in its own folder under Getting Started', () => {
    expect(onboardingPackFolder(manifest, pack)).toBe('Getting Started/Sample')
  })

  it('counts a pack as imported only when its folder is under Getting Started', () => {
    expect(onboardingPackImported([], manifest, pack)).toBe(false)
    expect(onboardingPackImported([folder('Getting Started')], manifest, pack)).toBe(false)
    expect(onboardingPackImported([folder('Sample')], manifest, pack)).toBe(false)
    expect(onboardingPackImported([folder('Projects', [folder('Projects/Sample')])], manifest, pack)).toBe(false)
    expect(onboardingPackImported([folder('Getting Started', [file('Getting Started/Sample')])], manifest, pack)).toBe(false)
    expect(onboardingPackImported(
      [folder('Getting Started', [folder('Getting Started/Sample')])],
      manifest,
      pack,
    )).toBe(true)
  })
})

describe('importOnboardingPack', () => {
  it('copies every file into the pack folder when none is there', async () => {
    const deps = makeDeps()
    const result = await importOnboardingPack(manifest, pack, deps)

    expect(result).toEqual({ added: 3, kept: 0 })
    const calls = deps.importFile.mock.calls.map((call) => call[0])
    expect(calls.map((req) => `${req.folder}/${req.filename}`).sort()).toEqual([
      'Getting Started/Sample/Brief.md',
      'Getting Started/Sample/Budget.xlsx',
      'Getting Started/Sample/Poster.psd',
    ])
    const brief = calls.find((req) => req.filename === 'Brief.md')
    expect(Buffer.from(brief.base64_content, 'base64').toString()).toBe('/onboarding/project/Brief.md')
  })

  it('never writes a file that is already in the workspace, whatever the case of its name', async () => {
    const deps = makeDeps()
    const existing = workspacePathSet([
      folder('Getting Started', [
        folder('Getting Started/Sample', [
          file('Getting Started/Sample/Brief.md'),
          file('Getting Started/Sample/budget.XLSX'),
        ]),
      ]),
    ])
    const result = await importOnboardingPack(manifest, pack, deps, existing)

    expect(result).toEqual({ added: 1, kept: 2 })
    expect(deps.importFile).toHaveBeenCalledTimes(1)
    expect(deps.importFile).toHaveBeenCalledWith(expect.objectContaining({
      folder: 'Getting Started/Sample',
      filename: 'Poster.psd',
    }))
    expect(deps.fetchBinary).toHaveBeenCalledTimes(1)
  })

  it('writes nothing when every file is there', async () => {
    const deps = makeDeps()
    const existing = workspacePathSet([
      folder('Getting Started', [
        folder('Getting Started/Sample', pack.files.map((each) => file(`Getting Started/Sample/${each.filename}`))),
      ]),
    ])
    const result = await importOnboardingPack(manifest, pack, deps, existing)

    expect(result).toEqual({ added: 0, kept: 3 })
    expect(deps.importFile).not.toHaveBeenCalled()
    expect(deps.fetchBinary).not.toHaveBeenCalled()
  })

  it('keeps a file of the same name elsewhere from blocking the pack', async () => {
    const deps = makeDeps()
    const existing = workspacePathSet([file('Brief.md'), folder('Notes', [file('Notes/Budget.xlsx')])])
    const result = await importOnboardingPack(manifest, pack, deps, existing)

    expect(result).toEqual({ added: 3, kept: 0 })
  })

  it('tries every file when one fails, then reports the failure', async () => {
    const deps = makeDeps()
    deps.importFile.mockImplementation(async (req: { filename: string }) => {
      if (req.filename === 'Budget.xlsx') throw new Error('disk full')
    })

    await expect(importOnboardingPack(manifest, pack, deps)).rejects.toThrow('disk full')
    expect(deps.importFile).toHaveBeenCalledTimes(3)
  })
})

describe('firstRunFolders', () => {
  it('names Getting Started and the folder of each first-run pack', async () => {
    const folders = await firstRunFolders(async () => ({
      version: 21,
      folder: 'Getting Started',
      welcome: { filename: 'Welcome to Kition.md', asset: 'welcome.md' },
      packs: [
        { ...pack, firstRun: true },
        { ...pack, id: 'later', folder: 'Later' },
      ],
    }))

    expect(folders).toEqual(['Getting Started', 'Getting Started/Sample'])
  })
})
