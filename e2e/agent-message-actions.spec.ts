import { expect, test } from '@playwright/test'
import { mockAgentTurn } from './helpers/agentStream'
import { openAgentWorkspace, openAgentPane } from './helpers/markdownDocument'

const FIRST_REPLY = [
  'Run the launch script:',
  '',
  '```ts',
  'const launch = async (day: string) => publish(day)',
  '```',
  '',
  '| Channel | Owner | Day | Audience | Notes about the channel that make the table wide |',
  '|---|---|---|---|---|',
  '| Blog | Ana | Monday | Everyone | The long-form post with screenshots and the changelog |',
].join('\n')

test('AI Chat replies have Copy, Regenerate and Branch, messages Edit, and code blocks a label, Copy and highlighting', async ({ page, context }) => {
  await context.grantPermissions(['clipboard-read', 'clipboard-write'])
  await page.setViewportSize({ width: 1440, height: 900 })
  await openAgentWorkspace(page)
  await openAgentPane(page)
  const newChat = page.getByRole('button', { name: 'New chat' })
  if (await newChat.isVisible().catch(() => false)) await newChat.click()
  const replies = ['', FIRST_REPLY, 'A second answer.', 'An answer to the edited message.', 'Continuing in the branch.']
  const { requests } = await mockAgentTurn(page, (turn, request) => {
    turn.reply(replies[request.call] ?? 'Done.')
  })
  const panel = page.locator('.agent-chat-panel').last()
  const composer = panel.locator('textarea').last()
  await composer.fill('Explain the launch script')
  await composer.press('Enter')

  // The code block: its language, highlighted in view, and Copy.
  const block = panel.getByTestId('agent-code-block')
  await expect(block.locator('.agent-code-block-language')).toHaveText('ts')
  await expect(block.locator('pre code')).toHaveAttribute('data-highlighted', 'true')
  await expect(block.locator('.hljs-keyword').first()).toHaveText('const')
  await block.getByRole('button', { name: 'Copy code' }).click()
  await expect(block.getByTestId('agent-code-copy')).toHaveAttribute('data-copied', 'true')
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe('const launch = async (day: string) => publish(day)')
  // The wide table scrolls on its own, inside the message.
  const scroll = panel.getByTestId('agent-table-scroll')
  expect(await scroll.evaluate((element) => element.scrollWidth > element.clientWidth)).toBe(true)

  // The latest reply's actions are visible without hovering; Tab reaches them.
  const reply = panel.locator('.agent-message.is-assistant').last()
  await expect(reply.getByRole('button', { name: 'Regenerate' })).toBeVisible()
  await reply.getByRole('button', { name: 'Copy', exact: true }).click()
  // The Windows clipboard gives text back with CRLF line ends.
  expect((await page.evaluate(() => navigator.clipboard.readText())).replace(/\r\n/g, '\n')).toBe(FIRST_REPLY)

  // Regenerate sends the same message again in this chat and folds the first answer into "Replaced".
  await reply.getByRole('button', { name: 'Regenerate' }).click()
  await expect(panel.locator('.agent-message.is-assistant').last()).toContainText('A second answer.')
  expect(requests[1].sessionId).toBe(requests[0].sessionId)
  expect(requests[1].body.content).toBe('Explain the launch script')
  await expect(panel.getByTestId('agent-replaced')).toHaveCount(1)
  await expect(panel.getByTestId('agent-replaced').locator('summary')).toHaveText('Replaced · 1 turn')

  // Edit and resend: Enter sends the edited message, and the replaced turns read as one stretch.
  await panel.locator('.agent-message.is-user.is-latest').getByRole('button', { name: 'Edit and resend' }).click()
  const editor = panel.getByTestId('agent-message-editor').locator('textarea')
  await expect(editor).toHaveValue('Explain the launch script')
  await editor.fill('Explain the launch script in one line')
  await editor.press('Enter')
  await expect(panel.locator('.agent-message.is-assistant').last()).toContainText('An answer to the edited message.')
  expect(requests[2].body.content).toBe('Explain the launch script in one line')
  expect(String(requests[2].body.prompt_context)).toContain('disregard them and the replies to them')
  await expect(panel.getByTestId('agent-replaced').locator('summary')).toHaveText('Replaced · 2 turns')

  // Branch: a new chat that opens on the conversation up to here and sends it with its first message.
  await panel.locator('.agent-message.is-assistant.is-latest').getByRole('button', { name: 'Branch into a new chat from here' }).click()
  const branched = page.locator('.agent-chat-panel').last()
  const origin = branched.getByTestId('agent-branch-origin')
  await expect(origin).toBeVisible()
  await expect(origin).toContainText('A chat cannot be copied')
  await expect(origin.locator('.agent-message')).toHaveText(['Explain the launch script in one line', 'An answer to the edited message.'])
  const branchComposer = branched.locator('textarea').last()
  await branchComposer.fill('Now for the blog')
  await branchComposer.press('Enter')
  await expect(branched.locator('.agent-message.is-assistant').last()).toContainText('Continuing in the branch.')
  expect(requests[3].sessionId).not.toBe(requests[0].sessionId)
  expect(String(requests[3].body.prompt_context)).toContain('User: Explain the launch script in one line')
  expect(String(requests[3].body.prompt_context)).not.toContain('A second answer.')
})
