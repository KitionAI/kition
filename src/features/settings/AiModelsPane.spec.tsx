import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

const accountMock = vi.hoisted(() => ({
  current: {} as any,
}))
const apiMocks = vi.hoisted(() => ({
  discoverProviderModels: vi.fn(),
}))

vi.mock('@/features/account/hooks/useKitionAccount', () => ({
  useKitionAccount: () => accountMock.current,
}))

vi.mock('@/api/desktop', () => ({
  discoverProviderModels: apiMocks.discoverProviderModels,
}))

vi.mock('@/services/desktopSettings', async () => {
  const actual: any = await vi.importActual('@/services/desktopSettings')
  return {
    ...actual,
    loadDesktopSettings: vi.fn(async () => actual.createDefaultDesktopSettings()),
    saveDesktopSettings: vi.fn(async (settings) => settings),
  }
})

import { AiModelsPane } from './AiModelsPane'
import * as desktopSettings from '@/services/desktopSettings'
import { desktopProviderCatalog } from '@/services/desktopSettings'

;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true

let container: HTMLDivElement
let root: Root | null = null

async function mount(node: ReturnType<typeof createElement>) {
  container = document.createElement('div')
  document.body.appendChild(container)
  await act(async () => {
    root = createRoot(container)
    root.render(node)
    await Promise.resolve()
    await Promise.resolve()
    await new Promise((resolve) => window.setTimeout(resolve, 0))
  })
}

