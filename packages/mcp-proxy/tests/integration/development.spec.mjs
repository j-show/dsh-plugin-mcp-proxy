import { expect, it, onTestFinished, vi } from 'vitest'
import { copyFile, mkdtemp, mkdir, readFile, rm, symlink, writeFile } from 'node:fs/promises'
import { execFile } from 'node:child_process'
import { promisify } from 'node:util'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import * as build from '../../scripts/build/index.mjs'
import { generateLocalResources } from '../../scripts/init/resources.mjs'
import {
  initializeDevelopment,
  initializeDevelopmentProfiles,
  developmentPaths,
  checkDevelopmentDirectory,
} from '../../scripts/init/profile.mjs'
async function fixture() {
  const root = await mkdtemp(join(tmpdir(), 'mcp-development-'))
  onTestFinished(() => rm(root, { recursive: true, force: true }))
  return root
}
it.skipIf(process.platform !== 'win32')(
  'uses Windows ACL tools even when PATH contains conflicting executables',
  async () => {
    const root = await fixture()
    const shadow = join(root, 'shadow-bin')
    await mkdir(shadow)
    // A valid Windows executable with incompatible arguments reproduces a PATH name collision.
    for (const name of ['whoami.exe', 'icacls.exe'])
      await copyFile(join(process.env.SystemRoot, 'System32/where.exe'), join(shadow, name))
    const module = new URL('../../scripts/init/profile.mjs', import.meta.url).href
    const code = `import { initializeDevelopment } from ${JSON.stringify(module)}; import { writeFile } from 'node:fs/promises'; import { join } from 'node:path'; await initializeDevelopment(${JSON.stringify(root)}, async directory => { for (const name of ['ca.pem', 'server.pfx']) await writeFile(join(directory, name), 'fixture'); }, true);`
    await promisify(execFile)(process.execPath, ['--input-type=module', '--eval', code], {
      env: { ...process.env, PATH: shadow },
      windowsHide: true,
      timeout: 15000,
    })
    expect(await readFile(join(developmentPaths(root).root, 'owner.json'), 'utf8')).toContain(
      'repository',
    )
  },
)
it('reuses one development state and preserves its settings, locks and identity', async () => {
  const root = await fixture()
  const paths = developmentPaths(root)
  await expect(checkDevelopmentDirectory(root, paths)).rejects.toThrow('pnpm init:local dev')
  const tls = async (directory) => {
    await writeFile(join(directory, 'ca.pem'), 'public CA')
    await writeFile(join(directory, 'server.pfx'), 'private TLS')
  }
  const base = await initializeDevelopment(root, tls, false)
  expect(base.root).toBe(join(root, '.local/dev'))
  const original = await readFile(base.settings, 'utf8')
  await writeFile(base.settings + '.lock', 'unowned historical lock\n')
  await writeFile(join(base.root, 'identity.yaml'), 'existing identity')
  const scoped = await initializeDevelopment(root, tls, false)
  await checkDevelopmentDirectory(root, scoped)
  expect(scoped.root).toBe(base.root)
  expect(scoped.tls).toBe(base.tls)
  expect(scoped.settings).toBe(base.settings)
  expect(await readFile(base.settings + '.lock', 'utf8')).toBe('unowned historical lock\n')
  expect(await readFile(join(base.root, 'identity.yaml'), 'utf8')).toBe('existing identity')
  expect(await readFile(base.settings, 'utf8')).toBe(original)
  expect(JSON.parse(await readFile(scoped.settings, 'utf8')).identityFile).toBe(
    join(scoped.root, 'identity.yaml'),
  )
})
it('initializes owned state and preserves settings and credentials on repeat', async () => {
  const root = await fixture()
  const generate = async (directory) => {
    await writeFile(join(directory, 'ca.pem'), 'test CA')
    await writeFile(join(directory, 'server.pfx'), 'test PFX')
  }
  const p = await initializeDevelopment(root, generate, false)
  const settings = JSON.parse(await readFile(p.settings, 'utf8'))
  expect(settings.version).toBe(2)
  expect(settings.servers).toEqual([])
  expect(settings.services[0].cwd).toBe(p.workspace)
  expect(settings.services[0].args[0]).toBe(join(root, 'tests/local/fixtures/files.mjs'))
  await writeFile(p.settings, JSON.stringify({ ...settings, services: [] }))
  await writeFile(join(p.home, 'private-marker'), 'keep')
  await initializeDevelopment(
    root,
    () => {
      throw new Error('must not regenerate identity')
    },
    false,
  )
  expect(JSON.parse(await readFile(p.settings, 'utf8')).services).toEqual([])
  expect(await readFile(join(p.home, 'private-marker'), 'utf8')).toBe('keep')
})
it('refuses unowned data and refuses directory junctions', async () => {
  const root = await fixture()
  const p = developmentPaths(root)
  await mkdir(p.root, { recursive: true })
  await writeFile(join(p.root, 'user-file'), 'keep')
  await expect(initializeDevelopment(root, async () => {}, false)).rejects.toThrow('not owned')
  const other = await fixture()
  await mkdir(join(other, '.local'), { recursive: true })
  await symlink(
    p.root,
    developmentPaths(other).root,
    process.platform === 'win32' ? 'junction' : 'dir',
  )
  await expect(initializeDevelopment(other, async () => {}, false)).rejects.toThrow('symbolic')
  expect(await readFile(join(p.root, 'user-file'), 'utf8')).toBe('keep')
})
it('rejects damaged certificate pairs instead of silently replacing trust', async () => {
  const root = await fixture()
  const p = await initializeDevelopment(
    root,
    async (d) => {
      await writeFile(join(d, 'ca.pem'), 'test')
      await writeFile(join(d, 'server.pfx'), 'test')
    },
    false,
  )
  await rm(join(p.tls, 'server.pfx'))
  await expect(initializeDevelopment(root, async () => {}, false)).rejects.toThrow(
    'Incomplete development TLS',
  )
})
it('refuses unsupported development bundles without rewriting custom configuration', async () => {
  const root = await fixture()
  const p = await initializeDevelopment(
    root,
    async (d) => {
      await writeFile(join(d, 'ca.pem'), 'test')
      await writeFile(join(d, 'server.pfx'), 'test')
    },
    false,
  )
  const directory = join(p.home, 'profiles/web')
  await mkdir(directory, { recursive: true })
  const file = join(directory, 'package.json'),
    before = JSON.stringify({
      custom: 'keep',
      dsh: { profile: { bundles: ['@fixture/retired-plugin'] } },
    })
  await writeFile(file, before)
  await expect(initializeDevelopmentProfiles(root, p)).rejects.toThrow('missing its local bundle')
  expect(await readFile(file, 'utf8')).toBe(before)
})

