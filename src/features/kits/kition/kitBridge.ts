import type { KitsBridgeChanged, KitsBridgeCommand, KitsBridgeDocument, KitsBridgeDraftInfo, KitsBridgeLiveDocument, KitsBridgeRunStep } from '@/api/kits'
import { uint8ArrayToBase64 } from '@/services/desktopClient/base64'
import { runtimeBridge, type BridgeChannel } from '@/services/runtimeBridge'
import { kitDraft } from './kitDrafts'

/**
 * This window's end of the Kit AI bridge (Kition platform KitAgent A7 to A10):
 * the runtime asks over one event stream which kit documents are open here
 * and runs the agent's kit tools on them; the open editors answer with their
 * live engines, so the person sees each edit at once and it joins the undo
 * history. The requests arrive on the window's shared bridge stream
 * (`runtimeBridge`), which this channel keeps open while an editor is
 * registered.
 *
 * Refusals carry their error `data` (an object-model refusal's `{ code, index, message }`),
 * which the runtime turns into the structured error codes of the agent's tool results.
 */

/** What a kit editor offers the bridge for its document. */
export type BridgeEditor = {
  path: string
  kitId: string
  revision: () => number
  dirty: () => boolean
  /**
   * What the kit's editor lists that it can do (Kit UI protocol capabilities). The runtime goes by it: with
   * `context` a step's `on` and names (`as`, `$name`) reach the editor, with `changes` and `premises` it reads
   * `follow` and `premise` below, with `outputs` it takes an export's files with `takeOutput`.
   */
  capabilities?: readonly string[]
  /** The document as the agent sees it (or its draft, with `draft`), at the part it asked for; an embedded kit UI answers asynchronously. */
  inspect: (options?: InspectOptions) => KitsBridgeLiveDocument | Promise<KitsBridgeLiveDocument>
  commands: (query: string) => Promise<KitsBridgeCommand[]>
  run: (steps: Array<{ command: string; params?: Record<string, unknown> }>, save: boolean, options?: RunOptions) => Promise<{ completed: KitsBridgeRunStep[]; saved: boolean; closed?: boolean; notRun?: number }>
  /** A PNG of the whole document (or its draft), at most `maxSize` pixels on its longer side, as base64. */
  preview: (maxSize: number, options?: DraftOption) => Promise<string>
  /**
   * The agent's draft (KHP A12), when the kit keeps drafts: the agent may ask for
   * review or take a draft back. Merging and discarding are the person's, never the bridge's.
   */
  draft?: { ready: () => Promise<KitsBridgeDraftInfo>; reopen: () => Promise<KitsBridgeDraftInfo> }
  /**
   * The kit's object model (Kit UI protocol section 7a), when it lists `model`: the agent's
   * `<prefix>_query` and `<prefix>_batch`. `onDraft` says whether the kit also runs them on the
   * agent's draft (capability `draft-model`); without it a draft batch is refused, never run on
   * the document.
   */
  model?: {
    describe: (options?: DraftOption) => Promise<Record<string, unknown>>
    batch: (request: ModelBatchRequest, options?: DraftOption) => Promise<Record<string, unknown>>
    onDraft: boolean
  }
  /**
   * Saves the document (`document/save`); answers whether it is saved. `by` says who asked: the
   * agent (a batch that saves) or the person (Save in the unsaved-close and quit dialogs), so that
   * only the person's save counts as theirs (Getting Started's "edit and save").
   */
  save?: (by: 'agent' | 'person') => Promise<boolean>
  /**
   * Runs before an agent's write that saves the document (not a draft's): records the document as it is now in
   * the version history when no checkpoint holds it, the "before" of the agent's turn.
   */
  beforeAgentWrite?: () => Promise<void>
  /** The kit's diagnostics on the document or the agent's draft (`document/check`, KHP A21), when the kit lists `check`. */
  check?: (options?: DraftOption) => Promise<unknown[]>
  /**
   * The version of the document's KDM state, and what changed since one (`ai/version`, `ai/changes`), when the
   * kit lists `changes`: the runtime tells the agent by them what its call and what others changed.
   */
  follow?: { version: () => Promise<string>; changes: (since: string) => Promise<Record<string, unknown>> }
  /** What the runtime asks before a write, to know what the write depends on (`ai/premise`), when the kit lists `premises`. */
  premise?: (method: string, params: Record<string, unknown>) => Promise<unknown>
  /** The next piece of a file a command of the last run made (`ai/takeOutput`), when the kit lists `outputs`. */
  takeOutput?: (output: string, options?: DraftOption) => Promise<ArrayBuffer>
}

/** A `model/batch` as the agent sends it. */
type ModelBatchRequest = { origin?: unknown; ops: Array<Record<string, unknown>>; load: Array<Record<string, unknown>> }

