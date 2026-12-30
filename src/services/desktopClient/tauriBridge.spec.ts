// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vitest'

import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'

import { setDesktopLeaveGuard, stayInDesktop } from '@/services/desktopLeave'
import { createTauriBridge, installTauriBridge, isWindowDragTarget } from './tauriBridge'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn().mockResolvedValue(undefined) }))
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn().mockResolvedValue(() => undefined) }))
vi.mock('@tauri-apps/api/window', () => ({ getCurrentWindow: () => ({ label: 'workspace-2', onCloseRequested: vi.fn().mockResolvedValue(() => undefined) }) }))

const globals = { shell: 'tauri' as const, backendOrigin: 'http://127.0.0.1:18101', platform: 'darwin' }

afterEach(() => {
  delete window.kitionDesktop
  delete window.__KITION_DESKTOP__
  document.body.innerHTML = ''
})

describe('createTauriBridge', () => {
  it('maps bridge methods to native commands with the renderer request', async () => {
    const call = vi.fn().mockResolvedValue({ ok: true })
    const bridge = createTauriBridge(globals, call)

    await bridge.ReadWorkspaceDocument({ path: 'a.md' })
    await bridge.StoreSecureValue('key', 'value')
    await bridge.UpdatesSetBetaChannel(1 as unknown as boolean)
    await bridge.ProxySave({ host: 'proxy' })
    await bridge.ListWorkspaceDocuments()

    expect(call.mock.calls).toEqual([
      ['read_workspace_document', { request: { path: 'a.md' } }],
      ['store_secure_value', { key: 'key', value: 'value' }],
      ['updates_set_beta_channel', { enabled: true }],
      ['proxy_save', { payload: { host: 'proxy' } }],
      ['list_workspace_documents', undefined],
    ])
    expect(bridge.shell).toBe('tauri')
    expect(bridge.backendOrigin).toBe(globals.backendOrigin)
  })

  it('maps every bridge method to its native command', async () => {
    const call = vi.fn().mockResolvedValue(null)
    const bridge = createTauriBridge(globals, call)
    const requestCommands = {
      CopyImage: 'copy_image',
      SubmitFeedback: 'submit_feedback',
      ReadWorkspaceDocument: 'read_workspace_document',
      WriteWorkspaceDocument: 'write_workspace_document',
      CreateWorkspaceDocument: 'create_workspace_document',
      ReadDocumentStore: 'read_document_store',
      ReadDocumentComments: 'read_document_comments',
      WriteDocumentStore: 'write_document_store',
      DeleteDocumentStore: 'delete_document_store',
      ReadDocumentIndex: 'read_document_index',
      WriteDocumentIndex: 'write_document_index',
      RecognizeDocument: 'recognize_document',
      DocumentPathsExist: 'document_paths_exist',
      ReadDocumentHistory: 'read_document_history',
      ListKitCheckpoints: 'list_kit_checkpoints',
      FindKitCheckpoint: 'find_kit_checkpoint',
      UpdateKitCheckpoint: 'update_kit_checkpoint',
      DeleteKitCheckpoint: 'delete_kit_checkpoint',
      ReadKitCheckpoint: 'read_kit_checkpoint',
      CompareDocumentStates: 'compare_document_states',
      PutAsset: 'put_asset',
      GetAsset: 'get_asset',
      SendWorkspaceCopy: 'send_workspace_copy',
      UnpackWorkspacePackage: 'unpack_workspace_package',
      ReadViewState: 'read_view_state',
      WriteViewState: 'write_view_state',
      CreateWorkspaceFolder: 'create_workspace_folder',
      MoveWorkspaceDocument: 'move_workspace_document',
      MoveWorkspaceFolder: 'move_workspace_folder',
      RenewWorkspaceDocument: 'renew_workspace_document',
      ReadRenewedDocument: 'read_renewed_document',
      DeleteWorkspaceDocument: 'delete_workspace_document',
      CountWorkspaceFolderFiles: 'count_workspace_folder_files',
      ListFileOriginals: 'list_file_originals',
      CopyFileOriginal: 'copy_file_original',
      DeleteWorkspaceFolder: 'delete_workspace_folder',
      OpenWorkspaceFile: 'open_workspace_file',
      ImportWorkspaceFile: 'import_workspace_file',
      RevealWorkspaceFolder: 'reveal_workspace_folder',
      SetWorkspaceFolder: 'set_workspace_folder',
      AddVault: 'add_vault',
      RemoveVault: 'remove_vault',
      RenameVault: 'rename_vault',
      SetActiveVault: 'set_active_vault',
      ChooseDirectory: 'choose_directory',
      OpenWorkspaceWindow: 'open_workspace_window',
      ShowOpenWorkspace: 'show_open_workspace',
      ChooseAgentAnalysisDirectory: 'choose_agent_analysis_directory',
      ChooseKitFiles: 'choose_kit_files',
      PrinterOptions: 'printer_options',
      SignDigest: 'sign_digest',
      ReadKitPolicy: 'read_kit_policy',
      ScanImages: 'scan_images',
      UpdateDesktopState: 'update_desktop_state',
    } as const
    const plainCommands = {
      DesktopInfo: 'desktop_info',
      BackendStatus: 'backend_status',
      RetryBackendStart: 'retry_backend_start',
      BootstrapStatus: 'bootstrap_status',
      ReadDesktopState: 'read_desktop_state',
      ListWorkspaceDocuments: 'list_workspace_documents',
      ListPrinters: 'list_printers',
      ListSigningIdentities: 'list_signing_identities',
      ListScanners: 'list_scanners',
      ChooseFilesToImport: 'choose_files_to_import',
      ChooseWorkspaceFolder: 'choose_workspace_folder',
      ListVaults: 'list_vaults',
      AddSampleWorkspace: 'add_sample_workspace',
      DocumentStoreStatus: 'document_store_status',
      UpdatesGetState: 'updates_get_state',
      UpdatesCheck: 'updates_check',
      UpdatesDownload: 'updates_download',
      UpdatesInstall: 'updates_install',
      ProxyGet: 'proxy_get',
      ProxyRestartBackend: 'proxy_restart_backend',
    } as const

    for (const [method, command] of Object.entries(requestCommands)) {
      call.mockClear()
      await (bridge[method as keyof typeof requestCommands] as (payload?: unknown) => Promise<unknown>)()
      expect(call, method).toHaveBeenCalledWith(command, { request: null })
    }
    for (const [method, command] of Object.entries(plainCommands)) {
      call.mockClear()
      await (bridge[method as keyof typeof plainCommands] as () => Promise<unknown>)()
      expect(call, method).toHaveBeenCalledWith(command, undefined)
    }

    call.mockClear()
    await bridge.OpenExternalURL('https://kition.ai')
    await bridge.BrowserOpenURL('https://kition.ai/docs')
    await bridge.ShowNotification('Saved', 'All changes saved')
    await bridge.WindowAction('minimize')
    await bridge.OpenRuntimePath('logs')
    await bridge.ReadSecureValue('token')
    await bridge.DeleteSecureValue('token')
    await bridge.UpdatesSetAutoCheck(false)
    await bridge.InstanceSetSharing(false)
    await bridge.ProxyTest()
    expect(call.mock.calls).toEqual([
      ['open_external_url', { url: 'https://kition.ai' }],
      ['open_external_url', { url: 'https://kition.ai/docs' }],
      ['show_notification', { title: 'Saved', message: 'All changes saved' }],
      ['window_action', { action: 'minimize' }],
      ['open_runtime_path', { kind: 'logs' }],
      ['read_secure_value', { key: 'token' }],
      ['delete_secure_value', { key: 'token' }],
      ['updates_set_auto_check', { enabled: false }],
      ['instance_set_sharing', { enabled: false }],
      ['proxy_test', { payload: null }],
    ])
  })

  it('sends a file for a chosen place as the raw body, its token in a header', async () => {
    const call = vi.fn().mockResolvedValue(true)
    const bridge = createTauriBridge(globals, call)
    const bytes = new Uint8Array([37, 80, 68, 70])

    await expect(bridge.WriteChosenFile('token-1', bytes)).resolves.toBe(true)
    expect(call).toHaveBeenCalledWith('write_chosen_file', bytes, { headers: { 'kition-chosen-file': 'token-1' } })
  })

  it('sends an upload as raw pieces under its token, and takes a download as raw bytes', async () => {
    const answers: Record<string, unknown> = { begin_upload: 'token-1', write_upload: null, forget_upload: null, take_download: new ArrayBuffer(2) }
    const call = vi.fn(async (command: string) => answers[command])
    const bridge = createTauriBridge(globals, call)
    const piece = new Uint8Array([1, 2])
    expect(await bridge.BeginUpload()).toBe('token-1')
    await bridge.WriteUpload('token-1', piece)
    await bridge.ForgetUpload('token-1')
    expect((await bridge.TakeDownload('token-2')).byteLength).toBe(2)
    expect(call.mock.calls).toEqual([
      ['begin_upload', undefined],
      ['write_upload', piece, { headers: { 'kition-upload': 'token-1' } }],
      ['forget_upload', { token: 'token-1' }],
      ['take_download', { token: 'token-2' }],
    ])
  })

  it('sends a print job as the raw PDF, its settings in a header', async () => {
    const call = vi.fn().mockResolvedValue({ job: 'Home-12' })
    const bridge = createTauriBridge(globals, call)
    const bytes = new Uint8Array([37, 80, 68, 70])
    const job = { printer: 'Home', title: 'Q3 report', duplex: 'long-edge' }

    await expect(bridge.SubmitPrintJob(bytes, job)).resolves.toEqual({ job: 'Home-12' })
    expect(call).toHaveBeenCalledWith('submit_print_job', bytes, { headers: { 'kition-print-job': encodeURIComponent(JSON.stringify(job)) } })
  })

  it('sends a mail attachment as the raw body, the message in a header', async () => {
    const call = vi.fn().mockResolvedValue({ opened: true })
    const bridge = createTauriBridge(globals, call)
    const bytes = new Uint8Array([37, 80, 68, 70])
    const message = { name: 'Q3.pdf', subject: 'Q3', to: ['alice@example.com'] }

    await expect(bridge.SendMail(bytes, message)).resolves.toEqual({ opened: true })
    expect(call).toHaveBeenCalledWith('send_mail', bytes, { headers: { 'kition-mail': encodeURIComponent(JSON.stringify(message)) } })
  })

  it('turns native error strings into errors the renderer can match', async () => {
    const bridge = createTauriBridge(globals, vi.fn().mockRejectedValue('WORKSPACE_SAVE_CONFLICT'))

    await expect(bridge.WriteWorkspaceDocument({ path: 'a.md' })).rejects.toThrow('WORKSPACE_SAVE_CONFLICT')
  })

  it('delivers event payloads and stops after unsubscribe, even before listen resolves', async () => {
    let handler: ((event: { payload: unknown }) => void) | undefined
    const stop = vi.fn()
    let resolveListen: (value: () => void) => void = () => {}
    const subscribe = vi.fn((_event: string, next: (event: { payload: unknown }) => void) => {
      handler = next
      return new Promise<() => void>((resolve) => { resolveListen = resolve })
    })
    const bridge = createTauriBridge(globals, vi.fn(), subscribe)
    const received: unknown[] = []

    const unsubscribe = bridge.EventsOn(bridge.updatesEvent, (payload) => received.push(payload))
    handler?.({ payload: { phase: 'checking' } })
    unsubscribe()
    resolveListen(stop)
    await Promise.resolve()

    expect(subscribe).toHaveBeenCalledWith('desktop:updates:state', expect.any(Function))
    expect(received).toEqual([{ phase: 'checking' }])
    expect(stop).toHaveBeenCalled()
  })
})

