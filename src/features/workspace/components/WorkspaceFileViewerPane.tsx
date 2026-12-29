import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { CopyIcon as Copy, ExternalLinkIcon as ExternalLink, FileTextIcon as FileText, FolderOpenIcon as FolderOpen, ZoomInIcon as ZoomIn, ZoomOutIcon as ZoomOut } from '@kition/tessera/icons/react'
import { useTranslation } from 'react-i18next'
import { ContextMenu, MenuItem } from '@kition/tessera/ui'
import { cn } from '@/lib/cn'
import { fileManagerContext } from '@/lib/fileManager'
import { copyImageToClipboard, openWorkspaceFile, revealWorkspaceFolder } from '@/services/desktop'
import { getDesktopBridge } from '@/services/desktopClient/bridge'
import { resolveWorkspaceFileURL } from '@/services/workspaceFiles'
import { isPicture } from '@/services/workspaceFormats'
import type { WorkspaceDocumentFormat } from '@/services/desktop'
import { untitledDocument, type KitFileActions } from '@/features/kits/public'
import {
  getWorkspaceItemFormatLabel,
  getWorkspaceItemIcon,
  getWorkspaceItemIconColorClass,
  getWorkspaceItemTitle,
} from '@/features/workspace/lib/workspace'
import { notify } from '@/lib/notify'
import { markViewerShown } from '@/features/workspace/lib/viewerShown'
import { KitImportButtons } from './kits/KitImportButtons'
import { KitFilePane, UntitledKitPane } from './kits/KitFilePane'
import { kitEditorFor } from './kits/kitEditors'

type WorkspaceFileViewerPaneProps = {
  path: string
  format: WorkspaceDocumentFormat
  active: boolean
  onOpenAgent?: () => void
  fileActions?: KitFileActions
  /** The file's bytes as an object URL, for a file outside the workspace: no workspace actions then. */
  source?: string
  /** What the person should know of why the Viewer shows the file. */
  notice?: string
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
  const { t } = useTranslation('workspace')
  const kit = kitEditorFor(props.format)
  if (kit) {
    const picture = isPicture(props.path) ? <WorkspaceFileViewer path={props.path} active={props.active} format="image" notice={t('fileViewer.editorRefused')} /> : undefined
    return <KitFilePane kit={kit} path={props.path} active={props.active} onOpenAgent={props.onOpenAgent} fileActions={props.fileActions} refused={picture} />
  }
  return <WorkspaceFileViewer {...props} />
}

/**
 * A tab with no workspace file: a document a kit made, or a file Open With opened from outside the
 * workspace, in the kit that opens its format, else (only such a file) in the read-only Viewer.
 */
export function UntitledPane(props: { untitledId: string; name: string; format: WorkspaceDocumentFormat; active: boolean }) {
  const { t } = useTranslation('workspace')
  if (!kitEditorFor(props.format)) return <ExternalFileViewer {...props} />
  const picture = isPicture(props.name) ? <ExternalFileViewer {...props} format="image" notice={t('fileViewer.editorRefused')} /> : undefined
  return <UntitledKitPane {...props} refused={picture} />
}

/** Formats the Viewer shows as plain text. */
const TEXT_FORMATS = new Set<WorkspaceDocumentFormat>(['text', 'json', 'csv', 'markdown', 'html'])
/** The most text the Viewer shows of one file; the rest is left to the system app. */
const TEXT_LIMIT_BYTES = 512 * 1024
const ZOOM_STEP = 1.25
const ZOOM_MIN = 0.05
const ZOOM_MAX = 16

/** `url`: the file the text was read from. */
type TextState = { status: 'loading' } | { status: 'failed' } | { status: 'ready'; text: string; truncated: boolean; url: string }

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
        if (!cancelled) setState({ status: 'ready', text, truncated, url })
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

/** The MIME type an object URL needs for the Viewer to show the format (a PDF's frame, an SVG). */
function sourceType(name: string, format: WorkspaceDocumentFormat) {
  if (format === 'pdf') return 'application/pdf'
  if (/\.svg$/i.test(name)) return 'image/svg+xml'
  return ''
}

