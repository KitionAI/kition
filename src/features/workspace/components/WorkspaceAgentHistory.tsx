import { BotIcon as Bot, PencilIcon as Pencil, PinIcon as Pin, PinOffIcon as PinOff, TrashIcon as Trash } from '@kition/tessera/icons/react'
import {
  Command, CommandGroup, CommandInput, CommandItem, CommandList, IconButton, Popover, PopoverAnchor, PopoverContent,
  RenameField, useDialogFocus,
} from '@kition/tessera/ui'
import {
  useEffect, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent, type MouseEvent, type ReactNode,
} from 'react'
import { useTranslation } from 'react-i18next'
import type { AgentSession } from '@/api/agent'
import {
  AgentMonogram, matchAgentChat, sessionAgentId, type AgentChatHighlight, type AgentChatIndex, type AgentChatMatch,
} from '@/features/agent/public'
import { formatRelativeWorkspaceTime } from '@/features/workspace/lib/workspace'
import { getCurrentLocale } from '@/i18n'
import { toEpochMs } from '@/lib/timestamps'
import type { ApiTimestamp } from '@/types'
import { cn } from '@/lib/cn'

/**
 * Keeps Tab and Shift+Tab inside the open history (Tessera's dialog focus), puts the focus in its
 * search field, and when it closes gives the focus back to the control pressed to open it (WebKit
 * gives a pressed button no focus, so the History button is found by the press), else to the one
 * that had it (the History button from the keyboard, the message box after /history).
 */
function HistoryFocusTrap({ children }: { children: ReactNode }) {
  const trap = useDialogFocus<HTMLDivElement>({ backToPressed: true })
  return <div ref={trap} className="contents">{children}</div>
}

/** What the history reads and does with the chats (`useAgentChatIndex`). */
export type AgentChatHistoryModel = Pick<
  AgentChatIndex, 'titleOf' | 'isPinned' | 'contentOf' | 'rename' | 'togglePin' | 'remove' | 'loadContent'
>

type GroupKey = 'pinned' | 'today' | 'week' | 'older'

const groupOrder: GroupKey[] = ['pinned', 'today', 'week', 'older']
const groupLabelKeys: Record<GroupKey, string> = {
  pinned: 'agentTabs.history.pinned',
  today: 'agentTabs.history.today',
  week: 'agentTabs.history.week',
  older: 'agentTabs.history.older',
}

function timeGroup(value: ApiTimestamp): GroupKey {
  const now = new Date()
  const today = new Date(now.getFullYear(), now.getMonth(), now.getDate())
  const weekStart = new Date(today)
  weekStart.setDate(weekStart.getDate() - 7)
  const date = new Date(toEpochMs(value))
  const day = new Date(date.getFullYear(), date.getMonth(), date.getDate())
  if (day.getTime() >= today.getTime()) return 'today'
  if (day.getTime() >= weekStart.getTime()) return 'week'
  return 'older'
}

function Highlighted({ value }: { value: AgentChatHighlight }) {
  return (
    <>
      {value.before}
      <mark className="workspace-agent-history-mark">{value.match}</mark>
      {value.after}
    </>
  )
}

type HistoryRow = { session: AgentSession; title: string; pinned: boolean; match: AgentChatMatch | null }

/** The rows by group, in the groups' order: the pinned chats, then by the day each was last used. */
function groupRows(rows: HistoryRow[]) {
  const byGroup = new Map<GroupKey, HistoryRow[]>()
  for (const row of rows) {
    const key = row.pinned ? 'pinned' : timeGroup(row.session.updated_at)
    byGroup.set(key, [...(byGroup.get(key) ?? []), row])
  }
  return groupOrder.flatMap((key) => {
    const items = byGroup.get(key)
    return items?.length ? [{ key, items }] : []
  })
}

/**
 * AI Chat's history, beside the topbar's history button: a search over the chats' titles and messages (the match
 * highlighted, with the words around it when it is in a message), the pinned chats first and then by day, and on
 * each row the agent, the title, the document the chat was about and when it was last used, with Pin, Rename and
 * Delete. Enter or a click opens the chat; Esc ends a rename first, then closes the history.
 */
