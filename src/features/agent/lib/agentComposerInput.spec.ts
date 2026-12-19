import { describe, expect, it } from 'vitest'
import { AGENT_PASTED_TEXT_LIMIT, composeAgentMessage, groupAgentMentions } from './agentComposerInput'
import { editQueuedAgentMessage, enqueueAgentMessage, removeQueuedAgentMessage } from './agentMessageQueue'
import { findAgentSlashQuery, matchAgentSlashCommands } from './agentSlashCommands'

describe('slash commands', () => {
  it('reads a command only while it is the whole message', () => {
    expect(findAgentSlashQuery('/')).toBe('')
    expect(findAgentSlashQuery('/Hist')).toBe('hist')
    expect(findAgentSlashQuery('/new chat')).toBeNull()
    expect(findAgentSlashQuery('Compare a/b')).toBeNull()
  })

  it('offers /draft and /model only to Kition Agent', () => {
    expect(matchAgentSlashCommands('', { draftMode: true, models: true })).toEqual(['new', 'history', 'model', 'draft', 'compare', 'help'])
    expect(matchAgentSlashCommands('', { draftMode: false, models: false })).toEqual(['new', 'history', 'compare', 'help'])
    expect(matchAgentSlashCommands('h', { draftMode: true, models: true })).toEqual(['history', 'help'])
  })
})

describe('the composer message', () => {
  it('sends the typed text, then each pasted text', () => {
    expect(AGENT_PASTED_TEXT_LIMIT).toBe(2000)
    expect(composeAgentMessage(' Summarize ', [{ id: 'a', text: 'First\n' }, { id: 'b', text: 'Second' }])).toBe('Summarize\n\nFirst\n\nSecond')
    expect(composeAgentMessage('', [{ id: 'a', text: 'Only pasted' }])).toBe('Only pasted')
  })

  it('queues at the end, or first for ⌘↩, and edits or removes a queued message', () => {
    let queue = enqueueAgentMessage([], 'One')
    queue = enqueueAgentMessage(queue, 'Two')
    queue = enqueueAgentMessage(queue, 'Now', { next: true })
    queue = enqueueAgentMessage(queue, '   ')
    expect(queue.map((item) => item.text)).toEqual(['Now', 'One', 'Two'])
    queue = editQueuedAgentMessage(queue, queue[1].id, 'One, edited')
    queue = removeQueuedAgentMessage(queue, queue[2].id)
    expect(queue.map((item) => item.text)).toEqual(['Now', 'One, edited'])
    expect(editQueuedAgentMessage(queue, queue[0].id, ' ').map((item) => item.text)).toEqual(['One, edited'])
  })

  it('groups @ references and keeps the search order within a group', () => {
    const doc = (path: string) => ({ kind: 'file' as const, path, name: path, title: path })
    const grouped = groupAgentMentions({
      documents: [doc('w1'), doc('r1'), doc('o1'), doc('c'), doc('w2'), doc('o2')],
      currentPath: 'c',
      openPaths: new Set(['c', 'o1', 'o2']),
      recentPaths: new Set(['r1', 'o1']),
    })
    expect(grouped.map(({ document, group }) => `${group}:${document.path}`)).toEqual([
      'current:c', 'open:o1', 'open:o2', 'recent:r1', 'workspace:w1', 'workspace:w2',
    ])
  })
})
