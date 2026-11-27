/** Exercise native supervisor/service roles with an empty runtime PATH and isolated data. */
import assert from 'node:assert/strict'
import { spawn, execFile } from 'node:child_process'
import { once } from 'node:events'
import { copyFile, mkdir, readFile, rm, writeFile } from 'node:fs/promises'
import { join, relative, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { promisify } from 'node:util'
import { createServer } from 'node:https'
import { WebSocketServer } from 'ws'
import {
  acceptProxyIdentity,
  decodeFrame,
  pairingChallenge,
  verifyRegistration,
} from '@jshow/mcp-proxy-protocol'
import { nativeControl } from '../../../scripts/runtime/control.mjs'
import { nativeSourceDigest } from '../../../scripts/build/native-source.mjs'
import {
  assertProductServiceIdle,
  withProductRunLock,
} from '../../../scripts/acceptance/service.mjs'
import { prepareReports, withAcceptanceWorkspace } from '../../../scripts/acceptance/workspace.mjs'

const root = fileURLToPath(new URL('../../../', import.meta.url))
async function verifyNativeHost(directory) {
  await promisify(execFile)(
    'cargo',
    [
      'build',
      '--locked',
      '--manifest-path',
      join(root, 'src-tauri/Cargo.toml'),
      '--bin',
      'mcp-proxy',
    ],
    { timeout: 300000, windowsHide: true, maxBuffer: 4194304 },
  )
  const executable = join(
    root,
    'src-tauri/target/debug',
    process.platform === 'win32' ? 'mcp-proxy.exe' : 'mcp-proxy',
  )
  const resources = join(directory, 'resources'),
    documents = join(directory, 'documents'),
    local = join(directory, 'appdata')
  for (const path of [resources, documents, local]) await mkdir(path)
  const settings = join(directory, 'settings.json')
  // Standalone helper built without the desktop's source identity, as after an incremental rebuild.
  const helper = join(directory, 'mcp-proxy-uri.exe')
  if (process.platform === 'win32') {
    await promisify(execFile)(
      'cargo',
      ['build', '--locked', '--no-default-features', '--bin', 'mcp-proxy-uri'],
      {
        cwd: join(root, 'src-tauri'),
        windowsHide: true,
        timeout: 300000,
        env: { ...process.env, MCP_PROXY_NATIVE_CODE_SHA256: '0'.repeat(64) },
      },
    )
    await copyFile(join(root, 'src-tauri/target/debug/mcp-proxy-uri.exe'), helper)
  }
  const certificate = await readFile(
    new URL('../../runtime/fixtures/native-server-cert.pem', import.meta.url),
  )
  const key = await readFile(
    new URL('../../runtime/fixtures/native-server-key.pem', import.meta.url),
  )
  const ca = await readFile(
    new URL('../../runtime/fixtures/native-ca.pem', import.meta.url),
    'utf8',
  )
  const ticket = 'a'.repeat(43)
  let origin,
    endpoint,
    pairings = 0,
    associations = 0,
    fixtureFailure
  const fixture = createServer({ cert: certificate, key }, async (request, response) => {
    try {
      assert.equal(request.method, 'POST')
      assert.equal(request.url, '/mcp-proxy/pair')
      assert.equal(request.headers.authorization, undefined)
      assert.equal(request.headers.cookie, undefined)
      const chunks = []
      for await (const chunk of request) chunks.push(chunk)
      const body = JSON.parse(Buffer.concat(chunks).toString())
      assert.equal(body.requestId, ticket)
      endpoint = verifyRegistration(body.registration, pairingChallenge(origin, ticket))
      pairings++
      response.writeHead(200, { 'Content-Type': 'application/json' })
      response.end(JSON.stringify({ endpointId: endpoint, upgradePath: '/mcp-proxy/connect' }))
    } catch (error) {
      fixtureFailure = error
      response.writeHead(500)
      response.end()
    }
  })
  const sockets = new WebSocketServer({ noServer: true })
  fixture.on('upgrade', (request, stream, head) => {
    sockets.handleUpgrade(request, stream, head, (socket) => {
      void acceptProxyIdentity(
        socket,
        origin,
        { timeoutMs: 3000, maxFrameBytes: 1048576 },
        (peer) => {
          try {
            assert.equal(peer.endpointId, endpoint)
            assert.equal(request.headers.authorization, `Device ${endpoint}`)
          } catch (error) {
            fixtureFailure = error
            socket.terminate()
            return
          }
          socket.on('message', (bytes) => {
            try {
              const frame = decodeFrame(bytes.toString(), 1048576)
              if (frame.kind === 'catalog')
                socket.send(
                  JSON.stringify({ v: 1, kind: 'catalog-accepted', revision: frame.revision }),
                )
              else if (frame.kind === 'association') {
                assert.equal(frame.requestId, ticket)
                associations++
              } else if (frame.kind === 'ping') socket.send(JSON.stringify({ v: 1, kind: 'pong' }))
              else throw new Error('Unexpected native service fixture frame')
            } catch (error) {
              fixtureFailure = error
              socket.terminate()
            }
          })
        },
      ).catch((error) => {
        fixtureFailure = error
        socket.terminate()
      })
    })
  })
  fixture.listen(0, '127.0.0.1')
  await once(fixture, 'listening')
  origin = `https://127.0.0.1:${fixture.address().port}`
  await writeFile(
    join(resources, 'connection-presets.json'),
    JSON.stringify([{ origin, certificate: ca }]),
  )
  const env = {
    ...process.env,
    LOCALAPPDATA: local,
    HOME: directory,
    USERPROFILE: directory,
    XDG_DATA_HOME: local,
  }
  for (const name of Object.keys(env))
    if (
      name.toLowerCase() === 'path' ||
      name.startsWith('MCP_PROXY_') ||
      name.startsWith('DSH_') ||
      name.startsWith('NODE_')
    )
      delete env[name]
  env.PATH = ''
  const child = spawn(executable, ['--desktop-host'], {
    cwd: directory,
    env,
    windowsHide: true,
    stdio: ['pipe', 'pipe', 'pipe'],
  })
  const exited = once(child, 'close')
  const pending = new Map()
  let sequence = 0,
    buffer = '',
    owner,
    stderr = ''
  child.stderr.on('data', (bytes) => {
    stderr = (stderr + bytes.toString()).slice(-8192)
  })
  child.stdout.on('data', (bytes) => {
    buffer += bytes.toString()
    if (buffer.length > 2097152) throw new Error('Unbounded native host frame')
    for (;;) {
      const end = buffer.indexOf('\n')
      if (end < 0) break
      const value = JSON.parse(buffer.slice(0, end))
      buffer = buffer.slice(end + 1)
      if (value.event === 'owner') owner = value.payload
      if (value.id) {
        const reply = pending.get(value.id)
        pending.delete(value.id)
        reply?.(value)
      }
    }
  })
  async function request(command, payload) {
    const id = ++sequence
    let timer
    try {
      return await Promise.race([
        new Promise((done) => {
          pending.set(id, done)
          child.stdin.write(JSON.stringify({ id, command, payload }) + '\n')
        }),
        new Promise((_, reject) => {
          timer = setTimeout(
            () => reject(new Error(`Native ${command} deadline; ${stderr}`)),
            75000,
          )
        }),
        exited.then(() => {
          throw new Error(`Native host exited before ${command}; ${stderr}`)
        }),
      ])
    } finally {
      clearTimeout(timer)
      pending.delete(id)
    }
  }
  try {
    const launch = {
      resources,
      executable,
      cwd: directory,
      documents,
      args: ['--config', settings],
      locale: 'en',
      registerProtocol: false,
    }
    const admin = (args) =>
      promisify(execFile)(
        executable,
        ['--admin', JSON.stringify({ ...launch, args: ['--config', settings, ...args] })],
        { cwd: directory, env, timeout: 75000, windowsHide: true },
      )
    assert.match((await admin(['--help'])).stdout, /mcp-proxy/u)
    await assert.rejects(admin(['--start', '--stop']))
    // Starting a background service must close the caller's pipes before it stops.
    await admin(['--start'])
    const start = await request('start', launch)
    assert.equal(start.ok, true)
    assert.equal(start.result.bootstrap, 'ready')
    assert.equal(start.result.menu.show, 'Show configuration')
    assert.equal(start.result.snapshot.version, 2)
    assert.deepEqual(start.result.snapshot.services, [])
    assert.equal(start.result.snapshot.servers[0].state, 'disconnected')
    assert.equal(owner.pid, start.result.snapshot.pid)
    assert.equal(resolve(owner.image).toLowerCase(), resolve(executable).toLowerCase())
    assert.match(owner.created, /\S/u)
    const control = nativeControl(executable, settings, env)
    assert.equal((await control.status()).pid, owner.pid)
    assert.equal((await control.manage({ kind: 'snapshot' })).snapshot.pid, owner.pid)
    await assert.rejects(
      promisify(execFile)(
        executable,
        [
          '--control',
          JSON.stringify({
            kind: 'status',
            settingsFile: settings,
            expected: { pid: owner.pid, image: owner.image, created: 'incorrect-creation' },
          }),
        ],
        { env, timeout: 10000, windowsHide: true },
      ),
    )
    assert.equal((await request('manage', { kind: 'snapshot' })).result.ok, true)
    assert.equal((await request('manage', { kind: 'activate', uri: 'invalid' })).ok, false)
    const uri = `mcp-proxy://associate/${ticket}?v=2&origin=${encodeURIComponent(origin)}`
    if (process.platform === 'win32') {
      const receipt = {
        version: 1,
        node: executable,
        home: directory,
        desktop: true,
        associateArgs: `--config "${settings}"`,
        installTimeoutMs: 10000,
      }
      const invoke = () =>
        promisify(execFile)(helper, [uri], {
          cwd: directory,
          env,
          windowsHide: true,
          timeout: 15000,
        })
      await writeFile(
        join(directory, 'launcher.json'),
        JSON.stringify({ ...receipt, desktopBuild: '1'.repeat(64) }),
      )
      await assert.rejects(invoke(), { code: 4 })
      assert.equal(pairings, 0)
      await writeFile(
        join(directory, 'launcher.json'),
        JSON.stringify({ ...receipt, desktopBuild: await nativeSourceDigest(root) }),
      )
      await invoke()
    }
    assert.equal((await request('activate', uri)).ok, true)
    assert.equal((await request('activate', uri)).ok, true)
    const paired = (await request('manage', { kind: 'snapshot' })).result.snapshot
    assert.equal(paired.servers[0].state, 'connected')
    assert.equal(pairings, 1)
    assert.equal(
      (await request('manage', { kind: 'disconnect', id: paired.servers[0].id })).result.ok,
      true,
    )
    assert.equal(
      (await request('manage', { kind: 'snapshot' })).result.snapshot.servers[0].state,
      'disconnected',
    )
    if (fixtureFailure) throw fixtureFailure
    assert.equal(associations, 1)
    const stored = JSON.parse(await readFile(settings, 'utf8'))
    assert.equal(stored.version, 2)
    assert.equal(stored.servers[0].enabled, false)
    // Start adopts this exact service; stop waits for that original process to exit.
    await admin(['--start'])
    assert.equal((await request('manage', { kind: 'snapshot' })).result.snapshot.pid, owner.pid)
    await admin(['--stop'])
    assert.equal((await request('shutdown', null)).ok, true)
    assert.equal((await exited)[0], 0)
    // A second recovery must establish the original process is gone, without a PID-only signal.
    await promisify(execFile)(executable, ['--recover-shutdown', JSON.stringify(owner)], {
      cwd: directory,
      env,
      timeout: 45000,
      windowsHide: true,
    })
    return {
      runtime: 'rust',
      runtimePath: '',
      supervisor: relative(root, executable),
      service: relative(root, owner.image),
      settingsVersion: stored.version,
      shutdown: 'joined',
      recovery: 'idempotent',
      administrative: 'native-help-start-stop',
      remote: 'verified-pairing-catalog-association-dedup-disconnect',
    }
  } finally {
    child.stdin.end()
    if (child.exitCode === null) {
      if (owner)
        await promisify(execFile)(executable, ['--recover-shutdown', JSON.stringify(owner)], {
          cwd: directory,
          env,
          timeout: 45000,
          windowsHide: true,
        })
      await Promise.race([
        exited,
        new Promise((_, reject) =>
          setTimeout(() => reject(new Error('Native host cleanup deadline')), 45000).unref(),
        ),
      ])
    }
    for (const socket of sockets.clients) socket.terminate()
    await new Promise((done) => sockets.close(done))
    fixture.closeAllConnections()
    await new Promise((done) => fixture.close(done))
  }
}

await withProductRunLock(async () => {
  const report = join(await prepareReports(root), 'native-host.json')
  await rm(report, { force: true })
  await assertProductServiceIdle()
  const result = await withAcceptanceWorkspace(root, 'native-host', verifyNativeHost, {
    keepOnError: true,
  })
  await writeFile(report, JSON.stringify(result, null, 2) + '\n')
  process.stdout.write(
    'Native service pairing/WSS, management, administration and joined recovery passed with an empty runtime PATH.\n',
  )
})
