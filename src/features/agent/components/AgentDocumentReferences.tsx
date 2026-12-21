import { ChevronDownIcon as ChevronDown, FileTextIcon as FileText, FolderIcon as Folder, XIcon as X } from '@kition/tessera/icons/react'

import { useTranslation } from 'react-i18next'
import { cn } from '@/lib/cn'

export type AgentDocumentReference = {
  path: string
  kind?: 'file' | 'folder'
  current?: boolean
  /** What the chip says instead of the file name ("Image 1" for a pasted image). */
  label?: string
}

type AgentDocumentReferencesProps = {
  references: AgentDocumentReference[]
  onOpen?: (path: string) => void
  onRemove?: (path: string) => void
  className?: string
}

function getReferenceName(path: string) {
  return path.split('/').filter(Boolean).pop() || path
}

function ReferenceIcon({ kind }: { kind?: 'file' | 'folder' }) {
  return kind === 'folder'
    ? <Folder className="size-3.5 shrink-0" />
    : <FileText className="size-3.5 shrink-0" />
}

function ReferenceRow({
  reference,
  onOpen,
  onRemove,
}: {
  reference: AgentDocumentReference
  onOpen?: (path: string) => void
  onRemove?: (path: string) => void
}) {
  const { t } = useTranslation('agent')
  const name = getReferenceName(reference.path)
  const content = (
    <>
      <ReferenceIcon kind={reference.kind} />
      <span className="agent-document-reference__name">{name}</span>
    </>
  )

  return (
    <div className="agent-document-reference" title={reference.path}>
      {onOpen ? (
        <button
          type="button"
          className="agent-document-reference__main"
          onClick={() => onOpen(reference.path)}
        >
          {content}
        </button>
      ) : (
        <span className="agent-document-reference__main">{content}</span>
      )}
      {onRemove ? (
        <button
          type="button"
          className="agent-document-reference__remove"
          aria-label={t('composer.removeReference', { name })}
          title={t('composer.removeReference', { name })}
          onClick={() => onRemove(reference.path)}
        >
          <X className="size-3.5" />
        </button>
      ) : null}
    </div>
  )
}