describe('installTauriBridge', () => {
  it('only installs inside the Tauri shell', () => {
    installTauriBridge()
    expect(window.kitionDesktop).toBeUndefined()

    window.__KITION_DESKTOP__ = globals
    installTauriBridge()
    expect(window.kitionDesktop?.shell).toBe('tauri')
  })

  it('turns Save As off when the window loads, before any editor turns it on', () => {
    window.__KITION_DESKTOP__ = globals
    vi.mocked(invoke).mockClear()
    installTauriBridge()
    expect(invoke).toHaveBeenCalledWith('set_save_as_enabled', { enabled: false })
  })

  it('toggles devtools with F12 unless another handler took the key', () => {
    window.__KITION_DESKTOP__ = globals
    installTauriBridge()
    const windowAction = vi.mocked(invoke)
    windowAction.mockClear()

    const handled = new KeyboardEvent('keydown', { key: 'F12', cancelable: true })
    handled.preventDefault()
    document.dispatchEvent(handled)
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'F11', cancelable: true }))
    expect(windowAction).not.toHaveBeenCalled()

    const press = new KeyboardEvent('keydown', { key: 'F12', cancelable: true })
    document.dispatchEvent(press)
    expect(press.defaultPrevented).toBe(true)
    expect(windowAction).toHaveBeenCalledWith('window_action', { action: 'toggle-devtools' })
  })
})

