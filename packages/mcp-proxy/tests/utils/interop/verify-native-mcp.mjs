/** Native clients against the existing SDK-backed HTTP/SSE fixtures. Test-only Node host. */
import { createServer } from 'vite'
import { execFile } from 'node:child_process'
import { promisify } from 'node:util'
import { fileURLToPath } from 'node:url'
import { join } from 'node:path'
import { createServer as createHttpServer } from 'node:http'
import assert from 'node:assert/strict'
const root = fileURLToPath(new URL('../../../', import.meta.url))
const server = await createServer({
  root,
  configFile: false,
  envDir: false,
  publicDir: false,
  logLevel: 'silent',
  cacheDir: join(root, '.local/rust-vector-cache'),
  server: { middlewareMode: true, watch: null },
  appType: 'custom',
  optimizeDeps: { noDiscovery: true },
})
try {
  const { httpFixture } = await server.ssrLoadModule('/tests/local/http-fixtures.ts')
  for (const [legacy, options, mode] of [
    [false, {}, 'modern'],
    [false, { legacyProtocol: true }, 'legacy'],
    [true, {}, 'legacy'],
    [false, { legacyProtocol: true, taskMode: 'sample' }, 'sample'],
    [true, { taskMode: 'batched' }, 'batched'],
    [true, { taskMode: 'foreign-task' }, 'foreign-task'],
    [true, { taskMode: 'bad-output' }, 'bad-output'],
    [false, { legacyProtocol: true, taskMode: 'wait' }, 'abort-task'],
  ]) {
    const fixture = await httpFixture(legacy, options)
    try {
      await promisify(execFile)(
        'cargo',
        [
          'test',
          '--locked',
          '--manifest-path',
          'src-tauri/Cargo.toml',
          '--lib',
          '--no-default-features',
          '--',
          '--exact',
          'mcp::client::tests::configured_http_interop_fixture',
        ],
        {
          cwd: root,
          windowsHide: true,
          timeout: 120000,
          env: {
            ...process.env,
            MCP_PROXY_NATIVE_HTTP_URL: fixture.url,
            MCP_PROXY_NATIVE_HTTP_TRANSPORT: legacy ? 'sse' : 'streamable-http',
            MCP_PROXY_NATIVE_HTTP_MODE: mode,
          },
        },
      )
      if (options.taskMode && fixture.taskCalls() !== 1)
        throw new Error('Native task was submitted more than once')
      if (mode === 'abort-task')
        await Promise.race([
          fixture.taskCancelled,
          new Promise((_, reject) =>
            setTimeout(
              () => reject(new Error('Dropped native task did not send tasks/cancel')),
              1500,
            ),
          ),
        ])
      process.stdout.write(`Native MCP interop passed: ${legacy ? 'SSE' : 'HTTP'} ${mode}\n`)
    } finally {
      await fixture.close()
    }
  }
  let calls = 0,
    lists = 0,
    failure
  const http = createHttpServer(async (request, response) => {
    try {
      const chunks = []
      for await (const chunk of request) chunks.push(chunk)
      const frame = JSON.parse(Buffer.concat(chunks).toString())
      let result
      if (frame.method === 'server/discover')
        result = { resultType: 'complete', supportedVersions: ['2026-07-28'], capabilities: {} }
      else if (frame.method === 'tools/list') {
        lists++
        result = {
          resultType: 'complete',
          cacheScope: 'private',
          ttlMs: 60000,
          tools: [
            {
              name: 'mirrored',
              inputSchema: {
                type: 'object',
                properties: { tenant: { type: 'string', 'x-mcp-header': 'Tenant' } },
              },
            },
          ],
        }
      } else if (frame.method === 'tools/call') {
        calls++
        assert.equal(request.headers['mcp-param-tenant'], '=?base64?IOS4rSA=?=')
        response.writeHead(400, { 'Content-Type': 'application/json' })
        response.end(
          JSON.stringify({
            jsonrpc: '2.0',
            id: frame.id,
            error: { code: -32020, message: 'Header mismatch fixture' },
          }),
        )
        return
      } else throw new Error('Unexpected native header fixture method')
      response.writeHead(200, { 'Content-Type': 'application/json' })
      response.end(JSON.stringify({ jsonrpc: '2.0', id: frame.id, result }))
    } catch (error) {
      failure = error
      response.writeHead(500)
      response.end()
    }
  })
  await new Promise((done) => http.listen(0, '127.0.0.1', done))
  try {
    await promisify(execFile)(
      'cargo',
      [
        'test',
        '--locked',
        '--manifest-path',
        'src-tauri/Cargo.toml',
        '--lib',
        '--no-default-features',
        '--',
        '--exact',
        'mcp::client::tests::configured_http_interop_fixture',
      ],
      {
        cwd: root,
        windowsHide: true,
        timeout: 120000,
        env: {
          ...process.env,
          MCP_PROXY_NATIVE_HTTP_URL: `http://127.0.0.1:${http.address().port}/mcp`,
          MCP_PROXY_NATIVE_HTTP_TRANSPORT: 'streamable-http',
          MCP_PROXY_NATIVE_HTTP_MODE: 'header-mismatch',
        },
      },
    )
    if (failure) throw failure
    assert.equal(calls, 1)
    assert.equal(lists, 1)
    process.stdout.write('Native MCP pinned parameter headers and no-replay mismatch passed.\n')
  } finally {
    http.closeAllConnections()
    await new Promise((done, reject) => http.close((error) => (error ? reject(error) : done())))
  }
} finally {
  await server.close()
}
