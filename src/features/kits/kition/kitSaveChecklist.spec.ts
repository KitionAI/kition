import { describe, expect, it } from 'vitest'
import { agentSaveWrites, checklistItemOfSave } from './kitSaveChecklist'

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

  it("takes the one write of each of the agent's saves while it runs, also when one fails", async () => {
    const saves = agentSaveWrites()
    expect(saves.claimWrite()).toBe(false)
    let during: boolean[] = []
    await expect(saves.run(async () => {
      during = [saves.claimWrite(), saves.claimWrite()]
      return 'saved'
    })).resolves.toBe('saved')
    // The save's own write is the agent's; a second write while it runs (the person's save) is not.
    expect(during).toEqual([true, false])
    expect(saves.claimWrite()).toBe(false)
    await expect(saves.run(async () => {
      throw new Error('refused')
    })).rejects.toThrow('refused')
    expect(saves.claimWrite()).toBe(false)
  })

  it('gives each of two agent saves running at once its own write', async () => {
    const saves = agentSaveWrites()
    let release = () => {}
    const first = saves.run(() => new Promise<void>((resolve) => { release = resolve }))
    const writes = await saves.run(async () => [saves.claimWrite(), saves.claimWrite(), saves.claimWrite()])
    release()
    await first
    expect(writes).toEqual([true, true, false])
  })

  it("does not count a save that is not the agent's", async () => {
    const saves = agentSaveWrites()
    let during = true
    await saves.run(async () => {
      during = saves.claimWrite()
    }, false)
    expect(during).toBe(false)
  })
})
