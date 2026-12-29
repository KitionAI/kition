import type { HostDocumentFormat } from './desktopClient/bridge'

/** Kition's own formats and their extensions; the first extension is the format's usual one. */
export const HOST_FORMATS: readonly { format: Exclude<HostDocumentFormat, 'retired' | 'binary'>; extensions: readonly string[]; label: string }[] = [
  { format: 'markdown', extensions: ['md', 'markdown'], label: 'MD' },
  { format: 'docx', extensions: ['docx'], label: 'Doc' },
  { format: 'xlsx', extensions: ['xlsx', 'xls'], label: 'Excel' },
  { format: 'pptx', extensions: ['pptx', 'ppt'], label: 'PPT' },
  { format: 'pdf', extensions: ['pdf'], label: 'PDF' },
  { format: 'csv', extensions: ['csv', 'tsv'], label: 'CSV' },
  { format: 'json', extensions: ['json'], label: 'JSON' },
  { format: 'text', extensions: ['txt'], label: 'TXT' },
  { format: 'html', extensions: ['html', 'htm'], label: 'HTML' },
  { format: 'image', extensions: ['png', 'jpg', 'jpeg', 'gif', 'webp', 'svg'], label: 'Image' },
  { format: 'video', extensions: ['mp4', 'mov', 'webm'], label: 'Video' },
  { format: 'audio', extensions: ['mp3', 'wav', 'm4a'], label: 'Audio' },
]
