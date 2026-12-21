import { readFileSync } from 'node:fs'
import fs from 'node:fs/promises'
import os from 'node:os'
import path from 'node:path'
import { expect, test, type FrameLocator, type Page } from '@playwright/test'
import { caretAfter, openNote, waitForNoteText } from './helpers/noteKit'

/**
 * The GitHub star prompt (`src/features/starPrompt/`) in the desktop app: the install-level usage
 * state file is seeded with eight days of real use one save short of 20 (the editor's tip seen in
 * an earlier session), a save in a note is the value moment, and the card asks once. Star on GitHub goes through the system's browser opener,
 * and then only the answer keeps the card away: past the cooldown with far more use, in the same
 * run and in the next one. No request leaves this computer, from the first navigation on.
 */
test.setTimeout(180_000)

const APP_VERSION = (JSON.parse(readFileSync(new URL('../package.json', import.meta.url), 'utf8')) as { version: string }).version
const DAY = 24 * 60 * 60 * 1000
const REPOSITORY = 'https://github.com/KitionAI/kition'
const LOOPBACK = new Set(['127.0.0.1', 'localhost', '[::1]', '::1'])

/** Requests to anything but this computer (the dev server and the mocked runtime are on loopback). */
function leavesTheComputer(url: string) {
  const parsed = new URL(url)
  return /^(https?|wss?):$/.test(parsed.protocol) && !LOOPBACK.has(parsed.hostname)
}

async function typeAndSave(page: Page, kit: FrameLocator, after: string, text: string) {
  await caretAfter(page, kit, after)
  await page.keyboard.type(text)
  await waitForNoteText(page, `${after}${text}`)
  await kit.getByTestId('note-save').click()
  await expect(kit.getByTestId('note-unsaved')).toHaveCount(0, { timeout: 30_000 })
}

test('asks for a star once after real use, opens GitHub through the system browser, never returns, and sends no request', async ({ page, baseURL }) => {
  // The network watcher follows the whole run, from the first navigation on.
  const requests: string[] = []
  page.on('request', (request) => requests.push(request.url()))
  page.on('websocket', (socket) => requests.push(socket.url()))

  const stateDir = await fs.mkdtemp(path.join(os.tmpdir(), 'kition-star-prompt-'))
  const stateFile = path.join(stateDir, 'kition.desktop.state.v1.json')
  // The shell keeps the state as one JSON file in its data folder, with its revision
  // (src-tauri/src/desktop_state.rs).
  const readStored = async () => JSON.parse(await fs.readFile(stateFile, 'utf8')) as Record<string, unknown> & { revision: number }
  const readState = async () => {
    const { revision: _revision, ...state } = await readStored()
    return state as Record<string, any>
  }
  /** Stores `state` as another window (or the shell) would: at the next revision. */
  const storeState = async (state: Record<string, unknown>) => {
    const revision = await fs.readFile(stateFile, 'utf8').then((raw) => Number(JSON.parse(raw).revision ?? 0), () => 0)
    await fs.writeFile(stateFile, JSON.stringify({ ...state, revision: revision + 1 }))
  }
  await storeState({
    firstLaunchAt: new Date(Date.now() - 10 * DAY).toISOString(),
    activeDays: 8,
    lastActiveDay: null,
    savedEdits: 19,
    agentTasksDone: 0,
    onboarding: { flowVersion: 0, closedAt: null, outcome: null, checklist: {} },
    starPrompt: { completed: false, nextThreshold: 1, deferredUntil: null, askedCount: 0 },
    // The editor's tip showed in an earlier session. Proactive cards show one at a time, and a tip
    // shown when the note opens keeps its place until it is closed, so a save would wait behind it.
    tips: { seen: ['editorCommands'] },
    whatsNewSeenVersion: null,
    // This version ran before: no update.
    lastRunVersion: APP_VERSION,
  })
  // One run of the app; the test starts the next one.
  const run = { id: `${Date.now()}-1`, startedAt: Date.now() }

  const name = 'Plan.md'
  const { kit, host } = await openNote(page, baseURL!, name, '# Plan\n\nGoals for the quarter.\n', {}, {
    persist: true,
    desktop: {
      overrides: {
        read_desktop_state: async () => {
          const { revision, ...state } = await readStored()
          return { state, revision }
        },
        update_desktop_state: async ({ request }) => {
          const { revision, ...state } = await readStored()
          if (request?.expected_revision !== revision) return { written: false, state, revision }
          const next = request?.state as Record<string, unknown>
          await fs.writeFile(stateFile, JSON.stringify({ ...next, revision: revision + 1 }))
          return { written: true, state: next, revision: revision + 1 }
        },
        desktop_session: () => ({ ...run }),
      },
    },
  })
  try {
    const card = page.getByTestId('star-prompt')
    await expect(card).toHaveCount(0)

    // The 20th save is the value moment: the card asks, once, at the window's bottom right.
    await typeAndSave(page, kit, 'Goals for the quarter.', ' Ship it.')
    await expect(card).toBeVisible({ timeout: 15_000 })
    await expect(card).toHaveCount(1)
    await expect(card).toContainText('Enjoying Kition?')
    await expect(card).toHaveAttribute('data-placement', 'bottom-end')
    // The ask was stored before the card showed.
    expect(await readState()).toMatchObject({ savedEdits: 20, starPrompt: { askedCount: 1 } })

    await card.getByTestId('star-prompt-primary').click()
    await expect(card).toHaveCount(0)
    const opened = host.calls.filter((call) => call.command === 'open_external_url')
    expect(opened.map((call) => call.args.url)).toEqual([REPOSITORY])
    await expect.poll(async () => (await readState()).starPrompt.completed).toBe(true)

    // Past the cooldown and far past twice the use: without the answer, the next save would ask.
    await storeState({ ...(await readState()), savedEdits: 10_000, starPrompt: { ...(await readState()).starPrompt, deferredUntil: null } })
    await typeAndSave(page, kit, 'Ship it.', ' Then grow.')
    await page.waitForTimeout(3_000)
    await expect(card).toHaveCount(0)

    // The next run of the app: no update, and still the answer keeps it away.
    run.id = `${Date.now()}-2`
    run.startedAt = Date.now()
    await page.reload()
    const again = page.frameLocator('[data-testid="kit-frame"][data-active="true"] [data-testid="kit-frame-window"]')
    await expect(again.getByTestId('note-editor')).toBeVisible({ timeout: 60_000 })
    await typeAndSave(page, again, 'Then grow.', ' Again.')
    await page.waitForTimeout(3_000)
    await expect(card).toHaveCount(0)
    expect(await readState()).toMatchObject({ lastRunVersion: APP_VERSION, starPrompt: { completed: true, askedCount: 1 } })
    expect(await readState()).not.toHaveProperty('updatedInSession')
    expect(host.calls.filter((call) => call.command === 'open_external_url')).toHaveLength(1)

    expect(requests.length).toBeGreaterThan(0)
    expect(requests.filter(leavesTheComputer)).toEqual([])
    expect(requests.filter((url) => url.includes('github'))).toEqual([])
  } finally {
    await host.dispose()
    await fs.rm(stateDir, { recursive: true, force: true })
  }
})
