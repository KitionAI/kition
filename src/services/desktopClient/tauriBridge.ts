/**
 * Installs `window.kitionDesktop` inside the Tauri desktop shell. Every bridge
 * method maps to one native command, so the rest of the renderer keeps using
 * the same bridge contract it always has.
 */
import { getI18nInstance, i18nReady } from '@/i18n'
import type { AgentAnalysisDirectoryRequest, DesktopFileOpen } from './bridge'
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { runEditStep } from '@/lib/editMenu'
import { leaveDesktop, stayInDesktop } from '@/services/desktopLeave'
import { nativeMenuLabels } from './nativeMenu'

const DESKTOP_MENU_EVENT = 'desktop:menu'
const DESKTOP_UPDATES_EVENT = 'desktop:updates:state'
const DESKTOP_DOCUMENT_EXTERNAL_CHANGE_EVENT = 'desktop:document:external-change'
const DESKTOP_DOCUMENT_STORE_ACCESS_EVENT = 'desktop:document-store:access'

/** Values the native shell injects before any renderer module runs. */
export type TauriDesktopGlobals = {
  shell: 'tauri'
  backendOrigin: string
  platform: string
  /** Kition brings the `kition` command line for other AI apps (`KITION_ONE_INSTALL=0` turns it off). */
  oneInstall?: boolean
}

type Invoke = (command: string, args?: Record<string, unknown> | Uint8Array, options?: { headers: Record<string, string> }) => Promise<unknown>
type Listen = (event: string, handler: (event: { payload: unknown }) => void) => Promise<() => void>

declare global {
  interface Window {
    __KITION_DESKTOP__?: TauriDesktopGlobals
  }
}

function asError(error: unknown) {
  return error instanceof Error ? error : new Error(String(error))
}

/**
 * Hears what the shell sends this window, and what it sends every window. Without a target a page would hear
 * what is sent to the other windows of Kition too.
 */
const listenHere: Listen = (event, handler) => listen(event, handler, { target: getCurrentWindow().label })