/** A refusal the runtime reads a structured error code from (`data.code`). */
class BridgeRefusal extends Error {
  constructor(
    message: string,
    readonly data: { code: string; index?: number | null },
  ) {
    super(message)
  }
}

/** `draft: true` works on the agent's draft of the document instead of the document. */
type DraftOption = { draft?: boolean }

/**
 * A run is the agent's, unless a host feature makes the change (`ai/run`'s `origin`): then
 * `originLabel` names the feature, and `form` says its steps are written as the kit's tools list them.
 */
type RunOptions = DraftOption & { origin?: 'system'; originLabel?: string; form?: 'published' }

function hostOrigin(args: Record<string, unknown>): Pick<RunOptions, 'origin' | 'originLabel' | 'form'> {
  if (args.origin !== 'system') return {}
  return {
    origin: 'system',
    ...(typeof args.originLabel === 'string' ? { originLabel: args.originLabel } : {}),
    ...(args.form === 'published' ? { form: 'published' } : {}),
  }
}

/**
 * Where an agent's inspect looks (`ai/inspect`): the runtime reads the tool's `target` into the
 * editor state to set for the read (`context`) and the part's number (`part`).
 */
type InspectOptions = DraftOption & { context?: { on?: Array<string | number>; part?: Record<string, unknown>; time?: number }; part?: number }

function inspectOptions(args: Record<string, unknown>, onDraft: DraftOption): InspectOptions {
  return {
    ...onDraft,
    ...(args.context && typeof args.context === 'object' ? { context: args.context as InspectOptions['context'] } : {}),
    ...(typeof args.part === 'number' ? { part: args.part } : {}),
  }
}

const editors = new Map<string, BridgeEditor>()
let close: (() => void) | null = null

/** The documents open for the agent alone, by path. */
let unseen: ReadonlyMap<string, { closedByPerson: boolean }> = new Map()
/** The agent's calls on each open document: how many run, and when the last one ended. */
const uses = new Map<string, { running: number; last: number }>()
/** The open documents an agent's call that writes ran on. */
const writtenOn = new Set<string>()
const writeListeners = new Set<(path: string) => void>()

/** While Kition asks its windows whether it may quit: how many holds there are, and what ends the last. */
let hold: { holders: number; over: Promise<void>; end: () => void } | null = null
/** The agent's calls that change a document and run now. */
const changing = new Set<Promise<void>>()
/**
 * The runtime no longer waits for a call after two minutes, and its agent may ask again: one that
 * waited longer than this, for the hold or for the calls before it, changes nothing.
 */
const HELD_AT_MOST_MS = 100_000

/**
 * Holds back every call of the agent that would change a document here, until the answer is called.
 * Those that run now end first; `null`, and nothing is held, when they take longer than `limitMs`.
 */
export async function holdAgentWrites(limitMs = 10_000): Promise<(() => void) | null> {
  if (hold) hold.holders += 1
  else {
    let end = () => {}
    const over = new Promise<void>((resolve) => { end = resolve })
    hold = { holders: 1, over, end }
  }
  const held = hold
  let released = false
  const release = () => {
    if (released) return
    released = true
    held.holders -= 1
    if (held.holders) return
    hold = null
    held.end()
  }
  let timer: ReturnType<typeof setTimeout> | undefined
  const ended = await Promise.race([
    Promise.all(changing).then(() => true),
    new Promise<boolean>((resolve) => { timer = setTimeout(() => resolve(false), limitMs) }),
  ])
  clearTimeout(timer)
  if (ended) return release
  release()
  return null
}

/** Whether a call of the agent changes the document it is on, or the draft of it. */
function changes(method: string, params: Record<string, unknown>) {
  if (method !== 'kit/call') return false
  const ops = (params.arguments as { ops?: unknown } | undefined)?.ops
  return params.tool === 'run' || params.tool === 'draft_ready' || params.tool === 'draft_reopen' || (params.tool === 'batch' && Array.isArray(ops) && ops.length > 0)
}

/** Runs a call that changes a document, once none is held back; `received` is when it came to this window. */
async function change<Answer>(received: number, answer: () => Promise<Answer>) {
  while (hold) await hold.over
  if (Date.now() - received > HELD_AT_MOST_MS) throw new Error('Kition was busy, or was asked to quit, for too long; the document was not changed')
  let ended = () => {}
  const runs = new Promise<void>((resolve) => { ended = resolve })
  changing.add(runs)
  try {
    return await answer()
  } finally {
    changing.delete(runs)
    ended()
  }
}

/**
 * Says which open documents the person does not see: the window opened them for the agent, which is told so
 * (`kit/documents`), and also when the person had closed one.
 */
export function setUnseenDocuments(documents: ReadonlyMap<string, { closedByPerson: boolean }>) {
  unseen = new Map([...documents].map(([path, how]) => [normalize(path), how]))
}

