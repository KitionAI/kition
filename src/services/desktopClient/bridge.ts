/**
 * The desktop bridge as the renderer sees it: the `window.kitionDesktop` surface and every payload type it exchanges.
 */
import type { KitCheckpoint } from '@kition/sdk/protocol'
import type { AgentLocalSource } from '@/types/agentLocalSource'

/**
 * One file Finder or Explorer asked Kition to open: a workspace file by its path, a copy someone sent by
 * the path it was unpacked to in the workspace (`received`; `aside` and `incomplete` as an import answers them), a file outside
 * the workspace by the token its tab reads and saves it through (`external`; the page never sees its path;
 * `earlier` is the design it is the copy of), one there that no Kition opens any more (`retired`, its token), the
 * copy of a design outside that could not be written beside it
 * (`unsaved`, the design's token for `ReadRenewedDocument`; `name` is the copy's), or one that cannot open.
 */
export type DesktopFileOpen = { path: string } | { received: string; aside: string[]; incomplete?: boolean } | { external: string; name: string; version?: string | null; earlier?: string } | { retired: string; name: string } | { unsaved: string; name: string; earlier: string; error: string } | { name: string; error: string }

/**
 * What opens for a workspace file: itself or, with `earlier`, its copy, once made. `versions_left`: the copy came
 * without versions the file has.
 */
export type RenewedDocument = { path: string; earlier: boolean; versions_left: boolean }

/** The stored usage state (`null` before the first write) and the revision a change names. */
export type DesktopStateRead = { state: Record<string, unknown> | null; revision: number }

/** A change's answer: stored (`written`, with the new revision) or lost to another window's change (what is stored now). */
export type DesktopStateUpdate = DesktopStateRead & { written: boolean }