/**
 * A file Open With opened from outside the workspace that no kit of this build opens: the read-only
 * Viewer on the bytes read from it, without the actions on a workspace file.
 */
export function ExternalFileViewer({ untitledId, name, format, active, notice }: { untitledId: string; name: string; format: WorkspaceDocumentFormat; active: boolean; notice?: string }) {
  const bytes = untitledDocument(untitledId)?.bytes
  const source = useMemo(() => (bytes ? URL.createObjectURL(new Blob([bytes], { type: sourceType(name, format) })) : ''), [bytes, name, format])
  useEffect(() => () => { if (source) URL.revokeObjectURL(source) }, [source])
  return source ? <WorkspaceFileViewer path={name} format={format} active={active} source={source} untitledId={untitledId} notice={notice} /> : null
}

/**
 * Shows the folder of the workspace file `path`, or of the file outside it that the untitled document `untitledId` is, in the
 * system's file manager; `revealing` while it does.
 */
function useRevealFolder(path: string, untitledId?: string) {
  const { t } = useTranslation('workspace')
  const [revealing, setRevealing] = useState(false)
  const reveal = async () => {
    try {
      setRevealing(true)
      if (!untitledId) return void (await revealWorkspaceFolder(parentFolderFromPath(path) || path))
      const external = untitledDocument(untitledId)?.external
      const shown = external ? await getDesktopBridge()?.RevealExternalFile?.(external) : false
      if (!shown) notify.error(t('fileViewer.gone', { name: path }))
    } catch (error) {
      notify.error(error instanceof Error ? error.message : String(error))
    } finally {
      setRevealing(false)
    }
  }
  return { reveal: () => void reveal(), revealing }
}

/** What a file of a kit that is gone says: nothing here opens it, it is as it was, and where it is. */
function RetiredFileCard({ path, filename, untitledId }: { path: string; filename: string; untitledId?: string }) {
  const { t } = useTranslation('workspace')
  const { reveal, revealing } = useRevealFolder(path, untitledId)
  return (
    <div className="workspace-file-viewer__stage">
      <div className="workspace-file-viewer__card" data-testid="file-retired">
        <FileText className="size-8 text-muted-foreground" aria-hidden="true" />
        <p className="workspace-file-viewer__placeholder-title">{filename}</p>
        <p className="workspace-file-viewer__placeholder-tip">
          {t('fileViewer.retired', { extension: filename.slice(filename.lastIndexOf('.')).toLowerCase() })}
        </p>
        <p className="workspace-file-viewer__placeholder-path">{path}</p>
        <button type="button" className="workspace-file-viewer__primary" onClick={reveal} disabled={revealing} data-testid="file-retired-reveal">
          <FolderOpen className="size-3.5" aria-hidden="true" />
          <span>{t('fileViewer.showInFinder', fileManagerContext())}</span>
        </button>
      </div>
    </div>
  )
}

/** A workspace file's actions in the Viewer: the kits' imports, the system's app, and its folder. */
function WorkspaceFileActions({ path, opening, onOpen }: { path: string; opening: boolean; onOpen: () => void }) {
  const { t } = useTranslation('workspace')
  const { reveal, revealing } = useRevealFolder(path)
  return (
    <>
      <KitImportButtons path={path} />
      <button type="button" className="workspace-file-viewer__action" onClick={onOpen} disabled={opening}>
        <ExternalLink className="size-3.5" aria-hidden="true" />
        <span>{t('fileViewer.openInSystem')}</span>
      </button>
      <button type="button" className="workspace-file-viewer__action" onClick={reveal} disabled={revealing}>
        <FolderOpen className="size-3.5" aria-hidden="true" />
        <span>{t('fileViewer.showInFinder', fileManagerContext())}</span>
      </button>
    </>
  )
}

/**
 * The Viewer: a read-only look at a file no kit of this build edits (a picture, a clip, a sound,
 * plain text), or a card that says the file cannot be shown and offers the system app. Once the
 * file shows (its picture, clip, sound, PDF or text loaded), it says so (`markViewerShown`): the
 * workspace file `path`, or the file from outside the workspace of untitled document `untitledId`.
 */
