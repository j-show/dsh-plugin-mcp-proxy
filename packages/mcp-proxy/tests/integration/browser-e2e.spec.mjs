import { expect, it, onTestFinished, vi } from 'vitest'
import { copyFile, mkdtemp, readFile, realpath, rm, writeFile } from 'node:fs/promises'
import { join } from 'node:path'
import { tmpdir } from 'node:os'
import { X509Certificate } from 'node:crypto'
import { generateDevelopmentTls } from '../../scripts/init/tls.mjs'
import { bindServerArtifact } from '../../scripts/browser/environment.mjs'
import { runInNewContext } from 'node:vm'
import {
  assertDesktopPreflight,
  assertStartupPreflight,
  requireColdStartupMatrix,
  requireBrowserMatrix,
  ownedCertificate,
  uniqueTarget,
  activeMcpIdentities,
  matchesWindowsUriContext,
} from '../../scripts/browser/contract.mjs'
import {
  BrowserCdp,
  prepareDshPage,
  safeBrowserDiagnostic,
  verifyPageBoots,
} from '../../scripts/browser/cdp.mjs'
import {
  compileDesktopProbe,
  nativeProbe,
  nativeActionSession,
  nativeConfirmationPoll,
  confirmNativeAction,
  confirmNativeProtocol,
} from '../../scripts/browser/native.mjs'
it('validates the native v1 URI owner and the isolated Windows app-data directory', () => {
  const home = 'D:/ci/Fixture/Client'
  const localAppData = 'D:/ci/Fixture/AppData'
  const owner = 'd12c635d2784631a5457dae1894a4599323b796878b5d2f26d62786eabf3c0e5'
  expect(matchesWindowsUriContext({ owner, localAppData }, home, localAppData)).toBe(true)
  expect(matchesWindowsUriContext({ owner, localAppData }, home + '/other', localAppData)).toBe(
    false,
  )
  expect(matchesWindowsUriContext({ owner, localAppData }, home, localAppData + '/other')).toBe(
    false,
  )
})

it('binds the archive named by the selected plugin release', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'mcp-browser-release-'))
  onTestFinished(() => rm(directory, { recursive: true, force: true }))
  const receipt = join(directory, 'release.json')
  await writeFile(receipt, JSON.stringify({ format: 1, archive: 'plugin.tgz' }))
  await writeFile(join(directory, 'plugin.tgz'), 'selected release')
  const bound = await bindServerArtifact(directory, directory, receipt)
  expect(await readFile(bound.archive, 'utf8')).toBe('selected release')
  await writeFile(receipt, JSON.stringify({ format: 1, archive: '../plugin.tgz' }))
  await expect(bindServerArtifact(directory, directory, receipt)).rejects.toThrow(
    'release metadata',
  )
})