type KitionDesktopBridge = {
  shell?: string
  backendOrigin?: string
  SetSaveAsEnabled?: (enabled: boolean) => Promise<void>
  /** The file of the tab in front, with its extension, for the window's title; `null` without a tab. */
  SetWindowDocument?: (name: string | null) => Promise<void>
  /** Names the menu bar's rows in the renderer's language, by row id (`nativeMenu.ts`; macOS has the menu bar). */
  SetMenuLabels?: (labels: Record<string, string>) => Promise<void>
  /** The Help row chosen while no window was open (macOS), once: the window opened for it. */
  TakeMenuAction?: () => Promise<string | null>
  LocalDisplayName?: () => Promise<string>
  DesktopInfo?: () => Promise<DesktopInfo>
  BackendStatus?: () => Promise<DesktopBackendStatus>
  RetryBackendStart?: () => Promise<DesktopBackendStatus>
  OpenExternalURL?: (url: string) => Promise<void>
  ShowNotification?: (title: string, message: string) => Promise<void>
  WindowAction?: (action: string) => Promise<void>
  /** The page's word on a Quit the shell asked it about, by its number; whether that still waits for it. */
  AnswerQuit?: (question: number, answer: 'asking' | 'leave' | 'stay') => Promise<boolean>
  /** The page takes Quits from now on; answers the one that waits already. */
  QuitPageRuns?: () => Promise<number | null>
  OpenRuntimePath?: (kind: string) => Promise<void>
  BootstrapStatus?: () => Promise<BootstrapStatus>
  /** The install-level usage state (`src/services/desktopState.ts`), `null` before the first write, and its revision. */
  ReadDesktopState?: () => Promise<DesktopStateRead>
  /**
   * Stores the install-level usage state when it is still at `expected_revision` (compare-and-swap
   * across every Kition window); otherwise answers what is stored now. Local only, never sent anywhere.
   */
  UpdateDesktopState?: (request: { expected_revision: number; state: Record<string, unknown> }) => Promise<DesktopStateUpdate>
  /** This run of the app (`src/services/desktopState.ts` `appSession`): one id for every window and reload until it quits. */
  DesktopSession?: () => Promise<{ id: string; startedAt: number }>
  CopyImage?: (request: { url: string }) => Promise<boolean>
  /** The image files the person copied in the file manager, read from the system clipboard. */
  CopiedImageFiles?: () => Promise<{ files: CopiedImageFile[] }>
  /** The pictures of the text copied in another application, in the text's order; null for one no page shows. */
  ClipboardPictures?: () => Promise<{ pictures: Array<ClipboardPicture | null> }>
  /** Prints a PDF with the system's print panel; answers whether the person printed. */
  PrintPdf?: (bytes: Uint8Array, title: string) => Promise<boolean>
  /** This computer's printers, for a kit's own print dialog (host action `print.printers`). */
  ListPrinters?: () => Promise<{ printers: DesktopPrinter[] }>
  /** What a printer offers (host action `print.options`). */
  PrinterOptions?: (request: { printer: string }) => Promise<{ options: DesktopPrinterOptions }>
  /** Prints a PDF on a printer with the settings the person chose in the kit, without the system's dialog (`print.submit`). */
  SubmitPrintJob?: (bytes: Uint8Array, job: DesktopPrintJob) => Promise<{ job: string | null }>
  /** The system store's identities that can sign (host action `sign.identities`); certificates are DER, base64. */
  ListSigningIdentities?: () => Promise<{ identities: DesktopSigningIdentity[] }>
  /** Signs a digest with an identity once the person confirmed it in Kition's own dialog; `null` when they declined (`sign.digest`). */
  SignDigest?: (request: { id: string; digest: string; hash: string; purpose: string }) => Promise<DesktopSignature | null>
  /** Opens a new message in the person's mail app with the bytes attached (`mail.send`). */
  SendMail?: (bytes: Uint8Array, message: { name: string; subject?: string; to?: string[] }) => Promise<{ opened: boolean }>
  /** The administrator's default preferences for a kit (`policy.preferences`). */
  ReadKitPolicy?: (request: { kit: string }) => Promise<{ preferences: Record<string, unknown>; locked: string[] }>
  /** This computer's scanners (`scan.scanners`). */
  ListScanners?: () => Promise<{ scanners: DesktopScanner[] }>
  /** Scans pages on a scanner (`scan.acquire`); images are base64. */
  ScanImages?: (request: DesktopScanRequest) => Promise<{ images: Array<{ name: string; mime: string; base64: string }> }>
  SubmitFeedback?: (request: FeedbackReportSubmissionRequest) => Promise<FeedbackReportSubmissionResponse>
  ListWorkspaceDocuments?: () => Promise<WorkspaceDocumentListResponse>
  ReadWorkspaceDocument?: (request: WorkspaceDocumentPathRequest) => Promise<WorkspaceDocument>
  WriteWorkspaceDocument?: (request: WorkspaceDocumentWriteRequest) => Promise<WorkspaceDocument>
  CreateWorkspaceDocument?: (request: WorkspaceDocumentCreateRequest) => Promise<WorkspaceDocument>
  ReadDocumentStore?: (request: DocumentStoreRequest) => Promise<DocumentStorePayload | null>
  /** The comments part stored for a document, read without its KDM state (document-data standard D5), for one whose state does not read. */
  ReadDocumentComments?: (request: DocumentStoreRequest) => Promise<{ comments_json: string | null; generation?: number }>
  WriteDocumentStore?: (request: DocumentStoreWriteRequest) => Promise<DocumentStoreWritten>
  DeleteDocumentStore?: (request: DocumentStoreRequest) => Promise<void | null>
  ReadDocumentIndex?: (request: DocumentIndexRequest) => Promise<DocumentIndexPayload>
  WriteDocumentIndex?: (request: DocumentIndexWriteRequest) => Promise<{ version: string }>
  /**
   * The file id of the workspace file at `path`: the index's, or, for a path it does not name, the id of a document whose
   * file went away and had this content (renamed or moved outside Kition), now bound to `path`; `null` for a new document.
   */
  RecognizeDocument?: (request: DocumentIndexRequest & { path: string }) => Promise<{ file_id: string | null }>
  /** Which of `paths` name something in the workspace, also what the file tree does not list (hidden, links, other formats). */
  DocumentPathsExist?: (request: DocumentIndexRequest & { paths: string[] }) => Promise<{ existing: string[] }>
  ReadDocumentHistory?: (request: DocumentStoreRequest) => Promise<{ checkpoints: KitCheckpoint[] }>
  /** A document's checkpoints as kits see them (Kit UI protocol section 7m), newest first. */
  ListKitCheckpoints?: (request: DocumentStoreRequest & KitCheckpointQuery) => Promise<{ checkpoints: KitCheckpoint[]; more: boolean }>
  FindKitCheckpoint?: (request: DocumentStoreRequest & { id: string }) => Promise<KitCheckpoint | null>
  UpdateKitCheckpoint?: (request: DocumentStoreRequest & { id: string; label?: string; description?: string }) => Promise<{ checkpoint: KitCheckpoint }>
  DeleteKitCheckpoint?: (request: DocumentStoreRequest & { id: string }) => Promise<void | null>
  ReadKitCheckpoint?: (request: DocumentStoreRequest & { id: string }) => Promise<{ checkpoint: KitCheckpoint } & CarriedBytes<'snapshot'> & CarriedBytes<'blobs'>>
  /** Two of a document's states compared object by object (`before` null: from an empty document); each side a checkpoint id or `current`. */
  CompareDocumentStates?: (request: DocumentStoreRequest & { before: string | null; after: string }) => Promise<DocumentStateDiff>
  /** A document's view state, kept in the app's own data (Kit UI protocol section 7n). */
  ReadViewState?: (request: DocumentStoreRequest) => Promise<{ state: Record<string, unknown> | null; bytes_base64?: string }>
  WriteViewState?: (request: DocumentStoreRequest & { state: Record<string, unknown> | null; bytes_base64?: string }) => Promise<void | null>
  DocumentStoreStatus?: () => Promise<DocumentStoreStatus>
  /** Keeps bytes in the workspace's asset store (`.kition/objects/sha256`); answers their SHA-256 (host service `asset.put`). */
  PutAsset?: (request: AssetPutRequest) => Promise<{ hash: string }>
  /** An asset by its hash, or `null` when the store does not have it (host service `asset.get`). */
  GetAsset?: (request: AssetGetRequest) => Promise<AssetPayload | null>
  /** Packs a workspace file with its assets and saves the package where the person chooses (host service `file.sendCopy`). */
  SendWorkspaceCopy?: (request: WorkspaceCopyRequest) => Promise<WorkspaceCopyResult>
  /** Unpacks the workspace file in place when it is a Kition package; any other file is left as it is. */
  UnpackWorkspacePackage?: (request: WorkspacePackageRequest) => Promise<WorkspaceUnpackResult>
  /** The event the shell sends with a new `DocumentStoreStatus` when this window takes the store lock over or loses it. */
  documentStoreAccessEvent?: string
  CreateWorkspaceFolder?: (request: WorkspaceFolderCreateRequest) => Promise<WorkspaceFolderCreateResponse>
  MoveWorkspaceDocument?: (request: WorkspaceDocumentMoveRequest) => Promise<WorkspaceDocument>
  MoveWorkspaceFolder?: (request: WorkspaceFolderMoveRequest) => Promise<WorkspaceFolderMoveResponse>
  /** What opens for a workspace file an earlier editor wrote: its copy with `make`; without, the file is only looked at. */
  RenewWorkspaceDocument?: (request: WorkspaceDocumentPathRequest & { make?: boolean }) => Promise<RenewedDocument>
  /** The bytes of that copy, for a file whose folder takes none: a workspace file, or an outside one by its token. */
  ReadRenewedDocument?: (request: { path: string } | { external: string }) => Promise<ArrayBuffer>
  /** `with_folder`: the folder of its child pages (named as it, without the extension) goes to the Trash too. */
  DeleteWorkspaceDocument?: (request: WorkspaceDocumentPathRequest & { with_folder?: boolean }) => Promise<WorkspaceDocumentListResponse>
  /** Every file the folder holds, those the tree does not list included. */
  CountWorkspaceFolderFiles?: (request: WorkspaceFolderRequest) => Promise<{ files: number }>
  DeleteWorkspaceFolder?: (request: WorkspaceFolderRequest) => Promise<WorkspaceDocumentListResponse>
  /** OS Open With requests stay in the shell until the active workspace can open tabs. */
  ListenForFileOpens?: (wake: () => void) => Promise<() => void>
  TakeOpenFiles?: (expectedRoot: string) => Promise<DesktopFileOpen[]>
  /** The bytes of a file outside the workspace that Open With opened (its token), as they are on disk now. */
  ReadExternalFile?: (token: string) => Promise<ArrayBuffer>
  /** The version of that file on disk now; null when it is not there. */
  StampExternalFile?: (token: string) => Promise<string | null>
  /** Saves that file in its place and answers its new version; refused when the file is not at version `expected` any more. With `protects`, no copy of the file as it was is kept. */
  WriteExternalFile?: (token: string, bytes: Uint8Array, expected?: string | null, protects?: boolean) => Promise<string>
  /** The file as it was before Kition wrote over it, one entry for each time another program had changed it. */
  ListFileOriginals?: (request: FileOriginalsOf) => Promise<{ originals: FileOriginal[] }>
  /** Writes one of those as a new file beside it; `reveal` is the token `RevealChosenFile` shows the copy by. */
  CopyFileOriginal?: (request: FileOriginalsOf & { sha256: string }) => Promise<{ name: string; reveal: string }>
  /** Shows that file in the system's file manager; `false` when it is not there. */
  RevealExternalFile?: (token: string) => Promise<boolean>
  /** Its tab closed: the token reads and saves nothing any more. */
  ForgetExternalFile?: (token: string) => Promise<void>
  OpenWorkspaceFile?: (request: WorkspaceDocumentPathRequest) => Promise<string>
  /** Large bytes travel beside a request (transfers.ts): an upload is begun, written in raw pieces, then named in it. */
  BeginUpload?: () => Promise<string>
  WriteUpload?: (token: string, piece: Uint8Array) => Promise<void | null>
  ForgetUpload?: (token: string) => Promise<void | null>
  /** The bytes an answer names as `<name>_download`, once. */
  TakeDownload?: (token: string) => Promise<ArrayBuffer>
  ImportWorkspaceFile?: (request: WorkspaceFileImportRequest) => Promise<WorkspaceFileImportResponse>
  ChooseFilesToImport?: () => Promise<WorkspaceFileChooseResponse>
  /** The system's file dialog for a kit's `files/pick` (KitFiles 1.2 FA6), starting in the workspace. */
  ChooseKitFiles?: (request: KitFilesChooseRequest) => Promise<KitFilesChooseResponse>
  /** Writes a file to the place outside the workspace the person chose in `ChooseKitFiles` (its token), once. */
  WriteChosenFile?: (token: string, bytes: Uint8Array, keepForReveal?: boolean) => Promise<boolean>
  /** Keeps the file written there with `keepForReveal` (its token) for the tab that wrote it, as a file outside the workspace it saves to. */
  KeepWrittenFile?: (token: string) => Promise<{ external: string; version: string | null }>
  RevealChosenFile?: (token: string) => Promise<boolean>
  ForgetChosenFiles?: (tokens: string[]) => Promise<void>
  RevealWorkspaceFolder?: (request?: Partial<WorkspaceDocumentPathRequest>) => Promise<string>
  ChooseWorkspaceFolder?: () => Promise<WorkspaceDocumentListResponse | null>
  SetWorkspaceFolder?: (request: WorkspaceFolderRequest) => Promise<WorkspaceDocumentListResponse>
  ListVaults?: () => Promise<VaultListResponse>
  AddVault?: (request: VaultAddRequest) => Promise<VaultMutationResponse>
  AddSampleWorkspace?: () => Promise<VaultMutationResponse>
  RemoveVault?: (request: VaultPathRequest) => Promise<VaultListResponse>
  RenameVault?: (request: VaultRenameRequest) => Promise<VaultMutationResponse>
  SetActiveVault?: (request: VaultPathRequest) => Promise<SetActiveVaultResponse>
  ChooseDirectory?: (request?: ChooseDirectoryRequest) => Promise<ChooseDirectoryResponse>
  OpenWorkspaceWindow?: (request: VaultPathRequest) => Promise<OpenWorkspaceWindowResponse>
  /** Brings another window that has the workspace open to the front; whether there is one. */
  ShowOpenWorkspace?: (request: VaultPathRequest) => Promise<boolean>
  ChooseAgentAnalysisDirectory?: (request?: AgentAnalysisDirectoryRequest) => Promise<AgentLocalSource | null>
  StoreSecureValue?: (key: string, value: string) => Promise<void>
  ReadSecureValue?: (key: string) => Promise<string>
  DeleteSecureValue?: (key: string) => Promise<void>
  EventsOn?: (eventName: string, callback: (payload: any) => void) => (() => void) | void
  documentExternalChangeEvent?: string
  BrowserOpenURL?: (url: string) => void
}

