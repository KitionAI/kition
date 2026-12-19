import { useEffect, useState } from 'react'
import { FolderIcon as Folder, LoaderCircleIcon as LoaderCircle } from '@kition/tessera/icons/react'
import { useTranslation } from 'react-i18next'
import { Button, Field, Modal, ModalContent, ModalDescription, ModalFooter, ModalHeader, ModalTitle, TextInput } from '@kition/tessera/ui'

import { WORKSPACE_FOLDER_TAKEN, WORKSPACE_NAME_INVALID } from '@/services/desktop'
import { joinWorkspaceFolderPath, workspaceFolderNameProblem } from '../lib/workspaceFolderName'

type WorkspaceCreateDialogProps = {
  open: boolean
  onOpenChange: (open: boolean) => void
  /** Asks for the folder the new workspace goes in; '' when the person cancels. */
  onChooseLocation: () => Promise<string>
  /** Creates `location/name` and opens it; rejects when the folder is refused. */
  onCreate: (location: string, name: string) => Promise<void>
}

/** New workspace: a name and a location; the desktop shell creates the folder and Kition opens it. */
export function WorkspaceCreateDialog({ open, onOpenChange, onChooseLocation, onCreate }: WorkspaceCreateDialogProps) {
  const { t } = useTranslation('workspaceLauncher')
  const [name, setName] = useState('')
  const [location, setLocation] = useState('')
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)

  useEffect(() => {
    if (open) {
      setName(t('create.defaultName'))
      setError('')
    }
  }, [open, t])

  const nameProblem = workspaceFolderNameProblem(name)

  const chooseLocation = async () => {
    setError('')
    try {
      const chosen = await onChooseLocation()
      if (chosen) setLocation(chosen)
    } catch (requestError) {
      setError(requestError instanceof Error ? requestError.message : String(requestError))
    }
  }

  const submit = async () => {
    if (busy) return
    if (nameProblem) {
      setError(t(nameProblem === 'empty' ? 'errors.missingName' : 'create.errors.invalidName'))
      return
    }
    if (!location) {
      setError(t('create.errors.missingLocation'))
      return
    }
    setBusy(true)
    setError('')
    try {
      await onCreate(location, name.trim())
      onOpenChange(false)
    } catch (requestError) {
      const message = requestError instanceof Error ? requestError.message : String(requestError)
      setError(
        message.includes(WORKSPACE_FOLDER_TAKEN)
          ? t('create.errors.folderTaken', { name: name.trim() })
          : message.includes(WORKSPACE_NAME_INVALID)
            ? t('create.errors.invalidName')
            : message,
      )
    } finally {
      setBusy(false)
    }
  }

  return (
    <Modal open={open} onOpenChange={(next) => (busy ? null : onOpenChange(next))}>
      <ModalContent size="md" className="gap-0 p-0" data-testid="workspace-create-dialog">
        <form
          noValidate
          onSubmit={(event) => {
            event.preventDefault()
            void submit()
          }}
        >
          <ModalHeader className="space-y-2 border-b px-5 py-4">
            <ModalTitle>{t('create.title')}</ModalTitle>
            <ModalDescription>{t('create.description')}</ModalDescription>
          </ModalHeader>
          <div className="flex flex-col gap-4 px-5 py-4">
            <Field label={t('create.nameLabel')}>
              {({ id, describedBy, invalid }) => (
                <TextInput
                  size="lg"
                  id={id}
                  aria-describedby={describedBy}
                  aria-invalid={invalid || undefined}
                  value={name}
                  onChange={(event) => {
                    setName(event.target.value)
                    setError('')
                  }}
                  autoFocus
                  onFocus={(event) => event.currentTarget.select()}
                  disabled={busy}
                  data-testid="workspace-create-name"
                />
              )}
            </Field>
            <div className="kui-form-field" role="group" aria-labelledby="workspace-create-location-label">
              <span className="kui-form-label" id="workspace-create-location-label">{t('create.locationLabel')}</span>
              <div className="flex items-center gap-2">
                <div
                  id="workspace-create-location"
                  className="flex h-10 min-w-0 flex-1 items-center gap-2 rounded-lg border border-border bg-muted px-3 text-sm"
                  data-testid="workspace-create-location"
                >
                  <Folder className="size-4 shrink-0 text-muted-foreground" aria-hidden />
                  <span className={location ? 'truncate text-foreground' : 'truncate text-muted-foreground'} title={location || undefined}>
                    {location || t('create.noLocation')}
                  </span>
                </div>
                <Button
                  size="lg"
                  type="button"
                  variant="secondary"
                  onClick={() => void chooseLocation()}
                  disabled={busy}
                  aria-describedby="workspace-create-location"
                  data-testid="workspace-create-choose"
                >
                  {t('create.chooseLocation')}
                </Button>
              </div>
            </div>
            {location && !nameProblem ? (
              <p className="break-all text-xs text-muted-foreground" data-testid="workspace-create-preview">
                {t('create.preview', { path: joinWorkspaceFolderPath(location, name) })}
              </p>
            ) : null}
            {error ? (
              <p className="text-sm text-destructive" role="alert" data-testid="workspace-create-error">{error}</p>
            ) : null}
          </div>
          <ModalFooter className="border-t px-5 py-4">
            <Button size="md" type="button" variant="secondary" onClick={() => onOpenChange(false)} disabled={busy}>
              {t('actions.create.cancel')}
            </Button>
            <Button size="md" variant="primary" type="submit" disabled={busy} data-testid="workspace-create-submit">
              {busy ? <LoaderCircle className="size-4 animate-spin" /> : null}
              {t('create.submit')}
            </Button>
          </ModalFooter>
        </form>
      </ModalContent>
    </Modal>
  )
}
