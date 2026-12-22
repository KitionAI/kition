import { useCallback, useRef, useState } from 'react'
import type { AgentLocalSource } from '@/api/agent'
import { readAgentLocalSourcesForWorkspace, writeAgentLocalSourcesForSession } from '@/features/agent/lib/agentLocalSources'
import { withoutSession } from '@/features/agent/lib/agentSessionRecords'
import type { AgentWorkspace } from './useAgentWorkspace'

/** The local folders each chat reads (at most eight), kept on this computer for the workspace. */
export function useAgentLocalSources({ workspace, rootPath }: { workspace: AgentWorkspace; rootPath: string }) {
  const [agentLocalSources, setAgentLocalSources] = useState<Record<number, AgentLocalSource[]>>({})
  // The local folders as last rendered: a switch of agent reads them once its new chat exists.
  const agentLocalSourcesRef = useRef(agentLocalSources)
  agentLocalSourcesRef.current = agentLocalSources

  const addAgentLocalSource = useCallback((sessionId: number, source: AgentLocalSource) => {
    setAgentLocalSources((current) => {
      const existing = current[sessionId] || []
      if (existing.some((item) => item.root_path === source.root_path)) {
        return current
      }
      const nextSources = [...existing, source].slice(0, 8)
      writeAgentLocalSourcesForSession(rootPath, sessionId, nextSources)
      return { ...current, [sessionId]: nextSources }
    })
  }, [rootPath])

  const removeAgentLocalSource = useCallback((sessionId: number, sourceId: string) => {
    setAgentLocalSources((current) => {
      const nextSources = (current[sessionId] || []).filter((item) => item.id !== sourceId)
      if (nextSources.length === (current[sessionId] || []).length) {
        return current
      }
      writeAgentLocalSourcesForSession(rootPath, sessionId, nextSources)
      return nextSources.length ? { ...current, [sessionId]: nextSources } : withoutSession(current, sessionId)
    })
  }, [rootPath])

  /** Whether a chat reads a local folder, read as it is now. */
  const holdsLocalSources = useCallback((sessionId: number) => Boolean(agentLocalSourcesRef.current[sessionId]?.length), [])

  /** A switch of agent: the chat's local folders as they are now go to another chat. */
  const moveLocalSources = useCallback((from: number, to: number) => {
    const sources = agentLocalSourcesRef.current[from] || []
    if (!sources.length) return
    writeAgentLocalSourcesForSession(workspace.root, to, sources)
    writeAgentLocalSourcesForSession(workspace.root, from, [])
    setAgentLocalSources((current) => {
      const next = { ...current, [to]: sources }
      delete next[from]
      return next
    })
  }, [workspace])

  /** Another workspace: its chats' folders, as this computer kept them. */
  const resetLocalSources = useCallback((root: string) => {
    setAgentLocalSources(readAgentLocalSourcesForWorkspace(root))
  }, [])

  /** A deleted chat: its folders go from this window (`forgetAgentChat` forgets what was stored). */
  const forgetLocalSources = useCallback((sessionId: number) => {
    setAgentLocalSources((current) => withoutSession(current, sessionId))
  }, [])

  return {
    agentLocalSources,
    addAgentLocalSource,
    removeAgentLocalSource,
    holdsLocalSources,
    moveLocalSources,
    resetLocalSources,
    forgetLocalSources,
  }
}
