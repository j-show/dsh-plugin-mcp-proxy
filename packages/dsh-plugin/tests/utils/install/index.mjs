import assert from 'node:assert/strict'
import { readFile, writeFile, mkdir, copyFile, realpath, readdir, access } from 'node:fs/promises'
import { join, resolve, relative, isAbsolute } from 'node:path'
import { createRequire } from 'node:module'
import { createHash } from 'node:crypto'
import { execa } from 'execa'
import { load } from 'js-yaml'
import { generateDevelopmentTls } from '../../../scripts/dev-dsh/tls.mjs'
import { createDevelopmentProxy } from '../../../scripts/dev-dsh/proxy.mjs'
import { acceptanceWorkspace } from '../acceptance.mjs'
const project = resolve(import.meta.dirname, '../../..'),
  release = join(project, 'release'),
  ver = '0.1.6-alpha.2'
const { dir, run: runAcceptance } = acceptanceWorkspace(project, 'installer')
const dsh = join(dir, 'dsh'),
  home = join(dir, 'home')
const session = '@deepseek-ai/dsh-session'

const env = Object.fromEntries(
  Object.entries(process.env).filter(
    ([k]) =>
      !/^(?:DSH_|MCP_PROXY_|NODE_OPTIONS|NODE_PATH|ELECTRON_|npm_config_|NPM_CONFIG_)|TOKEN|PASSWORD|SECRET|API_KEY|CREDENTIAL/i.test(
        k,
      ),
  ),
)
Object.assign(env, {
  DSH_HOME: home,
  USERPROFILE: join(dir, 'user'),
  HOME: join(dir, 'user'),
  APPDATA: join(dir, 'appdata'),
  LOCALAPPDATA: join(dir, 'localdata'),
  TEMP: join(dir, 'temp'),
  TMP: join(dir, 'temp'),
  XDG_CONFIG_HOME: join(dir, 'config'),
  XDG_CACHE_HOME: join(dir, 'cache'),
  npm_config_userconfig: join(dir, 'public.npmrc'),
  npm_config_registry: 'https://registry.npmjs.org/',
  npm_config_prefer_offline: 'true',
})
const sha = (b) => createHash('sha256').update(b).digest('hex')
const json = async (f) => JSON.parse(await readFile(f, 'utf8'))
async function cmd(name, args, label, cwd = dsh) {
  const r = await execa(name, args, {
    cwd,
    env,
    extendEnv: false,
    windowsHide: true,
    reject: false,
    timeout: 450000,
    maxBuffer: 16000000,
  })
  await writeFile(join(dir, label + '.log'), String(r.stdout) + '\n' + String(r.stderr))
  if (r.exitCode !== 0) throw Error(label + ' failed; see private log. exit=' + r.exitCode)
  console.log(label + ' passed')
}
const workspace = join(dsh, 'pnpm-workspace.yaml'),
  winPatch = 'patches/existing-win32.patch'
