/** Loopback-only TLS termination for the browser fixture's DSH HTTP and WebSocket handlers. */
import { createServer } from 'node:https'
import { request as requestHttp } from 'node:http'
import { connect } from 'node:net'
/** Preserve Host/Origin/cookies; DSH owns all authentication and route checks. */
export function createDevelopmentProxy(pfx, upstreamPort, observe) {
  if (!Number.isInteger(upstreamPort) || upstreamPort < 1 || upstreamPort > 65535)
    throw new Error('Invalid upstream port')
  const sockets = new Set()
  const server = createServer({ pfx, maxHeaderSize: 16384 }, (incoming, outgoing) => {
    if (!incoming.url?.startsWith('/') || incoming.url.startsWith('//')) {
      outgoing.writeHead(400).end()
      return
    }
    const upstream = requestHttp(
      {
        hostname: '127.0.0.1',
        port: upstreamPort,
        path: incoming.url,
        method: incoming.method,
        headers: incoming.headers,
        timeout: 60000,
      },
      (response) => {
        const path = incoming.url.split('?')[0]
        if (
          [
            '/mcp-proxy/pair',
            '/api/mcp-proxy/ui-config',
            '/api/mcp-proxy/begin',
            '/api/mcp-proxy/finish',
            '/api/mcp-proxy/status',
          ].includes(path)
        )
          observe?.({ path, status: response.statusCode ?? 502 })
        outgoing.writeHead(response.statusCode ?? 502, response.headers)
        response.pipe(outgoing)
      },
    )
    upstream.on('timeout', () => {
      upstream.destroy(new Error('upstream timeout'))
    })
    upstream.on('error', () => {
      if (!outgoing.headersSent) outgoing.writeHead(502)
      outgoing.end('Development DSH unavailable')
    })
    incoming.on('aborted', () => {
      upstream.destroy()
    })
    outgoing.on('close', () => {
      upstream.destroy()
    })
    incoming.pipe(upstream)
  })
  server.on('connection', (socket) => {
    sockets.add(socket)
    socket.once('close', () => {
      sockets.delete(socket)
    })
  })
  server.on('upgrade', (request, downstream, head) => {
    if (!request.url?.startsWith('/') || request.url.startsWith('//')) {
      downstream.destroy()
      return
    }
    const upstream = connect(upstreamPort, '127.0.0.1')
    let first = ''
    const handshake = (bytes) => {
      first += bytes.toString('ascii').slice(0, 128)
      if (first.includes('\r\n')) {
        upstream.off('data', handshake)
        if (request.url?.split('?')[0] === '/mcp-proxy/connect')
          observe?.({
            path: '/mcp-proxy/connect',
            status: Number(/^HTTP\/1\.[01] (\d{3})/.exec(first)?.[1] ?? 0),
          })
      }
    }
    upstream.on('data', handshake)
    sockets.add(upstream)
    upstream.once('close', () => {
      sockets.delete(upstream)
      downstream.destroy()
    })
    downstream.once('close', () => {
      upstream.destroy()
    })
    upstream.on('error', () => {
      downstream.destroy()
    })
    downstream.on('error', () => {
      upstream.destroy()
    })
    upstream.once('connect', () => {
      upstream.write(`${request.method} ${request.url} HTTP/${request.httpVersion}\r\n`)
      for (let i = 0; i < request.rawHeaders.length; i += 2)
        upstream.write(`${request.rawHeaders[i]}: ${request.rawHeaders[i + 1]}\r\n`)
      upstream.write('\r\n')
      if (head.length) upstream.write(head)
      upstream.pipe(downstream).pipe(upstream)
    })
  })
  server.maxConnections = 64
  return {
    server,
    close: async () => {
      for (const socket of sockets) socket.destroy()
      if (server.listening)
        await new Promise((resolve, reject) => {
          server.close((error) => (error ? reject(error) : resolve()))
        })
    },
  }
}
