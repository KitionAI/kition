import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it } from 'vitest'

import { CreditUsageBadge } from './CreditUsageBadge'

let container: HTMLDivElement
let root: Root | null = null

beforeEach(() => {
  container = document.createElement('div')
  document.body.appendChild(container)
})

afterEach(async () => {
  await act(async () => {
    root?.unmount()
  })
  root = null
  container.remove()
})

describe('CreditUsageBadge', () => {
  it('keeps the compact balance visible without the credits unit', async () => {
    await act(async () => {
      root = createRoot(container)
      root.render(createElement(CreditUsageBadge, {
        creditBalance: 1_995_883,
        creditTotal: 2_000_200,
        variant: 'compact',
      }))
      await Promise.resolve()
    })

    expect(container.querySelector('.credit-usage-card__amount')?.textContent).toBe('1,995,883')
    expect(container.querySelector('.credit-usage-card__unit')).toBeNull()
  })

  it('inline: a part of another button, the balance abbreviated from 10,000 on and the whole figure in its tooltip', async () => {
    await act(async () => {
      root = createRoot(container)
      root.render(createElement('div', null,
        createElement(CreditUsageBadge, { creditBalance: 1_989_655, creditTotal: 2_000_000, variant: 'inline', topupUrl: 'https://example.com/topup', 'data-testid': 'big' }),
        createElement(CreditUsageBadge, { creditBalance: 9_999, creditTotal: 200_000, variant: 'inline', topupUrl: 'https://example.com/topup', 'data-testid': 'low' }),
      ))
      await Promise.resolve()
    })

    const big = container.querySelector('[data-testid="big"]')!
    expect(big.tagName).toBe('SPAN')
    expect(big.querySelector('.credit-usage-card__amount')?.textContent).toBe('1.99M')
    expect(big.getAttribute('title')).toContain('1,989,655 / 2,000,000 credits')
    const low = container.querySelector('[data-testid="low"]')!
    expect(low.querySelector('.credit-usage-card__amount')?.textContent).toBe('9999')
    expect(low.getAttribute('data-tone')).toBe('danger')
    expect(container.querySelector('button')).toBeNull()
  })
})