/** Builds the bridge object; `call` and `subscribe` are injectable for tests. */
export function createTauriBridge(
  globals: TauriDesktopGlobals,
  call: Invoke = invoke,
  subscribe: Listen = listenHere,
) {
  // Results are typed by the bridge contract in bridge.ts.
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  const command = <T = any>(name: string, args?: Record<string, unknown>) =>
    call(name, args).then((value) => value as T, (error: unknown) => { throw asError(error) })
  const request = (name: string) => (payload?: unknown) => command(name, { request: payload ?? null })

  return {
    shell: 'tauri' as const,
    backendOrigin: globals.backendOrigin,
    menuEvent: DESKTOP_MENU_EVENT,
    updatesEvent: DESKTOP_UPDATES_EVENT,
    documentExternalChangeEvent: DESKTOP_DOCUMENT_EXTERNAL_CHANGE_EVENT,
    documentStoreAccessEvent: DESKTOP_DOCUMENT_STORE_ACCESS_EVENT,
    SetSaveAsEnabled: (enabled: boolean) => command<void>('set_save_as_enabled', { enabled: Boolean(enabled) }),
    SetWindowDocument: (name: string | null) => command<void>('set_window_document', { name }),
    SetMenuLabels: (labels: Record<string, string>) => command<void>('set_menu_labels', { labels }),
    TakeMenuAction: () => command<string | null>('take_menu_action'),
    LocalDisplayName: () => command<string>('local_display_name'),
    DesktopInfo: () => command('desktop_info'),
    BackendStatus: () => command('backend_status'),
    RetryBackendStart: () => command('retry_backend_start'),
    OpenExternalURL: (url: string) => command<void>('open_external_url', { url: String(url ?? '') }),
    BrowserOpenURL: (url: string) => command<void>('open_external_url', { url: String(url ?? '') }),
    ShowNotification: (title: string, message: string) =>
      command<void>('show_notification', { title: String(title ?? ''), message: String(message ?? '') }),
    WindowAction: (action: string) => command<void>('window_action', { action: String(action ?? '') }),
    AnswerQuit: (question: number, answer: 'asking' | 'leave' | 'stay') => command<boolean>('answer_quit', { question, answer }),
    QuitPageRuns: () => command<number | null>('quit_page_runs'),
    OpenRuntimePath: (kind: string) => command<void>('open_runtime_path', { kind: String(kind ?? '') }),
    BootstrapStatus: () => command('bootstrap_status'),
    ReadDesktopState: () => command('read_desktop_state'),
    UpdateDesktopState: request('update_desktop_state'),
    DesktopSession: () => command('desktop_session'),
    CopyImage: request('copy_image'),
    CopiedImageFiles: () => command('copied_image_files'),
    ClipboardPictures: () => command('clipboard_pictures'),
    // The PDF as the raw body; its title in a header.
    PrintPdf: (bytes: Uint8Array, title: string) =>
      call('print_pdf', bytes, { headers: { 'kition-print-title': encodeURIComponent(title) } }).then((printed) => printed === true, (error: unknown) => { throw asError(error) }),
    ListPrinters: () => command('list_printers'),
    PrinterOptions: request('printer_options'),
    // The PDF as the raw body; the job's settings, as JSON, in a header.
    SubmitPrintJob: (bytes: Uint8Array, job: unknown) =>
      call('submit_print_job', bytes, { headers: { 'kition-print-job': encodeURIComponent(JSON.stringify(job)) } }).then((answer) => answer as { job: string | null }, (error: unknown) => { throw asError(error) }),
    ListSigningIdentities: () => command('list_signing_identities'),
    SignDigest: request('sign_digest'),
    // The attachment as the raw body; the message, as JSON, in a header.
    SendMail: (bytes: Uint8Array, message: unknown) =>
      call('send_mail', bytes, { headers: { 'kition-mail': encodeURIComponent(JSON.stringify(message)) } }).then((answer) => answer as { opened: boolean }, (error: unknown) => { throw asError(error) }),
    ReadKitPolicy: request('read_kit_policy'),
    ListScanners: () => command('list_scanners'),
    ScanImages: request('scan_images'),
    SubmitFeedback: request('submit_feedback'),
    ListWorkspaceDocuments: () => command('list_workspace_documents'),
    ReadWorkspaceDocument: request('read_workspace_document'),
    WriteWorkspaceDocument: request('write_workspace_document'),
    CreateWorkspaceDocument: request('create_workspace_document'),
    ReadDocumentStore: request('read_document_store'),
    ReadDocumentComments: request('read_document_comments'),
    WriteDocumentStore: request('write_document_store'),
    DeleteDocumentStore: request('delete_document_store'),
    ReadDocumentIndex: request('read_document_index'),
    WriteDocumentIndex: request('write_document_index'),
    RecognizeDocument: request('recognize_document'),
    DocumentPathsExist: request('document_paths_exist'),
    ReadDocumentHistory: request('read_document_history'),
    ListKitCheckpoints: request('list_kit_checkpoints'),
    FindKitCheckpoint: request('find_kit_checkpoint'),
    UpdateKitCheckpoint: request('update_kit_checkpoint'),
    DeleteKitCheckpoint: request('delete_kit_checkpoint'),
    ReadKitCheckpoint: request('read_kit_checkpoint'),
    CompareDocumentStates: request('compare_document_states'),
    PutAsset: request('put_asset'),
    GetAsset: request('get_asset'),
    SendWorkspaceCopy: request('send_workspace_copy'),
    UnpackWorkspacePackage: request('unpack_workspace_package'),
    ReadViewState: request('read_view_state'),
    WriteViewState: request('write_view_state'),
    DocumentStoreStatus: () => command('document_store_status'),
    CreateWorkspaceFolder: request('create_workspace_folder'),
    MoveWorkspaceDocument: request('move_workspace_document'),
    MoveWorkspaceFolder: request('move_workspace_folder'),
    RenewWorkspaceDocument: request('renew_workspace_document'),
    ReadRenewedDocument: request('read_renewed_document'),
    DeleteWorkspaceDocument: request('delete_workspace_document'),
    CountWorkspaceFolderFiles: request('count_workspace_folder_files'),
    DeleteWorkspaceFolder: request('delete_workspace_folder'),
    ListenForFileOpens: (wake: () => void) => subscribe('desktop:open-files', wake),
    TakeOpenFiles: (expectedRoot: string) => command<DesktopFileOpen[]>('take_open_files', { expectedRoot }),
    ReadExternalFile: (token: string) => command<ArrayBuffer>('read_external_file', { token }),
    StampExternalFile: (token: string) => command<string | null>('stamp_external_file', { token }),
    // The file as the raw body; its token, the version it replaces, and that it gets its password, in headers.
    WriteExternalFile: (token: string, bytes: Uint8Array, expected?: string | null, protects?: boolean) =>
      call('write_external_file', bytes, { headers: { 'kition-external-file': token, ...(expected ? { 'kition-external-expected': expected } : {}), ...(protects ? { 'kition-external-protects': 'true' } : {}) } }).then((version) => String(version), (error: unknown) => { throw asError(error) }),
    ListFileOriginals: request('list_file_originals'),
    CopyFileOriginal: request('copy_file_original'),
    RevealExternalFile: (token: string) => command<boolean>('reveal_external_file', { token }),
    ForgetExternalFile: (token: string) => command<void>('forget_external_file', { token }),
    OpenWorkspaceFile: request('open_workspace_file'),
    ImportWorkspaceFile: request('import_workspace_file'),
    BeginUpload: () => command<string>('begin_upload'),
    // The piece as the raw body; its upload's token in a header.
    WriteUpload: (token: string, piece: Uint8Array) =>
      call('write_upload', piece, { headers: { 'kition-upload': token } }).then(() => undefined, (error: unknown) => { throw asError(error) }),
    ForgetUpload: (token: string) => command<void>('forget_upload', { token }),
    TakeDownload: (token: string) => command<ArrayBuffer>('take_download', { token }),
    ChooseFilesToImport: () => command('choose_files_to_import'),
    ChooseKitFiles: request('choose_kit_files'),
    // The file as the raw body; the chosen place's token in a header.
    WriteChosenFile: (token: string, bytes: Uint8Array, keepForReveal?: boolean) =>
      call('write_chosen_file', bytes, { headers: { 'kition-chosen-file': token, ...(keepForReveal ? { 'kition-reveal-receipt': '1' } : {}) } }).then((written) => written === true, (error: unknown) => { throw asError(error) }),
    KeepWrittenFile: (token: string) => command<{ external: string; version: string | null }>('keep_written_file', { token }),
    RevealChosenFile: (token: string) => command<boolean>('reveal_chosen_file', { token }),
    ForgetChosenFiles: (tokens: string[]) => command<void>('forget_chosen_files', { tokens }),
    RevealWorkspaceFolder: request('reveal_workspace_folder'),
    ChooseWorkspaceFolder: () => command('choose_workspace_folder'),
    SetWorkspaceFolder: request('set_workspace_folder'),
    ListVaults: () => command('list_vaults'),
    AddVault: request('add_vault'),
    AddSampleWorkspace: () => command('add_sample_workspace'),
    RemoveVault: request('remove_vault'),
    RenameVault: request('rename_vault'),
    SetActiveVault: request('set_active_vault'),
    ChooseDirectory: request('choose_directory'),
    OpenWorkspaceWindow: request('open_workspace_window'),
    ShowOpenWorkspace: request('show_open_workspace'),
    // The system dialog's title in the interface language.
    ChooseAgentAnalysisDirectory: (payload?: AgentAnalysisDirectoryRequest) => request('choose_agent_analysis_directory')(
      payload ? { ...payload, title: getI18nInstance().t('analysisFolderDialog.title', { ns: 'workspace' }) } : payload,
    ),
    StoreSecureValue: (key: string, value: string) =>
      command<void>('store_secure_value', { key: String(key ?? ''), value: String(value ?? '') }),
    ReadSecureValue: (key: string) => command<string>('read_secure_value', { key: String(key ?? '') }),
    DeleteSecureValue: (key: string) => command<void>('delete_secure_value', { key: String(key ?? '') }),
    UpdatesGetState: () => command('updates_get_state'),
    UpdatesCheck: () => command('updates_check'),
    UpdatesDownload: () => command<void>('updates_download'),
    UpdatesInstall: () => command<'installed' | 'stayed'>('updates_install'),
    UpdatesSetBetaChannel: (enabled: boolean) => command<void>('updates_set_beta_channel', { enabled: Boolean(enabled) }),
    UpdatesSetAutoCheck: (enabled: boolean) => command<void>('updates_set_auto_check', { enabled: Boolean(enabled) }),
    InstanceSetSharing: (enabled: boolean) => command<void>('instance_set_sharing', { enabled: Boolean(enabled) }),
    ProxyGet: () => command('proxy_get'),
    ProxySave: (payload: unknown) => command('proxy_save', { payload: payload ?? null }),
    ProxyTest: (payload?: unknown) => command('proxy_test', { payload: payload ?? null }),
    ProxyRestartBackend: () => command('proxy_restart_backend'),
    EventsOn: (eventName: string, callback: (payload: any) => void) => {
      let disposed = false
      let unlisten: (() => void) | null = null
      void subscribe(eventName, (event) => callback(event.payload))
        .then((stop) => {
          if (disposed) stop()
          else unlisten = stop
        })
        .catch((error: unknown) => console.warn(`[desktop] could not listen to ${eventName}`, error))
      return () => {
        disposed = true
        unlisten?.()
      }
    },
  }
}

