/** Qualified native artifact fixture. Node is only the external MCP/test server. */
import { expect, onTestFinished } from 'vitest'
import { spawn } from 'node:child_process'
import { once } from 'node:events'
import { createServer } from 'node:https'
import { mkdir, readFile, rm, writeFile } from 'node:fs/promises'
import { join, resolve } from 'node:path'
import { randomUUID } from 'node:crypto'
import { WebSocketServer } from 'ws'
import {
  acceptProxyIdentity,
  decodeFrame,
  ProxyChannel,
  type ProxyFrame,
} from '@jshow/mcp-proxy-protocol'
import { nativeControl } from '../../../scripts/runtime/control.mjs'
import { createTestDirectory } from '../../../scripts/acceptance/workspace.mjs'
import { nativeProbe } from '../../../scripts/browser/native.mjs'
import { acquireServiceSlot } from '../../runtime/product-service-slot'

const packageRoot = resolve(import.meta.dirname, '../../..')
export async function nativeProfile(acknowledge: boolean, projectEnvironment = false) {
  const executable = process.env.MCP_PROXY_DESKTOP_EXE,
    runtime = process.env.MCP_PROXY_DESKTOP_RUNTIME,
    data = process.env.MCP_PROXY_DESKTOP_DATA,
    desktopProbe = process.env.MCP_PROXY_PRODUCT_DESKTOP_PROBE
  if (!executable || !runtime || !data)
    throw new Error(
      'Native product tests require the exact executable, qualified runtime and isolated data',
    )
  if (process.platform === 'win32' && !desktopProbe)
    throw new Error('Windows product tests require the desktop probe from product acceptance')
  const root = await createTestDirectory(packageRoot, 'test-product-' + randomUUID()),
    home = join(root, 'home'),
    workspace = join(root, 'workspace'),
    settings = join(root, 'settings.json')
  if (desktopProbe) await nativeProbe(desktopProbe, 'protect-state', root)
  for (const path of [home, workspace, join(root, 'os-home')]) await mkdir(path)
  const env: NodeJS.ProcessEnv = {
    ...process.env,
    DSH_HOME: home,
    LOCALAPPDATA: data,
    HOME: join(root, 'os-home'),
    USERPROFILE: join(root, 'os-home'),
    XDG_DATA_HOME: join(root, 'os-home/data'),
    NODE_OPTIONS: undefined,
    NODE_PATH: undefined,
    NODE_EXTRA_CA_CERTS: undefined,
  }
  for (const key of Object.keys(env)) if (key.toLowerCase() === 'path') delete env[key]
  env.PATH = ''
  const control = nativeControl(resolve(executable), settings, env)
  const token = randomUUID(),
    credential = 'MCP_ACCEPTANCE_' + randomUUID().replaceAll('-', '_')
  const cert = join(packageRoot, 'tests/runtime/fixtures/native-server-cert.pem'),
    ca = join(packageRoot, 'tests/runtime/fixtures/native-ca.pem')
  const server = createServer(
    {
      cert: await readFile(cert),
      key: await readFile(join(packageRoot, 'tests/runtime/fixtures/native-server-key.pem')),
    },
    (_request, response) => {
      response.writeHead(409)
      response.end()
    },
  )
  const sockets = new WebSocketServer({ noServer: true }),
    catalog = Promise.withResolvers<Extract<ProxyFrame, { kind: 'catalog' }>>()
  void catalog.promise.catch(() => {})
  const state: {
    channel?: ProxyChannel
    proof?: Promise<unknown>
    pid?: number
    associations: number
  } = { associations: 0 }
  let started = false
  const slot = await acquireServiceSlot()
  onTestFinished(async () => {
    let clean = false
    try {
      if (state.pid !== undefined) {
        await control.stop(state.pid)
        await expect.poll(() => running(state.pid!), { timeout: 10000 }).toBe(false)
      } else if (started)
        throw new Error('Native startup cleanup identity is unverified; private fixture retained')
      await state.channel?.close()
      await state.proof
      clean = true
    } finally {
      for (const socket of sockets.clients) socket.terminate()
      await new Promise<void>((done) => sockets.close(() => done()))
      server.closeAllConnections()
      await new Promise<void>((done) => server.close(() => done()))
      if (clean) await rm(root, { recursive: true, force: true, maxRetries: 10, retryDelay: 100 })
      await slot()
    }
  })
  server.on('upgrade', (request, socket, head) => {
    if (
      request.url !== '/mcp-proxy/connect' ||
      request.headers.authorization !== `Bearer ${token}`
    ) {
      socket.destroy()
      return
    }
    sockets.handleUpgrade(request, socket, head, (peer) => sockets.emit('connection', peer))
  })
  server.listen(0, '127.0.0.1')
  await once(server, 'listening')
  const address = server.address()
  if (!address || typeof address === 'string') throw new Error('Expected private TLS fixture')
  const origin = `https://127.0.0.1:${address.port}`
  sockets.on('connection', (socket) => {
    state.proof = acceptProxyIdentity(
      socket,
      origin,
      { timeoutMs: 10000, maxFrameBytes: 1048576 },
      (identity) => {
        state.channel = new ProxyChannel(socket, {
          generation: identity.generation,
          maxFrameBytes: 1048576,
          maxInvocations: 64,
          maxPending: 4,
        })
        socket.on('message', (data) => {
          const frame = decodeFrame(data.toString(), 1048576)
          if (frame.kind === 'association') {
            state.associations++
            return
          }
          if (frame.kind !== 'catalog') return
          if (acknowledge)
            socket.send(
              JSON.stringify({ v: 1, kind: 'catalog-accepted', revision: frame.revision }),
            )
          catalog.resolve(frame)
        })
      },
    ).catch((error: unknown) => {
      catalog.reject(error)
    })
  })
  const identity = join(root, 'identity.yaml')
  if (projectEnvironment) {
    await writeFile(identity, 'version: 1\nrefs: {}\n', { mode: 0o600 })
    await writeFile(join(home, '.env'), `${credential}=wrong-home-value\n`)
    await writeFile(join(root, '.env'), `${credential}=${token}\n`)
  } else
    await writeFile(identity, `version: 1\nrefs:\n  ${credential}: ${token}\n`, { mode: 0o600 })
  const marker = join(root, 'mcp-processes.jsonl')
  await writeFile(
    settings,
    JSON.stringify({
      server: { origin, credentialRef: credential, caFile: ca },
      identityFile: identity,
      directory: workspace,
      services: [
        {
          service: 'files',
          transport: 'stdio',
          command: process.execPath,
          args: [join(packageRoot, 'tests/local/fixtures/files.mjs')],
          env: { MCP_FIXTURE_START_MARKER: marker },
        },
      ],
    }),
    { mode: 0o600 },
  )
  const command = async (...args: string[]) => {
    if (args.includes('--start')) started = true
    const child = spawn(resolve(executable), ['--config', settings, ...args], {
      cwd: root,
      env,
      stdio: ['ignore', 'pipe', 'pipe'],
      windowsHide: true,
    })
    let diagnostic = ''
    child.stdout.on('data', (bytes) => {
      diagnostic = (diagnostic + String(bytes)).slice(-4096)
    })
    child.stderr.on('data', (bytes) => {
      diagnostic = (diagnostic + String(bytes)).slice(-4096)
    })
    const [code, signal] = await once(child, 'close')
    if (code !== 0 || signal !== null)
      throw new Error(`Native maintenance command failed: ${diagnostic}`)
    if (args.includes('--start')) state.pid = (await control.status()).pid
  }
  const pids = async () =>
    (await readFile(marker, 'utf8'))
      .trim()
      .split('\n')
      .map((line) => {
        const value: unknown = JSON.parse(line)
        if (
          typeof value !== 'object' ||
          value === null ||
          !('pid' in value) ||
          typeof value.pid !== 'number'
        )
          throw new Error('Invalid MCP PID marker')
        return value.pid
      })
  return {
    root,
    home,
    workspace,
    settings,
    origin,
    executable: resolve(executable),
    runtime: resolve(runtime),
    env,
    state,
    catalog: catalog.promise,
    control,
    command,
    pids,
  }
}
export function running(pid: number): boolean {
  try {
    return process.kill(pid, 0)
  } catch (error) {
    if (error instanceof Error && 'code' in error && error.code === 'ESRCH') return false
    throw error
  }
}
