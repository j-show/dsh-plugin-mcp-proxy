/** Read-only TS settings oracle; Vite transforms this package's own TS without opening a server. */
import { createServer } from 'vite'
import { readFile, writeFile, mkdir } from 'node:fs/promises'
import { fileURLToPath } from 'node:url'

const root = fileURLToPath(new URL('../../../', import.meta.url))
const server = await createServer({
  root,
  configFile: false,
  envDir: false,
  publicDir: false,
  cacheDir: fileURLToPath(new URL('../../../.local/rust-vector-cache/', import.meta.url)),
  logLevel: 'silent',
  server: { middlewareMode: true, watch: null },
  appType: 'custom',
  optimizeDeps: { noDiscovery: true },
})
try {
  const { parseManagedMcpSettings } = await server.ssrLoadModule(
    '/tests/reference/local/managed-settings.ts',
  )
  const base = {
    version: 2,
    directory: '../workspace',
    identityFile: 'identity.yaml',
    services: [],
    servers: [],
  }
  const device = {
    id: 'dsh_1',
    origin: 'https://dsh.example.test',
    mode: 'device',
    identityRef: 'DEVICE_KEY',
    enabled: true,
  }
  const stdio = { service: 'files', transport: 'stdio', command: 'fixture-command' }
  const http = { service: 'web', transport: 'streamable-http', url: 'https://mcp.example.test/mcp' }
  const cases = [
    { ...base, servers: [{ ...device, origin: ' \thttps://dsh.example.test\r\n ' }] },
    { ...base, servers: [{ ...device, origin: '\ufeffhttps://dsh.example.test' }] },
    { ...base, services: [{ ...http, url: '\ufeffhttps://mcp.example.test/mcp' }] },
    base,
    { ...base, version: 2.0 },
    { ...base, services: [stdio, http, { ...http, service: 'legacy', transport: 'sse' }] },
    {
      ...base,
      servers: [
        device,
        {
          ...device,
          id: 'legacy',
          origin: 'https://legacy.example.test',
          mode: 'legacy',
          credentialRef: 'LEGACY_KEY',
          caFile: '../ca.pem',
          upgradePath: '/custom/path',
        },
      ],
    },
    {
      ...base,
      services: [
        { ...stdio, args: ['a', 'b'], env: { FIXTURE: 'not-a-secret' }, cwd: '', roots: [] },
      ],
    },
    { ...base, unexpected: true },
    { ...base, version: 1 },
    { ...base, directory: '' },
    { ...base, identityFile: '' },
    { ...base, services: [stdio, stdio] },
    { ...base, services: [{ ...stdio, service: 'bad/name' }] },
    { ...base, services: [{ ...stdio, cwd: null }] },
    { ...base, services: [{ ...stdio, roots: null }] },
    { ...base, services: [{ ...stdio, env: { FIXTURE: 1 } }] },
    { ...base, services: [{ ...stdio, args: [1] }] },
    { ...base, services: [{ ...stdio, command: '' }] },
    { ...base, services: [{ ...http, url: 'file:///tmp/mcp' }] },
    { ...base, services: [{ ...http, url: 'https://user:pass@mcp.example.test' }] },
    { ...base, servers: [device, device] },
    { ...base, servers: [device, { ...device, id: 'other' }] },
    {
      ...base,
      servers: [device, { ...device, id: 'other', origin: ' \thttps://dsh.example.test\r\n ' }],
    },
    { ...base, servers: [{ ...device, mode: 'both' }] },
    { ...base, servers: [{ ...device, mode: 'legacy' }] },
    { ...base, servers: [{ ...device, origin: 'https://dsh.example.test/' }] },
    { ...base, servers: [{ ...device, origin: 'https://dsh.example.test:443' }] },
    { ...base, servers: [{ ...device, identityRef: 'PATH-KEY' }] },
    { ...base, servers: [{ ...device, caFile: null }] },
    { ...base, servers: [{ ...device, upgradePath: '/' }] },
  ]
  const vectors = cases.map((value) => {
    try {
      parseManagedMcpSettings(value, root)
      return { value, accepted: true }
    } catch {
      return { value, accepted: false }
    }
  })
  const file = new URL('../../fixtures/rust-settings-v2.json', import.meta.url)
  const text = JSON.stringify(vectors, null, 2) + '\n'
  if (process.argv.includes('--write')) {
    await mkdir(new URL('../../fixtures/', import.meta.url), { recursive: true })
    await writeFile(file, text)
  } else if ((await readFile(file, 'utf8')) !== text)
    throw new Error(
      'Settings compatibility vectors changed; inspect the TS contract before updating',
    )
  process.stdout.write(`Settings reference vectors verified: ${vectors.length} admission cases\n`)
} finally {
  await server.close()
}