export type DesktopPrinter = { id: string; name: string; default: boolean }

export type DesktopPrinterOptions = {
  papers: Array<{ id: string; name: string }>
  trays: Array<{ id: string; name: string }>
  /** The two-sided modes the printer has: `none`, `long-edge`, `short-edge`. */
  duplex: string[]
  /** It prints in colour, so grayscale is a choice. */
  color: boolean
  defaults: { paper: string | null; tray: string | null; duplex: string; grayscale: boolean }
}

/** A job's settings; `pages` are 1-based ranges such as `1-3,5`. */
export type DesktopPrintJob = {
  printer: string
  title: string
  copies?: number
  collate?: boolean
  pages?: string
  paper?: string
  tray?: string
  duplex?: 'none' | 'long-edge' | 'short-edge'
  grayscale?: boolean
  orientation?: 'portrait' | 'landscape'
}

export type DesktopSigningIdentity = { id: string; name: string; certificate: string; chain: string[] }

/** A signature (base64), its scheme (`rsa-pkcs1v15`, `ecdsa`), and an ECDSA signature's encoding (`der`, `p1363`). */
export type DesktopSignature = { signature: string; scheme: 'rsa-pkcs1v15' | 'ecdsa'; encoding: 'der' | 'p1363' }

/** A scanner and the paper sources it has (`flatbed`, `feeder`). */
export type DesktopScanner = { id: string; name: string; sources: string[] }