describe('a Quit the shell asks the page about', () => {
  const answers = () => vi.mocked(invoke).mock.calls.filter(([command]) => command === 'answer_quit').map(([, answer]) => answer)
  const told = (question: number, answer: string) => ({ question, answer })

  /** Installs the bridge; answers how the shell asks its page question `number`. `waits` says whether the shell still wants an answer. */
  function page({ waits = () => true, waiting = null }: { waits?: (question: number, answer: string) => boolean; waiting?: number | null } = {}) {
    window.__KITION_DESKTOP__ = globals
    vi.mocked(listen).mockClear()
    vi.mocked(invoke).mockReset().mockImplementation((async (command: string, args?: { question: number; answer: string }) => {
      if (command === 'quit_page_runs') return waiting
      return command === 'answer_quit' ? waits(args!.question, args!.answer) : undefined
    }) as never)
    installTauriBridge()
    const heard = vi.mocked(listen).mock.calls.find(([event]) => event === 'desktop:menu')?.[1]
    return (question: number) => heard?.({ event: 'desktop:menu', id: 1, payload: { action: 'quit', question } })
  }

  afterEach(() => {
    stayInDesktop()
    vi.mocked(invoke).mockReset().mockResolvedValue(undefined)
  })

  it('is answered by its number: the page asks, and Kition stays when the person does', async () => {
    const withdraw = setDesktopLeaveGuard(async () => false)
    try {
      page()(4)
      await vi.waitFor(() => expect(answers()).toEqual([told(4, 'asking'), told(4, 'stay')]))
    } finally {
      withdraw()
    }
  })

  it('leaves when nothing keeps the window, and nothing in the page can be edited from then on', async () => {
    page()(1)
    await vi.waitFor(() => expect(answers()).toEqual([told(1, 'asking'), told(1, 'leave')]))
    expect(document.body.hasAttribute('inert')).toBe(true)
  })

  it('gives a Quit asked meanwhile the answer to the first, and asks the person once', async () => {
    let decide = (_: boolean) => {}
    const guard = vi.fn(() => new Promise<boolean>((resolve) => { decide = resolve }))
    const withdraw = setDesktopLeaveGuard(guard)
    try {
      const ask = page()
      ask(1)
      await vi.waitFor(() => expect(guard).toHaveBeenCalledOnce())
      ask(2)
      await vi.waitFor(() => expect(answers()).toEqual([told(1, 'asking'), told(2, 'asking')]))
      decide(true)
      await vi.waitFor(() => expect(answers()).toHaveLength(3))
      expect(answers()[2]).toEqual(told(2, 'leave'))
      expect(guard).toHaveBeenCalledOnce()
    } finally {
      withdraw()
    }
  })

  it('asks nothing for a Quit that no longer waits, and stays in use when it stopped waiting meanwhile', async () => {
    const guard = vi.fn(async () => true)
    const withdraw = setDesktopLeaveGuard(guard)
    try {
      const ask = page({ waits: (question, answer) => question === 2 && answer === 'asking' })
      ask(1)
      await vi.waitFor(() => expect(answers()).toEqual([told(1, 'asking')]))
      ask(2)
      await vi.waitFor(() => expect(answers()).toHaveLength(3))
      expect(guard).toHaveBeenCalledOnce()
      await vi.waitFor(() => expect(document.body.hasAttribute('inert')).toBe(false))
    } finally {
      withdraw()
    }
  })

  it('gives the page back when another window stays, by the number this one agreed to', async () => {
    const ask = page()
    const stays = (question: number) => {
      const heard = vi.mocked(listen).mock.calls.find(([event]) => event === 'desktop:menu')?.[1]
      heard?.({ event: 'desktop:menu', id: 2, payload: { action: 'quit-stays', question } })
    }
    const held = () => document.body.hasAttribute('inert')
    ask(1)
    await vi.waitFor(() => expect(answers()).toEqual([told(1, 'asking'), told(1, 'leave')]))
    stays(1)
    expect(held()).toBe(false)

    ask(2)
    await vi.waitFor(() => expect(answers()).toHaveLength(4))
    expect(held()).toBe(true)
    // The end of the round before comes late.
    stays(1)
    expect(held()).toBe(true)
    // Asked again while it is held: the number it agreed to last frees it.
    ask(3)
    await vi.waitFor(() => expect(answers()).toHaveLength(6))
    stays(2)
    expect(held()).toBe(true)
    stays(3)
    expect(held()).toBe(false)
  })

  it('is over for the page also when the news comes before the answer', async () => {
    window.__KITION_DESKTOP__ = globals
    vi.mocked(listen).mockClear()
    const heard = () => vi.mocked(listen).mock.calls.find(([event]) => event === 'desktop:menu')?.[1]
    vi.mocked(invoke).mockReset().mockImplementation((async (command: string, args?: { question: number; answer: string }) => {
      if (command === 'quit_page_runs') return null
      if (args?.answer === 'leave') heard()?.({ event: 'desktop:menu', id: 2, payload: { action: 'quit-stays', question: args.question } })
      return true
    }) as never)
    installTauriBridge()
    heard()?.({ event: 'desktop:menu', id: 1, payload: { action: 'quit', question: 5 } })
    await vi.waitFor(() => expect(answers()).toHaveLength(2))
    await Promise.resolve()
    expect(document.body.hasAttribute('inert')).toBe(false)
  })

  it('takes the Quit that waited for a page', async () => {
    page({ waiting: 7 })
    await vi.waitFor(() => expect(answers()).toEqual([told(7, 'asking'), told(7, 'leave')]))
  })
})

