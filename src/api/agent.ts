import request from './request'
import { resolveApiURL } from '@/services/desktop'
import { readAgentMessageStream, type AgentStreamNotification } from './agentStream'
import type { RuntimeWritingModel } from '@/types'
import type { AgentSessionEventsPage } from './generated/agent-session-events'
import type {
  AgentCapabilities,
  AgentExecutionMode,
  AgentKitEditMode,
  AgentLocalSource,
  AgentPaneContext,
  AgentSession,
  AgentShellApprovalResponse,
  AgentSkillSpec,
  AgentSourceAdapterSpec,
  AgentTaskMode,
} from './agentTypes'
import { runtimeFetch } from '@/services/runtimeAuth'

export type * from './agentTypes'

export async function listAgentSessions() {
  return request.get<{ items: AgentSession[] }>('/v1/agent/sessions')
}

export async function createAgentSession(input: { title?: string; active_document_path?: string } = {}) {
  return request.post<AgentSession>('/v1/agent/sessions', input)
}

/**
 * The session event log after `after`, from its first event when `after` is
 * -1 (`contracts/runtime/agent-session-events.schema.json`).
 */
export async function listAgentSessionEvents(sessionId: number, after = -1) {
  return request.get<AgentSessionEventsPage>(`/v1/agent/sessions/${sessionId}/session-events`, {
    params: after < 0 ? {} : { after },
  })
}

export async function deleteAgentSession(sessionId: number) {
  return request.delete<{ deleted: boolean }>(`/v1/agent/sessions/${sessionId}`)
}

type McpServerConfig = {
  name: string
  transport: 'stdio' | 'streamable_http' | string
  enabled: boolean
  command?: string
  args?: string[]
  env?: Record<string, string>
  url?: string
  headers?: Record<string, string>
  auth_ref?: string
}

export async function streamAgentMessage(options: {
  sessionId: number
  content: string
  promptContext?: string
  attachmentPaths?: string[]
  localSources?: AgentLocalSource[]
  activeDocumentPath?: string
  /** Mirrors the workbench tab type the user has open ("document" /
   *  "gallery"). The backend uses
   *  this to add pane-specific guidance to the system prompt so the
   *  agent's behaviour matches what the user is actually looking at.
   *  Empty string / undefined defaults to "document". */
  paneContext?: AgentPaneContext
  executionMode?: AgentExecutionMode
  taskMode?: AgentTaskMode
  /** How kit tools edit open kit documents: live (the default) or as drafts to review. */
  kitEditMode?: AgentKitEditMode
  shellApproval?: AgentShellApprovalResponse
  modelId?: string
  runtimeModel?: RuntimeWritingModel
  saveMarkdown?: boolean
  hideUserMessage?: boolean
  language?: string
  signal?: AbortSignal
  onNotification?: (notification: AgentStreamNotification) => void
}) {
  const response = await runtimeFetch(resolveApiURL(`/v1/agent/sessions/${options.sessionId}/messages/stream`), {
    method: 'POST',
    headers: {
      'Content-Type': 'application/json',
      Accept: 'application/x-ndjson',
    },
    body: JSON.stringify({
      content: options.content,
      prompt_context: options.promptContext || '',
      attachment_paths: options.attachmentPaths || [],
      local_sources: options.localSources || [],
      active_document_path: options.activeDocumentPath || '',
      pane_context: options.paneContext || '',
      execution_mode: options.executionMode || 'apply',
      task_mode: options.taskMode || 'auto',
      kit_edit_mode: options.kitEditMode || 'live',
      shell_approval: options.shellApproval || undefined,
      model_id: options.modelId || '',
      runtime_model: options.runtimeModel || undefined,
      save_markdown: options.saveMarkdown,
      hide_user_message: options.hideUserMessage === true,
      language: options.language || '',
    }),
    signal: options.signal,
  })

  if (!response.ok) {
    const message = await response.text() || `Agent request failed (${response.status})`
    throw Object.assign(new Error(message), { status: response.status })
  }
  if (!response.body) {
    throw new Error('Agent streaming response is unavailable')
  }

  return readAgentMessageStream(response.body, options)
}
