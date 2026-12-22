import i18next from 'i18next'
import { useSyncExternalStore } from 'react'
import type { AgentSession } from '@/api/agent'
import { activeKitDocument, subscribeActiveKitDocument } from '@/features/kits/public'
import type { AgentChatHistoryModel } from '@/features/workspace/components/WorkspaceAgentHistory'
import { WorkspaceAgentTabBar } from '@/features/workspace/components/WorkspaceAgentTabBar'
import type { useWorkspaceAgentPanel } from '@/features/workspace/hooks/useWorkspaceAgentPanel'
import type { WorkspaceTab } from '@/features/workspace/lib/workspace'
import { selectItemsToClose, type CloseScope } from '@/features/workspace/state/closeScope'
import './WorkspaceAgentPane.css'

export type WorkspaceAgentPanelState = ReturnType<typeof useWorkspaceAgentPanel>

type WorkspaceAgentChromeProps = {
  /** Topbar slot the chat tab bar renders into. */
  portal: HTMLElement | null
  panel: WorkspaceAgentPanelState
  sessions: AgentSession[]
  /** The tab in front: a kit editor of it may offer Ask Agent itself. */
  activeWorkspaceTab?: WorkspaceTab
  /** The chats' titles, pins and search, with Rename and Delete (`useAgentChatIndex`). */
  chats: AgentChatHistoryModel
}

/** Text copied by "Copy reference" on a chat tab: its title, or its number while it has none. */
export function agentSessionReference(session: Pick<AgentSession, 'id' | 'title'>, title = session.title) {
  return title || i18next.t('agentTabs.reference', { ns: 'workspace', id: session.id })
}

/**
 * Whether the topbar shows Open AI Chat (✦) while the Agent's pane is closed: not while the tab in
 * front is a workspace file whose kit editor is open, since that editor's top bar has Ask Agent,
 * which opens the same pane (`KitFrame`'s `onOpenAgent`). `activeKitPath` is the kit editor shown
 * now (`activeKitDocument`); a kit that is still opening or failed to open has none, so ✦ stays.
 */
export function showsAgentLauncher(tab: WorkspaceTab | undefined, activeKitPath: string | null) {
  return !(tab?.type === 'file-viewer' && activeKitPath !== null && tab.path === activeKitPath)
}

const activeKitPath = () => activeKitDocument()?.path ?? null

/** The Agent's chrome outside its pane: the chat tab bar in the topbar, or its Open AI Chat button while the pane is closed. */
export function WorkspaceAgentChrome({ portal, panel, sessions, activeWorkspaceTab, chats }: WorkspaceAgentChromeProps) {
  const kitPath = useSyncExternalStore(subscribeActiveKitDocument, activeKitPath)
  const closeSessions = (sessionId: number | null, scope: CloseScope) =>
    panel.closeSessions(selectItemsToClose(panel.openSessions, sessionId, scope).map((session) => session.id))

  return (
    <WorkspaceAgentTabBar
      portal={portal}
      open={panel.open}
      showOpenButton={showsAgentLauncher(activeWorkspaceTab, kitPath)}
      activeSessionId={panel.activeSession?.id || null}
      sessions={sessions}
      openSessions={panel.openSessions}
      historyOpen={panel.historyOpen}
      onToggleOpen={panel.toggle}
      onCreateSession={() => void panel.createChat()}
      onCloseSession={(session) => panel.closeSessions([session.id])}
      onCloseOtherSessions={(session) => closeSessions(session.id, 'others')}
      onCloseAllSessions={() => closeSessions(null, 'all')}
      onCloseLeftSessions={(session) => closeSessions(session.id, 'left')}
      onCloseRightSessions={(session) => closeSessions(session.id, 'right')}
      onCopySessionRef={(session) => {
        if (typeof navigator !== 'undefined' && navigator.clipboard) {
          void navigator.clipboard.writeText(agentSessionReference(session, chats.titleOf(session)))
        }
      }}
      onSelectSession={(session) => panel.showSession(session.id)}
      onToggleHistory={() => panel.setHistoryOpen((current) => !current)}
      chats={chats}
    />
  )
}
