import { afterEach, describe, expect, it, vi } from 'vitest'

const openExternalURL = vi.hoisted(() => vi.fn(async () => undefined))
const checkForUpdates = vi.hoisted(() => vi.fn(async () => ({ phase: 'checking' })))
const openSettings = vi.hoisted(() => vi.fn())
const openFeedbackDialog = vi.hoisted(() => vi.fn())
/** Settings' guard: `stay` keeps an unsaved secret (Stay), otherwise the person may leave. */
const settings = vi.hoisted(() => ({ stay: false }))
const leaveSettings = vi.hoisted(() => vi.fn((leave: () => void) => { if (!settings.stay) leave() }))

vi.mock('@/services/desktop', () => ({ openExternalURL }))
vi.mock('@/services/desktopUpdates', () => ({ checkForUpdates }))
vi.mock('@/features/settings/public', () => ({ leaveSettings, openSettings }))
vi.mock('./feedbackDialog', () => ({ openFeedbackDialog }))

import { KITION_CHANGELOG_URL, KITION_DOCUMENTATION_URL, runHelpAction } from './helpActions'

afterEach(() => {
  vi.clearAllMocks()
  settings.stay = false
})

describe("the Help menu's actions", () => {
  it('opens the documentation and the changelog of Kition\'s repository in the browser', () => {
    expect(KITION_DOCUMENTATION_URL).toBe('https://github.com/KitionAI/kition#readme')
    expect(KITION_CHANGELOG_URL).toBe('https://github.com/KitionAI/kition/releases')
    expect(runHelpAction('help.documentation')).toBe(true)
    expect(runHelpAction('help.changelog')).toBe(true)
    expect(openExternalURL.mock.calls).toEqual([[KITION_DOCUMENTATION_URL], [KITION_CHANGELOG_URL]])
  })

  it('deep-links Keyboard Shortcuts to its Settings page and opens the feedback dialog', () => {
    runHelpAction('help.keyboardShortcuts')
    expect(openSettings).toHaveBeenCalledWith({ page: 'shortcuts' })
    runHelpAction('help.sendFeedback')
    expect(openFeedbackDialog).toHaveBeenCalledOnce()
  })

  it('checks for updates and shows Settings › Updates, where the result is', () => {
    runHelpAction('help.checkForUpdates')
    expect(openSettings).toHaveBeenCalledWith({ page: 'updates' })
    expect(checkForUpdates).toHaveBeenCalledOnce()
  })

  it('leaves the Settings page open now as Back does before it shows another, and stays when the person chose Stay', () => {
    settings.stay = true
    runHelpAction('help.keyboardShortcuts')
    runHelpAction('help.checkForUpdates')
    expect(leaveSettings).toHaveBeenCalledTimes(2)
    expect(openSettings).not.toHaveBeenCalled()
    expect(checkForUpdates).not.toHaveBeenCalled()
  })

  it("opens the community's pages in the browser, as the menu's rows do", () => {
    for (const action of ['community:discord', 'community:reddit', 'community:github', 'community:sponsor']) {
      expect(runHelpAction(action), action).toBe(true)
    }
    expect(openExternalURL.mock.calls).toEqual([
      ['https://discord.gg/xKu4UZp3q8'],
      ['https://www.reddit.com/r/Kition'],
      ['https://github.com/KitionAI/kition'],
      ['https://sponsor.kition.ai'],
    ])
  })

  it('leaves every other action to its owner', () => {
    for (const action of ['help.gettingStarted', 'help.reopenOnboarding', 'settings.open', 'toString', '']) {
      expect(runHelpAction(action), action).toBe(false)
    }
    expect(openSettings).not.toHaveBeenCalled()
    expect(openExternalURL).not.toHaveBeenCalled()
  })
})