it.skipIf(process.platform !== 'win32')(
  'builds the desktop probe without a CLR dependency',
  { timeout: 300000 },
  async () => {
    const directory = await mkdtemp(join(tmpdir(), 'mcp-uia-rust-'))
    onTestFinished(() => rm(directory, { recursive: true, force: true }))
    const bytes = await readFile(await compileDesktopProbe(directory))
    const pe = bytes.readUInt32LE(0x3c),
      optional = pe + 24
    const directories = optional + (bytes.readUInt16LE(optional) === 0x20b ? 112 : 96)
    expect(bytes.readUInt32LE(directories + 14 * 8)).toBe(0)
  },
)
it.skipIf(process.platform !== 'win32')(
  'binds native reads to process creation identity and refuses forged ownership',
  { timeout: 300000 },
  async () => {
    const directory = await mkdtemp(join(tmpdir(), 'mcp-uia-identity-'))
    onTestFinished(() => rm(directory, { recursive: true, force: true }))
    const helper = await compileDesktopProbe(directory)
    const row = await nativeProbe(helper, 'identity', String(process.pid))
    expect(row.pid).toBe(process.pid)
    expect(await realpath(row.image)).toBe(await realpath(process.execPath))
    expect(typeof row.started).toBe('string')
    expect(await nativeProbe(helper, 'alive', String(row.pid), row.started)).toBe(true)
    expect(await nativeProbe(helper, 'alive', String(row.pid), row.started + '0')).toBe(false)
    await expect(
      nativeProbe(helper, 'gui-owned', String(row.pid), row.started + '0'),
    ).rejects.toThrow('Process identity changed')
  },
)
it.skipIf(process.platform !== 'win32')(
  'roundtrips certificate ownership through CryptoAPI without changing system trust',
  { timeout: 300000 },
  async () => {
    const directory = await mkdtemp(join(tmpdir(), 'mcp-uia-certificate-'))
    onTestFinished(() => rm(directory, { recursive: true, force: true }))
    const helper = await compileDesktopProbe(directory)
    await nativeProbe(helper, 'protect-state', directory)
    await generateDevelopmentTls(directory)
    const file = join(directory, 'ca.pem')
    const expected = new X509Certificate(await readFile(file)).fingerprint.replaceAll(':', '')
    expect(await nativeProbe(helper, 'certificate-fixture', file)).toEqual({
      thumbprint: expected,
      added: true,
      duplicateRefused: true,
      removed: true,
      systemTrustChanged: false,
    })
  },
)
it('refuses existing URI owners and noninteractive desktops before touching user state', () => {
  const ready = {
    platform: 'win32',
    interactive: true,
    tray: true,
    chrome: true,
    edge: true,
    uriOccupied: false,
  }
  expect(() => assertDesktopPreflight(ready)).not.toThrow()
  expect(() => assertDesktopPreflight({ ...ready, uriOccupied: true })).toThrow('URI')
  expect(() => assertDesktopPreflight({ ...ready, interactive: false })).toThrow('interactive')
  expect(() => assertDesktopPreflight({ ...ready, tray: false })).toThrow('tray')
  expect(() => assertDesktopPreflight({ ...ready, edge: false })).toThrow('Edge')
})
it('requires a unique owned native UI target rather than clicking a guessed window', () => {
  expect(uniqueTarget([{ pid: 1, owned: true }])).toEqual({ pid: 1, owned: true })
  expect(() => uniqueTarget([{ pid: 2, owned: false }])).toThrow()
  expect(() =>
    uniqueTarget([
      { pid: 1, owned: true },
      { pid: 2, owned: true },
    ]),
  ).toThrow()
})
it('never removes a certificate unless its exact newly imported fingerprint is owned', () => {
  const thumb = 'A'.repeat(40)
  expect(ownedCertificate(thumb, { thumbprint: thumb, added: true })).toBe(true)
  expect(ownedCertificate(thumb, { thumbprint: 'B'.repeat(40), added: true })).toBe(false)
  expect(ownedCertificate(thumb, { thumbprint: thumb, added: false })).toBe(false)
})
it('requires both browsers and every real lifecycle action without silent skips', () => {
  const scenarios = [
    'pair',
    'hide',
    'trayRestore',
    'secondLaunch',
    'reconnect',
    'trayExit',
    'cleanup',
  ]
  const rows = ['chrome', 'edge'].map((browser) => ({
    browser,
    scenarios: Object.fromEntries(scenarios.map((s) => [s, true])),
    guards: {
      webDocumentRejected: true,
      documentDepth: 50,
      ancestorLimit: 32,
      trayOcclusionRefused: true,
    },
  }))
  expect(() => requireBrowserMatrix(rows)).not.toThrow()
  expect(() => requireBrowserMatrix(rows.slice(0, 1))).toThrow()
  expect(() =>
    requireBrowserMatrix([
      { ...rows[0], scenarios: { ...rows[0].scenarios, trayExit: false } },
      rows[1],
    ]),
  ).toThrow()
  expect(() => requireBrowserMatrix([{ ...rows[0], guards: undefined }, rows[1]])).toThrow(
    'safety guards',
  )
  expect(() =>
    requireBrowserMatrix([
      { ...rows[0], guards: { ...rows[0].guards, documentDepth: 32 } },
      rows[1],
    ]),
  ).toThrow('safety guards')
})
it('ignores already-exited negotiation children but refuses live unowned markers', () => {
  const owned = { pid: 2, started: 'owned' }
  expect(activeMcpIdentities([1, 2, 2], [owned], () => false)).toEqual([owned])
  expect(() => activeMcpIdentities([1, 2], [owned], (pid) => pid === 1)).toThrow('Cannot attribute')
  expect(() => activeMcpIdentities([1], [], () => false)).toThrow('No live')
})
it('uses the real notice and optional model controls once before opening settings', async () => {
  const pages = [
    { notice: true },
    { notice: true },
    { model: true },
    { model: true },
    { ready: true },
  ]
  const clicks = []
  await prepareDshPage({
    evaluate: async () => pages.shift(),
    clickText: async (pattern) => {
      clicks.push(pattern)
    },
  })
  expect(clicks).toHaveLength(2)
  expect(new RegExp(clicks[0], 'i').test('Continue')).toBe(true)
  expect(new RegExp(clicks[1], 'i').test('Configure later')).toBe(true)
})
it('waits for a document body after cold navigation instead of failing the evaluation', async () => {
  let calls = 0
  await prepareDshPage({
    evaluate: async (expression) => {
      if (calls++ === 0) return runInNewContext(expression, { document: { body: null } })
      return { ready: true }
    },
    clickText: async () => {
      throw new Error('No onboarding controls in this fixture')
    },
  })
  expect(calls).toBe(2)
})
it('handles onboarding that appears after the shell before accepting connection settings', async () => {
  const pages = [
    { settingsClosed: true },
    { notice: true },
    { notice: true },
    { model: true },
    { settingsClosed: true },
    { ready: true },
  ]
  const clicks = []
  await prepareDshPage(
    {
      evaluate: async () => pages.shift(),
      clickText: async (pattern) => {
        clicks.push(pattern)
      },
    },
    'settings',
  )
  expect(
    clicks.map((pattern) =>
      new RegExp(pattern, 'i').test('Settings')
        ? 'settings'
        : new RegExp(pattern, 'i').test('Continue')
          ? 'notice'
          : 'model',
    ),
  ).toEqual(['settings', 'notice', 'model', 'settings'])
})
it('yields settings navigation when a late onboarding overlay obscures the target', async () => {
  vi.useFakeTimers()
  onTestFinished(() => vi.useRealTimers())
  const settings = {
    getAttribute: () => 'Settings',
    getBoundingClientRect: () => ({ x: 10, y: 10, width: 50, height: 20 }),
    scrollIntoView: () => {},
    contains: () => false,
  }
  const document = {
    body: { innerText: 'Internal Testing Notice' },
    querySelectorAll: () => [settings],
    elementFromPoint: () => ({}),
  }
  const cdp = Object.create(BrowserCdp.prototype),
    sent = []
  cdp.evaluate = async (expression) => runInNewContext(expression, { document })
  cdp.send = async (...args) => {
    sent.push(args)
  }
  const result = cdp.clickText('^(Settings|设置)$', { stopForOnboarding: true }).then(
    (value) => ({ value }),
    (error) => ({ error: error.message }),
  )
  await vi.advanceTimersByTimeAsync(31000)
  expect(await result).toEqual({ value: false })
  expect(sent).toEqual([])
})
it('retries pre-input protocol refusals but never replays uncertain input or an unreported helper exit', async () => {
  let attempts = 0
  await confirmNativeProtocol(async () => {
    if (++attempts === 1)
      throw new Error(
        'Native operation confirm-protocol failed: Native desktop test: Exception: Protocol button did not acquire keyboard focus',
      )
  })
  expect(attempts).toBe(2)
  attempts = 0
  await confirmNativeAction('confirm-disconnect', async () => {
    if (++attempts === 1)
      throw new Error(
        'Native operation confirm-disconnect failed: Native desktop test: Exception: Expected one matching native control; found 0',
      )
  })
  expect(attempts).toBe(2)
  for (const operation of ['confirm-protocol', 'confirm-disconnect']) {
    for (const message of [
      `Native operation ${operation} failed: Native desktop test: Exception: Native input result uncertain; refusing retry`,
      `Native operation ${operation} failed (timeout)`,
      `Native operation ${operation} failed`,
    ]) {
      attempts = 0
      await expect(
        confirmNativeAction(operation, async () => {
          attempts++
          throw new Error(message)
        }),
      ).rejects.toThrow(message)
      expect(attempts).toBe(1)
    }
  }
})
it.skipIf(process.platform !== 'win32')(
  'reads a suspended process image before modules load and terminates the native fixture',
  { timeout: 90000 },
  async () => {
    const directory = await mkdtemp(join(tmpdir(), 'mcp-browser-image-'))
    onTestFinished(() => rm(directory, { recursive: true, force: true }))
    const helper = await compileDesktopProbe(directory)
    const fixture = join(directory, 'mcp-proxy.exe')
    await copyFile(helper, fixture)
    const value = await nativeProbe(helper, 'process-image-fixture', fixture)
    expect(value.mainModuleUnavailable).toBe(true)
    expect((await realpath(value.image)).toLowerCase()).toBe(
      (await realpath(fixture)).toLowerCase(),
    )
    expect(await nativeProbe(helper, 'alive', String(value.pid), value.started)).toBe(false)
  },
)
it('falls back to owned process cleanup without replaying uncertain tray input', async () => {
  for (const message of [
    'Native operation tray-exit failed: Native desktop test: Exception: Native input result uncertain; refusing retry',
    'Native operation tray-exit failed (timeout)',
    'Native operation tray-exit failed',
  ]) {
    const calls = []
    const session = nativeActionSession(async (operation) => {
      calls.push(operation)
      throw new Error(message)
    })
    await expect(session.action('tray-exit', '123', 'owned')).rejects.toThrow(message)
    expect(await session.cleanupTray('123', 'owned')).toBe(false)
    expect(calls).toEqual(['tray-exit'])
  }
  const calls = []
  const session = nativeActionSession(async (operation) => {
    calls.push(operation)
    if (operation === 'tray-click')
      throw new Error(
        'Native operation tray-click failed: Native desktop test: Exception: Notification pointer refused',
      )
  })
  await expect(session.action('tray-click')).rejects.toThrow('refused')
  expect(await session.cleanupTray('123', 'owned')).toBe(true)
  expect(calls).toEqual(['tray-click', 'tray-exit'])
})
it('dispatches certificate confirmation once across overlapping and later polling ticks', async () => {
  let calls = 0,
    release
  const pending = new Promise((resolve) => {
    release = resolve
  })
  const poll = nativeConfirmationPoll('confirm-ca', async () => {
    calls++
    await pending
    return true
  })
  const first = poll()
  await poll()
  expect(calls).toBe(1)
  release()
  await first
  await poll()
  expect(calls).toBe(1)
  calls = 0
  const refused = nativeConfirmationPoll('confirm-ca', async () => {
    if (++calls === 1)
      throw new Error(
        'Native operation confirm-ca failed: Native desktop test: Exception: Owned warning not found',
      )
    return true
  })
  await refused()
  await refused()
  await refused()
  expect(calls).toBe(2)
  for (const message of [
    'Native operation confirm-ca failed: Native desktop test: Exception: Native input result uncertain',
    'Native operation confirm-ca failed (timeout)',
    'Native operation confirm-ca failed',
  ]) {
    calls = 0
    const unknown = nativeConfirmationPoll('confirm-ca', async () => {
      calls++
      throw new Error(message)
    })
    await unknown()
    await unknown()
    expect(calls).toBe(1)
  }
})
it.skipIf(process.platform !== 'win32')(
  'recognizes protocol app names in sentences without accepting lookalike names',
  { timeout: 90000 },
  async () => {
    const directory = await mkdtemp(join(tmpdir(), 'mcp-browser-brand-'))
    onTestFinished(() => rm(directory, { recursive: true, force: true }))
    const helper = await compileDesktopProbe(directory),
      input = join(directory, 'messages.json')
    const cases = [
      ['Open mcp-proxy?', true],
      ['This site is trying to open mcp-proxy.', true],
      ['This site is trying to open mcp-proxy.exe.', true],
      ['“mcp-proxy”', true],
      ['打开 mcp-proxy。', true],
      ['mcp-proxy. Another sentence.', true],
      ['not-mcp-proxy', false],
      ['not.mcp-proxy', false],
      ['prefixmcp-proxy', false],
      ['mcp-proxy-evil', false],
      ['mcp-proxy_foo', false],
      ['mcp-proxy.foo', false],
      ['mcp-proxy.exe.old', false],
      ['mcp-proxy..bad', false],
    ]
    await writeFile(input, JSON.stringify(cases.map(([text]) => text)))
    expect(await nativeProbe(helper, 'protocol-brand-fixture', input)).toEqual(
      cases.map(([, expected]) => expected),
    )
  },
)
it('retains useful client errors while omitting credentials, activation tickets and URL queries', () => {
  const ticket = 'a'.repeat(43)
  const error = safeBrowserDiagnostic(
    `TypeError: locale register at https://user:pass@localhost:3443/client.js?token=${ticket}#private mcp-proxy://associate/${ticket}?v=2 user@example.com`,
  )
  expect(error).toContain('TypeError: locale register')
  for (const value of [
    ticket,
    'user:pass',
    '#private',
    '?token=',
    'user@example.com',
    'mcp-proxy://associate/',
  ])
    expect(error).not.toContain(value)
  for (const value of [
    'Authorization: Bearer short',
    'Cookie: local=value',
    'password=short',
    '-----BEGIN PRIVATE KEY-----',
  ]) {
    expect(safeBrowserDiagnostic(value)).toBe('[sensitive diagnostic omitted]')
  }
})
it('requires every fresh page boot and stops at the first activation failure without retry', async () => {
  const calls = []
  await expect(
    verifyPageBoots(4, async (index) => {
      calls.push('navigate' + index)
      if (index === 2) throw new Error('plugin activation failed')
    }),
  ).rejects.toThrow('plugin activation failed')
  expect(calls).toEqual(['navigate0', 'navigate1', 'navigate2'])
})
it('attaches only to the unique blank startup tab in a new browser profile', async () => {
  const profile = await mkdtemp(join(tmpdir(), 'mcp-cdp-target-'))
  onTestFinished(() => rm(profile, { recursive: true, force: true }))
  await writeFile(join(profile, 'DevToolsActivePort'), '9876\n/devtools/browser/fixture')
  const page = (url, id) => ({
    type: 'page',
    url,
    webSocketDebuggerUrl: 'ws://127.0.0.1:9876/devtools/page/' + id,
  })
  const tabs = [page('edge://newtab/', 'welcome'), page('about:blank', 'startup')]
  vi.stubGlobal('fetch', async () => ({ json: async () => tabs }))
  const opened = []
  vi.stubGlobal(
    'WebSocket',
    class {
      constructor(address) {
        opened.push(address)
        throw new Error('Fixture captured target')
      }
    },
  )
  onTestFinished(() => vi.unstubAllGlobals())
  await expect(BrowserCdp.page(profile)).rejects.toThrow('Fixture captured target')
  expect(opened).toEqual([tabs[1].webSocketDebuggerUrl])
  tabs.push(page('about:blank', 'second'))
  await expect(BrowserCdp.page(profile)).rejects.toThrow('Ambiguous')
  expect(opened).toHaveLength(1)
})

