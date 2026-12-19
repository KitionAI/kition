/**
 * Messages typed while the agent works. Enter adds one at the end; ⌘↩ (Ctrl+Enter) asks to steer,
 * which no agent runtime of Kition takes during a turn yet, so it puts the message first in the
 * queue instead. The queue sends one message each time a turn ends; a stopped or failed turn holds
 * it until the person sends again.
 */
export type AgentQueuedMessage = {
  id: string
  text: string
}

let nextQueuedMessageId = 0

export function enqueueAgentMessage(
  queue: readonly AgentQueuedMessage[],
  text: string,
  options: { next?: boolean } = {},
): AgentQueuedMessage[] {
  const trimmed = text.trim()
  if (!trimmed) return [...queue]
  nextQueuedMessageId += 1
  const message = { id: `queued-${nextQueuedMessageId}`, text: trimmed }
  return options.next ? [message, ...queue] : [...queue, message]
}

/** The queue with `id`'s text replaced; an emptied message leaves the queue. */
export function editQueuedAgentMessage(
  queue: readonly AgentQueuedMessage[],
  id: string,
  text: string,
): AgentQueuedMessage[] {
  const trimmed = text.trim()
  if (!trimmed) return removeQueuedAgentMessage(queue, id)
  return queue.map((message) => message.id === id ? { ...message, text: trimmed } : message)
}

export function removeQueuedAgentMessage(
  queue: readonly AgentQueuedMessage[],
  id: string,
): AgentQueuedMessage[] {
  return queue.filter((message) => message.id !== id)
}