async function setup() {
  for (const p of [
    dsh,
    home,
    env.HOME,
    env.APPDATA,
    env.LOCALAPPDATA,
    env.TEMP,
    join(dsh, 'patches'),
    join(dsh, 'members/test'),
  ])
    await mkdir(p, { recursive: true })
  await writeFile(env.npm_config_userconfig, 'registry=https://registry.npmjs.org/\n')
  await copyFile(join(project, 'compat/dsh-win32-process-' + ver + '.patch'), join(dsh, winPatch))
  const text = (
    await readFile(join(import.meta.dirname, 'fixtures/pnpm-workspace.yaml'), 'utf8')
  ).replace(/\r?\n/g, '\r\n')
  await writeFile(workspace, text)
  await writeFile(join(dir, 'original.yaml'), text)
  await copyFile(join(import.meta.dirname, 'fixtures/package.json'), join(dsh, 'package.json'))
  await writeFile(
    join(dsh, 'members/test/package.json'),
    JSON.stringify({ name: 'fixture-member', private: true }),
  )
  await cmd('pnpm', ['install', '--prefer-offline'], 'initial-install')
}
async function inspect(label) {
  const result = JSON.parse(
    (
      await execa(process.execPath, [join(import.meta.dirname, 'probe.mjs'), dsh], {
        cwd: dsh,
        env,
        extendEnv: false,
      })
    ).stdout,
  )
  for (const entry of [result.cli, result.sessionEntry, result.otherEntry]) {
    assert(!relative(dsh, entry).startsWith('..') && !isAbsolute(relative(dsh, entry)))
  }
  assert(result.win32Patched, 'Unrelated win32 patch is not active')
  console.log(JSON.stringify({ label, events: result.events, otherHash: result.otherHash }))
  return result
}
async function baseline() {
  const { cli } = await inspect('runtime')
  await cmd(process.execPath, [cli, '--profile', 'web', '--dump-config'], 'baseline-web-config')
}
async function install() {
  const releaseInfo = await json(join(release, 'release.json'))
  await cmd(
    process.execPath,
    [join(release, 'install.mjs'), '--dsh-root', dsh, '--profile', 'web'],
    'release-installer',
  )
  const before = await json(join(dir, 'before.json')),
    after = await inspect('after')
  assert.equal(before.otherHash, after.otherHash)
  const policy = await json(join(project, 'scripts/install/config.json'))
  assert.deepEqual(after.events, policy.sessionEvents.toSorted())
  const original = await readFile(join(dir, 'original.yaml'), 'utf8'),
    expected = load(original)
  expected.patchedDependencies[session + '@' + ver] = '.dsh-mcp-proxy/' + policy.patchFile
  assert.deepEqual(load(await readFile(workspace, 'utf8')), expected)
  const updated = await readFile(workspace, 'utf8')
  let prefix = 0
  while (prefix < original.length && original[prefix] === updated[prefix]) prefix++
  assert.equal(
    updated.slice(0, prefix) + updated.slice(prefix + updated.length - original.length),
    original,
  )
  console.log('Original YAML comments and formatting preserved byte-for-byte outside insertion.')
  assert.deepEqual(
    await readFile(join(dsh, winPatch)),
    await readFile(join(project, 'compat/dsh-win32-process-' + ver + '.patch')),
  )
  const backups = (await readdir(join(dsh, '.dsh-mcp-proxy'))).filter((x) => x.endsWith('.bak'))
  assert.equal(backups.length, 1)
  assert.equal(await readFile(join(dsh, '.dsh-mcp-proxy', backups[0]), 'utf8'), original)
  assert.deepEqual(
    await readFile(join(dsh, '.dsh-mcp-proxy', policy.patchFile)),
    await readFile(join(release, policy.patchFile)),
  )
  const manifest = join(home, 'profiles/web/package.json'),
    profile = await json(manifest),
    plugin = '@jshow/dsh-plugin-mcp-proxy'
  assert(profile.dependencies[plugin])
  assert(profile.dsh.profile.bundles.includes(plugin))
  const req = createRequire(manifest),
    entry = await realpath(req.resolve(plugin))
  assert(!relative(dir, entry).startsWith('..') && !isAbsolute(relative(dir, entry)))
  await writeFile(
    join(dir, 'verified.json'),
    JSON.stringify(
      {
        version: ver,
        sessionEvents: after.events,
        configPreserved: true,
        exactBackup: true,
        unrelatedPatchedFileSha256: after.otherHash,
        archiveSha256: sha(await readFile(join(release, releaseInfo.archive))),
        installerSha256: sha(await readFile(join(release, 'install.mjs'))),
        profile: 'web',
        plugin,
        entry: relative(dir, entry),
      },
      null,
      2,
    ),
  )
  console.log('Workspace, backup, unrelated active patch and installed profile verified.')
}
async function waitForExit(child, exit) {
  let timer
  try {
    const [exitCode] = await Promise.race([
      exit,
      new Promise((_, reject) => {
        timer = setTimeout(() => reject(Error('DSH shutdown timeout')), 20000)
      }),
    ])
    // The CLI exits with 128 + SIGINT after its requested graceful shutdown.
    assert([0, 130].includes(exitCode), 'DSH failed during shutdown')
  } catch (error) {
    if (child.exitCode === null && child.signalCode === null) child.kill('SIGKILL')
    await exit
    throw error
  } finally {
    clearTimeout(timer)
  }
}
async function boot(phase) {
  const { spawn } = await import('node:child_process'),
    { once } = await import('node:events'),
    { createServer } = await import('node:net'),
    https = await import('node:https'),
    { pathToFileURL } = await import('node:url')
  const { cli } = await inspect('runtime')
  const tls = join(dir, 'tls-' + phase)
  await mkdir(tls, { recursive: true })
  await generateDevelopmentTls(tls)
  const ca = await readFile(join(tls, 'ca.pem'))
  const reserve = createServer()
  reserve.listen(0, '127.0.0.1')
  await once(reserve, 'listening')
  const backend = reserve.address().port
  await new Promise((r) => reserve.close(r))
  const proxy = createDevelopmentProxy(await readFile(join(tls, 'server.pfx')), backend)
  const priorRegistry = await json(join(home, 'profiles/web/mcp-proxy-devices.json')).catch((e) => {
    if (e.code === 'ENOENT') return null
    throw e
  })
  proxy.server.listen(priorRegistry ? Number(new URL(priorRegistry.origin).port) : 0, '127.0.0.1')
  await once(proxy.server, 'listening')
  const port = proxy.server.address().port,
    origin = 'https://localhost:' + port
  const child = spawn(
    process.execPath,
    [
      '--import',
      pathToFileURL(join(import.meta.dirname, 'signals.mjs')).href,
      cli,
      '--profile',
      'web',
      '--host',
      '127.0.0.1',
      '--port',
      String(backend),
      '--no-open',
      '--trusted-host',
      'localhost:' + port,
    ],
    {
      cwd: dsh,
      env: { ...env, MCP_PROXY_ORIGIN: origin },
      stdio: ['ignore', 'pipe', 'pipe', 'ipc'],
      windowsHide: true,
    },
  )
  const exit = once(child, 'exit')
  let output = ''
  child.stdout.on('data', (b) => {
    output += b
  })
  child.stderr.on('data', (b) => {
    output += b
  })
  const request = (path, method = 'GET', cookie) =>
    new Promise((ok, fail) => {
      const q = https.request(
        {
          hostname: '127.0.0.1',
          port,
          servername: 'localhost',
          ca,
          path,
          method,
          headers: {
            host: 'localhost:' + port,
            origin,
            ...(cookie ? { cookie } : {}),
            ...(method === 'POST' ? { 'content-type': 'application/json' } : {}),
          },
        },
        (r) => {
          let body = ''
          r.on('data', (b) => {
            body += b
          })
          r.on('end', () => ok({ status: r.statusCode, headers: r.headers, body }))
        },
      )
      q.setTimeout(10000, () => q.destroy(Error('HTTP timeout')))
      q.on('error', fail)
      q.end(method === 'POST' ? '{}' : undefined)
    })
  try {
    const until = Date.now() + 90000
    let token
    while (!token && Date.now() < until) {
      if (child.exitCode !== null || child.signalCode !== null) break
      token = /http:\/\/127\.0\.0\.1:\d+\/\?token=([^\s]+)/.exec(output)?.[1]
      if (!token) await new Promise((r) => setTimeout(r, 100))
    }
    assert(token, 'real DSH did not emit bootstrap URL')
    const auth = await request('/?token=' + token)
    assert(auth.headers['set-cookie']?.length, 'DSH did not issue authentication cookie')
    const cookie = auth.headers['set-cookie'].map((v) => v.split(';')[0]).join('; ')
    const status = await request('/api/mcp-proxy/status', 'POST', cookie)
    assert.equal(status.status, 200)
    assert.equal(JSON.parse(status.body).state, 'unbound')
    const begin = await request('/api/mcp-proxy/begin', 'POST', cookie)
    assert.equal(begin.status, 200)
    const uri = new URL(JSON.parse(begin.body).uri)
    assert.equal(uri.protocol, 'mcp-proxy:')
    assert.equal(uri.searchParams.get('origin'), origin)
    const report = await json(join(dir, 'verified.json'))
    report.liveWeb = {
      status: 'unbound',
      beginStatus: 200,
      activationOriginMatches: true,
      verifiedTLS: true,
    }
    await writeFile(join(dir, 'verified.json'), JSON.stringify(report, null, 2))
    console.log(
      'Real DSH Web: verified-TLS authenticated status and begin passed; ticket not dispatched.',
    )
  } finally {
    if (child.exitCode === null && child.signalCode === null && child.connected)
      child.send('mcp-development-stop')
    try {
      await waitForExit(child, exit)
    } finally {
      await proxy.close()
      await writeFile(join(dir, 'private-server.log'), output)
    }
    console.log('Owned DSH process exited; TLS proxy closed.')
  }
}

