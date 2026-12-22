/**
 * What one turn changed, document by document, for the changes card under the turn: read from the tool runs the turn
 * completed and the receipts kits answer them with (`changes`: the objects created, changed, moved and deleted), never
 * from the model's words. A receipt's own `summary` (a sentence a kit may add, for the whole call or for one step) is
 * shown as it is; without one the card names the commands that ran.
 */
import i18next from 'i18next'
import type { KitView } from '@kition/sdk/protocol'
import { modifiedPaths } from './agentEventEffects'
import type { AgentToolRun, AgentTurnView } from './agentSessionView'
import { agentKitToolOf, agentToolCall } from './agentTurnSummary'
import { DEFAULT_LOCALE, type Locale } from '@/i18n/types'
import type { AgentWriteSpan } from './agentTurnUndo'

type Fields = Record<string, unknown>

function fields(value: unknown): Fields {
  return value && typeof value === 'object' && !Array.isArray(value) ? value as Fields : {}
}

function list(value: unknown): unknown[] {
  return Array.isArray(value) ? value : []
}

function text(value: unknown): string {
  return typeof value === 'string' ? value.trim() : ''
}

/** An object a receipt names: its id as the kit's tools use it, and its type. */
type AgentChangedObject = { id: string; type: string }

/** A part of a document a run acted on (`target`, a step's `at.part`): `{ slide: 3 }`, `{ sheetId: 2 }`. */
type AgentChangedPart = { noun: string; value: string | number }

/** One document a turn changed. */
export type AgentDocumentChanges = {
  /** The workspace path. */
  path: string
  /** The kit's name (`kit-icons/<name>.svg`), for a kit's document. */
  kit?: string
  /** `draft` when every write went to the agent's draft, which leaves the document as it was until merged. */
  mode: 'live' | 'draft'
  /** The kit command ids that ran, each once, in order. */
  commands: string[]
  /** The receipts' own sentences, in order. */
  summaries: string[]
  /** The objects created, changed and moved, each once, in the receipts' order. */
  objects: AgentChangedObject[]
  /** How many objects the receipts say changed; `null` when no receipt said. */
  changeCount: number | null
  /** The parts the runs acted on, each once. */
  parts: AgentChangedPart[]
  /** Cell ranges the steps named (`params.range`), each once. */
  ranges: string[]
  /** The turn made the document. */
  created: boolean
  /** The turn wrote the file's text (`document_write`, `apply_patch`). */
  rewritten: boolean
  /** When the first and last write of the document started and ended (ms since the epoch). */
  firstAt: number
  lastAt: number
  /**
   * When each write of the document ran, for a whole session's changes (`agentSessionChanges`): its Undo matches
   * the document's checkpoints to these, not to the span from the first to the last.
   */
  writes?: AgentWriteSpan[]
}

const RECEIPT_LISTS = ['created', 'changed', 'moved', 'deleted'] as const
const LOCATABLE_LISTS = ['created', 'changed', 'moved'] as const

function pushOnce<T>(items: T[], item: T, same: (a: T, b: T) => boolean = (a, b) => a === b) {
  if (!items.some((each) => same(each, item))) items.push(item)
}

/** The parts a run acted on: its `target` and each step's `at.part`. */
function partsOf(input: Fields): AgentChangedPart[] {
  const parts: AgentChangedPart[] = []
  const add = (value: unknown) => {
    for (const [noun, each] of Object.entries(fields(value))) {
      if (typeof each === 'number' || (typeof each === 'string' && each.trim())) {
        pushOnce(parts, { noun, value: each }, (a, b) => a.noun === b.noun && a.value === b.value)
      }
    }
  }
  add(input.target)
  for (const step of list(input.steps)) add(fields(fields(step).at).part)
  return parts
}

/** The receipt's sentences: the call's `summary`, else each completed step's. */
function receiptSummaries(output: Fields): string[] {
  const whole = text(output.summary)
  if (whole) return [whole]
  return list(output.completed).map((step) => text(fields(step).summary)).filter(Boolean)
}

function objectId(value: unknown): string {
  return typeof value === 'number' ? String(value) : text(value)
}

type Draft = AgentDocumentChanges & { live: boolean }

