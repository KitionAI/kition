import {
  ArrowUpIcon as ArrowUp, CheckIcon as Check, FolderIcon as Folder, ListPlusIcon as ListPlus,
  SquareIcon as Square,
} from '@kition/tessera/icons/react'
import type { ClipboardEvent as ReactClipboardEvent, KeyboardEvent as ReactKeyboardEvent } from 'react'
import { useEffect, useMemo, useRef, useState } from 'react'
import { COMPOSER_FOCUS_EVENT, takeComposerFocusRequest } from '@/features/agent/lib/composerFocus'
import { useTranslation } from 'react-i18next'

import { cn } from '@/lib/cn'
import {
  Button, SuggestionList, Textarea,
  type ListRow, type SuggestionListHandle,
} from '@kition/tessera/ui'
import type { AgentId, AgentLocalSource, AgentStatus } from '@/api/agent'
import { AgentContextAddMenu } from '@/features/agent/components/AgentContextAddMenu'
import { AgentComposerContext } from '@/features/agent/components/AgentComposerContext'
import { AgentModelControl } from '@/features/agent/components/AgentModelControl'
import { useAgentSwitchConfirm } from '@/features/agent/components/AgentSwitchConfirm'
import { AgentComposerHelp, AgentComposerOverflow, AgentSlashMenu, useNarrowComposer } from '@/features/agent/components/AgentComposerMenus'
import { agentDocumentIcon } from '@/features/agent/components/agentDocumentIcon'
import type { KitionAccountStatus } from '@/features/account/hooks/useKitionAccount'
import { hostedAccountAction } from '@/features/agent/lib/hostedAccountAction'
import type { AgentModelOption } from '@/features/agent/lib/agentConfig'
import { agentTakesWriteMode } from '@/features/agent/lib/agentCapabilities'
import { setAgentKitEditMode, useAgentKitEditMode } from '@/features/agent/lib/agentKitEditMode'
import { readRecentAgentMentions, rememberRecentAgentMention } from '@/features/agent/lib/agentComposerStore'
import {
  AGENT_PASTED_TEXT_LIMIT, groupAgentMentions, type AgentMentionGroup, type AgentPastedText,
} from '@/features/agent/lib/agentComposerInput'
import {
  findAgentSlashQuery, matchAgentSlashCommands, type AgentSlashCommandId,
} from '@/features/agent/lib/agentSlashCommands'
import {
  findAgentMentionQuery,
  resolveAgentMentionDocumentPath,
  searchAgentMentionableDocuments,
  stripAgentDocumentMentions,
  type AgentMentionableDocument,
} from '@/features/agent/lib/documentMentions'

const MENTION_GROUPS: readonly AgentMentionGroup[] = ['current', 'open', 'recent', 'workspace']

type AgentAiComposerProps = {
  busy: boolean
  canSend: boolean
  /** The agent works and the composer has a message to queue. */
  canQueue?: boolean
  compact?: boolean
  currentDocumentPath?: string
  /** The chat's documents, shown as chips: the open document (unless taken out) and the attached ones. */
  documentContextPaths?: string[]
  /**
   * The documents added to the chat on purpose, which the @ menu and + mark as attached. The open document
   * joins `documentContextPaths` by itself and can still be added on purpose.
   */
  attachedDocumentPaths: string[]
  /** The documents open in the workspace's tabs (the @ menu's Open documents). */
  openDocumentPaths?: string[]
  draft: string
  pastedTexts?: AgentPastedText[]
  localSources?: AgentLocalSource[]
  mentionableDocuments: AgentMentionableDocument[]
  modelOptions: AgentModelOption[]
  needsModelConfig: boolean
  /** The AI choice shows above and offers every way to set AI up, so the row has no set-up button of its own. */
  setupAbove?: boolean
  hostedAccountStatus?: KitionAccountStatus
  selectedModelKey: string
  /** Kition Agent and the agents on this computer. */
  agents?: AgentStatus[]
  agentId?: AgentId
  /** The conversation stays with its agent. */
  agentLocked?: boolean
  /** The chat carries a conversation branched from another chat, which switching agents leaves behind. */
  branched?: boolean
  /** The Kition credits left, while Kition Agent answers on a Kition Cloud model. */
  kitionCredits?: number
  onAgentChange?: (id: AgentId) => void
  onInstallAgent?: (agent: AgentStatus) => void
  onConfigureModel: () => void
  onHostedAccountConnect?: () => void
  onHostedAccountCancel?: () => void
  onHostedAccountBilling?: () => void
  onDraftChange: (value: string) => void
  onPasteText?: (text: string) => void
  onRemovePastedText?: (id: string) => void
  onAddLocalSource?: () => void
  onImportFiles?: (files: File[]) => Promise<string[]>
  onOpenPath?: (path: string) => void
  onAddDocumentContext?: (path: string) => void
  onRemoveDocumentContext?: (path: string) => void
  onRemoveLocalSource?: (sourceId: string) => void
  onKeyDown: (event: ReactKeyboardEvent<HTMLTextAreaElement>) => void
  onModelChange: (value: string) => void
  onSend: () => void
  onQueue?: () => void
  onStop: () => void
  /** `/new`: a new chat. */
  onNewChat?: () => void
  /** `/history`: the chat history. */
  onOpenHistory?: () => void
  /** `/compare`: compares the latest changes the agent made; absent while there are none. */
  onCompare?: () => void
}

