import { useMemo, useSyncExternalStore } from 'react'
import { useTranslation } from 'react-i18next'
import type { TFunction } from 'i18next'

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
import { announceKitionSignOut } from '../lib/signOut'

export type { KitionAccountStatus } from '@/features/account/lib/accountState'

export type KitionAccountState = {
  status: KitionAccountStatus
  session: PortalAccountSession | null
  /** The failure in the interface language, named again on each change of language. */
  errorMessage: string
}

type AccountErrorKey = 'syncFailed' | 'restoreFailed' | 'signInFailed' | 'signInExpired' | 'expired' | 'notReady'

/** A failure the panel shows: a text of `account.errors`, or the message of an error no code names. */
type AccountFailure = { key: AccountErrorKey } | { message: string }

/** What the store keeps: the failure, not its text, so that the panel names it in the language it shows. */
type StoredAccountState = {
  status: KitionAccountStatus
  session: PortalAccountSession | null
  failure: AccountFailure | null
}

const initialState: StoredAccountState = {
  status: 'loading',
  session: null,
  failure: null,
}

let accountState = initialState
let initialized = false
let subscriberCount = 0
let stateRequestVersion = 0
let connectAbortController: AbortController | null = null
let connectPromise: Promise<PortalAccountSession | null> | null = null
const listeners = new Set<() => void>()

function readyState(session: PortalAccountSession): StoredAccountState {
  return {
    status: classifyKitionAccountSession(session),
    session,
    failure: null,
  }
}

function failureCode(error: unknown) {
  return error && typeof error === 'object' && 'code' in error ? (error as { code?: unknown }).code : undefined
}

function isExpiredRestoreError(error: unknown) {
  return failureCode(error) === 'expired'
}

/**
 * The text of each failure named by its code: the account service's (`PortalAccountRestoreFailure`,
 * `PortalAccountConnectFailure`) and the runtime client's (`request.ts`).
 */
const FAILURE_TEXT: Record<string, AccountErrorKey> = {
  expired: 'expired',
  temporary_failure: 'restoreFailed',
  sign_in_failed: 'signInFailed',
  sign_in_expired: 'signInExpired',
  sign_in_invalid: 'signInFailed',
  backend_not_ready: 'notReady',
}

/**
 * The failure `error` is: a known code by its text (the error's message is English), any other
 * error by its message, else `fallback`.
 */
function failureOf(error: unknown, fallback: AccountErrorKey): AccountFailure {
  const code = failureCode(error)
  const key = typeof code === 'string' ? FAILURE_TEXT[code] : undefined
  if (!key && error instanceof Error && error.message) return { message: error.message }
  return { key: key ?? fallback }
}

function failureText(failure: AccountFailure | null, t: TFunction<'settings'>) {
  if (!failure) return ''
  return 'key' in failure ? t(`account.errors.${failure.key}`) : failure.message
}

function publish(next: StoredAccountState) {
  accountState = next
  listeners.forEach((listener) => listener())
}

function publishIfCurrent(version: number, next: StoredAccountState) {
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
      : { status: 'signed_out', session: null, failure: null })
    return session
  } catch (error) {
    publishIfCurrent(version, {
      status: 'temporary_error',
      session: accountState.session,
      failure: failureOf(error, 'syncFailed'),
    })
    return null
  }
}

async function restore() {
  const version = ++stateRequestVersion
  publish({ status: 'loading', session: null, failure: null })
  try {
    const session = await restorePortalAccountSession()
    const next = session
      ? readyState(session)
      : { status: 'signed_out' as const, session: null, failure: null }
    publishIfCurrent(version, next)
    return session
  } catch (error) {
    const storedSession = await loadStoredPortalAccountSession().catch(() => null)
    const failureVersion = ++stateRequestVersion
    const next: StoredAccountState = isExpiredRestoreError(error)
      ? {
          status: 'expired',
          session: null,
          failure: failureOf(error, 'expired'),
        }
      : {
          status: 'temporary_error',
          session: storedSession,
          failure: failureOf(error, 'restoreFailed'),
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
  publish({ status: 'connecting', session: null, failure: null })

  const pending = connectPortalAccount({ signal: controller.signal })
    .then((session) => {
      publishIfCurrent(version, readyState(session))
      return session
    })
    .catch(async (error) => {
      if (isAbortError(error)) {
        publishIfCurrent(version, { status: 'signed_out', session: null, failure: null })
        return null
      }
      await clearPortalAccountSession().catch(() => {})
      const failureVersion = ++stateRequestVersion
      publishIfCurrent(failureVersion, {
        status: 'temporary_error',
        session: null,
        failure: failureOf(error, 'signInFailed'),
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
      const next: StoredAccountState = {
        status: 'expired',
        session: null,
        failure: failureOf(error, 'expired'),
      }
      publishIfCurrent(failureVersion, next)
      return null
    }
    const next: StoredAccountState = {
      status: 'temporary_error',
      session: storedSession,
      failure: failureOf(error, 'restoreFailed'),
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
  publish({ status: 'loading', session: null, failure: null })
  try {
    await disconnectPortalAccount(session)
  } finally {
    const version = ++stateRequestVersion
    publishIfCurrent(version, { status: 'signed_out', session: null, failure: null })
    announceKitionSignOut(session?.user_id ?? null)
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
  const stored = useSyncExternalStore(subscribe, getSnapshot, getSnapshot)
  // A new `t` on each change of language: the failure is named again in it.
  const { t } = useTranslation('settings')
  const state = useMemo<KitionAccountState>(
    () => ({ status: stored.status, session: stored.session, errorMessage: failureText(stored.failure, t) }),
    [stored, t],
  )
  return {
    state,
    connect,
    ensureReady,
    cancelConnect,
    logout,
    refresh: restore,
  }
}
