import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { i18nReady } from '@/i18n'
import { KITION_KIT_HOST } from './kitionHost'
import { useWorkspacePicker, type WorkspacePickRequest } from './WorkspaceFilePicker'

vi.mock('@/services/desktop', async (original) => ({
  ...(await original<typeof import('@/services/desktop')>()),
  listWorkspaceDocuments: async () => ({
    items: [' Reports', 'Reports'].map((folder) => ({ path: folder, name: folder, type: 'folder', children: [{ path: `${folder}/A.pdf`, name: 'A.pdf', type: 'file' }] })),
  }),
}))

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

let root: Root
let host: HTMLElement
let pick: ReturnType<typeof useWorkspacePicker>['pick']
const byTestId = (id: string) => document.querySelector<HTMLElement>(`[data-testid="${id}"]`)
const rows = () => [...document.querySelectorAll<HTMLElement>('[data-testid="kit-file-picker-entry"]')]
const click = (element: HTMLElement | null | undefined, type = 'click') => act(async () => void element?.dispatchEvent(new MouseEvent(type, { bubbles: true })))

beforeEach(async () => {
  await i18nReady
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
  function Picker() {
    const picker = useWorkspacePicker('Plan.md')
    pick = picker.pick
    return picker.dialog
  }
  await act(async () => root.render(createElement(Picker)))
})
afterEach(() => {
  act(() => root.unmount())
  host.remove()
  delete window.kitionDesktop
  vi.restoreAllMocks()
})

/** Asks the picker; `answered` is what it gave the kit, `null` while it is open. */
async function asked(request: WorkspacePickRequest) {
  const answer = { answered: null as string[] | null }
  await act(async () => void pick(request).then((paths) => (answer.answered = paths)))
  await vi.waitFor(() => expect(rows()).toHaveLength(2))
  return answer
}

describe('a place whose path begins or ends with a space', () => {
  it('is refused with the reason when a file is saved there, and the one beside it is taken', async () => {
    const replaced = vi.fn()
    const answer = await asked({ purpose: 'Export', mode: 'save', accept: ['pdf'], suggestedName: 'A.pdf', confirmReplacement: replaced })
    await click(rows().find((row) => row.textContent === ' Reports'))
    await click(byTestId('kit-file-picker-confirm'))
    expect(byTestId('kit-file-picker-space')?.textContent).toContain('“ Reports/A.pdf” begins or ends with a space')
    expect(answer.answered).toBeNull()
    expect(replaced).not.toHaveBeenCalled()
    await click(rows().find((row) => row.textContent === 'Reports'))
    expect(byTestId('kit-file-picker-space')).toBeNull()
    await click(byTestId('kit-file-picker-confirm'))
    expect(answer.answered).toEqual(['Reports/A.pdf'])
    expect(replaced).toHaveBeenCalledWith('Reports/A.pdf')
  })

  it('is refused when a file is chosen there', async () => {
    const answer = await asked({ purpose: 'Open', mode: 'open', accept: ['pdf'] })
    await click(rows().find((row) => row.textContent?.endsWith(' Reports')), 'dblclick')
    expect(byTestId('kit-file-picker-space')).not.toBeNull()
    expect(answer.answered).toBeNull()
  })
})

describe('a place to save that has a file', () => {
  const save = (confirmReplacement: (path: string, version?: string) => void) =>
    asked({ purpose: 'Export', mode: 'save', accept: ['pdf'], suggestedName: 'A.pdf', confirmReplacement })
  const confirm = () => byTestId('kit-file-picker-confirm') as HTMLButtonElement

  it('is replaced only in the version the person was asked about', async () => {
    let answer = (_version: string | null) => {}
    vi.spyOn(KITION_KIT_HOST, 'stamp').mockImplementation(() => new Promise((resolve) => { answer = resolve }))
    const replaced = vi.fn()
    await save(replaced)
    // Nobody can answer a question about a file whose version is not known yet.
    expect(confirm().disabled).toBe(true)
    await act(async () => answer('v1'))
    expect(byTestId('kit-file-picker-replaces')?.textContent).toContain('A.pdf')
    vi.mocked(KITION_KIT_HOST.stamp).mockResolvedValue('v2')
    await click(confirm())
    expect(replaced.mock.calls).toEqual([['A.pdf', 'v1']])
  })

  it('is refused with the reason when its name has a backslash, whose file is not the one in that folder', async () => {
    vi.spyOn(KITION_KIT_HOST, 'stamp').mockResolvedValue('v1')
    const ChooseKitFiles = vi.fn(async () => ({ canceled: false, chosen: [{ workspace: 'Reports\\A.pdf' }] }))
    window.kitionDesktop = { ChooseKitFiles }
    const replaced = vi.fn()
    const answer = await save(replaced)
    await click(byTestId('kit-file-picker-import'))
    expect(ChooseKitFiles).toHaveBeenCalledOnce()
    expect(byTestId('kit-file-picker-space')?.textContent).toContain('“Reports\\A.pdf” has a backslash in its name')
    expect(answer.answered).toBeNull()
    expect(replaced).not.toHaveBeenCalled()
  })
})
