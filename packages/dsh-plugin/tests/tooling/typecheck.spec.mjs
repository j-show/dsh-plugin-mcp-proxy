import { expect, it } from 'vitest'
import { mkdtemp, mkdir, readFile, readdir, rm, writeFile } from 'node:fs/promises'
import { join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { execFile } from 'node:child_process'
import { promisify } from 'node:util'

it('checks type errors without emitting JavaScript, declarations or build caches', async () => {
  const directory = resolve(import.meta.dirname, '../..')
  const fixture = await mkdtemp(join(directory, 'tests/.typecheck-'))
  try {
    const config = JSON.parse(await readFile(join(directory, 'tsconfig.json'), 'utf8'))
    const compilerOptions = { ...config.compilerOptions, rootDir: 'src', outDir: 'output' }
    if (compilerOptions.tsBuildInfoFile)
      compilerOptions.tsBuildInfoFile = 'output/check.tsbuildinfo'
    await mkdir(join(fixture, 'src'))
    await writeFile(
      join(fixture, 'tsconfig.json'),
      JSON.stringify({ compilerOptions, include: ['src/**/*.ts'] }),
    )
    const source = join(fixture, 'src/index.ts')
    await writeFile(source, 'export const value: number = 1')
    const command = [
      fileURLToPath(import.meta.resolve('typescript/bin/tsc')),
      '-p',
      join(fixture, 'tsconfig.json'),
    ]
    await promisify(execFile)(process.execPath, command, { windowsHide: true })
    expect((await readdir(fixture)).sort()).toEqual(['src', 'tsconfig.json'])
    await writeFile(source, 'export const value: number = "wrong"')
    await expect(
      promisify(execFile)(process.execPath, command, { windowsHide: true }),
    ).rejects.toMatchObject({ code: 2 })
  } finally {
    await rm(fixture, { recursive: true, force: true })
  }
})
