import { describe, expect, it, vi } from 'vitest'

const settings = { models: { activeProvider: 'kition_console' } }
vi.mock('@/services/desktopSettings', () => ({ loadDesktopSettings: async () => settings }))
const restorePortalAccountSession = vi.fn()
vi.mock('@/services/portalAccount', () => ({ restorePortalAccountSession: () => restorePortalAccountSession() }))
const openSettings = vi.hoisted(() => vi.fn())
vi.mock('@/features/settings/public', () => ({ openSettings }))

describe('kitionActions', () => {
  it('opens Settings where the person sets up AI: Account when Kition Cloud needs a sign-in, else Models', async () => {
    const { kitionActions } = await import('./kitActions')
    restorePortalAccountSession.mockResolvedValue(null)
    await expect(kitionActions()['settings.open']({ section: 'ai' })).resolves.toEqual({ done: true })
    restorePortalAccountSession.mockResolvedValue({ token: 't' })
    await kitionActions()['settings.open']({ section: 'ai' })
    settings.models.activeProvider = 'openai'
    restorePortalAccountSession.mockResolvedValue(null)
    await kitionActions()['settings.open']({ section: 'ai' })
    await kitionActions()['settings.open']({ section: 'account' })
    expect(openSettings.mock.calls).toEqual([[{ page: 'account' }], [{ page: 'models' }], [{ page: 'models' }], [{ page: 'account' }]])
    await expect(kitionActions()['settings.open']({ section: 'developer' })).rejects.toMatchObject({ code: -32000, data: { reason: 'not-allowed' } })
    expect(openSettings).toHaveBeenCalledTimes(4)
  })
})
