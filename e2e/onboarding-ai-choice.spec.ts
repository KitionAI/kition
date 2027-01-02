import { expect, test, type Page } from '@playwright/test'

import { openKitWorkspace, openTreeFile } from './helpers/embeddedKit'
import { fulfillJson } from './helpers/mockApi'

/** No network beyond this computer: every request to another host fails. */
async function offline(page: Page, blocked: string[]) {
  await page.route(/^https?:\/\/(?!(?:127\.0\.0\.1|localhost|\[::1\])[:/])/, async (route) => {
    blocked.push(route.request().url())
    await route.abort('internetdisconnected')
  })
}

/** The install-level state (`kition.desktop.state.v1.json`) the desktop shell keeps, here in memory. */
function desktopStateFile() {
  const file: { state: Record<string, unknown> | null; revision: number } = { state: null, revision: 0 }
  return {
    file,
    overrides: {
      read_desktop_state: () => ({ state: file.state, revision: file.revision }),
      // Stored only over the revision the window read, as the shell does.
      update_desktop_state: ({ request }: Record<string, any>) => {
        const written = request?.expected_revision === file.revision
        if (written) {
          file.state = request.state
          file.revision += 1
        }
        return { state: file.state, revision: file.revision, written }
      },
    },
  }
}

const AGENTS = [
  { id: 'kition', name: 'Kition Agent', kind: 'builtin', installed: true },
  { id: 'codex', name: 'Codex', kind: 'app-server', installed: true },
  { id: 'gemini', name: 'Gemini', kind: 'acp', installed: false, install_url: 'https://example.test/install-gemini' },
]

test('a first launch reaches a visible edit with no dialog, offline and with no model', async ({ page, baseURL }) => {
  test.setTimeout(90_000)
  const blocked: string[] = []
  const started = Date.now()
  // An empty workspace: its first run adds Getting Started and opens the welcome note.
  const { host } = await openKitWorkspace(page, baseURL!, {}, { routes: (p) => offline(p, blocked) })
  try {
    const kit = page.frameLocator('[data-testid="kit-frame"][data-active="true"] [data-testid="kit-frame-window"]')
    await expect(kit.getByTestId('note-text')).toContainText('Welcome to Kition', { timeout: 60_000 })
    await expect(page.getByRole('dialog')).toHaveCount(0)
    await expect(page.getByTestId('first-run-activation')).toHaveCount(0)

    // A click in the welcome text, then typing at the end of its line.
    await kit.getByTestId('note-canvas').click({ position: { x: 300, y: 270 } })
    await expect(kit.getByTestId('kit-text-sink')).toBeFocused()
    await page.keyboard.press('End')
    await page.keyboard.type(' My first edit.')
    await expect(kit.getByTestId('note-text')).toContainText('My first edit.')
    expect(Date.now() - started).toBeLessThan(60_000)
    // Nothing asked anything on the way.
    await expect(page.getByRole('dialog')).toHaveCount(0)
    await expect(page.getByTestId('agent-ai-choice')).toHaveCount(0)
  } finally {
    await host.dispose()
  }
})

test('AI Chat asks how to use AI inline, offline and with no model, and Not now is kept', async ({ page, baseURL }) => {
  test.setTimeout(90_000)
  const blocked: string[] = []
  const store = desktopStateFile()
  const { host } = await openKitWorkspace(page, baseURL!, { 'Plan.md': Buffer.from('# Plan\n\nThree steps.\n') }, {
    desktop: { overrides: store.overrides },
    routes: async (p) => {
      await offline(p, blocked)
      await p.route('**/api/v1/agent/agents', (route) => fulfillJson(route, { code: 200, data: { items: AGENTS } }))
    },
  })
  const choice = page.getByTestId('agent-ai-choice')
  // This test answers the question itself.
  await page.removeLocatorHandler(choice)
  try {
    await page.getByRole('button', { name: 'Open AI Chat' }).click()
    await expect(choice).toBeVisible({ timeout: 30_000 })
    // Inline in the panel, in the starters' place: no dialog, and the composer stays.
    await expect(page.getByRole('dialog')).toHaveCount(0)
    await expect(page.getByTestId('agent-empty-state').getByTestId('agent-ai-choice')).toBeVisible()
    await expect(page.getByTestId('agent-composer-input')).toBeVisible()
    await expect(choice.getByRole('heading', { name: 'Choose how to use AI' })).toBeVisible()
    await expect(choice).toContainText('Kition account')
    await expect(choice).toContainText('Use Kition Cloud models, paid for with credits.')
    await expect(choice.getByTestId('agent-ai-choice-api-key')).toHaveText('Open Models & providers')
    await expect(choice.getByTestId('agent-ai-choice-agent-codex')).toContainText('Installed')
    await expect(choice.getByTestId('agent-ai-choice-agent-gemini')).toContainText('Not installed')
    await expect(choice.getByRole('button', { name: 'Install Gemini' })).toBeVisible()
    await expect(choice).toContainText('You can change this any time in Settings › AI.')

    // Nothing blocks the workspace: a document opens beside the question.
    const kit = await openTreeFile(page, 'Plan.md')
    await expect(kit.getByTestId('note-text')).toContainText('Three steps.', { timeout: 60_000 })
    await expect(choice).toBeVisible()

    // The keyboard alone answers it.
    await choice.getByRole('button', { name: 'Not now' }).focus()
    await page.keyboard.press('Enter')
    await expect(choice).toHaveCount(0)
    // The normal empty state, with a quiet way to set AI up.
    await expect(page.getByTestId('agent-empty-configure-model')).toBeVisible()
    expect(store.file.state).toMatchObject({ onboarding: { aiChoice: 'notNow' } })

    await page.reload()
    await expect(page.getByTestId('document-tree')).toBeVisible({ timeout: 30_000 })
    // AI Chat is open again by itself, as it was left.
    await expect(page.getByTestId('agent-empty-configure-model')).toBeVisible({ timeout: 30_000 })
    await expect(page.getByRole('button', { name: 'Open AI Chat' })).toHaveCount(0)
    await expect(choice).toHaveCount(0)
    // Offline throughout: nothing of this reached another host.
    expect(blocked.filter((url) => !url.startsWith('https://example.test/'))).toEqual([])
  } finally {
    await host.dispose()
  }
})