export type DesktopScanRequest = { scanner?: string; source?: 'flatbed' | 'feeder'; color?: 'color' | 'gray' | 'bw'; resolution?: number }

/** An image file copied in the file manager (`CopiedImageFiles`). */
export type CopiedImageFile = { name: string; mime: string; bytes_base64: string }

/** A picture of the text on the clipboard (`ClipboardPictures`). */
export type ClipboardPicture = { mime: string; bytes_base64: string }

export type DesktopInfo = {
  is_desktop: boolean
  platform: string
  backend_base_url: string
  data_dir: string
  cache_dir: string
  logs_dir: string
  uploads_dir: string
  exports_dir: string
  workspace_dir?: string
  app_version?: string
  supports_secure_storage: boolean
}

export type WorkspaceDocumentTreeItem = {
  type: 'folder' | 'file'
  path: string
  name: string
  format?: WorkspaceDocumentFormat
  size?: number
  updated_at?: string
  children?: WorkspaceDocumentTreeItem[]
}

export type WorkspaceDocumentListResponse = {
  root_path: string
  items: WorkspaceDocumentTreeItem[]
  /** No item is listed, but the folder holds something the tree does not show (source code, an archive). */
  unlisted?: boolean
}

export type WorkspaceDocument = {
  path: string
  name: string
  content: string
  format?: WorkspaceDocumentFormat
  updated_at?: string
  size?: number
  mtime_ms?: number
}

