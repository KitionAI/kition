/**
 * A stand-in for the Tauri desktop shell in Playwright. It mocks Tauri's IPC
 * internals in the page, so the real `tauriBridge.ts` shim installs
 * `window.kitionDesktop`, and answers each native command from Node against a
 * temporary workspace folder. Dialogs, the clipboard, and notifications are
 * recorded instead of touching the host machine.
 */
import { createHash, randomUUID } from 'node:crypto'
import fs from 'node:fs/promises'
import os from 'node:os'
import path from 'node:path'
import type { Page } from '@playwright/test'

type Args = Record<string, unknown> & { request?: Record<string, unknown> | null }
type Handler = (args: Args) => unknown | Promise<unknown>

export type DesktopHostOptions = {
  /** Workspace folder; a temporary one is created when omitted. */
  root?: string
  platform?: 'darwin' | 'win32' | 'linux'
  backendOrigin?: string
  /**
   * The launch's API token the shell's bootstrap script hands the renderer (as
   * src-tauri/src/window.rs does); the renderer then sends it to the runtime and signs file URLs
   * with it (src/services/runtimeAuth.ts). Off unless a spec sets it.
   */
  apiToken?: string
  secureValues?: Record<string, string>
  /** Replaces the built-in answer for a command. */
  overrides?: Record<string, Handler>
  /**
   * Starts with no workspace open, at the workspace launcher: with the workspace folder in the
   * recent list (`recent: true`) or with an empty list, as on a first launch.
   */
  launcher?: { recent: boolean }
  /** The home folder; a temporary one inside the host's data folder when omitted. */
  home?: string
}

export type DesktopHost = {
  root: string
  dataDir: string
  /** The home folder `add_sample_workspace` makes `Kition Samples` in. */
  home: string
  /** Answers the next folder dialog (`choose_directory`) with this path, or cancels with `null`. */
  directoryPath: string | null
  calls: Array<{ command: string; args: Args }>
  clipboard: { html: string; text: string; imageSource: string; image: { mime_type: string; base64_content: string } | null }
  /** Answers the next save dialog with this path, or cancels with `null`. */
  saveDialogPath: string | null
  /** The PDFs printed with the system's print panel (`print_pdf`, macOS), and what the panel answers next. */
  prints: Array<{ bytes: Buffer; title: string }>
  printAnswer: boolean
  /** Files returned by the import file picker. */
  importPaths: string[]
  secureValues: Map<string, string>
  /** What `document_store_status` answers: whether this window writes the document store (its lock). */
  storeStatus: { writable: boolean; holder: { host: string; pid: number; started: number; heartbeat: number; sameHost: boolean } | null }
  emit: (event: string, payload: unknown) => Promise<void>
  dispose: () => Promise<void>
}

const editable = /\.(md|markdown)$/i
const textual = /\.(md|markdown|txt|csv|tsv|json|html|htm)$/i
const supported = /\.(md|markdown|ktable|kboard|txt|csv|tsv|json|html|htm|pdf|docx|xlsx|xls|pptx|ppt|png|jpe?g|gif|webp|svg|psd|psb|kphoto|kfilm|kvector|kmotion|klayout|dxf|kscene|kdesign|kslide|mp4|mov|webm|mp3|wav|m4a)$/i

function formatOf(file: string) {
  const extension = path.extname(file).toLowerCase()
  const formats: Record<string, string> = {
    '.ktable': 'table', '.kboard': 'board', '.md': 'markdown', '.markdown': 'markdown',
    '.docx': 'docx', '.xlsx': 'xlsx', '.xls': 'xlsx', '.pptx': 'pptx', '.ppt': 'pptx', '.pdf': 'pdf',
    '.csv': 'csv', '.tsv': 'csv', '.json': 'json', '.txt': 'text', '.html': 'html', '.htm': 'html',
    '.png': 'image', '.jpg': 'image', '.jpeg': 'image', '.gif': 'image', '.webp': 'image', '.svg': 'image',
    '.psd': 'photo', '.psb': 'photo', '.kphoto': 'photo', '.kfilm': 'film', '.kvector': 'vector', '.kmotion': 'motion', '.klayout': 'layout', '.dxf': 'cad', '.kscene': 'scene', '.kdesign': 'design', '.kslide': 'slide',
    '.mp4': 'video', '.mov': 'video', '.webm': 'video', '.mp3': 'audio', '.wav': 'audio', '.m4a': 'audio',
  }
  return formats[extension] || 'binary'
}

function normalize(raw: unknown, allowRoot = false) {
  const value = String(raw ?? '').replace(/\\/g, '/').trim()
  if (!value) {
    if (allowRoot) return ''
    throw new Error('document path is required')
  }
  if (value.includes('\0') || path.isAbsolute(value)) throw new Error('invalid document path')
  const normalized = path.posix.normalize(value).replace(/\/$/, '')
  if (normalized === '.' && allowRoot) return ''
  if (normalized === '.' || normalized === '..' || normalized.startsWith('../')) throw new Error('invalid document path')
  return normalized
}

