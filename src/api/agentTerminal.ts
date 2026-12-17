import request from './request'
import { resolveApiURL } from '@/services/desktop'
import { runtimeFetch } from '@/services/runtimeAuth'
import type { AgentTerminalDocument, AgentTerminalInput, AgentTerminalLine, AgentTerminalSize } from './generated/agent-terminal'

export type { AgentTerminalLine, AgentTerminalSize } from './generated/agent-terminal'

/** Decodes the base64 bytes of an `output` line. */
export function terminalBytes(data: string): Uint8Array {
  const binary = atob(data)
  const bytes = new Uint8Array(binary.length)
  for (let index = 0; index < binary.length; index += 1) bytes[index] = binary.charCodeAt(index)
  return bytes
}

/** Reads NDJSON terminal lines until the body ends (`agent-terminal.schema.json`). */
export async function readTerminalLines(
  body: ReadableStream<Uint8Array>,
  onLine: (line: AgentTerminalLine) => void,
  signal?: AbortSignal,
): Promise<void> {
  const reader = body.getReader()
  const decoder = new TextDecoder()
  let buffer = ''
  const consume = (text: string) => {
    if (text.trim()) onLine(JSON.parse(text) as AgentTerminalLine)
  }
  try {
    for (;;) {
      signal?.throwIfAborted()
      const { value, done } = await reader.read()
      if (done) break
      buffer += decoder.decode(value, { stream: true })
      const lines = buffer.split('\n')
      buffer = lines.pop() || ''
      lines.forEach(consume)
    }
    consume(buffer + decoder.decode())
  } finally {
    await reader.cancel().catch(() => undefined)
    reader.releaseLock()
  }
}

/** Follows the session's terminal from `after`, starting its agent on first use. */
export async function streamAgentTerminal(options: {
  sessionId: number
  after: number
  size: AgentTerminalSize
  signal: AbortSignal
  onLine: (line: AgentTerminalLine) => void
}) {
  const query = new URLSearchParams({
    after: String(options.after),
    cols: String(options.size.cols),
    rows: String(options.size.rows),
  })
  const response = await runtimeFetch(
    resolveApiURL(`/v1/agent/sessions/${options.sessionId}/terminal?${query}`),
    { headers: { Accept: 'application/x-ndjson' }, signal: options.signal },
  )
  if (!response.ok) {
    const message = await response.text() || `The terminal could not start (${response.status})`
    throw Object.assign(new Error(message), { status: response.status })
  }
  if (!response.body) throw new Error('The terminal stream is unavailable')
  await readTerminalLines(response.body, options.onLine, options.signal)
}

export async function sendAgentTerminalInput(sessionId: number, data: string) {
  const input: AgentTerminalInput = { data }
  return request.post<{ written: number }>(`/v1/agent/sessions/${sessionId}/terminal/input`, input)
}

export async function resizeAgentTerminal(sessionId: number, size: AgentTerminalSize) {
  return request.post<{ resized: boolean }>(`/v1/agent/sessions/${sessionId}/terminal/resize`, size)
}

export async function restartAgentTerminal(sessionId: number, size: AgentTerminalSize) {
  return request.post<{ restarted: boolean }>(`/v1/agent/sessions/${sessionId}/terminal/restart`, size)
}

/** Tells the runtime which document is open beside the terminal; the agent reads it with `open_document`. */
export async function setAgentTerminalDocument(sessionId: number, path: string) {
  const document: AgentTerminalDocument = { path }
  return request.post<{ path: string }>(`/v1/agent/sessions/${sessionId}/terminal/document`, document)
}
