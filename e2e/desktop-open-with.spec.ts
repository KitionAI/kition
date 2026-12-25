import fs from 'node:fs/promises'
import os from 'node:os'
import path from 'node:path'
import { expect, test } from '@playwright/test'
import { installDesktopHost } from './helpers/desktopHost'
import { mockLocalWorkspaceApi } from './helpers/mockApi'

test('Open With selects the requested tab at launch, opens an outside file where it is, and reuses tabs', async ({ page, baseURL }) => {
  const outside = await fs.mkdtemp(path.join(os.tmpdir(), 'kition-open-with-'))
  const pitch = path.join(outside, 'Opening pitch.pptx')
  const pending: unknown[] = [{ path: 'Loan proposal.docx' }]
  const host = await installDesktopHost(page, {
    platform: 'win32',
    overrides: {
      take_open_files: () => pending.splice(0),
      // The shell reads the outside file by its token; the page never sees its path.
      read_external_file: async (args) => {
        expect(args).toEqual({ token: 'pitch-token' })
        return { rawResponseBase64: (await fs.readFile(pitch)).toString('base64') }
      },
      stamp_external_file: () => '1-1',
      forget_external_file: () => null,
    },
  })
  try {
    const sample = path.join(process.cwd(), 'public', 'onboarding', 'project')
    await fs.copyFile(path.join(sample, 'Quarterly report.docx'), path.join(host.root, 'Loan proposal.docx'))
    await fs.copyFile(path.join(sample, 'Introducing Kition.pptx'), pitch)
    await mockLocalWorkspaceApi(page)
    await page.goto(baseURL!, { waitUntil: 'domcontentloaded' })
    const active = page.locator('.document-tab.is-active')
    await expect(active).toHaveAttribute('data-tab-title', 'Loan proposal', { timeout: 20_000 })

    pending.push({ external: 'pitch-token', name: 'Opening pitch.pptx' })
    await host.emit('desktop:open-files', null)
    await expect(active).toHaveAttribute('data-tab-title', 'Opening pitch')
    // Nothing was copied into the workspace.
    await expect(fs.access(path.join(host.root, 'Opening pitch.pptx'))).rejects.toThrow()
    expect(host.calls.filter(({ command }) => command === 'import_workspace_file')).toHaveLength(0)

    // Asked again while its tab is open: the same tab.
    pending.push({ external: 'pitch-token', name: 'Opening pitch.pptx' })
    await host.emit('desktop:open-files', null)
    await expect(page.locator('.document-tab[data-tab-title="Opening pitch"]')).toHaveCount(1)

    pending.push({ path: 'Loan proposal.docx' })
    await host.emit('desktop:open-files', null)
    await expect(active).toHaveAttribute('data-tab-title', 'Loan proposal')
    await expect(page.locator('.document-tab[data-tab-title="Loan proposal"]')).toHaveCount(1)
    expect(host.calls.filter(({ command }) => command === 'open_workspace_file')).toHaveLength(0)
  } finally {
    await host.dispose()
    await fs.rm(outside, { recursive: true, force: true })
  }
})
