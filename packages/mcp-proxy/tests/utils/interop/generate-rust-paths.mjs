/** Exercise the owned TS parser against both Node path implementations, without disk writes. */
import { createServer } from 'vite'
import { readFile, writeFile } from 'node:fs/promises'
import { fileURLToPath } from 'node:url'

const root = fileURLToPath(new URL('../../../', import.meta.url))
const rows = []
for (const platform of ['posix', 'win32']) {
  const server = await createServer({
    root,
    configFile: false,
    envDir: false,
    publicDir: false,
    logLevel: 'silent',
    cacheDir: fileURLToPath(new URL('../../../.local/rust-vector-cache/', import.meta.url)),
    server: { middlewareMode: true, watch: null },
    appType: 'custom',
    optimizeDeps: { noDiscovery: true },
    plugins: [
      {
        name: 'fixture-path-platform',
        enforce: 'pre',
        transform(code, id) {
          // Vite externalizes Node builtins before resolving them through plugins.
          if (/\/tests\/reference\/local\/(?:managed-settings|config)\.ts$/.test(id))
            return code.replace("from 'node:path'", "from 'virtual:fixture-path-platform'")
        },
        resolveId(id) {
          if (id === 'virtual:fixture-path-platform') return '\0' + id
        },
        load(id) {
          if (id === '\0virtual:fixture-path-platform')
            return `import { ${platform} as path } from 'node:path'; export const resolve = path.resolve; export const isAbsolute = path.isAbsolute;`
        },
      },
    ],
  })
  try {
    const { parseManagedMcpSettings } = await server.ssrLoadModule(
      '/tests/reference/local/managed-settings.ts',
    )
    const parent = platform === 'win32' ? 'C:\\fixture\\config' : '/fixture/config'
    const paths =
      platform === 'win32'
        ? [
            '../work/./data',
            'C:\\fixture\\a\\..\\b',
            '\\root\\..\\data',
            '\\\\server\\share\\a\\..\\b',
            'C:relative',
            'c:relative',
            'C:\\',
            '\\\\server\\share',
            '//server/share/a',
            'a/../../../../..',
            './目录/../文件',
            '',
          ]
        : [
            '../work/./data',
            '/absolute/a/../b',
            '//server/a/../b',
            '../../../data',
            'a\\b',
            './',
            '/',
            'a/../../../../..',
            './目录/../文件',
            '',
          ]
    for (const path of paths) {
      const input = {
        version: 2,
        directory: '../workspace',
        identityFile: './identity.yaml',
        services: [
          {
            service: 'files',
            transport: 'stdio',
            command: 'fixture',
            cwd: path,
            roots: [path, '../root'],
          },
          { service: 'web', transport: 'sse', url: ' \thttps://mcp.example.test/mcp\r\n ' },
        ],
        servers: [
          {
            id: 'dsh',
            origin: ' \thttps://dsh.example.test\r\n ',
            mode: 'device',
            enabled: true,
            identityRef: 'FIXTURE',
            caFile: path || './ca.pem',
          },
        ],
      }
      rows.push({ platform, parent, input, expected: parseManagedMcpSettings(input, parent) })
    }
  } finally {
    await server.close()
  }
}
const file = new URL('../../fixtures/rust-settings-paths.json', import.meta.url)
const text = JSON.stringify(rows, null, 2) + '\n'
if (process.argv.includes('--write')) await writeFile(file, text)
else if ((await readFile(file, 'utf8')) !== text)
  throw new Error('Settings path compatibility vectors changed')
process.stdout.write(`Settings path reference vectors verified: ${rows.length}\n`)