it('binds the Tauri development environment to the initialized profile', async () => {
  const project = await fixture()
  const paths = await initializeDevelopment(
    project,
    async (directory) => {
      await writeFile(join(directory, 'ca.pem'), 'test CA')
      await writeFile(join(directory, 'server.pfx'), 'test PFX')
    },
    false,
  )
  const prepare = vi
    .spyOn(build, 'prepareTargetResources')
    .mockImplementationOnce(async (_project, _target, _development, _presets, stage) => {
      await mkdir(join(stage, 'distribution/resources'), { recursive: true })
      return { runtimeDigest: 'fixture' }
    })
  onTestFinished(() => prepare.mockRestore())
  await generateLocalResources(project)
  const config = JSON.parse(await readFile(join(project, '.local/dev/package-dev.json'), 'utf8'))
  await expect(readFile(join(project, '.local/build/package-build.json'))).rejects.toMatchObject({
    code: 'ENOENT',
  })
  expect(config.plugins.mcpProxyDevelopment.environment).toMatchObject({
    MCP_PROXY_DEVELOPMENT_ROOT: paths.root,
    MCP_PROXY_DEV_SETTINGS: paths.settings,
    HOME: join(paths.root, 'os-home'),
    USERPROFILE: join(paths.root, 'os-home'),
  })
})
