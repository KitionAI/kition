import { FileCheckCornerIcon as FileCheck2, FilePlusCornerIcon as FilePlus2, FileTextIcon as FileText, FolderPlusIcon as FolderPlus, PlusIcon as Plus } from '@kition/tessera/icons/react'
import { ContextMenu, IconButton, MenuItem } from '@kition/tessera/ui'
import { useContext, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { AgentMenuLayer } from './agentMenuLayer'

/**
 * The composer's +: the open document, a local folder (read only) or a workspace document, as context for the turn.
 * Its menu (Tessera's, anchored to +) opens above it and draws into the chat panel (`AgentMenuLayer`), outside the
 * composer.
 */
export function AgentContextAddMenu({
  disabled = false,
  currentDocumentTitle,
  currentDocumentAttached = false,
  localSourceCount,
  onAddCurrentDocument,
  onAddLocalSource,
  onRequestDocumentReference,
}: {
  disabled?: boolean
  currentDocumentTitle?: string
  currentDocumentAttached?: boolean
  localSourceCount: number
  onAddCurrentDocument?: () => void
  onAddLocalSource?: () => void
  onRequestDocumentReference: () => void
}) {
  const { t } = useTranslation('agent')
  const layer = useContext(AgentMenuLayer)
  const [open, setOpen] = useState(false)
  const trigger = useRef<HTMLButtonElement>(null)

  return (
    <div className="agent-context-add shrink-0">
      <IconButton
        ref={trigger}
        icon={Plus}
        size="sm"
        label={t('analysisWorkspace.addContext')}
        className="agent-context-add__trigger"
        onClick={() => setOpen((current) => !current)}
        disabled={disabled}
        aria-expanded={open}
        aria-haspopup="menu"
      />
      <ContextMenu
        anchor={open ? trigger : null}
        onClose={() => setOpen(false)}
        label={t('analysisWorkspace.addContext')}
        testId="agent-context-add-menu"
        side="above"
        minWidth={240}
        portal={layer ?? undefined}
        returnFocus={() => trigger.current}
      >
        {currentDocumentTitle && onAddCurrentDocument ? (
          <MenuItem
            icon={currentDocumentAttached ? FileCheck2 : FilePlus2}
            label={t('analysisWorkspace.addCurrentDocument', { name: currentDocumentTitle })}
            description={currentDocumentAttached ? t('mentions.attached') : t('analysisWorkspace.referenceDocument')}
            disabled={currentDocumentAttached}
            onSelect={onAddCurrentDocument}
          />
        ) : null}
        {onAddLocalSource ? (
          <MenuItem
            icon={FolderPlus}
            label={t('analysisWorkspace.localFolder')}
            description={t('analysisWorkspace.readOnly')}
            disabled={localSourceCount >= 8}
            onSelect={onAddLocalSource}
          />
        ) : null}
        <MenuItem
          icon={FileText}
          label={t('analysisWorkspace.workspaceDocument')}
          description={t('analysisWorkspace.referenceDocument')}
          onSelect={onRequestDocumentReference}
        />
      </ContextMenu>
    </div>
  )
}
