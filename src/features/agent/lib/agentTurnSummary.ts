/**
 * One line per turn: what the agent did, counted by kind of step ("Looked at 2 files and ran 6
 * Slide commands"), what it is doing while the turn runs ("Editing Launch.kslide…"), and how each
 * step reads when the line is opened (a verb, then the file, command or query it acted on).
 */
import i18next from 'i18next'
import { kitCatalog, kitEditingExtension, type KitCatalogEntry } from '@/lib/kitCatalog'
import { lastKnownAt } from './agentTimeline'
import type { AgentRunLogItem } from './agentTimelineTypes'
import type { AgentTurnView } from './agentSessionView'
import { DEFAULT_AGENT_TIMELINE_LOCALE, getAgentTimelineDict, getAgentToolDisplayName, type AgentTimelineLocale } from './agentTimelineI18n'

type AgentStepVerb =
  | 'read' | 'list' | 'view' | 'search' | 'searchWeb' | 'open' | 'save' | 'write' | 'edit' | 'copy'
  | 'create' | 'remove' | 'export' | 'check' | 'lookUp' | 'run' | 'generate' | 'plan' | 'use'

/** What a step counts as in the turn's summary; `plan` steps are not counted (the plan card shows them). */
type AgentStepCategory = 'read' | 'search' | 'web' | 'kit' | 'write' | 'command' | 'image' | 'other' | 'plan'

const TOOLS: Record<string, [AgentStepVerb, AgentStepCategory]> = {
  document_read: ['read', 'read'],
  fs_read: ['read', 'read'],
  source_read: ['read', 'read'],
  source_git_log: ['read', 'read'],
  source_git_show: ['read', 'read'],
  source_git_blame: ['read', 'read'],
  view_image: ['view', 'read'],
  document_list: ['list', 'read'],
  fs_list: ['list', 'read'],
  source_list: ['list', 'read'],
  fs_stat: ['check', 'read'],
  source_git_status: ['check', 'read'],
  document_search: ['search', 'search'],
  file_search: ['search', 'search'],
  source_search: ['search', 'search'],
  source_file_search: ['search', 'search'],
  image_search: ['search', 'search'],
  web_search: ['searchWeb', 'search'],
  web_fetch: ['open', 'web'],
  web_article_save: ['save', 'web'],
  document_write: ['write', 'write'],
  artifact_write: ['save', 'write'],
  register_artifact: ['save', 'write'],
  save_image_asset: ['save', 'write'],
  apply_patch: ['edit', 'write'],
  fs_copy: ['copy', 'write'],
  fs_mkdir: ['create', 'write'],
  fs_remove: ['remove', 'write'],
  exec_command: ['run', 'command'],
  shell_exec: ['run', 'command'],
  image_generation: ['generate', 'image'],
  update_plan: ['plan', 'plan'],
}

/** The actions of a kit's tools (`<prefix>_<action>`, or `kit_<action>` routed by the file's extension). */
const KIT_ACTIONS: Record<string, [AgentStepVerb, AgentStepCategory]> = {
  inspect: ['read', 'read'],
  query: ['read', 'read'],
  check: ['check', 'read'],
  commands: ['lookUp', 'search'],
  run: ['edit', 'kit'],
  batch: ['edit', 'kit'],
  export: ['export', 'write'],
  create: ['create', 'write'],
  draft_ready: ['use', 'other'],
  draft_reopen: ['use', 'other'],
}

/**
 * The tool kinds an agent on this computer logs (`agent_<kind>`: Codex's items, ACP's tool `kind`), as Kition's own
 * steps read. `agent_think`, `agent_other` and the rest count as other steps.
 */
const EXTERNAL_TOOLS: Record<string, [AgentStepVerb, AgentStepCategory]> = {
  agent_read: ['read', 'read'],
  agent_edit: ['edit', 'write'],
  agent_delete: ['remove', 'write'],
  agent_move: ['edit', 'write'],
  agent_search: ['search', 'search'],
  agent_execute: ['run', 'command'],
  agent_fetch: ['open', 'web'],
}

