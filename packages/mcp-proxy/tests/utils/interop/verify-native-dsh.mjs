/** Existing public DSH protocol host checks native multi-origin routing over private-CA TLS. */
import { createServer } from 'node:https'
import { readFile } from 'node:fs/promises'
import { execFile } from 'node:child_process'
import { promisify } from 'node:util'
import { fileURLToPath } from 'node:url'
import { once } from 'node:events'
import { WebSocketServer } from 'ws'
import { acceptProxyIdentity, decodeFrame } from '@jshow/mcp-proxy-protocol'
const root = fileURLToPath(new URL('../../../', import.meta.url))
const cert = await readFile(
  new URL('../../runtime/fixtures/native-server-cert.pem', import.meta.url),
)
const key = await readFile(new URL('../../runtime/fixtures/native-server-key.pem', import.meta.url))
const hosts = []
const callbacks = new Map(),
  completion = []
try {
  for (const label of ['first-origin', 'second-origin']) {
    const server = createServer({ cert, key })
    const sockets = new WebSocketServer({ noServer: true })
    const host = {
      server,
      sockets,
      origin: '',
      result: false,
      association: false,
      failure: undefined,
    }
    hosts.push(host)
    server.on('upgrade', (request, stream, head) => {
      sockets.handleUpgrade(request, stream, head, (socket) => {
        void acceptProxyIdentity(
          socket,
          host.origin,
          { timeoutMs: 3000, maxFrameBytes: 1048576 },
          (peer) => {
            if (request.headers.authorization !== `Device ${peer.endpointId}`)
              throw new Error('Wrong native identity authorization')
            socket.on('message', (data, binary) => {
              try {
                if (binary) throw new Error('Binary native control frame')
                const frame = decodeFrame(data.toString(), 1048576)
                if (frame.kind === 'catalog') {
                  socket.send(
                    JSON.stringify({ v: 1, kind: 'catalog-accepted', revision: frame.revision }),
                  )
                  socket.send(
                    JSON.stringify({
                      v: 1,
                      kind: 'invoke',
                      id: 'same-remote-id',
                      generation: peer.generation,
                      revision: frame.revision,
                      service: label === 'first-origin' ? 'fixture-first' : 'fixture-second',
                      name: 'sample',
                      args: {},
                      timeoutMs: 5000,
                    }),
                  )
                } else if (frame.kind === 'callback') {
                  if (frame.parent !== 'same-remote-id' || frame.generation !== peer.generation)
                    throw new Error('Cross-origin callback owner')
                  callbacks.set(label, () =>
                    socket.send(
                      JSON.stringify({
                        v: 1,
                        kind: 'callback-result',
                        id: frame.id,
                        parent: frame.parent,
                        generation: peer.generation,
                        response: {
                          role: 'assistant',
                          model: 'fixture',
                          content: { type: 'text', text: label },
                        },
                      }),
                    ),
                  )
                  if (callbacks.size === 2) {
                    callbacks.get('second-origin')()
                    setTimeout(callbacks.get('first-origin'), 50)
                  }
                } else if (frame.kind === 'result') {
                  if (frame.result.structuredContent?.sample?.content?.text !== label)
                    throw new Error('Cross-origin result')
                  host.result = true
                  completion.push(label)
                } else if (frame.kind === 'association')
                  host.association = frame.requestId === 'a'.repeat(43)
                else if (frame.kind === 'ping') socket.send(JSON.stringify({ v: 1, kind: 'pong' }))
                else if (frame.kind === 'failure') throw new Error('Native invocation failed')
                if (host.result && host.association) socket.close()
              } catch (error) {
                host.failure = error
                socket.terminate()
              }
            })
          },
        ).catch((error) => {
          host.failure = error
          socket.terminate()
        })
      })
    })
    server.listen(0, '127.0.0.1')
    await once(server, 'listening')
    host.origin = `https://127.0.0.1:${server.address().port}`
  }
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
      'remote::channel::tests::configured_dsh_interop_fixture',
    ],
    {
      cwd: root,
      windowsHide: true,
      timeout: 120000,
      env: {
        ...process.env,
        MCP_PROXY_NATIVE_DSH_ORIGINS: JSON.stringify(hosts.map((host) => host.origin)),
      },
    },
  )
  for (const host of hosts) {
    if (host.failure) throw host.failure
    if (!host.result || !host.association) throw new Error('Incomplete native DSH exchange')
  }
  if (completion.join(',') !== 'second-origin,first-origin')
    throw new Error('Native routing reorder case was not exercised')
  process.stdout.write(
    'Native DSH TLS identity, catalog admission, association and two-origin callback isolation verified\n',
  )
} finally {
  for (const host of hosts) {
    for (const socket of host.sockets.clients) socket.terminate()
    await new Promise((resolve) => host.sockets.close(resolve))
    await new Promise((resolve) => host.server.close(resolve))
  }
}
