/**
 * Runtime location and health: platform checks, API base resolution, backend readiness, bootstrap, feedback, notifications, and window actions.
 */
import { resolveBundledAssetURL } from '@/lib/bundledAssets'
import { DESKTOP_BACKEND_ORIGIN_FALLBACK, signRuntimePath, signRuntimeURL } from '../runtimeAuth'
import { type BootstrapAttestationRequest, type DesktopBackendStatus, type DesktopInfo, type FeedbackReportSubmissionRequest, getDesktopBridge } from './bridge'
import { getI18nInstance } from '@/i18n'
import { nativeMenuLabels, setNativeMenuChecklist, type NativeMenuChecklist } from './nativeMenu'

const apiPrefix = '/api'
const backendHealthPath = '/health'
let desktopBackendReadyPromise: Promise<boolean> | null = null
export function normalizeDesktopPlatform(platform?: string | null) {
  const normalized = String(platform || '').trim().toLowerCase()
  switch (normalized) {
    case 'win32':
      return 'windows'
    case 'macos':
    case 'mac':
    case 'osx':
      return 'darwin'
    default:
      return normalized
  }
}

export function isDesktopRuntime() {
  return Boolean(getDesktopBridge())
}

function getDesktopBackendOrigin() {
  return getDesktopBridge()?.backendOrigin || DESKTOP_BACKEND_ORIGIN_FALLBACK
}

export function normalizeApiPath(path: string) {
  if (/^https?:\/\//i.test(path)) {
    return path
  }

  const normalizedPath = path.startsWith(apiPrefix)
    ? path.slice(apiPrefix.length)
    : path

  if (!normalizedPath) {
    return '/'
  }

  return normalizedPath.startsWith('/') ? normalizedPath : `/${normalizedPath}`
}

export function getApiBaseURL() {
  return isDesktopRuntime() ? `${getDesktopBackendOrigin()}${apiPrefix}` : apiPrefix
}

export function resolveApiURL(path: string) {
  if (/^https?:\/\//i.test(path)) {
    return path
  }

  return `${getApiBaseURL()}${normalizeApiPath(path)}`
}