async function repeat() {
  const files = [
    'dsh/pnpm-workspace.yaml',
    'dsh/package.json',
    'dsh/pnpm-lock.yaml',
    ...[
      'package.json',
      'pnpm-lock.yaml',
      'pnpm-workspace.yaml',
      'cordis.yml',
      'cordis.patch.yml',
      'mcp-proxy-devices.json',
    ].map((x) => 'home/profiles/web/' + x),
  ]
  for (const sub of ['dsh/.dsh-mcp-proxy', 'dsh/patches'])
    for (const name of await readdir(join(dir, sub))) files.push(sub + '/' + name)
  const snapshot = async () =>
    Object.fromEntries(
      await Promise.all(files.map(async (f) => [f, sha(await readFile(join(dir, f)))])),
    )
  const before = await snapshot(),
    backups = await readdir(join(dsh, '.dsh-mcp-proxy'))
  for (let run = 1; run <= 2; run++) {
    await cmd(
      process.execPath,
      [join(release, 'install.mjs'), '--dsh-root', dsh, '--profile', 'web'],
      'repeat-' + run,
    )
    const after = await snapshot()
    for (const f of files)
      assert.equal(after[f], before[f], 'Changed on repeated installation: ' + f)
    assert.deepEqual(await readdir(join(dsh, '.dsh-mcp-proxy')), backups)
    const profile = await json(join(home, 'profiles/web/package.json'))
    assert.equal(
      profile.dsh.profile.bundles.filter((x) => x === '@jshow/dsh-plugin-mcp-proxy').length,
      1,
    )
    console.log(
      'Repeat ' +
        run +
        ': all configuration and patch hashes unchanged; one plugin bundle; no new backups.',
    )
  }
  await writeFile(
    join(dir, 'repeat-verified.json'),
    JSON.stringify(
      {
        runs: 2,
        unchangedFiles: before,
        backupNames: backups,
        installerSha256: sha(await readFile(join(release, 'install.mjs'))),
      },
      null,
      2,
    ),
  )
}

