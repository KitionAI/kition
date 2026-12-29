import type { ReactNode } from 'react'
import { ExtensionPanelSlot } from '@/features/extensions/public'
import { KitFrame } from '@/features/kits/public'
import { kitEditorFor, type KitEditorEntry, type KitEditorProps } from './kitEditors'
import type { WorkspaceDocumentFormat } from '@/services/desktop'
import { KITION_LINK_OPENER, openKitLink } from './kitLinks'
import { RenewalFailure } from './RenewalFailure'
import { useRenewedFile } from './useRenewedFile'

/** A file a kit of this build opens, in the kit's own editor; `refused` shows it when that editor cannot. */
export function KitFilePane({ kit, ...props }: KitEditorProps & { kit: KitEditorEntry; refused?: ReactNode }) {
  const renewal = useRenewedFile(props.path, props.active)
  if (renewal.state === 'failed') return <RenewalFailure path={props.path} {...renewal} />
  if (renewal.state !== 'open') return null
  // An extension's panel, when one is open for this document, sits to the right of the editor.
  return (
    <div className="flex h-full min-h-0">
      <div className="h-full min-w-0 flex-1">
        <KitFrame kit={kit.embedded} {...props} onOpenLink={(params) => openKitLink(props.path, params, KITION_LINK_OPENER)} />
      </div>
      <ExtensionPanelSlot path={props.path} />
    </div>
  )
}

/**
 * A document a kit made and asked Kition to open (KitFiles 1.2 `files/openDocument`), not saved
 * yet: the kit that opens `format`, on the document's bytes in memory. Its first save asks where. `refused` shows
 * it when that kit cannot.
 */
export function UntitledKitPane({ untitledId, name, format, active, refused }: { untitledId: string; name: string; format: WorkspaceDocumentFormat; active: boolean; refused?: ReactNode }) {
  const kit = kitEditorFor(format)
  if (!kit) return null
  return (
    <div className="flex h-full min-h-0">
      <div className="h-full min-w-0 flex-1">
        <KitFrame kit={kit.embedded} path={name} active={active} untitled={{ id: untitledId }} refused={refused} onOpenLink={(params) => openKitLink('', params, KITION_LINK_OPENER)} />
      </div>
    </div>
  )
}
