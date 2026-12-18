import { useEffect, useRef } from 'react'
import { runtimeBridge, type BridgeChannel } from '@/services/runtimeBridge'

/**
 * Opens the workspace files the runtime asks for (`workspace/openDocument` on this window's
 * runtime bridge): an agent on this computer made a new document, or wants to work on one that
 * is not open, and a kit's tools work only on a file open in its editor
 * (`crates/kition-agent/src/context.rs`). The tree learns of a new file from the workspace
 * watcher, so it is refreshed first.
 *
 * Only while the workspace has a chat with such an agent (`enabled`): the channel opens the
 * window's bridge stream, which otherwise opens with the first kit editor.
 */
export function useRuntimeOpenRequests({
  enabled,
  openDocument,
  refreshTree,
}: {
  enabled: boolean
  openDocument: (path: string) => Promise<void>
  refreshTree: (path: string) => Promise<unknown>
}) {
  const latest = useRef({ openDocument, refreshTree })
  latest.current = { openDocument, refreshTree }

  useEffect(() => {
    if (!enabled) return
    const channel: BridgeChannel = {
      handles: (method) => method.startsWith('workspace/'),
      async handle(method, params) {
        if (method !== 'workspace/openDocument') throw new Error(`unknown bridge method ${method}`)
        const path = String(params.path ?? '').trim()
        if (!path) return {}
        await latest.current.refreshTree(path).catch(() => undefined)
        await latest.current.openDocument(path)
        return {}
      },
    }
    return runtimeBridge.open(channel)
  }, [enabled])
}