async function profileBaseline() {
  const file = join(home, 'profiles/web/cordis.patch.yml')
  await writeFile(
    file,
    (await readFile(file, 'utf8')) + '\n# preserve my existing profile overrides\n',
  )
  const files = ['cordis.yml', 'cordis.patch.yml', 'pnpm-workspace.yaml']
  const hashes = Object.fromEntries(
    await Promise.all(
      files.map(async (f) => [f, sha(await readFile(join(home, 'profiles/web', f)))]),
    ),
  )
  await writeFile(
    join(dir, 'profile-before.json'),
    JSON.stringify({ hashes, manifest: await json(join(home, 'profiles/web/package.json')) }),
  )
}
async function profileVerify() {
  const before = await json(join(dir, 'profile-before.json'))
  for (const [f, hash] of Object.entries(before.hashes))
    assert.equal(
      sha(await readFile(join(home, 'profiles/web', f))),
      hash,
      'Existing profile configuration changed: ' + f,
    )
  const after = await json(join(home, 'profiles/web/package.json'))
  const plugin = '@jshow/dsh-plugin-mcp-proxy'
  delete after.dependencies[plugin]
  after.dsh.profile.bundles = after.dsh.profile.bundles.filter((x) => x !== plugin)
  assert.deepEqual(after, before.manifest)
  console.log(
    'Existing profile configuration preserved exactly; manifest only adds the requested plugin.',
  )
}

await runAcceptance(async () => {
  console.log('Isolated DSH test ' + relative(project, dir))
  await access(join(release, 'install.mjs'))
  await setup()
  const before = await inspect('before')
  assert.deepEqual(before.events, [])
  await writeFile(join(dir, 'before.json'), JSON.stringify(before))
  await baseline()
  await profileBaseline()
  await install()
  await profileVerify()
  await boot('first')
  await repeat()
  await profileVerify()
  await boot('repeat')
  await writeFile(
    join(dir, 'result.json'),
    JSON.stringify(
      {
        passed: true,
        firstInstall: true,
        repeatRuns: 2,
        yamlBytesPreserved: true,
        profilePreserved: true,
        unrelatedPatchEffective: true,
        authenticatedWeb: true,
        ...(await json(join(dir, 'verified.json'))),
      },
      null,
      2,
    ),
  )
  console.log('PASS ' + relative(project, join(dir, 'result.json')))
})
