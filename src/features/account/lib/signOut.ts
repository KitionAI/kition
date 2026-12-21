/**
 * The person signing out of Kition in this window, for what other features keep per account (the
 * feedback dialog's draft): each listener gets the id of the account that signed out.
 */
type SignOutListener = (userId: number | null) => void

const listeners = new Set<SignOutListener>()

/** Calls `listener` each time the person signs out in this window; answers the function that stops it. */
export function onKitionSignOut(listener: SignOutListener) {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

/** Tells the listeners that the account `userId` signed out. */
export function announceKitionSignOut(userId: number | null) {
  for (const listener of listeners) listener(userId)
}