export function WorkspaceAgentHistory({
  open,
  onOpenChange,
  anchor,
  sessions,
  activeSessionId,
  chats,
  onSelectSession,
}: {
  open: boolean
  onOpenChange: (open: boolean) => void
  /** The history button the popover opens beside. */
  anchor: ReactNode
  sessions: AgentSession[]
  activeSessionId: number | null
  chats: AgentChatHistoryModel
  onSelectSession: (session: AgentSession) => void
}) {
  const { t } = useTranslation('workspace')
  const [query, setQuery] = useState('')
  const [renaming, setRenaming] = useState<{ id: number; text: string } | null>(null)
  const inputRef = useRef<HTMLInputElement | null>(null)
  const popoverRef = useRef<HTMLDivElement | null>(null)
  // The row action whose press may remove or move its row (Pin, Delete): the focus is found again after it.
  const refocusRef = useRef<{ sessionId: number; testId: string } | null>(null)
  // Tessera notes the presses from now on, so the press that first opens the history already counts (HistoryFocusTrap).
  useDialogFocus({ backToPressed: true, enabled: false })
  // The chats whose log could not be read: not read again while the history stays open.
  const failedReadsRef = useRef(new Set<number>())
  const searching = query.trim().length > 0
  const untitled = t('agentTabs.newChatTitle')
  const locale = getCurrentLocale()
  const { loadContent } = chats

  useEffect(() => {
    if (open) return
    setQuery('')
    setRenaming(null)
    failedReadsRef.current = new Set()
    refocusRef.current = null
  }, [open])

  // A Pin moves its row into another group and a Delete takes it out: when the focus was on the pressed button and
  // went with it, it goes to that chat's button again, else (the chat is gone) to the search field.
  useLayoutEffect(() => {
    const wanted = refocusRef.current
    const popover = popoverRef.current
    if (!wanted || !popover) return
    refocusRef.current = null
    if (popover.contains(document.activeElement)) return
    const again = popover.querySelector<HTMLElement>(`[data-session-id="${wanted.sessionId}"] [data-testid="${wanted.testId}"]`)
    ;(again ?? inputRef.current)?.focus()
  })

  // The messages of chats not read yet are read once a search starts, and no more once the history closes.
  useEffect(() => {
    if (open && searching) return loadContent(failedReadsRef.current)
  }, [loadContent, open, searching])

  const groups = useMemo(() => {
    const rows: HistoryRow[] = []
    for (const session of sessions) {
      const title = chats.titleOf(session)
      const match = searching ? matchAgentChat(title || untitled, chats.contentOf(session.id), query) : null
      if (searching && !match) continue
      rows.push({ session, title, pinned: chats.isPinned(session.id), match })
    }
    return groupRows(rows).map(({ key, items }) => ({ key, label: t(groupLabelKeys[key]), items }))
  }, [chats, query, searching, sessions, t, untitled])

  const act = (event: MouseEvent, run: () => void, refocus?: { sessionId: number; testId: string }) => {
    event.preventDefault()
    event.stopPropagation()
    refocusRef.current = refocus ?? null
    run()
  }

  // Enter or Space on a row's action runs that action (its click), not the row's Open the history list takes them for.
  const keepKey = (event: KeyboardEvent<HTMLButtonElement>) => {
    if (event.key !== 'Enter' && event.key !== ' ') return
    event.stopPropagation()
    event.preventDefault()
    event.currentTarget.click()
  }

  const finishRename = (commit: boolean) => {
    if (commit && renaming) chats.rename(renaming.id, renaming.text)
    setRenaming(null)
    window.requestAnimationFrame(() => inputRef.current?.focus())
  }

  return (
    <Popover open={open} onOpenChange={onOpenChange}>
      <PopoverAnchor asChild>{anchor}</PopoverAnchor>
      {open ? (
        <PopoverContent
          align="end"
          sideOffset={6}
          collisionPadding={12}
          anchorInside
          ref={popoverRef}
          className="workspace-agent-history-popover"
          aria-label={t('agentTabs.agentHistory')}
          data-testid="agent-history"
          onEscapeKeyDown={(event) => {
            // The rename field takes this Esc; the next one closes the history.
            if (renaming) event.preventDefault()
          }}
        >
          <HistoryFocusTrap>
            <Command shouldFilter={false} loop label={t('agentTabs.agentHistory')}>
              <CommandInput
                ref={inputRef}
                value={query}
                onValueChange={setQuery}
                placeholder={t('agentTabs.searchChats')}
                aria-label={t('agentTabs.searchChats')}
              />
              <CommandList className="workspace-agent-history-list">
                {groups.length ? groups.map((group) => (
                  <CommandGroup key={group.key} heading={group.label}>
                    {group.items.map(({ session, title, pinned, match }) => {
                      const document = (session.active_document_path || '').split('/').pop() || ''
                      const isRenaming = renaming?.id === session.id
                      return (
                        <CommandItem
                          key={session.id}
                          value={String(session.id)}
                          onSelect={() => { if (!isRenaming) onSelectSession(session) }}
                          className={cn('workspace-agent-sidebar-history-item', activeSessionId === session.id && 'is-active')}
                          data-testid="agent-history-row"
                          data-session-id={session.id}
                        >
                          <AgentMonogram id={sessionAgentId(session)} />
                          <span className="workspace-agent-history-text">
                            <span className="workspace-agent-history-heading">
                              {isRenaming ? (
                                <RenameField
                                  value={renaming.text}
                                  label={t('agentTabs.renameLabel')}
                                  onChange={(text) => setRenaming({ id: session.id, text })}
                                  onDone={(commit) => finishRename(commit)}
                                  check={(text) => text.trim().length > 0}
                                  maxLength={120}
                                  testId="agent-history-rename"
                                />
                              ) : (
                                <strong className="workspace-agent-history-title">
                                  {match?.title ? <Highlighted value={match.title} /> : title || untitled}
                                </strong>
                              )}
                              <small>{formatRelativeWorkspaceTime(session.updated_at, locale)}</small>
                            </span>
                            {document ? <span className="workspace-agent-history-document">{document}</span> : null}
                            {match?.snippet ? (
                              <span className="workspace-agent-history-snippet" data-testid="agent-history-snippet">
                                <Highlighted value={match.snippet} />
                              </span>
                            ) : null}
                          </span>
                          {isRenaming ? null : (
                            <span className="workspace-agent-history-actions">
                              <IconButton
                                icon={pinned ? PinOff : Pin}
                                label={pinned ? t('agentTabs.unpinChat') : t('agentTabs.pinChat')}
                                pressed={pinned}
                                size="2xs"
                                iconSize={14}
                                onClick={(event) => act(event, () => chats.togglePin(session.id), { sessionId: session.id, testId: 'agent-history-pin' })}
                                onKeyDown={keepKey}
                                data-testid="agent-history-pin"
                              />
                              <IconButton
                                icon={Pencil}
                                label={t('agentTabs.renameChat')}
                                size="2xs"
                                iconSize={14}
                                onClick={(event) => act(event, () => setRenaming({ id: session.id, text: title }))}
                                onKeyDown={keepKey}
                                data-testid="agent-history-rename-button"
                              />
                              <IconButton
                                icon={Trash}
                                label={t('agentTabs.deleteChat')}
                                size="2xs"
                                iconSize={14}
                                onClick={(event) => act(event, () => chats.remove(session), { sessionId: session.id, testId: 'agent-history-delete' })}
                                onKeyDown={keepKey}
                                data-testid="agent-history-delete"
                              />
                            </span>
                          )}
                        </CommandItem>
                      )
                    })}
                  </CommandGroup>
                )) : (
                  <div className="workspace-agent-sidebar-empty">
                    <Bot className="size-5" />
                    <span>{sessions.length ? t('agentTabs.noMatchingChats') : t('agentTabs.noChatsYet')}</span>
                  </div>
                )}
              </CommandList>
            </Command>
          </HistoryFocusTrap>
        </PopoverContent>
      ) : null}
    </Popover>
  )
}
