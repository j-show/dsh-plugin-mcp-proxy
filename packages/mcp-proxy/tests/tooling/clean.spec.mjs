import { createTestDirectory } from '../../scripts/acceptance/workspace.mjs'
import { copyScript } from '../utils/tooling/copy-script.mjs'
import { expect, it } from 'vitest'
import { mkdir, readFile, rm, writeFile, access, symlink } from 'node:fs/promises'
import { resolve, join } from 'node:path'
import { execFile } from 'node:child_process'
import { promisify } from 'node:util'
it('cleans only this package outputs and can run twice', async () => {
  const root = resolve(import.meta.dirname, '../..')

  const temporary = await createTestDirectory(root, 'test-package-clean')
  const directory = join(temporary, 'fixture-package')
  try {
    await mkdir(join(directory, 'scripts'), { recursive: true })
    await mkdir(join(temporary, 'scripts'))
    for (const name of ['process/index.mjs', 'process/identity.mjs'])
      await copyScript(
        new URL('../../scripts/' + name, import.meta.url),
        join(directory, 'scripts', name),
      )
    await copyScript(
      new URL('../../scripts/clean.mjs', import.meta.url),
      join(directory, 'scripts/clean.mjs'),
    )
    for (const name of ['lib', 'dist']) {
      await mkdir(join(directory, name, 'types'), { recursive: true })
      await writeFile(join(directory, name, 'types/stale.d.ts'), 'old')
    }
    await mkdir(join(directory, 'src'))
    await writeFile(join(directory, 'src/keep.ts'), 'source')
    await mkdir(join(directory, 'src-tauri/target'), { recursive: true })
    await writeFile(join(directory, 'src-tauri/target/keep'), 'cache')
    for (let count = 0; count < 2; count++)
      await promisify(execFile)(process.execPath, [join(directory, 'scripts/clean.mjs')], {
        cwd: root,
        windowsHide: true,
      })
    for (const name of ['lib', 'dist'])
      await expect(access(join(directory, name))).rejects.toMatchObject({ code: 'ENOENT' })
    expect(await readFile(join(directory, 'src/keep.ts'), 'utf8')).toBe('source')
    expect(await readFile(join(directory, 'src-tauri/target/keep'), 'utf8')).toBe('cache')
  } finally {
    await rm(temporary, { recursive: true, force: true })
  }
})

it('refuses linked output directories without deleting their target', async () => {
  const root = resolve(import.meta.dirname, '../..')

  const temporary = await createTestDirectory(root, 'test-package-clean-link')
  const directory = join(temporary, 'fixture-package')
  try {
    await mkdir(join(directory, 'scripts'), { recursive: true })
    await mkdir(join(temporary, 'scripts'))
    for (const name of ['process/index.mjs', 'process/identity.mjs'])
      await copyScript(
        new URL('../../scripts/' + name, import.meta.url),
        join(directory, 'scripts', name),
      )
    await copyScript(
      new URL('../../scripts/clean.mjs', import.meta.url),
      join(directory, 'scripts/clean.mjs'),
    )
    const outside = join(temporary, 'outside')
    await mkdir(outside)
    await writeFile(join(outside, 'keep'), 'retained')
    await symlink(outside, join(directory, 'dist'), 'junction')
    await expect(
      promisify(execFile)(process.execPath, [join(directory, 'scripts/clean.mjs')], {
        windowsHide: true,
      }),
    ).rejects.toThrow()
    expect(await readFile(join(outside, 'keep'), 'utf8')).toBe('retained')
  } finally {
    await rm(temporary, { recursive: true, force: true })
  }
})