export function AgentAiComposer({
  busy,
  canSend,
  canQueue = false,
  compact = false,
  currentDocumentPath = '',
  documentContextPaths = [],
  attachedDocumentPaths: attachedDocumentPathList,
  openDocumentPaths = [],
  draft,
  pastedTexts = [],
  localSources = [],
  mentionableDocuments,
  modelOptions,
  needsModelConfig,
  setupAbove = false,
  hostedAccountStatus,
  selectedModelKey,
  agents = [],
  agentId = 'kition',
  agentLocked = false,
  branched = false,
  kitionCredits,
  onAgentChange,
  onInstallAgent,
  onConfigureModel,
  onHostedAccountConnect,
  onHostedAccountCancel,
  onHostedAccountBilling,
  onDraftChange,
  onPasteText,
  onRemovePastedText,
  onAddLocalSource,
  onImportFiles,
  onOpenPath,
  onAddDocumentContext,
  onRemoveDocumentContext,
  onRemoveLocalSource,
  onKeyDown,
  onModelChange,
  onSend,
  onQueue,
  onStop,
  onNewChat,
  onOpenHistory,
  onCompare,
}: AgentAiComposerProps) {
  const { t } = useTranslation('agent')
  const external = agentId !== 'kition'
  // With the credits used up, the banner above the composer offers the top-up.
  const accountAction = setupAbove || hostedAccountStatus === 'credits_empty' ? null : hostedAccountAction(hostedAccountStatus)
  // An agent on this computer edits documents live only.
  const writeModeShown = agentTakesWriteMode(agentId, agents)
  const editMode = useAgentKitEditMode()
  const [rootElement, setRootElement] = useState<HTMLDivElement | null>(null)
  const narrow = useNarrowComposer(rootElement)
  const [overflowOpen, setOverflowOpen] = useState(false)
  const [modelMenuOpen, setModelMenuOpen] = useState(false)
  const [helpOpen, setHelpOpen] = useState(false)
  const [mentionMenuDismissed, setMentionMenuDismissed] = useState(false)
  const [slashMenuDismissed, setSlashMenuDismissed] = useState(false)
  const [activeSlash, setActiveSlash] = useState<string>('')
  // Where the caret is, as the person last moved it; the draft's end until then.
  const [caret, setCaret] = useState<number | null>(null)
  const [imageLabels, setImageLabels] = useState<Record<string, string>>({})
  const [recentPaths] = useState(() => new Set(readRecentAgentMentions()))
  const textareaRef = useRef<HTMLTextAreaElement | null>(null)
  const mentionListRef = useRef<SuggestionListHandle | null>(null)
  const visibleDraft = stripAgentDocumentMentions(draft)
  const hasContext = documentContextPaths.length > 0 || localSources.length > 0 || pastedTexts.length > 0
  // What switching agents would leave behind: a typed message, a pasted text, a local source, a document attached
  // beyond the open one (which follows the person anyway), or a branched conversation.
  const agentSwitch = useAgentSwitchConfirm({
    agentId,
    agents,
    locked: agentLocked,
    busy,
    hasContent: draft.trim().length > 0 || localSources.length > 0 || pastedTexts.length > 0 || branched
      || documentContextPaths.some((path) => path !== currentDocumentPath),
    onAgentChange,
    onCancel: () => textareaRef.current?.focus(),
  })
  useEffect(() => {
    const textarea = textareaRef.current
    if (!textarea) return
    textarea.style.height = '0px'
    const minimumHeight = (compact ? 72 : 96) - (hasContext ? 24 : 0)
    textarea.style.height = `${Math.min(240, Math.max(minimumHeight, textarea.scrollHeight))}px`
  }, [visibleDraft, compact, hasContext])
  const documentsByPath = new Map(
    mentionableDocuments.map((document) => [document.path, document]),
  )
  const resolvedCurrentDocumentPath = resolveAgentMentionDocumentPath(
    mentionableDocuments,
    currentDocumentPath,
  )
  const resolvedContextDocumentPaths = documentContextPaths.map((path) => (
    resolveAgentMentionDocumentPath(mentionableDocuments, path)
  ))
  const attachedDocumentPaths = new Set(attachedDocumentPathList.map((path) => (
    resolveAgentMentionDocumentPath(mentionableDocuments, path)
  )))
  const contextDocuments = documentContextPaths.map((path, index) => {
    const resolvedPath = resolvedContextDocumentPaths[index]
    return {
      path,
      kind: documentsByPath.get(resolvedPath)?.kind,
      label: imageLabels[path],
      current: Boolean(
        resolvedCurrentDocumentPath && resolvedPath === resolvedCurrentDocumentPath,
      ),
    }
  })
  const currentDocument = documentsByPath.get(resolvedCurrentDocumentPath)
  useEffect(() => {
    function focus() {
      requestAnimationFrame(() => {
        const el = textareaRef.current
        if (!el) return
        el.focus()
        const end = el.value.length
        el.setSelectionRange(end, end)
      })
    }
    function handle() {
      takeComposerFocusRequest()
      focus()
    }
    // Asked for before this box was here: the panel was closed, or its chat was still being made.
    if (takeComposerFocusRequest()) focus()
    window.addEventListener(COMPOSER_FOCUS_EVENT, handle)
    return () => {
      window.removeEventListener(COMPOSER_FOCUS_EVENT, handle)
    }
  }, [])

  // Slash commands: the whole message is `/` and a command's first letters.
  const slashQuery = findAgentSlashQuery(visibleDraft)
  const slashCommands = slashQuery === null
    ? []
    : matchAgentSlashCommands(slashQuery, { draftMode: writeModeShown, models: !external })
  const slashMenuOpen = slashQuery !== null && !slashMenuDismissed && slashCommands.length > 0
  const highlightedSlash = slashCommands.includes(activeSlash as AgentSlashCommandId)
    ? activeSlash as AgentSlashCommandId
    : slashCommands[0]

  useEffect(() => {
    setSlashMenuDismissed(false)
    setActiveSlash('')
  }, [slashQuery])

  const mentionQuery = slashMenuOpen ? null : findAgentMentionQuery(
    visibleDraft,
    caret === null ? visibleDraft.length : Math.min(caret, visibleDraft.length),
  )
  const matchingMentions = useMemo(
    () => mentionQuery
      ? searchAgentMentionableDocuments({
          documents: mentionableDocuments,
          query: mentionQuery.query,
          currentDocumentPath,
          contextPaths: documentContextPaths,
        })
      : [],
    [currentDocumentPath, documentContextPaths, mentionQuery?.query, mentionableDocuments],
  )
  const mentionMenuOpen = Boolean(mentionQuery && !mentionMenuDismissed)
  const mentionRows = useMemo<ListRow[]>(() => {
    if (!mentionMenuOpen) return []
    const visible = matchingMentions.slice(0, mentionQuery?.query.trim() ? 50 : 16)
    const openPaths = new Set(openDocumentPaths.map((path) => resolveAgentMentionDocumentPath(mentionableDocuments, path)))
    return groupAgentMentions({
      documents: visible,
      currentPath: resolvedCurrentDocumentPath,
      openPaths,
      recentPaths,
    }).map(({ document, group }) => {
      const attached = attachedDocumentPaths.has(document.path)
      const current = document.path === resolvedCurrentDocumentPath
      return {
        key: document.path,
        label: document.title,
        text: document.title,
        description: document.path,
        icon: document.kind === 'folder' ? Folder : agentDocumentIcon(document.path),
        group,
        disabled: attached,
        className: cn('agent-mention-menu__item', attached && 'is-attached'),
        data: { 'mention-path': document.path },
        trailing: current || attached ? (
          <>
            {current ? <small className="agent-mention-menu__badge">{t('analysisWorkspace.current')}</small> : null}
            {attached ? (
              <span className="agent-mention-menu__attached">
                <Check className="size-3" aria-hidden="true" />
                {t('mentions.attached')}
              </span>
            ) : null}
          </>
        ) : undefined,
      }
    })
    // attachedDocumentPaths is derived from attachedDocumentPathList.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [attachedDocumentPathList, matchingMentions, mentionMenuOpen, mentionQuery?.query, mentionableDocuments, openDocumentPaths, recentPaths, resolvedCurrentDocumentPath, t])
  const mentionGroups = useMemo(() => MENTION_GROUPS
    .filter((group) => mentionRows.some((row) => row.group === group))
    .map((group) => ({ key: group, label: t(`mentions.groups.${group}`) })), [mentionRows, t])

  useEffect(() => {
    setMentionMenuDismissed(false)
  }, [mentionQuery?.query])

  function focusTextarea(caret?: number) {
    window.requestAnimationFrame(() => {
      const textarea = textareaRef.current
      if (!textarea) return
      textarea.focus()
      if (caret !== undefined) textarea.setSelectionRange(caret, caret)
    })
  }

  function selectMention(path: string) {
    if (!mentionQuery) {
      return
    }
    if (attachedDocumentPaths.has(path)) {
      return
    }
    const head = visibleDraft.slice(0, mentionQuery.start)
    const rawTail = visibleDraft.slice(mentionQuery.end)
    const tail = /\s$/.test(head) && /^\s/.test(rawTail)
      ? rawTail.replace(/^\s+/, '')
      : rawTail
    const nextVisibleDraft = `${head}${tail}`
    onDraftChange(nextVisibleDraft)
    onAddDocumentContext?.(path)
    rememberRecentAgentMention(path)
    focusTextarea(head.length)
  }

  function runSlashCommand(id: AgentSlashCommandId) {
    onDraftChange('')
    switch (id) {
      case 'new':
        onNewChat?.()
        return
      case 'history':
        onOpenHistory?.()
        return
      case 'model':
        setModelMenuOpen(true)
        return
      case 'draft':
        setAgentKitEditMode(editMode === 'draft' ? 'live' : 'draft')
        focusTextarea()
        return
      case 'compare':
        onCompare?.()
        return
      case 'help':
        setHelpOpen(true)
        focusTextarea()
    }
  }

  async function handleImportedFiles(files: File[], options: { pastedImages?: boolean } = {}) {
    if (!onImportFiles || !files.length) {
      return
    }
    const importedPaths = await onImportFiles(files)
    if (!importedPaths.length) {
      return
    }
    if (options.pastedImages) {
      setImageLabels((current) => {
        const next = { ...current }
        let number = Object.keys(current).length
        for (const path of importedPaths) {
          if (next[path]) continue
          number += 1
          next[path] = t('composer.imageLabel', { number })
        }
        return next
      })
    }
    importedPaths.forEach((path) => onAddDocumentContext?.(path))
    focusTextarea()
  }

  function handlePaste(event: ReactClipboardEvent<HTMLTextAreaElement>) {
    const files = Array.from(event.clipboardData?.files || [])
    if (files.length) {
      if (!onImportFiles) return
      event.preventDefault()
      void handleImportedFiles(files, { pastedImages: files.every((file) => file.type.startsWith('image/')) })
      return
    }
    const text = event.clipboardData?.getData('text/plain') || ''
    if (onPasteText && text.length > AGENT_PASTED_TEXT_LIMIT) {
      event.preventDefault()
      onPasteText(text)
    }
  }

  function requestDocumentReference() {
    const spacer = visibleDraft && !/\s$/.test(visibleDraft) ? ' ' : ''
    const nextVisibleDraft = `${visibleDraft}${spacer}@`
    onDraftChange(nextVisibleDraft)
    focusTextarea(nextVisibleDraft.length)
  }

  function handleKeyDown(event: ReactKeyboardEvent<HTMLTextAreaElement>) {
    const nativeEvent = event.nativeEvent as KeyboardEvent
    // Keys that pick a candidate of an input method are the input method's.
    if (nativeEvent.isComposing || nativeEvent.keyCode === 229) {
      return
    }
    if (slashMenuOpen && highlightedSlash) {
      const index = slashCommands.indexOf(highlightedSlash)
      if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
        event.preventDefault()
        const step = event.key === 'ArrowDown' ? 1 : -1
        setActiveSlash(slashCommands[(index + step + slashCommands.length) % slashCommands.length])
        return
      }
      if ((event.key === 'Enter' && !event.shiftKey) || event.key === 'Tab') {
        event.preventDefault()
        runSlashCommand(highlightedSlash)
        return
      }
      if (event.key === 'Escape') {
        event.preventDefault()
        setSlashMenuDismissed(true)
        return
      }
    }
    if (mentionMenuOpen && mentionListRef.current?.handleKey(event)) {
      return
    }
    if (helpOpen && event.key === 'Escape') {
      event.preventDefault()
      setHelpOpen(false)
      return
    }
    onKeyDown(event)
  }

  // The write mode is changed rarely: it lives in "…", never in the footer row. A narrow composer
  // moves the account action there too.
  const showAccountInline = Boolean(accountAction) && !narrow
  const overflowShown = writeModeShown || (narrow && Boolean(accountAction))
  const runAccountAction = accountAction?.run === 'billing'
    ? onHostedAccountBilling
    : accountAction?.run === 'cancel'
      ? onHostedAccountCancel
      : onHostedAccountConnect
  const accountButton = accountAction ? (
    <button
      type="button"
      className="agent-ai-configure"
      onClick={() => {
        setOverflowOpen(false)
        runAccountAction?.()
      }}
      disabled={accountAction.disabled}
      data-testid="agent-composer-kition-account"
    >
      {t(`emptyState.kitionAccount.${accountAction.label}`)}
    </button>
  ) : null

  return (
    <div
      ref={setRootElement}
      className={cn('agent-ai-composer', compact && 'is-compact', hasContext && 'has-context', narrow && 'is-narrow')}
      data-narrow={narrow || undefined}
    >
      <AgentComposerContext
        documents={contextDocuments}
        sources={localSources}
        pasted={pastedTexts}
        onOpenPath={onOpenPath}
        onRemoveDocument={(path) => {
          onRemoveDocumentContext?.(path)
          textareaRef.current?.focus()
        }}
        onRemoveSource={onRemoveLocalSource ? (id) => {
          onRemoveLocalSource(id)
          textareaRef.current?.focus()
        } : undefined}
        onRemovePasted={onRemovePastedText ? (id) => {
          onRemovePastedText(id)
          textareaRef.current?.focus()
        } : undefined}
      />
      <Textarea
        className="agent-ai-draft"
        ref={textareaRef}
        value={visibleDraft}
        onChange={(event) => {
          setCaret(event.target.selectionStart)
          onDraftChange(event.target.value)
        }}
        onSelect={(event) => setCaret(event.currentTarget.selectionStart)}
        onDragOver={onImportFiles ? (event) => {
          if (event.dataTransfer?.types?.includes('Files')) {
            event.preventDefault()
            event.dataTransfer.dropEffect = 'copy'
          }
        } : undefined}
        onDrop={onImportFiles ? (event) => {
          const files = Array.from(event.dataTransfer?.files || [])
          if (!files.length) {
            return
          }
          event.preventDefault()
          void handleImportedFiles(files)
        } : undefined}
        onPaste={handlePaste}
        onKeyDown={handleKeyDown}
        placeholder={t('composer.placeholder')}
        aria-label={t('composer.label')}
        data-testid="agent-composer-input"
      />
      {slashMenuOpen && highlightedSlash ? (
        <AgentSlashMenu
          commands={slashCommands}
          active={highlightedSlash}
          editMode={editMode}
          canCompare={Boolean(onCompare)}
          onActiveChange={setActiveSlash}
          onRun={runSlashCommand}
        />
      ) : null}
      {mentionMenuOpen ? (
        <div
          className="agent-mention-menu"
          data-testid="agent-mention-menu"
          // A press picks the document at once, before the message box could lose the caret.
          onMouseDown={(event) => {
            const row = (event.target as HTMLElement).closest<HTMLElement>('[data-mention-path]')
            if (!row || row.getAttribute('aria-disabled') === 'true') return
            event.preventDefault()
            selectMention(row.dataset.mentionPath || '')
          }}
        >
          <div className="agent-mention-menu__header">
            {mentionQuery?.query.trim()
              ? t('mentions.resultCount', { count: matchingMentions.length })
              : t('mentions.searchHint')}
          </div>
          <SuggestionList
            rows={mentionRows}
            groups={mentionGroups}
            label={t('mentions.label')}
            handle={mentionListRef}
            resetKey={mentionQuery?.query}
            onActivate={(path) => selectMention(path)}
            onClose={() => setMentionMenuDismissed(true)}
            maxHeight="18rem"
            className="agent-mention-menu__list"
            testId="agent-mention-list"
            empty={<div className="agent-mention-menu__empty">{t('mentions.noMatches')}</div>}
          />
        </div>
      ) : null}
      {helpOpen ? <AgentComposerHelp onClose={() => setHelpOpen(false)} /> : null}
      <div className="agent-ai-footer">
        <AgentContextAddMenu
          currentDocumentTitle={currentDocument?.title}
          currentDocumentAttached={Boolean(
            resolvedCurrentDocumentPath && attachedDocumentPaths.has(resolvedCurrentDocumentPath),
          )}
          localSourceCount={localSources.length}
          onAddCurrentDocument={currentDocument && onAddDocumentContext
            ? () => {
                onAddDocumentContext(currentDocument.path)
                rememberRecentAgentMention(currentDocument.path)
              }
            : undefined}
          onAddLocalSource={onAddLocalSource}
          onRequestDocumentReference={requestDocumentReference}
        />
        <AgentModelControl
          agents={agents}
          agentId={agentId}
          locked={agentLocked}
          disabled={busy}
          modelOptions={modelOptions}
          selectedModelKey={selectedModelKey}
          needsModelConfig={needsModelConfig}
          kitionCredits={kitionCredits}
          open={modelMenuOpen}
          onOpenChange={setModelMenuOpen}
          onAgentChange={agentSwitch.request}
          onInstallAgent={onInstallAgent}
          onModelChange={onModelChange}
          onConfigureModel={onConfigureModel}
        />
        {/* With no model set up, sending is off: the one primary action opens the model settings. */}
        {needsModelConfig && !setupAbove ? (
          <Button size="sm" variant="primary" className="agent-ai-configure-model" onClick={onConfigureModel} data-testid="agent-composer-configure">
            {t('emptyState.needsModelConfig.label')}
          </Button>
        ) : null}
        {showAccountInline ? accountButton : null}
        {overflowShown ? (
          <AgentComposerOverflow writeMode={writeModeShown} open={overflowOpen} onOpenChange={setOverflowOpen}>
            {showAccountInline ? null : accountButton}
          </AgentComposerOverflow>
        ) : null}
        {busy && canQueue && onQueue ? (
          <button
            type="button"
            className="agent-ai-queue"
            aria-label={t('composer.queue')}
            title={`${t('composer.queue')} (${t('composer.help.keys.enter')})`}
            onClick={onQueue}
            data-testid="agent-composer-queue"
          >
            <ListPlus className="size-4" aria-hidden="true" />
          </button>
        ) : null}
        <button
          type="button"
          className={cn('agent-ai-send', busy && 'is-stop')}
          aria-label={busy ? t('composer.stop') : t('composer.send')}
          title={busy ? `${t('composer.stop')} (${t('composer.help.keys.escape')})` : t('composer.send')}
          onClick={busy ? onStop : onSend}
          disabled={busy ? false : (!canSend || needsModelConfig)}
        >
          {busy ? <Square className="size-3.5 fill-current" aria-hidden="true" /> : <ArrowUp className="size-4" aria-hidden="true" />}
        </button>
      </div>
      {agentSwitch.line}
    </div>
  )
}
