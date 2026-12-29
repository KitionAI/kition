/**
 * Kits in Kition. `kition/` shows a kit's own editor in an iframe over the Kit UI protocol
 * (`host/` is the host side of that protocol) and is the workspace host kits read and write
 * through. New files are made with a kit's engine in this page (`@kition/sdk/editor/engine`). See
 * docs/kits.md.
 */
export { createKitFile } from './kition/createKitFile'
export { kitCommands, type KitCommand } from './kition/kitCommands'
export { KitFrame, type EmbeddedKit } from './kition/KitFrame'
export type { KitFileActions } from './kition/kitFileServices'
export { revealInKit } from './kition/kitViews'
export { KitDraftTabMark } from './kition/KitDraftTabMark'
export { HeadlessDraftBadge, HeadlessDraftReviewHost } from './kition/HeadlessDraftReview'
export { KITION_KIT_HOST } from './kition/kitionHost'
export { kitionTheme } from './kition/kitionTheme'
export { warnDataLeft, warnLinkedAside } from './kition/kitPackages'
export { agentUse, hasUnsavedWork, holdAgentWrites, onAgentWrite, openFilesWithUnsavedEdits, openWithUnsavedEdits, saveOpenEditor, setUnseenDocuments } from './kition/kitBridge'
export { runAllBeforeClose, runBeforeClose } from './kition/kitCloseHooks'
export { forgetUntitledDocument, openExternalDocument, openUntitledDocument, saveUntitledDocument, UNTITLED_OPEN_EVENT, UNTITLED_SAVED_EVENT, untitledDocument, untitledDocumentsWithEdits, untitledHasEdits, whenUntitledDocumentOpens } from './kition/untitledDocuments'
export { activeKitDocument, followKitConnections, mountedKitDocument, subscribeActiveKitDocument, whenKitDocumentMounted, type MountedKitDocument } from './kition/kitConnections'
export { discardAgentDraft, reviewAgentDraft, useAgentDraft } from './kition/agentDrafts'
export { KitRpcError } from '@kition/sdk/host'
export type { KitLinkRef, KitOpenParams, KitOpenResult } from '@kition/sdk/host'
