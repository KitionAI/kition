import { getDesktopBridge } from './desktopClient/bridge'
import { loadStoredPortalAccountSession } from './portalAccount'

/**
 * Who comments on a document here (Kition platform rule M23). Kition Desktop has one person: they
 * comment as the local person. What they may do to a comment is the kit's one rule by role
 * (KitCommon CM-C12): a writable document opens with the role `edit`, so they reply to, resolve,
 * delete and move any thread, including those others wrote in a file someone sent them, and change
 * only their own comments' text; a read-only one takes no comments.
 */
/** The principal of edits and comments made in this window. */
export const LOCAL_COMMENT_AUTHOR = 'user:local'

export type DocumentCommentAccess = {
  /** The `author` of what this person writes. */
  me: string
  /** Whether this person may write comments. */
  canComment: boolean
  /** Whether `author` is this person. */
  mine: (author: string) => boolean
}

/** The comment access of a document; a `readOnly` document takes no comments. */
export function documentCommentAccess(readOnly: boolean): DocumentCommentAccess {
  return { me: LOCAL_COMMENT_AUTHOR, canComment: !readOnly, mine: (author) => author === LOCAL_COMMENT_AUTHOR }
}

/** Only the person's public identity crosses the frame boundary. The local account supplies the
 * display name on Desktop. The account label is also available in a signed-in web preview. */
export async function kitCommentIdentity(readOnly: boolean) {
  const bridge = getDesktopBridge()
  const [session, localName] = await Promise.all([
    loadStoredPortalAccountSession().catch(() => null),
    bridge?.LocalDisplayName?.().catch(() => ''),
  ])
  const account = session && session.expires_at > Date.now() && session.user_id > 0 ? session : null
  const { me, canComment } = documentCommentAccess(readOnly)
  // The installation belongs to this OS account and is shared by its workspace windows.
  // Give documents their own public identifier, independent of display-name changes.
  let author = me
  if (account) {
    author = `user:${account.user_id}`
  } else {
    const installation = await bridge?.BootstrapStatus?.().then(status => status.installation_id).catch(() => '')
    if (installation) {
      const digest = await crypto.subtle.digest('SHA-256', new TextEncoder().encode(`kition:comment-author:${installation}`))
      author = `user:local:${Array.from(new Uint8Array(digest), byte => byte.toString(16).padStart(2, '0')).join('')}`
    }
  }
  return {
    me: author,
    name: localName?.trim() || account?.user_email || '',
    canComment,
  }
}
