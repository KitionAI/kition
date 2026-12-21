import fs from 'node:fs/promises'
import os from 'node:os'
import path from 'node:path'
import { expect, test, type FrameLocator, type Page } from '@playwright/test'
import { caretAfter, openNote, waitForNoteText } from './helpers/noteKit'

/**
 * The GitHub star prompt (`src/features/starPrompt/`) in the desktop app: the install-level usage
 * state file is seeded with eight days of real use one save short of 20, a save in a note is the
 * value moment, and the card asks once. Star on GitHub goes through the system's browser opener,
 * the card never comes back, and no request leaves this computer.
 */
test.setTimeout(180_000)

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
  const stateDir = await fs.mkdtemp(path.join(os.tmpdir(), 'kition-star-prompt-'))
  const stateFile = path.join(stateDir, 'kition.desktop.state.v1.json')
  await fs.writeFile(stateFile, JSON.stringify({
    firstLaunchAt: new Date(Date.now() - 10 * DAY).toISOString(),
    activeDays: 8,
    lastActiveDay: null,
    savedEdits: 19,
    agentTasksDone: 0,
    onboarding: { flowVersion: 0, closedAt: null, outcome: null, checklist: {} },
    starPrompt: { completed: false, nextThreshold: 1, deferredUntil: null, askedCount: 0 },
    tips: { seen: [] },
    whatsNewSeenVersion: null,
  }))
  const readState = async () => JSON.parse(await fs.readFile(stateFile, 'utf8'))

  const name = 'Plan.md'
  const { kit, host } = await openNote(page, baseURL!, name, '# Plan\n\nGoals for the quarter.\n', {}, {
    persist: true,
    desktop: {
      // The shell keeps the state as one JSON file in its data folder (src-tauri/src/desktop_state.rs).
      overrides: {
        read_desktop_state: async () => ({ state: await readState() }),
        write_desktop_state: async ({ request }) => {
          await fs.writeFile(stateFile, JSON.stringify(request?.state))
          return null
        },
      },
    },
  })
  try {
    // The network watcher follows the whole flow, from the value moment on.
    const requests: string[] = []
    page.on('request', (request) => requests.push(request.url()))
    const card = page.getByTestId('star-prompt')
    await expect(card).toHaveCount(0)

    // The 20th save is the value moment: the card asks, once, at the window's bottom right.
    await typeAndSave(page, kit, 'Goals for the quarter.', ' Ship it.')
    await expect(card).toBeVisible({ timeout: 15_000 })
    await expect(card).toHaveCount(1)
    await expect(card).toContainText('Enjoying Kition?')
    await expect(card).toHaveAttribute('data-placement', 'bottom-end')
    expect((await readState()).savedEdits).toBe(20)

    await card.getByTestId('star-prompt-primary').click()
    await expect(card).toHaveCount(0)
    const opened = host.calls.filter((call) => call.command === 'open_external_url')
    expect(opened.map((call) => call.args.url)).toEqual([REPOSITORY])
    await expect.poll(async () => (await readState()).starPrompt.completed).toBe(true)

    // More saves, and a new session, never bring it back.
    await typeAndSave(page, kit, 'Ship it.', ' Then grow.')
    await page.reload()
    const again = page.frameLocator('[data-testid="kit-frame"][data-active="true"] [data-testid="kit-frame-window"]')
    await expect(again.getByTestId('note-editor')).toBeVisible({ timeout: 60_000 })
    await typeAndSave(page, again, 'Then grow.', ' Again.')
    await page.waitForTimeout(3_000)
    await expect(card).toHaveCount(0)
    // The ask counted when the card showed; the star ended the prompt.
    expect((await readState()).starPrompt).toMatchObject({ completed: true, askedCount: 1 })
    expect(host.calls.filter((call) => call.command === 'open_external_url')).toHaveLength(1)

    expect(requests.filter(leavesTheComputer)).toEqual([])
    expect(requests.filter((url) => url.includes('github'))).toEqual([])
  } finally {
    await host.dispose()
    await fs.rm(stateDir, { recursive: true, force: true })
  }
})
