import { beforeEach, describe, expect, it, vi } from 'vitest'

const apiMocks = vi.hoisted(() => ({
  discoverProviderModels: vi.fn(),
}))
const settingsMocks = vi.hoisted(() => ({
  loadDesktopSettings: vi.fn(),
  saveDesktopSettings: vi.fn(),
}))

vi.mock('@/api/desktop', () => ({
  discoverProviderModels: apiMocks.discoverProviderModels,
}))

vi.mock('@/services/desktopSettings', async () => {
  const actual = await vi.importActual<typeof import('@/services/desktopSettings')>('@/services/desktopSettings')
  settingsMocks.loadDesktopSettings.mockImplementation(actual.loadDesktopSettings)
  return {
    ...actual,
    loadDesktopSettings: settingsMocks.loadDesktopSettings,
    saveDesktopSettings: settingsMocks.saveDesktopSettings,
  }
})

import { createDefaultDesktopSettings, normalizeDesktopSettings } from '@/services/desktopSettings'
import { syncProviderModelCatalog } from '@/services/providerModelCatalog'

describe('syncProviderModelCatalog', () => {
  beforeEach(() => {
    vi.clearAllMocks()
    apiMocks.discoverProviderModels.mockResolvedValue({
      provider_type: 'kition_console',
      endpoint: 'https://kition.ai/api/llm/v1/models',
      models: ['gpt-image-2', 'gpt-5.5'],
      fetched_at: '2026-08-01T10:00:00Z',
    })
    settingsMocks.saveDesktopSettings.mockImplementation(async (settings) => settings)
  })

  it('selects and persists a usable Kition Cloud text model after sign-in', async () => {
    const settings = createDefaultDesktopSettings()
    settings.models.selectedModelByProvider.kition_console = 'gpt-image-2'

    const result = await syncProviderModelCatalog(
      settings,
      'kition_console',
      'No models returned.',
      true,
    )

    expect(apiMocks.discoverProviderModels).toHaveBeenCalledWith(expect.objectContaining({
      provider_type: 'kition_console',
    }))
    expect(result.providers.kition_console.discoveredModels).toEqual(['gpt-image-2', 'gpt-5.5'])
    expect(result.providers.kition_console.baseUrl).toBe('https://kition.ai/api/llm/v1')
    expect(result.models).toMatchObject({
      activeProvider: 'kition_console',
      selectedModelByProvider: { kition_console: 'gpt-5.5' },
      preferredDefaultModel: 'gpt-5.5',
      preferredChatModel: 'gpt-5.5',
      preferredWritingModel: 'gpt-5.5',
    })
  })

  it('lists DeepSeek models from the API root, not the Messages path', async () => {
    const settings = normalizeDesktopSettings({
      providers: { deepseek: { baseUrl: 'https://api.deepseek.com/anthropic', apiKey: 'sk-test' } },
    } as never)
    apiMocks.discoverProviderModels.mockResolvedValueOnce({ models: ['deepseek-chat'] })

    await syncProviderModelCatalog(settings, 'deepseek', 'none', false)

    expect(apiMocks.discoverProviderModels.mock.calls.at(-1)?.[0].base_url).toBe('https://api.deepseek.com')
  })

  describe('while the models are being listed', () => {
    /** Settings with a Kition Cloud sign-in and, after `change`, what the person did meanwhile. */
    const settingsWith = (change: (settings: ReturnType<typeof createDefaultDesktopSettings>) => void = () => {}) => {
      const settings = createDefaultDesktopSettings()
      settings.providers.kition_console.accessToken = 'portal-token'
      settings.providers.kition_console.enabled = true
      change(settings)
      return settings
    }

    it('keeps a provider the person connected and put in use', async () => {
      settingsMocks.loadDesktopSettings.mockResolvedValueOnce(settingsWith((settings) => {
        settings.providers.deepseek.apiKey = 'sk-own'
        settings.providers.deepseek.enabled = true
        settings.models.activeProvider = 'deepseek'
      }))

      const result = await syncProviderModelCatalog(settingsWith(), 'kition_console', 'none', true)

      expect(result.providers.deepseek).toMatchObject({ enabled: true, apiKey: 'sk-own' })
      expect(result.models.activeProvider).toBe('deepseek')
      expect(result.providers.kition_console.discoveredModels).toEqual(['gpt-image-2', 'gpt-5.5'])
    })

    it('leaves a provider off that the person disconnected', async () => {
      const disconnected = settingsWith((settings) => {
        settings.providers.kition_console.accessToken = ''
        settings.providers.kition_console.enabled = false
      })
      settingsMocks.loadDesktopSettings.mockResolvedValueOnce(disconnected)

      const result = await syncProviderModelCatalog(settingsWith(), 'kition_console', 'none', true)

      expect(result).toBe(disconnected)
      expect(settingsMocks.saveDesktopSettings).not.toHaveBeenCalled()
    })
  })
})
