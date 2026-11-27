/** Rust generates a fresh identity; TS verifies the public proof, with no private key export. */
import { execFile } from 'node:child_process'
import { promisify } from 'node:util'
import { readFile } from 'node:fs/promises'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { decodeFrame, verifyRegistration } from '@jshow/mcp-proxy-protocol'
import { withAcceptanceWorkspace } from '../../../scripts/acceptance/workspace.mjs'

const root = fileURLToPath(new URL('../../../', import.meta.url))
await withAcceptanceWorkspace(root, 'rust-proof', async (directory) => {
  const filename = join(directory, 'public-proof.json')
  await promisify(execFile)(
    'cargo',
    [
      'test',
      '--locked',
      '--manifest-path',
      'src-tauri/Cargo.toml',
      '--lib',
      '--no-default-features',
      '--',
      '--exact',
      'tests::generated_installation_keys_are_distinct_and_restore_without_changing_identity',
    ],
    {
      cwd: root,
      windowsHide: true,
      timeout: 120000,
      env: { ...process.env, MCP_PROXY_PUBLIC_PROOF_OUTPUT: filename },
    },
  )
  const proof = JSON.parse(await readFile(filename, 'utf8'))
  const frame = decodeFrame(JSON.stringify(proof.registration), 1048576)
  if (verifyRegistration(frame, proof.challenge) !== proof.endpointId)
    throw new Error('TS rejected the fresh Rust proof')
  process.stdout.write(
    'Rust-generated public identity proof verified by the existing TS protocol\n',
  )
})