/** The agent's use of the open document at `path`: whether a call runs, and when the last one ended; `null` before the first. */
export function agentUse(path: string): { running: boolean; last: number } | null {
  const use = uses.get(normalize(path))
  return use ? { running: use.running > 0, last: use.last } : null
}

/** Hears that the agent changed an open document, or made its draft, which the person reviews in the editor. */
export function onAgentWrite(listener: (path: string) => void) {
  writeListeners.add(listener)
  return () => void writeListeners.delete(listener)
}

/** Whether closing the editor of `path` would lose work: edits not saved, or the agent's draft. */
export function hasUnsavedWork(path: string) {
  return openWithUnsavedEdits(path) || kitDraft(normalize(path)).state !== 'none'
}

/** Runs one of the agent's calls on a document, counted as its use. */
async function used<Answer>(method: string, params: Record<string, unknown>, received: number | undefined, answer: () => Promise<Answer>) {
  const path = normalize(String(params.path ?? ''))
  if (!editors.has(path)) return answer()
  const use = uses.get(path) ?? { running: 0, last: 0 }
  uses.set(path, use)
  use.running += 1
  const args = (params.arguments ?? {}) as Record<string, unknown>
  const writes = method === 'kit/call' && (params.tool === 'run' || (params.tool === 'batch' && Array.isArray(args.ops) && args.ops.length > 0))
  // The editor reports what a call changes on its own (`reportBridgeChange`), now or a little later.
  if (writes) writtenOn.add(path)
  try {
    const answered = await (changes(method, params) ? change(received ?? Date.now(), answer) : answer())
    if (writes && args.draft === true) writeListeners.forEach((listener) => listener(path))
    return answered
  } finally {
    use.running -= 1
    use.last = Date.now()
  }
}

