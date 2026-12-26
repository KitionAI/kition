import type { AgentLocalSource } from '@/api/agent'
import { agentChatStorage } from './agentChatStorage'

/** The local folders each chat reads. */
export const keptAgentLocalSources = agentChatStorage('kition.agent.local-sources.v2', (value) => {
  const sources = normalizeAgentLocalSources(value)
  return sources.length ? sources : undefined
})

const localPathReferencePattern = /(?<![A-Za-z0-9:/\\])((?:\.\.?(?:[\\/])|~[\\/]|[A-Za-z]:[\\/]|\/(?!\/))[^\s'"`，。；;、)）\]】]+)/g
const localPathReferenceNaturalLanguageSuffixes = [
  String.fromCodePoint(0x91cc, 0x9762, 0x7684),
  String.fromCodePoint(0x91cc, 0x7684),
  String.fromCodePoint(0x4e2d, 0x7684),
  String.fromCodePoint(0x4e0b, 0x7684),
]

export function extractAgentLocalPathReference(content: string) {
  localPathReferencePattern.lastIndex = 0
  const match = localPathReferencePattern.exec(String(content || ''))
  let value = match?.[1] || ''
  let boundary = value.length
  for (const suffix of localPathReferenceNaturalLanguageSuffixes) {
    const index = value.indexOf(suffix)
    if (index >= 0 && index < boundary) {
      boundary = index
    }
  }
  value = value.slice(0, boundary)
  return value.replace(/[.!?！？。:：]+$/g, '')
}

export function appendAgentLocalSource(
  sources: AgentLocalSource[],
  source: AgentLocalSource,
) {
  if (sources.some((item) => item.root_path === source.root_path)) {
    return sources
  }
  return [...sources, source].slice(0, 8)
}

function normalizeAgentLocalSources(sources: unknown): AgentLocalSource[] {
  if (!Array.isArray(sources)) {
    return []
  }
  const result: AgentLocalSource[] = []
  const seenPaths = new Set<string>()
  for (const raw of sources) {
    if (!raw || typeof raw !== 'object') {
      continue
    }
    const candidate = raw as Partial<AgentLocalSource>
    const id = String(candidate.id || '').trim()
    const label = String(candidate.label || '').trim()
    const rootPath = String(candidate.root_path || '').trim()
    if (!id || !label || !rootPath || candidate.access !== 'read' || seenPaths.has(rootPath)) {
      continue
    }
    result.push({ id, label, root_path: rootPath, access: 'read' })
    seenPaths.add(rootPath)
    if (result.length >= 8) {
      break
    }
  }
  return result
}