type Fields = Record<string, unknown>

function fields(value: unknown): Fields {
  return value && typeof value === 'object' && !Array.isArray(value) ? value as Fields : {}
}

function text(value: unknown): string {
  return typeof value === 'string' ? value.trim() : ''
}

function baseName(path: string) {
  return path.split(/[\\/]/).filter(Boolean).pop() || path
}

function extensionOf(path: string) {
  const name = baseName(path)
  const dot = name.lastIndexOf('.')
  return dot > 0 ? name.slice(dot + 1) : ''
}

function clip(value: string, max: number) {
  const flat = value.replace(/\s+/g, ' ').trim()
  return flat.length > max ? `${flat.slice(0, max - 1)}…` : flat
}

function hostOf(url: string) {
  try {
    return new URL(url).host || url
  } catch {
    return url
  }
}

/** One step of a turn as people read it. */
export type AgentToolStep = {
  verb: AgentStepVerb
  category: AgentStepCategory
  /** The kit's name, for a kit's tool. */
  kit?: string
  /** The file, command, query or page it acted on, as shown. */
  object: string
  /** The command ids a kit's run carried, in order. */
  commands: string[]
  /** What the summary counts once each (files, pages); empty to count every call. */
  keys: string[]
}

/**
 * A tool call as Kition's steps read it: its name and arguments. An agent on this computer logs each call as
 * `agent_<kind>` with `{ title, input }` (`external/turn.rs`); a tool it called on an MCP server (`agent_mcp`, titled
 * `<server> · <tool>`) reads as that tool with its own arguments, so a kit tool it called through Kition reads as the
 * kit's.
 */
export function agentToolCall(name: string, argumentsValue: unknown): { name: string; input: Fields } {
  const input = fields(argumentsValue)
  if (name !== 'agent_mcp') return { name, input }
  const tool = text(input.title).split(' · ').at(-1)?.trim() ?? ''
  return tool ? { name: tool, input: fields(input.input) } : { name, input }
}

/** The paths an agent on this computer's call names: Codex's `paths`, else the path its input gives. */
function externalPaths(input: Fields): string[] {
  const listed = Array.isArray(input.paths) ? input.paths.map(text).filter(Boolean) : []
  if (listed.length) return listed
  const path = text(input.path) || text(input.file_path) || text(input.filePath) || text(input.abs_path)
  return path ? [path] : []
}

/** How a call of an agent on this computer reads (`agent_<kind>` with `{ title, input }`); its title when its input names nothing. */
function externalStep(verb: AgentStepVerb, category: AgentStepCategory, argumentsValue: Fields, locale: AgentTimelineLocale): AgentToolStep {
  const input = fields(argumentsValue.input)
  const title = clip(text(argumentsValue.title), 80)
  const step: AgentToolStep = { verb, category, object: '', commands: [], keys: [] }
  switch (category) {
    case 'read':
    case 'write': {
      const paths = externalPaths(input)
      step.object = listed(paths.map(baseName)) || title
      step.keys = paths
      return step
    }
    case 'search': {
      const query = text(input.query) || text(input.pattern)
      step.object = query ? quoted(query, locale) : title
      return step
    }
    case 'command':
      step.object = clip(commandText(input), 80) || title
      return step
    case 'web': {
      const url = text(input.url)
      step.object = url ? hostOf(url) : title
      step.keys = url ? [url] : []
      return step
    }
    default:
      step.object = title
      return step
  }
}

/**
 * The kit and action of a kit's tool call (`<prefix>_<action>`, or `kit_<action>` routed by the file's extension),
 * or `null` for another tool.
 */
export function agentKitToolOf(name: string, argumentsValue: unknown): { kit: KitCatalogEntry; action: string } | null {
  const input = fields(argumentsValue)
  for (const action of Object.keys(KIT_ACTIONS)) {
    if (!name.endsWith(`_${action}`)) continue
    const prefix = name.slice(0, -(action.length + 1))
    const kit = prefix === 'kit'
      ? kitEditingExtension(extensionOf(text(input.path)))
      : kitCatalog().find((entry) => entry.agentPrefix === prefix)
    if (kit) return { kit, action }
  }
  return null
}