function emptyChanges(path: string, at: number): Draft {
  return {
    path, mode: 'draft', live: false, commands: [], summaries: [], objects: [], changeCount: null, parts: [],
    ranges: [], created: false, rewritten: false, firstAt: at, lastAt: at,
  }
}

/**
 * Whether a kit write was on the agent's draft: the call asked for it, or its answer gives the draft's
 * state (`draft: { state, version }`; an answer about the document has no `draft`).
 */
export function wroteDraft(input: Fields, output: Fields): boolean {
  return input.draft === true || text(fields(output.draft).state) !== ''
}

/** Adds one completed kit write (`run`, `batch`, `create`) to its document's changes. */
function addKitWrite(changes: Draft, action: string, input: Fields, output: Fields) {
  if (!wroteDraft(input, output)) changes.live = true
  if (action === 'create') {
    changes.created = true
    return
  }
  for (const step of list(input.steps)) {
    const command = text(fields(step).command)
    if (command) pushOnce(changes.commands, command)
    const range = text(fields(fields(step).params).range)
    if (range) pushOnce(changes.ranges, range)
  }
  const single = text(input.command)
  if (single) pushOnce(changes.commands, single)
  for (const part of partsOf(input)) pushOnce(changes.parts, part, (a, b) => a.noun === b.noun && a.value === b.value)
  for (const summary of receiptSummaries(output)) pushOnce(changes.summaries, summary)
  const receipt = fields(output.changes)
  if (output.changes && typeof output.changes === 'object') {
    const truncated = fields(receipt.truncated)
    const counted = RECEIPT_LISTS.reduce((sum, name) => sum + list(receipt[name]).length + (Number(truncated[name]) || 0), 0)
    changes.changeCount = (changes.changeCount ?? 0) + counted
    for (const name of LOCATABLE_LISTS) {
      for (const item of list(receipt[name])) {
        const id = objectId(fields(item).id)
        if (id) pushOnce(changes.objects, { id, type: text(fields(item).type) }, (a, b) => a.id === b.id)
      }
    }
  }
  // Without a receipt, the objects the steps acted on (`on`) are where to look.
  if (!changes.objects.length) {
    for (const step of list(input.steps)) {
      for (const id of list(fields(step).on)) {
        const each = objectId(id)
        if (each) pushOnce(changes.objects, { id: each, type: '' }, (a, b) => a.id === b.id)
      }
    }
  }
}

/**
 * The documents `runs` changed, in the order each was first written, with what changed in each; with `spans`, when
 * each write of each document ran.
 */
function agentDocumentChanges(runs: readonly AgentToolRun[], { spans = false } = {}): AgentDocumentChanges[] {
  const byPath = new Map<string, Draft>()
  const changesOf = (path: string, run: AgentToolRun) => {
    const known = byPath.get(path) ?? emptyChanges(path, run.startedAt)
    known.firstAt = Math.min(known.firstAt, run.startedAt)
    known.lastAt = Math.max(known.lastAt, run.endedAt ?? run.startedAt)
    if (spans) known.writes = [...(known.writes ?? []), { from: run.startedAt, to: run.endedAt ?? run.startedAt }]
    byPath.set(path, known)
    return known
  }
  for (const run of runs) {
    if (run.status !== 'completed') continue
    // A kit tool an agent on this computer called through Kition's MCP server reads as the kit's (`agentToolCall`).
    const call = agentToolCall(run.name, run.arguments)
    const kitTool = agentKitToolOf(call.name, call.input)
    if (kitTool?.action === 'export') {
      // An export makes new files: the paths it wrote (another free name when the one asked for was taken).
      for (const file of list(fields(run.output).files)) {
        const path = text(fields(file).path)
        if (!path) continue
        const changes = changesOf(path, run)
        changes.live = true
        changes.created = true
      }
      continue
    }
    if (kitTool) {
      if (!['run', 'batch', 'create'].includes(kitTool.action)) continue
      const input = call.input
      const output = fields(run.output)
      const path = text(output.path) || text(input.path)
      if (!path) continue
      const changes = changesOf(path, run)
      changes.kit = kitTool.kit.name
      addKitWrite(changes, kitTool.action, input, output)
      continue
    }
    for (const path of modifiedPaths(run)) {
      const changes = changesOf(path, run)
      changes.live = true
      changes.rewritten = true
    }
  }
  return [...byPath.values()].map(({ live, ...changes }) => ({ ...changes, mode: live ? 'live' : 'draft' }))
}

