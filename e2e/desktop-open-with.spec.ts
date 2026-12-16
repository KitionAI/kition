import fs from 'node:fs/promises'
import path from 'node:path'
import { expect, test } from '@playwright/test'
import { installDesktopHost } from './helpers/desktopHost'
import { mockLocalWorkspaceApi } from './helpers/mockApi'

test('Open With selects the requested tab at launch and reuses it after a second file', async ({ page, baseURL }) => {
  const pending = [{ path: 'Loan proposal.docx', imported: false }]
  const host = await installDesktopHost(page, {
    platform: 'win32',
    overrides: { take_open_files: () => pending.splice(0) },
  })
  try {
    const sample = path.join(process.cwd(), 'public', 'onboarding', 'project')
    await fs.copyFile(path.join(sample, 'Quarterly report.docx'), path.join(host.root, 'Loan proposal.docx'))
    await mockLocalWorkspaceApi(page)
    await page.goto(baseURL!, { waitUntil: 'domcontentloaded' })
    const active = page.locator('.document-tab.is-active')
    await expect(active).toHaveAttribute('data-tab-title', 'Loan proposal', { timeout: 20_000 })

    await fs.copyFile(path.join(sample, 'Introducing Kition.pptx'), path.join(host.root, 'Opening pitch.pptx'))
    pending.push({ path: 'Opening pitch.pptx', imported: true })
    await host.emit('desktop:open-files', null)
    await expect(active).toHaveAttribute('data-tab-title', 'Opening pitch')
    await expect(page.getByText(/Opened a workspace copy of .*Opening pitch.pptx/)).toBeVisible()

    pending.push({ path: 'Loan proposal.docx', imported: false })
    await host.emit('desktop:open-files', null)
    await expect(active).toHaveAttribute('data-tab-title', 'Loan proposal')
    await expect(page.locator('.document-tab[data-tab-title="Loan proposal"]')).toHaveCount(1)
    expect(host.calls.filter(({ command }) => command === 'open_workspace_file')).toHaveLength(0)
  } finally {
    await host.dispose()
  }
})
