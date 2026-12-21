import { ChevronsRightIcon as ChevronsRight, RotateCcwClockIcon as History, PlusIcon as Plus, SparklesIcon as Sparkles, XIcon as X } from '@kition/tessera/icons/react'
import { useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { IconButton } from '@kition/tessera/ui'
import { useTranslation } from 'react-i18next'
import type { AgentSession } from '@/api/agent'
import { WorkspaceAgentHistory, type AgentChatHistoryModel } from '@/features/workspace/components/WorkspaceAgentHistory'
import { WorkspaceTabContextMenu, type WorkspaceTabContextMenuItem } from '@/features/workspace/components/WorkspaceTabContextMenu'
import { cn } from '@/lib/cn'

export function WorkspaceAgentTabBar({
  portal,
  open,
  showOpenButton = true,
  activeSessionId,
  sessions,
  openSessions,
  historyOpen,
  onToggleOpen,
  onCreateSession,
  onCloseSession,
  onCloseOtherSessions,
  onCloseAllSessions,
  onCloseLeftSessions,
  onCloseRightSessions,
  onCopySessionRef,
  onSelectSession,
  onToggleHistory,
  chats,
}: {
  portal: HTMLElement | null
  open: boolean
  /** Whether Open AI Chat shows while the pane is closed (not beside a kit editor's own Ask Agent). */
  showOpenButton?: boolean
  activeSessionId: number | null
  sessions: AgentSession[]
  openSessions: AgentSession[]
  historyOpen: boolean
  onToggleOpen: () => void
  onCreateSession: () => void
  onCloseSession: (session: AgentSession) => void
  onCloseOtherSessions?: (session: AgentSession) => void
  onCloseAllSessions?: () => void
  onCloseLeftSessions?: (session: AgentSession) => void
  onCloseRightSessions?: (session: AgentSession) => void
  onCopySessionRef?: (session: AgentSession) => void
  onSelectSession: (session: AgentSession) => void
  onToggleHistory: () => void
  /** Titles, pins, the search of messages, Rename and Delete of the chats (`useAgentChatIndex`). */
  chats: AgentChatHistoryModel
}) {
  const { t } = useTranslation('workspace')
  const [contextMenu, setContextMenu] = useState<{ sessionId: number; x: number; y: number } | null>(null)
  const tabsCleanupRef = useRef<(() => void) | null>(null)
  const tabTitle = (session: AgentSession) => chats.titleOf(session) || t('agentTabs.newChatTitle')

  const tabsRef = (node: HTMLDivElement | null) => {
    tabsCleanupRef.current?.()
    tabsCleanupRef.current = null
    if (!node) {
      return
    }

    function handleWheel(event: WheelEvent) {
      if (event.ctrlKey || Math.abs(event.deltaX) >= Math.abs(event.deltaY)) {
        return
      }
      if (node.scrollWidth <= node.clientWidth) {
        return
      }
      event.preventDefault()
      node.scrollLeft += event.deltaY
    }

    node.addEventListener('wheel', handleWheel, { passive: false })
    tabsCleanupRef.current = () => node.removeEventListener('wheel', handleWheel)
  }

  if (!portal) {
    return null
  }

  // The tab Tab reaches: the active chat's, else the first. The others are reached with the arrow keys.
  const focusableTabId = openSessions.some((session) => session.id === activeSessionId)
    ? activeSessionId
    : openSessions[0]?.id ?? null

  /** ← and → move to the chat before or after (round), Home and End to the first and last; the chat moved to opens. */
  function moveBetweenTabs(event: React.KeyboardEvent<HTMLElement>, sessionId: number) {
    const index = openSessions.findIndex((session) => session.id === sessionId)
    const last = openSessions.length - 1
    const next = {
      ArrowLeft: index <= 0 ? last : index - 1,
      ArrowRight: index >= last ? 0 : index + 1,
      Home: 0,
      End: last,
    }[event.key]
    if (next === undefined || index < 0) return
    event.preventDefault()
    const target = openSessions[next]
    onSelectSession(target)
    event.currentTarget.closest('[role="tablist"]')?.querySelector<HTMLElement>(`[data-session-id="${target.id}"]`)?.focus()
  }

  function openContextMenu(event: React.MouseEvent, sessionId: number) {
    event.preventDefault()
    event.stopPropagation()
    setContextMenu({ sessionId, x: event.clientX, y: event.clientY })
  }

  function buildContextMenuItems(sessionId: number): WorkspaceTabContextMenuItem[] {
    const session = openSessions.find((item) => item.id === sessionId)
    if (!session) {
      return []
    }
    const index = openSessions.findIndex((item) => item.id === sessionId)
    const hasLeft = index > 0
    const hasRight = index >= 0 && index < openSessions.length - 1
    const hasOthers = openSessions.length > 1
    return [
      {
        key: 'close',
        label: t('tabs.close'),
        onSelect: () => onCloseSession(session),
      },
      {
        key: 'close-others',
        label: t('tabs.closeOthers'),
        disabled: !hasOthers || !onCloseOtherSessions,
        onSelect: () => onCloseOtherSessions?.(session),
      },
      {
        key: 'close-all',
        label: t('tabs.closeAll'),
        disabled: !openSessions.length || !onCloseAllSessions,
        onSelect: () => onCloseAllSessions?.(),
      },
      {
        key: 'close-left',
        label: t('tabs.closeLeft'),
        disabled: !hasLeft || !onCloseLeftSessions,
        onSelect: () => onCloseLeftSessions?.(session),
      },
      {
        key: 'close-right',
        label: t('tabs.closeRight'),
        disabled: !hasRight || !onCloseRightSessions,
        onSelect: () => onCloseRightSessions?.(session),
      },
      { key: 'sep', label: '', separator: true },
      {
        key: 'copy-ref',
        label: t('tabs.copyReference'),
        disabled: !onCopySessionRef,
        onSelect: () => onCopySessionRef?.(session),
      },
    ]
  }

  if (!open) {
    if (!showOpenButton) return null
    return createPortal(
      <IconButton
        icon={Sparkles}
        size="sm"
        className="ml-auto"
        onClick={onToggleOpen}
        label={t('agentTabs.openChat')}
        data-testid="workspace-agent-open"
      />,
      portal,
    )
  }

  return createPortal(
    <div className="workspace-agent-topbar">
      <div className="workspace-agent-tabs" role="tablist" ref={tabsRef}>
        {openSessions.length ? (
          openSessions.map((session) => (
            <div
              key={session.id}
              className={cn(
                'workspace-agent-tab',
                activeSessionId === session.id && 'is-active',
              )}
              onContextMenu={(event) => openContextMenu(event, session.id)}
            >
              <button
                type="button"
                role="tab"
                aria-selected={activeSessionId === session.id}
                tabIndex={focusableTabId === session.id ? 0 : -1}
                data-session-id={session.id}
                className="workspace-agent-tab-label"
                title={tabTitle(session)}
                onClick={() => onSelectSession(session)}
                onKeyDown={(event) => moveBetweenTabs(event, session.id)}
              >
                {tabTitle(session)}
              </button>
              <button
                type="button"
                className="workspace-agent-tab-close"
                title={t('agentTabs.closeChat')}
                aria-label={t('agentTabs.closeChat')}
                onClick={(event) => {
                  event.stopPropagation()
                  onCloseSession(session)
                }}
              >
                <X className="size-3" />
              </button>
            </div>
          ))
        ) : (
          <span className="workspace-agent-tabs-empty">{t('agentTabs.emptyTitle')}</span>
        )}
      </div>
      <div className="workspace-agent-topbar-actions">
        <IconButton icon={Plus} size="sm" onClick={onCreateSession} label={t('agentTabs.newChat')} />
        <WorkspaceAgentHistory
          open={historyOpen}
          onOpenChange={(next) => { if (next !== historyOpen) onToggleHistory() }}
          sessions={sessions}
          activeSessionId={activeSessionId}
          chats={chats}
          onSelectSession={onSelectSession}
          anchor={(
            <IconButton
              icon={History}
              label={t('agentTabs.viewHistory')}
              size="sm"
              pressed={historyOpen}
              onClick={onToggleHistory}
              aria-expanded={historyOpen}
              aria-haspopup="dialog"
            />
          )}
        />
        <IconButton
          icon={ChevronsRight}
          size="sm"
          onClick={onToggleOpen}
          label={t('agentTabs.collapseChat')}
          data-testid="workspace-agent-collapse"
        />
      </div>

      {contextMenu ? (
        <WorkspaceTabContextMenu
          position={{ x: contextMenu.x, y: contextMenu.y }}
          items={buildContextMenuItems(contextMenu.sessionId)}
          onClose={() => setContextMenu(null)}
        />
      ) : null}
    </div>,
    portal,
  )
}