const DRAG_REGION_SELECTOR = '.app-topbar, .workspace-sidebar-header, .document-sidebar-titlebar'
const NO_DRAG_SELECTOR = [
  'button',
  'a',
  'input',
  'textarea',
  'select',
  '[role="button"]',
  '[role="tab"]',
  '.document-tab',
  '.workspace-agent-tab',
  '[data-window-drag-exclude="true"]',
].join(', ')

/**
 * Whether a mouse down on `target` should move the window. The macOS title
 * bar overlays the top bar and sidebar headers, which act as drag handles
 * except over their controls.
 */
export function isWindowDragTarget(target: EventTarget | null) {
  if (!(target instanceof Element)) return false
  const region = target.closest(DRAG_REGION_SELECTOR)
  if (!region || !region.closest('.app-shell[data-desktop-platform="darwin"]')) return false
  const control = target.closest(NO_DRAG_SELECTOR)
  return !control || !region.contains(control)
}

function installWindowDragging() {
  document.addEventListener('mousedown', (event) => {
    if (event.button !== 0 || !isWindowDragTarget(event.target)) return
    const window = getCurrentWindow()
    if (event.detail === 2) void window.toggleMaximize()
    else void window.startDragging()
  })
}

function installDevtoolsShortcut(bridge: ReturnType<typeof createTauriBridge>) {
  document.addEventListener('keydown', (event) => {
    if (event.key !== 'F12' || event.defaultPrevented) return
    event.preventDefault()
    void bridge.WindowAction('toggle-devtools')
  })
}

