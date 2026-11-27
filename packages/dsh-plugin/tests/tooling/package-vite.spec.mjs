import { expect, it } from 'vitest'
import { readFile } from 'node:fs/promises'
import { resolve } from 'node:path'
import { resolveConfig, loadConfigFromFile } from 'vite'
it('dsh-plugin owns its Vite config and package commands', async () => {
  const root = resolve(import.meta.dirname, '../..'),
    pkg = JSON.parse(await readFile(resolve(root, 'package.json'), 'utf8'))
  expect(pkg.scripts.test).toMatch(/^vitest run(?:\s|$)/)
  const testing = await loadConfigFromFile(
    { command: 'serve', mode: 'test' },
    resolve(root, 'vitest.config.ts'),
    undefined,
    undefined,
    undefined,
    'runner',
  )
  expect(testing?.config.root).toBe(root)
  expect(testing?.config?.test?.include).toEqual([
    'tests/**/*.spec.ts',
    'tests/**/*.spec.tsx',
    'tests/**/*.spec.mjs',
  ])
  const config = await resolveConfig(
    {
      configFile: resolve(root, 'vite.server.config.ts'),
      configLoader: 'runner',
      mode: 'production',
    },
    'build',
  )
  expect(config.root).toBe(root.replaceAll('\\', '/'))
  expect(config.build.outDir).toBe('dist')
  expect(config.build.target).toBe('esnext')
  expect(config.build.lib && Object.keys(config.build.lib.entry)).toEqual(['index'])
  for (const mode of ['production', 'development']) {
    const loaded = await resolveConfig(
      { configFile: resolve(root, 'vite.server.config.ts'), configLoader: 'runner', mode },
      'build',
    )
    const output = loaded.build.rolldownOptions.output
    expect((Array.isArray(output) ? output : [output]).map((row) => row.format)).toEqual([
      'es',
      'cjs',
    ])
  }
})
it('loads the separate plugin client configuration', async () => {
  const root = resolve(import.meta.dirname, '../..')
  const config = await resolveConfig(
    {
      configFile: resolve(root, 'vite.client.config.ts'),
      configLoader: 'runner',
      mode: 'development',
    },
    'build',
  )
  expect(config.build.lib && Object.keys(config.build.lib.entry)).toEqual(['client'])
  expect(config.build.sourcemap).toBe(true)
  expect(config.build.target).toBe('esnext')
  expect(config.plugins.map((plugin) => plugin.name)).toContain('dsh-browser-adapter')
})