function kitTool(name: string, input: Fields): { kit: string; verb: AgentStepVerb; category: AgentStepCategory } | null {
  const found = agentKitToolOf(name, input)
  if (!found) return null
  const [verb, category] = KIT_ACTIONS[found.action]
  return { kit: found.kit.title, verb, category }
}

function quoted(value: string, locale: AgentTimelineLocale) {
  return value ? i18next.getFixedT(locale, 'agent')('timeline.steps.quoted', { text: clip(value, 80) }) : ''
}

function pathsOf(input: Fields, output: Fields): string[] {
  const ops = Array.isArray(output.file_ops) ? output.file_ops : []
  const fromOps = ops.map((op) => text(fields(op).path)).filter(Boolean)
  if (fromOps.length) return fromOps
  const path = text(output.path) || text(input.path) || text(output.dst) || text(input.dst)
    || text(input.filename) || text(input.title)
  return path ? [path] : []
}

function listed(values: string[]) {
  if (!values.length) return ''
  return values.length > 1 ? `${values[0]} (+${values.length - 1})` : values[0]
}

function commandText(input: Fields) {
  const cmd = input.cmd ?? input.command
  if (Array.isArray(cmd)) return cmd.map(String).join(' ')
  return text(cmd)
}

/** How one tool call reads: its verb, its object, and what the summary counts it as. */
export function describeAgentToolStep(
  toolName: string,
  argumentsValue: unknown,
  outputValue: unknown,
  locale: AgentTimelineLocale = DEFAULT_AGENT_TIMELINE_LOCALE,
): AgentToolStep {
  const call = agentToolCall(toolName, argumentsValue)
  const external = EXTERNAL_TOOLS[call.name]
  if (external) return externalStep(external[0], external[1], call.input, locale)
  const { name, input } = call
  const output = fields(outputValue)
  const known = TOOLS[name]
  const kit = known ? null : kitTool(name, input)
  const [verb, category] = known ?? (kit ? [kit.verb, kit.category] : ['use', 'other'] as const)
  const step: AgentToolStep = { verb, category, object: '', commands: [], keys: [], ...(kit ? { kit: kit.kit } : {}) }

  if (kit) {
    const paths = pathsOf(input, output)
    step.object = listed(paths.map(baseName))
    step.keys = paths
    if (category === 'kit') {
      const steps = Array.isArray(input.steps) ? input.steps : []
      step.commands = steps.map((each) => text(fields(each).command)).filter(Boolean)
      if (!step.commands.length && text(input.command)) step.commands = [text(input.command)]
    }
    return step
  }

  switch (category) {
    case 'read':
    case 'write': {
      if (name === 'fs_copy' && (input.src || output.src)) {
        step.object = `${baseName(text(output.src) || text(input.src))} → ${baseName(text(output.dst) || text(input.dst))}`
        step.keys = [text(output.dst) || text(input.dst)]
        return step
      }
      const paths = pathsOf(input, output)
      const source = text(input.source_id)
      step.object = listed(paths.map(baseName)) || source
      step.keys = paths.length ? paths : source ? [source] : []
      return step
    }
    case 'search':
      step.object = quoted(text(input.query), locale)
      return step
    case 'web': {
      const urls = (Array.isArray(input.urls) ? input.urls.map(String) : [text(input.url)]).filter(Boolean)
      step.object = listed(urls.map(hostOf))
      step.keys = urls
      return step
    }
    case 'command':
      step.object = clip(commandText(input), 80)
      return step
    case 'image':
      step.object = text(input.prompt) ? quoted(text(input.prompt), locale) : ''
      return step
    case 'plan':
      return step
    default:
      step.object = getAgentToolDisplayName(name, locale)
      return step
  }
}

