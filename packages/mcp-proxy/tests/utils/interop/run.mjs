import { spawnSync } from 'node:child_process'
import { join } from 'node:path'

const checks = [
  'verify-rust-proof.mjs',
  'verify-rust-credentials.mjs',
  'verify-rust-storage.mjs',
  'native-tls-fixture.mjs',
  'verify-native-mcp.mjs',
  'verify-native-dsh.mjs',
]

for (const check of checks) {
  const result = spawnSync(process.execPath, [join(import.meta.dirname, check)], {
    stdio: 'inherit',
    windowsHide: true,
  })
  if (result.error) throw result.error
  if (result.status !== 0) {
    process.exitCode = result.status ?? 1
    break
  }
}
