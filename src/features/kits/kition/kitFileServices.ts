import type { KitHostHandlers } from '@kition/sdk/host'
import { getAsset, putAsset } from '@/services/desktopClient/assetStore'

/**
 * The workspace's own flows for the document a kit frame shows, which the kit's File menu offers
 * through Kit UI protocol host services (section 7k): New, Rename…, Move to…, Show in Finder /
 * Explorer, Version History, and Delete. Each answers whether it was done; false (or a null name) when the person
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
  /** Shows the document's version history; false when it has none to show. */
  history?: () => Promise<boolean>
}

type Services = NonNullable<KitHostHandlers['services']>

/**
 * The host services for the File menu's document rows. `available` are the flows the frame had
 * when it mounted (the kit lists its services once); each request runs the flow `current()` has
 * then, so a later render's callbacks are the ones that run.
 */
export function kitFileServices(available: KitFileActions | undefined, current: () => KitFileActions | undefined): Pick<Services, 'file.new' | 'file.rename' | 'file.move' | 'file.reveal' | 'file.history' | 'file.delete'> {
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
    ...(available.history ? { 'file.history': done((actions) => actions.history?.()) } : {}),
    ...(available.delete ? { 'file.delete': done((actions) => actions.delete?.()) } : {}),
  }
}

/**
 * The workspace's asset store for a kit frame: `asset.get` for every frame (a past version shows its pictures too),
 * `asset.put` unless the document is read-only, and File ▸ Send a Copy… when `sendCopy` is given (a workspace file
 * in the desktop app), which answers whether the copy was saved.
 */
export function kitAssetServices({ readOnly, sendCopy }: { readOnly: boolean; sendCopy?: () => Promise<boolean> }): Pick<Services, 'asset.put' | 'asset.get' | 'file.sendCopy'> {
  return {
    'asset.get': async ({ hash }) => ({ asset: await getAsset(hash) }),
    ...(readOnly ? {} : { 'asset.put': async ({ bytes, mime }: { bytes: ArrayBuffer; mime: string }) => ({ hash: await putAsset(bytes, mime) }) }),
    ...(sendCopy ? { 'file.sendCopy': async () => ({ done: await sendCopy() }) } : {}),
  }
}
