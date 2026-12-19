import { kitIconComponent } from '@/components/KitIcon'
import { kitOwningWorkspacePath } from '@/services/workspaceFormats'
import { FileImageIcon as FileImage, FileSpreadsheetIcon as FileSpreadsheet, FileTextIcon as FileText, FileTypeCornerIcon as FileType2, FileVideoCameraIcon as FileVideo2, PresentationIcon as Presentation, Volume2Icon as Volume2, type IconComponent } from '@kition/tessera/icons/react'

/** The icon of a workspace file in AI Chat: its kit's icon, else one for its kind of file. */
export function agentDocumentIcon(path: string): IconComponent {
  const lowerPath = path.toLowerCase()
  // A file only a kit knows shows the kit's icon.
  const kit = kitOwningWorkspacePath(path)
  if (kit) {
    return kitIconComponent(kit.name, { small: true })
  }
  if (/\.(xlsx|xls|csv|tsv)$/i.test(lowerPath)) {
    return FileSpreadsheet
  }
  if (/\.docx$/i.test(lowerPath)) {
    return FileType2
  }
  if (/\.(pptx|ppt)$/i.test(lowerPath)) {
    return Presentation
  }
  if (/\.(png|jpe?g|gif|webp|svg)$/i.test(lowerPath)) {
    return FileImage
  }
  if (/\.(mp4|mov|webm)$/i.test(lowerPath)) {
    return FileVideo2
  }
  if (/\.(mp3|wav|m4a)$/i.test(lowerPath)) {
    return Volume2
  }
  return FileText
}

/** A workspace path's file name, which AI Chat shows instead of the whole path. */
export function agentFileName(path: string): string {
  return path.split(/[\\/]/).filter(Boolean).pop() || path
}
