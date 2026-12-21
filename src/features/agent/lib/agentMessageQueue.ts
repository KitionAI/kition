/**
 * Messages typed while the agent works. Enter adds one at the end; ⌘↩ (Ctrl+Enter) asks to steer,
 * which no agent runtime of Kition takes during a turn yet, so it puts the message first in the
 * queue instead. The queue sends one message each time a turn ends; a stopped or failed turn holds
 * it until the person sends again.
 */
export type AgentQueuedMessage<Turn = unknown> = {
  id: string
  text: string
  /** What the message is about, taken when it was queued; it goes with the message when the queue sends it. */
  turn?: Turn
}

let nextQueuedMessageId = 0

export function enqueueAgentMessage<Turn>(
  queue: readonly AgentQueuedMessage<Turn>[],
  text: string,
  options: { next?: boolean; turn?: Turn } = {},
): AgentQueuedMessage<Turn>[] {
  const trimmed = text.trim()
  if (!trimmed) return [...queue]
  nextQueuedMessageId += 1
  const message: AgentQueuedMessage<Turn> = { id: `queued-${nextQueuedMessageId}`, text: trimmed }
  if (options.turn !== undefined) message.turn = options.turn
  return options.next ? [message, ...queue] : [...queue, message]
}

/** The queue with `id`'s text replaced; an emptied message leaves the queue. */
export function editQueuedAgentMessage<Message extends AgentQueuedMessage>(
  queue: readonly Message[],
  id: string,
  text: string,
): Message[] {
  const trimmed = text.trim()
  if (!trimmed) return removeQueuedAgentMessage(queue, id)
  return queue.map((message) => message.id === id ? { ...message, text: trimmed } : message)
}

export function removeQueuedAgentMessage<Message extends AgentQueuedMessage>(
  queue: readonly Message[],
  id: string,
): Message[] {
  return queue.filter((message) => message.id !== id)
}
