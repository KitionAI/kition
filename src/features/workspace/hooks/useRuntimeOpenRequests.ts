import { useEffect, useRef } from 'react'
import { runtimeBridge, type BridgeChannel } from '@/services/runtimeBridge'
import type { AgentOpen } from '@/features/workspace/hooks/useWorkspaceFileOpener'

/**
 * Opens the workspace files the runtime asks for on this window's runtime bridge: an agent wants
 * to work on a document that is not open (`workspace/openDocument`), or made a new one
 * (`workspace/newDocument`: the runtime picked a free name and wrote nothing, and the window
 * makes the kit's new document there with the kit's engine first; the write makes a new file
 * only, and an editor opens no empty file). A kit's tools work only on a file open in its editor
 * (`crates/kition-agent/src/context.rs`), so the runtime asks for one also when an agent only reads
 * the file: `unseen`, and nothing the person sees changes (`useAgentUnseenFiles`). The tree learns of
 * a new file from the workspace watcher, so it is refreshed before the file opens.
 *
 * While the workspace has a chat (`enabled`) the channel holds the window's bridge stream open.
 * Without one it answers while a kit editor holds it, for the agents of other apps.
 */
export function useRuntimeOpenRequests({
  enabled,
  makeDocument,
  openDocument,
  refreshTree,
}: {
  enabled: boolean
  /** Writes the kit's new document to `path`; false when no kit makes such files. */
  makeDocument: (path: string) => Promise<boolean>
  /** Opens a file in its tab as the agent asked (`by: 'agent'`: it never counts as the person's open). */
  openDocument: (path: string, options: { by: 'agent' } & AgentOpen) => Promise<void>
  refreshTree: (path: string) => Promise<unknown>
}) {
  const latest = useRef({ makeDocument, openDocument, refreshTree })
  latest.current = { makeDocument, openDocument, refreshTree }

  useEffect(() => {
    const channel: BridgeChannel = {
      handles: (method) => method.startsWith('workspace/'),
      async handle(method, params) {
        if (method !== 'workspace/openDocument' && method !== 'workspace/newDocument') throw new Error(`unknown bridge method ${method}`)
        const path = String(params.path ?? '').trim()
        if (!path) return {}
        if (method === 'workspace/newDocument' && !(await latest.current.makeDocument(path))) {
          throw new Error(`no kit makes ${path}`)
        }
        const how: AgentOpen = { ...(params.unseen === true ? { unseen: true } : {}), ...(params.asked === true ? { asked: true } : {}) }
        if (!how.unseen) await latest.current.refreshTree(path).catch(() => undefined)
        await latest.current.openDocument(path, { by: 'agent', ...how })
        return {}
      },
    }
    return enabled ? runtimeBridge.open(channel) : runtimeBridge.join(channel)
  }, [enabled])
}
