/** Creation-identity checks for recorded build tools. Never infer ownership from a PID alone. */
import { readFile, readlink, readdir } from 'node:fs/promises'
import { execFile } from 'node:child_process'
import { promisify } from 'node:util'
import { win32 } from 'node:path'
import { setTimeout as delay } from 'node:timers/promises'
const execute = promisify(execFile)
let winApi, macPath, macErrno
async function macImage(pid) {
  if (!macPath) {
    const { default: koffi } = await import('koffi')
    macPath = koffi.load('/usr/lib/libproc.dylib').func('int proc_pidpath(int, void *, uint32_t)')
    macErrno = () => koffi.errno()
  }
  const buffer = Buffer.alloc(4096)
  if (macPath(pid, buffer, buffer.length) <= 0) {
    if (macErrno() === 3) return null
    throw new Error(`Cannot read process image ${pid}`)
  }
  return buffer.subarray(0, buffer.indexOf(0)).toString('utf8')
}
async function windowsApi() {
  if (winApi) return winApi
  const { default: koffi } = await import('koffi'),
    dll = koffi.load('kernel32.dll')
  winApi = {
    open: dll.func('void * __stdcall OpenProcess(uint32_t, int, uint32_t)'),
    close: dll.func('int __stdcall CloseHandle(void *)'),
    times: dll.func('int __stdcall GetProcessTimes(void *, void *, void *, void *, void *)'),
    image: dll.func('int __stdcall QueryFullProcessImageNameW(void *, uint32_t, void *, void *)'),
    wait: dll.func('uint32_t __stdcall WaitForSingleObject(void *, uint32_t)'),
    error: dll.func('uint32_t __stdcall GetLastError()'),
  }
  return winApi
}
async function posixIdentity(pid) {
  try {
    if (process.platform === 'linux') {
      const text = await readFile(`/proc/${pid}/stat`, 'utf8'),
        fields = text
          .slice(text.lastIndexOf(')') + 2)
          .trim()
          .split(/\s+/)
      if (['Z', 'X'].includes(fields[0])) return null
      return { started: fields[19], image: await readlink(`/proc/${pid}/exe`) }
    }
    const options = { windowsHide: true, env: { ...process.env, LC_ALL: 'C' }, timeout: 3000 }
    const values = await Promise.all(
      ['lstart='].map((field) => execute('ps', ['-p', String(pid), '-o', field], options)),
    )
    if (!values[0].stdout.trim()) return null
    const image = await macImage(pid)
    return image ? { started: values[0].stdout.trim(), image } : null
  } catch (error) {
    if (['ENOENT', 'ESRCH'].includes(error.code) || error.code === 1) return null
    throw error
  }
}
/** Windows keeps the original process handle open through termination, preventing PID reuse. */
export async function processLease(pid) {
  if (!Number.isSafeInteger(pid) || pid <= 0) throw new Error('Invalid recorded tool PID')
  if (process.platform === 'win32') {
    const api = await windowsApi(),
      handle = api.open(0x101000, 0, pid)
    if (!handle) {
      const code = api.error()
      if (code === 87) return null
      throw new Error(`Cannot inspect recorded tool ${pid}: Win32 ${code}`)
    }
    try {
      if (api.wait(handle, 0) === 0) {
        api.close(handle)
        return null
      }
      const created = Buffer.alloc(8),
        other = Array.from({ length: 3 }, () => Buffer.alloc(8)),
        image = Buffer.alloc(65536),
        size = Buffer.alloc(4)
      size.writeUInt32LE(32768)
      if (!api.times(handle, created, ...other) || !api.image(handle, 0, image, size)) {
        const code = api.error()
        if (api.wait(handle, 100) === 0) {
          api.close(handle)
          return null
        }
        throw new Error(`Cannot qualify recorded tool ${pid}: Win32 ${code}`)
      }
      const identity = {
        started: created.readBigUInt64LE().toString(),
        image: image
          .subarray(0, size.readUInt32LE() * 2)
          .toString('utf16le')
          .toLowerCase(),
      }
      return {
        identity,
        close() {
          api.close(handle)
        },
        async stop() {
          const system = process.env.SystemRoot ?? process.env.windir
          if (!system || !win32.isAbsolute(system))
            throw new Error('Windows system directory unavailable')
          try {
            await execute(
              win32.join(system, 'System32/taskkill.exe'),
              ['/PID', String(pid), '/T', '/F'],
              { windowsHide: true, timeout: 10000 },
            )
          } catch (error) {
            if (api.wait(handle, 0) !== 0) throw error
          }
          if (api.wait(handle, 5000) !== 0) throw new Error(`Recorded tool ${pid} did not exit`)
        },
      }
    } catch (error) {
      api.close(handle)
      throw error
    }
  }
  const identity = await posixIdentity(pid)
  if (!identity) return null
  return {
    identity,
    close() {},
    async stop() {
      await stopPosixTree(pid, identity)
    },
  }
}
async function parentAndState(pid) {
  try {
    if (process.platform === 'linux') {
      const text = await readFile(`/proc/${pid}/stat`, 'utf8'),
        fields = text
          .slice(text.lastIndexOf(')') + 2)
          .trim()
          .split(/\s+/)
      return { parent: Number(fields[1]), state: fields[0] }
    }
    const { stdout } = await execute('ps', ['-p', String(pid), '-o', 'ppid=', '-o', 'state='], {
      env: { ...process.env, LC_ALL: 'C' },
      timeout: 3000,
    })
    const [parent, state] = stdout.trim().split(/\s+/)
    return { parent: Number(parent), state }
  } catch (error) {
    if (['ENOENT', 'ESRCH'].includes(error.code) || error.code === 1) return null
    throw error
  }
}
async function posixChildren(parent) {
  if (process.platform === 'linux') {
    const entries = await readdir('/proc'),
      children = []
    for (const entry of entries.filter((p) => /^\d+$/.test(p))) {
      const info = await parentAndState(Number(entry))
      if (info?.parent === parent) children.push(Number(entry))
    }
    return children
  }
  const { stdout } = await execute('ps', ['-axo', 'pid=,ppid='], { timeout: 3000 })
  return stdout
    .trim()
    .split('\n')
    .map((line) => line.trim().split(/\s+/).map(Number))
    .filter(([, ppid]) => ppid === parent)
    .map(([pid]) => pid)
}
/** Freeze the qualified tree before enumerating native grandchildren; only clean calls this. */
async function stopPosixTree(pid, identity) {
  const frozen = []
  async function freeze(target, expected, parent) {
    const current = await posixIdentity(target)
    if (!current || JSON.stringify(current) !== JSON.stringify(expected)) return
    if (parent !== undefined && (await parentAndState(target))?.parent !== parent) return
    try {
      process.kill(target, 'SIGSTOP')
    } catch (error) {
      if (error.code === 'ESRCH') return
      throw error
    }
    frozen.push({ pid: target, identity: current })
    const end = Date.now() + 2000
    while (true) {
      const status = await parentAndState(target)
      if (!status || ['Z', 'X'].includes(status.state)) return
      if (status.state?.startsWith('T') || status.state === 't') break
      if (Date.now() > end) throw new Error(`Cannot pause tool ${target}`)
      await delay(10)
    }
    for (const child of await posixChildren(target)) {
      const childIdentity = await posixIdentity(child)
      if (childIdentity) await freeze(child, childIdentity, target)
    }
  }
  try {
    await freeze(pid, identity)
    for (const record of [...frozen].reverse()) {
      const current = await posixIdentity(record.pid)
      if (!current || JSON.stringify(current) !== JSON.stringify(record.identity)) continue
      try {
        process.kill(record.pid, 'SIGKILL')
      } catch (error) {
        if (error.code !== 'ESRCH') throw error
      }
    }
    const end = Date.now() + 5000
    while (true) {
      const live = await Promise.all(
        frozen.map(async (record) => {
          const current = await posixIdentity(record.pid)
          return current && JSON.stringify(current) === JSON.stringify(record.identity)
        }),
      )
      if (!live.some(Boolean)) return
      if (Date.now() > end) throw new Error('Recorded tool tree did not exit')
      await delay(25)
    }
  } finally {
    for (const record of frozen) {
      const current = await posixIdentity(record.pid)
      if (current && JSON.stringify(current) === JSON.stringify(record.identity)) {
        try {
          process.kill(record.pid, 'SIGCONT')
        } catch (error) {
          // oxlint-disable-next-line no-unsafe-finally -- Cleanup failures must remain visible to the caller.
          if (error.code !== 'ESRCH') throw error
        }
      }
    }
  }
}
