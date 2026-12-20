import i18next from 'i18next'
import { DEFAULT_LOCALE, type Locale } from '@/i18n/types'

/**
 * The run log's text in `locale`: the `timeline` keys of the agent namespace, read with i18next as
 * every other string of AI Chat is. The log passes its locale, so a log built in one language
 * stays in it.
 */
export function agentTimelineText(locale: Locale = DEFAULT_LOCALE) {
  return i18next.getFixedT(locale, 'agent', 'timeline')
}

/** A table under `timeline` (tool names, reconnect reasons) in `locale`. */
export function agentTimelineLabels(locale: Locale, key: string): Record<string, string> {
  const labels: unknown = agentTimelineText(locale)(key, { returnObjects: true })
  return labels && typeof labels === 'object' ? labels as Record<string, string> : {}
}

export function parseMcpToolName(toolName: string): { server: string; tool: string } | null {
  if (!toolName) {
    return null
  }
  const idx = toolName.indexOf('__')
  if (idx <= 0 || idx + 2 >= toolName.length) {
    return null
  }
  return { server: toolName.slice(0, idx), tool: toolName.slice(idx + 2) }
}

export function getAgentToolDisplayName(toolName: string, locale: Locale = DEFAULT_LOCALE) {
  const name = agentTimelineLabels(locale, 'toolDisplayName')[toolName]
  if (name) {
    return name
  }
  const mcp = parseMcpToolName(toolName)
  if (mcp) {
    return `${agentTimelineText(locale)('mcpDisplayPrefix')} · ${mcp.server} · ${mcp.tool.replaceAll('_', ' ')}`
  }
  return toolName.replaceAll('_', ' ')
}

export function getAgentToolActionLabel(toolName: string, locale: Locale = DEFAULT_LOCALE) {
  const label = agentTimelineLabels(locale, 'toolActionLabel')[toolName]
  if (label) {
    return label
  }
  const mcp = parseMcpToolName(toolName)
  if (mcp) {
    return agentTimelineText(locale)('mcpActionTemplate', { server: mcp.server, tool: mcp.tool.replaceAll('_', ' ') })
  }
  return getAgentToolDisplayName(toolName, locale)
}
