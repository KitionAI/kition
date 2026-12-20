import type { FeedbackScreenshot } from './feedbackDraft'

/** How many screenshots a draft holds, and how large each may be. */
export const MAX_SCREENSHOTS = 3
export const MAX_SCREENSHOT_BYTES = 5 * 1024 * 1024

/** A file that was not added, and why. */
export type RefusedScreenshot = { name: string; reason: 'notImage' | 'tooLarge' | 'tooMany' }

/**
 * Which of `files` (pasted or dropped) join the `count` screenshots already in the draft: images
 * only, each at most `MAX_SCREENSHOT_BYTES`, `MAX_SCREENSHOTS` in all; the rest with the reason.
 */
export function sortScreenshots(files: readonly File[], count: number): { accepted: File[]; refused: RefusedScreenshot[] } {
  const accepted: File[] = []
  const refused: RefusedScreenshot[] = []
  for (const file of files) {
    if (!file.type.startsWith('image/')) refused.push({ name: file.name, reason: 'notImage' })
    else if (file.size > MAX_SCREENSHOT_BYTES) refused.push({ name: file.name, reason: 'tooLarge' })
    else if (count + accepted.length >= MAX_SCREENSHOTS) refused.push({ name: file.name, reason: 'tooMany' })
    else accepted.push(file)
  }
  return { accepted, refused }
}

/** The files a paste or a drop carries. */
export function transferredFiles(transfer: DataTransfer | null): File[] {
  if (!transfer) return []
  if (transfer.files?.length) return Array.from(transfer.files)
  return Array.from(transfer.items ?? [])
    .filter((item) => item.kind === 'file')
    .flatMap((item) => {
      const file = item.getAsFile()
      return file ? [file] : []
    })
}

let nextId = 0

/** `file` as a draft's screenshot, with a `data:` URL for its thumbnail. */
export function readScreenshot(file: File): Promise<FeedbackScreenshot> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader()
    reader.onload = () => {
      nextId += 1
      resolve({ id: `screenshot-${nextId}`, name: file.name, type: file.type, size: file.size, url: String(reader.result) })
    }
    reader.onerror = () => reject(reader.error ?? new Error('could not read the image'))
    reader.readAsDataURL(file)
  })
}