function WorkspaceFileViewer({ path, format, active, source, untitledId, notice }: WorkspaceFileViewerPaneProps & { untitledId?: string }) {
  const { t } = useTranslation('workspace')
  const url = source ?? resolveWorkspaceFileURL(path)
  const filename = basenameFromPath(path)
  const title = getWorkspaceItemTitle(filename)
  const label = getWorkspaceItemFormatLabel(format)
  const Icon = getWorkspaceItemIcon(format)
  const isImage = format === 'image'
  const isText = TEXT_FORMATS.has(format)
  const [busy, setBusy] = useState<'open' | 'copy' | null>(null)
  const [imageMenu, setImageMenu] = useState<{ x: number; y: number } | null>(null)
  /** The picture's scale; `null` fits it to the pane. */
  const [zoom, setZoom] = useState<number | null>(null)
  const [naturalSize, setNaturalSize] = useState<{ width: number; height: number } | null>(null)
  const imageRef = useRef<HTMLImageElement>(null)
  const fileText = useFileText(url, isText)
  /** The file whose picture, clip, sound or PDF loaded. */
  const [loadedUrl, setLoadedUrl] = useState<string | null>(null)
  const shows = loadedUrl === url || (fileText.status === 'ready' && fileText.url === url)
  useEffect(() => (shows ? markViewerShown(untitledId ? { untitledId } : { path }) : undefined), [shows, path, untitledId])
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
      if (!copied) throw new Error(t('fileViewer.clipboardRefused'))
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
      notify.error(t('kitEditor.openFailedTitle', { name: filename }), { description: error instanceof Error ? error.message : String(error) })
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
          {source ? null : <WorkspaceFileActions path={path} opening={busy === 'open'} onOpen={handleOpenExternal} />}
        </div>
      </div>
      {notice ? <p className="workspace-file-viewer__notice" role="status" data-testid="file-viewer-notice">{notice}</p> : null}
      <div className="workspace-file-viewer__body">
        {isImage ? (
          <div className={cn('workspace-file-viewer__stage', zoom !== null && 'is-zoomed')}>
            <img ref={imageRef} src={url} alt={filename} tabIndex={active ? 0 : -1}
              className="workspace-file-viewer__image outline-none focus-visible:ring-2 focus-visible:ring-ring"
              style={zoom !== null && naturalSize ? { width: naturalSize.width * zoom, height: naturalSize.height * zoom } : undefined}
              onLoad={(event) => {
                setNaturalSize({ width: event.currentTarget.naturalWidth, height: event.currentTarget.naturalHeight })
                setLoadedUrl(url)
              }}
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
            <video src={url} controls preload="metadata" className="workspace-file-viewer__video" data-testid="workspace-video" onLoadedMetadata={() => setLoadedUrl(url)} />
          </div>
        ) : format === 'audio' ? (
          <div className="workspace-file-viewer__stage">
            <div className="workspace-file-viewer__card">
              <Icon className={cn('size-8', getWorkspaceItemIconColorClass(format))} aria-hidden="true" />
              <p className="workspace-file-viewer__placeholder-title">{filename}</p>
              {/* eslint-disable-next-line jsx-a11y/media-has-caption -- workspace sounds carry no caption track */}
              <audio src={url} controls preload="metadata" className="w-full" data-testid="workspace-audio" onLoadedMetadata={() => setLoadedUrl(url)} />
            </div>
          </div>
        ) : format === 'pdf' ? (
          <iframe
            src={url}
            title={filename}
            className="workspace-file-viewer__iframe"
            onLoad={() => setLoadedUrl(url)}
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
        ) : format === 'retired' ? (
          <RetiredFileCard path={path} filename={filename} untitledId={untitledId} />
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
              {source ? null : (
                <button
                  type="button"
                  className="workspace-file-viewer__primary"
                  onClick={handleOpenExternal}
                  disabled={busy === 'open'}
                >
                  <ExternalLink className="size-3.5" aria-hidden="true" />
                  <span>{t('fileViewer.openInSystem')}</span>
                </button>
              )}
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
