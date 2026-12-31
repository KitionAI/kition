/**
 * What the person chose for themselves in a kit's editors (Kit UI protocol section 9, `personal`: what they hid, how
 * they arranged it, the display mode), kept on this computer once per kit. Kition stores it as the kit handed it and
 * gives it back unread (UI-C17); it is never part of a document or of the workspace.
 */
import type { KitConnection, KitHostHandlers, KitUiConfig } from '@kition/sdk/host'

type Personal = NonNullable<KitUiConfig['personal']>

const storageKey = (kitId: string) => `kition.kit-personal.${kitId}`

/** The kept choices of `kitId`; undefined when there are none, or they do not read. */
function keptPersonal(kitId: string): Personal | undefined {
  try {
    const kept = JSON.parse(window.localStorage.getItem(storageKey(kitId)) ?? 'null') as unknown
    return kept !== null && typeof kept === 'object' && !Array.isArray(kept) ? (kept as Personal) : undefined
  } catch {
    return undefined
  }
}

/** The editors open now, by kit: each hears a choice made in another. */
const open = new Map<string, Set<(personal: Personal) => void>>()

/**
 * The UI configuration `base` of one editor of `kitId` with the person's choices, the handler that keeps a new choice
 * (it fails when this computer cannot keep it, which the kit tells the person), and `follow`, which passes the choices
 * made in the kit's other open editors on to `connection` until the function it answers is called: each editor hands
 * over its whole `personal`, so one that had not heard of the others' choices would take them back.
 */
export function kitPersonalUi(kitId: string, base: KitUiConfig): { ui: KitUiConfig; customize: NonNullable<KitHostHandlers['customize']>; follow: (connection: Pick<KitConnection, 'configure'>) => () => void } {
  const personal = keptPersonal(kitId)
  let hear: ((personal: Personal) => void) | null = null
  return {
    ui: personal ? { ...base, personal } : base,
    customize: ({ personal: chosen }) => {
      window.localStorage.setItem(storageKey(kitId), JSON.stringify(chosen))
      for (const other of open.get(kitId) ?? []) if (other !== hear) other(chosen)
    },
    follow: (connection) => {
      const editors = open.get(kitId) ?? new Set()
      open.set(kitId, editors)
      const own = (hear = (chosen: Personal) => connection.configure({ ...base, personal: chosen }))
      editors.add(own)
      // A choice made while this one was opening.
      const now = keptPersonal(kitId)
      if (now && JSON.stringify(now) !== JSON.stringify(personal)) own(now)
      return () => void editors.delete(own)
    },
  }
}
