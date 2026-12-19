import { useEffect, useState, type ReactNode } from 'react'
import { useTranslation } from 'react-i18next'
import { Button, Disclosure } from '@kition/tessera/ui'
import { CheckIcon as Check, Clock3Icon as Clock3, FileTextIcon as FileText, SquareIcon as Square, XIcon as X } from '@kition/tessera/icons/react'
import { cn } from '@/lib/cn'
import {
  formatAgentErrorSummary, formatAgentRunLogExpandedDetail, resolveAgentToolIcon,
  type AgentRunLogItem, type AgentTimelineLocale,
} from '../lib/agentTimeline'
import { getAgentTimelineDict } from '../lib/agentTimelineI18n'
import {
  agentStepVerb, describeAgentToolStep, formatAgentDuration,
  type AgentToolStep, type AgentTurnState, type AgentTurnSummary,
} from '../lib/agentTurnSummary'

const LONG_LINES = 10
const LONG_CHARS = 800

/** The turn's state as a 14px mark: a soft pulse while it runs, a check once done. */
function StateMark({ state }: { state: AgentTurnState }) {
  if (state === 'running') return <span className="agent-turn-pulse" aria-hidden="true" />
  if (state === 'done') return <Check className="size-3.5" aria-hidden="true" />
  if (state === 'failed') return <X className="size-3.5" aria-hidden="true" />
  if (state === 'stopped') return <Square className="size-3" aria-hidden="true" />
  return <Clock3 className="size-3.5" aria-hidden="true" />
}

/** Seconds since `startedAt`, ticking; not announced (it changes every second). */
function Elapsed({ startedAt, locale }: { startedAt: number; locale: AgentTimelineLocale }) {
  const [now, setNow] = useState(() => Date.now())
  useEffect(() => {
    const timer = window.setInterval(() => setNow(Date.now()), 1000)
    return () => window.clearInterval(timer)
  }, [])
  return <span aria-hidden="true">{formatAgentDuration(now - startedAt, locale)}</span>
}

function SummaryText({ summary, locale }: { summary: AgentTurnSummary; locale: AgentTimelineLocale }) {
  const { t } = useTranslation('agent')
  const running = summary.state === 'running'
  const tookMs = (summary.endedAt ?? summary.startedAt) - summary.startedAt
  // A finished turn under a second has no time worth showing.
  const showsTime = !summary.timed && (running || tookMs >= 1000)
  return (
    <span className="agent-turn-summary-text">
      <span className="agent-turn-icon"><StateMark state={summary.state} /></span>
      <span className="agent-turn-sentence">
        <span className="agent-turn-label">{summary.label}</span>
        {showsTime ? (
          <span className="agent-turn-meta">
            {' · '}
            {running ? <Elapsed startedAt={summary.startedAt} locale={locale} /> : formatAgentDuration(tookMs, locale)}
          </span>
        ) : null}
        {summary.failed ? (
          <span className="agent-turn-failed">{' · '}{t('timeline.summary.failed', { count: summary.failed })}</span>
        ) : null}
      </span>
    </span>
  )
}

/**
 * One turn's activity as one line that opens to every step. Failed steps and an outcome that was
 * not a success stay in view under the line.
 */
export function AgentTurnLog({ summary, locale }: { summary: AgentTurnSummary; locale: AgentTimelineLocale }) {
  const [open, setOpen] = useState(false)
  const failedSteps = open ? [] : summary.steps.filter((item) => item.status === 'failed')
  return (
    <div className={cn('agent-run-log', `is-${summary.state}`)} data-testid="agent-turn-log">
      {summary.steps.length ? (
        <Disclosure
          className="agent-turn-summary"
          open={open}
          onOpenChange={setOpen}
          chevronSize={14}
          title={<SummaryText summary={summary} locale={locale} />}
          triggerProps={{ className: 'agent-turn-summary-trigger' }}
        >
          <AgentStepList items={summary.steps} locale={locale} />
        </Disclosure>
      ) : (
        <div className="agent-turn-summary">
          <div className="agent-turn-summary-trigger is-static"><SummaryText summary={summary} locale={locale} /></div>
        </div>
      )}
      {failedSteps.length ? <AgentStepList items={failedSteps} locale={locale} /> : null}
      {summary.outcome ? <OutcomeLine item={summary.outcome} /> : null}
    </div>
  )
}

