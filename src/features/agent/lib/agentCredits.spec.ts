import { describe, expect, it } from 'vitest'

import type { PortalAccountSession } from '@/api/desktop'
import { agentCreditsOf, agentCreditsWayOn } from './agentCredits'

const session = (fields: Partial<PortalAccountSession>) => ({ credit_balance: 0, credit_total: 600, ...fields }) as PortalAccountSession

describe('agentCreditsOf', () => {
  it('knows a rental and when its next credits come', () => {
    expect(agentCreditsOf(session({ plan_type: 'free' }))).toEqual({ balance: 0, total: 600 })
    expect(agentCreditsOf(session({ plan_type: 'subscription', credit_reset_at: 5000 }))).toEqual({ balance: 0, total: 600, rental: { nextCreditsAt: 5000 } })
    expect(agentCreditsOf(session({ plan_type: 'subscription', credit_reset_at: null }))?.rental).toEqual({ nextCreditsAt: null })
  })
})

describe('agentCreditsWayOn', () => {
  it('offers a rental to an account without one, and tells a rental when it goes on', () => {
    expect(agentCreditsWayOn(null, 1000)).toEqual({ key: 'rent' })
    expect(agentCreditsWayOn({ balance: 0, total: 100 }, 1000)).toEqual({ key: 'rent' })
    expect(agentCreditsWayOn({ balance: 0, total: 600, rental: { nextCreditsAt: 5000 } }, 1000)).toEqual({ key: 'renews', at: 5000 })
  })

  it('promises no date when none is coming or it has passed', () => {
    expect(agentCreditsWayOn({ balance: 0, total: 600, rental: { nextCreditsAt: null } }, 1000)).toEqual({ key: 'pack' })
    expect(agentCreditsWayOn({ balance: 0, total: 600, rental: { nextCreditsAt: 900 } }, 1000)).toEqual({ key: 'pack' })
  })
})
