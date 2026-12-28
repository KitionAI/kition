/**
 * Pure tab-list transitions for the workspace tab strip.
 *
 * Every function takes the current `TabsState` and returns the next one
 * without side effects, so the rules (one tab per id, active-tab fallback on close, path remaps after moves and renames) are
 * unit-testable and independent of React. `useWorkspaceTabs` applies them
 * and owns persistence and the workspace switch.
 */
import type { WorkspaceTab } from '@/features/workspace/lib/workspace'
import { getWorkspaceItemTitle, remapWorkspaceBranchPath } from '@/features/workspace/lib/workspace'

export type FileTab = Extract<WorkspaceTab, { type: 'file-viewer' }>

export type TabsState = {
  tabs: WorkspaceTab[]
  activeTabId: string
  /** The files open for an agent alone, in editors the person does not see (`showForAgent`). */
  unseen?: FileTab[]
  /** The files whose tab the person closed and has not opened since, by path: an agent does not bring them back. */
  closedByPerson?: string[]
}

export const EMPTY_TABS_STATE: TabsState = { tabs: [], activeTabId: '' }

export type UpsertTabOptions = {
  activate?: boolean
  insertAfterActive?: boolean
}

/** Fallback active id after tabs at or around `removedIndex` disappear: the previous tab, else the first. */
function fallbackActiveId(next: WorkspaceTab[], removedIndex: number): string {
  const fallback = next[Math.max(0, removedIndex - 1)] || next[0]
  return fallback?.id || ''
}

/** `state` once the person has the file at `path` in a tab. */
function seen(state: TabsState, path: string): TabsState {
  if (!state.unseen && !state.closedByPerson) return state
  return {
    ...state,
    unseen: state.unseen?.filter((tab) => tab.path !== path),
    closedByPerson: state.closedByPerson?.filter((closed) => closed !== path),
  }
}

export function upsertTab(before: TabsState, tab: WorkspaceTab, options: UpsertTabOptions = {}): TabsState {
  const state = tab.type === 'file-viewer' ? seen(before, tab.path) : before
  const existingIndex = state.tabs.findIndex((item) => item.id === tab.id)
  let tabs: WorkspaceTab[]
  if (existingIndex >= 0) {
    tabs = state.tabs.map((item, index) => (index === existingIndex ? tab : item))
  } else if (options.insertAfterActive && state.activeTabId) {
    const activeIndex = state.tabs.findIndex((item) => item.id === state.activeTabId)
    tabs = activeIndex >= 0
      ? [...state.tabs.slice(0, activeIndex + 1), tab, ...state.tabs.slice(activeIndex + 1)]
      : [...state.tabs, tab]
  } else {
    tabs = [...state.tabs, tab]
  }
  return { ...state, tabs, activeTabId: options.activate === false ? state.activeTabId : tab.id }
}

/**
 * An agent opens a file: to read or edit it (`unseen`), in an editor the person does not see; to show it, in
 * a tab, in front only when no tab is, for the person may be reading or typing in that one. A file the person
 * closed stays out of sight unless the person asked to see it (`asked`). One that has a tab stays as it is.
 */
export function showForAgent(state: TabsState, tab: FileTab, { unseen = false, asked = false }: { unseen?: boolean; asked?: boolean } = {}): TabsState {
  if (state.tabs.some((item) => item.id === tab.id)) return state
  if (unseen || (!asked && state.closedByPerson?.includes(tab.path))) {
    const files = state.unseen ?? []
    return files.some((item) => item.id === tab.id) ? state : { ...state, unseen: [...files, tab] }
  }
  return upsertTab(state, tab, { activate: !state.tabs.some((item) => item.id === state.activeTabId) })
}

/** The agent no longer uses a file it had open out of sight. */
export function closeUnseen(state: TabsState, path: string): TabsState {
  return state.unseen?.some((tab) => tab.path === path) ? { ...state, unseen: state.unseen.filter((tab) => tab.path !== path) } : state
}

/** The person closed the tab of the file at `path`. */
export function closedByPerson(state: TabsState, path: string): TabsState {
  return state.closedByPerson?.includes(path) ? state : { ...state, closedByPerson: [...(state.closedByPerson ?? []), path] }
}

export function updateTab(state: TabsState, tabId: string, updater: (tab: WorkspaceTab) => WorkspaceTab): TabsState {
  let changed = false
  const tabs = state.tabs.map((tab) => {
    if (tab.id !== tabId) return tab
    changed = true
    return updater(tab)
  })
  return changed ? { ...state, tabs } : state
}