describe('what the shell sends the windows', () => {
  /** Tauri's own rule: one sent to a window reaches the listeners of that label and those without one. */
  function shell() {
    const listeners: Array<{ event: string; label?: string; handler: (event: never) => void }> = []
    vi.mocked(listen).mockReset().mockImplementation((async (event: string, handler: (event: never) => void, options?: { target?: string }) => {
      listeners.push({ event, label: options?.target, handler })
      return () => undefined
    }) as never)
    return (event: string, payload: unknown, label?: string) =>
      listeners
        .filter((listener) => listener.event === event && (!label || !listener.label || listener.label === label))
        .forEach(({ handler }) => handler({ event, id: 1, payload } as never))
  }

  afterEach(() => void vi.mocked(listen).mockReset().mockResolvedValue(() => undefined))

  it('is heard by the window it is for, and by every window when it is for all', async () => {
    const send = shell()
    const bridge = createTauriBridge(globals, vi.fn().mockResolvedValue(undefined))
    const heard: string[] = []
    bridge.EventsOn(bridge.documentExternalChangeEvent, () => heard.push('changed'))
    bridge.EventsOn(bridge.updatesEvent, () => heard.push('update'))
    await bridge.ListenForFileOpens(() => heard.push('files'))
    for (const label of ['main', 'workspace-2']) {
      send(bridge.documentExternalChangeEvent, {}, label)
      send('desktop:open-files', {}, label)
    }
    expect(heard).toEqual(['changed', 'files'])
    send(bridge.updatesEvent, {})
    expect(heard).toEqual(['changed', 'files', 'update'])
    for (const [, , options] of vi.mocked(listen).mock.calls) expect(options).toEqual({ target: 'workspace-2' })
  })
})

