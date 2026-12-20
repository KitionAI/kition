import { FileCheckCornerIcon as FileCheck2, FilePlusCornerIcon as FilePlus2, FileTextIcon as FileText, FolderPlusIcon as FolderPlus, PlusIcon as Plus } from '@kition/tessera/icons/react'
import { IconButton, MenuButton, MenuItem } from '@kition/tessera/ui'
import { useTranslation } from 'react-i18next'

/** The composer's +: the open document, a local folder (read only) or a workspace document, as context for the turn. */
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

  return (
    <MenuButton
      label={t('analysisWorkspace.addContext')}
      placement="auto"
      menuTestId="agent-context-add-menu"
      trigger={({ open, toggle }) => (
        <IconButton
          icon={Plus}
          size="sm"
          label={t('analysisWorkspace.addContext')}
          className="agent-context-add__trigger"
          onClick={toggle}
          disabled={disabled}
          aria-expanded={open}
          aria-haspopup="menu"
        />
      )}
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
    </MenuButton>
  )
}