/** The documents a turn changed. */
export function agentTurnChanges(turn: AgentTurnView): AgentDocumentChanges[] {
  return agentDocumentChanges(turn.toolRuns)
}

/**
 * What a whole session changed, document by document: an agent's terminal session, whose card shows once it ends.
 * Its MCP calls reach the card only as tool runs in the session's log. Each document keeps when each of its writes
 * ran, so Undo takes back only this session's (`agentTurnCheckpoints`).
 */
export function agentSessionChanges(turns: readonly AgentTurnView[]): AgentDocumentChanges[] {
  return agentDocumentChanges(turns.flatMap((turn) => turn.toolRuns), { spans: true })
}

/** The documents every turn of a session changed, each once, in the order each was first changed. */
export function agentSessionChangedPaths(turns: readonly AgentTurnView[]): string[] {
  const paths: string[] = []
  for (const turn of turns) for (const changes of agentTurnChanges(turn)) pushOnce(paths, changes.path)
  return paths
}

const SHOWN_COMMANDS = 3
const SHOWN_SUMMARIES = 2

/** The card's one line: the receipts' sentences, else the commands that ran, else what kind of write it was. */
export function agentChangesSummary(changes: AgentDocumentChanges, locale: Locale = DEFAULT_LOCALE): string {
  const t = i18next.getFixedT(locale, 'agent')
  const more = (shown: number, all: number) => (all > shown ? ` ${t('turnChanges.more', { count: all - shown })}` : '')
  if (changes.summaries.length) {
    return `${changes.summaries.slice(0, SHOWN_SUMMARIES).join('; ')}${more(SHOWN_SUMMARIES, changes.summaries.length)}`
  }
  if (changes.commands.length) {
    const commands = changes.commands.slice(0, SHOWN_COMMANDS).join(', ')
    return `${t('turnChanges.summary.ran', { commands })}${more(SHOWN_COMMANDS, changes.commands.length)}`
  }
  if (changes.created) return t('turnChanges.summary.created')
  if (changes.rewritten) return t('turnChanges.summary.rewritten')
  if (changes.changeCount) return t('turnChanges.summary.objects', { count: changes.changeCount })
  return t('turnChanges.summary.changed')
}

/** The parts whose names are translated: by number (`slide`), by id (`slideId`), and a sheet by its name. */
const NAMED_PARTS = new Set(['slide', 'page', 'sheet', 'slideId', 'pageId', 'sheetId'])

/** One part as people read it: `Slide 3`; another kit's noun by its name and value. */
function partText(part: AgentChangedPart, locale: Locale) {
  if (!NAMED_PARTS.has(part.noun)) return `${part.noun} ${part.value}`
  return i18next.getFixedT(locale, 'agent')(`turnChanges.parts.${part.noun}`, { value: part.value })
}

/** Where the changes are and how many: `Slide 1 · 3 changes`, a cell range, a layer. */
export function agentChangesScope(changes: AgentDocumentChanges, locale: Locale = DEFAULT_LOCALE): string {
  const t = i18next.getFixedT(locale, 'agent')
  const pieces = [
    ...changes.parts.slice(0, 2).map((part) => partText(part, locale)),
    ...changes.ranges.slice(0, 2),
  ]
  if (changes.changeCount !== null) pieces.push(t('turnChanges.count', { count: changes.changeCount }))
  return pieces.join(' · ')
}

/**
 * Where Locate shows the document (KitLinks `view`): the first changed object and the part, as far as the receipts
 * say; `null` when they name neither, and Locate only opens the document.
 */
export function agentLocateView(changes: AgentDocumentChanges): KitView | null {
  const view: KitView = {}
  const object = changes.objects[0]
  if (object) view.objectId = object.id
  for (const part of changes.parts) {
    if (part.noun === 'slide' && typeof part.value === 'number' && view.slide === undefined) view.slide = part.value
    if (part.noun === 'page' && typeof part.value === 'number' && view.page === undefined) view.page = part.value
    if (part.noun === 'sheet' && typeof part.value === 'string' && view.sheet === undefined) view.sheet = part.value
  }
  // A range is shown from its first cell.
  const cell = changes.ranges[0]?.split(':')[0]?.trim()
  if (cell) view.cell = cell
  return Object.keys(view).length ? view : null
}