function sanitize(value: string, fallback: string) {
  const cleaned = value.trim().replace(/[<>:"/\\|?*\u0000-\u001f]/g, '-').replace(/\s+/g, ' ').replace(/^\.+/, '').slice(0, 80).trim()
  return cleaned || fallback
}

async function exists(target: string) {
  try {
    await fs.lstat(target)
    return true
  } catch {
    return false
  }
}

const join = (folder: string, name: string) => (folder ? `${folder}/${name}` : name)

export async function installDesktopHost(page: Page, options: DesktopHostOptions = {}): Promise<DesktopHost> {
  const dataDir = await fs.mkdtemp(path.join(os.tmpdir(), 'kition-desktop-host-'))
  const root = options.root || path.join(dataDir, 'workspace')
  await fs.mkdir(root, { recursive: true })
  const platform = options.platform || (process.platform === 'win32' ? 'win32' : process.platform === 'darwin' ? 'darwin' : 'linux')
  const backendOrigin = options.backendOrigin || 'http://127.0.0.1:18101'
  const vaults: Array<{ path: string; name: string; added_at: string; last_opened_at: string }> = [
    { path: root, name: path.basename(root), added_at: new Date().toISOString(), last_opened_at: new Date().toISOString() },
  ]
  if (options.launcher && !options.launcher.recent) vaults.length = 0
  let activeRoot = options.launcher ? '' : root
  let desktopState: { state: Record<string, unknown> | null; revision: number } = { state: null, revision: 0 }
  const home = options.home || path.join(dataDir, 'home')
  await fs.mkdir(home, { recursive: true })

  const host: DesktopHost = {
    root,
    dataDir,
    home,
    directoryPath: null,
    calls: [],
    clipboard: { html: '', text: '', imageSource: '', image: null },
    saveDialogPath: null,
    prints: [],
    printAnswer: true,
    importPaths: [],
    secureValues: new Map(Object.entries(options.secureValues || {})),
    storeStatus: { writable: true, holder: null },
    emit: async (event, payload) => {
      await page.evaluate(([name, value]) => {
        (window as unknown as { __kitionDesktopEmit?: (event: string, payload: unknown) => void })
          .__kitionDesktopEmit?.(name as string, value)
      }, [event, payload] as const)
    },
    dispose: async () => {
      // Stop the renderer first so first-run seeding cannot write during removal.
      await page.close().catch(() => {})
      await fs.rm(dataDir, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 })
    },
  }

  function rememberVault(vaultPath: string, name: string) {
    const known = vaults.find((item) => item.path === vaultPath)
    if (known) {
      if (name) known.name = name
      return known
    }
    const vault = { path: vaultPath, name: name || path.basename(vaultPath), added_at: new Date().toISOString(), last_opened_at: '' }
    vaults.push(vault)
    return vault
  }

  const resolve = (raw: unknown, allowRoot = false) => {
    const relative = normalize(raw, allowRoot)
    return { relative, absolute: relative ? path.join(activeRoot, ...relative.split('/')) : activeRoot }
  }

  async function tree(parent = ''): Promise<unknown[]> {
    const { relative, absolute } = resolve(parent, true)
    const entries = await fs.readdir(absolute, { withFileTypes: true })
    const folders: Array<[string, unknown]> = []
    const files: Array<[string, unknown]> = []
    for (const entry of entries) {
      if (entry.name.startsWith('.') || entry.isSymbolicLink()) continue
      const child = join(relative, entry.name)
      const stats = await fs.stat(path.join(absolute, entry.name))
      if (entry.isDirectory()) {
        folders.push([entry.name, { type: 'folder', path: child, name: entry.name, updated_at: stats.mtime.toISOString(), children: await tree(child) }])
      } else if (entry.isFile() && supported.test(entry.name)) {
        files.push([entry.name, { type: 'file', path: child, name: entry.name, format: formatOf(child), size: stats.size, updated_at: stats.mtime.toISOString() }])
      }
    }
    const byName = (left: [string, unknown], right: [string, unknown]) => left[0].localeCompare(right[0], 'en-US')
    return [...folders.sort(byName), ...files.sort(byName)].map(([, item]) => item)
  }

  // With no workspace open (the launcher) there is nothing to list.
  const list = async () => ({ root_path: activeRoot, items: activeRoot ? await tree() : [] })

  async function documentResponse(relative: string, absolute: string) {
    const stats = await fs.stat(absolute)
    return {
      path: relative,
      name: path.basename(relative),
      content: textual.test(relative) ? await fs.readFile(absolute, 'utf8') : '',
      format: formatOf(relative),
      updated_at: stats.mtime.toISOString(),
      size: stats.size,
      mtime_ms: stats.mtimeMs,
    }
  }

  function checkRoot(request: Record<string, unknown>) {
    if (request.expected_root && request.expected_root !== activeRoot) throw new Error('LAYOUT_WORKSPACE_CHANGED')
  }

  async function uniqueName(folder: string, requested: string, siblingFolder: boolean) {
    const extension = path.extname(requested)
    const stem = path.basename(requested, extension)
    let candidate = requested
    for (let index = 2; ; index += 1) {
      const candidateStem = path.basename(candidate, extension)
      const taken = await exists(path.join(folder, candidate)) || (siblingFolder && await exists(path.join(folder, candidateStem)))
      if (!taken) return candidate
      candidate = `${stem} ${index}${extension}`
    }
  }

  // The document KDM state store under `.kition/data/`, laid out like the desktop shell's.
  const fileIdPattern = /^[A-Za-z0-9][A-Za-z0-9:_-]{0,127}$/
  const sha256 = (bytes: Buffer) => createHash('sha256').update(bytes).digest('hex')
  const storeDir = () => path.join(activeRoot, '.kition', 'data')
  const indexFile = () => path.join(storeDir(), 'index.json')
  const isIndexPath = (value: string) => {
    try {
      return normalize(value) === value
    } catch {
      return false
    }
  }
  function entryDir(fileId: unknown) {
    if (typeof fileId !== 'string' || !fileIdPattern.test(fileId)) throw new Error('invalid document id')
    return path.join(storeDir(), fileId.replace(/:/g, '%3A'))
  }
  async function readIfPresent(file: string) {
    return fs.readFile(file).catch((error: NodeJS.ErrnoException) => {
      if (error.code === 'ENOENT') return null
      throw error
    })
  }
  async function ensureStore() {
    await fs.mkdir(storeDir(), { recursive: true })
    const gitignore = path.join(storeDir(), '.gitignore')
    if (!await exists(gitignore)) await fs.writeFile(gitignore, '*\n!.gitignore\n')
  }
  type BlobRecord = { hashes?: string[]; bundle?: string }
  type StoredCheckpoint = { id: string; time: number; origin: string; author?: string; label?: string; description?: string; version: string; state: string; size: number; blobs?: BlobRecord }
  /** A kit's blob bundle, `(hex SHA-256, u64 LE length, bytes) * N`, kept as one file per blob. */
  async function storeBlobs(dir: string, bundle: Buffer): Promise<BlobRecord> {
    const blobs: Array<[string, Buffer]> = []
    let at = 0
    let whole = false
    while (at < bundle.length) {
      const hash = bundle.subarray(at, at + 64).toString('latin1')
      if (at + 72 > bundle.length) { whole = true; break }
      const size = Number(bundle.readBigUInt64LE(at + 64))
      const data = bundle.subarray(at + 72, at + 72 + size)
      if (data.length !== size || sha256(data) !== hash) { whole = true; break }
      blobs.push([hash, data])
      at += 72 + size
    }
    await fs.mkdir(path.join(dir, 'blobs'), { recursive: true })
    if (whole) {
      await fs.writeFile(path.join(dir, 'blobs', sha256(bundle)), bundle)
      return { bundle: sha256(bundle) }
    }
    for (const [hash, data] of blobs) await fs.writeFile(path.join(dir, 'blobs', hash), data)
    return { hashes: blobs.map(([hash]) => hash) }
  }
  async function readBlobs(dir: string, record: BlobRecord): Promise<Buffer | null> {
    const read = async (hash: string) => {
      const data = await readIfPresent(path.join(dir, 'blobs', hash))
      return data && sha256(data) === hash ? data : null
    }
    if (record.bundle) return read(record.bundle)
    const parts: Buffer[] = []
    for (const hash of record.hashes ?? []) {
      const data = await read(hash)
      if (!data) return null
      const size = Buffer.alloc(8)
      size.writeBigUInt64LE(BigInt(data.length))
      parts.push(Buffer.from(hash, 'latin1'), size, data)
    }
    return Buffer.concat(parts)
  }
  async function readHistory(dir: string): Promise<StoredCheckpoint[]> {
    const bytes = await readIfPresent(path.join(dir, 'history.json'))
    try {
      const stored = bytes ? JSON.parse(bytes.toString('utf8')) : null
      return stored?.format === 2 ? (stored.checkpoints ?? []) : []
    } catch {
      return []
    }
  }
  /** Records a checkpoint keeping `snapshot` (as `states/<sha256>`), at the version the write named, compared as given. */
  async function recordCheckpoint(dir: string, input: Record<string, unknown>, state: { snapshot: Buffer; version: string; blobs?: BlobRecord }) {
    const history = await readHistory(dir)
    const last = history[history.length - 1]
    const label = typeof input.label === 'string' && input.label ? input.label : undefined
    const description = typeof input.description === 'string' && input.description ? input.description : undefined
    if (last && last.version === state.version) {
      if (!label) return last
      // A label at the newest checkpoint's version names that one, and it takes the requester's origin.
      Object.assign(last, { label, origin: String(input.origin) })
      if (description) last.description = description
      else delete last.description
      await writeHistory(dir, history)
      return last
    }
    const hash = sha256(state.snapshot)
    await fs.mkdir(path.join(dir, 'states'), { recursive: true })
    await fs.writeFile(path.join(dir, 'states', hash), state.snapshot)
    const checkpoint: StoredCheckpoint = {
      id: randomUUID(), time: typeof input.time === 'number' ? input.time : Date.now(), origin: String(input.origin),
      ...(typeof input.author === 'string' ? { author: input.author } : {}), ...(label ? { label } : {}), ...(description ? { description } : {}),
      version: state.version, state: hash, size: state.snapshot.length, ...(state.blobs ? { blobs: state.blobs } : {}),
    }
    history.push(checkpoint)
    await writeHistory(dir, history)
    return checkpoint
  }
  async function writeHistory(dir: string, history: StoredCheckpoint[]) {
    await fs.mkdir(dir, { recursive: true })
    await fs.writeFile(path.join(dir, 'history.json'), `${JSON.stringify({ format: 2, checkpoints: history.slice(-200) }, null, 2)}\n`)
  }
  /** A checkpoint as a kit sees it (docstore/checkpoints.rs): without the store's own fields. */
  const kitCheckpoint = ({ blobs: _blobs, state: _state, size: _size, ...checkpoint }: StoredCheckpoint) => checkpoint
  /** The kit's own checkpoint `id` of `dir`, as update and delete need it. */
  async function ownCheckpoint(dir: string, id: unknown) {
    const history = await readHistory(dir)
    const found = history.find((checkpoint) => checkpoint.id === id)
    if (!found) throw new Error('DOCUMENT_CHECKPOINT_NOT_FOUND')
    if (found.origin !== 'kit') throw new Error('DOCUMENT_CHECKPOINT_READ_ONLY')
    return { history, found }
  }
  const viewStateFile = (fileId: unknown) => {
    if (typeof fileId !== 'string' || !fileIdPattern.test(fileId)) throw new Error('invalid document id')
    return path.join(dataDir, 'view-state', sha256(Buffer.from(activeRoot)).slice(0, 32), `${fileId.replace(/:/g, '%3A')}.bin`)
  }
  async function readIndex() {
    const bytes = await readIfPresent(indexFile())
    if (!bytes) return { entries: {}, version: null }
    let stored: { entries?: Record<string, unknown> } = {}
    try {
      stored = JSON.parse(bytes.toString('utf8'))
    } catch {
      stored = {}
    }
    const entries = Object.fromEntries(Object.entries(stored.entries || {})
      .filter(([file, fileId]) => isIndexPath(file) && typeof fileId === 'string' && fileIdPattern.test(fileId)))
    return { entries, version: sha256(bytes) }
  }

  async function saveTo(defaultName: string, write: (target: string) => Promise<void>) {
    const target = host.saveDialogPath === null ? '' : host.saveDialogPath || path.join(dataDir, 'exports', defaultName)
    if (!target) return ''
    await fs.mkdir(path.dirname(target), { recursive: true })
    await write(target)
    return target
  }

  const appSession = { id: `${Date.now()}-e2e`, startedAt: Date.now() }
  /** The uploads being received, in pieces, by token; a request takes one once. */
  const uploads = new Map<string, Buffer[]>()
  const takeUpload = (token: unknown) => {
    if (typeof token !== 'string') return null
    const pieces = uploads.get(token)
    if (!pieces) throw new Error('no such upload')
    uploads.delete(token)
    return Buffer.concat(pieces)
  }

  const handlers: Record<string, Handler> = {
    local_display_name: () => 'River Lee',
    set_save_as_enabled: () => null,
    set_menu_labels: () => null,
    desktop_info: () => ({
      is_desktop: true,
      platform,
      backend_base_url: `${backendOrigin}/api`,
      data_dir: dataDir,
      cache_dir: path.join(dataDir, 'cache'),
      logs_dir: path.join(dataDir, 'logs'),
      uploads_dir: path.join(dataDir, 'uploads'),
      exports_dir: path.join(dataDir, 'exports'),
      workspace_dir: activeRoot,
      app_version: '0.0.0-e2e',
      supports_secure_storage: true,
    }),
    backend_status: () => ({ base_url: backendOrigin, health_url: '', running: true, launch_mode: 'skip_api', last_error: '', logs: '' }),
    retry_backend_start: () => handlers.backend_status({}),
    open_external_url: () => null,
    show_notification: () => null,
    window_action: () => null,
    open_runtime_path: () => null,
    bootstrap_initialize: () => ({ installation_id: 'ins_e2e', status: { official_build: false, build_channel: 'community', available: false, state: 'unavailable', installation_id: 'ins_e2e' } }),
    bootstrap_create_attestation: () => ({ status: { official_build: false, build_channel: 'community', available: false, state: 'unavailable', installation_id: 'ins_e2e' } }),
    bootstrap_status: () => ({ official_build: false, build_channel: 'community', available: false, state: 'unavailable', installation_id: 'ins_e2e' }),
    // The install-level usage state, a compare-and-swap on its revision as the shell does (src-tauri/src/desktop_state.rs).
    read_desktop_state: () => structuredClone(desktopState),
    update_desktop_state: ({ request }) => {
      const state = request?.state
      if (!state || typeof state !== 'object' || Array.isArray(state)) throw new Error('the desktop state must be a JSON object')
      if (typeof request?.expected_revision !== 'number') throw new Error('a desktop state change names the revision it changed')
      if (request.expected_revision !== desktopState.revision) return { written: false, ...structuredClone(desktopState) }
      desktopState = { state: structuredClone(state as Record<string, unknown>), revision: desktopState.revision + 1 }
      return { written: true, ...structuredClone(desktopState) }
    },
    submit_feedback: () => ({ ticket_id: 'TICKET-E2E', accepted_at: new Date().toISOString() }),
    save_binary_file: ({ request }) => saveTo(String(request?.default_filename || 'export.bin'), (target) => fs.writeFile(target, Buffer.from(String(request?.base64_content || ''), 'base64'))),
    save_pdf_file: ({ request }) => saveTo(String(request?.default_filename || 'document.pdf'), (target) => fs.writeFile(target, `%PDF-1.7\n% e2e export\n${String(request?.html || '').length}\n`)),
    copy_image: ({ request }) => {
      const source = String(request?.url || '').trim()
      if (!source) throw new Error('image URL is required')
      host.clipboard = { html: '', text: '', imageSource: source, image: null }
      return true
    },
    // Raw bytes, as `invoke` sends a Uint8Array; the title in a header.
    print_pdf: ({ bytes, headers }) => {
      host.prints.push({ bytes: Buffer.from(bytes as number[]), title: decodeURIComponent(String((headers as Record<string, string> | undefined)?.['kition-print-title'] ?? '')) })
      return host.printAnswer
    },
    list_workspace_documents: () => list(),
    read_workspace_image: async ({ request }) => {
      if (request?.expected_root !== activeRoot) throw new Error('LAYOUT_WORKSPACE_CHANGED')
      const { absolute, relative } = resolve(request?.path)
      const mime = ({ '.png': 'image/png', '.jpg': 'image/jpeg', '.jpeg': 'image/jpeg', '.webp': 'image/webp', '.gif': 'image/gif' } as Record<string, string>)[path.extname(relative).toLowerCase()]
      if (!mime) throw new Error('Unsupported image format')
      return { mime_type: mime, base64_content: (await fs.readFile(absolute)).toString('base64') }
    },
    read_workspace_document: async ({ request }) => {
      checkRoot(request || {})
      const { relative, absolute } = resolve(request?.path)
      if (!textual.test(relative)) throw new Error('this workspace file is not text-editable')
      return documentResponse(relative, absolute)
    },
    stat_workspace_document: async ({ request }) => {
      try {
        const stats = await fs.stat(resolve(request?.path).absolute)
        return { mtime_ms: stats.mtimeMs, size: stats.size }
      } catch {
        return null
      }
    },
    write_workspace_document: async ({ request }) => {
      checkRoot(request || {})
      const { relative, absolute } = resolve(request?.path)
      if (!editable.test(relative)) throw new Error('only editable workspace documents can be saved as text')
      if (request && 'expected_content' in request && typeof request.expected_content === 'string') {
        const current = await fs.readFile(absolute, 'utf8').catch(() => null)
        if (current !== request.expected_content) throw new Error('LAYOUT_SAVE_CONFLICT')
      }
      await fs.mkdir(path.dirname(absolute), { recursive: true })
      await fs.writeFile(absolute, String(request?.content ?? ''))
      return documentResponse(relative, absolute)
    },
    // The store's format 3 (src-tauri/src/workspace/docstore): the last written snapshot as `state.bin`, blobs as
    // `blobs/<sha256>`, `history.json` with each checkpoint's snapshot in `states/<sha256>`, and a manifest in
    // `meta.json` naming them. A folder of another layout reads as none and is replaced by the next write.
    read_document_store: async ({ request }) => {
      checkRoot(request || {})
      const dir = entryDir(request?.file_id)
      const [metaBytes, snapshot] = await Promise.all(['meta.json', 'state.bin'].map((name) => readIfPresent(path.join(dir, name))))
      if (!metaBytes || !snapshot) return null
      try {
        const stored = JSON.parse(metaBytes.toString('utf8'))
        if (stored?.format !== 3 || stored?.state?.sha256 !== sha256(snapshot) || stored?.meta?.fileId !== request?.file_id) return null
        const blobs = stored.blobs ? await readBlobs(dir, stored.blobs) : undefined
        if (blobs === null) return null
        const comments = await readIfPresent(path.join(dir, 'comments.json'))
        return { meta: stored.meta, snapshot_base64: snapshot.toString('base64'), version: stored.version, ...(blobs ? { blobs_base64: blobs.toString('base64') } : {}), ...(comments ? { comments_json: comments.toString('utf8') } : {}) }
      } catch {
        return null
      }
    },
    write_document_store: async ({ request }) => {
      checkRoot(request || {})
      const dir = entryDir(request?.file_id)
      const meta = request?.meta as { fileId?: unknown } | undefined
      if (!meta || meta.fileId !== request?.file_id) throw new Error('document store meta names another document')
      if (typeof request?.version !== 'string') throw new Error('a document store write names the version its snapshot holds')
      const snapshot = takeUpload(request?.snapshot_upload) ?? (typeof request?.snapshot_base64 === 'string' ? Buffer.from(request.snapshot_base64, 'base64') : null)
      if (!snapshot) throw new Error('a document store write carries a snapshot')
      const metaFile = path.join(dir, 'meta.json')
      const current = await readIfPresent(metaFile).then((bytes) => (bytes ? JSON.parse(bytes.toString('utf8')) : null)).catch(() => 'damaged')
      if (current && current.format !== 3) await fs.rm(dir, { recursive: true, force: true })
      await ensureStore()
      await fs.mkdir(dir, { recursive: true })
      const bundle = takeUpload(request?.blobs_upload) ?? (typeof request?.blobs_base64 === 'string' ? Buffer.from(request.blobs_base64, 'base64') : null)
      const blobs = bundle ? await storeBlobs(dir, bundle) : undefined
      await fs.writeFile(path.join(dir, 'state.bin'), snapshot)
      const next = { format: 3, meta, state: { sha256: sha256(snapshot), size: snapshot.length }, version: request.version, ...(blobs ? { blobs } : {}) }
      await fs.writeFile(metaFile, `${JSON.stringify(next, null, 2)}\n`)
      // The comments part (`comments.json`): a string writes it, null deletes it, none keeps the stored one.
      if (typeof request.comments_json === 'string') await fs.writeFile(path.join(dir, 'comments.json'), request.comments_json)
      else if (request.comments_json === null) await fs.rm(path.join(dir, 'comments.json'), { force: true })
      const written: Record<string, unknown> = { version: request.version }
      if (request.checkpoint) written.checkpoint = kitCheckpoint(await recordCheckpoint(dir, request.checkpoint as Record<string, unknown>, { snapshot, version: request.version, blobs }))
      return written
    },
    // The comments part alone (docstore `read_comments_request`): `{ comments_json }`, null when none is stored.
    read_document_comments: async ({ request }) => {
      checkRoot(request || {})
      const bytes = await readIfPresent(path.join(entryDir(request?.file_id), 'comments.json'))
      return { comments_json: bytes ? bytes.toString('utf8') : null }
    },
    read_document_history: async ({ request }) => {
      checkRoot(request || {})
      const history = await readHistory(entryDir(request?.file_id))
      return { checkpoints: history.map(kitCheckpoint).reverse() }
    },
    // Kits' checkpoints and view state (src-tauri/src/workspace/docstore/checkpoints.rs, viewstate.rs).
    list_kit_checkpoints: async ({ request }) => {
      checkRoot(request || {})
      const newest = (await readHistory(entryDir(request?.file_id))).reverse()
      let start = 0
      if (typeof request?.before === 'string' && request.before) {
        start = newest.findIndex((checkpoint) => checkpoint.id === request.before) + 1
        if (!start) throw new Error('DOCUMENT_CHECKPOINT_NOT_FOUND')
      }
      const matching = newest.slice(start).filter((checkpoint) => !request?.labelled || checkpoint.label)
      const limit = Math.min(typeof request?.limit === 'number' && request.limit > 0 ? request.limit : 200, 200)
      return { checkpoints: matching.slice(0, limit).map(kitCheckpoint), more: matching.length > limit }
    },
    find_kit_checkpoint: async ({ request }) => {
      checkRoot(request || {})
      const found = (await readHistory(entryDir(request?.file_id))).find((checkpoint) => checkpoint.id === request?.id)
      return found ? kitCheckpoint(found) : null
    },
    update_kit_checkpoint: async ({ request }) => {
      checkRoot(request || {})
      const dir = entryDir(request?.file_id)
      const { history, found } = await ownCheckpoint(dir, request?.id)
      for (const key of ['label', 'description'] as const) {
        const value = request?.[key]
        if (typeof value !== 'string') continue
        if (value) found[key] = value
        else delete found[key]
      }
      await writeHistory(dir, history)
      return { checkpoint: kitCheckpoint(found) }
    },
    delete_kit_checkpoint: async ({ request }) => {
      checkRoot(request || {})
      const dir = entryDir(request?.file_id)
      const { history, found } = await ownCheckpoint(dir, request?.id)
      await writeHistory(dir, history.filter((checkpoint) => checkpoint !== found))
      return null
    },
    read_kit_checkpoint: async ({ request }) => {
      checkRoot(request || {})
      const dir = entryDir(request?.file_id)
      const found = (await readHistory(dir)).find((checkpoint) => checkpoint.id === request?.id)
      if (!found) throw new Error('DOCUMENT_CHECKPOINT_NOT_FOUND')
      const snapshot = await readIfPresent(path.join(dir, 'states', found.state))
      const blobs = found.blobs ? await readBlobs(dir, found.blobs) : Buffer.alloc(0)
      if (!snapshot || sha256(snapshot) !== found.state || !blobs) throw new Error(`the store lost checkpoint ${found.id}'s state`)
      return { checkpoint: kitCheckpoint(found), snapshot_base64: snapshot.toString('base64'), blobs_base64: blobs.toString('base64') }
    },
    read_view_state: async ({ request }) => {
      const bytes = await readIfPresent(viewStateFile(request?.file_id))
      if (!bytes || bytes.length < 8) return { state: null }
      const length = Number(bytes.readBigUInt64LE(0))
      try {
        const state = JSON.parse(bytes.subarray(8, 8 + length).toString('utf8'))
        const rest = bytes.subarray(8 + length)
        return { state, ...(rest.length ? { bytes_base64: rest.toString('base64') } : {}) }
      } catch {
        return { state: null }
      }
    },
    write_view_state: async ({ request }) => {
      const file = viewStateFile(request?.file_id)
      if (request?.state === null) {
        await fs.rm(file, { force: true })
        return null
      }
      const json = Buffer.from(JSON.stringify(request?.state))
      const extra = typeof request?.bytes_base64 === 'string' ? Buffer.from(request.bytes_base64, 'base64') : Buffer.alloc(0)
      if (json.length > 256 * 1024 || extra.length > 16 * 1024 * 1024) throw new Error('VIEW_STATE_TOO_LARGE')
      const length = Buffer.alloc(8)
      length.writeBigUInt64LE(BigInt(json.length))
      await fs.mkdir(path.dirname(file), { recursive: true })
      await fs.writeFile(file, Buffer.concat([length, json, extra]))
      return null
    },
    document_store_status: async () => host.storeStatus,
    delete_document_store: async ({ request }) => {
      checkRoot(request || {})
      await fs.rm(entryDir(request?.file_id), { recursive: true, force: true })
      return null
    },
    read_document_index: async ({ request }) => {
      checkRoot(request || {})
      return readIndex()
    },
    write_document_index: async ({ request }) => {
      checkRoot(request || {})
      const entries = (request?.entries || {}) as Record<string, unknown>
      for (const [file, fileId] of Object.entries(entries)) {
        if (!isIndexPath(file)) throw new Error('invalid document path in the document index')
        if (typeof fileId !== 'string' || !fileIdPattern.test(fileId)) throw new Error('invalid document id')
      }
      if ((await readIndex()).version !== (request?.expected_version ?? null)) throw new Error('DOCUMENT_INDEX_CONFLICT')
      const bytes = Buffer.from(`${JSON.stringify({ format: 1, entries }, null, 2)}\n`)
      await ensureStore()
      await fs.writeFile(indexFile(), bytes)
      return { version: sha256(bytes) }
    },
    create_workspace_document: async ({ request }) => {
      const folder = normalize(request?.folder, true)
      const folderPath = resolve(folder, true).absolute
      await fs.mkdir(folderPath, { recursive: true })
      const base = sanitize(String(request?.title || ''), 'Untitled note').replace(/\.md$/i, '')
      const name = await uniqueName(folderPath, `${base}.md`, true)
      const absolute = path.join(folderPath, name)
      await fs.writeFile(absolute, '')
      return documentResponse(join(folder, name), absolute)
    },
    create_workspace_folder: async ({ request }) => {
      const parent = normalize(request?.parent_folder, true)
      const parentPath = resolve(parent, true).absolute
      await fs.mkdir(parentPath, { recursive: true })
      const name = await uniqueName(parentPath, sanitize(String(request?.name || ''), 'Untitled folder'), false)
      await fs.mkdir(path.join(parentPath, name), { recursive: true })
      return { ...(await list()), created_path: join(parent, name) }
    },
    move_workspace_document: async ({ request }) => {
      const source = resolve(request?.path)
      const sourceParent = path.posix.dirname(source.relative) === '.' ? '' : path.posix.dirname(source.relative)
      const targetFolder = request && 'target_folder' in request ? normalize(request.target_folder, true) : sourceParent
      const requested = String(request?.target_name || '').trim() || path.basename(source.relative)
      if (targetFolder === sourceParent && requested === path.basename(source.relative)) return documentResponse(source.relative, source.absolute)
      const targetFolderPath = resolve(targetFolder, true).absolute
      await fs.mkdir(targetFolderPath, { recursive: true })
      const name = await uniqueName(targetFolderPath, requested, true)
      const target = path.join(targetFolderPath, name)
      await fs.rename(source.absolute, target)
      const sourceChild = path.join(path.dirname(source.absolute), path.basename(source.relative, path.extname(source.relative)))
      const targetChild = path.join(targetFolderPath, path.basename(name, path.extname(name)))
      if (sourceChild !== targetChild && await exists(sourceChild)) await fs.rename(sourceChild, targetChild)
      return documentResponse(join(targetFolder, name), target)
    },
    move_workspace_folder: async ({ request }) => {
      const source = resolve(request?.path, true)
      if (!source.relative) throw new Error('root folder cannot be moved')
      const sourceParent = path.posix.dirname(source.relative) === '.' ? '' : path.posix.dirname(source.relative)
      const targetFolder = request && 'target_folder' in request ? normalize(request.target_folder, true) : sourceParent
      const requested = String(request?.target_name || '').trim() || path.basename(source.relative)
      const targetRelative = join(targetFolder, requested)
      if (targetRelative === source.relative || targetRelative.startsWith(`${source.relative}/`)) throw new Error('folder cannot be moved into itself')
      const targetFolderPath = resolve(targetFolder, true).absolute
      await fs.mkdir(targetFolderPath, { recursive: true })
      const name = await uniqueName(targetFolderPath, requested, false)
      await fs.rename(source.absolute, path.join(targetFolderPath, name))
      return { ...(await list()), moved_path: join(targetFolder, name) }
    },
    delete_workspace_document: async ({ request }) => {
      const source = resolve(request?.path)
      await fs.rm(source.absolute)
      await fs.rm(path.join(path.dirname(source.absolute), path.basename(source.relative, path.extname(source.relative))), { recursive: true, force: true })
      return list()
    },
    delete_workspace_folder: async ({ request }) => {
      const source = resolve(request?.path)
      await fs.rm(source.absolute, { recursive: true })
      return list()
    },
    take_open_files: () => [],
    open_workspace_file: () => '',
    reveal_workspace_folder: () => '',
    // A kit asks before it opens a file whether it is a Kition package (a copy someone sent) to unpack in place. The
    // workspaces of these specs hold no package, so every file stays as it is; src-tauri's package tests cover unpacking.
    // The workspace's asset store (src-tauri/src/workspace/assets.rs): `.kition/objects/sha256/<2 hex>/<hash>` with a
    // `<hash>.json` record of its type; an object is named by the hash of its bytes and read back only while they match.
    put_asset: async ({ request }) => {
      const bytes = takeUpload(request?.bytes_upload) ?? Buffer.from(String(request?.bytes_base64 ?? '').trim(), 'base64')
      const hash = sha256(bytes)
      if (request?.hash && request.hash !== hash) throw new Error("the asset's bytes do not hash to its name")
      const file = path.join(activeRoot, '.kition', 'objects', 'sha256', hash.slice(0, 2), hash)
      await fs.mkdir(path.dirname(file), { recursive: true })
      await fs.writeFile(file, bytes)
      await fs.writeFile(`${file}.json`, `${JSON.stringify({ mime: String(request?.mime || 'application/octet-stream'), size: bytes.length }, null, 2)}\n`)
      return { hash }
    },
    get_asset: async ({ request }) => {
      const hash = String(request?.hash ?? '')
      if (!/^[0-9a-f]{64}$/.test(hash)) return null
      const file = path.join(activeRoot, '.kition', 'objects', 'sha256', hash.slice(0, 2), hash)
      const bytes = await readIfPresent(file)
      if (!bytes || sha256(bytes) !== hash) return null
      const record = await readIfPresent(`${file}.json`)
      const mime = record ? String(JSON.parse(record.toString('utf8'))?.mime || 'application/octet-stream') : 'application/octet-stream'
      return { bytes_base64: bytes.toString('base64'), mime }
    },
    unpack_workspace_package: ({ request }) => {
      resolve(request?.path)
      return { unpacked: false }
    },
    // Large bytes come beside a request, in raw pieces (src-tauri/src/transfers.rs).
    begin_upload: () => {
      const token = randomUUID()
      uploads.set(token, [])
      return token
    },
    write_upload: ({ bytes, headers }) => {
      const pieces = uploads.get(String((headers as Record<string, string> | undefined)?.['kition-upload'] ?? ''))
      if (!pieces) throw new Error('no such upload')
      pieces.push(Buffer.from(bytes as number[]))
      return null
    },
    forget_upload: ({ token }) => {
      uploads.delete(String(token))
      return null
    },
    import_workspace_file: async ({ request }) => {
      checkRoot(request || {})
      const folder = String(request?.folder || '').trim()
      const raw = String(request?.filename || '').trim()
      const extension = path.extname(raw)
      const requested = `${sanitize(path.basename(raw, extension), `imported-file-${Date.now()}`)}${extension}`
      if (!supported.test(requested)) throw new Error('unsupported workspace file type')
      const folderPath = resolve(folder, true).absolute
      await fs.mkdir(folderPath, { recursive: true })
      const name = await uniqueName(folderPath, requested, false)
      const bytes = request?.source_path
        ? await fs.readFile(String(request.source_path))
        : takeUpload(request?.upload) ?? Buffer.from(String(request?.base64_content || ''), 'base64')
      if (!request?.source_path && !request?.upload && !request?.base64_content) throw new Error('missing source_path, upload or base64_content')
      await fs.writeFile(path.join(folderPath, name), bytes)
      return { ...(await list()), imported_path: join(folder, name) }
    },
    choose_files_to_import: () => ({ canceled: host.importPaths.length === 0, paths: host.importPaths }),
    choose_workspace_folder: () => null,
    set_workspace_folder: async ({ request }) => {
      activeRoot = String(request?.path || '').trim()
      if (!activeRoot) throw new Error('workspace path is required')
      return list()
    },
    list_vaults: () => ({ vaults, active_vault_path: activeRoot }),
    // As the desktop shell (src-tauri/src/workspace/registry.rs): `parent_path` + `name` makes a
    // new workspace folder, refusing a name that is not a folder name and a folder that is not empty.
    add_vault: async ({ request }) => {
      let vaultPath = String(request?.path || '')
      if (!vaultPath) {
        const name = String(request?.name || '').trim()
        if (!name || name === '.' || name === '..' || name.endsWith('.') || /[/\\<>:"|?*\u0000-\u001f]/.test(name)) {
          throw new Error('workspace name is not a valid folder name')
        }
        const parent = String(request?.parent_path || '')
        if (!(await fs.stat(parent)).isDirectory()) throw new Error('the workspace location must be a directory')
        vaultPath = path.join(parent, name)
        if (await exists(vaultPath)) {
          const stats = await fs.lstat(vaultPath)
          if (!stats.isDirectory() || (await fs.readdir(vaultPath)).length > 0) {
            throw new Error('workspace folder already exists and is not empty')
          }
        } else {
          await fs.mkdir(vaultPath)
        }
      }
      return { vault: rememberVault(vaultPath, String(request?.name || '').trim()), registry: { vaults, active_vault_path: activeRoot } }
    },
    add_sample_workspace: async () => {
      const samplePath = path.join(home, 'Kition Samples')
      if (!(await exists(samplePath))) await fs.mkdir(samplePath)
      else if (!(await fs.stat(samplePath)).isDirectory()) throw new Error('workspace folder already exists and is not empty')
      return { vault: rememberVault(samplePath, ''), registry: { vaults, active_vault_path: activeRoot } }
    },
    remove_vault: ({ request }) => {
      const index = vaults.findIndex((item) => item.path === request?.path)
      if (index >= 0) vaults.splice(index, 1)
      return { vaults, active_vault_path: activeRoot }
    },
    rename_vault: ({ request }) => {
      const vault = vaults.find((item) => item.path === request?.path)
      if (!vault) throw new Error('vault not found in registry')
      vault.name = String(request?.name || '').trim() || vault.name
      return { vault, registry: { vaults, active_vault_path: activeRoot } }
    },
    set_active_vault: async ({ request }) => {
      activeRoot = String(request?.path || '').trim()
      return { list: await list(), registry: { vaults, active_vault_path: activeRoot } }
    },
    choose_directory: () => (host.directoryPath === null ? { canceled: true, path: '' } : { canceled: false, path: host.directoryPath }),
    open_workspace_window: () => ({ opened: true }),
    choose_agent_analysis_directory: () => null,
    store_secure_value: ({ key, value }) => {
      host.secureValues.set(String(key), String(value))
      return null
    },
    read_secure_value: ({ key }) => host.secureValues.get(String(key)) ?? '',
    delete_secure_value: ({ key }) => {
      host.secureValues.delete(String(key))
      return null
    },
    updates_get_state: () => ({ phase: 'unsupported', reason: 'dev build' }),
    updates_check: () => ({ phase: 'unsupported', reason: 'dev build' }),
    updates_download: () => null,
    updates_install: () => null,
    updates_set_beta_channel: () => null,
    updates_set_auto_check: () => null,
    instance_set_sharing: () => null,
    proxy_get: () => ({ enabled: false, scheme: 'http', host: '', port: 0, username: '', noProxy: 'localhost, 127.0.0.1, ::1', hasPassword: false }),
    proxy_save: ({ payload }) => ({ state: { ...(payload as object), hasPassword: false }, requiresRestart: false }),
    proxy_test: () => ({ ok: false, message: 'host or port not set' }),
    proxy_restart_backend: () => ({ ok: true }),
    // One run of the app for the host's life: reloads stay in it (src-tauri/src/desktop_state.rs).
    desktop_session: () => appSession,
    ...options.overrides,
  }

  await page.exposeBinding('__kitionDesktopInvoke', async (_source, command: string, args: Args) => {
    host.calls.push({ command, args })
    const handler = handlers[command]
    if (!handler) throw new Error(`command ${command} not found`)
    return handler(args || {})
  })

  await page.addInitScript(({ platform: hostPlatform, backendOrigin: origin, apiToken }) => {
    // The token goes to the main frame only, like Tauri's `initialization_script`.
    if (apiToken && window.top === window) Object.defineProperty(window, '__KITION_API_TOKEN__', { value: apiToken, configurable: true, enumerable: false, writable: false })
    type Callback = (payload: unknown) => void
    const callbacks = new Map<number, Callback>()
    const listeners = new Map<string, number[]>()
    const target = window as unknown as Record<string, unknown>
    target.__KITION_DESKTOP__ = Object.freeze({ shell: 'tauri', backendOrigin: origin, platform: hostPlatform })
    target.__TAURI_EVENT_PLUGIN_INTERNALS__ = {
      unregisterListener: (event: string, id: number) => {
        listeners.set(event, (listeners.get(event) || []).filter((item) => item !== id))
      },
    }
    target.__TAURI_INTERNALS__ = {
      metadata: { currentWindow: { label: 'main' }, currentWebview: { windowLabel: 'main', label: 'main' } },
      transformCallback: (callback: Callback, once = false) => {
        const id = window.crypto.getRandomValues(new Uint32Array(1))[0]
        callbacks.set(id, (payload) => {
          if (once) callbacks.delete(id)
          callback(payload)
        })
        return id
      },
      unregisterCallback: (id: number) => callbacks.delete(id),
      convertFileSrc: (filePath: string) => filePath,
      invoke: async (command: string, args: Record<string, unknown> | Uint8Array = {}, options?: { headers?: Record<string, string> }) => {
        // A raw body (a Uint8Array) reaches the host as numbers, with the call's headers.
        if (args instanceof Uint8Array) args = { bytes: [...args], headers: options?.headers ?? {} }
        if (command === 'plugin:event|listen') {
          const event = String(args.event)
          listeners.set(event, [...(listeners.get(event) || []), Number(args.handler)])
          return args.handler
        }
        if (command === 'plugin:event|unlisten') return null
        if (command.startsWith('plugin:window|')) return null
        const invokeHost = (window as unknown as { __kitionDesktopInvoke: (command: string, args: unknown) => Promise<unknown> }).__kitionDesktopInvoke
        const answer = await invokeHost(command, args)
        // A raw response (Tauri's `ipc::Response`, an ArrayBuffer) crosses the binding as base64.
        const raw = answer && typeof answer === 'object' ? (answer as { rawResponseBase64?: unknown }).rawResponseBase64 : undefined
        if (typeof raw === 'string') return Uint8Array.from(atob(raw), (char) => char.charCodeAt(0)).buffer
        return answer
      },
    }
    target.__kitionDesktopEmit = (event: string, payload: unknown) => {
      for (const id of listeners.get(event) || []) callbacks.get(id)?.({ event, id, payload })
    }
  }, { platform, backendOrigin, apiToken: options.apiToken || '' })

  return host
}

