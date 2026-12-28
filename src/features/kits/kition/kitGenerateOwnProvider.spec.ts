import { beforeEach, describe, expect, it, vi } from 'vitest'

import { createDefaultDesktopSettings } from '@/services/desktopSettings'
import type { DesktopSettingsState } from '@/types/desktopSettings'

const generateForKit = vi.hoisted(() => vi.fn())
const ensurePortalAccountSessionRestored = vi.hoisted(() => vi.fn())
const loaded = vi.hoisted(() => ({ settings: null as unknown }))

vi.mock('@/api/aiGenerate', () => ({ AiGenerateError: class extends Error {}, generateForKit }))
vi.mock('@/services/portalAccount', () => ({ ensurePortalAccountSessionRestored }))
vi.mock('@/services/desktopSettings', async () => ({
  ...await vi.importActual<object>('@/services/desktopSettings'),
  loadDesktopSettings: async () => loaded.settings,
}))

import { kitionGenerate } from './kitGenerate'

const ask = (output: 'text' | 'image' = 'text', model?: string) =>
  kitionGenerate({ purpose: 'rewrite', output, model, messages: [{ role: 'user', parts: [{ type: 'text', text: 'Shorten this.' }] }] })
const usedModel = () => generateForKit.mock.calls.at(-1)?.[0].runtimeModel

function store(change: (settings: DesktopSettingsState) => void = () => {}) {
  const settings = createDefaultDesktopSettings()
  change(settings)
  loaded.settings = settings
}

/** DeepSeek connected with the person's key; which provider is in use stays as it is. */
function connectDeepSeek(settings: DesktopSettingsState) {
  Object.assign(settings.providers.deepseek, { enabled: true, apiKey: 'sk-own', discoveredModels: ['deepseek-chat'] })
  settings.models.selectedModelByProvider.deepseek = 'deepseek-chat'
}

const signedOut = () => Promise.reject(Object.assign(new Error('Sign in to Kition'), { code: 'not_signed_in' }))
const unreachable = () => Promise.reject(Object.assign(new Error('portal unavailable'), { code: 'temporary_failure' }))

describe('a kit\'s AI with a provider of the person\'s own', () => {
  beforeEach(() => {
    generateForKit.mockReset().mockResolvedValue({ text: 'Short.', model: 'deepseek-chat' })
    ensurePortalAccountSessionRestored.mockReset().mockImplementation(signedOut)
  })

  it('uses it while Kition Cloud is still the provider in use and nobody is signed in', async () => {
    store(connectDeepSeek)
    await expect(ask()).resolves.toMatchObject({ text: 'Short.' })
    expect(usedModel()).toMatchObject({ provider_type: 'deepseek', model_name: 'deepseek-chat' })
  })

  it('uses it when the document names a Kition Cloud model and nobody is signed in', async () => {
    store((settings) => {
      connectDeepSeek(settings)
      settings.models.activeProvider = 'deepseek'
    })
    await ask('text', 'desktop:kition_console:gpt-5.5')
    expect(usedModel()).toMatchObject({ provider_type: 'deepseek' })
  })

  it('asks nothing of the account while it is in use', async () => {
    store((settings) => {
      connectDeepSeek(settings)
      settings.models.activeProvider = 'deepseek'
    })
    ensurePortalAccountSessionRestored.mockImplementation(unreachable)
    await ask()
    expect(usedModel()).toMatchObject({ provider_type: 'deepseek' })
    expect(ensurePortalAccountSessionRestored).not.toHaveBeenCalled()
  })

  it('says that the account cannot be reached while Kition Cloud is in use, and what to do', async () => {
    store(connectDeepSeek)
    ensurePortalAccountSessionRestored.mockImplementation(unreachable)
    await expect(ask()).rejects.toMatchObject({
      data: { reason: 'unavailable' },
      message: 'Kition Cloud is in use, and your Kition account could not be reached. Try again, or use another provider in Settings › Models & providers.',
    })
    expect(generateForKit).not.toHaveBeenCalled()
  })

  it('says how to set AI up when there is none', async () => {
    store()
    await expect(ask()).rejects.toMatchObject({
      data: { reason: 'unavailable' },
      message: 'Sign in to Kition to use Kition Cloud models, or save an API key of your own provider in Settings › Models & providers.',
    })
    store((settings) => { settings.models.activeProvider = 'openai' })
    await expect(ask()).rejects.toMatchObject({
      message: 'No AI model is set up. In Settings › Models & providers, sign in to Kition or save an API key of your own provider.',
    })
    await expect(ask('image')).rejects.toMatchObject({ message: expect.stringContaining('No image model is set up.') })
  })
})