/**
 * Asks before the window leaves (`@/services/desktopLeave`): its close button, and the menu's Quit
 * and Reload, which the shell sends here instead of acting on them. The window closes, quits, or
 * reloads only once the guard lets it.
 */
function installLeaveGuard(bridge: ReturnType<typeof createTauriBridge>) {
  const failed = (what: string) => (error: unknown) => console.warn(`[desktop] could not ${what}`, error)
  const current = getCurrentWindow()
  void current
    .onCloseRequested((event) => {
      event.preventDefault()
      void leaveDesktop('close', () => current.destroy()).catch(failed('close the window'))
    })
    .catch(failed('watch the window closing'))
  const quit = answersQuit(bridge)
  bridge.EventsOn(bridge.menuEvent, (payload: { action?: string; question?: number } | null) => {
    if (runEditStep(payload?.action)) return
    if (payload?.action === 'file.saveAs') window.dispatchEvent(new Event('kition:workspace:save-as'))
    else if (payload?.action === 'quit') void quit.asked(payload.question)
    else if (payload?.action === 'quit-stays') quit.stays(payload.question)
    else if (payload?.action === 'reload-window') void leaveDesktop('reload', () => bridge.WindowAction('reload')).catch(failed('reload the window'))
  })
  // Quit may have been chosen while no page ran, or while the page before this one did.
  void bridge.QuitPageRuns().then(quit.asked, failed('take a Quit'))
}