export type WorkspaceDocumentExternalChange = {
  path: string
  eventType: 'add' | 'change' | 'unlink'
  mtimeMs?: number
}

/**
 * The kinds of file Kition knows itself. `retired` is a file only an earlier Kition opened, `binary` one that neither
 * Kition nor a kit of this build knows.
 */
export type HostDocumentFormat =
  | 'markdown'
  | 'docx'
  | 'xlsx'
  | 'pptx'
  | 'pdf'
  | 'csv'
  | 'json'
  | 'text'
  | 'html'
  | 'image'
  | 'video'
  | 'audio'
  | 'retired'
  | 'binary'

/** A file only a kit knows: the kit's name (its id without `kit.`), from the kit's manifest. */
export type KitDocumentFormat = string & {}

export type WorkspaceDocumentFormat = HostDocumentFormat | KitDocumentFormat

export type WorkspaceDocumentPathRequest = {
  expected_root?: string
  path: string
}

export type WorkspaceFolderRequest = {
  path: string
}

export type VaultEntry = {
  path: string
  name: string
  added_at: string
  last_opened_at: string
}

export type VaultListResponse = {
  vaults: VaultEntry[]
  active_vault_path: string
}

export type VaultPathRequest = {
  path: string
}

export type VaultAddRequest = {
  path?: string
  parent_path?: string
  name?: string
}

