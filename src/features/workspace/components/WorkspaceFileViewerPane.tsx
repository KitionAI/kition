import { useCallback, useEffect, useRef, useState } from 'react'
import { CopyIcon as Copy, ExternalLinkIcon as ExternalLink, FileTextIcon as FileText, FolderOpenIcon as FolderOpen, ZoomInIcon as ZoomIn, ZoomOutIcon as ZoomOut } from '@kition/tessera/icons/react'
import { useTranslation } from 'react-i18next'
import { ContextMenu, MenuItem } from '@kition/tessera/ui'
import { cn } from '@/lib/cn'
import { copyImageToClipboard, openWorkspaceFile, revealWorkspaceFolder } from '@/services/desktop'
import { resolveWorkspaceFileURL } from '@/services/workspaceFiles'
import type { WorkspaceDocumentFormat } from '@/services/desktop'
import type { KitFileActions } from '@/features/kits/public'
import {
  getWorkspaceItemFormatLabel,
  getWorkspaceItemIcon,
  getWorkspaceItemIconColorClass,
  getWorkspaceItemTitle,
} from '@/features/workspace/lib/workspace'
import { notify } from '@/lib/notify'
import { KitImportButtons } from './kits/KitImportButtons'
import { KitFilePane } from './kits/KitFilePane'
import { kitEditorFor } from './kits/kitEditors'

type WorkspaceFileViewerPaneProps = {
  path: string
  format: WorkspaceDocumentFormat
  active: boolean
  onOpenAgent?: () => void
  fileActions?: KitFileActions
}

function basenameFromPath(path: string) {
  const segments = String(path || '').split('/').filter(Boolean)
  return segments[segments.length - 1] || path
}

function parentFolderFromPath(path: string) {
  const segments = String(path || '').split('/').filter(Boolean)
  if (segments.length <= 1) {
    return ''
  }
  return segments.slice(0, -1).join('/')
}

export function WorkspaceFileViewerPane(props: WorkspaceFileViewerPaneProps) {
  const kit = kitEditorFor(props.format)
  if (kit) {
    return <KitFilePane kit={kit} path={props.path} active={props.active} onOpenAgent={props.onOpenAgent} fileActions={props.fileActions} />
  }
  return <WorkspaceFileViewer {...props} />
}

/** Formats the Viewer shows as plain text. */
const TEXT_FORMATS = new Set<WorkspaceDocumentFormat>(['text', 'json', 'csv', 'markdown', 'html'])
/** The most text the Viewer shows of one file; the rest is left to the system app. */
const TEXT_LIMIT_BYTES = 512 * 1024
const ZOOM_STEP = 1.25
const ZOOM_MIN = 0.05
const ZOOM_MAX = 16

type TextState = { status: 'loading' } | { status: 'failed' } | { status: 'ready'; text: string; truncated: boolean }

/** Reads the start of a text file of the workspace. */
function useFileText(url: string, enabled: boolean): TextState {
  const [state, setState] = useState<TextState>({ status: 'loading' })
  useEffect(() => {
    if (!enabled) return
    let cancelled = false
    setState({ status: 'loading' })
    void (async () => {
      try {
        const response = await fetch(url)
        if (!response.ok) throw new Error(String(response.status))
        const bytes = new Uint8Array(await response.arrayBuffer())
        const truncated = bytes.byteLength > TEXT_LIMIT_BYTES
        const text = new TextDecoder('utf-8').decode(truncated ? bytes.subarray(0, TEXT_LIMIT_BYTES) : bytes)
        if (!cancelled) setState({ status: 'ready', text, truncated })
      } catch {
        if (!cancelled) setState({ status: 'failed' })
      }
    })()
    return () => { cancelled = true }
  }, [url, enabled])
  return state
}

/** The picture's toolbar buttons: zoom out, fit or actual size, zoom in, copy. */
function ImageControls({ zoom, onStep, onToggleFit, onCopy, copying }: {
  zoom: number | null
  onStep: (factor: number) => void
  onToggleFit: () => void
  onCopy: () => void
  copying: boolean
}) {
  const { t } = useTranslation('workspace')
  return (
    <>
      <button
        type="button"
        className="workspace-file-viewer__action"
        onClick={() => onStep(1 / ZOOM_STEP)}
        aria-label={t('fileViewer.zoomOut')}
        title={t('fileViewer.zoomOut')}
      >
        <ZoomOut className="size-3.5" aria-hidden="true" />
      </button>
      <button
        type="button"
        className="workspace-file-viewer__action workspace-file-viewer__zoom"
        onClick={onToggleFit}
        title={zoom === null ? t('fileViewer.actualSize') : t('fileViewer.fit')}
        data-testid="file-viewer-zoom"
      >
        {zoom === null ? t('fileViewer.fit') : `${Math.round(zoom * 100)}%`}
      </button>
      <button
        type="button"
        className="workspace-file-viewer__action"
        onClick={() => onStep(ZOOM_STEP)}
        aria-label={t('fileViewer.zoomIn')}
        title={t('fileViewer.zoomIn')}
      >
        <ZoomIn className="size-3.5" aria-hidden="true" />
      </button>
      <span className="workspace-file-viewer__separator" aria-hidden="true" />
      <button type="button" className="workspace-file-viewer__action" onClick={onCopy} disabled={copying}>
        <Copy className="size-3.5" aria-hidden="true" />
        <span>{t('fileViewer.copyImage')}</span>
      </button>
    </>
  )
}

