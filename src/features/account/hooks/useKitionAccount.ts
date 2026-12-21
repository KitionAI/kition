import { useSyncExternalStore } from 'react'
import i18next from 'i18next'

import type { PortalAccountSession } from '@/api/desktop'
import {
  classifyKitionAccountSession,
  type KitionAccountStatus,
} from '@/features/account/lib/accountState'
import {
  clearPortalAccountSession,
  connectPortalAccount,
  disconnectPortalAccount,
  isAbortError,
  loadStoredPortalAccountSession,
  PORTAL_ACCOUNT_SESSION_CHANGED_EVENT,
  restorePortalAccountSession,
} from '@/services/portalAccount'

export type { KitionAccountStatus } from '@/features/account/lib/accountState'

export type KitionAccountState = {
  status: KitionAccountStatus
  session: PortalAccountSession | null
  errorMessage: string
}

const initialState: KitionAccountState = {
  status: 'loading',
  session: null,
  errorMessage: '',
}

let accountState = initialState
let initialized = false
let subscriberCount = 0
let stateRequestVersion = 0
let connectAbortController: AbortController | null = null
let connectPromise: Promise<PortalAccountSession | null> | null = null
const listeners = new Set<() => void>()

function readyState(session: PortalAccountSession): KitionAccountState {
  return {
    status: classifyKitionAccountSession(session),
    session,
    errorMessage: '',
  }
}

function failureCode(error: unknown) {
  return error && typeof error === 'object' && 'code' in error ? (error as { code?: unknown }).code : undefined
}

function isExpiredRestoreError(error: unknown) {
  return failureCode(error) === 'expired'
}

type AccountErrorKey = 'syncFailed' | 'restoreFailed' | 'signInFailed' | 'signInExpired' | 'expired'

/** The text of each failure the account service names by its code (`PortalAccountRestoreFailure`, `PortalAccountConnectFailure`). */
const FAILURE_TEXT: Record<string, AccountErrorKey> = {
  expired: 'expired',
  temporary_failure: 'restoreFailed',
  sign_in_failed: 'signInFailed',
  sign_in_expired: 'signInExpired',
  sign_in_invalid: 'signInFailed',
}

/**
 * What the account panel says about `error`, in the interface language: a failure of the account
 * service by its code (its message is the service's English), any other error by its message,
 * else `fallback`.
 */
function failureText(error: unknown, fallback: AccountErrorKey) {
  const code = failureCode(error)
  const key = typeof code === 'string' ? FAILURE_TEXT[code] : undefined
  if (!key && error instanceof Error && error.message) return error.message
  return i18next.t(`account.errors.${key ?? fallback}`, { ns: 'settings' })
}

function publish(next: KitionAccountState) {
  accountState = next
  listeners.forEach((listener) => listener())
}

function publishIfCurrent(version: number, next: KitionAccountState) {
  if (version === stateRequestVersion) {
    publish(next)
    return true
  }
  return false
}

function getSnapshot() {
  return accountState
}

async function syncStoredSession() {
  const version = ++stateRequestVersion
  try {
    const session = await loadStoredPortalAccountSession()
    publishIfCurrent(version, session
      ? readyState(session)
      : { status: 'signed_out', session: null, errorMessage: '' })
    return session
  } catch (error) {
    publishIfCurrent(version, {
      status: 'temporary_error',
      session: accountState.session,
      errorMessage: failureText(error, 'syncFailed'),
    })
    return null
  }
}

async function restore() {
  const version = ++stateRequestVersion
  publish({ status: 'loading', session: null, errorMessage: '' })
  try {
    const session = await restorePortalAccountSession()
    const next = session
      ? readyState(session)
      : { status: 'signed_out' as const, session: null, errorMessage: '' }
    publishIfCurrent(version, next)
    return session
  } catch (error) {
    const storedSession = await loadStoredPortalAccountSession().catch(() => null)
    const failureVersion = ++stateRequestVersion
    const next: KitionAccountState = isExpiredRestoreError(error)
      ? {
          status: 'expired',
          session: null,
          errorMessage: failureText(error, 'expired'),
        }
      : {
          status: 'temporary_error',
          session: storedSession,
          errorMessage: failureText(error, 'restoreFailed'),
        }
    publishIfCurrent(failureVersion, next)
    return null
  }
}

async function connect() {
  if (connectPromise) return connectPromise

  connectAbortController?.abort()
  const controller = new AbortController()
  const version = ++stateRequestVersion
  connectAbortController = controller
  publish({ status: 'connecting', session: null, errorMessage: '' })

  const pending = connectPortalAccount({ signal: controller.signal })
    .then((session) => {
      publishIfCurrent(version, readyState(session))
      return session
    })
    .catch(async (error) => {
      if (isAbortError(error)) {
        publishIfCurrent(version, { status: 'signed_out', session: null, errorMessage: '' })
        return null
      }
      await clearPortalAccountSession().catch(() => {})
      const failureVersion = ++stateRequestVersion
      publishIfCurrent(failureVersion, {
        status: 'temporary_error',
        session: null,
        errorMessage: failureText(error, 'signInFailed'),
      })
      return null
    })
    .finally(() => {
      if (connectAbortController === controller) {
        connectAbortController = null
      }
      connectPromise = null
    })

  connectPromise = pending
  return pending
}

async function ensureReady() {
  const version = ++stateRequestVersion
  try {
    const session = await restorePortalAccountSession()
    if (session) {
      const next = readyState(session)
      publishIfCurrent(version, next)
      return session
    }
  } catch (error) {
    const storedSession = await loadStoredPortalAccountSession().catch(() => null)
    const failureVersion = ++stateRequestVersion
    if (isExpiredRestoreError(error)) {
      const next: KitionAccountState = {
        status: 'expired',
        session: null,
        errorMessage: failureText(error, 'expired'),
      }
      publishIfCurrent(failureVersion, next)
      return null
    }
    const next: KitionAccountState = {
      status: 'temporary_error',
      session: storedSession,
      errorMessage: failureText(error, 'restoreFailed'),
    }
    publishIfCurrent(failureVersion, next)
    return null
  }
  return connect()
}

function cancelConnect() {
  connectAbortController?.abort()
}

async function logout() {
  const session = accountState.session
  publish({ status: 'loading', session: null, errorMessage: '' })
  try {
    await disconnectPortalAccount(session)
  } finally {
    const version = ++stateRequestVersion
    publishIfCurrent(version, { status: 'signed_out', session: null, errorMessage: '' })
  }
}

function handleSessionChanged() {
  void syncStoredSession()
}

function subscribe(listener: () => void) {
  listeners.add(listener)
  subscriberCount += 1
  if (subscriberCount === 1) {
    window.addEventListener(PORTAL_ACCOUNT_SESSION_CHANGED_EVENT, handleSessionChanged)
  }
  if (!initialized) {
    initialized = true
    void restore()
  }

  return () => {
    listeners.delete(listener)
    subscriberCount = Math.max(0, subscriberCount - 1)
    if (subscriberCount === 0) {
      window.removeEventListener(PORTAL_ACCOUNT_SESSION_CHANGED_EVENT, handleSessionChanged)
      connectAbortController?.abort()
      connectAbortController = null
      connectPromise = null
      initialized = false
      stateRequestVersion += 1
      accountState = initialState
    }
  }
}

export function useKitionAccount() {
  const state = useSyncExternalStore(subscribe, getSnapshot, getSnapshot)
  return {
    state,
    connect,
    ensureReady,
    cancelConnect,
    logout,
    refresh: restore,
  }
}
