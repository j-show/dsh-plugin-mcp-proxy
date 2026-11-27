import assert from 'node:assert/strict'
import { readFile, writeFile, lstat, readdir, mkdir } from 'node:fs/promises'
import { join, resolve, relative } from 'node:path'
import { createRequire } from 'node:module'
import { createHash } from 'node:crypto'
import { createServer } from 'node:net'
import { once } from 'node:events'
import { spawn } from 'node:child_process'
import { request } from 'node:https'
import { execa } from 'execa'
import { acceptanceWorkspace } from '../acceptance.mjs'
const project = resolve(import.meta.dirname, '../../..'),
  local = join(project, '.local')
const { dir, run: runAcceptance } = acceptanceWorkspace(project, 'startup')
const entry = join(import.meta.dirname, 'entry.mjs')
const originalHome = join(local, 'dev/dsh-plugin'),
  home = join(dir, 'home')
const configFile = join(project, 'scripts/dev-dsh/config.json')
const env = Object.fromEntries(
  Object.entries(process.env).filter(
    ([key]) =>
      !/^(DSH_|MCP_PROXY_|NODE_OPTIONS|NODE_PATH)|TOKEN|SECRET|PASSWORD|CREDENTIAL|API_KEY/i.test(
        key,
      ),
  ),
)
Object.assign(env, {
  STARTUP_TEST_HOME: home,
  HOME: join(dir, 'user'),
  USERPROFILE: join(dir, 'user'),
  APPDATA: join(dir, 'appdata'),
  LOCALAPPDATA: join(dir, 'localdata'),
  XDG_CONFIG_HOME: join(dir, 'config'),
  XDG_CACHE_HOME: join(dir, 'cache'),
  TEMP: join(dir, 'temp'),
  TMP: join(dir, 'temp'),
})
async function free(port) {
  const server = createServer()
  server.listen(port, '127.0.0.1')
  await once(server, 'listening')
  await new Promise((r) => server.close(r))
}
async function snapshot(path) {
  const hashes = {}
  async function visit(directory) {
    const [dependencies] = createRequire(join(directory, 'package.json')).resolve.paths(
      '@deepseek-ai/dsh',
    )
    for (const entry of await readdir(directory, { withFileTypes: true })) {
      const file = join(directory, entry.name)
      if (entry.isSymbolicLink() || file === dependencies) continue
      if (entry.isDirectory()) await visit(file)
      else
        hashes[relative(path, file)] = createHash('sha256')
          .update(await readFile(file))
          .digest('hex')
    }
  }
  try {
    await visit(path)
  } catch (error) {
    if (error.code !== 'ENOENT') throw error
  }
  return hashes
}
function preserved(before, after) {
  for (const [file, hash] of Object.entries(before))
    assert.equal(after[file], hash, 'Configuration changed: ' + file)
}
async function command(mode, label) {
  const result = await execa(process.execPath, [entry, mode], {
    cwd: project,
    env,
    extendEnv: false,
    reject: false,
    timeout: 180000,
  })
  await writeFile(join(dir, label + '.log'), result.stdout + '\n' + result.stderr)
  return result
}
async function boot(run) {
  await free(3444)
  await free(3082)
  const child = spawn(process.execPath, [entry, 'start'], {
    cwd: project,
    env,
    stdio: ['ignore', 'pipe', 'pipe', 'ipc'],
    windowsHide: true,
  })
  const done = once(child, 'exit')
  let output = '',
    exited = false
  child.stdout.on('data', (b) => (output += b))
  child.stderr.on('data', (b) => (output += b))
  done.then(() => {
    exited = true
  })
  const ca = await readFile(join(home, 'tls/ca.pem'))
  const http = (path, method = 'GET', cookie) =>
    new Promise((ok, fail) => {
      const q = request(
        {
          hostname: '127.0.0.1',
          port: 3444,
          servername: 'localhost',
          ca,
          path,
          method,
          headers: {
            host: 'localhost:3444',
            origin: 'https://localhost:3444',
            ...(cookie ? { cookie } : {}),
            ...(method === 'POST' ? { 'content-type': 'application/json' } : {}),
          },
        },
        (r) => {
          let body = ''
          r.on('data', (b) => (body += b))
          r.on('end', () => ok({ status: r.statusCode, headers: r.headers, body }))
        },
      )
      q.setTimeout(10000, () => q.destroy(Error('HTTP timeout')))
      q.on('error', fail)
      q.end(method === 'POST' ? '{}' : undefined)
    })
  try {
    let token
    const deadline = Date.now() + 60000
    while (!token && !exited && Date.now() < deadline) {
      token = /http:\/\/127\.0\.0\.1:3082\/\?token=([^\s]+)/.exec(output)?.[1]
      if (!token) await new Promise((r) => setTimeout(r, 100))
    }
    assert(token, 'DSH did not emit its bootstrap URL; inspect private log')
    const auth = await http('/?token=' + token)
    assert(auth.headers['set-cookie']?.length, 'Authentication failed')
    const cookie = auth.headers['set-cookie'].map((v) => v.split(';')[0]).join('; ')
    const status = await http('/api/mcp-proxy/status', 'POST', cookie)
    assert.equal(status.status, 200)
    assert.equal(JSON.parse(status.body).state, 'unbound')
    const begin = await http('/api/mcp-proxy/begin', 'POST', cookie)
    assert.equal(begin.status, 200)
    assert.equal(
      new URL(JSON.parse(begin.body).uri).searchParams.get('origin'),
      'https://localhost:3444',
    )
    console.log('Startup ' + run + ': verified TLS, authentication, status and begin passed')
  } finally {
    try {
      await stop(child, done)
    } finally {
      await writeFile(join(dir, 'startup-' + run + '.private.log'), output)
    }
    await free(3444)
    await free(3082)
    console.log('Startup ' + run + ': owned processes exited and ports released')
  }
}
await runAcceptance(async () => {
  console.log('Isolated startup test ' + relative(project, dir))
  await mkdir(env.TEMP, { recursive: true })
  await mkdir(env.HOME, { recursive: true })
  await free(3444)
  await free(3082)
  const original = await snapshot(originalHome)
  const originalConfig = await readFile(configFile)
  let initialized, first, second

  try {
    const missing = await command('start', 'missing')
    assert.notEqual(missing.exitCode, 0)
    assert((missing.stdout + '\n' + missing.stderr).includes('pnpm init:local dev'))
    await assert.rejects(lstat(home), { code: 'ENOENT' })
    console.log('Missing environment: manual initialization prompt confirmed; home not created')
    const init = await command('init', 'init')
    assert.equal(init.exitCode, 0, 'Manual initialization failed')
    initialized = await snapshot(home)
    await boot(1)
    first = await snapshot(home)
    preserved(initialized, first)
    await boot(2)
    second = await snapshot(home)
    preserved(first, second)
    console.log(
      'All original configuration, TLS and existing runtime files preserved across both starts',
    )
  } finally {
    assert.deepEqual(await readFile(configFile), originalConfig)
    assert.deepEqual(await snapshot(originalHome), original)
    console.log('Original configuration and development home preserved byte-for-byte')
  }

  await writeFile(
    join(dir, 'result.json'),
    JSON.stringify(
      {
        passed: true,
        missingPrompt: true,
        noAutomaticInitialization: true,
        manualInitialization: true,
        authenticatedStarts: 2,
        existingFilesPreserved: true,
        originalEnvironmentPreserved: true,
        initializedHashes: initialized,
        firstStartHashes: first,
        secondStartHashes: second,
      },
      null,
      2,
    ),
  )
})

async function stop(child, done) {
  let timer
  if (child.exitCode === null && child.signalCode === null && child.connected)
    child.send('mcp-development-stop')
  try {
    const [code] = await Promise.race([
      done,
      new Promise((_, reject) => {
        timer = setTimeout(() => reject(Error('DSH shutdown timeout')), 20000)
      }),
    ])
    assert([0, 130].includes(code), 'Unexpected DSH shutdown')
  } catch (error) {
    if (child.exitCode === null && child.signalCode === null) child.kill('SIGKILL')
    await done
    throw error
  } finally {
    clearTimeout(timer)
  }
}