/** The agent is at work before its turn has started: the same line, thinking. */
export function AgentWorkingLine({ locale }: { locale: AgentTimelineLocale }) {
  return (
    <div className="agent-run-log is-running">
      <div className="agent-turn-summary">
        <div className="agent-turn-summary-trigger is-static">
          <span className="agent-turn-summary-text">
            <span className="agent-turn-icon"><StateMark state="running" /></span>
            <span className="agent-turn-sentence">{getAgentTimelineDict(locale).activity.thinking}</span>
          </span>
        </div>
      </div>
    </div>
  )
}

function OutcomeLine({ item }: { item: AgentRunLogItem }) {
  return (
    <div className={cn('agent-turn-outcome', `is-${item.status}`)}>
      <span className="agent-turn-icon">{item.status === 'failed' ? <X className="size-3.5" aria-hidden="true" /> : <Clock3 className="size-3.5" aria-hidden="true" />}</span>
      <span className="min-w-0">
        <strong>{item.title}</strong>
        {item.detail && item.detail !== item.title ? <span className="agent-turn-outcome-detail">{item.detail}</span> : null}
      </span>
    </div>
  )
}

function AgentStepList({ items, locale }: { items: AgentRunLogItem[]; locale: AgentTimelineLocale }) {
  const [expanded, setExpanded] = useState<ReadonlySet<string>>(() => new Set())
  const toggle = (key: string) => setExpanded((current) => {
    const next = new Set(current)
    if (!next.delete(key)) next.add(key)
    return next
  })
  return (
    <ol className="agent-run-steps">
      {items.map((item) => (
        <AgentStepLine key={item.key} item={item} locale={locale} expanded={expanded.has(item.key)} onToggle={() => toggle(item.key)} />
      ))}
    </ol>
  )
}

function stepIcon(item: AgentRunLogItem) {
  if (item.status === 'running') return <span className="agent-turn-pulse" aria-hidden="true" />
  if (item.status === 'failed') return <X className="size-3.5" aria-hidden="true" />
  if (item.status === 'pending') return <Clock3 className="size-3.5" aria-hidden="true" />
  if (item.kind === 'tool' && item.toolName) {
    const outputPath = typeof item.payload?.output?.path === 'string' ? item.payload.output.path : undefined
    const ToolIcon = resolveAgentToolIcon(item.toolName, outputPath)
    return <ToolIcon className="size-3.5" aria-hidden="true" />
  }
  if (item.kind === 'artifact') return <FileText className="size-3.5" aria-hidden="true" />
  return <Check className="size-3.5" aria-hidden="true" />
}

function AgentStepLine({ item, locale, expanded, onToggle }: {
  item: AgentRunLogItem
  locale: AgentTimelineLocale
  expanded: boolean
  onToggle: () => void
}) {
  const { t } = useTranslation('agent')
  const dict = getAgentTimelineDict(locale)
  const step = item.kind === 'tool' && item.toolName
    ? describeAgentToolStep(item.toolName, item.payload?.input, item.payload?.output, locale)
    : null
  const verb = step ? agentStepVerb(step.verb, item.status === 'running', locale) : item.title
  const object = step ? step.object : item.detail ?? ''
  const meta = item.status === 'failed' && item.payload?.error
    ? formatAgentErrorSummary(String(item.payload.error), locale)
    : step?.commands.length ? t('timeline.steps.commands', { count: step.commands.length }) : ''
  return (
    <li className={cn('agent-run-log-item', `is-${item.status}`, expanded && 'is-expanded')}>
      <button type="button" className="agent-run-log-row" onClick={onToggle} aria-expanded={expanded}>
        <span className="agent-turn-icon">{stepIcon(item)}</span>
        {item.status === 'failed' ? <span className="sr-only">{dict.status.failed}: </span> : null}
        <span className="agent-run-log-verb">{verb}</span>
        {object ? <span className="agent-run-log-object">{object}</span> : null}
        {meta ? <span className="agent-run-log-meta">{meta}</span> : null}
      </button>
      {expanded ? (
        <div className="agent-run-log-detail">
          {step ? <ToolStepDetail item={item} step={step} locale={locale} /> : <p className="agent-step-text">{formatAgentRunLogExpandedDetail(item, locale)}</p>}
        </div>
      ) : null}
    </li>
  )
}

