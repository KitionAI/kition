import type { KitCommand, KitModuleCreation, KitModuleManifest } from './kitModule'
import type { LentFiles } from './lentFiles'

/** What the page keeps in sync about the open document after every request that can change it. */
export type KitEngineInfo = {
  width: number
  height: number
  revision: number
  dirty: boolean
  canUndo: boolean
  canRedo: boolean
  /** The SDK's `inspect()` JSON; each kit's editor reads its own fields from it. */
  inspected: Record<string, unknown>
}

export type KitEngineRequest =
  | { method: 'open'; manifest: KitModuleManifest; name: string; bytes: ArrayBuffer; lent: LentFiles | null; kdmState?: { snapshot: ArrayBuffer; blobs: ArrayBuffer } | null }
  | { method: 'create'; manifest: KitModuleManifest; name: string; width: number; height: number; lent: LentFiles | null; creation: KitModuleCreation }
  | { method: 'execute'; command: string; params: Record<string, unknown> }
  | { method: 'render'; x: number; y: number; scale: number; width: number; height: number }
  | { method: 'renderArea'; x0: number; y0: number; x1: number; y1: number; width: number; height: number }
  | { method: 'commands' }
  | { method: 'disabledCommands' }
  | { method: 'save' }
  | { method: 'markSaved' }
  | { method: 'invoke'; name: string; args: unknown[] }
  | { method: 'tool'; name: KitToolMethod; args: unknown[]; settled: boolean }

/** The engine-tools capability's methods (Kition platform, U3a), each answering JSON. */
export type KitToolMethod = 'tools' | 'tool' | 'selectTool' | 'pointer' | 'toolKey' | 'toolText' | 'toolState'

export type KitEngineResponse = { id: number; ok: true; value: unknown } | { id: number; ok: false; error: string }

type Pending = { resolve: (value: unknown) => void; reject: (error: Error) => void }

const CLOSED_INFO: KitEngineInfo = { width: 0, height: 0, revision: 0, dirty: false, canUndo: false, canRedo: false, inspected: {} }

/**
 * The page's handle on one document open in a kit engine worker. Every call
 * is asynchronous and answered in order; `info` is current after each change.
 */
export class KitEngine {
  private readonly pending = new Map<number, Pending>()
  private nextId = 1
  private failure: Error | null = null

  private constructor(private readonly worker: Worker, public info: KitEngineInfo) {}

  /**
   * Starts a worker and opens the file's bytes in it with the kit's SDK; the bytes move to the
   * worker. `lent` is where the document's other files (media) are read from, if anywhere.
   * `kdmState` opens the document as that KDM state (its snapshot and blobs move too); with
   * empty `bytes`, the KDM state alone, for a file that does not exist yet.
   */
  static async open(manifest: KitModuleManifest, name: string, bytes: ArrayBuffer, lent: LentFiles | null = null, kdmState: { snapshot: ArrayBuffer; blobs: ArrayBuffer } | null = null) {
    const worker = new Worker(new URL('./kitEngine.worker.ts', import.meta.url), { type: 'module' })
    const engine = new KitEngine(worker, CLOSED_INFO)
    worker.onmessage = (event: MessageEvent<KitEngineResponse>) => engine.settle(event.data)
    worker.onerror = (event) => engine.fail(new Error(event.message || 'the kit engine stopped'))
    try {
      const transfer = kdmState ? [bytes, kdmState.snapshot, kdmState.blobs] : [bytes]
      engine.info = (await engine.call({ method: 'open', manifest, name, bytes, lent, kdmState }, transfer)) as KitEngineInfo
      return engine
    } catch (error) {
      engine.dispose()
      throw error
    }
  }

