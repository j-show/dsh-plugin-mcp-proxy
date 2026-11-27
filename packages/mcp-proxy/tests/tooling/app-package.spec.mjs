import { expect, it } from 'vitest'
import { readFile } from 'node:fs/promises'
import { resolve } from 'node:path'
import { resolveConfig, loadConfigFromFile } from 'vite'
it('owns native Tauri commands and a Vite frontend with package-local tests', async () => {
  const root = resolve(import.meta.dirname, '../..'),
    pkg = JSON.parse(await readFile(resolve(root, 'package.json'), 'utf8'))
  expect(pkg.scripts.dev).toBe('tauri dev --config .local/dev/package-dev.json')
  expect(pkg.scripts.build).toBe('node scripts/build/index.mjs host')
  expect(pkg.scripts.test).toBe('pnpm test:ui && pnpm test:rust')
  expect(pkg.scripts['test:ui']).toMatch(/^vitest run(?:\s|$)/)
  expect(pkg.scripts['dev:ui']).toBe('vite')
  expect(Object.keys(pkg.scripts).filter((name) => name.startsWith('dev:'))).toEqual(['dev:ui'])
  expect(pkg.scripts['build:ui']).toBe('vite build --configLoader runner')
  expect(pkg.scripts['init:local']).toBe('node scripts/init/local.mjs')
  expect(pkg.scripts.init).toBeUndefined()
  expect(pkg.scripts['init:dev']).toBeUndefined()
  expect(pkg.scripts.prepare).toBeUndefined()
  expect(pkg.scripts['init:gen']).toBeUndefined()
  expect(pkg.scripts.clean).toBe('node scripts/clean.mjs')
  expect(pkg.scripts.check).toBeUndefined()
  const config = await resolveConfig(
    { configFile: resolve(root, 'vite.config.ts'), configLoader: 'runner' },
    'build',
  )
  expect(config.root).toBe(resolve(root, 'src/client').replaceAll('\\', '/'))
  expect(config.build.outDir).toBe(resolve(root, 'dist'))
  expect(config.server.host).toBe('127.0.0.1')
  expect(config.server.strictPort).toBe(true)
  const test = await loadConfigFromFile(
    { command: 'serve', mode: 'test' },
    resolve(root, 'vitest.config.ts'),
    undefined,
    undefined,
    undefined,
    'runner',
  )
  expect(test?.config.root).toBe(root)
  const tauri = JSON.parse(await readFile(resolve(root, 'src-tauri/tauri.conf.json'), 'utf8'))
  expect(tauri.version).toBe('../package.json')
  expect(tauri.bundle.useLocalToolsDir).toBe(true)
  expect(tauri.build.frontendDist).toBe('../dist')
  expect(tauri.build.beforeDevCommand).toBe('pnpm run dev:ui')
  expect(tauri.build.beforeBuildCommand).toBe('pnpm run build:ui')
})
