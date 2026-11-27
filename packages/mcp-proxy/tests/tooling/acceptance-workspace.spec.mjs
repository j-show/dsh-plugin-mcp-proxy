import { it, expect } from 'vitest'
import { mkdir, mkdtemp, readFile, readdir, rm, symlink, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { withAcceptanceWorkspace } from '../../scripts/acceptance/workspace.mjs'

it('isolates suites, rejects overlapping runs and replaces only owned diagnostics', async () => {
  const root = await mkdtemp(join(tmpdir(), 'app-acceptance-'))
  try {
    const state = join(root, '.local/acceptance/native-host')
    await withAcceptanceWorkspace(root, 'native-host', async (dir) => {
      expect(dir).toBe(state)
      await writeFile(join(dir, 'result.json'), 'first')
      await expect(withAcceptanceWorkspace(root, 'native-host', () => {})).rejects.toThrow(/lock/)
      await withAcceptanceWorkspace(root, 'rust-proof', () => {})
      expect(await readFile(join(dir, 'result.json'), 'utf8')).toBe('first')
    })
    await expect(
      withAcceptanceWorkspace(
        root,
        'native-host',
        async (dir) => {
          expect(await readdir(dir)).toEqual(['owner.json'])
          await writeFile(join(dir, 'diagnostic'), 'failed')
          throw new Error('failed run')
        },
        { keepOnError: true },
      ),
    ).rejects.toThrow('failed run')
    expect(await readFile(join(state, 'diagnostic'), 'utf8')).toBe('failed')
    await withAcceptanceWorkspace(root, 'native-host', () => {})
    expect(await readdir(join(root, '.local/acceptance'))).toEqual([])
  } finally {
    await rm(root, { recursive: true, force: true })
  }
})

it('preserves foreign, linked and unresolved installer state', async () => {
  const root = await mkdtemp(join(tmpdir(), 'app-acceptance-'))
  try {
    const base = join(root, '.local/acceptance')
    const foreign = join(base, 'product')
    await mkdir(foreign, { recursive: true })
    await writeFile(join(foreign, 'owner.json'), 'foreign')
    await expect(withAcceptanceWorkspace(root, 'product', () => {})).rejects.toThrow(/owner/i)
    await symlink(foreign, join(base, 'browser'), 'junction')
    await expect(withAcceptanceWorkspace(root, 'browser', () => {})).rejects.toThrow(/owner/i)
    expect(await readFile(join(foreign, 'owner.json'), 'utf8')).toBe('foreign')
    await rm(join(base, 'browser'))
    await expect(
      withAcceptanceWorkspace(
        root,
        'browser',
        async (dir) => {
          await writeFile(join(dir, 'cleanup-required'), 'CA removal')
          throw new Error('incomplete cleanup')
        },
        { keepOnError: true },
      ),
    ).rejects.toThrow('incomplete cleanup')
    await expect(withAcceptanceWorkspace(root, 'browser', () => {})).rejects.toThrow(
      /previous browser/,
    )
    await expect(
      withAcceptanceWorkspace(
        root,
        'installer',
        async (dir) => {
          await mkdir(join(dir, 'installed'))
          throw new Error('uninstall failed')
        },
        { keepOnError: true },
      ),
    ).rejects.toThrow('uninstall failed')
    await expect(withAcceptanceWorkspace(root, 'installer', () => {})).rejects.toThrow(
      /previous installer/,
    )
  } finally {
    await rm(root, { recursive: true, force: true })
  }
})
