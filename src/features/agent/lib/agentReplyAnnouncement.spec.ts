import { describe, expect, it } from 'vitest'
import type { AgentTurnView } from './agentSessionView'
import { agentReplyAnnouncementText, agentReplyToAnnounce } from './agentReplyAnnouncement'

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

describe('agentReplyToAnnounce', () => {
  it('announces only the turn the stream saw end, never one read from the log', () => {
    const turns = [turn(1, { end: ended, reply: 'Old answer' }), turn(2, { end: ended, reply: 'Done' })]
    expect(agentReplyToAnnounce(turns, null)).toBeNull()
    expect(agentReplyToAnnounce(turns, 2)?.turn).toBe(2)
    expect(agentReplyToAnnounce(turns, 3)).toBeNull()
  })

  it('waits for the end of the turn, and says nothing of a turn without a reply', () => {
    expect(agentReplyToAnnounce([turn(1, { partialReply: 'Wri' })], 1)).toBeNull()
    expect(agentReplyToAnnounce([turn(1, { end: ended })], 1)).toBeNull()
    expect(agentReplyToAnnounce([turn(1, { end: ended, partialReply: 'Stopped here' })], 1)?.turn).toBe(1)
  })
})
