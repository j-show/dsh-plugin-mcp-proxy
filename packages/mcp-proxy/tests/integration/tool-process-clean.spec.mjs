import { createTestDirectory } from '../../scripts/acceptance/workspace.mjs'
import { copyScript } from '../utils/tooling/copy-script.mjs'
import { expect, it } from 'vitest'
import { mkdir, writeFile, readFile, rm, readdir, symlink } from 'node:fs/promises'
import { resolve, join } from 'node:path'
import { pathToFileURL } from 'node:url'
import { execFile, spawn } from 'node:child_process'
import { promisify } from 'node:util'
import {
  cleanToolProcesses,
  withToolProcesses,
  toolEnvironment,
} from '../../scripts/process/index.mjs'
import { processLease } from '../../scripts/process/identity.mjs'
const repository = resolve(import.meta.dirname, '../..')

it('clean stops an orphaned registered compiler and then removes package outputs', async () => {
  const root = await createTestDirectory(repository, 'test-tool-clean'),
    directory = join(root, 'app')
  let pid
  try {
    await mkdir(join(directory, 'scripts'), { recursive: true })
    await mkdir(join(directory, 'dist'))
    await writeFile(join(directory, 'dist/old'), 'old')
    for (const name of ['process/index.mjs', 'process/identity.mjs'])
      await copyScript(join(repository, 'scripts', name), join(directory, 'scripts', name))
    await copyScript(
      new URL('../../scripts/clean.mjs', import.meta.url),
      join(directory, 'scripts/clean.mjs'),
    )
    await mkdir(join(root, 'tools/vite/bin'), { recursive: true })
    await writeFile(
      join(root, 'tools/vite/bin/vite.js'),
      `import {writeFileSync} from 'node:fs';writeFileSync(${JSON.stringify(join(root, 'compiler.pid'))},String(process.pid));setInterval(()=>{},1000);`,
    )
    await writeFile(
      join(root, 'parent.mjs'),
      `import {withToolProcesses,toolEnvironment} from ${JSON.stringify(pathToFileURL(join(repository, 'scripts/process/index.mjs')).href)};import {spawn} from 'node:child_process';import {readFile} from 'node:fs/promises';import {setTimeout} from 'node:timers/promises';await withToolProcesses(${JSON.stringify(directory)},async()=>{spawn(process.execPath,[${JSON.stringify(join(root, 'tools/vite/bin/vite.js'))}],{stdio:'ignore',detached:true,env:toolEnvironment()}).unref();while(true){try{await readFile(${JSON.stringify(join(root, 'compiler.pid'))});break}catch{await setTimeout(20)}}process.exit(7);});`,
    )
    const result = await promisify(execFile)(process.execPath, [join(root, 'parent.mjs')], {
      windowsHide: true,
      timeout: 10000,
    }).catch((e) => e)
    expect(result.code).toBe(7)
    pid = Number(await readFile(join(root, 'compiler.pid'), 'utf8'))
    expect(() => process.kill(pid, 0)).not.toThrow()
    await promisify(execFile)(process.execPath, [join(directory, 'scripts/clean.mjs')], {
      windowsHide: true,
      timeout: 15000,
    })
    expect(() => process.kill(pid, 0)).toThrow()
    await expect(readFile(join(directory, 'dist/old'))).rejects.toMatchObject({ code: 'ENOENT' })
    expect(
      (await readdir(join(directory, '.local/tool-processes'))).filter((f) => f.endsWith('.json')),
    ).toEqual([])
  } finally {
    if (pid) {
      try {
        process.kill(pid)
      } catch (e) {
        // oxlint-disable-next-line no-unsafe-finally -- Cleanup failures must remain visible to the caller.
        if (e.code !== 'ESRCH') throw e
      }
    }
    await rm(root, { recursive: true, force: true })
  }
})
it('ignores another package and refuses stale PID identity without stopping the live process', async () => {
  const root = await createTestDirectory(repository, 'test-tool-identity'),
    directory = join(root, 'packages/a'),
    other = join(root, 'packages/b')
  const child = spawn(process.execPath, ['-e', 'setInterval(()=>{},1000)'], {
    stdio: 'ignore',
    windowsHide: true,
  })
  try {
    const lease = await processLease(child.pid),
      identity = lease.identity
    lease.close()
    const registry = join(directory, '.local/tool-processes')
    await mkdir(registry, { recursive: true })
    await writeFile(
      join(registry, 'abc.json'),
      JSON.stringify({ version: 2, pid: child.pid, identity, packages: [other] }),
    )
    expect(await cleanToolProcesses(directory)).toEqual({ stopped: 0 })
    expect(() => process.kill(child.pid, 0)).not.toThrow()
    await writeFile(
      join(registry, 'def.json'),
      JSON.stringify({
        version: 2,
        pid: child.pid,
        identity: { ...identity, started: identity.started + '-stale' },
        packages: [directory],
      }),
    )
    expect(await cleanToolProcesses(directory)).toEqual({ stopped: 0 })
    expect(() => process.kill(child.pid, 0)).not.toThrow()
    await expect(readFile(join(registry, 'def.json'))).rejects.toMatchObject({ code: 'ENOENT' })
  } finally {
    child.kill()
    await new Promise((r) => child.once('close', r))
    await rm(root, { recursive: true, force: true })
  }
})