/** A step's verb: past once it ran, present while it runs. */
export function agentStepVerb(verb: AgentStepVerb, running: boolean, locale: AgentTimelineLocale = DEFAULT_AGENT_TIMELINE_LOCALE) {
  return i18next.getFixedT(locale, 'agent')(`timeline.steps.${running ? 'running' : 'done'}.${verb}`)
}

/** `ms` as people read a length of time: `18s`, `2m 5s`, `1h 3m`, in the locale's units. */
export function formatAgentDuration(ms: number, locale: AgentTimelineLocale = DEFAULT_AGENT_TIMELINE_LOCALE) {
  const unit = (value: number, name: 'second' | 'minute' | 'hour') =>
    new Intl.NumberFormat(locale, { style: 'unit', unit: name, unitDisplay: 'narrow' }).format(value)
  const seconds = Math.max(0, Math.floor((Number.isFinite(ms) ? ms : 0) / 1000))
  if (seconds < 60) return unit(seconds, 'second')
  if (seconds < 3600) return `${unit(Math.floor(seconds / 60), 'minute')} ${unit(seconds % 60, 'second')}`
  return `${unit(Math.floor(seconds / 3600), 'hour')} ${unit(Math.floor((seconds % 3600) / 60), 'minute')}`
}

export type AgentTurnState = 'running' | 'done' | 'failed' | 'stopped' | 'unknown'

export type AgentTurnSummary = {
  state: AgentTurnState
  /** The sentence of the line: what the turn did, or what it is doing now. */
  label: string
  /** The sentence already says how long the turn took ("Thought for 4s"). */
  timed: boolean
  /** Steps that failed. */
  failed: number
  startedAt: number
  /** When the turn's last known event happened; none while it runs. */
  endedAt?: number
  /** The steps the line opens to, in order: every one of them. */
  steps: AgentRunLogItem[]
  /** How the turn ended when that was not a success; shown under the line, never folded away. */
  outcome: AgentRunLogItem | null
  /** The model call the running turn waits to try again: a countdown on the line, not a row. */
  retry: AgentTurnRetry | null
}

/** A model call that failed and is tried again after `until` (ms since the epoch). */
export type AgentTurnRetry = { attempt: number; maxRetries: number; until: number; started: boolean }

/** A retry's row in the run log; the summary shows retries on its line instead. */
function isRetryItem(item: AgentRunLogItem) {
  return item.key.startsWith('retry-')
}

/** The running turn's latest retry that has not settled: no later retry, and its step has no answer yet. */
function pendingRetry(turn: AgentTurnView): AgentTurnRetry | null {
  const retry = turn.retries.at(-1)
  if (!retry || turn.end) return null
  const step = turn.steps.find((candidate) => candidate.step === retry.step)
  if (step?.message || step?.attemptError) return null
  return { attempt: retry.retry, maxRetries: retry.maxRetries, until: retry.at + Math.max(0, retry.delayMs), started: retry.started }
}

type Part = { category: AgentStepCategory; kit?: string; calls: number; keys: Set<string>; commands: number }

function capitalized(value: string, locale: AgentTimelineLocale) {
  return value ? value.charAt(0).toLocaleUpperCase(locale) + value.slice(1) : value
}

function partText(part: Part, locale: AgentTimelineLocale) {
  const t = i18next.getFixedT(locale, 'agent')
  if (part.category === 'kit') return t('timeline.summary.parts.kit', { count: part.commands, kit: part.kit })
  const count = part.keys.size ? part.keys.size : part.calls
  return t(`timeline.summary.parts.${part.category}`, { count })
}

