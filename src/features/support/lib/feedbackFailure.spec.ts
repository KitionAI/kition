import { describe, expect, it } from 'vitest'
import { describeFeedbackFailure } from './feedbackFailure'

const t = (key: string, options?: Record<string, unknown>) => (options ? `${key} ${JSON.stringify(options)}` : key)
const describeIt = (message: string, online = true) => describeFeedbackFailure(t, new Error(message), online)

describe('describeFeedbackFailure', () => {
  it('says what happened: offline, no answer in time, not reached', () => {
    expect(describeIt('network: error sending request', false)).toBe('about.feedbackFailedOffline')
    expect(describeIt('timeout: operation timed out')).toBe('about.feedbackFailedTimeout')
    expect(describeIt('network: error sending request for url')).toBe('about.feedbackFailedUnreachable')
  })

  it('names the status the service answered, and its reason', () => {
    expect(describeIt('status 429: too many requests')).toBe('about.feedbackFailedTooMany')
    expect(describeIt('status 503: ')).toBe('about.feedbackFailedServer {"status":503}')
    expect(describeIt('status 400: invalid JSON body')).toBe('about.feedbackFailedRefused {"status":400,"reason":"invalid JSON body"}')
    expect(describeIt('status 413: ')).toBe('about.feedbackFailedRefusedNoReason {"status":413}')
  })

  it('says the service answered without a ticket', () => {
    expect(describeIt('invalid: the feedback service answered without a ticket')).toBe('about.feedbackFailedInvalid')
  })

  it('names any other failure as it came, and says when none was given', () => {
    expect(describeIt('no feedback route in this build')).toBe('about.feedbackFailedOther {"reason":"no feedback route in this build"}')
    expect(describeFeedbackFailure(t, undefined)).toBe('about.feedbackFailedUnknown')
  })
})
