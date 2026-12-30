// @vitest-environment jsdom
import { act, StrictMode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { openUntitledDocument } from '@/features/kits/public'
import { notify } from '@/lib/notify'
import type { RenewedDocument } from '@/services/desktopClient/bridge'
import { KitFilePane } from './KitFilePane'
import type { KitEditorEntry } from './kitEditors'

vi.mock('@/lib/notify', () => ({ notify: { info: vi.fn(), error: vi.fn() } }))
vi.mock('@/features/extensions/public', () => ({ ExtensionPanelSlot: () => null }))
vi.mock('@/features/kits/public', () => ({ KitFrame: ({ path }: { path: string }) => <p data-testid="editor">{path}</p>, openUntitledDocument: vi.fn(() => true) }))

;(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

const kit = { embedded: {} } as unknown as KitEditorEntry
const opened = vi.fn()
const onOpen = (event: Event) => opened((event as CustomEvent).detail)
let root: Root
let box: HTMLElement

const find = (id: string) => box.querySelector<HTMLElement>(`[data-testid="${id}"]`)
const show = async (path: string, active = true) => {
  await act(async () => root.render(<StrictMode><KitFilePane kit={kit} path={path} active={active} /></StrictMode>))
}
const click = async (id: string) => act(async () => find(id)?.click())
/** The desktop: what it answers when it looks at the file, and when it makes the copy. */
function desktop(look: Partial<RenewedDocument> | Error, make?: Partial<RenewedDocument> | Error) {
  const answer = (value: Partial<RenewedDocument> | Error | undefined, path: string) =>
    value instanceof Error ? Promise.reject(value) : Promise.resolve({ path, earlier: true, versions_left: false, ...value })
  const renew = vi.fn((request: { path: string; make?: boolean }) => answer(request.make ? make : look, request.path))
  const read = vi.fn().mockResolvedValue(new Uint8Array([1, 2]).buffer)
  window.kitionDesktop = { RenewWorkspaceDocument: renew, ReadRenewedDocument: read }
  return { made: () => renew.mock.calls.filter(([request]) => request.make).length, read }
}

beforeEach(() => {
  box = document.createElement('div')
  root = createRoot(box)
  window.addEventListener('kition:workspace:open-path', onOpen)
})

afterEach(async () => {
  await act(async () => root.unmount())
  window.removeEventListener('kition:workspace:open-path', onOpen)
  delete window.kitionDesktop
  vi.clearAllMocks()
})

it('opens the copy of an earlier design in its place and says that the design is unchanged', async () => {
  const shell = desktop({}, { path: 'Work/Shop 2.kmockup' })
  await show('Work/Shop.kdesign')
  expect(find('editor')).toBeNull()
  expect(shell.made()).toBe(1)
  expect(opened.mock.calls).toEqual([[{ path: 'Work/Shop 2.kmockup', savedFrom: 'Work/Shop.kdesign' }]])
  const [message, options] = vi.mocked(notify.info).mock.calls[0]
  expect(message).toContain('Shop.kdesign')
  expect(message).toContain('Shop 2.kmockup')
  expect(message).toContain('unchanged')
  expect(message).not.toContain('Trash')
  expect(options).not.toHaveProperty('description')
})

it('says when versions of the design did not come with its copy', async () => {
  desktop({}, { path: 'Shop.kmockup', versions_left: true })
  await show('Shop.kdesign')
  expect(notify.info).toHaveBeenCalledOnce()
  expect(vi.mocked(notify.info).mock.calls[0][1]).toHaveProperty('description', expect.stringContaining('stay with the original'))
})

it('says so once the copy is there, also when its tab is out of sight by then', async () => {
  let finish = () => {}
  const made = new Promise<void>((resolve) => { finish = resolve })
  desktop({}, { path: 'Work/Late.kmockup', versions_left: true })
  const renew = window.kitionDesktop!.RenewWorkspaceDocument!
  window.kitionDesktop!.RenewWorkspaceDocument = async (request) => {
    if (request.make) await made
    return renew(request)
  }
  await show('Work/Late.kdesign')
  await show('Work/Late.kdesign', false)
  await act(async () => finish())
  // The person may never come back to this tab: they open the copy from the list, which says nothing of its versions.
  expect(opened).not.toHaveBeenCalled()
  expect(notify.info).toHaveBeenCalledExactlyOnceWith(expect.stringContaining('Late.kmockup'), expect.objectContaining({ description: expect.stringContaining('stay with the original') }))
  // The copy is there by now: it is opened, not made, and nothing is said twice.
  vi.mocked(notify.info).mockClear()
  desktop({}, { path: 'Work/Late.kmockup' })
  await show('Work/Late.kdesign')
  expect(opened).toHaveBeenCalledOnce()
  expect(vi.mocked(notify.info).mock.calls[0][1]).not.toHaveProperty('description')
})

it("opens today's designs and every other file in their editor", async () => {
  const shell = desktop({ earlier: false })
  await show('Poster.kdesign')
  expect(find('editor')?.textContent).toBe('Poster.kdesign')
  await show('Shop.kmockup')
  expect(find('editor')?.textContent).toBe('Shop.kmockup')
  expect(shell.made()).toBe(0)
  expect(opened).not.toHaveBeenCalled()
})

it('makes no copy for a tab nobody looks at', async () => {
  const shell = desktop({}, { path: 'Shop.kmockup' })
  await show('Shop.kdesign', false)
  expect(find('editor')).toBeNull()
  expect(shell.made()).toBe(0)
  expect(opened).not.toHaveBeenCalled()
  await show('Shop.kdesign', true)
  expect(shell.made()).toBe(1)
  expect(opened).toHaveBeenCalledTimes(1)
})

it('never gives an earlier design to the editor of today when its copy cannot be made', async () => {
  const shell = desktop({}, new Error('Permission denied (os error 13)'))
  await show('Work/Shop.kdesign')
  expect(find('editor')).toBeNull()
  expect(opened).not.toHaveBeenCalled()
  expect(find('renewal-failed')?.textContent).toContain('The file is unchanged')
  expect(find('file-notice-detail')?.textContent).toBe('Permission denied (os error 13)')
  // The copy opens unsaved: its first save asks where.
  await click('renewal-open-copy')
  expect(shell.read).toHaveBeenCalledWith({ path: 'Work/Shop.kdesign' })
  expect(openUntitledDocument).toHaveBeenCalledWith({ bytes: new Uint8Array([1, 2]), name: 'Shop.kmockup', whenSaved: expect.stringContaining('“Shop.kdesign” has stay with it') })
  expect(notify.error).not.toHaveBeenCalled()
  // Without an editor for it nothing opened, and nobody says that it did.
  vi.mocked(openUntitledDocument).mockReturnValueOnce(false)
  await click('renewal-open-copy')
  expect(notify.error).toHaveBeenCalledExactlyOnceWith('Could not open Shop.kmockup', { description: expect.stringContaining('no editor for Shop.kmockup') })
  // Tried again, it stays an error, or opens once the folder takes the copy.
  desktop({}, new Error('Permission denied (os error 13)'))
  await click('renewal-retry')
  expect(find('editor')).toBeNull()
  expect(find('renewal-failed')).not.toBeNull()
  desktop({}, { path: 'Work/Shop.kmockup' })
  await click('renewal-retry')
  expect(find('renewal-failed')).toBeNull()
  expect(opened).toHaveBeenCalledWith({ path: 'Work/Shop.kmockup', savedFrom: 'Work/Shop.kdesign' })
})

it('opens no editor for a file it could not look at, and offers no copy of one too large', async () => {
  desktop(new Error('Input/output error'))
  await show('Shop.kdesign')
  expect(find('editor')).toBeNull()
  expect(find('renewal-failed')).not.toBeNull()
  expect(find('renewal-open-copy')).toBeNull()
  desktop({}, new Error('this design is too large to copy: the file is larger than 2048 MB'))
  await show('Large.kdesign')
  expect(find('renewal-failed')?.textContent).toContain('larger than Kition can copy')
  expect(find('renewal-open-copy')).toBeNull()
})
