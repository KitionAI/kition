import './AgentComposerContext.css'
import { ClipboardPasteIcon as ClipboardPaste, DatabaseIcon as Database, FileCodeCornerIcon as FileCode2, FileImageIcon as FileImage, FileSpreadsheetIcon as FileSpreadsheet, FileTextIcon as FileText, FolderIcon as Folder, FolderLockIcon as FolderLock, XIcon as X } from '@kition/tessera/icons/react'
import { useTranslation } from 'react-i18next'
import { kitIconComponent } from '@/components/KitIcon'
import { kitOwningWorkspacePath } from '@/services/workspaceFormats'
import type { AgentLocalSource } from '@/api/agent'
import type { AgentPastedText } from '../lib/agentComposerInput'

/** A document the composer's message refers to: attached, current, or a pasted image. */
type AgentDocumentReference = {
  path: string
  kind?: 'file' | 'folder'
  current?: boolean
  /** What the chip says instead of the file name ("Image 1" for a pasted image). */
  label?: string
}

export function AgentComposerContext({ documents, sources, pasted = [], disabled = false, onOpenPath, onRemoveDocument, onRemoveSource, onRemovePasted }: {
  documents: AgentDocumentReference[]
  sources: AgentLocalSource[]
  /** Long texts pasted into the composer, each a "Pasted text" chip. */
  pasted?: AgentPastedText[]
  disabled?: boolean
  onOpenPath?: (path: string) => void
  onRemoveDocument: (path: string) => void
  onRemoveSource?: (sourceId: string) => void
  onRemovePasted?: (id: string) => void
}) {
  const { t, i18n } = useTranslation('agent')
  const count = documents.length + sources.length + pasted.length
  if (!count) return null
  return (
    <div className="agent-composer-context" role="list" aria-label={t('analysisWorkspace.contextCount', { count })}
      data-testid="agent-composer-context">
      {documents.map((document) => {
        const name = document.label || basename(document.path)
        const Icon = referenceIcon(document)
        return <span key={document.path} role="listitem" className="agent-composer-reference" data-testid="agent-composer-reference">
          <button type="button" className="agent-composer-reference__name" title={document.path}
            aria-description={document.current ? t('analysisWorkspace.current') : undefined}
            disabled={!onOpenPath} onClick={() => onOpenPath?.(document.path)}>
            <Icon className="size-3.5 shrink-0" aria-hidden="true" />
            <span className="truncate">{name}</span>
          </button>
          <button type="button" className="agent-composer-reference__remove" disabled={disabled}
            title={t('analysisWorkspace.removeReference', { name })}
            aria-label={t('analysisWorkspace.removeReference', { name })}
            onClick={() => onRemoveDocument(document.path)}><X className="size-3" aria-hidden="true" /></button>
        </span>
      })}
      {pasted.map((item) => {
        const characters = new Intl.NumberFormat(i18n.resolvedLanguage).format(item.text.length)
        return <span key={item.id} role="listitem" className="agent-composer-reference" data-testid="agent-composer-pasted">
          <span className="agent-composer-reference__name" title={t('composer.pastedTextHint', { count: item.text.length, characters })}>
            <ClipboardPaste className="size-3.5 shrink-0" aria-hidden="true" />
            <span className="truncate">{t('composer.pastedText')}</span>
          </span>
          {onRemovePasted ? <button type="button" className="agent-composer-reference__remove" disabled={disabled}
            title={t('analysisWorkspace.removeReference', { name: t('composer.pastedText') })}
            aria-label={t('analysisWorkspace.removeReference', { name: t('composer.pastedText') })}
            onClick={() => onRemovePasted(item.id)}><X className="size-3" aria-hidden="true" /></button> : null}
        </span>
      })}
      {sources.map((source) => <span key={source.id} role="listitem" className="agent-composer-reference" data-testid="agent-composer-reference">
        <span className="agent-composer-reference__name" title={`${source.label} · ${t('analysisWorkspace.readOnlySource')}`}>
          <FolderLock className="size-3.5 shrink-0" aria-label={t('analysisWorkspace.readOnlySource')} />
          <span className="truncate">{source.label}</span>
        </span>
        {onRemoveSource ? <button type="button" className="agent-composer-reference__remove" disabled={disabled}
          title={t('analysisWorkspace.removeSource', { name: source.label })}
          aria-label={t('analysisWorkspace.removeSource', { name: source.label })}
          onClick={() => onRemoveSource(source.id)}><X className="size-3" aria-hidden="true" /></button> : null}
      </span>)}
    </div>
  )
}

function basename(path: string) { return path.split(/[\\/]/).filter(Boolean).pop() || path }

function referenceIcon(document: AgentDocumentReference) {
  if (document.kind === 'folder') return Folder
  // A file only a kit knows shows the kit's icon.
  const kit = kitOwningWorkspacePath(document.path)
  if (kit) return kitIconComponent(kit.name, { small: true })
  const extension = document.path.split('.').pop()?.toLowerCase()
  if (extension === 'sql') return Database
  if (/^(csv|xlsx?|tsv)$/.test(extension || '')) return FileSpreadsheet
  if (/^(png|jpe?g|webp|gif|svg|avif)$/.test(extension || '')) return FileImage
  if (/^(tsx?|jsx?|go|py|rs|java|json|ya?ml|sh|css|html)$/.test(extension || '')) return FileCode2
  return FileText
}
