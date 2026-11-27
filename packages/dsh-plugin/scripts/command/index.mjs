/** Shell-free process execution shared by the MCP release builders. */
import { spawn } from 'node:child_process'
import { registerToolChild, toolEnvironment } from '../process/index.mjs'
/**
 * Run a build step and fail immediately on an unsuccessful process exit.
 * @param command - Executable filename.
 * @param args - Literal argument array.
 * @param cwd - Build working directory.
 * @returns When the child exits successfully.
 */
export async function runMcpBuildCommand(command, args, cwd) {
  const child = spawn(command, args, {
    cwd,
    env: toolEnvironment(),
    stdio: 'inherit',
    shell: false,
    windowsHide: true,
  })
  const completed = new Promise((resolve, reject) => {
    child.once('error', reject)
    child.once('exit', (code, signal) => {
      if (code === 0 && signal === null) resolve()
      else reject(new Error(`MCP build step failed: ${command} (${signal ?? code})`))
    })
  })
  void completed.catch(() => {})
  const unregister = child.pid ? await registerToolChild(child) : async () => {}
  try {
    await completed
  } finally {
    await unregister()
  }
}
