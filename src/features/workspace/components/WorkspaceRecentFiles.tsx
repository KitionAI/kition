import { FileTextIcon as FileText } from '@kition/tessera/icons/react'
import { useTranslation } from 'react-i18next'
import { Button } from '@kition/tessera/ui'

import type { RecentFile } from '@/features/workspace/lib/recentFiles'

/** The workspace home's recent files: the ones opened last that are still in the workspace, newest first. */
export function WorkspaceRecentFiles({ files, onOpen }: { files: readonly RecentFile[]; onOpen: (path: string) => void }) {
  const { t } = useTranslation('workspace')
  if (!files.length) return null
  return (
    <section className="workspace-empty-state__recent" aria-labelledby="workspace-empty-state-recent" data-testid="workspace-recent-files">
      <h2 id="workspace-empty-state-recent">{t('emptyState.recent.title')}</h2>
      <ul>
        {files.map((file) => (
          <li key={file.path}>
            <Button
              variant="ghost"
              size="md"
              className="workspace-empty-state__recent-file"
              title={file.path}
              data-testid="workspace-recent-file"
              onClick={() => onOpen(file.path)}
            >
              <FileText aria-hidden="true" />
              <span className="workspace-empty-state__recent-name">{file.name}</span>
              {file.folder ? <span className="workspace-empty-state__recent-folder">{file.folder}</span> : null}
            </Button>
          </li>
        ))}
      </ul>
    </section>
  )
}
