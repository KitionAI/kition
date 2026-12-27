import { beforeEach, describe, expect, it } from 'vitest'

import {
  attachAgentDocumentContext,
  detachAgentDocumentContext,
  isAgentDocumentDismissed,
  keptAgentDocumentContexts,
  releaseClosedAgentDocumentDismissals,
  resolveAgentDocumentContextPath,
  resolveAgentDocumentContextPaths,
} from './agentDocumentContexts'
import { nameAgentChats } from './agentChatStorage'
import { chatIdentity, keptByWorkspace } from './__fixtures__/chatIdentity'

describe('agent document context persistence', () => {
  beforeEach(() => {
    window.localStorage.clear()
    nameAgentChats('/workspace', [
      { id: 7, ...chatIdentity(7, 'alpha') }, { id: 8, ...chatIdentity(8, 'alpha') }, { id: 9, ...chatIdentity(7, 'beta') },
    ])
  })

  it('persists attached and detached session context per workspace', () => {
    keptAgentDocumentContexts.write(7, { attached: [], dismissed: ['Docs/Current.md'] })
    keptAgentDocumentContexts.write(8, {
      attached: ['Docs/Brief.md', 'Notes/Research.md'],
      dismissed: [],
    })

    const alpha = {
      7: { attached: [], dismissed: ['Docs/Current.md'] },
      8: { attached: ['Docs/Brief.md', 'Notes/Research.md'], dismissed: [] },
    }
    expect(keptAgentDocumentContexts.readAll([7, 8, 9])).toEqual(alpha)
    expect(keptByWorkspace('kition.agent.document-contexts.v3'), 'nothing is kept of the other workspace').toEqual({ alpha })
  })

  it('falls back to the active editor unless the session dismissed it', () => {
    const dismissed = { 7: { attached: [], dismissed: ['Docs/Current.md'] } }
    const attached = { 7: { attached: ['Docs/Attached.md', 'Notes/Research.md'], dismissed: [] } }
    expect(resolveAgentDocumentContextPath({}, 7, 'Docs/Current.md')).toBe('Docs/Current.md')
    expect(resolveAgentDocumentContextPath(dismissed, 7, 'Docs/Current.md')).toBe('')
    expect(resolveAgentDocumentContextPath(attached, 7, 'Docs/Current.md')).toBe('Docs/Current.md')
    expect(resolveAgentDocumentContextPaths(attached, 7, 'Docs/Current.md'))
      .toEqual(['Docs/Current.md', 'Docs/Attached.md', 'Notes/Research.md'])
  })
})

// Issue #90: the composer's context chip kept a document that was no longer open.
describe('the open document follows the active tab (issue #90)', () => {
  it('names the document open now, not the one open when a document was attached', () => {
    const contexts = { 7: attachAgentDocumentContext(undefined, 'Notes/Brief.md') }

    expect(resolveAgentDocumentContextPaths(contexts, 7, 'Draft.md')).toEqual(['Draft.md', 'Notes/Brief.md'])
    expect(resolveAgentDocumentContextPaths(contexts, 7, 'Docs/Other.md')).toEqual(['Docs/Other.md', 'Notes/Brief.md'])
  })

  it('names no document when no document is open, unless one was added on purpose', () => {
    expect(resolveAgentDocumentContextPaths({}, 7, '')).toEqual([])
    const contexts = { 7: attachAgentDocumentContext(undefined, 'Draft.md') }
    expect(resolveAgentDocumentContextPaths(contexts, 7, '')).toEqual(['Draft.md'])
  })

  it('keeps a dismissed open document out, and lets another open document in', () => {
    const contexts = { 7: detachAgentDocumentContext(undefined, 'Draft.md', 'Draft.md') }

    expect(resolveAgentDocumentContextPaths(contexts, 7, 'Draft.md')).toEqual([])
    expect(resolveAgentDocumentContextPaths(contexts, 7, 'Docs/Other.md')).toEqual(['Docs/Other.md'])
  })

  it('removing an attached document that is not open does not dismiss it for later', () => {
    const attached = { 7: attachAgentDocumentContext(undefined, 'Notes/Brief.md') }
    const contexts = { 7: detachAgentDocumentContext(attached[7], 'Notes/Brief.md', 'Draft.md') }

    expect(resolveAgentDocumentContextPaths(contexts, 7, 'Draft.md')).toEqual(['Draft.md'])
    expect(resolveAgentDocumentContextPaths(contexts, 7, 'Notes/Brief.md')).toEqual(['Notes/Brief.md'])
  })

  it('adding a dismissed document on purpose brings it back', () => {
    const dismissed = detachAgentDocumentContext(undefined, 'Draft.md', 'Draft.md')
    const contexts = { 7: attachAgentDocumentContext(dismissed, 'Draft.md') }

    expect(resolveAgentDocumentContextPaths(contexts, 7, 'Docs/Other.md')).toEqual(['Docs/Other.md', 'Draft.md'])
  })

  it('issue #90: a dismissed document comes back when it is opened again after another tab became active', () => {
    const dismissed = detachAgentDocumentContext(undefined, 'Draft.md', 'Draft.md')

    expect(releaseClosedAgentDocumentDismissals(dismissed, 'Draft.md')).toBe(dismissed)
    const released = releaseClosedAgentDocumentDismissals(dismissed, 'Docs/Other.md')
    expect(released).toEqual({ attached: [], dismissed: [] })
    expect(resolveAgentDocumentContextPaths({ 7: released }, 7, 'Draft.md')).toEqual(['Draft.md'])
    expect(releaseClosedAgentDocumentDismissals(dismissed, '')).toEqual({ attached: [], dismissed: [] })
  })

  it('issue #90: equivalent paths name one document', () => {
    const documents = [
      { kind: 'file', path: 'Docs/Current.md', name: 'Current.md', title: 'Current', format: 'markdown' },
    ] as const
    const attached = attachAgentDocumentContext(undefined, 'docs\\current.md', [...documents])

    expect(attached.attached).toEqual(['Docs/Current.md'])
    expect(resolveAgentDocumentContextPaths({ 7: attached }, 7, './Docs/Current.md', [...documents]))
      .toEqual(['Docs/Current.md'])
    expect(resolveAgentDocumentContextPaths({}, 7, 'docs\\a.md')).toEqual(['docs/a.md'])

    const dismissed = detachAgentDocumentContext(undefined, 'Docs/Current.md', 'docs\\current.md', [...documents])
    expect(dismissed.dismissed).toEqual(['Docs/Current.md'])
    expect(isAgentDocumentDismissed({ 7: dismissed }, 7, './docs/current.md', [...documents])).toBe(true)
    expect(resolveAgentDocumentContextPaths({ 7: dismissed }, 7, 'docs\\current.md', [...documents])).toEqual([])
    expect(attachAgentDocumentContext(dismissed, './docs/Current.md', [...documents]))
      .toEqual({ attached: ['Docs/Current.md'], dismissed: [] })
  })

  it('issue #90: stored items that are not paths are left out', () => {
    nameAgentChats('/workspace', [{ id: 7, ...chatIdentity(7, 'alpha') }])
    window.localStorage.setItem('kition.agent.document-contexts.v3', JSON.stringify({
      [`alpha/${chatIdentity(7).chat_id}`]: {
        attached: [{ toString: null }, 4, null, 'Notes/Brief.md'], dismissed: [{ toString: null }, 'Draft.md'],
      },
    }))

    expect(keptAgentDocumentContexts.readAll([7])).toEqual({
      7: { attached: ['Notes/Brief.md'], dismissed: ['Draft.md'] },
    })
  })
})
