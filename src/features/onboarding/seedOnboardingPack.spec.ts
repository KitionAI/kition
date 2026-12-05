import { describe, it, expect, vi } from 'vitest'
import { seedOnboardingPack, type SeedDeps } from './seedOnboardingPack'
import type { OnboardingManifest } from './onboardingManifest'

const manifest: OnboardingManifest = {
  version: 1,
  folder: 'Getting Started',
  welcome: {
    filename: 'Welcome to Kition.md',
    asset: 'welcome.md',
    folder: 'Getting Started',
  },
  images: [{ asset: 'logo.png', filename: 'logo.png' }],
  packs: [
    {
      id: 'sample',
      name: 'Sample',
      summary: 'A sample project.',
      folder: 'Sample',
      firstRun: true,
      files: [
        { asset: 'project/Brief.md', filename: 'Brief.md' },
        { asset: 'project/Page.html', filename: 'Page.html' },
        { asset: 'project/Budget.xlsx', filename: 'Budget.xlsx' },
      ],
    },
    {
      id: 'extras',
      name: 'Extras',
      summary: 'Added only on request.',
      folder: 'Extras',
      files: [{ asset: 'templates/extra.xlsx', filename: 'Extra.xlsx' }],
    },
  ],
}

const assetBytes: Record<string, Uint8Array> = {
  '/onboarding/logo.png': new Uint8Array([0x89, 0x50, 0x4e, 0x47]),
  '/onboarding/project/Brief.md': new TextEncoder().encode('# Brief\n\nCafé opening, “quoted”.\n'),
  '/onboarding/project/Page.html': new TextEncoder().encode('<!doctype html>\n<p>Hi</p>\n'),
  '/onboarding/project/Budget.xlsx': new Uint8Array([0x50, 0x4b, 0x03, 0x04, 0x00, 0xff]),
  '/onboarding/templates/extra.xlsx': new Uint8Array([0x50, 0x4b, 0x03, 0x04]),
}

function makeDeps(overrides: Partial<SeedDeps> = {}): SeedDeps {
  return {
    fetchText: vi.fn(async (url: string) => {
      if (url === '/onboarding/manifest.json') return JSON.stringify(manifest)
      return '# Welcome'
    }),
    fetchBinary: vi.fn(async (url: string) => {
      const bytes = assetBytes[url]
      if (!bytes) throw new Error(`no asset ${url}`)
      return bytes
    }),
    createFolder: vi.fn(async () => {}),
    writeDocument: vi.fn(async () => {}),
    importFile: vi.fn(async () => {}),
    ...overrides,
  }
}

function base64(bytes: Uint8Array): string {
  return Buffer.from(bytes).toString('base64')
}

describe('seedOnboardingPack', () => {
  it('writes the welcome note, the image and every first-run pack, and nothing else', async () => {
    const deps = makeDeps()
    const welcomePath = await seedOnboardingPack(deps)

    expect(welcomePath).toBe('Getting Started/Welcome to Kition.md')
    expect(deps.createFolder).toHaveBeenCalledTimes(1)
    expect(deps.createFolder).toHaveBeenCalledWith({ parent_folder: '', name: 'Getting Started' })
    expect(deps.writeDocument).toHaveBeenCalledTimes(1)
    expect(deps.writeDocument).toHaveBeenCalledWith('Getting Started/Welcome to Kition.md', '# Welcome')

    const imports = (deps.importFile as ReturnType<typeof vi.fn>).mock.calls.map((call) => call[0])
    expect(imports.map((req) => `${req.folder}/${req.filename}`).sort()).toEqual([
      'Getting Started/Sample/Brief.md',
      'Getting Started/Sample/Budget.xlsx',
      'Getting Started/Sample/Page.html',
      'Getting Started/logo.png',
    ])
    expect(deps.fetchBinary).not.toHaveBeenCalledWith('/onboarding/templates/extra.xlsx')
  })

  it('copies every pack file as its exact bytes, text files too', async () => {
    const deps = makeDeps()
    await seedOnboardingPack(deps)

    const imports = (deps.importFile as ReturnType<typeof vi.fn>).mock.calls.map((call) => call[0])
    const byName = new Map(imports.map((req) => [req.filename, req.base64_content]))
    expect(byName.get('Brief.md')).toBe(base64(assetBytes['/onboarding/project/Brief.md']))
    expect(byName.get('Page.html')).toBe(base64(assetBytes['/onboarding/project/Page.html']))
    expect(byName.get('Budget.xlsx')).toBe(base64(assetBytes['/onboarding/project/Budget.xlsx']))
    expect(byName.get('logo.png')).toBe(base64(assetBytes['/onboarding/logo.png']))
    expect(deps.fetchText).not.toHaveBeenCalledWith('/onboarding/project/Brief.md')
  })

  it('fetches the single English welcome body', async () => {
    const deps = makeDeps()
    await seedOnboardingPack(deps)

    expect(deps.fetchText).toHaveBeenCalledWith('/onboarding/manifest.json')
    expect(deps.fetchText).toHaveBeenCalledWith('/onboarding/welcome.md')
    expect(deps.fetchText).toHaveBeenCalledTimes(2)
  })

  it('fails when a first-run file cannot be added, after trying the others', async () => {
    const importFile = vi.fn(async (req: { filename: string }) => {
      if (req.filename === 'Page.html') throw new Error('disk full')
    })
    const deps = makeDeps({ importFile })

    await expect(seedOnboardingPack(deps)).rejects.toThrow('disk full')
    expect(importFile.mock.calls.map((call) => call[0].filename).sort()).toEqual([
      'Brief.md', 'Budget.xlsx', 'Page.html', 'logo.png',
    ])
  })
})
