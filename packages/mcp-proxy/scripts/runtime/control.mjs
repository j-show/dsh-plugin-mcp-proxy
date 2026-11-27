/** Build/acceptance client. Rust verifies the OS peer before any management frame. */
import { execFile } from 'node:child_process'
import { promisify } from 'node:util'
export function nativeControl(executable, settingsFile, environment = process.env) {
  let identity
  const invoke = async (kind, command) => {
    try {
      const input = {
        kind,
        settingsFile,
        ...(command === undefined ? {} : { command }),
        ...(identity ? { expected: identity } : {}),
      }
      const { stdout } = await promisify(execFile)(
        executable,
        ['--control', JSON.stringify(input)],
        { env: environment, windowsHide: true, timeout: 75000, maxBuffer: 2097152 },
      )
      const result = JSON.parse(stdout)
      if (
        !result.identity?.created ||
        !result.identity?.image ||
        !Number.isSafeInteger(result.identity?.pid)
      )
        throw new Error('Invalid identity')
      if (identity && JSON.stringify(identity) !== JSON.stringify(result.identity))
        throw new Error('Service identity changed')
      identity = result.identity
      return result
    } catch {
      throw new Error('Verified native service control failed')
    }
  }
  return {
    status: () => invoke('status'),
    manage: async (command) => (await invoke('manage', command)).reply,
    stop: async (pid) => {
      if (!identity || identity.pid !== pid) throw new Error('Missing original service identity')
      await invoke('stop')
    },
  }
}
