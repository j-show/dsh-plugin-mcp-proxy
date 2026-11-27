import { expect, it } from 'vitest'
import { mkdir, mkdtemp, readFile, readdir, rm, symlink, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { acceptanceWorkspace } from '../utils/acceptance.mjs'

async function fixture(test) {
  const project = await mkdtemp(join(tmpdir(), 'plugin-acceptance-'))
  try {
    await test(project)
  } finally {
    await rm(project, { recursive: true, force: true })
  }
}

it('reuses one path per suite and clears previous results and partial runs', () =>
  fixture(async (project) => {
    const installer = acceptanceWorkspace(project, 'installer')
    const startup = acceptanceWorkspace(project, 'startup')
    const report = join(installer.dir, 'result.json')
    const external = join(project, 'dependencies')
    await mkdir(external)
    await writeFile(join(external, 'keep'), 'package')
    await installer.run(() => writeFile(report, 'first'))
    await startup.run(() => writeFile(join(startup.dir, 'result.json'), 'startup'))
    await expect(
      installer.run(async () => {
        await expect(readFile(report)).rejects.toMatchObject({ code: 'ENOENT' })
        await mkdir(join(installer.dir, 'home'))
        await symlink(external, join(installer.dir, 'home/bundle'), 'junction')
        throw new Error('interrupted')
      }),
    ).rejects.toThrow('interrupted')
    await installer.run(async () => {
      expect(await readdir(installer.dir)).toEqual(['owner.json'])
      await writeFile(report, 'latest')
    })
    expect(await readdir(join(project, '.local'))).toEqual(['acceptance'])
    expect((await readdir(join(project, '.local/acceptance'))).sort()).toEqual([
      'installer',
      'startup',
    ])
    expect(await readFile(join(startup.dir, 'result.json'), 'utf8')).toBe('startup')
    expect(await readFile(join(external, 'keep'), 'utf8')).toBe('package')
  }))

it('protects an active run from another invocation of the same suite', () =>
  fixture(async (project) => {
    const first = acceptanceWorkspace(project, 'installer')
    await first.run(async () => {
      const log = join(first.dir, 'active.log')
      await writeFile(log, 'in progress')
      const second = acceptanceWorkspace(project, 'installer')
      await expect(second.run(() => writeFile(log, 'replaced'))).rejects.toThrow(/lock/i)
      expect(await readFile(log, 'utf8')).toBe('in progress')
    })
  }))

it('refuses foreign directories and linked parents before clearing files', () =>
  fixture(async (project) => {
    const workspace = acceptanceWorkspace(project, 'startup')
    await mkdir(workspace.dir, { recursive: true })
    const file = join(workspace.dir, 'keep')
    await writeFile(file, 'private')
    await expect(workspace.run(() => {})).rejects.toThrow(/owner/i)
    await writeFile(join(workspace.dir, 'owner.json'), '{}')
    await expect(workspace.run(() => {})).rejects.toThrow(/owner/i)
    expect(await readFile(file, 'utf8')).toBe('private')
    const otherProject = join(project, 'other')
    await mkdir(otherProject)
    await symlink(join(project, '.local'), join(otherProject, '.local'), 'junction')
    await expect(acceptanceWorkspace(otherProject, 'startup').run(() => {})).rejects.toThrow(
      /linked/i,
    )
    expect(await readFile(file, 'utf8')).toBe('private')
  }))
