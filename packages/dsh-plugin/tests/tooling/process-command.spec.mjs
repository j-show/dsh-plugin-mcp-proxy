import { expect, it } from 'vitest'
import { mkdtemp, mkdir, readFile, writeFile, readdir, rm } from 'node:fs/promises'
import { spawn } from 'node:child_process'
import { once } from 'node:events'
import { join, resolve } from 'node:path'
import { pathToFileURL } from 'node:url'
import { copyProcessTools } from '../utils/tooling/copy-process-tools.mjs'
import { runMcpBuildCommand } from '../../scripts/command/index.mjs'

const local = resolve(import.meta.dirname, '../../.local')

it('runs literal command arguments without a shell and propagates nonzero exits', async () => {
  await mkdir(local, { recursive: true })
  const directory = await mkdtemp(join(local, 'command-'))
  try {
    const output = join(directory, 'args.txt')
    const literal = 'spaces & $(literal) ; quoted'
    await runMcpBuildCommand(
      process.execPath,
      [
        '--input-type=module',
        '--eval',
        "import { writeFile } from 'node:fs/promises'; await writeFile(process.argv[1], process.argv[2])",
        output,
        literal,
      ],
      directory,
    )
    expect(await readFile(output, 'utf8')).toBe(literal)
    await expect(
      runMcpBuildCommand(process.execPath, ['--eval', 'process.exit(7)'], directory),
    ).rejects.toThrow('(7)')
  } finally {
    await rm(directory, { recursive: true, force: true })
  }
})

it('standalone preloading records an owned compiler and clean waits for its exit', async () => {
  await mkdir(local, { recursive: true })
  const root = await mkdtemp(join(local, 'process-'))
  const directory = join(root, 'plugin')
  let child, timer
  try {
    await copyProcessTools(directory)
    await mkdir(join(directory, 'tools/vite/bin'), { recursive: true })
    const entry = join(directory, 'tools/vite/bin/vite.js')
    await writeFile(entry, "process.stdout.write('ready'); setInterval(() => {}, 1000)")
    child = spawn(
      process.execPath,
      ['--import', pathToFileURL(join(directory, 'scripts/process/register.mjs')).href, entry],
      { cwd: directory, stdio: ['ignore', 'pipe', 'inherit'], windowsHide: true },
    )
    const exited = once(child, 'exit')
    await Promise.race([
      once(child.stdout, 'data'),
      exited.then(() => {
        throw new Error('Compiler stopped before registration')
      }),
      new Promise((_, reject) => {
        timer = setTimeout(() => reject(new Error('Compiler did not start')), 10000)
      }),
    ])
    clearTimeout(timer)
    const registry = join(directory, '.local/tool-processes')
    const records = (await readdir(registry)).filter((name) => name.endsWith('.json'))
    expect(records.length).toBeGreaterThan(0)
    const record = JSON.parse(await readFile(join(registry, records[0]), 'utf8'))
    expect(record.pid).toBe(child.pid)
    const clean = spawn(process.execPath, [join(directory, 'scripts/clean.mjs')], {
      stdio: 'inherit',
      windowsHide: true,
    })
    const [code] = await once(clean, 'exit')
    expect(code).toBe(0)
    await exited
    expect(child.exitCode !== null || child.signalCode !== null).toBe(true)
    expect(await readdir(registry)).toEqual([])
  } finally {
    clearTimeout(timer)
    if (child && child.exitCode === null && child.signalCode === null) {
      child.kill('SIGKILL')
      await once(child, 'exit')
    }
    await rm(root, { recursive: true, force: true })
  }
})
