import { describe, expect, it } from 'vitest'
import { agentSaveCounter, checklistItemOfSave } from './kitSaveChecklist'

describe('the Getting Started item a save checks off', () => {
  it("is \"edit and save\" for the person's own edit", () => {
    expect(checklistItemOfSave({ dirty: true, lastBy: 'person', agentSaving: false })).toBe('editAndSave')
  })

  it("is nothing for the agent's edit saved, whoever saves it (the kit's autosave, the person): only the person's decision checks off the AI item", () => {
    expect(checklistItemOfSave({ dirty: true, lastBy: 'agent', agentSaving: false })).toBeNull()
  })

  it('is nothing for a save the agent asked for, or one with nothing unsaved', () => {
    expect(checklistItemOfSave({ dirty: true, lastBy: 'agent', agentSaving: true })).toBeNull()
    expect(checklistItemOfSave({ dirty: true, lastBy: 'person', agentSaving: true })).toBeNull()
    expect(checklistItemOfSave({ dirty: false, lastBy: 'person', agentSaving: false })).toBeNull()
  })

  it("tells the agent's saves while they run, also when one fails", async () => {
    const saves = agentSaveCounter()
    expect(saves.running()).toBe(false)
    let during = false
    await expect(saves.run(async () => {
      during = saves.running()
      return 'saved'
    })).resolves.toBe('saved')
    expect(during).toBe(true)
    expect(saves.running()).toBe(false)
    await expect(saves.run(async () => {
      throw new Error('refused')
    })).rejects.toThrow('refused')
    expect(saves.running()).toBe(false)
  })

  it("does not count a save that is not the agent's", async () => {
    const saves = agentSaveCounter()
    let during = true
    await saves.run(async () => {
      during = saves.running()
    }, false)
    expect(during).toBe(false)
  })
})
