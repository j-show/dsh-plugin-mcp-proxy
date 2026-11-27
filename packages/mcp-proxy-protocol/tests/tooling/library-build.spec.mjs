import { expect, it } from 'vitest'
import { resolveConfig } from 'vite'
import { resolve } from 'node:path'
it('builds both formats without lifecycle orchestration in the Vite config', async () => {
  const config = await resolveConfig(
    { configFile: resolve(import.meta.dirname, '../../vite.config.ts'), configLoader: 'runner' },
    'build',
  )
  expect(config.plugins.map((plugin) => plugin.name)).not.toContain('complete-vite-package')
  const output = config.build.rolldownOptions.output
  expect((Array.isArray(output) ? output : [output]).map((row) => row.format)).toEqual([
    'es',
    'cjs',
  ])
})
import { readFile } from 'node:fs/promises'
it('owns preparation and keeps build steps in package scripts', async () => {
  const pkg = JSON.parse(await readFile(resolve(import.meta.dirname, '../../package.json'), 'utf8'))
  expect(pkg.scripts.clean).toBe('node scripts/clean.mjs')
  const project = JSON.parse(
    await readFile(resolve(import.meta.dirname, '../../tsconfig.json'), 'utf8'),
  )
  expect(project.compilerOptions.noEmit).toBe(true)
  expect(pkg.scripts['check:types']).toBeUndefined()
  expect(pkg.scripts.dev).toBeUndefined()
  expect(pkg.scripts.predev).toBeUndefined()
  expect(Object.keys(pkg.scripts).some((name) => name.startsWith('watch:'))).toBe(false)
  expect(pkg.scripts['build:outputs']).toBeUndefined()
  expect(pkg.scripts.build).toBe('vite build')
})
it('uses one Vite pipeline for JavaScript and declaration output', async () => {
  const config = await resolveConfig(
    { configFile: resolve(import.meta.dirname, '../../vite.config.ts'), configLoader: 'runner' },
    'build',
  )
  expect(config.plugins.some((plugin) => plugin.name.includes('dts'))).toBe(true)
  const pkg = JSON.parse(await readFile(resolve(import.meta.dirname, '../../package.json'), 'utf8'))
  expect(pkg.scripts.types).toBeUndefined()
  expect(pkg.scripts['watch:types-esm']).toBeUndefined()
})
