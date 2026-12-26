/** What the runtime says of a chat's identity, for the chat with row `id` of an earlier version. */
export function chatIdentity(id: number, workspace = 'workspace') {
  return { chat_id: `000001a5e0c00000${id.toString(16).padStart(16, '0')}`, workspace_id: workspace }
}
