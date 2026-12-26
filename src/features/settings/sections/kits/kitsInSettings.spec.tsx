import { act, createElement } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'

;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true
;(globalThis as any).__APP_VERSION__ = 'test'
;(globalThis as any).__APP_COMMIT__ = 'test'
;(globalThis as any).__APP_BUILD_IDENTITY__ = 'test'
;(globalThis as any).__APP_BUILD_AT__ = '2026-12-25T00:00:00.000Z'

vi.mock('@/features/account/components/KitionAccountPanel', () => ({ KitionAccountPanel: () => null }))
vi.mock('@/features/settings/OnboardingGuidesPanel', () => ({ OnboardingGuidesPanel: () => null }))
vi.mock('@/features/kits/public', () => ({ kitCommands: vi.fn().mockResolvedValue([]) }))
vi.mock('@/api/kits', () => ({
  kitPrograms: vi.fn().mockResolvedValue({
    folder: '/home/me/.kition',
    kits: [{ kit: 'alpha', wanted: '0.2.1', inUse: null, pinned: false, size: 0, downloadSize: 7, state: 'absent' }],
    storage: { kits: 0, resources: 0, unused: 0 },
  }),
  kitProgramCommands: vi.fn().mockResolvedValue({ closed: [], open: [] }),
}))

const { installKitCatalog } = await import('@/lib/kitCatalog')
const { ConfirmProvider } = await import('@kition/tessera/ui')
const { DesktopSettingsPage } = await import('@/features/settings/DesktopSettingsPage')

it('goes back from a kit to the list on Esc, and closes Settings on the next', async () => {
  installKitCatalog([{ id: 'kit.alpha', name: 'Alpha', engine: { module: 'kit', class: 'Kit' }, formats: [{ id: 'alpha', extensions: ['.alp'] }] }])
  const container = document.body.appendChild(document.createElement('div'))
  const root = createRoot(container)
  const onClose = vi.fn()
  const find = (id: string) => container.querySelector<HTMLElement>(`[data-testid="${id}"]`)
  const escape = () => act(async () => {
    (document.activeElement ?? document.body).dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }))
  })
  await act(async () => {
    root.render(createElement(ConfirmProvider, null, createElement(DesktopSettingsPage, { initialSection: 'kits', onClose })))
  })
  await vi.waitFor(() => expect(find('kit-open')).not.toBeNull())

  await act(async () => { find('kit-open')!.click() })
  expect(find('kit-detail')).not.toBeNull()
  await escape()
  expect(find('kit-detail')).toBeNull()
  expect(find('kit-open')).not.toBeNull()
  expect(onClose).not.toHaveBeenCalled()

  await escape()
  expect(onClose).toHaveBeenCalledTimes(1)
  await act(async () => { root.unmount() })
  container.remove()
})
