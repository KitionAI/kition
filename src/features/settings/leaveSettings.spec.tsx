import { act, createElement, useEffect } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

/** Whether the page shown has a typed secret that is not saved. */
const page = vi.hoisted(() => ({ unsaved: false }))
vi.mock('@/features/settings/sections/GeneralSettings', async () => {
  const { useSettingsShell } = await import('@/features/settings/ui/settingsShell')
  return {
    GeneralSettings: () => {
      const shell = useSettingsShell()
      useEffect(() => shell.setUnsavedSecret('providers.apiKey', page.unsaved), [shell])
      return null
    },
  }
})

const { DesktopSettingsPage } = await import('./DesktopSettingsPage')
const { leaveSettings } = await import('./public')

let container: HTMLDivElement
let root: Root | null = null
const onClose = vi.fn()

async function showSettings() {
  container = document.createElement('div')
  document.body.appendChild(container)
  await act(async () => {
    root = createRoot(container)
    root.render(createElement(DesktopSettingsPage, { initialSection: 'general', onClose }))
  })
}

const button = (label: string) => Array.from(container.querySelectorAll('button')).find((each) => each.textContent?.trim() === label)

beforeEach(() => {
  page.unsaved = false
  onClose.mockClear()
})

afterEach(async () => {
  await act(async () => root?.unmount())
  root = null
  container?.remove()
})

describe('leaving Settings from elsewhere (leaveSettings)', () => {
  it('goes on at once while Settings is closed, or open with nothing to lose', async () => {
    const leave = vi.fn()
    leaveSettings(leave)
    expect(leave).toHaveBeenCalledTimes(1)
    await showSettings()
    await act(async () => leaveSettings(leave))
    expect(leave).toHaveBeenCalledTimes(2)
  })

  it('asks first when a typed secret is not saved: Stay goes nowhere, Discard goes on', async () => {
    page.unsaved = true
    await showSettings()
    const leave = vi.fn()
    await act(async () => leaveSettings(leave))
    expect(leave).not.toHaveBeenCalled()
    expect(container.querySelector('.settings-leave-prompt')).not.toBeNull()

    await act(async () => button('Stay')?.click())
    expect(leave).not.toHaveBeenCalled()
    expect(container.querySelector('.settings-leave-prompt')).toBeNull()

    await act(async () => leaveSettings(leave))
    await act(async () => button('Discard')?.click())
    expect(leave).toHaveBeenCalledTimes(1)
    expect(onClose).not.toHaveBeenCalled()
  })

  it('goes on at once again once the page is closed', async () => {
    page.unsaved = true
    await showSettings()
    await act(async () => root?.unmount())
    root = null
    const leave = vi.fn()
    leaveSettings(leave)
    expect(leave).toHaveBeenCalledTimes(1)
  })
})