export type VaultRenameRequest = {
  path: string
  name: string
}

export type VaultMutationResponse = {
  vault: VaultEntry
  registry: VaultListResponse
}

export type SetActiveVaultResponse = {
  list: WorkspaceDocumentListResponse
  registry: VaultListResponse
}

export type ChooseDirectoryRequest = {
  title?: string
}

export type ChooseDirectoryResponse = {
  canceled: boolean
  path: string
}

export type OpenWorkspaceWindowResponse = {
  opened: boolean
}

export type AgentAnalysisDirectoryRequest = {
  suggested_path?: string
  /** The system dialog's title in the interface language (the desktop bridge adds it). */
  title?: string
}

export type WorkspaceDocumentWriteRequest = {
  expected_root?: string
  expected_content?: string | null
  /** The write is refused when the file exists. */
  expected_missing?: boolean
  path: string
  content: string
}

/**
 * What the store keeps about a KDM state a kit editor keeps for its file (Kit UI protocol capability `kdm-state`): the
 * file id the index gives the file (the store's key), and the stamp of the file it was saved with.
 */
export type KitKdmStateMeta = {
  fileId: string
  kit: string
  path: string
  fileStamp: string
}

export type DocumentStoreRequest = {
  expected_root?: string
  file_id: string
}

/** Bytes in an answer: base64 in it, or, when they are large, the token they are taken with (`TakeDownload`). */
export type CarriedBytes<Name extends string> = { [Key in `${Name}_base64` | `${Name}_download`]?: string }

/** A stored KDM state: the last written snapshot (opaque bytes), the version it holds (base64), and its blob bundle. */
export type DocumentStorePayload = CarriedBytes<'snapshot'> & CarriedBytes<'blobs'> & {
  meta: KitKdmStateMeta
  version: string
  /** The comments part stored with the state (`comments.json`, `kition-comments/1`), as written. */
  comments_json?: string
  /** The generation of this data: what a write over it names (`expected_generation`). */
  generation?: number
}

/** What the renderer asks to record with a KDM state write (Kit UI protocol section 7m). */
export type DocumentCheckpointInput = {
  /** `kit`, `save`, `agent`. */
  origin: string
  author?: string
  /** At most 200 characters; a label at the newest checkpoint's version names that checkpoint. */
  label?: string
  /** At most 2000 characters. */
  description?: string
  time?: number
}

/** One page of a document's checkpoints: newest first, at most `limit` (200), only labelled ones, only older than `before`. */
/** Where an object sits: the object whose list or tree field holds it, that field, and its index. */
export type DocumentStatePosition = { parent: string; field: string; index: number }

/** One object of a comparison: its id, its `$type`, the fields concerned, and (changed) each field's value before and after. */
export type DocumentObjectChange = {
  id: string
  type: string
  fields: string[]
  values?: Record<string, unknown>
  at?: DocumentStatePosition
  edits?: Array<{ field: string; before: unknown; after: unknown; named?: string }>
}

