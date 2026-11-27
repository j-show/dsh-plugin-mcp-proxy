import { it } from 'vitest'
import { execFile } from 'node:child_process'
import { promisify } from 'node:util'
import { fileURLToPath } from 'node:url'

it.each([
  'generate-rust-vectors.mjs',
  'generate-rust-settings.mjs',
  'generate-rust-paths.mjs',
  'generate-rust-credentials.mjs',
])('keeps %s fixtures aligned with current TS behavior', async (script) => {
  await promisify(execFile)(
    process.execPath,
    [fileURLToPath(new URL('../utils/interop/' + script, import.meta.url))],
    {
      windowsHide: true,
      timeout: 20000,
    },
  )
})