/** Removes one tab. Returns the closed tab so the caller can run its side effects after the state update. */
export function closeTab(state: TabsState, tabId: string): { state: TabsState; closed: WorkspaceTab | null } {
  const index = state.tabs.findIndex((item) => item.id === tabId)
  if (index < 0) return { state, closed: null }
  const tabs = state.tabs.filter((item) => item.id !== tabId)
  const activeTabId = state.activeTabId === tabId ? fallbackActiveId(tabs, index) : state.activeTabId
  return { state: { ...state, tabs, activeTabId }, closed: state.tabs[index] }
}

export function filterTabs(state: TabsState, predicate: (tab: WorkspaceTab) => boolean): TabsState {
  const activeIndex = state.tabs.findIndex((tab) => tab.id === state.activeTabId)
  const tabs = state.tabs.filter(predicate)
  const unseen = state.unseen?.filter(predicate)
  if (tabs.length === state.tabs.length && unseen?.length === state.unseen?.length) return state
  const activeTabId = state.activeTabId && !tabs.some((tab) => tab.id === state.activeTabId)
    ? fallbackActiveId(tabs, activeIndex)
    : state.activeTabId
  return { ...state, tabs, activeTabId, ...(unseen ? { unseen } : {}) }
}

/** After a move or folder rename, point file tabs at the new path. */
export function remapTabPaths(state: TabsState, sourcePath: string, targetPath: string, folder = false): TabsState {
  if (!sourcePath || !targetPath || sourcePath === targetPath) return state
  let changed = false
  const pathNow = (path: string) => {
    const nextPath = remapWorkspaceBranchPath(path, sourcePath, targetPath, folder)
    if (nextPath !== path) changed = true
    return nextPath
  }
  const moved = <Tab extends WorkspaceTab>(tab: Tab): Tab => {
    if (tab.type !== 'file-viewer') return tab
    const nextPath = pathNow(tab.path)
    if (nextPath === tab.path) return tab
    const filename = nextPath.split('/').pop() || nextPath
    return { ...tab, id: `${tab.type}:${nextPath}`, path: nextPath, title: getWorkspaceItemTitle(filename) }
  }
  const tabs = state.tabs.map(moved)
  const unseen = state.unseen?.map(moved)
  const closed = state.closedByPerson?.map(pathNow)
  const activeTabId = remapPathTabId(state.activeTabId, sourcePath, targetPath, folder)
  if (!changed && activeTabId === state.activeTabId) return state
  return { ...state, tabs, activeTabId, ...(unseen ? { unseen } : {}), ...(closed ? { closedByPerson: closed } : {}) }
}

function remapPathTabId(tabId: string, sourcePath: string, targetPath: string, folder: boolean) {
  const prefix = 'file-viewer:'
  if (!tabId.startsWith(prefix)) return tabId
  const path = tabId.slice(prefix.length)
  const nextPath = remapWorkspaceBranchPath(path, sourcePath, targetPath, folder)
  return nextPath === path ? tabId : `${prefix}${nextPath}`
}

/**
 * Tab list to show after switching from one workspace to another. Tabs that
 * were not in the last committed state were added in the same React batch as
 * the root change (the new workspace's home document) and must survive; the
 * rest come from the target workspace's stored tabs.
 */
export function switchWorkspaceTabs(
  current: TabsState,
  stored: WorkspaceTab[],
  lastCommitted: TabsState,
): TabsState {
  const committedIds = new Set(lastCommitted.tabs.map((tab) => tab.id))
  const inBatchAdditions = current.tabs.filter((tab) => !committedIds.has(tab.id))
  const additionIds = new Set(inBatchAdditions.map((tab) => tab.id))
  const tabs = inBatchAdditions.length === 0
    ? stored
    : [...stored.filter((tab) => !additionIds.has(tab.id)), ...inBatchAdditions]
  const activeTabId = !current.activeTabId || current.activeTabId === lastCommitted.activeTabId
    ? stored[0]?.id || ''
    : current.activeTabId
  return { tabs, activeTabId }
}

/** First binding of a real root: stored tabs join whatever was opened before the registry resolved. */
export function bindInitialWorkspaceTabs(current: TabsState, stored: WorkspaceTab[]): TabsState {
  const existingIds = new Set(current.tabs.map((tab) => tab.id))
  const tabs = current.tabs.length === 0
    ? stored
    : [...stored.filter((tab) => !existingIds.has(tab.id)), ...current.tabs]
  return { tabs, activeTabId: current.activeTabId || stored[0]?.id || '' }
}
