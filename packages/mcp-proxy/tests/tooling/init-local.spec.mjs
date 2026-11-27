import { createTestDirectory } from '../../scripts/acceptance/workspace.mjs'
import { beforeEach, expect, it, vi } from 'vitest'
import { mkdir, readFile, readdir, rm, writeFile } from 'node:fs/promises'
import { join, resolve } from 'node:path'
import { prepareBuildDirectory } from '../../scripts/init/directory.mjs'
import { withTargetStage } from '../../scripts/build/stage.mjs'
import { execa } from 'execa'
import { main } from '../../scripts/init/local.mjs'
import {
  initializeDevelopment,
  initializeDevelopmentProfiles,
} from '../../scripts/init/profile.mjs'
import { generateLocalResources } from '../../scripts/init/resources.mjs'

vi.mock('execa', async (importOriginal) => ({ ...(await importOriginal()), execa: vi.fn() }))
vi.mock('../../scripts/init/profile.mjs', async (importOriginal) => ({
  ...(await importOriginal()),
  initializeDevelopment: vi.fn(),
  initializeDevelopmentProfiles: vi.fn(),
}))
vi.mock('../../scripts/init/resources.mjs', () => ({ generateLocalResources: vi.fn() }))

beforeEach(() => vi.clearAllMocks())

it.each([{ args: [] }, { args: ['dev'] }])(
  'initializes only development with $args',
  async ({ args }) => {
    await main(args)
    expect(execa).toHaveBeenCalledTimes(1)
    expect(initializeDevelopment).toHaveBeenCalledTimes(1)
    expect(initializeDevelopmentProfiles).toHaveBeenCalledTimes(1)
    expect(generateLocalResources).toHaveBeenCalledExactlyOnceWith(
      resolve(import.meta.dirname, '../..'),
    )
  },
)

it('rejects build or invalid arguments before installing or initializing', async () => {
  for (const args of [['build'], ['../dev'], ['other'], ['dev', 'build']])
    await expect(main(args)).rejects.toThrow('pnpm init:local')
  expect(execa).not.toHaveBeenCalled()
  expect(initializeDevelopment).not.toHaveBeenCalled()
  expect(generateLocalResources).not.toHaveBeenCalled()
})

it('propagates development resource preparation failures', async () => {
  const failure = new Error('dev resource preparation failed')
  vi.mocked(generateLocalResources).mockRejectedValueOnce(failure)
  await expect(main([])).rejects.toBe(failure)
  expect(generateLocalResources).toHaveBeenCalledTimes(1)
})

it('preserves owned build state and refuses an unowned directory', async () => {
  const root = await createTestDirectory(
    resolve(import.meta.dirname, '../..'),
    'test-init-local-test',
  )
  try {
    const directory = await prepareBuildDirectory(root)
    const marker = await readFile(join(directory, 'owner.json'))
    await writeFile(join(directory, 'settings.json'), '{"keep":true}\n')
    await prepareBuildDirectory(root)
    expect(await readFile(join(directory, 'owner.json'))).toEqual(marker)
    expect(await readFile(join(directory, 'settings.json'), 'utf8')).toBe('{"keep":true}\n')
    const foreign = join(root, 'foreign')
    const unowned = join(foreign, '.local/build')
    await mkdir(unowned, { recursive: true })
    await writeFile(join(unowned, 'keep'), 'original')
    await expect(prepareBuildDirectory(foreign)).rejects.toThrow('not owned')
    expect(await readFile(join(unowned, 'keep'), 'utf8')).toBe('original')
  } finally {
    await rm(root, { recursive: true, force: true })
  }
})

it('replaces the same target, rolls back a failed publication and removes staging', async () => {
  const root = await createTestDirectory(resolve(import.meta.dirname, '../..'), 'test-target-slot')
  try {
    const target = { id: 'win-64' }
    const parent = await prepareBuildDirectory(root)
    const workPaths = new Set()
    const publish = (version, fail = false) =>
      withTargetStage(root, target, false, async (work) => {
        workPaths.add(work)
        await writeFile(join(work, version), version)
        return {
          publish: async () => {
            if (fail) throw new Error('publication failed')
          },
        }
      })
    await publish('first')
    await expect(publish('incomplete', true)).rejects.toThrow('publication failed')
    expect(await readdir(join(parent, target.id))).toEqual(['first'])
    await publish('second')
    expect([...workPaths]).toEqual([join(parent, '.pending-win-64')])
    expect(await readdir(join(parent, target.id))).toEqual(['second'])
    expect((await readdir(parent)).sort()).toEqual(['owner.json', 'win-64', 'win-64.owner.json'])
  } finally {
    await rm(root, { recursive: true, force: true })
  }
})

it('isolates dev resources and debug builds from packaged and unbundled releases', async () => {
  const root = await createTestDirectory(
    resolve(import.meta.dirname, '../..'),
    'test-mode-resources',
  )
  try {
    const target = { id: 'win-64' }
    await mkdir(join(root, '.local/dev'), { recursive: true })
    const publish = (development, kind, inventory) =>
      withTargetStage(
        root,
        target,
        development,
        async (work, final) => {
          const resources = join(work, 'distribution/resources')
          await mkdir(resources, { recursive: true })
          await writeFile(join(resources, 'inventory'), inventory)
          await writeFile(join(resources, 'LICENSE'), 'MIT')
          return { resources: join(final, 'distribution/resources') }
        },
        kind,
      )
    const local = await publish(true, 'prepared', 'local')
    const debug = await publish(true, 'product', 'debug')
    const product = await publish(false, 'product', 'release')
    await publish(false, 'unbundled', 'binary')
    expect(await readFile(join(local.resources, 'inventory'), 'utf8')).toBe('local')
    await publish(true, 'prepared', 'updated')
    expect(await readFile(join(debug.resources, 'inventory'), 'utf8')).toBe('debug')
    expect(await readFile(join(product.resources, 'inventory'), 'utf8')).toBe('release')
    expect(await readFile(join(local.resources, 'inventory'), 'utf8')).toBe('updated')
  } finally {
    await rm(root, { recursive: true, force: true })
  }
})
