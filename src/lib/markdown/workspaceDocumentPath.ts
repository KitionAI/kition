const documentExtensionPattern = /\.(?:md|markdown|kitable|txt|html|htm|json|csv|tsv|docx|xlsx|xls|pptx|ppt|pdf|png|jpe?g|gif|webp|svg|mp4|mov|webm|mp3|wav|m4a)$/i

/**
 * Whether `path` (with `/`) reads as a document of the workspace: a relative path with an extension Kition opens.
 * Apart from the Markdown renderer, which the first screen does not load.
 */
export function isWorkspaceDocumentPath(path: string, isDocumentPath?: (path: string) => boolean) {
  if (!path || path.startsWith('/') || path.includes('://') || /^[a-z]:\//i.test(path)) return false
  return documentExtensionPattern.test(path) || Boolean(isDocumentPath?.(path))
}
