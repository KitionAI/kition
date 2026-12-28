import { createHash } from 'node:crypto'
import fs from 'node:fs/promises'
import path from 'node:path'
import { expect, test } from '@playwright/test'
import { caretAfter, changedOnDisk, notePictures, noteText, openNote, waitForNoteText } from './helpers/noteKit'
import { canReadBlobBodies } from './helpers/requestBody'

/**
 * Markdown notes in the Note kit (`kit.note`) inside Kition: the kit's own editor in a frame, its
 * Rust engine in a worker (which lays the note out and draws it on a canvas), the file saved
 * through Kition, comments in the KDM state Kition keeps beside the file, and changes made on disk
 * reaching the open note (`document/fileChanged`).
 */
test.setTimeout(180_000)

/** An existing note, written with CRLF line endings by another editor. */
const PLAN = '# Plan\r\n\r\nGoals for the quarter.\r\n\r\n- Hire\r\n- Ship\r\n'

test('edits, comments on, and saves a note: the file keeps its line endings and never holds the comment', async ({ page, baseURL, browserName }, testInfo) => {
  const name = 'Plan.md'
  const { kit, saves } = await openNote(page, baseURL!, name, PLAN, {}, { persist: true })
  // Kition's tab names the note (the kit's top bar shows no file name).
  await expect(page.locator('.document-tab.is-active')).toHaveAttribute('data-tab-title', 'Plan')
  // kit-editor's editor frame, around the engine's canvas, in the kit's own default mode
  // (kit.json `ui.display`, Menus for the Note kit), which Kition presets.
  await expect(kit.locator('.kui-app')).toHaveAttribute('data-chosen-mode', 'menus')
  await expect(kit.locator('[data-testid="note-canvas"] canvas').first()).toBeVisible()
  await waitForNoteText(page, 'Goals for the quarter.')

  // Typing reaches the engine: the note is unsaved.
  await caretAfter(page, kit, 'Goals for the quarter.')
  await page.keyboard.type(' Then grow.')
  await waitForNoteText(page, 'Goals for the quarter. Then grow.')
  await expect(kit.getByTestId('note-unsaved')).toBeVisible()

  // A comment on the selection is the engine's command; it comes back to the editor.
  await caretAfter(page, kit, 'Ship', { select: true })
  // The comments panel is kit-editor's shared one (KitCommon), opened from the note's Comments button.
  await kit.getByTestId('note-comments').click()
  await kit.getByTestId('note-comments-panel-new').click()
  const composer = kit.locator('[data-testid="note-comments-panel"] textarea').first()
  await composer.fill('Which release?')
  await composer.press('ControlOrMeta+Enter')
  await expect(kit.getByTestId('note-comments-panel-thread')).toHaveCount(1)
  await expect(kit.getByTestId('note-comments-panel-thread-body')).toContainText('Which release?')
  await expect(kit.getByTestId('note-comments-panel-count')).toHaveText('1')
  await page.screenshot({ path: testInfo.outputPath('note-embedded.png') })

  await kit.getByTestId('note-save').click()
  await expect(kit.getByTestId('note-unsaved')).toHaveCount(0, { timeout: 30_000 })
  expect(saves.map((save) => save.path)).toEqual([name])
  if (canReadBlobBodies(browserName)) {
    expect(saves[0].bytes.toString('utf8')).toBe('# Plan\r\n\r\nGoals for the quarter. Then grow.\r\n\r\n- Hire\r\n- Ship\r\n')
  }

  // Opened again, the note has its comment back: Kition kept the KDM state beside the file.
  await page.reload()
  const again = page.frameLocator('[data-testid="kit-frame"][data-active="true"] [data-testid="kit-frame-window"]')
  await expect(again.getByTestId('note-editor')).toBeVisible({ timeout: 60_000 })
  await waitForNoteText(page, 'Then grow.')
  await expect(again.getByTestId('note-comments')).toHaveText('1', { timeout: 30_000 })
})

test('a note follows its file changed on disk: in place without unsaved edits, by the person’s choice with them', async ({ page, baseURL }) => {
  const name = 'Plan.md'
  const original = '# Plan\n\nGoals for the quarter.\n\nClosing words.\n'
  const { kit, host } = await openNote(page, baseURL!, name, original, {}, { persist: true })
  const file = path.join(host.root, name)

  // No unsaved edits: the change shows at once, merged into the open note (no question, the
  // caret where it was).
  const outside = original.replace('Closing words.', 'Closing words, edited outside.')
  await caretAfter(page, kit, 'Goals for the quarter.')
  await fs.writeFile(file, outside)
  await changedOnDisk(host, name)
  await expect.poll(() => noteText(page), { timeout: 10_000 }).toBe(outside)
  await expect(kit.getByTestId('note-disk-changed')).toHaveCount(0)
  await expect(kit.getByTestId('note-unsaved')).toHaveCount(0)

  // Unsaved edits: the person chooses, and a merge keeps both sides.
  await caretAfter(page, kit, 'Goals for the quarter.')
  await page.keyboard.type(' Mine.')
  await expect(kit.getByTestId('note-unsaved')).toBeVisible()
  const theirs = outside.replace('Closing words, edited outside.', 'Closing words, edited outside again.')
  await fs.writeFile(file, theirs)
  await changedOnDisk(host, name)
  await expect(kit.getByTestId('note-disk-changed')).toBeVisible({ timeout: 10_000 })
  await kit.getByTestId('note-disk-merge').click()
  await expect(kit.getByTestId('note-disk-changed')).toHaveCount(0)
  await expect.poll(() => noteText(page)).toBe('# Plan\n\nGoals for the quarter. Mine.\n\nClosing words, edited outside again.\n')
})

