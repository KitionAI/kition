import { expect, test } from '@playwright/test'

import { kitEngine, openInKitFrame, requireKitPackage } from './helpers/embeddedKit'
import { openNote } from './helpers/noteKit'

// The command and search palettes (Mod+K, Mod+Shift+F) are covered by
// app-shell.spec.ts; this file covers the tab shortcut and its guards. The note's
// editor forwards Kition's shortcuts from inside its frame.

test('Cmd/Ctrl+W closes the active tab and ignores extra modifiers', async ({ page, baseURL }) => {
  const { kit } = await openNote(page, baseURL!, 'notes/hello.md', '# Hello\n\nBody text\n')
  const tabs = page.locator('.document-tab-list .document-tab')
  await expect(tabs).toHaveCount(1)

  await expect(kit.getByTestId('note-text')).toContainText('Body text')
  await kit.getByTestId('note-canvas').click({ position: { x: 40, y: 40 } })
  await page.keyboard.press('ControlOrMeta+Shift+W')
  await expect(tabs).toHaveCount(1)
  await page.keyboard.press('ControlOrMeta+Alt+W')
  await expect(tabs).toHaveCount(1)

  await page.keyboard.press('ControlOrMeta+W')
  await expect(tabs).toHaveCount(0)
})

test('Cmd/Ctrl+Shift+O pressed inside a document opens Switch workspace (regressions/issue-106)', async ({ page, baseURL }) => {
  const { kit } = await openNote(page, baseURL!, 'notes/hello.md', '# Hello\n\nBody text\n')
  await expect(kit.getByTestId('note-text')).toContainText('Body text')
  await kit.getByTestId('note-canvas').click({ position: { x: 40, y: 40 } })
  await page.keyboard.press('ControlOrMeta+Shift+O')
  await expect(page.getByTestId('workspace-launcher')).toBeVisible()
})

test('Cmd/Ctrl+Shift+O stays Create Outlines in a drawing, also while there is no text to outline (regressions/issue-106)', async ({ page, baseURL }) => {
  const engine = kitEngine<{ VectorDocument: { create(name: string, width: number, height: number): { save(): Uint8Array; free(): void } } }>('vector', 'kition_vector_kit')
  requireKitPackage('vector', engine.built, 'the Vector kit is missing')
  const doc = (await engine.load()).VectorDocument.create('Logo.kvector', 400, 300)
  const bytes = Buffer.from(doc.save())
  doc.free()
  const { kit } = await openInKitFrame(page, baseURL!, 'Logo.kvector', bytes)
  await expect(kit.getByTestId('vector-status')).toBeVisible({ timeout: 60_000 })
  await kit.getByTestId('vector-canvas-region').click({ position: { x: 20, y: 20 } })
  await page.keyboard.press('ControlOrMeta+Shift+O')
  // Kition asks the drawing for its commands before it leaves the key to it.
  await page.waitForTimeout(1_000)
  await expect(page.getByTestId('workspace-launcher')).toHaveCount(0)
  // The same frame does pass Kition's keys on.
  await page.keyboard.press('ControlOrMeta+.')
  await expect(page.getByTestId('command-palette')).toBeVisible()
})
