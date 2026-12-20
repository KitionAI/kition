/** `record` without the entry of `sessionId`; the same object when it has none, so React keeps its state. */
export function withoutSession<T>(record: Record<number, T>, sessionId: number): Record<number, T> {
  if (!(sessionId in record)) return record
  const next = { ...record }
  delete next[sessionId]
  return next
}

/** `set` with `sessionId` in it (`on`) or out of it; the same set when nothing changes. */
export function withSessionFlag(set: Set<number>, sessionId: number, on: boolean): Set<number> {
  if (on === set.has(sessionId)) return set
  const next = new Set(set)
  if (on) next.add(sessionId)
  else next.delete(sessionId)
  return next
}
