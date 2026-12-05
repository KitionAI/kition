import type { KitionAccountStatus } from '@/features/account/public'

/** What the agent offers for the Kition Account behind a hosted model, by its status. */
export type HostedAccountAction = {
  /** `emptyState.kitionAccount.<label>` (agent strings). */
  label: 'topUp' | 'checking' | 'cancel' | 'retry' | 'signInAgain' | 'signIn'
  /** What the button does: the top-up page, cancelling a sign-in, or signing in. */
  run: 'billing' | 'cancel' | 'connect'
  /** The account cannot be used to send until this is done. */
  blocking: boolean
  disabled?: boolean
}

/**
 * Every status mapped on its own: a signed-in account with low credits sends and is offered a
 * top-up, never a sign-in; only a signed-out account is asked to sign in. `ready` needs nothing.
 */
export function hostedAccountAction(status: KitionAccountStatus | undefined): HostedAccountAction | null {
  switch (status) {
    case undefined:
    case 'ready':
      return null
    case 'credits_low':
      return { label: 'topUp', run: 'billing', blocking: false }
    case 'credits_empty':
      return { label: 'topUp', run: 'billing', blocking: true }
    case 'loading':
      return { label: 'checking', run: 'connect', blocking: true, disabled: true }
    case 'connecting':
      return { label: 'cancel', run: 'cancel', blocking: true }
    case 'temporary_error':
      return { label: 'retry', run: 'connect', blocking: true }
    case 'expired':
      return { label: 'signInAgain', run: 'connect', blocking: true }
    case 'signed_out':
      return { label: 'signIn', run: 'connect', blocking: true }
  }
}
