import type { KitHostHandlers } from '@kition/sdk/host'

/**
 * The workspace's own flows for the document a kit frame shows, which the kit's File menu offers
 * through Kit UI protocol host services (section 7k): New, Rename…, Move to…, Show in Finder /
 * Explorer, and Delete. Each answers whether it was done; false (or a null name) when the person
 * cancelled or the workspace refused. A flow left out is not offered to the kit.
 */
export type KitFileActions = {
  /** The new-document flow of the sidebar's +. */
  newDocument?: () => Promise<boolean>
  /** Asks for the document's new name (the kit's `suggested` prefills it) and renames it; the new name, or null. */
  rename?: (suggested?: string) => Promise<string | null>
  /** Asks for a folder and moves the document there. */
  move?: () => Promise<boolean>
  /** Shows the document in the system's file manager. */
  reveal?: () => Promise<boolean>
  /** Asks, moves the document to the system Trash, and closes its tab. */
  delete?: () => Promise<boolean>
}

type Done = Promise<{ done: boolean }>

/**
 * `file.new`, `file.move`, `file.reveal` and `file.delete` are in the Kit UI protocol but not in the
 * pinned `@kition/sdk` (0.1.1-stage.13): its `KitHostService` lacks them and its `mountKit` drops
 * them, so they are typed here and reach the kit once the pin lists them. Delete this type (and
 * use `KitHostHandlers['services']` alone) then.
 */
type FileMenuServices = {
  'file.new'?: () => Done
  'file.move'?: () => Done
  'file.reveal'?: () => Done
  'file.delete'?: () => Done
}

/**
 * The host services for the File menu's document rows. `available` are the flows the frame had
 * when it mounted (the kit lists its services once); each request runs the flow `current()` has
 * then, so a later render's callbacks are the ones that run.
 */
export function kitFileServices(available: KitFileActions | undefined, current: () => KitFileActions | undefined): Pick<NonNullable<KitHostHandlers['services']>, 'file.rename'> & FileMenuServices {
  if (!available) return {}
  const done = (run: (actions: KitFileActions) => Promise<boolean> | undefined) => async () => {
    const actions = current()
    return { done: actions ? ((await run(actions)) ?? false) : false }
  }
  return {
    ...(available.newDocument ? { 'file.new': done((actions) => actions.newDocument?.()) } : {}),
    ...(available.rename ? { 'file.rename': async ({ name }: { name?: string }) => ({ name: (await current()?.rename?.(name)) ?? null }) } : {}),
    ...(available.move ? { 'file.move': done((actions) => actions.move?.()) } : {}),
    ...(available.reveal ? { 'file.reveal': done((actions) => actions.reveal?.()) } : {}),
    ...(available.delete ? { 'file.delete': done((actions) => actions.delete?.()) } : {}),
  }
}