it('reports a browser process exit before waiting for a missing debugging file', async () => {
  await expect(
    BrowserCdp.page('unused-profile', undefined, () => {
      throw new Error('Browser exited: code=23')
    }),
  ).rejects.toThrow('Browser exited: code=23')
})
it('permits startup-only investigation with an existing URI owner but still requires real desktops and both browsers', () => {
  const ready = {
    platform: 'win32',
    interactive: true,
    tray: true,
    chrome: true,
    edge: true,
    uriOccupied: true,
  }
  expect(() => assertStartupPreflight(ready)).not.toThrow()
  expect(() => assertStartupPreflight({ ...ready, interactive: false })).toThrow('interactive')
  expect(() => assertStartupPreflight({ ...ready, edge: false })).toThrow('Edge')
})
it('refuses missing cold environments, reused process observations and incomplete cleanup', () => {
  const rows = ['chrome', 'edge'].map((browser) => ({
    browser,
    environments: Array.from({ length: 3 }, (_, index) => ({
      index,
      cleanup: true,
      boots: Array.from({ length: 3 }, (_, boot) => ({
        index: boot,
        cleanup: true,
        profile: `cold-${index}-${boot}`,
      })),
    })),
  }))
  expect(() => requireColdStartupMatrix(rows)).not.toThrow()
  expect(() => requireColdStartupMatrix(rows.slice(0, 1))).toThrow()
  expect(() =>
    requireColdStartupMatrix([
      { ...rows[0], environments: rows[0].environments.slice(1) },
      rows[1],
    ]),
  ).toThrow()
  rows[0].environments[0].boots[1].profile = 'cold-0-0'
  expect(() => requireColdStartupMatrix(rows)).toThrow()
  rows[0].environments[0].boots[1].profile = 'cold-0-1'
  rows[0].environments[0].boots[1].cleanup = false
  expect(() => requireColdStartupMatrix(rows)).toThrow()
})
