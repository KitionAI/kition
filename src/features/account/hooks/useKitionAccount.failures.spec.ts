import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { setCurrentLocale } from '@/i18n'

const mocks = vi.hoisted(() => ({
  clearPortalAccountSession: vi.fn(),
  connectPortalAccount: vi.fn(),
  disconnectPortalAccount: vi.fn(),
  loadStoredPortalAccountSession: vi.fn(),
  restorePortalAccountSession: vi.fn(),
}))

vi.mock('@/services/portalAccount', () => ({
  ...mocks,
  isAbortError: (error: unknown) => error instanceof Error && error.name === 'AbortError',
  PORTAL_ACCOUNT_SESSION_CHANGED_EVENT: 'portal-account-session-changed',
}))

import { useKitionAccount } from './useKitionAccount'

;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true

let container: HTMLDivElement
let root: Root | null = null

async function renderAccountHook() {
  const ref: { current: ReturnType<typeof useKitionAccount> | null } = { current: null }
  function Harness() {
    ref.current = useKitionAccount()
    return null
  }
  await act(async () => {
    root = createRoot(container)
    root.render(createElement(Harness))
    await Promise.resolve()
    await Promise.resolve()
  })
  return ref
}

/** A failure of the account service: its code, and the service's English message. */
function failure(code: string, message: string) {
  return Object.assign(new Error(message), { code })
}

beforeEach(async () => {
  await setCurrentLocale('fr-FR')
  container = document.createElement('div')
  document.body.appendChild(container)
  for (const mock of Object.values(mocks)) mock.mockReset()
  mocks.restorePortalAccountSession.mockResolvedValue(null)
  mocks.loadStoredPortalAccountSession.mockResolvedValue(null)
  mocks.clearPortalAccountSession.mockResolvedValue(undefined)
  mocks.disconnectPortalAccount.mockResolvedValue(undefined)
})

afterEach(async () => {
  await act(async () => {
    root?.unmount()
  })
  root = null
  container.remove()
  await setCurrentLocale('en-US')
  window.localStorage.clear()
})

describe('useKitionAccount failures', () => {
  it('says an expired sign-in in the interface language, not the service English', async () => {
    mocks.restorePortalAccountSession.mockRejectedValue(failure('expired', 'Your Kition sign-in has expired. Sign in again to continue.'))
    const ref = await renderAccountHook()
    expect(ref.current?.state.status).toBe('expired')
    expect(ref.current?.state.errorMessage).toBe('Votre connexion à Kition a expiré. Reconnectez-vous pour continuer.')
  })

  it('says a restore that failed for now in the interface language', async () => {
    mocks.restorePortalAccountSession.mockRejectedValue(failure('temporary_failure', 'Kition Account could not be restored. Please try again.'))
    const ref = await renderAccountHook()
    expect(ref.current?.state.status).toBe('temporary_error')
    expect(ref.current?.state.errorMessage).toBe("Le Compte Kition n'a pas pu être restauré. Réessayez.")
  })

  it('says each way a sign-in ends unfinished in the interface language', async () => {
    const ref = await renderAccountHook()
    for (const [code, text] of [
      ['sign_in_failed', 'La connexion au Compte Kition a échoué. Réessayez.'],
      ['sign_in_expired', "La connexion au Compte Kition a expiré avant d'aboutir. Recommencez."],
      ['sign_in_invalid', 'La connexion au Compte Kition a échoué. Réessayez.'],
    ]) {
      mocks.connectPortalAccount.mockRejectedValueOnce(failure(code, 'access_denied'))
      await act(async () => {
        await ref.current?.connect()
      })
      expect(ref.current?.state.errorMessage, code).toBe(text)
    }
  })

  it('names a failure again in the language the person switches to', async () => {
    mocks.restorePortalAccountSession.mockRejectedValue(failure('expired', 'Your Kition sign-in has expired. Sign in again to continue.'))
    const ref = await renderAccountHook()
    expect(ref.current?.state.errorMessage).toBe('Votre connexion à Kition a expiré. Reconnectez-vous pour continuer.')
    await act(async () => {
      await setCurrentLocale('en-US')
    })
    expect(ref.current?.state.errorMessage).toBe('Your Kition sign-in has expired. Sign in again to continue.')
  })

  it('says that Kition is still starting when the runtime is not ready, not the runtime client\'s English', async () => {
    mocks.connectPortalAccount.mockRejectedValue(failure('backend_not_ready', 'Desktop backend is not ready yet, please retry shortly'))
    const ref = await renderAccountHook()
    await act(async () => {
      await ref.current?.connect()
    })
    expect(ref.current?.state.errorMessage).toBe('Kition est encore en train de démarrer. Réessayez dans un instant.')
  })

  it('keeps the message of an error the account service did not name', async () => {
    mocks.restorePortalAccountSession.mockRejectedValue(new Error('Service unavailable'))
    const ref = await renderAccountHook()
    expect(ref.current?.state.errorMessage).toBe('Service unavailable')
  })
})