/**
 * Answers the shell's questions whether Kition may quit (`src-tauri/src/quit.rs`), by their
 * numbers: it hears at once that the page asks the person, and then whether Kition leaves or
 * stays. One asked meanwhile (the Dock's Quit after the menu's) gets the answer to the first.
 *
 * Every window is asked in turn. Once this one agreed its page stays held, until Kition quits or
 * another window stays: the shell says that by the number this one agreed to.
 */
function answersQuit(bridge: ReturnType<typeof createTauriBridge>) {
  let asked: number | null = null
  let agreed: number | null = null
  const answer = (question: number, word: 'asking' | 'leave' | 'stay') =>
    bridge.AnswerQuit(question, word).catch((error: unknown) => {
      console.warn('[desktop] could not answer Quit', error)
      return false
    })
  const answerLast = async (word: 'leave' | 'stay') => {
    const question = asked
    asked = null
    if (question === null) return false
    // Before the word is sent: that Kition stays may be heard before the answer to it.
    if (word === 'leave') agreed = question
    return answer(question, word)
  }
  const stays = (question: number | undefined) => {
    if (question === undefined || question !== agreed) return
    agreed = null
    stayInDesktop()
  }
  const quit = async (question: number | null | undefined) => {
    if (!question || !(await answer(question, 'asking'))) return
    const joins = asked !== null
    asked = question
    if (joins) return
    const left = await leaveDesktop('quit', async () => {
      if (!(await answerLast('leave'))) stayInDesktop()
    })
    if (!left) await answerLast('stay')
  }
  return { asked: quit, stays }
}

export function installTauriBridge() {
  if (typeof window === 'undefined' || window.kitionDesktop) return
  const globals = window.__KITION_DESKTOP__
  if (globals?.shell !== 'tauri') return
  const bridge = createTauriBridge(globals)
  window.kitionDesktop = bridge
  // A reloaded window has no document open yet: Save As starts off until an editor turns it on.
  void bridge.SetSaveAsEnabled(false).catch((error: unknown) => console.warn('[desktop] could not turn Save As off', error))
  // The menu bar in the interface language, once it is loaded and after each change of language.
  const i18n = getI18nInstance()
  const nameMenu = () => {
    void bridge.SetMenuLabels(nativeMenuLabels((key, options) => i18n.t(key, options)))
      .catch((error: unknown) => console.warn('[desktop] could not name the menu bar', error))
  }
  void i18nReady.then(nameMenu)
  i18n.on('languageChanged', nameMenu)
  installWindowDragging()
  installDevtoolsShortcut(bridge)
  installLeaveGuard(bridge)
}

installTauriBridge()
