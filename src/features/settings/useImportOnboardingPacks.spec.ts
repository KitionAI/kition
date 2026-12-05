import { describe, expect, it, vi } from 'vitest'
import type { OnboardingManifest } from '@/features/onboarding/public'
import { importOnboardingPackIntoWorkspace, type PackWorkspaceDeps } from './useImportOnboardingPacks'

const manifest: OnboardingManifest = {
  version: 1,
  folder: 'Getting Started',
  welcome: { filename: 'Welcome to Kition.md', asset: 'welcome.md', folder: 'Getting Started' },
  packs: [{
    id: 'sample',
    name: 'Sample',
    summary: 'A sample project.',
    folder: 'Sample',
    firstRun: true,
    files: [
      { asset: 'project/Brief.md', filename: 'Brief.md' },
      { asset: 'project/Budget.xlsx', filename: 'Budget.xlsx' },
    ],
  }],
}

describe('importOnboardingPackIntoWorkspace', () => {
  it('reads the workspace first and adds only the files that are missing', async () => {
    const deps: PackWorkspaceDeps = {
      listDocuments: vi.fn(async () => ({
        items: [{
          type: 'folder' as const,
          path: 'Getting Started',
          name: 'Getting Started',
          children: [{
            type: 'folder' as const,
            path: 'Getting Started/Sample',
            name: 'Sample',
            children: [{ type: 'file' as const, path: 'Getting Started/Sample/Brief.md', name: 'Brief.md' }],
          }],
        }],
      })),
      fetchBinary: vi.fn(async () => new Uint8Array([1, 2, 3])),
      importFile: vi.fn(async () => {}),
    }

    const result = await importOnboardingPackIntoWorkspace(manifest, manifest.packs[0], deps)

    expect(result).toEqual({ added: 1, kept: 1 })
    expect(deps.listDocuments).toHaveBeenCalledTimes(1)
    expect(deps.importFile).toHaveBeenCalledTimes(1)
    expect(deps.importFile).toHaveBeenCalledWith({
      folder: 'Getting Started/Sample',
      filename: 'Budget.xlsx',
      base64_content: 'AQID',
    })
  })

  it('adds every file to a workspace without the pack', async () => {
    const deps: PackWorkspaceDeps = {
      listDocuments: vi.fn(async () => ({ items: [] })),
      fetchBinary: vi.fn(async () => new Uint8Array([1])),
      importFile: vi.fn(async () => {}),
    }

    expect(await importOnboardingPackIntoWorkspace(manifest, manifest.packs[0], deps)).toEqual({ added: 2, kept: 0 })
  })
})