it('drops caller ownership and environment before a later foreground runtime starts', async () => {
  const root = await createTestDirectory(repository, 'test-tool-scope'),
    directory = join(root, 'packages/a')
  const beforeOptions = process.env.NODE_OPTIONS,
    beforePackages = process.env.MCP_PROXY_TOOL_PACKAGES
  let child
  try {
    await withToolProcesses(directory, async () => {
      expect(JSON.parse(toolEnvironment().MCP_PROXY_TOOL_PACKAGES)).toContain(
        process.platform === 'win32' ? directory.toLowerCase() : directory,
      )
      expect(process.env.NODE_OPTIONS).toBe(beforeOptions)
      expect(process.env.MCP_PROXY_TOOL_PACKAGES).toBe(beforePackages)
    })
    expect(
      (await readdir(join(directory, '.local/tool-processes'))).filter((f) => f.endsWith('.json')),
    ).toEqual([])
    child = spawn(process.execPath, ['-e', 'setInterval(()=>{},1000)'], {
      stdio: 'ignore',
      windowsHide: true,
    })
    expect(await cleanToolProcesses(directory)).toEqual({ stopped: 0 })
    expect(() => process.kill(child.pid, 0)).not.toThrow()
  } finally {
    if (child) {
      child.kill()
      await new Promise((r) => child.once('close', r))
    }
    await rm(root, { recursive: true, force: true })
  }
})
it.skipIf(process.platform === 'win32')(
  'clean stops an owned native child and grandchild on POSIX',
  async () => {
    const root = await createTestDirectory(repository, 'test-tool-posix'),
      directory = join(root, 'packages/a')
    let parent
    try {
      await mkdir(directory, { recursive: true })
      await writeFile(
        join(root, 'parent.mjs'),
        `import {withToolProcesses,toolEnvironment} from ${JSON.stringify(pathToFileURL(join(repository, 'scripts/process/index.mjs')).href)};import {spawn} from 'node:child_process';import {writeFile} from 'node:fs/promises';await withToolProcesses(${JSON.stringify(directory)},async()=>{spawn('/bin/sh',['-c','sleep 300 & echo $! > "$PID_FILE"; wait'],{env:{...toolEnvironment(),PID_FILE:${JSON.stringify(join(root, 'native.pid'))}},stdio:'ignore'});setInterval(()=>{},1000);await writeFile(${JSON.stringify(join(root, 'ready'))},String(process.pid));await new Promise(()=>{});});`,
      )
      parent = spawn(process.execPath, [join(root, 'parent.mjs')], { stdio: 'ignore' })
      const end = Date.now() + 10000
      while (Date.now() < end) {
        try {
          await readFile(join(root, 'native.pid'))
          break
        } catch {
          await new Promise((r) => setTimeout(r, 20))
        }
      }
      const native = Number(await readFile(join(root, 'native.pid'), 'utf8'))
      await cleanToolProcesses(directory)
      expect(() => process.kill(parent.pid, 0)).toThrow()
      const lease = await processLease(native)
      expect(lease).toBeNull()
      lease?.close()
    } finally {
      if (parent) {
        try {
          parent.kill()
        } catch {}
      }
      await rm(root, { recursive: true, force: true })
    }
  },
)

it('stores joined-session records in each owning package and removes them on return', async () => {
  const root = await createTestDirectory(repository, 'test-tool-associations')
  const scopes = ['a', 'b'].map((name) => join(root, 'packages', name))
  try {
    await withToolProcesses(scopes, async () => {
      for (const owner of scopes) {
        const registry = join(owner, '.local/tool-processes')
        const records = (await readdir(registry)).filter((name) => name.endsWith('.json'))
        expect(records).toHaveLength(1)
        const record = JSON.parse(await readFile(join(registry, records[0]), 'utf8'))
        expect(record.pid).toBe(process.pid)
        expect(record.packages).toHaveLength(2)
      }
    })
    for (const owner of scopes)
      expect(await readdir(join(owner, '.local/tool-processes'))).toEqual([])
  } finally {
    await rm(root, { recursive: true, force: true })
  }
})

it('refuses a linked package-local tool state without writing or stopping anything', async () => {
  const root = await createTestDirectory(repository, 'test-tool-link')
  const owner = join(root, 'packages/a'),
    target = join(root, 'unowned')
  try {
    await mkdir(owner, { recursive: true })
    await mkdir(target)
    await writeFile(join(target, 'marker'), 'keep')
    await symlink(target, join(owner, '.local'), process.platform === 'win32' ? 'junction' : 'dir')
    await expect(withToolProcesses(owner, async () => {})).rejects.toThrow('linked tool state')
    await expect(cleanToolProcesses(owner)).rejects.toThrow('linked tool state')
    expect(await readdir(target)).toEqual(['marker'])
    expect(await readFile(join(target, 'marker'), 'utf8')).toBe('keep')
  } finally {
    await rm(root, { recursive: true, force: true })
  }
})