/** What the turn did, counted by kind of step and kit, in the order the kinds first appear; not capitalized. */
function doneSentence(steps: AgentRunLogItem[], locale: AgentTimelineLocale): string {
  const parts = new Map<string, Part>()
  for (const item of steps) {
    if (item.kind !== 'tool' || !item.toolName) continue
    const step = describeAgentToolStep(item.toolName, item.payload?.input, item.payload?.output, locale)
    if (step.category === 'plan') continue
    const id = step.category === 'kit' ? `kit:${step.kit}` : step.category
    const part = parts.get(id) ?? { category: step.category, kit: step.kit, calls: 0, keys: new Set<string>(), commands: 0 }
    part.calls += 1
    part.commands += Math.max(1, step.commands.length)
    for (const key of step.keys) part.keys.add(key)
    parts.set(id, part)
  }
  if (!parts.size) return ''
  const list = new Intl.ListFormat(locale, { style: 'long', type: 'conjunction' })
  return list.format([...parts.values()].map((part) => partText(part, locale)))
}

/** What the running turn is doing: its running step in the present tense, else thinking. */
function runningSentence(items: AgentRunLogItem[], locale: AgentTimelineLocale): string {
  const dict = getAgentTimelineDict(locale)
  const running = items.filter((item) => item.status === 'running' && !isRetryItem(item)).at(-1)
  if (running?.kind === 'tool' && running.toolName) {
    const step = describeAgentToolStep(running.toolName, running.payload?.input, running.payload?.output, locale)
    const verb = agentStepVerb(step.verb, true, locale)
    return `${step.object ? `${verb} ${step.object}` : verb}…`
  }
  if (running?.kind === 'event' || running?.kind === 'final') return running.title
  return dict.activity.thinking
}

function stateOf(turn: AgentTurnView, busy: boolean): AgentTurnState {
  if (busy) return 'running'
  switch (turn.end?.reason) {
    case 'completed':
      return 'done'
    case 'cancelled':
      return 'stopped'
    case 'failed':
    case 'step-limit':
      return 'failed'
    default:
      return 'unknown'
  }
}

/**
 * The line of a finished turn: what it did, else how long it thought; an agent on this computer is named
 * ("Codex looked at 2 files"), Kition Agent is not.
 */
function finishedLabel(sentence: string, duration: string, agent: string, locale: AgentTimelineLocale) {
  const t = i18next.getFixedT(locale, 'agent')
  if (!agent) return sentence ? capitalized(sentence, locale) : t('timeline.summary.thoughtFor', { duration })
  return sentence
    ? t('timeline.summary.byAgent', { agent, sentence })
    : t('timeline.summary.agentThoughtFor', { agent, duration })
}

/**
 * The summary line of one turn, from its run log (`buildAgentRunLogItems`): the sentence, the
 * failures, the time it took, the steps it opens to, an outcome that needs to stay in view, and the
 * retry the running turn waits for.
 */
export function buildAgentTurnSummary({
  turn,
  items,
  busy,
  locale = DEFAULT_AGENT_TIMELINE_LOCALE,
  agent = '',
}: {
  turn: AgentTurnView
  items: AgentRunLogItem[]
  busy: boolean
  locale?: AgentTimelineLocale
  /** The name of the agent on this computer that answered ("Codex looked at 2 files"); empty for Kition Agent. */
  agent?: string
}): AgentTurnSummary {
  const steps = items.filter((item) => item.key !== 'outcome' && item.kind !== 'model' && item.kind !== 'final' && !isRetryItem(item))
  const outcome = items.find((item) => item.key === 'outcome' && item.status !== 'completed') ?? null
  const state = stateOf(turn, busy)
  const endedAt = state === 'running' ? undefined : turn.end?.at ?? lastKnownAt(turn)
  const failed = steps.filter((item) => item.kind === 'tool' && item.status === 'failed').length
  const sentence = state === 'running' ? runningSentence(items, locale) : doneSentence(steps, locale)
  const label = state === 'running'
    ? sentence
    : finishedLabel(sentence, formatAgentDuration((endedAt ?? turn.startedAt) - turn.startedAt, locale), agent.trim(), locale)
  return {
    state, label, timed: !sentence, failed, startedAt: turn.startedAt,
    ...(endedAt === undefined ? {} : { endedAt }), steps, outcome,
    retry: state === 'running' ? pendingRetry(turn) : null,
  }
}