/**
 * The Viewer: a read-only look at a file no kit of this build edits (a picture, a clip, a sound,
 * plain text), or a card that says the file cannot be shown and offers the system app.
 */
function WorkspaceFileViewer({ path, format, active }: WorkspaceFileViewerPaneProps) {
  const { t } = useTranslation('workspace')
  const url = resolveWorkspaceFileURL(path)
  const filename = basenameFromPath(path)
  const title = getWorkspaceItemTitle(filename)
  const label = getWorkspaceItemFormatLabel(format)
  const Icon = getWorkspaceItemIcon(format)
  const folderPath = parentFolderFromPath(path)
  const isImage = format === 'image'
  const isText = TEXT_FORMATS.has(format)
  const [busy, setBusy] = useState<'open' | 'reveal' | 'copy' | null>(null)
  const [imageMenu, setImageMenu] = useState<{ x: number; y: number } | null>(null)
  /** The picture's scale; `null` fits it to the pane. */
  const [zoom, setZoom] = useState<number | null>(null)
  const [naturalSize, setNaturalSize] = useState<{ width: number; height: number } | null>(null)
  const imageRef = useRef<HTMLImageElement>(null)
  const fileText = useFileText(url, isText)
  const closeImageMenu = useCallback(() => {
    setImageMenu(null)
    imageRef.current?.focus({ preventScroll: true })
  }, [])

  useEffect(() => {
    setBusy(null)
    setZoom(null)
    setNaturalSize(null)
  }, [path])

  useEffect(() => { setImageMenu(null) }, [path, active])

  const handleCopyImage = async () => {
    try {
      setBusy('copy')
      const copied = await copyImageToClipboard(url)
      if (!copied) throw new Error('Image clipboard write failed')
      notify.success(t('fileViewer.imageCopied'))
    } catch (error) {
      notify.error(t('fileViewer.imageCopyFailed'), {
        description: error instanceof Error ? error.message : String(error),
      })
    } finally {
      setBusy(null)
    }
  }

  const handleOpenExternal = async () => {
    try {
      setBusy('open')
      await openWorkspaceFile(path)
    } catch (error) {
      // The system's app could not open it (none is set for the kind, or the file is gone).
      notify.error(error instanceof Error ? error.message : String(error))
    } finally {
      setBusy(null)
    }
  }

  const handleRevealInFinder = async () => {
    try {
      setBusy('reveal')
      await revealWorkspaceFolder(folderPath || path)
    } finally {
      setBusy(null)
    }
  }

  /** Zooms from the scale on screen, so the first step out of "fit" does not jump. */
  const stepZoom = (factor: number) => {
    const image = imageRef.current
    const shown = zoom ?? (image && image.naturalWidth ? image.getBoundingClientRect().width / image.naturalWidth : 1)
    setZoom(Math.min(ZOOM_MAX, Math.max(ZOOM_MIN, shown * factor)))
  }

  return (
    <div className={cn('workspace-file-viewer', active && 'is-active')} data-testid="file-viewer" data-format={format}>
      <div className="workspace-file-viewer__toolbar">
        <div className="workspace-file-viewer__title">
          <Icon className={cn('size-4 shrink-0', getWorkspaceItemIconColorClass(format))} aria-hidden="true" />
          <span className="workspace-file-viewer__name" title={path}>{title || filename}</span>
          <span className="workspace-file-viewer__format-chip">{label}</span>
          <span className="workspace-file-viewer__format-chip">{t('fileViewer.readOnly')}</span>
        </div>
        <div className="workspace-file-viewer__actions">
          {isImage ? (
            <ImageControls
              zoom={zoom}
              onStep={stepZoom}
              onToggleFit={() => setZoom(zoom === null ? 1 : null)}
              onCopy={() => void handleCopyImage()}
              copying={busy === 'copy'}
            />
          ) : null}
          <KitImportButtons path={path} />
          <button
            type="button"
            className="workspace-file-viewer__action"
            onClick={handleOpenExternal}
            disabled={busy === 'open'}
          >
            <ExternalLink className="size-3.5" aria-hidden="true" />
            <span>{t('fileViewer.openInSystem')}</span>
          </button>
          <button
            type="button"
            className="workspace-file-viewer__action"
            onClick={handleRevealInFinder}
            disabled={busy === 'reveal'}
          >
            <FolderOpen className="size-3.5" aria-hidden="true" />
            <span>{t('fileViewer.showInFinder')}</span>
          </button>
        </div>
      </div>
      <div className="workspace-file-viewer__body">
        {isImage ? (
          <div className={cn('workspace-file-viewer__stage', zoom !== null && 'is-zoomed')}>
            <img ref={imageRef} src={url} alt={filename} tabIndex={active ? 0 : -1}
              className="workspace-file-viewer__image outline-none focus-visible:ring-2 focus-visible:ring-ring"
              style={zoom !== null && naturalSize ? { width: naturalSize.width * zoom, height: naturalSize.height * zoom } : undefined}
              onLoad={(event) => setNaturalSize({ width: event.currentTarget.naturalWidth, height: event.currentTarget.naturalHeight })}
              onContextMenu={(event) => {
                event.preventDefault()
                event.stopPropagation()
                setImageMenu({ x: event.clientX, y: event.clientY })
              }}
              onKeyDown={(event) => {
                if (event.key !== 'ContextMenu' && !(event.shiftKey && event.key === 'F10')) return
                event.preventDefault()
                event.stopPropagation()
                const bounds = event.currentTarget.getBoundingClientRect()
                setImageMenu({ x: bounds.left + 16, y: Math.max(8, bounds.top) + 16 })
              }} />
          </div>
        ) : format === 'video' ? (
          <div className="workspace-file-viewer__stage">
            {/* eslint-disable-next-line jsx-a11y/media-has-caption -- workspace clips carry no caption track */}
            <video src={url} controls preload="metadata" className="workspace-file-viewer__video" data-testid="workspace-video" />
          </div>
        ) : format === 'audio' ? (
          <div className="workspace-file-viewer__stage">
            <div className="workspace-file-viewer__card">
              <Icon className={cn('size-8', getWorkspaceItemIconColorClass(format))} aria-hidden="true" />
              <p className="workspace-file-viewer__placeholder-title">{filename}</p>
              {/* eslint-disable-next-line jsx-a11y/media-has-caption -- workspace sounds carry no caption track */}
              <audio src={url} controls preload="metadata" className="w-full" data-testid="workspace-audio" />
            </div>
          </div>
        ) : format === 'pdf' ? (
          <iframe
            src={url}
            title={filename}
            className="workspace-file-viewer__iframe"
          />
        ) : isText && fileText.status !== 'failed' ? (
          fileText.status === 'loading' ? (
            <div className="workspace-file-viewer__stage" role="status">
              <p className="workspace-file-viewer__placeholder-tip">{t('fileViewer.loading')}</p>
            </div>
          ) : (
            <div className="workspace-file-viewer__text-scroll">
              {fileText.truncated ? (
                <p className="workspace-file-viewer__notice">{t('fileViewer.textTruncated')}</p>
              ) : null}
              {/* eslint-disable-next-line jsx-a11y/no-noninteractive-tabindex -- a scrolling region must be reachable by keyboard */}
              <pre className="workspace-file-viewer__text" tabIndex={0} data-testid="file-viewer-text">{fileText.text}</pre>
            </div>
          )
        ) : (
          <div className="workspace-file-viewer__stage">
            <div className="workspace-file-viewer__card">
              <FileText className="size-8 text-muted-foreground" aria-hidden="true" />
              <p className="workspace-file-viewer__placeholder-title">
                {t('fileViewer.previewUnsupported', { label })}
              </p>
              <p className="workspace-file-viewer__placeholder-tip">
                {t('fileViewer.previewTip')}
              </p>
              <p className="workspace-file-viewer__placeholder-path">{path}</p>
              <button
                type="button"
                className="workspace-file-viewer__primary"
                onClick={handleOpenExternal}
                disabled={busy === 'open'}
              >
                <ExternalLink className="size-3.5" aria-hidden="true" />
                <span>{t('fileViewer.openInSystem')}</span>
              </button>
            </div>
          </div>
        )}
      </div>
      {active && isImage && imageMenu ? (
        <ContextMenu at={imageMenu} onClose={closeImageMenu} label={t('fileViewer.imageActions')}>
          <MenuItem
            icon={Copy}
            label={t('fileViewer.copyImage')}
            disabled={busy === 'copy'}
            testId="context-action-copy-image"
            onSelect={() => {
              void handleCopyImage()
            }}
          />
        </ContextMenu>
      ) : null}
    </div>
  )
}