  /**
   * Starts a worker with a new, empty document made by the kit's SDK; nothing is written yet.
   * `lent` lets it read other files, for example the clip a video project is made from; `creation`
   * `blank` makes a person's New (`createKitModuleDocument`).
   */
  static async create(manifest: KitModuleManifest, name: string, width: number, height: number, lent: LentFiles | null = null, creation: KitModuleCreation = 'plain') {
    const worker = new Worker(new URL('./kitEngine.worker.ts', import.meta.url), { type: 'module' })
    const engine = new KitEngine(worker, CLOSED_INFO)
    worker.onmessage = (event: MessageEvent<KitEngineResponse>) => engine.settle(event.data)
    worker.onerror = (event) => engine.fail(new Error(event.message || 'the kit engine stopped'))
    try {
      engine.info = (await engine.call({ method: 'create', manifest, name, width, height, lent, creation })) as KitEngineInfo
      return engine
    } catch (error) {
      engine.dispose()
      throw error
    }
  }

  get width() {
    return this.info.width
  }

  get height() {
    return this.info.height
  }

  private settle(response: KitEngineResponse) {
    const waiting = this.pending.get(response.id)
    if (!waiting) return
    this.pending.delete(response.id)
    if (response.ok === true) waiting.resolve(response.value)
    else waiting.reject(new Error(response.error))
  }

  private fail(error: Error) {
    this.failure = error
    for (const waiting of this.pending.values()) waiting.reject(error)
    this.pending.clear()
  }

  private call(request: KitEngineRequest, transfer: Transferable[] = []) {
    if (this.failure) return Promise.reject(this.failure)
    const id = this.nextId++
    return new Promise<unknown>((resolve, reject) => {
      this.pending.set(id, { resolve, reject })
      this.worker.postMessage({ id, request }, transfer)
    })
  }

  async execute(command: string, params: Record<string, unknown> = {}) {
    const { result, info } = (await this.call({ method: 'execute', command, params })) as { result: string; info: KitEngineInfo }
    this.info = info
    return result
  }

  /** RGBA8 of the area at (`x`, `y`) document pixels shown at `scale` screen pixels per pixel. */
  async render(x: number, y: number, scale: number, width: number, height: number) {
    return new Uint8Array((await this.call({ method: 'render', x, y, scale, width, height })) as ArrayBuffer)
  }

  /** RGBA8 of the document area (`x0`, `y0`)–(`x1`, `y1`), averaged down to exactly `width` × `height`. */
  async renderArea(x0: number, y0: number, x1: number, y1: number, width: number, height: number) {
    return new Uint8Array((await this.call({ method: 'renderArea', x0, y0, x1, y1, width, height })) as ArrayBuffer)
  }

  async commands() {
    return (await this.call({ method: 'commands' })) as KitCommand[]
  }

  /** The ids of the commands that cannot run now: the cheap call for menu and shortcut states. */
  async disabledCommands() {
    return (await this.call({ method: 'disabledCommands' })) as string[]
  }

  /** The document as file bytes; it stays unsaved until `markSaved`. */
  async save() {
    return new Uint8Array((await this.call({ method: 'save' })) as ArrayBuffer)
  }

  async markSaved() {
    this.info = (await this.call({ method: 'markSaved' })) as KitEngineInfo
  }

  /**
   * Calls one of the kit module's own document methods beyond the shared contract, for example
   * Photo's `selectionOutline`. Typed-array results arrive as that array. Changes made this way
   * are not reflected in `info`; use `execute` for edits.
   */
  async invoke<T = unknown>(name: string, ...args: unknown[]) {
    return (await this.call({ method: 'invoke', name, args })) as T
  }

  /**
   * Calls one of the engine's tool methods and returns its parsed answer. `info` is brought up
   * to date when the call changed the document, or always when `settled` (the end of a gesture,
   * which may change only the selection); mid-drag calls skip that, since `inspect()` costs.
   */
  async tool<T = unknown>(name: KitToolMethod, args: unknown[] = [], settled = false) {
    const { value, info } = (await this.call({ method: 'tool', name, args, settled })) as { value: T; info: KitEngineInfo | null }
    if (info) this.info = info
    return { value, changed: info != null }
  }

  dispose() {
    this.worker.terminate()
    this.fail(new Error('the document was closed'))
  }
}