export function resolvePublicFileURL(path: string) {
  const bundledAssetPath = path.match(/^kition-bundled:(\/?[^?#]+(?:[?#].*)?)$/i)?.[1]
  if (bundledAssetPath) {
    return resolveBundledAssetURL(bundledAssetPath)
  }
  if (/^https?:/i.test(path)) {
    // A runtime file URL kept as it was written (an agent's image result): signed like the rest.
    return signRuntimeURL(path)
  }
  if (/^(data:|blob:|kition-workspace:)/i.test(path)) {
    return path
  }

  const normalizedPath = path.startsWith('/') ? path : `/${path}`
  // A file URL may end up where no header goes (`<img>`, `<video>`, a PDF frame): signed for
  // this one file (runtimeAuth.ts).
  return isDesktopRuntime() ? `${getDesktopBackendOrigin()}${signRuntimePath(normalizedPath)}` : normalizedPath
}

/**
 * The runtime's URL of the folder `path` (from `/`, ending in `/`) under which a reader appends
 * relative paths: a kit engine's lent root. Signed for that folder, never with the token itself;
 * `lasting` as `signRuntimePath` has it.
 */
export function resolvePublicFolderURL(path: string, { lasting = false } = {}) {
  const normalizedPath = path.startsWith('/') ? path : `/${path}`
  return isDesktopRuntime() ? `${getDesktopBackendOrigin()}${signRuntimePath(normalizedPath, { scope: 'folder', lasting })}` : normalizedPath
}

export function getDesktopBackendHealthURL() {
  return `${getDesktopBackendOrigin()}${backendHealthPath}`
}

export async function waitForDesktopBackendReady(timeoutMs = 15000) {
  if (!isDesktopRuntime()) {
    return true
  }

  if (!desktopBackendReadyPromise) {
    desktopBackendReadyPromise = (async () => {
      const deadline = Date.now() + timeoutMs
      let hasRetriedStart = false

      while (Date.now() < deadline) {
        try {
          const status = await getDesktopBackendStatus()
          if (status?.launch_mode === 'skip_api') {
            return true
          }
          if (!hasRetriedStart && status && !status.running) {
            hasRetriedStart = true
            await retryDesktopBackendStart().catch(() => null)
            continue
          }
        } catch {
          // Fall through to the health check retry loop.
        }

        try {
          // The health probe is on the runtime's open list: it needs no token.
          const response = await fetch(getDesktopBackendHealthURL(), { method: 'GET' })
          if (response.ok) {
            return true
          }
        } catch {
          // Backend is still booting. Retry shortly.
        }

        if (!hasRetriedStart) {
          hasRetriedStart = true
          await retryDesktopBackendStart().catch(() => null)
        }

        await new Promise((resolve) => window.setTimeout(resolve, 300))
      }
      return false
    })()
  }

  try {
    return await desktopBackendReadyPromise
  } finally {
    desktopBackendReadyPromise = null
  }
}

export async function getDesktopInfo(): Promise<DesktopInfo | null> {
  const bridge = getDesktopBridge()
  if (!bridge?.DesktopInfo) {
    return null
  }
  const info = await bridge.DesktopInfo()
  return {
    ...info,
    platform: normalizeDesktopPlatform(info.platform),
  }
}

export async function getDesktopBackendStatus(): Promise<DesktopBackendStatus | null> {
  const bridge = getDesktopBridge()
  if (!bridge?.BackendStatus) {
    return null
  }
  return bridge.BackendStatus()
}

export async function retryDesktopBackendStart(): Promise<DesktopBackendStatus | null> {
  const bridge = getDesktopBridge()
  if (!bridge?.RetryBackendStart) {
    return null
  }
  return bridge.RetryBackendStart()
}

export async function initializeDesktopBootstrap() {
  const bridge = getDesktopBridge()
  if (!bridge?.BootstrapInitialize) {
    throw new Error('desktop bootstrap is unavailable')
  }
  return bridge.BootstrapInitialize()
}

export async function createDesktopBootstrapAttestation(request: BootstrapAttestationRequest) {
  const bridge = getDesktopBridge()
  if (!bridge?.BootstrapCreateAttestation) {
    throw new Error('desktop bootstrap attestation is unavailable')
  }
  return bridge.BootstrapCreateAttestation(request)
}

export async function getDesktopBootstrapStatus() {
  const bridge = getDesktopBridge()
  if (!bridge?.BootstrapStatus) {
    throw new Error('desktop bootstrap status is unavailable')
  }
  return bridge.BootstrapStatus()
}

/**
 * Opens `url` in the system's browser (the desktop) or a new tab (the web preview). Answers whether
 * the page is known to have opened: `false` when the browser blocked the new tab.
 */
export async function openExternalURL(url: string): Promise<boolean> {
  const bridge = getDesktopBridge()
  if (bridge?.OpenExternalURL) {
    await bridge.OpenExternalURL(url)
    return true
  }

  if (bridge?.BrowserOpenURL) {
    bridge.BrowserOpenURL(url)
    return true
  }

  // A blank tab first: `noopener` or `noreferrer` in the features would make `window.open` answer
  // `null` even when the tab opened, so a blocked tab could not be told apart. The tab loses its way
  // back to this page, then follows a `noreferrer` link of its own, so the page gets no referrer.
  const opened = window.open('', '_blank')
  if (!opened) return false
  opened.opener = null
  const page = opened.document
  const link = page.createElement('a')
  link.href = url
  link.rel = 'noopener noreferrer'
  ;(page.body ?? page.documentElement).append(link)
  link.click()
  return true
}

/** How long a feedback send waits for the service, as the desktop shell does (src-tauri/src/feedback.rs). */
const FEEDBACK_TIMEOUT_MS = 15_000
/** The latest time a `Date` holds: a later `accepted_at` is no time. */
const LATEST_MILLIS = 8_640_000_000_000_000

function timedOut() {
  return new Error(`timeout: no answer within ${FEEDBACK_TIMEOUT_MS / 1000} s`)
}

/** The service's `accepted_at`, whole Unix milliseconds, as an ISO time; '' when it is not such a time. */
function acceptedTime(value: unknown) {
  return typeof value === 'number' && Number.isSafeInteger(value) && value > 0 && value <= LATEST_MILLIS
    ? new Date(value).toISOString()
    : ''
}

export async function submitFeedbackReport(request: FeedbackReportSubmissionRequest) {
  const bridge = getDesktopBridge()
  if (bridge?.SubmitFeedback) {
    return bridge.SubmitFeedback(request)
  }

  const accessToken = String(request.access_token || '').trim()
  const path = accessToken ? '/api/issue-reports' : '/api/issue-reports/anonymous'
  const headers: Record<string, string> = { 'content-type': 'application/json' }
  if (accessToken) {
    headers.authorization = `Bearer ${accessToken}`
  }
  // A failure starts with what happened, as the desktop shell's does (src-tauri/src/feedback.rs):
  // `timeout: …` (no answer within 15 s), `network: …`, `status <code>: <the service's reason>`, or
  // `invalid: …` (a success without a ticket).
  const deadline = new AbortController()
  const timer = setTimeout(() => deadline.abort(), FEEDBACK_TIMEOUT_MS)
  const response = await fetch(`https://kition.ai${path}`, {
    method: 'POST',
    signal: deadline.signal,
    headers,
    body: JSON.stringify({
      schema_version: 1,
      requestId: '',
      taskId: '',
      runtimeMode: 'hosted',
      errorCode: '',
      errorMessage: '',
      description: request.description,
      contactEmail: request.contact_email || '',
      // Unix milliseconds: the service reads an int64 and refuses anything else.
      timestamp: Date.now(),
      via: 'web',
    }),
  }).catch((error: unknown) => {
    clearTimeout(timer)
    throw deadline.signal.aborted ? timedOut() : new Error(`network: ${error instanceof Error ? error.message : String(error)}`)
  })
  const body = await response.json().catch(() => {
    if (deadline.signal.aborted) throw timedOut()
    return {}
  }).finally(() => clearTimeout(timer)) as {
    data?: { ticketId?: string; accepted_at?: unknown }
    error?: string
  }
  if (!response.ok) {
    throw new Error(`status ${response.status}: ${String(body.error ?? '').trim()}`)
  }
  const ticketId = String(body.data?.ticketId || '').trim()
  if (!ticketId) {
    throw new Error('invalid: the feedback service answered without a ticket')
  }
  return {
    ticket_id: ticketId,
    // The service answers Unix milliseconds; the renderer takes an ISO time.
    accepted_at: acceptedTime(body.data?.accepted_at),
  }
}

export async function showDesktopNotification(title: string, message: string) {
  const bridge = getDesktopBridge()
  if (bridge?.ShowNotification) {
    await bridge.ShowNotification(title, message)
  }
}

export async function triggerWindowAction(action: string) {
  const bridge = getDesktopBridge()
  if (!bridge?.WindowAction) {
    return
  }
  await bridge.WindowAction(action)
}

export async function openRuntimePath(kind: 'data' | 'cache' | 'logs' | 'exports' | 'kits') {
  const bridge = getDesktopBridge()
  if (!bridge?.OpenRuntimePath) {
    return
  }
  await bridge.OpenRuntimePath(kind)
}

/**
 * Names the desktop app's menu bar in the interface language, Getting Started with the checklist's
 * `progress` (kept for every later naming); nothing outside the desktop app.
 */
export async function nameNativeMenu(progress: NativeMenuChecklist | null) {
  setNativeMenuChecklist(progress)
  const bridge = getDesktopBridge()
  if (!bridge?.SetMenuLabels) return
  const i18n = getI18nInstance()
  await bridge.SetMenuLabels(nativeMenuLabels((key, options) => i18n.t(key, options)))
}

/** The Help row chosen while no window was open, asked for once per page; `waitingMenuAction` until a handler takes it. */
let menuActionTaken: Promise<void> | null = null
let waitingMenuAction: string | null = null

/**
 * Calls `handler` with each action of the native menu, and with the Help row chosen while no
 * window was open (the window opened for it, macOS): the first handler still registered when it
 * arrives takes it. Returns the undo.
 */
export function registerDesktopMenuHandler(handler: (payload: { action?: string; profileId?: string }) => void): () => void {
  const bridge = getDesktopBridge()
  if (!bridge?.EventsOn) {
    return () => {}
  }

  let live = true
  const stop = bridge.EventsOn('desktop:menu', (payload: { action?: string; profileId?: string }) => {
    if (payload?.action) {
      handler(payload)
    }
  })
  menuActionTaken ??= (bridge.TakeMenuAction?.() ?? Promise.resolve(null)).then(
    (action) => {
      waitingMenuAction = action
    },
    (error: unknown) => console.warn('[desktop] could not take the menu action', error),
  )
  void menuActionTaken.then(() => {
    const action = waitingMenuAction
    if (!live || !action) return
    waitingMenuAction = null
    handler({ action })
  })
  return () => {
    live = false
    if (typeof stop === 'function') stop()
  }
}
