import { useRef } from 'react'

/**
 * The workspace AI Chat shows, read as it is now (outside a render), shared by the hooks of `useWorkspaceAgent`:
 *
 * - `root`: its folder ('' before one is open). What is kept on this computer for a chat is kept under it.
 * - `generation`: one more each time the workspace changes. What an await brings back after a switch belongs to the
 *   workspace before it, and is dropped.
 * - `deletedChats`: its chats being deleted, or deleted. A send of one that waits (the account, the log) ends.
 */
export type AgentWorkspace = {
  root: string
  generation: number
  deletedChats: Set<number>
}

export function useAgentWorkspace(): AgentWorkspace {
  return useRef<AgentWorkspace>({ root: '', generation: 0, deletedChats: new Set() }).current
}
