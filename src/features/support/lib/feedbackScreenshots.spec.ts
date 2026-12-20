import { describe, expect, it } from 'vitest'
import { feedbackOutcomeToast } from './feedbackOutcome'
import { MAX_SCREENSHOT_BYTES, sortScreenshots, transferredFiles } from './feedbackScreenshots'

function file(name: string, type: string, size = 10) {
  const made = new File(['x'], name, { type })
  Object.defineProperty(made, 'size', { value: size })
  return made
}

const t = (key: string, options?: Record<string, unknown>) => `${key}${options ? JSON.stringify(options) : ''}`

describe('screenshots of a feedback draft', () => {
  it('takes images up to the size limit, three in all, and gives the reason for each one left out', () => {
    const { accepted, refused } = sortScreenshots([
      file('a.png', 'image/png'),
      file('b.txt', 'text/plain'),
      file('c.jpg', 'image/jpeg', MAX_SCREENSHOT_BYTES + 1),
      file('d.webp', 'image/webp', MAX_SCREENSHOT_BYTES),
      file('e.gif', 'image/gif'),
    ], 1)
    expect(accepted.map((each) => each.name)).toEqual(['a.png', 'd.webp'])
    expect(refused).toEqual([
      { name: 'b.txt', reason: 'notImage' },
      { name: 'c.jpg', reason: 'tooLarge' },
      { name: 'e.gif', reason: 'tooMany' },
    ])
  })

  it('reads the files of a paste or a drop, from its files or its items', () => {
    const shot = file('shot.png', 'image/png')
    expect(transferredFiles(null)).toEqual([])
    expect(transferredFiles({ files: [shot], items: [] } as unknown as DataTransfer)).toEqual([shot])
    const items = [{ kind: 'string', getAsFile: () => null }, { kind: 'file', getAsFile: () => shot }]
    expect(transferredFiles({ files: [], items } as unknown as DataTransfer)).toEqual([shot])
  })
})

describe('the toast after sending feedback', () => {
  it('names the ticket, and each screenshot that did not go with the report', () => {
    expect(feedbackOutcomeToast(t, { ticketId: 'T1', screenshots: 0, attached: 0 })).toEqual({
      title: 'about.feedbackSuccessTitle',
      description: 'about.feedbackTicketId{"ticketId":"T1"}',
    })
    expect(feedbackOutcomeToast(t, { ticketId: 'T1', screenshots: 1, attached: 0 }).description)
      .toBe('about.feedbackNotAttachedOne about.feedbackTicketId{"ticketId":"T1"}')
    expect(feedbackOutcomeToast(t, { ticketId: 'T1', screenshots: 3, attached: 1 }).description)
      .toBe('about.feedbackNotAttachedMany{"count":2} about.feedbackTicketId{"ticketId":"T1"}')
  })
})
