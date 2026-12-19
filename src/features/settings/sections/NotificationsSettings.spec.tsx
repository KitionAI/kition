import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

vi.mock('@/services/desktopSettings', async () => {
  const actual: any = await vi.importActual('@/services/desktopSettings')
  return {
    ...actual,
    loadDesktopSettings: vi.fn(async () => actual.createDefaultDesktopSettings()),
    saveDesktopSettings: vi.fn(async (settings: any) => settings),
  }
})

import { NotificationsSettings } from './NotificationsSettings'
import * as desktopSettings from '@/services/desktopSettings'

;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true

const save = vi.mocked(desktopSettings.saveDesktopSettings)
let container: HTMLDivElement
let root: Root | null = null

async function mount() {
  container = document.createElement('div')
  document.body.appendChild(container)
  await act(async () => {
    root = createRoot(container)
    root.render(createElement(NotificationsSettings))
  })
  await act(async () => {
    for (let i = 0; i < 5; i += 1) await Promise.resolve()
  })
}

function toggle(settingKey: string) {
  return container.querySelector<HTMLButtonElement>(`[data-setting-key="${settingKey}"] [role="switch"]`)!
}

describe('NotificationsSettings', () => {
  beforeEach(() => {
    vi.clearAllMocks()
  })

  afterEach(async () => {
    await act(async () => { root?.unmount() })
    root = null
    container?.remove()
  })

  it('has a switch for the system notification, the sound and tips, each saved at once', async () => {
    await mount()
    expect(toggle('notifications.systemNotifications').getAttribute('aria-checked')).toBe('true')
    expect(toggle('notifications.sound').getAttribute('aria-checked')).toBe('false')
    expect(toggle('notifications.showTips').getAttribute('aria-checked')).toBe('true')

    await act(async () => { toggle('notifications.sound').click() })
    await act(async () => { toggle('notifications.showTips').click() })
    await act(async () => { toggle('notifications.systemNotifications').click() })
    await act(async () => {
      for (let i = 0; i < 5; i += 1) await Promise.resolve()
    })
    expect(save.mock.calls.at(-1)![0].notifications).toEqual({ systemNotifications: false, sound: true, showTips: false })
  })
})