test('a note saves itself a moment after the last change', async ({ page, baseURL, browserName }) => {
  const name = 'Plan.md'
  const { kit, saves } = await openNote(page, baseURL!, name, '# Plan\n\nGoals for the quarter.\n', {}, { persist: true, autosave: true })
  await caretAfter(page, kit, 'Goals for the quarter.')
  await page.keyboard.type(' Saved by itself.')
  await expect.poll(() => saves.length, { timeout: 15_000 }).toBeGreaterThan(0)
  await expect(kit.getByTestId('note-unsaved')).toHaveCount(0)
  expect(saves.every((save) => save.path === name)).toBe(true)
  if (canReadBlobBodies(browserName)) expect(saves.at(-1)!.bytes.toString('utf8')).toBe('# Plan\n\nGoals for the quarter. Saved by itself.\n')
})

test('keeps a CRLF note with a byte order mark byte for byte, unedited and edited', async ({ page, baseURL, browserName }) => {
  test.skip(!canReadBlobBodies(browserName), 'the saved bytes are read from the request body')
  const name = 'Bom.md'
  const original = '\ufeff# Bom\r\n\r\nFirst line.\r\n'
  const { kit, saves } = await openNote(page, baseURL!, name, original, {}, { persist: true })
  await caretAfter(page, kit, 'First line.')
  await page.keyboard.type(' Edited.')
  await kit.getByTestId('note-save').click()
  await expect.poll(() => saves.length).toBeGreaterThan(0)
  const saved = saves.at(-1)!.bytes
  expect([...saved.subarray(0, 3)]).toEqual([0xef, 0xbb, 0xbf])
  expect(saved.toString('utf8')).toBe('\ufeff# Bom\r\n\r\nFirst line. Edited.\r\n')
})

test('an image pasted into a note is kept in the workspace’s asset store and linked by its hash', async ({ page, baseURL, browserName }) => {
  const name = 'Notes/Pictures.md'
  const { kit, host } = await openNote(page, baseURL!, name, '# Pictures\n\nThe end.\n', {}, { persist: true })
  const png = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAIAAAD91JpzAAAAEElEQVR4nGMIc70CRAwQCgAmOgW99kNaOgAAAABJRU5ErkJggg==', 'base64')
  const hash = createHash('sha256').update(png).digest('hex')
  // On a line of its own, so the note draws the picture once the caret leaves it.
  await caretAfter(page, kit, 'The end.')
  await page.keyboard.press('Enter')
  await kit.getByTestId('kit-text-sink').evaluate((sink, bytes) => {
    const data = new DataTransfer()
    data.items.add(new File([new Uint8Array(bytes)], 'dot.png', { type: 'image/png' }))
    sink.dispatchEvent(new ClipboardEvent('paste', { clipboardData: data, bubbles: true, cancelable: true }))
  }, [...png])
  // The kit keeps it through the host's asset store (`asset.put`, kition.kits.assets): one object named by its hash,
  // in the workspace's `.kition/objects/sha256/`; nothing is written beside the note.
  const stored = path.join(host.root, '.kition', 'objects', 'sha256', hash.slice(0, 2), hash)
  await expect.poll(() => fs.stat(stored).then(() => true, () => false), { timeout: 15_000 }).toBe(true)
  if (canReadBlobBodies(browserName)) expect((await fs.readFile(stored)).equals(png)).toBe(true)
  expect((await fs.readdir(path.join(host.root, 'Notes'))).filter((file) => file.endsWith('.png'))).toEqual([])
  // The note links it by its hash, and draws it once the caret is elsewhere.
  await expect.poll(() => noteText(page)).toContain(`](kition-asset:${hash})`)
  // The link wraps onto a second row: two rows up leaves its line.
  await page.keyboard.press('ArrowUp')
  await page.keyboard.press('ArrowUp')
  await expect.poll(() => notePictures(page), { timeout: 15_000 }).toEqual([expect.stringContaining(hash)])
})

test('a press in the open note closes a menu of the file tree or of a tab', async ({ page, baseURL }) => {
  const { kit } = await openNote(page, baseURL!, 'Plan.md', '# Plan\n\nGoals for the quarter.\n')
  await waitForNoteText(page, 'Goals for the quarter.')
  const frame = (await page.locator('[data-testid="kit-frame"][data-active="true"] [data-testid="kit-frame-window"]').boundingBox())!
  // Low in the page, clear of the menus.
  const pressNote = () => page.mouse.click(frame.x + frame.width * 0.75, frame.y + frame.height * 0.85)

  await page.locator('.document-tree-row', { hasText: 'Plan' }).first().click({ button: 'right' })
  await expect(page.locator('.document-tree-menu')).toBeVisible()
  await pressNote()
  await expect(page.locator('.document-tree-menu')).toHaveCount(0)

  await page.locator('.document-tab.is-active').click({ button: 'right' })
  await expect(page.locator('.workspace-tab-context-menu')).toBeVisible()
  await pressNote()
  await expect(page.locator('.workspace-tab-context-menu')).toHaveCount(0)

  // With no menu open the note has its presses again.
  await caretAfter(page, kit, 'Goals for the quarter.')
  await page.keyboard.type(' Then grow.')
  await waitForNoteText(page, 'Goals for the quarter. Then grow.')
})
