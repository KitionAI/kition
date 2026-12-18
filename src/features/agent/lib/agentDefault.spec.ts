import { describe, expect, it } from 'vitest'
import { newChatAgent } from './agentDefault'

const agents = [
  { id: 'kition' as const, installed: true },
  { id: 'codex' as const, installed: true },
  { id: 'grok' as const, installed: false },
]

describe('newChatAgent', () => {
  it('starts a new chat with the agent the person chose last', () => {
    expect(newChatAgent('codex', agents)).toBe('codex')
  })

  it('starts it with API when API was chosen last', () => {
    expect(newChatAgent('kition', agents)).toBe('kition')
  })

  it('falls back to API when the chosen agent is no longer installed', () => {
    expect(newChatAgent('grok', agents)).toBe('kition')
    expect(newChatAgent('claude', agents)).toBe('kition')
  })

  it('keeps the choice while the list of agents has not loaded', () => {
    expect(newChatAgent('grok', [{ id: 'kition', installed: true }])).toBe('grok')
  })
})
