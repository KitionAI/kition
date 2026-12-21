import { describe, expect, it } from 'vitest'
import { splitMarkdownBlocks } from '@/lib/markdown/markdownRenderer'
import { agentContentMark, agentNewContentAnchor, agentUnseenBlock } from './agentNewContent'
import { emptyAgentSessionView, type AgentSessionView, type AgentTurnView } from './agentSessionView'

function turn(number: number, reply = ''): AgentTurnView {
  return {
    turn: number, startedAt: number, source: 'user', userText: `Message ${number}`, userImages: [], steps: [], toolRuns: [], deliverables: [], retries: [], reply,
  }
}

function view(turns: AgentTurnView[], live: { step: number; text: string } | null = null): AgentSessionView {
  const last = turns.at(-1)
  return {
    ...emptyAgentSessionView(),
    turns,
    running: Boolean(live),
    live: live && last ? { attemptId: `attempt-${live.step}`, turn: last.turn, step: live.step, text: live.text, toolArgs: {} } : null,
  }
}

describe('agentUnseenBlock', () => {
  const at = (text: string, seen: number) => agentUnseenBlock(text, splitMarkdownBlocks(text), seen)

  it('starts at the first block after what was seen, or at the first when nothing was', () => {
    expect(at('One.\n\nTwo.', 0)).toBe(0)
    expect(at('One.\n\nTwo.', 4)).toBe(1)
    expect(at('One.\n\nTwo.', 6)).toBe(1)
    expect(at('One.\n\nTwo is long', 8)).toBeNull()
    expect(at('One.\n\n', 4)).toBeNull()
    expect(at('', 0)).toBeNull()
  })

  it('does not cut a code block at a blank line inside it', () => {
    const text = 'Run this:\n\n```\nfirst\n\nsecond\n```\n\nThen check.'
    const blocks = splitMarkdownBlocks(text)
    expect(blocks[at(text, 'Run this:\n\n```\nfi'.length)!]).toBe('Then check.')
  })

  it('starts an indented code block with its indent, so it stays code', () => {
    const text = 'Run this:\n\n    pnpm test\n\nThen check.'
    const blocks = splitMarkdownBlocks(text)
    expect(blocks[at(text, 'Run this:'.length)!]).toMatch(/^ {4}pnpm test/)
  })
})

describe('agentNewContentAnchor', () => {
  it('finds more of the reply being read, a new step\'s reply, a new turn, or nothing while only the activity grew', () => {
    const reading = view([turn(1)], { step: 1, text: 'One.' })
    const mark = agentContentMark(reading)
    expect(mark).toEqual({ turns: 1, step: 1, textLength: 4 })
    expect(agentNewContentAnchor(reading, mark)).toBeNull()
    expect(agentNewContentAnchor(view([turn(1)], { step: 1, text: 'One.\n\nTwo.' }), mark)).toEqual({ turn: 1, offset: 4 })
    expect(agentNewContentAnchor(view([turn(1)], { step: 2, text: 'Next' }), mark)).toEqual({ turn: 1, offset: 0 })
    expect(agentNewContentAnchor(view([turn(1, 'One.'), turn(2)]), mark)).toEqual({ turn: 2, offset: null })
  })
})
