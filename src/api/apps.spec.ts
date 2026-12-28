import { expect, it, vi } from 'vitest'

const requestMock = vi.hoisted(() => ({ get: vi.fn(), post: vi.fn(), put: vi.fn() }))
vi.mock('./request', () => ({ default: requestMock }))

import { expectMatchesContract } from '@/test/contracts'
import { aiApps, answerInTerminal, retryAppsCommand, setAppsCommand, setInTerminal } from './apps'

it('asks for the AI apps and changes the command, quietly', async () => {
  const quiet = { suppressErrorMessage: true }
  const state = {
    command: { state: 'off', path: null, version: null, offBy: 'person', problem: null, other: null },
    typed: 'none',
    terminal: null,
    apps: [],
  }
  expectMatchesContract(state, 'apps')
  for (const method of Object.values(requestMock)) method.mockResolvedValue(state)

  await expect(aiApps()).resolves.toBe(state)
  expect(requestMock.get).toHaveBeenCalledWith('/v1/apps', quiet)
  await expect(retryAppsCommand()).resolves.toBe(state)
  expect(requestMock.post).toHaveBeenCalledWith('/v1/apps/command/retry', undefined, quiet)
  await expect(setAppsCommand(false)).resolves.toBe(state)
  const body = requestMock.put.mock.calls[0][1]
  expectMatchesContract(body, 'apps', 'setCommand')
  expect(requestMock.put).toHaveBeenCalledWith('/v1/apps/command', { enabled: false }, quiet)
  await expect(setInTerminal(true)).resolves.toBe(state)
  expectMatchesContract(requestMock.put.mock.calls[1][1], 'apps', 'setTerminal')
  expect(requestMock.put).toHaveBeenLastCalledWith('/v1/apps/terminal', { enabled: true }, quiet)
  await expect(answerInTerminal(false)).resolves.toBe(state)
  expectMatchesContract(requestMock.put.mock.calls[2][1], 'apps', 'setTerminal')
  expect(requestMock.put).toHaveBeenLastCalledWith('/v1/apps/terminal', { enabled: false, first: true }, quiet)
})
