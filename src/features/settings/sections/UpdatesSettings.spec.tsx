import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, expect, it, vi } from 'vitest'

const calls = vi.hoisted(() => [] as string[])
vi.mock('@/services/desktopUpdates', () => ({
  getUpdateState: vi.fn(async () => ({ phase: 'idle' })),
  subscribeToUpdates: vi.fn(() => () => {}),
  checkForUpdates: vi.fn(async () => (calls.push('check'), { phase: 'up-to-date' })),
  downloadUpdate: vi.fn(),
  installUpdate: vi.fn(),
  setAutoCheckUpdates: vi.fn(),
  setBetaChannel: vi.fn(async (beta: boolean) => void calls.push(`beta ${beta}`)),
}))

import { UpdatesSettings } from './UpdatesSettings'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

vi.stubGlobal('__APP_VERSION__', '1.0.0')

let root: Root | null = null
afterEach(async () => {
  await act(async () => root?.unmount())
  root = null
})

it('looks at the other channel at once when the person switches to it', async () => {
  const container = document.createElement('div')
  await act(async () => {
    root = createRoot(container)
    root.render(createElement(UpdatesSettings))
  })
  expect(calls).toEqual([])
  const beta = container.querySelector<HTMLElement>('[data-setting-key="general.updateBetaChannel"] [role="switch"]')
  await act(async () => beta!.click())
  await vi.waitFor(() => expect(calls).toEqual(['beta true', 'check']))
})
