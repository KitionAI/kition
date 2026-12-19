import { act, createElement, type ReactElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, describe, expect, it, vi } from 'vitest'

import { NumberRow, SwitchRow } from './rows'
import { SecretRow } from './SecretRow'
import { SettingsRow } from './SettingsRow'
import { SettingsShellContext } from './settingsShell'

;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true

let container: HTMLDivElement
let root: Root | null = null

async function mount(node: ReactElement) {
  container = document.createElement('div')
  document.body.appendChild(container)
  await act(async () => {
    root = createRoot(container)
    root.render(node)
  })
}

afterEach(async () => {
  await act(async () => root?.unmount())
  root = null
  container?.remove()
})

function type(input: HTMLInputElement, value: string) {
  Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(input, value)
  input.dispatchEvent(new Event('input', { bubbles: true }))
}

function button(label: string) {
  return Array.from(container.querySelectorAll('button')).find((item) => item.textContent?.trim() === label) as HTMLButtonElement
}

describe('SettingsRow', () => {
  it('names its setting and shows a failed save on the row', async () => {
    await mount(createElement(SettingsRow, { title: 'Theme', settingKey: 'general.theme', error: 'disk full' }))
    const row = container.querySelector('[data-setting-key="general.theme"]')!
    expect(row.textContent).toContain('Theme')
    expect(row.querySelector('[role="alert"]')?.textContent).toBe('disk full')
  })
})

describe('SwitchRow', () => {
  it('is a switch, and offers Reset to default only while it differs from the default', async () => {
    const onCheckedChange = vi.fn()
    await mount(createElement(SwitchRow, { title: 'Debug mode', checked: true, defaultChecked: false, onCheckedChange }))
    const toggle = container.querySelector('[role="switch"]') as HTMLButtonElement
    expect(toggle.getAttribute('aria-checked')).toBe('true')
    const reset = container.querySelector('.settings-row-reset') as HTMLButtonElement
    expect(reset.getAttribute('aria-label')).toBe('Reset Debug mode to default')
    await act(async () => reset.click())
    expect(onCheckedChange).toHaveBeenCalledWith(false)

    await act(async () => root!.render(createElement(SwitchRow, { title: 'Debug mode', checked: false, defaultChecked: false, onCheckedChange })))
    expect(container.querySelector('.settings-row-reset')).toBeNull()
  })
})

describe('NumberRow', () => {
  const props = { title: 'Code font size', value: 14, min: 12, max: 18, defaultValue: 14, unit: 'px' }

  it('commits on blur or Enter and shows the default', async () => {
    const onCommit = vi.fn()
    await mount(createElement(NumberRow, { ...props, onCommit }))
    expect(container.textContent).toContain('Default: 14 px')
    const input = container.querySelector('input') as HTMLInputElement
    await act(async () => type(input, '16'))
    expect(onCommit).not.toHaveBeenCalled()
    await act(async () => input.dispatchEvent(new FocusEvent('focusout', { bubbles: true })))
    expect(onCommit).toHaveBeenCalledWith(16)
    await act(async () => type(input, '17'))
    await act(async () => input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true })))
    expect(onCommit).toHaveBeenLastCalledWith(17)
  })

  it('puts an out-of-range number back', async () => {
    const onCommit = vi.fn()
    await mount(createElement(NumberRow, { ...props, onCommit }))
    const input = container.querySelector('input') as HTMLInputElement
    await act(async () => type(input, '40'))
    await act(async () => input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true })))
    expect(onCommit).not.toHaveBeenCalled()
    expect(input.value).toBe('14')
  })
})

describe('SecretRow', () => {
  it('saves only on Save, then says Saved; leaving before that is guarded', async () => {
    const onSave = vi.fn().mockResolvedValue(undefined)
    const setUnsavedSecret = vi.fn()
    await mount(createElement(
      SettingsShellContext.Provider,
      { value: { setUnsavedSecret } },
      createElement(SecretRow, { title: 'API key', settingKey: 'providers.apiKey', stored: false, onSave }),
    ))
    const input = container.querySelector('input[aria-label="API key"]') as HTMLInputElement
    expect(button('Save').disabled).toBe(true)
    await act(async () => type(input, 'sk-new'))
    expect(setUnsavedSecret).toHaveBeenLastCalledWith('providers.apiKey', true)
    expect(onSave).not.toHaveBeenCalled()
    await act(async () => button('Save').click())
    expect(onSave).toHaveBeenCalledWith('sk-new')
    expect(container.querySelector('[role="status"]')?.textContent).toBe('Saved')
    expect(input.value).toBe('')
    expect(setUnsavedSecret).toHaveBeenLastCalledWith('providers.apiKey', false)
  })

  it('shows a failed save on its row and keeps what was typed', async () => {
    const onSave = vi.fn().mockRejectedValue(new Error('keychain locked'))
    await mount(createElement(SecretRow, { title: 'API key', settingKey: 'providers.apiKey', stored: true, onSave }))
    const input = container.querySelector('input[aria-label="API key"]') as HTMLInputElement
    expect(input.placeholder).toBe('••••••••')
    await act(async () => type(input, 'sk-new'))
    await act(async () => button('Save').click())
    expect(container.querySelector('[role="alert"]')?.textContent).toBe('keychain locked')
    expect(input.value).toBe('sk-new')
  })
})
