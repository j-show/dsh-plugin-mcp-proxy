import { expect, it } from 'vitest'
import { resolveConfig } from 'vite'
import { resolve } from 'node:path'
it('builds both formats without lifecycle orchestration in the Vite config', async () => {
  const config = await resolveConfig(
    {
      configFile: resolve(import.meta.dirname, '../../vite.server.config.ts'),
      configLoader: 'runner',
    },
    'build',
  )
  expect(config.plugins.map((plugin) => plugin.name)).not.toContain('complete-vite-package')
  const output = config.build.rolldownOptions.output
  expect((Array.isArray(output) ? output : [output]).map((row) => row.format)).toEqual([
    'es',
    'cjs',
  ])
})
