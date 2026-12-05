import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

const workspace = vi.hoisted(() => ({ items: [] as unknown[] }))

vi.mock('@/services/desktop', () => ({
  createWorkspaceFolder: vi.fn(async () => ({ root_path: '/ws', items: [], created_path: 'ok' })),
  importWorkspaceFile: vi.fn(async () => ({ root_path: '/ws', items: [], imported_path: 'ok' })),
  listWorkspaceDocuments: vi.fn(async () => ({ root_path: '/ws', items: workspace.items })),
  writeWorkspaceDocument: vi.fn(async () => ({})),
}))

vi.mock('@/lib/bundledAssets', () => ({
  resolveBundledAssetURL: (value: string) => `/${value.replace(/^\/+/, '')}`,
  readBundledAssetBytes: vi.fn(async () => new Uint8Array([1, 2, 3])),
  readBundledAssetText: vi.fn(async (url: string) => {
    if (url === '/onboarding/manifest.json') {
      return JSON.stringify({
        version: 1,
        folder: 'Getting Started',
        welcome: { filename: 'Welcome to Kition.md', asset: 'welcome.md', folder: 'Getting Started' },
        packs: [
          {
            id: 'sample',
            name: 'Sample Project',
            summary: 'One project, a file for each editor.',
            folder: 'Sample Project',
            firstRun: true,
            files: [
              { asset: 'project/Brief.md', filename: 'Brief.md' },
              { asset: 'project/Budget.xlsx', filename: 'Budget.xlsx' },
            ],
          },
          {
            id: 'extras',
            name: 'Extra Tables',
            summary: 'Ready-made tables.',
            folder: 'Extra Tables',
            files: [{ asset: 'templates/one.xlsx', filename: 'One.xlsx' }],
          },
        ],
      })
    }
    if (url === '/onboarding/guides.json') {
      return JSON.stringify({
        version: 1,
        guides: [{
          slug: 'receipts',
          displayName: 'Receipt Guide',
          summary: 'Receipts into fields.',
          intro: 'intro.md',
          seeds: [],
          tableFile: null,
        }],
      })
    }
    throw new Error(`unexpected ${url}`)
  }),
}))

import { importWorkspaceFile } from '@/services/desktop'
import { OnboardingGuidesPanel } from './OnboardingGuidesPanel'

;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true

let container: HTMLDivElement
let root: Root | null = null

async function flush() {
  for (let i = 0; i < 10; i += 1) await Promise.resolve()
}

async function mount() {
  container = document.createElement('div')
  document.body.appendChild(container)
  await act(async () => {
    root = createRoot(container)
    root.render(createElement(OnboardingGuidesPanel))
    await flush()
  })
}

function card(id: string): HTMLElement {
  const element = container.querySelector<HTMLElement>(`[data-testid="onboarding-pack-${id}"]`)
  if (!element) throw new Error(`no card ${id}`)
  return element
}

async function clickButtonIn(element: HTMLElement) {
  await act(async () => {
    element.querySelector('button')!.click()
    await flush()
  })
}

beforeEach(() => {
  vi.clearAllMocks()
  // The sample project was added on first run, and one of its files was deleted since.
  workspace.items = [{
    type: 'folder',
    path: 'Getting Started',
    name: 'Getting Started',
    children: [{
      type: 'folder',
      path: 'Getting Started/Sample Project',
      name: 'Sample Project',
      children: [{ type: 'file', path: 'Getting Started/Sample Project/Brief.md', name: 'Brief.md' }],
    }],
  }]
})

afterEach(() => {
  act(() => root?.unmount())
  root = null
  container.remove()
})

describe('OnboardingGuidesPanel', () => {
  it('lists the packs, with their size and whether they are in the workspace, before the guides', async () => {
    await mount()

    const text = container.textContent || ''
    expect(text).toContain('Sample data')
    expect(text.indexOf('Sample Project')).toBeLessThan(text.indexOf('Extra Tables'))
    expect(text.indexOf('Extra Tables')).toBeLessThan(text.indexOf('Receipt Guide'))

    const sample = card('sample')
    expect(sample.textContent).toContain('One project, a file for each editor.')
    expect(sample.textContent).toContain('2 files')
    expect(sample.textContent).toContain('Imported')
    expect(sample.querySelector('button')!.textContent).toBe('Add missing files')

    const extras = card('extras')
    expect(extras.textContent).toContain('Ready-made tables.')
    expect(extras.textContent).toContain('1 file')
    expect(extras.textContent).toContain('Not imported')
    expect(extras.querySelector('button')!.textContent).toContain('Import')
  })

  it('imports a pack that is not there into its folder under Getting Started', async () => {
    await mount()
    await clickButtonIn(card('extras'))

    expect(importWorkspaceFile).toHaveBeenCalledTimes(1)
    expect(importWorkspaceFile).toHaveBeenCalledWith({
      folder: 'Getting Started/Extra Tables',
      filename: 'One.xlsx',
      base64_content: 'AQID',
    })
    expect(container.querySelector('[role="status"]')?.textContent).toBe('Added 1 file to Getting Started/Extra Tables.')
  })

  it('adds only the missing files of a pack already there and says how many it kept', async () => {
    await mount()
    await clickButtonIn(card('sample'))

    expect(importWorkspaceFile).toHaveBeenCalledTimes(1)
    expect(importWorkspaceFile).toHaveBeenCalledWith(expect.objectContaining({
      folder: 'Getting Started/Sample Project',
      filename: 'Budget.xlsx',
    }))
    expect(container.querySelector('[role="status"]')?.textContent).toBe(
      'Added 1 file to Getting Started/Sample Project. Kept 1 file that was already there.',
    )
  })

  it('changes nothing when every file of the pack is there', async () => {
    workspace.items = [{
      type: 'folder',
      path: 'Getting Started',
      name: 'Getting Started',
      children: [{
        type: 'folder',
        path: 'Getting Started/Extra Tables',
        name: 'Extra Tables',
        children: [{ type: 'file', path: 'Getting Started/Extra Tables/One.xlsx', name: 'One.xlsx' }],
      }],
    }]
    await mount()
    await clickButtonIn(card('extras'))

    expect(importWorkspaceFile).not.toHaveBeenCalled()
    expect(container.querySelector('[role="status"]')?.textContent).toBe(
      'Every file of Extra Tables is already in Getting Started/Extra Tables. Nothing was changed.',
    )
  })
})
