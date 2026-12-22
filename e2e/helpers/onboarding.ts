import { expect, type Page } from '@playwright/test'

export async function dismissFirstRunActivation(page: Page) {
  const activation = page.getByTestId('agent-ai-choice')
  // First-run activation is AI Chat's "Choose how to use AI", inline in the panel. It can
  // appear after the workspace has started (the panel opens, the stored state is read). Put it
  // off when it actually appears, including after the caller has started its next action.
  // Another dialog may cover it (opening a shared link right after start): then the caller's
  // action goes ahead, and a later action puts it off.
  await page.addLocatorHandler(
    activation,
    async () => {
      try {
        await activation.getByRole('button', { name: 'Not now' }).click({ timeout: 1_000 })
      } catch {
        return
      }
      await expect(activation).toHaveCount(0)
    },
    { noWaitAfter: true },
  )
  await expect(activation).not.toBeVisible()
}
