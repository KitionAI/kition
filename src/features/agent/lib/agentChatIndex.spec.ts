import { afterEach, describe, expect, it } from 'vitest'
import {
  agentChatFirstMessage,
  agentChatText,
  agentChatTitle,
  agentChatTitleFromMessage,
  matchAgentChat,
  pinnedAgentChatIds,
  readAgentChatIndexForWorkspace,
  writeAgentChatIndexEntry,
} from './agentChatIndex'
import type { AgentSessionView, AgentTurnView } from './agentSessionView'

function turn(number: number, userText: string, reply = '', source = 'user'): AgentTurnView {
  return {
    turn: number, startedAt: number, source, userText, userImages: [], steps: [], toolRuns: [], deliverables: [], retries: [], reply,
  }
}

function view(...turns: AgentTurnView[]): AgentSessionView {
  return { cursor: turns.length, turns, live: null, running: false }
}

afterEach(() => {
  window.localStorage.clear()
})

describe('agentChatTitleFromMessage', () => {
  it('takes the first line of the first message, without Markdown marks', () => {
    expect(agentChatTitleFromMessage('\n\n## Summarize **the** `budget`\nand list the risks')).toBe('Summarize the budget')
    expect(agentChatTitleFromMessage('- fix the  typos\tplease')).toBe('fix the typos please')
  })

  it('names a referenced document by its file name', () => {
    expect(agentChatTitleFromMessage('Translate @{Docs/Plans/Q3 plan.kdoc} into French')).toBe('Translate Q3 plan.kdoc into French')
    expect(agentChatTitleFromMessage('Fix **@{src/__init__.py}**')).toBe('Fix __init__.py')
  })

  it('drops the marks around emphasis and keeps those inside names and words', () => {
    expect(agentChatTitleFromMessage('Chart q3_sales.xlsx by snake_case_region')).toBe('Chart q3_sales.xlsx by snake_case_region')
    expect(agentChatTitleFromMessage('Make _this_ __bold__ and *that* ~~gone~~')).toBe('Make this bold and that gone')
    expect(agentChatTitleFromMessage('Find *.xlsx and *.csv in a_b')).toBe('Find *.xlsx and *.csv in a_b')
  })

  it('cuts a long message at a word, with an ellipsis, near 48 characters', () => {
    const title = agentChatTitleFromMessage('Rewrite the introduction of the quarterly report so that it reads more clearly for the board')
    expect(title).toBe('Rewrite the introduction of the quarterly report…')
    expect(Array.from(title).length).toBeLessThanOrEqual(49)
  })

  it('cuts a message without spaces at 48 characters', () => {
    const title = agentChatTitleFromMessage('把这份季度报告的引言改写得更清楚一些，让董事会更容易读懂，并且列出三个主要风险和对应的应对措施，最后给出一页摘要')
    expect(Array.from(title)).toHaveLength(49)
    expect(title.endsWith('…')).toBe(true)
  })

  it('gives no title for a message with no words', () => {
    expect(agentChatTitleFromMessage('  \n  ')).toBe('')
  })
})

describe('agentChatTitle', () => {
  it('prefers the title kept here, then the runtime title, and leaves an unnamed chat untitled', () => {
    expect(agentChatTitle({ title: 'Runtime title' }, { title: 'Renamed' })).toBe('Renamed')
    expect(agentChatTitle({ title: 'Runtime title' }, undefined)).toBe('Runtime title')
    expect(agentChatTitle({ title: 'New chat' }, undefined)).toBe('')
    expect(agentChatTitle({ title: '' }, { pinned: true })).toBe('')
  })
})

describe('chat index storage', () => {
  it('keeps titles and pins by workspace and forgets an empty entry', () => {
    writeAgentChatIndexEntry('/ws/a', 3, { title: '  Budget  ', pinned: true })
    writeAgentChatIndexEntry('/ws/a', 4, { title: 'Notes' })
    writeAgentChatIndexEntry('/ws/b', 3, { title: 'Other workspace' })
    expect(readAgentChatIndexForWorkspace('/ws/a')).toEqual({ 3: { title: 'Budget', pinned: true }, 4: { title: 'Notes' } })

    writeAgentChatIndexEntry('/ws/a', 4, undefined)
    writeAgentChatIndexEntry('/ws/a', 3, { pinned: false })
    expect(readAgentChatIndexForWorkspace('/ws/a')).toEqual({})
    expect(readAgentChatIndexForWorkspace('/ws/b')).toEqual({ 3: { title: 'Other workspace' } })
  })

  it('lists the chats pinned in a workspace', () => {
    writeAgentChatIndexEntry('/ws/a', 3, { title: 'Budget', pinned: true })
    writeAgentChatIndexEntry('/ws/a', 4, { title: 'Notes' })
    writeAgentChatIndexEntry('/ws/a', 9, { pinned: true })
    writeAgentChatIndexEntry('/ws/b', 5, { pinned: true })
    expect(pinnedAgentChatIds('/ws/a')).toEqual([3, 9])
  })
})

describe('chat search', () => {
  it('reads the person messages and the replies, and finds the first message sent', () => {
    const chat = view(turn(1, '', 'hidden follow-up', 'approval'), turn(2, 'What is in the budget?', 'Three lines.'))
    expect(agentChatFirstMessage(chat)).toBe('What is in the budget?')
    expect(agentChatText(chat)).toBe('hidden follow-up\nWhat is in the budget?\nThree lines.')
  })

  it('highlights a match in the title, ignoring case', () => {
    expect(matchAgentChat('Quarterly Budget', 'budget again', 'budget')).toEqual({
      title: { before: 'Quarterly ', match: 'Budget', after: '' },
      snippet: null,
    })
  })

  it('shows the words around a match in a message', () => {
    const content = 'We looked at the plan.\nThe marketing spend grew by twelve percent in the third quarter, mostly online.'
    expect(matchAgentChat('Plan review', content, 'Twelve  percent')).toEqual({
      title: null,
      snippet: {
        before: '…The marketing spend grew by ',
        match: 'twelve percent',
        after: ' in the third quarter, mostly…',
      },
    })
  })

  it('does not match a chat that has the words nowhere', () => {
    expect(matchAgentChat('Plan review', 'Nothing here', 'budget')).toBeNull()
    expect(matchAgentChat('Plan review', '', '  ')).toEqual({ title: null, snippet: null })
  })
})
