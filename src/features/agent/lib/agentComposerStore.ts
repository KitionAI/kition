/**
 * What the AI Chat composer keeps on this computer: each chat's unsent draft, and the documents referenced lately
 * (the @ menu's Recent group). Only in this browser profile's storage.
 */
import { agentChatStorage } from './agentChatStorage'

const recentMentionsStorageKey = 'kition.agent.recent-mentions.v1'
const RECENT_MENTION_LIMIT = 8

/** Each chat's unsent draft. */
export const keptAgentDrafts = agentChatStorage('kition.agent.drafts.v2', (value) => (
  typeof value === 'string' && value ? value : undefined
))

/** The workspace paths referenced lately, the latest first. */
export function readRecentAgentMentions(): string[] {
  try {
    const stored: unknown = JSON.parse(window.localStorage.getItem(recentMentionsStorageKey) || '[]')
    return Array.isArray(stored) ? stored.filter((path): path is string => typeof path === 'string') : []
  } catch {
    return []
  }
}

export function rememberRecentAgentMention(path: string) {
  if (!path) return
  const next = [path, ...readRecentAgentMentions().filter((item) => item !== path)].slice(0, RECENT_MENTION_LIMIT)
  try {
    window.localStorage.setItem(recentMentionsStorageKey, JSON.stringify(next))
  } catch {
    // Without storage the Recent group stays as it was.
  }
}