function normalize(path: string) {
  return path.trim().replace(/^\.\//, '').replace(/^\/+/, '')
}

function editorFor(params: Record<string, unknown> | undefined) {
  const path = normalize(String(params?.path ?? ''))
  const editor = editors.get(path)
  if (!editor) throw new Error(`${path} is not open in a kit editor here`)
  if (params?.kit && params.kit !== editor.kitId) throw new Error(`${path} is open in ${editor.kitId}, not ${String(params.kit)}`)
  return editor
}

/** The checkpoint before an agent's saving write; a failure to record it never stops the write. */
async function checkpointFirst(editor: BridgeEditor) {
  try {
    await editor.beforeAgentWrite?.()
  } catch (error) {
    console.warn('[kit] could not record the version before the agent\'s edit', error)
  }
}

/** Where the person has a document, for the runtime: nothing to say of one in a tab. */
function place(path: string): Pick<KitsBridgeDocument, 'shown' | 'closedByPerson'> {
  const how = unseen.get(normalize(path))
  if (!how) return {}
  return { shown: false, ...(how.closedByPerson ? { closedByPerson: true } : {}) }
}

async function answerRequest(method: string, params: Record<string, unknown>) {
  switch (method) {
    case 'kit/documents': {
      const documents: KitsBridgeDocument[] = [...editors.values()].map((editor) => ({
        path: editor.path,
        kit: editor.kitId,
        dirty: editor.dirty(),
        revision: editor.revision(),
        ...(editor.capabilities ? { capabilities: [...editor.capabilities] } : {}),
        ...place(editor.path),
      }))
      return { documents }
    }
    case 'kit/call': {
      const editor = editorFor(params)
      const args = (params.arguments ?? {}) as Record<string, unknown>
      const onDraft: DraftOption = args.draft === true ? { draft: true } : {}
      switch (params.tool) {
        case 'inspect':
          return { document: await editor.inspect(inspectOptions(args, onDraft)) }
        case 'commands': {
          const commands = await editor.commands(String(args.query ?? ''))
          return { commands, total: commands.length }
        }
        case 'run': {
          const steps = Array.isArray(args.steps) ? (args.steps as Array<{ command: string; params?: Record<string, unknown> }>) : []
          if (!steps.length) throw new Error('`steps` must be a non-empty array')
          if (onDraft.draft && !editor.draft) throw new Error(`${editor.path} is open in an editor that keeps no drafts; edit it live`)
          const saves = !onDraft.draft && args.save !== false
          if (saves) await checkpointFirst(editor)
          const result = await editor.run(steps, saves, { ...onDraft, ...hostOrigin(args) })
          // A run that closed the document leaves nothing to inspect.
          const closed = result.closed === true || (result.completed.at(-1)?.result as { closed?: unknown } | null | undefined)?.closed === true
          return closed ? { ...result } : { ...result, document: await editor.inspect(onDraft) }
        }
        case 'describe':
        case 'batch': {
          const model = editor.model
          if (!model) throw new BridgeRefusal(`${editor.path} is open in an editor whose kit serves no object model`, { code: 'unsupported' })
          if (onDraft.draft && !model.onDraft) throw new BridgeRefusal(`${editor.path} is open in an editor that cannot run object-model batches on a draft; edit the draft with its run tool`, { code: 'unsupported' })
          if (params.tool === 'describe') return model.describe(onDraft)
          const ops = Array.isArray(args.ops) ? (args.ops as Array<Record<string, unknown>>) : []
          const load = Array.isArray(args.load) ? (args.load as Array<Record<string, unknown>>) : []
          if (ops.length > 0 && !onDraft.draft && args.save === true) await checkpointFirst(editor)
          // The KDM state version is the host's, not the agent's.
          const answer: Record<string, unknown> = { ...(await model.batch({ origin: args.origin, ops, load }, onDraft)) }
          delete answer.version
          const writes = ops.length > 0
          const saved = writes && !onDraft.draft && args.save === true && editor.save ? await editor.save('agent') : false
          return { ...answer, saved }
        }
        case 'check': {
          if (!editor.check) throw new BridgeRefusal(`${editor.path} is open in an editor whose kit cannot check documents yet`, { code: 'unsupported' })
          return { diagnostics: await editor.check(onDraft) }
        }
        case 'version':
        case 'changes': {
          if (!editor.follow) throw new BridgeRefusal(`${editor.path} is open in an editor that keeps no versions of its document`, { code: 'unsupported' })
          return params.tool === 'version' ? { version: await editor.follow.version() } : editor.follow.changes(String(args.since ?? ''))
        }
        case 'premise': {
          if (!editor.premise) throw new BridgeRefusal(`${editor.path} is open in an editor that does not say what a write depends on`, { code: 'unsupported' })
          return editor.premise(String(args.method ?? ''), (args.params ?? {}) as Record<string, unknown>)
        }
        case 'take_output': {
          if (!editor.takeOutput) throw new BridgeRefusal(`${editor.path} is open in an editor that hands over no files of its commands`, { code: 'unsupported' })
          return { data: uint8ArrayToBase64(new Uint8Array(await editor.takeOutput(String(args.output ?? ''), onDraft))) }
        }
        case 'draft_ready':
        case 'draft_reopen': {
          if (!editor.draft) throw new Error(`${editor.path} is open in an editor that keeps no drafts`)
          return params.tool === 'draft_ready' ? editor.draft.ready() : editor.draft.reopen()
        }
        default:
          throw new Error(`unknown kit tool ${String(params.tool)}`)
      }
    }
    case 'kit/preview':
      return { png: await editorFor(params).preview(Math.max(1, Number(params.maxSize) || 1024), params.draft === true ? { draft: true } : {}) }
    default:
      throw new Error(`unknown bridge method ${method}`)
  }
}

// Which documents are open is answered at once, not after a long edit still running: the runtime
// asks it before every tool call and would take an open document for a closed one.
const channel: BridgeChannel = { handles: (method) => method.startsWith('kit/'), immediate: (method) => method === 'kit/documents', handle: (method, params, received) => used(method, params, received, () => answerRequest(method, params)) }

/** Makes an open kit editor reachable by the agent; returns the function that withdraws it. */
export function registerBridgeEditor(editor: BridgeEditor) {
  const path = normalize(editor.path)
  editors.set(path, editor)
  close ??= runtimeBridge.open(channel)
  return () => {
    if (editors.get(path) === editor) {
      editors.delete(path)
      uses.delete(path)
      writtenOn.delete(path)
    }
    if (editors.size) return
    close?.()
    close = null
  }
}

/** Whether the workspace file at `path` is open in a kit editor with unsaved edits (KitFiles FA14). */
export function openWithUnsavedEdits(path: string) {
  return editors.get(normalize(path))?.dirty() ?? false
}

/** The workspace files open in a kit editor here with unsaved edits. */
export function openFilesWithUnsavedEdits() {
  return [...editors.values()].filter((editor) => editor.dirty()).map((editor) => editor.path)
}

/**
 * Saves the kit editor of `path`, as the person asked before closing its tab: whether it saved;
 * `null` when no editor of it that saves is open here (a read-only one).
 */
export async function saveOpenEditor(path: string) {
  const editor = editors.get(normalize(path))
  return editor?.save ? editor.save('person') : null
}

/** Tells the agent a live document changed (A8 `kit.changed`), and who changed it. */
export function reportBridgeChange(change: KitsBridgeChanged) {
  const path = normalize(change.path)
  runtimeBridge.notify('kit.changed', { ...change, path })
  if (change.by === 'agent' && writtenOn.has(path)) writeListeners.forEach((listener) => listener(path))
}