describe('isWindowDragTarget', () => {
  it('drags from macOS title regions but not from their controls', () => {
    document.body.innerHTML = `
      <div class="app-shell" data-desktop-platform="darwin">
        <header class="app-topbar"><span id="title">Title</span><button id="action">Go</button></header>
        <main><span id="body">Body</span></main>
      </div>
      <div class="app-shell" data-desktop-platform="win32">
        <header class="app-topbar"><span id="windows">Title</span></header>
      </div>`

    expect(isWindowDragTarget(document.getElementById('title'))).toBe(true)
    expect(isWindowDragTarget(document.getElementById('action'))).toBe(false)
    expect(isWindowDragTarget(document.getElementById('body'))).toBe(false)
    expect(isWindowDragTarget(document.getElementById('windows'))).toBe(false)
    expect(isWindowDragTarget(null)).toBe(false)
  })
})

describe('the menu bar', () => {
  it("names the menu's rows through set_menu_labels, in the renderer's words", async () => {
    const call = vi.fn().mockResolvedValue(undefined)
    const bridge = createTauriBridge(globals, call)
    await bridge.SetMenuLabels({ 'help.gettingStarted': 'Getting Started (2 of 6)', 'help.reopenOnboarding': 'Reopen Onboarding…' })
    expect(call).toHaveBeenCalledWith('set_menu_labels', { labels: { 'help.gettingStarted': 'Getting Started (2 of 6)', 'help.reopenOnboarding': 'Reopen Onboarding…' } })
  })

  it('turns Save As on and off, which the menu names with the other rows', async () => {
    const call = vi.fn().mockResolvedValue(undefined)
    const bridge = createTauriBridge(globals, call)
    await bridge.SetSaveAsEnabled(true)
    expect(call).toHaveBeenCalledWith('set_save_as_enabled', { enabled: true })
  })

  it('takes the Getting Started row chosen while no window was open through take_menu_action', async () => {
    const call = vi.fn().mockResolvedValue('help.reopenOnboarding')
    const bridge = createTauriBridge(globals, call)
    await expect(bridge.TakeMenuAction()).resolves.toBe('help.reopenOnboarding')
    expect(call).toHaveBeenCalledWith('take_menu_action', undefined)
  })
})

describe('Undo, Redo and Select All of the Edit menu', () => {
  /** Installs the bridge; answers how the shell sends its page a menu action. */
  function menu() {
    window.__KITION_DESKTOP__ = globals
    vi.mocked(listen).mockClear()
    installTauriBridge()
    const heard = vi.mocked(listen).mock.calls.filter(([event]) => event === 'desktop:menu').map(([, handler]) => handler)
    return (action: string) => heard.forEach((handler) => handler({ event: 'desktop:menu', id: 1, payload: { action } }))
  }

  it('reach the document open in a kit as the key each row shows, once', () => {
    const frame = document.body.appendChild(document.createElement('iframe'))
    const pressed: string[] = []
    frame.contentWindow!.addEventListener('keydown', (event) => {
      pressed.push(`${event.metaKey ? 'Cmd+' : ''}${event.shiftKey ? 'Shift+' : ''}${event.code}`)
      event.preventDefault()
    })
    frame.focus()
    const choose = menu()
    for (const action of ['edit.undo', 'edit.redo', 'edit.selectAll', 'file.saveAs']) choose(action)
    expect(pressed).toEqual(['Cmd+KeyZ', 'Cmd+Shift+KeyZ', 'Cmd+KeyA'])
  })
})
