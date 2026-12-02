import fs from 'node:fs/promises'
import path from 'node:path'
import { expect, test } from '@playwright/test'
import { keepKitChannels, noteGesture, requestFromNote } from './helpers/kitChannel'
import { caretAfter, openNote, pressCommand, waitForNoteText } from './helpers/noteKit'

test('an export reveals its returned path even when the kit requests no file grants', async ({ page, baseURL }) => {
  await keepKitChannels(page)
  const { host, kit } = await openNote(page, baseURL!, 'Plan.md', '# Plan', {}, {
    persist: true,
    routes: async () => {
      await page.route('**/kits/note-ui/kit.json', async (route) => {
        const manifest = await (await route.fetch()).json()
        delete manifest.files
        await route.fulfill({ json: manifest })
      })
    },
  })
  try {
    const written = await requestFromNote(page, 'host/write', { path: 'Plan.html', mode: 'export' }, '<p>Plan</p>')
    expect(written.result?.path).toBe('Plan.html')
    await noteGesture(kit)
    expect((await requestFromNote(page, 'files/reveal', { path: 'Plan.html' })).result).toEqual({ revealed: true })
    expect(host.calls.filter(call => call.command === 'reveal_workspace_folder').map(call => call.args.request)).toEqual([{ path: 'Plan.html' }])
  } finally {
    await host.dispose()
  }
})

test('a committed handle reveals the chosen file until the kit releases it', async ({ page, baseURL }) => {
  await keepKitChannels(page)
  const { host, kit } = await openNote(page, baseURL!, 'Plan.md', '# Plan', { 'Exports/One.pdf': Buffer.from('old') })
  try {
    await noteGesture(kit)
    const choosing = requestFromNote(page, 'files/pick', { purpose: 'Export', mode: 'save', accept: ['pdf'], suggestedName: 'Two.pdf' })
    await page.getByTestId('kit-file-picker-entry').filter({ hasText: 'Exports' }).click()
    await page.getByTestId('kit-file-picker-confirm').click()
    const handle = (await choosing).result!.files[0].handle
    await noteGesture(kit)
    expect((await requestFromNote(page, 'files/reveal', { handle })).error?.data?.reason).toBe('file-not-granted')
    expect((await requestFromNote(page, 'files/write', { handle, offset: 0, final: true }, '%PDF')).error).toBeUndefined()
    await noteGesture(kit)
    expect((await requestFromNote(page, 'files/reveal', { handle })).result).toEqual({ revealed: true })
    expect(host.calls.filter(call => call.command === 'reveal_workspace_folder').map(call => call.args.request)).toEqual([{ path: 'Exports/Two.pdf' }])
    await requestFromNote(page, 'files/release', { handles: [handle] })
    expect((await requestFromNote(page, 'files/reveal', { handle })).error?.data?.reason).toBe('file-not-granted')
  } finally {
    await host.dispose()
  }
})

test('File > Save As opens the edited document at the new path and leaves the source file intact', async ({ page, baseURL }) => {
  const { host, kit } = await openNote(page, baseURL!, 'Draft.md', 'Original', {}, { persist: true })
  try {
    await caretAfter(page, kit, 'Original')
    await page.keyboard.insertText('Current text')
    await waitForNoteText(page, 'Current text')
    await host.emit('desktop:menu', { action: 'file.saveAs' })
    await page.getByTestId('kit-file-picker-name').fill('Second.md')
    await page.getByTestId('kit-file-picker-confirm').click()
    await expect.poll(async () => fs.readFile(path.join(host.root, 'Second.md'), 'utf8').catch(() => '')).toContain('Current text')
    expect(await fs.readFile(path.join(host.root, 'Draft.md'), 'utf8')).toBe('Original')
    await expect(page.locator('[data-active="true"][data-testid="kit-frame"]')).toHaveAttribute('data-path', 'Second.md')
    await waitForNoteText(page, 'Current text')
    await expect(page.locator('[data-testid="kit-frame"][data-path="Draft.md"]')).toHaveCount(0)
    await caretAfter(page, kit, 'Current text')
    await expect(kit.getByTestId('kit-text-sink')).toBeFocused()
    await page.keyboard.insertText('Later edit')
    await waitForNoteText(page, 'Later edit')
    await pressCommand(page, kit, 's')
    await expect.poll(() => fs.readFile(path.join(host.root, 'Second.md'), 'utf8')).toContain('Later edit')
    expect(await fs.readFile(path.join(host.root, 'Draft.md'), 'utf8')).toBe('Original')
  } finally {
    await host.dispose()
  }
})