/**
 * What changed between two states of one document (Kit Data Model `diff_states`): objects created, changed, moved
 * and deleted, and each changed text-like field's plain text before and after.
 */
export type DocumentStateDiff = {
  created: DocumentObjectChange[]
  changed: DocumentObjectChange[]
  moved: Array<{ id: string; type: string; from: DocumentStatePosition | null; to: DocumentStatePosition | null }>
  deleted: DocumentObjectChange[]
  texts: Array<{ id: string; field: string; before: string; after: string }>
}

export type KitCheckpointQuery = {
  labelled?: boolean
  before?: string
  limit?: number
}

/** A KDM state write: the snapshot, the version it holds (base64 of the kit's bytes), its blobs, and the checkpoint asked. */
export type DocumentStoreWriteRequest = DocumentStoreRequest & {
  meta: KitKdmStateMeta
  snapshot_base64?: string
  /** A large snapshot or blob bundle: its upload (`BeginUpload`). */
  snapshot_upload?: string
  version: string
  blobs_base64?: string
  blobs_upload?: string
  /** The comments part, committed with the state; absent or `null` deletes the stored one (UI-R8). */
  comments_json?: string | null
  checkpoint?: DocumentCheckpointInput
  /** The generation the writer read (0: nothing was stored); refused with `DOCUMENT_DATA_CONFLICT` when another one is stored. */
  expected_generation?: number
}

/** The stored version, and the checkpoint recorded with the write (or the newest one, at its version), as a kit sees it. */
export type DocumentStoreWritten = {
  version: string
  checkpoint?: KitCheckpoint
  /** What the next write names, answered to a write that named one. */
  generation?: number
  /** A step that failed after the state was committed: the write stands. */
  warning?: string
}

/**
 * Whether this window writes the workspace's document store: one Kition does (the one holding its lock file); any
 * other opens it read-only. `holder` names the one that does.
 */
export type DocumentStoreStatus = {
  writable: boolean
  holder: { host: string; pid: number; started: number; heartbeat: number; sameHost: boolean } | null
  /** Why an older Kition's store (`.kition/docs/`) could not be moved to `.kition/data/`: the store stays read-only, and nothing was deleted. */
  moveFailed?: string | null
}

/** An asset to keep: its bytes (base64), its type, and the hash the caller expects them to have. */
export type AssetPutRequest = {
  expected_root?: string
  bytes_base64?: string
  /** A large asset: its upload (`BeginUpload`). */
  bytes_upload?: string
  mime: string
  hash?: string
}

export type AssetGetRequest = {
  expected_root?: string
  hash: string
}

export type AssetPayload = CarriedBytes<'bytes'> & {
  mime: string
}

/** A workspace file to pack: its kit, whether it is a text document (packed as `<name>.zip` with plain links), and the save dialog's title. */
export type WorkspaceCopyRequest = {
  expected_root?: string
  path: string
  kit: string
  text?: boolean
  /** The workspace files the document links, document-relative, as its kit reported them: carried with it. */
  links?: string[]
  dialog_title?: string
}

/** Where the package was saved (`null`: the person cancelled), its file name, how many assets it holds, and the referenced assets the store lacks. */
export type WorkspaceCopyResult = {
  path: string | null
  /** The token `RevealChosenFile` shows the saved copy by. */
  reveal?: string
  name: string
  assets: number
  missing: string[]
  /** How many files the document links the copy carries, and the links that name no workspace file. */
  linked?: number
  unlinked?: string[]
}

/** The file whose originals are asked for: one of the workspace by its path, or an open one from outside it by its token. */
export type FileOriginalsOf = { path: string } | { external: string }

/** A file as it was before Kition wrote over it: its bytes' hash and size, its name then, and when it was kept (milliseconds). */
export type FileOriginal = { sha256: string; size: number; name: string; at: number }

export type WorkspacePackageRequest = {
  expected_root?: string
  path: string
}

