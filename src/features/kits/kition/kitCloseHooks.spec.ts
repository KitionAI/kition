import { afterEach, describe, expect, it, vi } from 'vitest'
import type { KitConnection } from '@kition/sdk/host'
import { registerKitConnection } from './kitConnections'
import { hasBeforeCloseHook, runAllBeforeClose, runBeforeClose, setBeforeCloseHook } from './kitCloseHooks'

const withdrawals: Array<() => void> = []
afterEach(() => withdrawals.splice(0).forEach((withdraw) => withdraw()))

function openDocument(path: string, run: KitConnection['ai']['run']) {
  const connection = { ai: { run } } as unknown as KitConnection
  withdrawals.push(registerKitConnection({ path, kitId: 'kit.pdf', connection }))
  return connection
}

describe('commands before a document closes', () => {
  it("runs the kit's command as Kition's own change, saving the document, before its tab closes", async () => {
    const run = vi.fn(async () => ({ completed: [{ command: 'protect.removeHidden', changed: true, result: {} }], saved: true }))
    openDocument('a.pdf', run)
    setBeforeCloseHook('a.pdf', { command: 'protect.removeHidden', params: { metadata: true } })
    const failed = vi.fn()
    expect(await runBeforeClose('a.pdf', failed)).toBe(true)
    expect(run).toHaveBeenCalledWith([{ command: 'protect.removeHidden', params: { metadata: true } }], true, { origin: 'system', originLabel: 'Before close' })
    expect(failed).not.toHaveBeenCalled()
    expect(await runBeforeClose('elsewhere.pdf', failed)).toBe(true)
  })

  it('keeps the tab once when the command fails, then lets it close, and forgets hooks of closed editors', async () => {
    const run = vi.fn(async () => ({ completed: [{ command: 'protect.removeHidden', changed: true, result: {} }], saved: false }))
    openDocument('b.pdf', run)
    setBeforeCloseHook('b.pdf', { command: 'protect.removeHidden', params: {} })
    const failed = vi.fn()
    expect(await runAllBeforeClose(failed)).toBe(false)
    expect(failed).toHaveBeenCalledTimes(1)
    expect(await runBeforeClose('b.pdf', failed)).toBe(true)
    setBeforeCloseHook('b.pdf', { command: 'protect.removeHidden', params: {} })
    withdrawals.splice(0).forEach((withdraw) => withdraw())
    expect(hasBeforeCloseHook('b.pdf')).toBe(false)
    expect(() => setBeforeCloseHook('b.pdf', { command: 'not a command', params: {} })).toThrow()
  })
})
