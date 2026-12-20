import { describe, expect, it } from 'vitest'
import type { AgentTurnView } from './agentSessionView'
import { agentReplyAnnouncementText, agentTurnToAnnounce } from './agentReplyAnnouncement'

const turn = (number: number, fields: Partial<AgentTurnView> = {}) => ({ turn: number, ...fields }) as AgentTurnView
const ended = { reason: 'completed', error: '', at: 2 } as AgentTurnView['end']

describe('agentReplyAnnouncementText', () => {
  it('reads a reply without Markdown marks, on one line', () => {
    expect(agentReplyAnnouncementText('## Totals\n\n- **Rent** is `1,200`\n- See [the sheet](Budget.ksheet)\n\n```js\nsum()\n```'))
      .toBe('Totals Rent is 1,200 See the sheet sum()')
  })

  it('gives a screen reader at most 600 characters of a long reply', () => {
    const announced = agentReplyAnnouncementText('word '.repeat(400))
    expect(announced.length).toBeLessThanOrEqual(601)
    expect(announced.endsWith('…')).toBe(true)
  })
})

describe('agentTurnToAnnounce', () => {
  it('announces the latest reply once, and only a turn seen running', () => {
    const turns = [turn(1, { end: ended, reply: 'Old answer' }), turn(2, { end: ended, reply: 'Done' })]
    expect(agentTurnToAnnounce(turns, new Set(), new Set())).toBeNull()
    expect(agentTurnToAnnounce(turns, new Set([2]), new Set())?.turn).toBe(2)
    expect(agentTurnToAnnounce(turns, new Set([2]), new Set([2]))).toBeNull()
  })

  it('waits for the end of the turn, and says nothing of a turn without a reply', () => {
    expect(agentTurnToAnnounce([turn(1, { partialReply: 'Wri' })], new Set([1]), new Set())).toBeNull()
    expect(agentTurnToAnnounce([turn(1, { end: ended })], new Set([1]), new Set())).toBeNull()
    expect(agentTurnToAnnounce([turn(1, { end: ended, partialReply: 'Stopped here' })], new Set([1]), new Set())?.turn).toBe(1)
  })
})
