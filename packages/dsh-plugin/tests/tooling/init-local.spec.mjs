import { expect, it } from 'vitest'
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { environmentNames, updateDependencies } from '../../scripts/init-local/index.mjs'

it('defaults to dev then build and accepts a single explicit environment', () => {
  expect(environmentNames([])).toEqual(['dev', 'build'])
  expect(environmentNames(['dev'])).toEqual(['dev'])
  expect(environmentNames(['build'])).toEqual(['build'])
  for (const args of [['../build'], ['DEV'], ['other'], ['dev', 'build']])
    expect(() => environmentNames(args)).toThrow('Usage:')
})

it('updates required dependencies while preserving unrelated settings and stable bytes', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'init-local-'))
  try {
    const filename = join(directory, 'package.json')
    const original = {
      private: true,
      custom: { keep: 1 },
      dependencies: { dsh: 'old', extra: '1' },
    }
    await writeFile(filename, JSON.stringify(original))
    await updateDependencies(filename, { dsh: 'new' })
    const updated = await readFile(filename, 'utf8')
    expect(JSON.parse(updated)).toEqual({ ...original, dependencies: { dsh: 'new', extra: '1' } })
    await updateDependencies(filename, { dsh: 'new' })
    expect(await readFile(filename, 'utf8')).toBe(updated)
  } finally {
    await rm(directory, { recursive: true, force: true })
  }
})
