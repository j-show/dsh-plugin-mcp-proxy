/** Build and call the repository-owned Windows UIA test helper. */
import { execFile } from 'node:child_process'
import { promisify } from 'node:util'
import { join, resolve } from 'node:path'
import { copyFile, mkdir } from 'node:fs/promises'
import { fileURLToPath } from 'node:url'
import { eventually } from './cdp.mjs'
const execute = promisify(execFile)
function uncertainInput(error, operation) {
  const message = error instanceof Error ? error.message : ''
  return (
    !message.startsWith(`Native operation ${operation} failed: Native desktop test: `) ||
    message.includes('input result uncertain') ||
    message.includes('(timeout)')
  )
}
/** Poll only while no confirmation has been dispatched; concurrent ticks share the same gate. */
export function nativeConfirmationPoll(operation, attempt) {
  let busy = false,
    finished = false
  return async () => {
    if (busy || finished) return
    busy = true
    try {
      finished = await attempt()
    } catch (error) {
      if (uncertainInput(error, operation)) finished = true
    } finally {
      busy = false
    }
  }
}
/** An uncertain UI dispatch also disables later tray UI cleanup; owned process cleanup remains available. */
export function nativeActionSession(run) {
  let uncertain = false
  const action = async (operation, ...args) => {
    try {
      return await run(operation, ...args)
    } catch (error) {
      if (uncertainInput(error, operation)) uncertain = true
      throw error
    }
  }
  return {
    action,
    cleanupTray: async (...args) => {
      if (uncertain) return false
      await action('tray-exit', ...args)
      return true
    },
  }
}
/** Retry only known pre-input refusals; timeouts and uncertain dispatch are never replayed. */
export async function confirmNativeProtocol(action) {
  return confirmNativeAction('confirm-protocol', action)
}
/** Preserve native failure details for every retried confirmation, including GUI dialogs. */
export async function confirmNativeAction(operation, action) {
  let failure = new Error('Native confirmation target unavailable')
  try {
    await eventually(async () => {
      try {
        await action()
        return true
      } catch (error) {
        failure = error
        if (uncertainInput(error, operation)) throw error
        return false
      }
    }, 'native confirmation ' + operation)
  } catch {
    throw failure
  }
}
let probeBuild
export async function compileDesktopProbe(directory) {
  if (process.platform !== 'win32' || !['x64', 'ia32'].includes(process.arch))
    throw new Error('Desktop probe requires Windows x86 or x64')
  if (!probeBuild) {
    probeBuild = (async () => {
      const project = fileURLToPath(new URL('../native/desktop-probe/', import.meta.url))
      const target = process.arch === 'ia32' ? 'i686-pc-windows-msvc' : 'x86_64-pc-windows-msvc'
      await execute('rustup', ['target', 'add', target], { windowsHide: true, timeout: 240000 })
      await execute(
        'cargo',
        [
          'build',
          '--locked',
          '--manifest-path',
          join(project, 'Cargo.toml'),
          '--target',
          target,
          '--target-dir',
          join(project, 'target'),
        ],
        { windowsHide: true, timeout: 240000, maxBuffer: 4194304 },
      )
      return join(project, 'target', target, 'debug/mcp-desktop-probe.exe')
    })()
    void probeBuild.catch(() => {
      probeBuild = undefined
    })
  }
  const source = await probeBuild
  await mkdir(directory, { recursive: true })
  const output = join(directory, 'desktop-probe.exe')
  await copyFile(source, output)
  return output
}
export async function nativeProbe(helper, operation, ...args) {
  let confirmation
  try {
    const certificateOperation = operation === 'ca-add' || operation === 'ca-remove'
    const pending = execute(helper, [operation, ...args], {
      windowsHide: true,
      timeout: certificateOperation ? 45000 : 20000,
      maxBuffer: 1048576,
    })
    const identity =
      certificateOperation && pending.child.pid
        ? nativeProbe(helper, 'identity', String(pending.child.pid)).catch(() => undefined)
        : Promise.resolve(undefined)
    if (certificateOperation) {
      const poll = nativeConfirmationPoll('confirm-ca', async () => {
        const target = await identity
        if (
          !target ||
          pending.child.exitCode !== null ||
          resolve(target.image).toLowerCase() !== resolve(helper).toLowerCase()
        )
          return false
        await nativeProbe(helper, 'confirm-ca', String(target.pid), target.started)
        return true
      })
      confirmation = setInterval(() => {
        if (pending.child.exitCode === null) void poll()
      }, 750)
    }
    const result = await pending
    return JSON.parse(result.stdout)
  } catch (error) {
    const detail =
      error && typeof error === 'object' && 'stderr' in error ? String(error.stderr).trim() : ''
    const reason =
      error && typeof error === 'object' && 'killed' in error && error.killed ? ' (timeout)' : ''
    throw new Error(`Native operation ${operation} failed${reason}${detail ? ': ' + detail : ''}`)
  } finally {
    clearInterval(confirmation)
  }
}
