/** Creation-identity checks for recorded build tools. Never infer ownership from a PID alone. */
import { readFile, readlink } from 'node:fs/promises'
import { execFile } from 'node:child_process'
import { promisify } from 'node:util'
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
/** Read creation time and image from the same process for the owning package registry. */
export async function processIdentity(pid) {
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
          return null
        }
        throw new Error(`Cannot qualify recorded tool ${pid}: Win32 ${code}`)
      }
      return {
        started: created.readBigUInt64LE().toString(),
        image: image
          .subarray(0, size.readUInt32LE() * 2)
          .toString('utf16le')
          .toLowerCase(),
      }
    } finally {
      api.close(handle)
    }
  }
  return posixIdentity(pid)
}
