import { FilePlusCornerIcon as FilePlus2, FolderOpenIcon as FolderOpen } from '@kition/tessera/icons/react'
import { useTranslation } from 'react-i18next'
import { Button, Modal, ModalContent, ModalDescription, ModalFooter, ModalHeader, ModalTitle, TextInput } from '@kition/tessera/ui'
import type { MoveRequest, RenameRequest } from '@/features/workspace/hooks/useKitFileActions'
import {
  getWorkspaceItemIcon,
  getWorkspaceItemIconColorClass,
  workspaceFolderIconColorClass,
  type WorkspaceTreeNode,
} from '@/features/workspace/lib/workspace'
import { cn } from '@/lib/cn'

/** Rename… from a kit's File menu: the tree's rename, asked in a dialog. */
export function WorkspaceDocumentRenameDialog({ request, onValueChange, onDone }: {
  request: RenameRequest
  onValueChange: (value: string) => void
  /** The confirmed name, or null when cancelled. */
  onDone: (name: string | null) => void
}) {
  const { t } = useTranslation('workspace')
  return (
    <Modal open onOpenChange={(open) => { if (!open) onDone(null) }}>
      <ModalContent size="sm" className="gap-0 p-0" data-testid="document-rename-dialog">
        <form
          onSubmit={(event) => {
            event.preventDefault()
            onDone(request.value)
          }}
        >
          <ModalHeader className="space-y-2 border-b px-5 py-4">
            <ModalTitle>{t('documentDialog.renameTitle')}</ModalTitle>
            <ModalDescription>{t('documentDialog.renameDescription', { name: request.node.title })}</ModalDescription>
          </ModalHeader>
          <div className="px-5 py-4">
            <TextInput size="lg" value={request.value} onChange={(event) => onValueChange(event.target.value)} autoFocus />
          </div>
          <ModalFooter className="border-t px-5 py-4">
            <Button size="md" type="button" variant="secondary" onClick={() => onDone(null)}>
              {t('documentDialog.cancel')}
            </Button>
            <Button size="md" variant="primary" type="submit" disabled={!request.value.trim()}>
              {t('documentDialog.rename')}
            </Button>
          </ModalFooter>
        </form>
      </ModalContent>
    </Modal>
  )
}

/** Move to… from a kit's File menu: the destinations the tree's Move to lists, in a dialog. */
export function WorkspaceDocumentMoveDialog({ request, icons, onDone }: {
  request: MoveRequest
  /** The tree's icons by path. */
  icons: Record<string, string>
  /** The chosen folder (`target` null: the workspace root), or null when cancelled. */
  onDone: (choice: { target: WorkspaceTreeNode | null } | null) => void
}) {
  const { t } = useTranslation('workspace')
  const { node, destinations } = request
  return (
    <Modal open onOpenChange={(open) => { if (!open) onDone(null) }}>
      <ModalContent size="sm" className="gap-0 p-0" data-testid="document-move-dialog">
        <ModalHeader className="space-y-2 border-b px-5 py-4">
          <ModalTitle>{t('documentDialog.moveTitle', { name: node.title })}</ModalTitle>
        </ModalHeader>
        <div className="flex max-h-80 flex-col overflow-y-auto px-3 py-2">
          {node.parentPath ? (
            <button type="button" className="app-menu-item document-tree-menu-item" onClick={() => onDone({ target: null })}>
              <FilePlus2 className="size-4" />
              {t('tree.moveToRoot')}
            </button>
          ) : null}
          {destinations.map((target) => {
            const TargetIcon = target.type === 'folder' ? FolderOpen : getWorkspaceItemIcon(target.format)
            const icon = icons[target.path]
            return (
              <button key={target.path} type="button" className="app-menu-item document-tree-menu-item" onClick={() => onDone({ target })}>
                {icon ? <span className="document-tree-move-emoji">{icon}</span> : <TargetIcon className={cn('size-4', target.type === 'folder' ? workspaceFolderIconColorClass : getWorkspaceItemIconColorClass(target.format))} />}
                <span className="min-w-0 flex-1 truncate">{target.title}</span>
              </button>
            )
          })}
          {!node.parentPath && !destinations.length ? <span className="document-tree-move-empty">{t('tree.noDestinations')}</span> : null}
        </div>
        <ModalFooter className="border-t px-5 py-4">
          <Button size="md" type="button" variant="secondary" onClick={() => onDone(null)}>
            {t('documentDialog.cancel')}
          </Button>
        </ModalFooter>
      </ModalContent>
    </Modal>
  )
}
