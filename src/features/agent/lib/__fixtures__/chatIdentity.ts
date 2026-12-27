/** What the runtime says of a chat's identity, for the chat with row `id` of an earlier version. */
export function chatIdentity(id: number, workspace = 'workspace') {
  return { chat_id: `000001a5e0c00000${id.toString(16).padStart(16, '0')}`, workspace_id: workspace }
}

/** What the window's storage keeps under `storageKey`: by the workspace's identity, and the chat's row in its own. */
export function keptByWorkspace(storageKey: string) {
  const kept: Record<string, Record<number, unknown>> = {}
  for (const [name, value] of Object.entries(JSON.parse(window.localStorage.getItem(storageKey) || '{}'))) {
    const at = name.lastIndexOf('/')
    kept[name.slice(0, at)] = { ...kept[name.slice(0, at)], [Number.parseInt(name.slice(-16), 16)]: value }
  }
  return kept
}
