import { describe, expect, it } from 'vitest'
import type { KitCheckpoint } from '@kition/sdk/protocol'

import { agentTurnCheckpoints, decideAgentTurnUndo } from './agentTurnUndo'

const at = (time: number, origin: string, version: string): KitCheckpoint => ({ id: `${origin}-${time}`, time, origin, version })

/** The store lists newest first. */
const newestFirst = (...entries: KitCheckpoint[]) => [...entries].sort((a, b) => b.time - a.time)

// The turn wrote the document from 10 000 to 20 000.
const FROM = 10_000
const TO = 20_000
const saved = at(5_000, 'save', 'v0')
const beforeWrite = at(10_200, 'save', 'v1')
const firstRun = at(12_000, 'agent', 'v2')
const lastRun = at(19_500, 'agent', 'v3')

describe('agentTurnCheckpoints', () => {
  it('takes the checkpoint just before the turn\'s first save as "before" and its last save as "after"', () => {
    const found = agentTurnCheckpoints(newestFirst(saved, beforeWrite, firstRun, lastRun), FROM, TO)
    expect(found).toEqual({ before: beforeWrite, after: lastRun, later: 'none' })
  })

  it('falls back to the last save before the turn when the document had no unsaved edits', () => {
    expect(agentTurnCheckpoints(newestFirst(saved, firstRun), FROM, TO)).toEqual({ before: saved, after: firstRun, later: 'none' })
  })

  it('has neither when the turn recorded no checkpoint (it did not save, or the store keeps none)', () => {
    expect(agentTurnCheckpoints(newestFirst(saved, at(40_000, 'agent', 'v9')), FROM, TO)).toEqual({ before: null, after: null, later: 'none' })
  })

  it('tells later saves of the person from later turns of the agent', () => {
    expect(agentTurnCheckpoints(newestFirst(saved, firstRun, at(30_000, 'save', 'v4')), FROM, TO).later).toBe('person')
    expect(agentTurnCheckpoints(newestFirst(saved, firstRun, at(30_000, 'agent', 'v4')), FROM, TO).later).toBe('agent')
    // A save of the person's between the turn's own saves is a later edit too.
    expect(agentTurnCheckpoints(newestFirst(saved, firstRun, at(15_000, 'save', 'v5'), lastRun), FROM, TO).later).toBe('person')
  })
})

describe('agentTurnCheckpoints over a whole session\'s writes', () => {
  // A terminal session wrote at 12 000 and, restarted, at 19 500; another agent saved the document in between.
  const writes = [{ from: 11_900, to: 12_000 }, { from: 19_400, to: 19_500 }]
  const another = at(16_000, 'agent', 'v2b')

  it('takes back only the session\'s own writes, and sees another agent\'s checkpoint between them', () => {
    expect(agentTurnCheckpoints(newestFirst(saved, beforeWrite, firstRun, lastRun), FROM, TO, writes))
      .toEqual({ before: beforeWrite, after: lastRun, later: 'none' })
    expect(agentTurnCheckpoints(newestFirst(saved, beforeWrite, firstRun, another, lastRun), FROM, TO, writes))
      .toEqual({ before: beforeWrite, after: lastRun, later: 'other-agent' })
    // Without the spans, the span from the first write to the last takes the other agent's checkpoint as the turn's.
    expect(agentTurnCheckpoints(newestFirst(saved, beforeWrite, firstRun, another, lastRun), FROM, TO).later).toBe('none')
  })

  it('offers Compare only when another agent changed the document between the session\'s writes', () => {
    expect(decideAgentTurnUndo({ mode: 'live', checkpoints: { before: beforeWrite, after: lastRun, later: 'other-agent' }, version: 'v3' }))
      .toEqual({ action: 'compare-only', reason: 'other-agent' })
  })
})

describe('decideAgentTurnUndo', () => {
  const clean = { before: beforeWrite, after: lastRun, later: 'none' as const }

  it('discards the draft in Draft mode, whatever the history holds', () => {
    expect(decideAgentTurnUndo({ mode: 'draft', checkpoints: { before: null, after: null, later: 'none' }, version: null }))
      .toEqual({ action: 'discard-draft' })
  })

  it('restores the turn\'s "before" while the document is exactly as the turn left it', () => {
    expect(decideAgentTurnUndo({ mode: 'live', checkpoints: clean, version: 'v3' })).toEqual({ action: 'restore', checkpoint: beforeWrite })
  })

  it('offers Compare only once the person edited after the turn, saved or not', () => {
    expect(decideAgentTurnUndo({ mode: 'live', checkpoints: clean, version: 'v7' }))
      .toEqual({ action: 'compare-only', reason: 'person-edits' })
    expect(decideAgentTurnUndo({ mode: 'live', checkpoints: { ...clean, later: 'person' }, version: 'v3' }))
      .toEqual({ action: 'compare-only', reason: 'person-edits' })
  })

  it('offers Compare only after a later turn changed the document again', () => {
    expect(decideAgentTurnUndo({ mode: 'live', checkpoints: { ...clean, later: 'agent' }, version: 'v4' }))
      .toEqual({ action: 'compare-only', reason: 'later-turn' })
  })

  it('cannot undo without both checkpoints, or without the document\'s version now', () => {
    expect(decideAgentTurnUndo({ mode: 'live', checkpoints: { before: null, after: lastRun, later: 'none' }, version: 'v3' }))
      .toEqual({ action: 'unavailable', reason: 'no-checkpoint' })
    expect(decideAgentTurnUndo({ mode: 'live', checkpoints: { before: beforeWrite, after: null, later: 'none' }, version: 'v1' }))
      .toEqual({ action: 'unavailable', reason: 'no-checkpoint' })
    expect(decideAgentTurnUndo({ mode: 'live', checkpoints: clean, version: null }))
      .toEqual({ action: 'unavailable', reason: 'not-open' })
  })
})