/**
 * Whether the file was a package and is now its document; its kit, its assets, and how many of them were new to the
 * store; the linked files written beside it; and whether it carried a comments part (`kition-package/2`), now in the
 * document's data entry, which its kit brings in when it opens the file.
 */
export type WorkspaceUnpackResult = { unpacked: false } | { unpacked: true; kit: string; assets: number; added: number; linked?: string[]; aside?: string[]; comments?: boolean }

export type DocumentIndexRequest = {
  expected_root?: string
}

/** The `.kition/data/index.json` mapping of workspace paths to file ids; `version` is `null` before the first write. */
export type DocumentIndexPayload = {
  entries: Record<string, string>
  version: string | null
}

export type DocumentIndexWriteRequest = DocumentIndexRequest & {
  entries: Record<string, string>
  expected_version: string | null
}

export type WorkspaceDocumentCreateRequest = {
  title?: string
  folder?: string
  platform?: string
  format?: WorkspaceDocumentFormat
}

export type WorkspaceFolderCreateRequest = {
  parent_folder?: string
  name?: string
}

export type WorkspaceFolderCreateResponse = WorkspaceDocumentListResponse & {
  created_path: string
}

export type WorkspaceDocumentMoveRequest = {
  path: string
  target_folder?: string
  target_name?: string
}

export type WorkspaceFolderMoveRequest = {
  path: string
  target_folder?: string
  target_name?: string
}

export type WorkspaceFolderMoveResponse = WorkspaceDocumentListResponse & {
  moved_path: string
}

export type DesktopClipboardImage = {
  mime_type: string
  base64_content: string
}

export type WorkspaceFileImportRequest = {
  expected_root?: string
  folder?: string
  filename: string
  source_path?: string
  /** The content of a small file; a large one is an `upload` (`BeginUpload`). */
  base64_content?: string
  upload?: string
}

export type WorkspaceFileImportResponse = WorkspaceDocumentListResponse & {
  imported_path: string
  /** The files a sent copy's document links whose place was taken: they are in a folder beside it. */
  aside?: string[]
  /** The comments and version history a sent copy carried did not come in with its document. */
  incomplete?: boolean
}

export type KitFilesChooseRequest = {
  mode: 'open' | 'folder' | 'save'
  accept: string[]
  multiple?: boolean
  suggested_name?: string
  title?: string
}

/**
 * What the person chose in the system's dialog: a workspace path; a file outside the workspace to
 * copy in (`outside`, its path, for the renderer only); a place outside it to save to, behind a
 * token (`token`, with the file's `name`); or a folder outside it, which a kit may not reach.
 */
export type KitFilesChosen = { workspace: string } | { outside: string } | { token: string; name: string } | { refused: true }

export type KitFilesChooseResponse = {
  canceled: boolean
  chosen: KitFilesChosen[]
}

export type WorkspaceFileChooseResponse = {
  canceled: boolean
  paths: string[]
}

export type DesktopBackendStatus = {
  base_url: string
  health_url: string
  running: boolean
  last_error: string
  logs: string
  log_file: string
  launch_mode: string
  binary_path: string
  config_path: string
  working_dir: string
  command: string
  runtime_version?: string
  protocol_version?: number
  capabilities?: string[]
  runtime_sha256?: string
  runtime_label?: 'local-runtime' | 'dev-runtime' | ''
}

export type BootstrapDiagnostics = {
  code: string
  title: string
  message: string
  detail: string
  support_id: string
  retryable: boolean
  next_action: string
}

export type BootstrapStatus = {
  official_build: boolean
  build_channel: string
  available: boolean
  state: string
  installation_id: string
  diagnostics: BootstrapDiagnostics
}

export type FeedbackReportSubmissionRequest = {
  description: string
  contact_email?: string
  access_token?: string
}

export type FeedbackReportSubmissionResponse = {
  ticket_id: string
  accepted_at: string
}

declare global {
  interface Window {
    kitionDesktop?: KitionDesktopBridge
  }
}

export function getDesktopBridge(): KitionDesktopBridge | undefined {
  return typeof window !== 'undefined' ? window.kitionDesktop : undefined
}
