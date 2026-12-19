/// <reference lib="webworker" />
/**
 * One open kit document in its own worker: the kit's SDK decodes, renders,
 * edits, and encodes here, so the page stays responsive however large the
 * file is, and a failing engine cannot take the page down. Requests are
 * answered in the order they arrive.
 */
import { createKitModuleDocument, kitModuleCommands, loadKitModule, openKitModuleDocument, type KitModuleDocument } from './kitModule'
import type { KitEngineInfo, KitEngineRequest, KitEngineResponse, KitToolMethod } from './kitEngine'
import { lendFiles } from './lentFiles'

declare const self: DedicatedWorkerGlobalScope

let doc: KitModuleDocument | null = null
/** The open document's file name: a kit picks the format it saves in from the extension (`.ksheet`, not `.xlsx`). */
let docName: string | undefined

/** The shared contract's own methods, which `invoke` must not reach around. */
const CONTRACT = new Set(['free', 'execute', 'save', 'markSaved', 'constructor', 'open', 'create', 'openWithKdmState'])

function info(open: KitModuleDocument): KitEngineInfo {
  const inspected = JSON.parse(open.inspect()) as Record<string, unknown>
  return {
    width: open.width,
    height: open.height,
    revision: Number(open.revision),
    dirty: open.dirty,
    canUndo: inspected.canUndo === true,
    canRedo: inspected.canRedo === true,
    inspected,
  }
}

const TOOL_METHODS = new Set<KitToolMethod>(['tools', 'tool', 'selectTool', 'pointer', 'toolKey', 'toolText', 'toolState'])

function opened() {
  if (!doc) throw new Error('no document is open')
  return doc
}

async function handle(request: KitEngineRequest): Promise<{ value: unknown; transfer?: Transferable[] }> {
  switch (request.method) {
    case 'open': {
      const sdk = await loadKitModule(request.manifest)
      lendFiles(request.lent)
      doc?.free()
      docName = request.name
      doc = openKitModuleDocument(sdk, request.manifest, request.name, new Uint8Array(request.bytes), request.kdmState ? { snapshot: new Uint8Array(request.kdmState.snapshot), blobs: new Uint8Array(request.kdmState.blobs) } : null)
      return { value: info(doc) }
    }
    case 'create': {
      const sdk = await loadKitModule(request.manifest)
      lendFiles(request.lent)
      doc?.free()
      docName = request.name
      doc = createKitModuleDocument(sdk, request.manifest, request.name, request.width, request.height, request.creation)
      return { value: info(doc) }
    }
    case 'execute': {
      const result = opened().execute(request.command, JSON.stringify(request.params))
      return { value: { result, info: info(opened()) } }
    }
    case 'render': {
      const rgba = opened().render(request.x, request.y, request.scale, request.width, request.height)
      return { value: rgba.buffer, transfer: [rgba.buffer] }
    }
    case 'renderArea': {
      const rgba = opened().renderArea(request.x0, request.y0, request.x1, request.y1, request.width, request.height)
      return { value: rgba.buffer, transfer: [rgba.buffer] }
    }
    case 'commands':
      return { value: kitModuleCommands(opened().commands()) }
    case 'disabledCommands': {
      const open = opened()
      // Kits before disabledCommands answer from the full list.
      if (typeof open.disabledCommands !== 'function') return { value: kitModuleCommands(open.commands()).filter((command) => !command.enabled).map((command) => command.id) }
      return { value: JSON.parse(open.disabledCommands()) as string[] }
    }
    case 'save': {
      const bytes = opened().save(docName)
      return { value: bytes.buffer, transfer: [bytes.buffer] }
    }
    case 'invoke': {
      const open = opened() as unknown as Record<string, unknown>
      const method = open[request.name]
      if (CONTRACT.has(request.name) || request.name.startsWith('_') || typeof method !== 'function') {
        throw new Error(`the kit module has no method ${request.name}`)
      }
      const value = (method as (...args: unknown[]) => unknown).apply(open, request.args)
      return ArrayBuffer.isView(value) ? { value, transfer: [value.buffer] } : { value }
    }
    case 'tool': {
      const open = opened()
      const method = (open as unknown as Record<string, unknown>)[request.name]
      if (!TOOL_METHODS.has(request.name) || typeof method !== 'function') throw new Error(`the kit module has no engine tools (${request.name})`)
      const before = open.revision
      const answer = (method as (...args: unknown[]) => string).apply(open, request.args)
      const value = request.name === 'tool' ? answer : JSON.parse(answer)
      return { value: { value, info: request.settled || open.revision !== before ? info(open) : null } }
    }
    case 'markSaved':
      opened().markSaved()
      return { value: info(opened()) }
  }
}

let queue = Promise.resolve()

self.onmessage = (event: MessageEvent<{ id: number; request: KitEngineRequest }>) => {
  const { id, request } = event.data
  queue = queue.then(async () => {
    try {
      const { value, transfer = [] } = await handle(request)
      self.postMessage({ id, ok: true, value } satisfies KitEngineResponse, transfer)
    } catch (error) {
      self.postMessage({ id, ok: false, error: error instanceof Error ? error.message : String(error) } satisfies KitEngineResponse)
    }
  })
}
