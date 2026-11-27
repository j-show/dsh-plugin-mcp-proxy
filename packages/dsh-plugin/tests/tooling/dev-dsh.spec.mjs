import { expect, it } from 'vitest'
import { lstat, mkdtemp, readFile, readdir, rm, unlink, writeFile } from 'node:fs/promises'
import { execFile } from 'node:child_process'
import { promisify } from 'node:util'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import {
  initializeDshDevelopment,
  developmentTls,
  readDevelopmentEnvironment,
} from '../../scripts/dev-dsh/profile.mjs'

it('startup reads existing environments and never repairs missing files', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'plugin-startup-'))
  const home = join(directory, 'home')
  try {
    await expect(readDevelopmentEnvironment(home)).rejects.toThrow('pnpm init:local dev')
    await expect(lstat(home)).rejects.toMatchObject({ code: 'ENOENT' })
    const profile = await initializeDshDevelopment(home)
    const pfx = await developmentTls(home)
    const settings = '# retain existing settings\n[]\n'
    await writeFile(join(profile, 'cordis.patch.yml'), settings)
    expect(await readDevelopmentEnvironment(home)).toEqual(pfx)
    expect(await readFile(join(profile, 'cordis.patch.yml'), 'utf8')).toBe(settings)
    await unlink(join(home, 'tls/ca.pem'))
    const before = await readdir(join(home, 'tls'))
    await expect(readDevelopmentEnvironment(home)).rejects.toThrow('pnpm init:local dev')
    expect(await readdir(join(home, 'tls'))).toEqual(before)
    await expect(lstat(join(home, 'tls/ca.pem'))).rejects.toMatchObject({ code: 'ENOENT' })
  } finally {
    await rm(directory, { recursive: true, force: true })
  }
})

it('type checking rejects missing protocol without preparing another package', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'plugin-protocol-'))
  try {
    const source = join(directory, 'index.ts')
    await writeFile(source, "export { missing } from '@jshow/mcp-proxy-protocol'\n")
    const config = join(directory, 'tsconfig.json')
    await writeFile(
      config,
      JSON.stringify({
        compilerOptions: {
          moduleResolution: 'bundler',
          module: 'esnext',
          target: 'esnext',
          skipLibCheck: true,
        },
        include: ['index.ts'],
      }),
    )
    await expect(
      promisify(execFile)(process.execPath, [
        fileURLToPath(import.meta.resolve('typescript/bin/tsc')),
        '--noEmit',
        '-p',
        config,
      ]),
    ).rejects.toMatchObject({
      code: 2,
      stdout: expect.stringContaining("Cannot find module '@jshow/mcp-proxy-protocol'"),
    })
  } finally {
    await rm(directory, { recursive: true, force: true })
  }
})

it('creates an isolated profile linked to this plugin and preserves user configuration', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'plugin-dsh-'))
  try {
    const home = join(directory, 'home')
    const profile = await initializeDshDevelopment(home)
    const manifest = JSON.parse(await readFile(join(profile, 'package.json'), 'utf8'))
    expect(manifest.dsh.profile.bundles).toContain('@jshow/dsh-plugin-mcp-proxy')
    await writeFile(join(home, '.env'), 'CUSTOM=value\n')
    await writeFile(join(profile, 'cordis.patch.yml'), '# keep local model settings\n[]\n')
    await initializeDshDevelopment(home)
    expect(await readFile(join(home, '.env'), 'utf8')).toBe('CUSTOM=value\n')
    expect(await readFile(join(profile, 'cordis.patch.yml'), 'utf8')).toBe(
      '# keep local model settings\n[]\n',
    )
    manifest.dsh.profile.bundles = []
    await writeFile(join(profile, 'package.json'), JSON.stringify(manifest))
    await expect(initializeDshDevelopment(home)).rejects.toThrow('bundles')
  } finally {
    await rm(directory, { recursive: true, force: true })
  }
})
