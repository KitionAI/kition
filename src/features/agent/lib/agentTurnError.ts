/**
 * What the error card of a turn says: the cause in one plain sentence (network, credits, the balance at the person's
 * own AI provider, sign-in, model, refusal, a kit's command, the step limit, or something else), what already took
 * effect and what did not, and which settings section helps. Read from the turn's own data (its end, its retries, its
 * failed steps and the changes card's documents), or from a send that failed before its turn was logged.
 */
import i18next from 'i18next'
import type { AgentTurnView } from './agentSessionView'
import { formatAgentErrorSummary } from './agentTimeline'
import type { AgentDocumentChanges } from './agentTurnChanges'
import { agentKitToolOf, agentStepVerb, describeAgentToolStep, formatAgentDuration } from './agentTurnSummary'
import { DEFAULT_LOCALE, type Locale } from '@/i18n/types'

/** The settings sections an error card links to (the keys of Settings' sections). */
export type AgentSettingsSection = 'network' | 'models' | 'account'

export type AgentErrorCause = 'network' | 'credits' | 'providerBalance' | 'signIn' | 'model' | 'refused' | 'kit' | 'stepLimit' | 'other'

/** A send that failed before its turn ended in the log: its text, so Retry can send it again. */
export type AgentSendFailure = {
  /** What was sent. */
  content: string
  /** The error as the request reported it. */
  message: string
  /** A cause known without reading the message (no model set up, the stream ended early). */
  cause?: AgentErrorCause
  /** The connection ended before completion was confirmed. */
  interrupted?: boolean
  /** The turn the send opened, when the log has it; `null` when it failed before its turn started. */
  turn: number | null
  startedAt: number
  at: number
}

export type AgentTurnError = {
  cause: AgentErrorCause
  /** `interrupted`: the connection ended and the outcome is not known; Continue is offered instead of Retry. */
  state: 'failed' | 'interrupted'
  /** The cause as one plain sentence. */
  sentence: string
  /** The error itself, shortened; empty when it says nothing the sentence does not. */
  detail: string
  /** The whole error, for Copy error. */
  raw: string
  /** What already took effect: the documents the turn changed. */
  kept: string[]
  /** What did not: the steps that failed. */
  notDone: string[]
  /** The settings section that helps with this cause. */
  settings: AgentSettingsSection | null
  /** How long the turn ran. */
  tookMs: number
}

/** Failure codes of `llm/retry` that mean the network or the AI service could not be reached. */
const NETWORK_CODES = new Set([
  'tls_handshake_timeout', 'connection_timeout', 'connection_closed', 'connection_reset', 'dns_failure',
  'network_error', 'request_timeout', 'rate_limited', 'server_unavailable',
])

/** The runtime's words for a provider of the person's own that answered 402: its bill, not Kition's. */
const PROVIDER_BALANCE = /no balance left at the ai provider/i
const CREDITS = /credits?[_ ]exhausted|credits? (?:are |is )?(?:exhausted|used up|empty|depleted)|insufficient (?:credits?|balance|funds)|out of credits|\b402\b|payment required/i
const SIGN_IN = /kition_console_login_required|"code":\s*4015\b|sign in to kition|not (?:logged|signed) in|login required/i
const NETWORK = /network|timed? ?out|timeout|connection|connect(?:ion)? (?:refused|reset)|dns|tls|socket|econn|unreachable|offline|fetch failed|failed to fetch|\b(?:429|502|503|504)\b|rate.?limit|too many requests|temporarily (?:busy|unavailable)|service unavailable/i
const REFUSED = /refus|content (?:policy|filter|management)|safety (?:system|policy|filter)|policy violation|flagged|moderation|declined to/i

const SETTINGS: Record<AgentErrorCause, AgentSettingsSection | null> = {
  network: 'network',
  credits: 'models',
  providerBalance: 'models',
  signIn: 'account',
  model: 'models',
  refused: 'models',
  kit: null,
  stepLimit: null,
  other: null,
}

/** The cause of a failure from what it says, its retries' failure codes and its failed kit step. */
export function agentErrorCause({ message, retryCodes = [], kitFailed = false }: {
  message: string
  retryCodes?: string[]
  kitFailed?: boolean
}): AgentErrorCause {
  if (PROVIDER_BALANCE.test(message)) return 'providerBalance'
  if (CREDITS.test(message)) return 'credits'
  if (SIGN_IN.test(message)) return 'signIn'
  if (NETWORK.test(message) || (retryCodes.some((code) => NETWORK_CODES.has(code)) && !REFUSED.test(message))) return 'network'
  if (REFUSED.test(message)) return 'refused'
  if (kitFailed) return 'kit'
  return 'other'
}

function stepText(run: AgentTurnView['toolRuns'][number], locale: Locale) {
  const step = describeAgentToolStep(run.name, run.arguments, run.output, locale)
  const verb = agentStepVerb(step.verb, true, locale)
  return step.object ? `${verb} ${step.object}` : verb
}

