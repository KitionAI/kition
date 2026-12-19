/**
 * What the AI Chat composer keeps on this computer: each chat's unsent draft, by workspace, and the
 * documents referenced lately (the @ menu's Recent group). Only in this browser profile's storage.
 */
const draftsStorageKey = 'kition.agent.drafts.v1'
const recentMentionsStorageKey = 'kition.agent.recent-mentions.v1'
const RECENT_MENTION_LIMIT = 8

type StoredDrafts = Record<string, Record<string, string>>

function readJson<T>(key: string, fallback: T): T {
  if (typeof window === 'undefined') return fallback
  try {
    const raw = window.localStorage.getItem(key)
    if (!raw) return fallback
    const parsed: unknown = JSON.parse(raw)
    return parsed && typeof parsed === 'object' ? parsed as T : fallback
  } catch {
    return fallback
  }
}

function writeJson(key: string, value: unknown) {
  if (typeof window === 'undefined') return
  try {
    window.localStorage.setItem(key, JSON.stringify(value))
  } catch {
    // Without storage a draft lasts until the app closes.
  }
}

/** The unsent drafts of a workspace's chats, by session id. */
export function readAgentDraftsForWorkspace(rootPath: string): Record<number, string> {
  const workspaceKey = String(rootPath || '').trim()
  if (!workspaceKey) return {}
  const stored = readJson<StoredDrafts>(draftsStorageKey, {})[workspaceKey] || {}
  const drafts: Record<number, string> = {}
  for (const [sessionId, text] of Object.entries(stored)) {
    const id = Number(sessionId)
    if (Number.isFinite(id) && id > 0 && typeof text === 'string' && text) drafts[id] = text
  }
  return drafts
}

/** Keeps one chat's draft; an empty draft is forgotten. */
export function writeAgentDraftForSession(rootPath: string, sessionId: number, text: string) {
  const workspaceKey = String(rootPath || '').trim()
  if (!workspaceKey) return
  const stored = readJson<StoredDrafts>(draftsStorageKey, {})
  const drafts = { ...(stored[workspaceKey] || {}) }
  if (text) drafts[String(sessionId)] = text
  else delete drafts[String(sessionId)]
  if (Object.keys(drafts).length) stored[workspaceKey] = drafts
  else delete stored[workspaceKey]
  writeJson(draftsStorageKey, stored)
}

/** The workspace paths referenced lately, the latest first. */
export function readRecentAgentMentions(): string[] {
  const stored = readJson<unknown>(recentMentionsStorageKey, [])
  return Array.isArray(stored) ? stored.filter((path): path is string => typeof path === 'string') : []
}

export function rememberRecentAgentMention(path: string) {
  if (!path) return
  const next = [path, ...readRecentAgentMentions().filter((item) => item !== path)].slice(0, RECENT_MENTION_LIMIT)
  writeJson(recentMentionsStorageKey, next)
}
