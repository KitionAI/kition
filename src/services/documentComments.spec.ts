import { describe, expect, it } from 'vitest'
import { documentCommentAccess, LOCAL_COMMENT_AUTHOR } from './documentComments'

describe('documentCommentAccess', () => {
  it('comments as the local person, and leaves what they may do to a comment to the role (CM-C12)', () => {
    const access = documentCommentAccess(false)
    expect(access).toMatchObject({ me: expect.any(String), canComment: true })
    // The Kit UI protocol has no othersReadOnly any more: the kit's role rule decides.
    expect(access).not.toHaveProperty('othersReadOnly')
    expect(access.mine(LOCAL_COMMENT_AUTHOR)).toBe(true)
    expect(access.mine('u:someone-else')).toBe(false)
    // A read-only document takes no comments.
    expect(documentCommentAccess(true).canComment).toBe(false)
  })
})
