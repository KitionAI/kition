import { describe, expect, it } from 'vitest'
import { checklistDestination, type ChecklistDestinationContext } from './checklistDestinations'

const WELCOME = 'Getting Started/Welcome.md'
const SAMPLE = 'Getting Started/Examples/Plan.kink'
const workspace: ChecklistDestinationContext = {
  documents: [
    { path: 'Notes/Ideas.md', kind: 'paper' },
    { path: SAMPLE, kind: 'ink' },
    { path: WELCOME, kind: 'paper' },
    { path: 'Data/Budget.kgrid', kind: 'grid' },
  ],
  samples: [WELCOME, 'Getting Started/Examples/Gone.kink', SAMPLE],
  activePath: '',
  openedKinds: [],
}

describe('where a Getting Started item takes the person', () => {
  it('opens the welcome note first, then the other samples, before the person\'s own documents', () => {
    expect(checklistDestination('openFile', workspace)).toEqual({ path: WELCOME })
    expect(checklistDestination('editAndSave', workspace)).toEqual({ path: WELCOME })
    expect(checklistDestination('openFile', { ...workspace, samples: [] })).toEqual({ path: 'Notes/Ideas.md' })
  })

  it('practises on the document in front when there is one', () => {
    const active = { ...workspace, activePath: 'Data/Budget.kgrid' }
    expect(checklistDestination('editAndSave', active)).toEqual({ path: 'Data/Budget.kgrid' })
    expect(checklistDestination('history', active)).toEqual({ path: 'Data/Budget.kgrid', then: 'history' })
    expect(checklistDestination('agentChange', active)).toEqual({ path: 'Data/Budget.kgrid', then: 'agent' })
  })

  it('opens a document of a kind the person has not opened yet for the second kind', () => {
    expect(checklistDestination('secondKind', { ...workspace, openedKinds: ['paper'] })).toEqual({ path: SAMPLE })
    expect(checklistDestination('secondKind', { ...workspace, openedKinds: ['paper', 'ink'] })).toEqual({ path: 'Data/Budget.kgrid' })
    expect(checklistDestination('secondKind', { ...workspace, activePath: SAMPLE, openedKinds: ['paper'] })).toEqual({ path: 'Data/Budget.kgrid' })
    expect(checklistDestination('secondKind', { ...workspace, openedKinds: ['paper', 'ink', 'grid'] })).toBe('newMenu')
  })

  it('offers the New menu in a workspace with no document, and AI Chat alone for the AI item', () => {
    const empty = { ...workspace, documents: [] }
    expect(checklistDestination('openFile', empty)).toBe('newMenu')
    expect(checklistDestination('history', empty)).toBe('newMenu')
    expect(checklistDestination('agentChange', empty)).toEqual({ path: null, then: 'agent' })
  })

  it('leaves the command palette to the window', () => {
    expect(checklistDestination('commandPalette', workspace)).toBeNull()
  })
})