describe('AiModelsPane', () => {
  beforeEach(async () => {
    await act(async () => { root?.unmount() })
    root = null
    container?.remove()
    accountMock.current = {
      state: { status: 'signed_out', session: null, errorMessage: '' },
      ensureReady: vi.fn().mockResolvedValue(null),
      cancelConnect: vi.fn(),
      logout: vi.fn().mockResolvedValue(undefined),
    }
    apiMocks.discoverProviderModels.mockReset()
    apiMocks.discoverProviderModels.mockResolvedValue({
      models: ['gpt-5.5', 'gpt-image-2'],
      fetched_at: '2026-07-29T10:00:00Z',
    })
  })

  it('renders every configured provider in the rail', async () => {
    await mount(createElement(AiModelsPane))
    const rows = container.querySelectorAll('.settings-provider-row')
    expect(rows.length).toBe(desktopProviderCatalog.length)
    expect(rows[0]?.textContent).toContain('Kition Cloud')
    expect(Array.from(rows).some((row) => row.textContent?.includes('DeepSeek'))).toBe(true)
    expect(Array.from(rows).some((row) => row.textContent?.includes('Kimi'))).toBe(true)
  })

  it('shows each provider with its own logo', async () => {
    await mount(createElement(AiModelsPane))
    const logos = Array.from(container.querySelectorAll('.settings-provider-row')).map((row) => row.querySelector('[data-provider]'))
    expect(logos.map((logo) => logo?.getAttribute('data-provider'))).toEqual(desktopProviderCatalog.map((provider) => provider.kind))
    expect(new Set(logos.map((logo) => logo?.innerHTML)).size).toBe(desktopProviderCatalog.length)
  })

  it('shows the Kimi API key configuration', async () => {
    await mount(createElement(AiModelsPane))
    const kimiRow = Array.from(container.querySelectorAll<HTMLButtonElement>('.settings-provider-row'))
      .find((row) => row.textContent?.includes('Kimi'))!

    await act(async () => { kimiRow.click() })

    expect(container.querySelector('.settings-provider-editor-head')?.textContent).toContain('Moonshot AI models')
    expect(container.querySelector<HTMLInputElement>('input[aria-label="API key"]')).not.toBeNull()
  })

  it('does not render the placeholder default model section', async () => {
    await mount(createElement(AiModelsPane))

    expect(container.textContent).not.toContain('Default model')
    expect(container.textContent).not.toContain('Used by new agents and chats')
  })

  it('switches the active provider on click', async () => {
    await mount(createElement(AiModelsPane))
    const rows = container.querySelectorAll<HTMLButtonElement>('.settings-provider-row')
    await act(async () => { rows[2].click() })
    const active = container.querySelector('.settings-provider-row.is-active')
    expect(active).toBe(rows[2])
  })

  it('shows Kition Cloud as signed out without a connected indicator', async () => {
    await mount(createElement(AiModelsPane))
    const rows = Array.from(container.querySelectorAll<HTMLButtonElement>('.settings-provider-row'))
    const cloudRow = rows.find((row) => row.textContent?.includes('Kition Cloud'))!
    await act(async () => { cloudRow.click() })

    expect(cloudRow.querySelector('.settings-provider-dot')?.classList.contains('is-on')).toBe(false)
    expect(container.querySelector('[data-testid="kition-account-connect"]')?.textContent).toContain('Sign in')
    expect(Array.from(container.querySelectorAll('button')).some((button) => button.textContent?.trim() === 'Advanced')).toBe(false)
    expect(Array.from(container.querySelectorAll('button')).some((button) => button.textContent?.trim() === 'Disconnect')).toBe(false)
  })

  it('shows a connected indicator and Disconnect only when the account is ready', async () => {
    accountMock.current.state = { status: 'ready', session: { access_token: 'token' }, errorMessage: '' }
    await mount(createElement(AiModelsPane))
    const rows = Array.from(container.querySelectorAll<HTMLButtonElement>('.settings-provider-row'))
    const cloudRow = rows.find((row) => row.textContent?.includes('Kition Cloud'))!
    await act(async () => { cloudRow.click() })

    expect(cloudRow.querySelector('.settings-provider-dot')?.classList.contains('is-on')).toBe(true)
    expect(container.querySelector('[data-testid="kition-account-connect"]')).toBeNull()
    expect(container.querySelector('[data-testid="kition-cloud-model-list"]')?.textContent).toContain('gpt-5.5')
    expect(container.querySelector('[data-testid="kition-cloud-model-list"]')?.textContent).toContain('gpt-image-2')
    expect(container.querySelector('[data-testid="kition-cloud-model-list"]')?.textContent).not.toContain('gpt-image-1')
    expect(container.querySelector('[data-testid="kition-cloud-model-list"]')?.textContent).not.toContain('dall-e-3')
    expect(container.textContent).not.toContain('3 hosted models available')
    expect(apiMocks.discoverProviderModels).toHaveBeenCalledWith(expect.objectContaining({
      provider_type: 'kition_console',
    }))
    expect(Array.from(container.querySelectorAll('button')).some((button) => button.textContent?.trim() === 'Disconnect')).toBe(true)
  })

  it('keeps low-credit accounts connected and usable', async () => {
    accountMock.current.state = {
      status: 'credits_low',
      session: { access_token: 'token', credit_total: 100, credit_balance: 20 },
      errorMessage: '',
    }
    await mount(createElement(AiModelsPane))
    const rows = Array.from(container.querySelectorAll<HTMLButtonElement>('.settings-provider-row'))
    const cloudRow = rows.find((row) => row.textContent?.includes('Kition Cloud'))!
    await act(async () => { cloudRow.click() })

    expect(cloudRow.querySelector('.settings-provider-dot')?.classList.contains('is-on')).toBe(true)
    expect(container.querySelector('[data-testid="kition-account-status"]')?.textContent).toContain('credits low')
    expect(container.querySelector('[data-testid="kition-account-connect"]')).toBeNull()
  })

  it('shows top-up recovery while keeping sign-out available when credits are empty', async () => {
    accountMock.current.state = {
      status: 'credits_empty',
      session: { access_token: 'token', credit_total: 100, credit_balance: 0 },
      errorMessage: '',
    }
    await mount(createElement(AiModelsPane))
    const rows = Array.from(container.querySelectorAll<HTMLButtonElement>('.settings-provider-row'))
    const cloudRow = rows.find((row) => row.textContent?.includes('Kition Cloud'))!
    await act(async () => { cloudRow.click() })

    expect(cloudRow.querySelector('.settings-provider-dot')?.classList.contains('is-on')).toBe(false)
    expect(container.querySelector('[data-testid="kition-account-connect"]')?.textContent).toContain('Top up credits')
    expect(Array.from(container.querySelectorAll('button')).some((button) => button.textContent?.trim() === 'Disconnect')).toBe(true)
  })

  it('opens the custom provider form from Add custom', async () => {
    await mount(createElement(AiModelsPane))
    const addCustom = Array.from(container.querySelectorAll<HTMLButtonElement>('button'))
      .find((button) => button.textContent?.trim() === 'Add custom')!

    await act(async () => { addCustom.click() })

    const active = container.querySelector('.settings-provider-row.is-active')
    expect(active?.textContent).toContain('Custom')
    expect(container.querySelector('.settings-provider-editor-head')?.textContent).toContain('Custom')
    expect(container.querySelector<HTMLInputElement>('input[placeholder="https://api.example.com/v1"]')).not.toBeNull()
  })

  it('removes a stored API key of a provider that was never connected', async () => {
    const actual: any = await vi.importActual('@/services/desktopSettings')
    localStorage.setItem('desktop.provider.anthropic.apiKey.v1', 'sk-stored')
    const stored = async () => {
      const settings = actual.createDefaultDesktopSettings()
      settings.providers.anthropic.apiKey = 'sk-stored'
      return settings
    }
    vi.mocked(desktopSettings.loadDesktopSettings).mockImplementationOnce(stored).mockImplementationOnce(stored)
    vi.mocked(desktopSettings.saveDesktopSettings).mockImplementationOnce(actual.saveDesktopSettings)
    await mount(createElement(AiModelsPane))
    const row = Array.from(container.querySelectorAll<HTMLButtonElement>('.settings-provider-row'))
      .find((item) => item.textContent?.includes('Anthropic'))!
    await act(async () => { row.click() })
    const button = (name: string) => Array.from(container.querySelectorAll<HTMLButtonElement>('button'))
      .find((item) => item.textContent?.trim() === name)
    expect(button('Disconnect')).toBeUndefined()

    await act(async () => {
      button('Clear')!.click()
      await new Promise((resolve) => window.setTimeout(resolve, 0))
    })

    expect(desktopSettings.saveDesktopSettings).toHaveBeenLastCalledWith(
      expect.anything(),
      { clearProviderSecrets: ['anthropic'] },
    )
    expect(localStorage.getItem('desktop.provider.anthropic.apiKey.v1')).toBeNull()
    expect(button('Clear')).toBeUndefined()
  })

  it('deletes the stored API key when a provider is disconnected', async () => {
    const actual: any = await vi.importActual('@/services/desktopSettings')
    localStorage.setItem('desktop.provider.openai.apiKey.v1', 'sk-stored')
    vi.mocked(desktopSettings.loadDesktopSettings).mockImplementationOnce(async () => {
      const settings = actual.createDefaultDesktopSettings()
      settings.providers.openai.enabled = true
      settings.providers.openai.apiKey = 'sk-stored'
      return settings
    })
    vi.mocked(desktopSettings.saveDesktopSettings).mockImplementationOnce(actual.saveDesktopSettings)
    await mount(createElement(AiModelsPane))
    const openaiRow = Array.from(container.querySelectorAll<HTMLButtonElement>('.settings-provider-row'))
      .find((row) => row.textContent?.includes('OpenAI'))!
    await act(async () => { openaiRow.click() })
    const disconnect = Array.from(container.querySelectorAll<HTMLButtonElement>('button'))
      .find((button) => button.textContent?.trim() === 'Disconnect')!
    await act(async () => { disconnect.click() })
    const confirm = container.querySelector<HTMLButtonElement>('.disconnect-dialog-actions button:last-child')!

    await act(async () => {
      confirm.click()
      await new Promise((resolve) => window.setTimeout(resolve, 0))
    })

    expect(desktopSettings.saveDesktopSettings).toHaveBeenLastCalledWith(
      expect.anything(),
      { clearProviderSecrets: ['openai'] },
    )
    expect(localStorage.getItem('desktop.provider.openai.apiKey.v1')).toBeNull()
    expect(container.querySelector('.disconnect-dialog')).toBeNull()
    expect(container.querySelector<HTMLInputElement>('input[aria-label="API key"]')?.value).toBe('')
  })

  describe('the provider AI uses', () => {
    /** Loads and saves one set of settings, as the app does. */
    async function keepSettings(change: (settings: any) => void = () => {}) {
      const actual: any = await vi.importActual('@/services/desktopSettings')
      const kept = { current: actual.createDefaultDesktopSettings() }
      change(kept.current)
      vi.mocked(desktopSettings.loadDesktopSettings).mockImplementation(async () => kept.current)
      vi.mocked(desktopSettings.saveDesktopSettings).mockImplementation(async (settings) => (kept.current = settings))
      return kept
    }
    afterEach(async () => {
      const actual: any = await vi.importActual('@/services/desktopSettings')
      vi.mocked(desktopSettings.loadDesktopSettings).mockImplementation(async () => actual.createDefaultDesktopSettings())
      vi.mocked(desktopSettings.saveDesktopSettings).mockImplementation(async (settings) => settings)
    })

    const settle = () => act(async () => { await new Promise((resolve) => window.setTimeout(resolve, 0)) })
    const button = (name: string) => Array.from(container.querySelectorAll<HTMLButtonElement>('button'))
      .find((item) => item.textContent?.trim() === name)
    const inUseRow = () => container.querySelector('[data-setting-key="models.activeProvider"]')!
    async function choose(provider: string) {
      const row = Array.from(container.querySelectorAll<HTMLButtonElement>('.settings-provider-row'))
        .find((item) => item.textContent?.includes(provider))!
      await act(async () => { row.click() })
    }
    async function saveKey(key: string) {
      const input = container.querySelector<HTMLInputElement>('input[aria-label="API key"]')!
      await act(async () => {
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(input, key)
        input.dispatchEvent(new Event('input', { bubbles: true }))
      })
      await act(async () => { button('Save')!.click() })
      await settle()
    }

    it('connects a provider and puts it in use when its key is saved', async () => {
      const kept = await keepSettings()
      apiMocks.discoverProviderModels.mockResolvedValue({ models: ['deepseek-chat'], fetched_at: '2026-12-27T10:00:00Z' })
      await mount(createElement(AiModelsPane))
      await choose('DeepSeek')
      expect(inUseRow().textContent).toContain('Save an API key to use this provider for AI.')

      await saveKey('sk-own')

      expect(kept.current.providers.deepseek).toMatchObject({ enabled: true, apiKey: 'sk-own', discoveredModels: ['deepseek-chat'] })
      expect(kept.current.models.activeProvider).toBe('deepseek')
      expect(inUseRow().textContent).toContain('In use')
    })

    it('says what is missing when the models of a saved key cannot be listed', async () => {
      const kept = await keepSettings()
      apiMocks.discoverProviderModels.mockRejectedValue(new Error('401 Unauthorized'))
      await mount(createElement(AiModelsPane))
      await choose('DeepSeek')
      await saveKey('sk-wrong')

      expect(kept.current.providers.deepseek).toMatchObject({ enabled: false, apiKey: 'sk-wrong' })
      expect(container.querySelector('.settings-provider-metadata')?.textContent).toContain('401 Unauthorized')
      expect(inUseRow().textContent).toContain('The key is saved, but the models of this provider are not listed yet.')
      await choose('OpenAI')
      expect(container.querySelector('.settings-provider-metadata')?.textContent).not.toContain('401 Unauthorized')
    })

    it('keeps the provider in use when a connected one gets a new key', async () => {
      const kept = await keepSettings((settings) => {
        Object.assign(settings.providers.deepseek, { enabled: true, apiKey: 'sk-own', discoveredModels: ['deepseek-chat'] })
        Object.assign(settings.providers.openai, { enabled: true, apiKey: 'sk-old', discoveredModels: ['gpt-5.5'] })
        settings.models.activeProvider = 'deepseek'
      })
      await mount(createElement(AiModelsPane))
      await choose('OpenAI')
      await saveKey('sk-new')
      expect(kept.current.providers.openai.apiKey).toBe('sk-new')
      expect(kept.current.models.activeProvider).toBe('deepseek')
    })

    it('puts a connected provider in use with one button', async () => {
      const kept = await keepSettings((settings) => {
        Object.assign(settings.providers.deepseek, { enabled: true, apiKey: 'sk-own', discoveredModels: ['deepseek-chat'] })
      })
      await mount(createElement(AiModelsPane))
      await choose('DeepSeek')
      expect(inUseRow().textContent).not.toContain('In use')

      await act(async () => { button('Use this provider')!.click() })
      await settle()

      expect(kept.current.models.activeProvider).toBe('deepseek')
      expect(inUseRow().textContent).toContain('In use')
      expect(button('Use this provider')).toBeUndefined()
    })
  })
})
