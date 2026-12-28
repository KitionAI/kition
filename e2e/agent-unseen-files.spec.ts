import { expect, test } from '@playwright/test'
import { mockDocumentBridge } from './helpers/documentBridge'
import { openTreeFile } from './helpers/embeddedKit'
import { openNote, waitForNoteText } from './helpers/noteKit'

/**
 * What the person sees of the files an agent works on, with the kits' own editors: a file it only reads runs
 * in an editor nothing shows, one it changes gets a tab behind the open one, and one the person closed stays
 * closed until they ask for it. The test plays the runtime's end of the bridge.
 * Case: regressions/issue-agent-opens-a-read-file.
 */
test.setTimeout(180_000)

type Listed = { path: string; shown?: boolean; closedByPerson?: boolean }

test('an agent reads a closed note out of sight, and does not bring back what the person closed', async ({ page, baseURL }) => {
  let bridge!: Awaited<ReturnType<typeof mockDocumentBridge>>
  await openNote(page, baseURL!, 'Plan.md', '# Plan\n\nGoals for the quarter.\n', { 'Review.md': Buffer.from('# Review\n\nWe hired two people.\n') }, {
    persist: true,
    routes: async (target) => { bridge = await mockDocumentBridge(target) },
  })
  const tabs = page.locator('.document-tab-list .document-tab')
  const active = page.locator('.document-tab-list .document-tab.is-active')
  const listed = async () => {
    const answer = await bridge.request('kit/documents', {})
    return (answer.result as { documents: Listed[] }).documents.find((document) => document.path === 'Review.md')
  }
  const call = async (tool: string, args: Record<string, unknown>) => {
    const answer = await bridge.request('kit/call', { path: 'Review.md', kit: 'kit.note', tool, arguments: args })
    expect(answer.error, tool).toBeUndefined()
    return JSON.stringify(answer.result)
  }

  // The agent reads the note: its editor starts and answers, and nothing in the window changes.
  await bridge.request('workspace/openDocument', { path: 'Review.md', unseen: true })
  await expect.poll(listed, { timeout: 60_000 }).toMatchObject({ shown: false })
  expect(await call('run', { steps: [{ command: 'text.read', params: {} }], save: false })).toContain('We hired two people.')
  await expect(tabs).toHaveCount(1)
  await expect(active).toHaveAttribute('data-tab-title', 'Plan')
  await waitForNoteText(page, 'Goals for the quarter.')

  // It changes the note: the note has a tab now, behind the one the person is in.
  await call('run', { steps: [{ command: 'section.insert', params: { markdown: 'Then we grew.' } }], save: true })
  await expect(tabs).toHaveCount(2)
  await expect(active).toHaveAttribute('data-tab-title', 'Plan')
  expect((await listed())?.shown).toBeUndefined()
  // The same editor goes on in that tab: it draws the note, with the change.
  await openTreeFile(page, 'Review.md')
  await expect(active).toHaveAttribute('data-tab-title', 'Review')
  await waitForNoteText(page, 'Then we grew.')

  // The person closes it, and the agent goes on with it: it stays closed.
  await active.locator('.document-tab-close').click()
  await expect(tabs).toHaveCount(1)
  await bridge.request('workspace/openDocument', { path: 'Review.md' })
  await expect.poll(listed, { timeout: 60_000 }).toMatchObject({ shown: false, closedByPerson: true })
  await call('run', { steps: [{ command: 'section.insert', params: { markdown: 'Then we moved.' } }], save: true })
  await expect(tabs).toHaveCount(1)
  await expect(active).toHaveAttribute('data-tab-title', 'Plan')

  // The person asks to see it.
  await bridge.request('workspace/openDocument', { path: 'Review.md', asked: true })
  await expect(tabs).toHaveCount(2)
  await openTreeFile(page, 'Review.md')
  await waitForNoteText(page, 'Then we moved.')
})