function sentenceOf(cause: AgentErrorCause, locale: Locale, kit = '') {
  const t = i18next.getFixedT(locale, 'agent')
  if (cause === 'stepLimit') return t('timeline.event.stepLimit')
  if (cause === 'kit' && !kit) return t('turnError.cause.other')
  return t(`turnError.cause.${cause}`, { kit })
}

function fileName(path: string) {
  return path.split(/[\\/]/).filter(Boolean).pop() || path
}

/**
 * The documents a turn already changed: those of the changes card, the files it delivered, and the files its completed
 * writing steps name, each once.
 */
function keptPaths(turn: AgentTurnView, changes: AgentDocumentChanges[], locale: Locale) {
  const paths = new Set(changes.map((each) => each.path))
  for (const file of turn.deliverables) paths.add(file.path)
  for (const run of turn.toolRuns) {
    if (run.status !== 'completed') continue
    const step = describeAgentToolStep(run.name, run.arguments, run.output, locale)
    if (step.category === 'write' || step.category === 'kit') step.keys.forEach((key) => paths.add(key))
  }
  return [...paths].filter(Boolean)
}

/** The detail under the sentence: the error shortened, unless it is empty or the sentence already is it. */
function detailOf(raw: string, sentence: string, locale: Locale) {
  if (!raw.trim()) return ''
  const detail = formatAgentErrorSummary(raw, locale)
  return detail === sentence ? '' : detail
}

/**
 * The error card of a turn that failed, or whose connection ended before its outcome was confirmed; `null` for a
 * turn that completed, was stopped, waits for an approval, or still runs. `failure` is the send that opened the turn,
 * when it failed before the log said how the turn ended.
 */
export function agentTurnError({
  turn,
  changes,
  failure = null,
  locale = DEFAULT_LOCALE,
}: {
  turn: AgentTurnView
  changes: AgentDocumentChanges[]
  failure?: AgentSendFailure | null
  locale?: Locale
}): AgentTurnError | null {
  const reason = turn.end?.reason
  const ownFailure = failure && failure.turn === turn.turn && !turn.end ? failure : null
  const interrupted = !turn.end && (Boolean(turn.interrupted) || Boolean(ownFailure?.interrupted))
  if (reason !== 'failed' && reason !== 'step-limit' && !interrupted && !ownFailure) return null

  const failedRuns = turn.toolRuns.filter((run) => run.status === 'failed')
  const raw = reason === 'step-limit' ? '' : turn.end?.error || ownFailure?.message || ''
  const lastFailedKit = [...failedRuns].reverse().map((run) => agentKitToolOf(run.name, run.arguments)).find(Boolean)
  const cause: AgentErrorCause = reason === 'step-limit'
    ? 'stepLimit'
    : interrupted
      ? 'network'
      : ownFailure?.cause ?? agentErrorCause({
        message: raw,
        retryCodes: turn.retries.map((retry) => retry.failure.code),
        kitFailed: Boolean(lastFailedKit),
      })
  const sentence = interrupted
    ? i18next.getFixedT(locale, 'agent')('timeline.activity.interruptedDetail')
    : sentenceOf(cause, locale, lastFailedKit?.kit.title)
  const endedAt = turn.end?.at ?? ownFailure?.at ?? Math.max(turn.startedAt, ...turn.toolRuns.map((run) => run.endedAt ?? run.startedAt))
  return {
    cause,
    state: interrupted ? 'interrupted' : 'failed',
    sentence,
    detail: interrupted ? '' : detailOf(raw, sentence, locale),
    raw: [sentence, raw].filter(Boolean).join('\n\n'),
    kept: keptPaths(turn, changes, locale).map(fileName),
    notDone: failedRuns.map((run) => stepText(run, locale)),
    settings: interrupted ? null : SETTINGS[cause],
    tookMs: Math.max(0, endedAt - turn.startedAt),
  }
}

/** The error card of a send that failed before its turn started. */
export function agentSendError(failure: AgentSendFailure, locale: Locale = DEFAULT_LOCALE): AgentTurnError {
  const cause = failure.interrupted ? 'network' : failure.cause ?? agentErrorCause({ message: failure.message })
  const sentence = failure.interrupted
    ? i18next.getFixedT(locale, 'agent')('timeline.activity.interruptedDetail')
    : sentenceOf(cause, locale)
  return {
    cause,
    state: 'failed',
    sentence,
    detail: detailOf(failure.message, sentence, locale),
    raw: [sentence, failure.message].filter(Boolean).join('\n\n'),
    kept: [],
    notDone: [],
    settings: SETTINGS[cause],
    tookMs: Math.max(0, failure.at - failure.startedAt),
  }
}

/** "Failed after 1m 3s". */
export function agentFailedAfter(error: Pick<AgentTurnError, 'tookMs'>, locale: Locale = DEFAULT_LOCALE) {
  return i18next.getFixedT(locale, 'agent')('turnError.failedAfter', { duration: formatAgentDuration(error.tookMs, locale) })
}
