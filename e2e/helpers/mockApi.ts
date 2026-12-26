import type { Page, Route } from '@playwright/test'

type MockLocalWorkspaceApiOptions = {
  discoverModelsByProvider?: Record<string, string[]>
}

const jsonHeaders = {
  'content-type': 'application/json',
}

function fulfill(route: Route, body: unknown, status = 200) {
  return route.fulfill({
    status,
    headers: jsonHeaders,
    body: JSON.stringify(body),
  })
}

export function fulfillJson(route: Route, body: unknown, status = 200) {
  return route.fulfill({
    status,
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify(body),
  })
}

export async function mockLocalWorkspaceApi(page: Page, options: MockLocalWorkspaceApiOptions = {}) {
  const agentSessions: any[] = []
  let nextAgentSessionId = 701

  await page.route('**/health', async (route) => {
    await route.fulfill({
      status: 200,
      headers: {
        'content-type': 'application/json',
      },
      body: JSON.stringify({ status: 'ok' }),
    })
  })

  await page.route('**/api/v1/**', async (route) => {
    const request = route.request()
    const url = new URL(request.url())
    const path = url.pathname
    const method = request.method()

    if (method === 'GET' && path === '/api/v1/models') {
      return fulfill(route, [
        {
          id: 1,
          user_id: 1,
          name: 'Local Development Model',
          provider: 'OpenAI Compatible',
          model_name: 'gpt-test',
          api_key: '',
          is_default: true,
          is_active: true,
          is_system_builtin: false,
          capabilities: ['text'],
          created_at: '2026-04-21T00:00:00Z',
          updated_at: '2026-04-21T00:00:00Z',
        },
      ])
    }

    if (method === 'GET' && path === '/api/v1/agent/capabilities') {
      return fulfill(route, {
        code: 200,
        data: {
          tools: [
            {
              name: 'source_file_search',
              description: 'Fuzzy-search read-only local analysis paths.',
              category: 'context',
              input_schema: {
                type: 'object',
                properties: {
                  query: { type: 'string' },
                },
              },
              permission: 'read-only',
              enabled: true,
            },
            {
              name: 'source_search',
              description: 'Search local analysis content with line-level evidence.',
              category: 'context',
              input_schema: {
                type: 'object',
                properties: {
                  query: { type: 'string' },
                  mode: { type: 'string', enum: ['literal', 'regex'] },
                },
              },
              permission: 'read-only',
              enabled: true,
            },
            {
              name: 'source_read',
              description: 'Read a bounded line range from a local analysis source.',
              category: 'context',
              input_schema: {
                type: 'object',
                properties: {
                  source_id: { type: 'string' },
                  path: { type: 'string' },
                  start_line: { type: 'integer' },
                  line_count: { type: 'integer' },
                },
              },
              permission: 'read-only',
              enabled: true,
            },
            {
              name: 'web_search',
              description: 'Search the public web with the selected model hosted search tool.',
              category: 'research',
              input_schema: {
                type: 'object',
                properties: {
                  query: { type: 'string' },
                },
              },
              permission: 'network-read',
              enabled: true,
            },
          ],
          skills: [],
          governance: {
            permission_mode: 'workspace-write',
            sandbox_enabled: true,
            shell_enabled: false,
          },
          surfaces: {
            http: true,
            ndjson_stream: true,
            local_source_access: true,
          },
        },
      })
    }

    // As the runtime lists them (agent-sessions.schema.json): the latest 100, then the pinned ones that are older.
    if (method === 'GET' && path === '/api/v1/agent/sessions') {
      const latest = agentSessions.slice(0, 100)
      const older = agentSessions.slice(100).filter((session) => session.pinned)
      return fulfill(route, {
        code: 200,
        data: {
          items: [...latest, ...older],
        },
      })
    }

    const agentSessionMatch = path.match(/^\/api\/v1\/agent\/sessions\/(\d+)$/)
    if (method === 'PATCH' && agentSessionMatch) {
      const session = agentSessions.find((each) => each.id === Number(agentSessionMatch[1]))
      if (!session) return fulfill(route, { code: 404, message: 'Agent session not found' }, 404)
      return fulfill(route, { code: 200, data: Object.assign(session, request.postDataJSON()) })
    }
    if (method === 'DELETE' && agentSessionMatch) {
      const index = agentSessions.findIndex((session) => session.id === Number(agentSessionMatch[1]))
      if (index < 0) return fulfill(route, { code: 404, message: 'Agent session not found' }, 404)
      agentSessions.splice(index, 1)
      return fulfill(route, { code: 200, data: { deleted: true } })
    }

    if (method === 'POST' && path === '/api/v1/agent/sessions') {
      const payload = request.postDataJSON() as {
        title?: string
        active_document_path?: string
      }
      const now = '2026-04-21T04:10:00Z'
      const session = {
        id: nextAgentSessionId++,
        user_id: 1,
        title: payload.title || 'New chat',
        workspace_root: 'browser-local-workspace',
        active_document_path: payload.active_document_path || '',
        created_at: now,
        updated_at: now,
      }

      agentSessions.unshift(session)

      return fulfill(route, {
        code: 200,
        data: session,
      })
    }

    const agentSessionEventsMatch = path.match(/^\/api\/v1\/agent\/sessions\/(\d+)\/session-events$/)
    if (method === 'GET' && agentSessionEventsMatch) {
      const after = url.searchParams.get('after')
      return fulfill(route, {
        code: 200,
        data: after === null ? { items: [] } : { items: [], next_after: Number(after) },
      })
    }

    if (method === 'POST' && path === '/api/v1/desktop/providers/discover-models') {
      const payload = request.postDataJSON() as {
        provider_type?: string
      }
      const providerType = String(payload.provider_type || '')
      const models = options.discoverModelsByProvider?.[providerType] || ['gpt-test']

      return fulfill(route, {
        code: 200,
        data: {
          endpoint: providerType === 'kition_console'
            ? 'https://kition.ai/api/llm/v1/models'
            : '/models',
          models,
          fetched_at: '2026-04-21T01:23:45Z',
        },
      })
    }

    return fulfill(route, {
      code: 200,
      data: {},
    })
  })
}