function shortValue(value: unknown): string {
  if (value == null) return ''
  if (typeof value === 'string') return value.length > 200 ? `${value.slice(0, 199)}…` : value
  if (typeof value === 'number' || typeof value === 'boolean') return String(value)
  if (Array.isArray(value) && value.every((each) => typeof each !== 'object')) {
    const joined = value.map(String).join(', ')
    return joined.length > 200 ? `${joined.slice(0, 199)}…` : joined
  }
  let json = ''
  try {
    json = JSON.stringify(value)
  } catch {
    json = String(value)
  }
  return json.length > 160 ? `${json.slice(0, 159)}…` : json
}

/** The arguments of a call as name and value rows; a kit's run lists its commands. */
function argumentRows(input: unknown, step: AgentToolStep): [string, string][] {
  const fields = input && typeof input === 'object' && !Array.isArray(input) ? input as Record<string, unknown> : {}
  const rows: [string, string][] = []
  for (const [name, value] of Object.entries(fields)) {
    if (name === 'hosted' || value == null || value === '') continue
    if (name === 'steps' && Array.isArray(value) && step.commands.length) {
      for (const each of value) {
        const command = each && typeof each === 'object' ? each as Record<string, unknown> : {}
        if (typeof command.command === 'string') rows.push([command.command, shortValue(command.params ?? '')])
      }
      continue
    }
    rows.push([name, shortValue(value)])
  }
  return rows
}

function resultText(item: AgentRunLogItem): string {
  const payload = item.payload ?? {}
  if (payload.error) return String(payload.error)
  const output = payload.output
  const body = typeof output === 'string' ? output
    : typeof output?.output === 'string' ? output.output
      : typeof output?.text === 'string' ? output.text : ''
  return [typeof payload.summary === 'string' ? payload.summary.trim() : '', body.trim()].filter(Boolean).join('\n\n')
}

function rawData(item: AgentRunLogItem) {
  const payload = item.payload ?? {}
  try {
    return JSON.stringify({ input: payload.input, output: payload.output, ...(payload.error ? { error: payload.error } : {}) }, null, 2)
  } catch {
    return String(payload.output ?? '')
  }
}

function DetailSection({ label, children }: { label: string; children: ReactNode }) {
  return (
    <section className="agent-step-section">
      <h4>{label}</h4>
      {children}
    </section>
  )
}

function LongText({ value }: { value: string }) {
  const { t } = useTranslation('agent')
  const [all, setAll] = useState(false)
  const lines = value.split('\n')
  const long = lines.length > LONG_LINES || value.length > LONG_CHARS
  const shown = !long || all ? value : lines.slice(0, LONG_LINES).join('\n').slice(0, LONG_CHARS)
  return (
    <>
      <p className="agent-step-text">{shown}{long && !all ? '…' : ''}</p>
      {long ? (
        <Button variant="link" size="xs" className="agent-step-more" onClick={() => setAll(!all)}>
          {all ? t('timeline.steps.showLess') : t('timeline.steps.showAll')}
        </Button>
      ) : null}
    </>
  )
}

function ToolStepDetail({ item, step, locale }: { item: AgentRunLogItem; step: AgentToolStep; locale: AgentTimelineLocale }) {
  const { t } = useTranslation('agent')
  const dict = getAgentTimelineDict(locale)
  const rows = argumentRows(item.payload?.input, step)
  const result = resultText(item)
  return (
    <>
      {rows.length ? (
        <DetailSection label={dict.sections.input}>
          <dl className="agent-step-args">
            {rows.map(([name, value], index) => (
              <div key={`${name}-${index}`}>
                <dt>{name}</dt>
                <dd>{value}</dd>
              </div>
            ))}
          </dl>
        </DetailSection>
      ) : null}
      {result ? (
        <DetailSection label={item.payload?.error ? dict.sections.error : dict.sections.output}>
          <LongText value={result} />
        </DetailSection>
      ) : null}
      {!rows.length && !result ? <p className="agent-step-text">{dict.sections.noDetail}</p> : null}
      <Disclosure className="agent-step-raw" title={t('timeline.steps.rawData')} chevronSize={12}>
        <pre>{rawData(item)}</pre>
      </Disclosure>
    </>
  )
}
