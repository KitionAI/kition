import { describe, expect, it } from 'vitest'

import { hostedAccountAction } from './hostedAccountAction'

describe('hostedAccountAction', () => {
  it('maps every account status on its own: only a signed-out account is asked to sign in', () => {
    expect(hostedAccountAction(undefined)).toBeNull()
    expect(hostedAccountAction('ready')).toBeNull()
    expect(hostedAccountAction('credits_low')).toEqual({ label: 'topUp', run: 'billing', blocking: false })
    expect(hostedAccountAction('credits_empty')).toEqual({ label: 'topUp', run: 'billing', blocking: true })
    expect(hostedAccountAction('loading')).toEqual({ label: 'checking', run: 'connect', blocking: true, disabled: true })
    expect(hostedAccountAction('connecting')).toEqual({ label: 'cancel', run: 'cancel', blocking: true })
    expect(hostedAccountAction('temporary_error')).toEqual({ label: 'retry', run: 'connect', blocking: true })
    expect(hostedAccountAction('expired')).toEqual({ label: 'signInAgain', run: 'connect', blocking: true })
    expect(hostedAccountAction('signed_out')).toEqual({ label: 'signIn', run: 'connect', blocking: true })
  })
})
