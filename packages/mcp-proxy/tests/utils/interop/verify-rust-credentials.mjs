/** Existing public provider validates Rust-edited synthetic YAML; no installation files. */
import { execFile } from 'node:child_process'
import { promisify } from 'node:util'
import { readFile } from 'node:fs/promises'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { parseCredentialsDocument } from '@deepseek-ai/dsh-credentials-local'
import { withAcceptanceWorkspace } from '../../../scripts/acceptance/workspace.mjs'

const root = fileURLToPath(new URL('../../../', import.meta.url))
await withAcceptanceWorkspace(root, 'rust-credentials', async (directory) => {
  const filename = join(directory, 'synthetic-documents.json')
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
      'credentials::tests::edits_only_the_requested_reference_and_preserves_other_credentials',
    ],
    {
      cwd: root,
      windowsHide: true,
      timeout: 120000,
      env: { ...process.env, MCP_PROXY_CREDENTIAL_FIXTURE_OUTPUT: filename },
    },
  )
  const fixtures = JSON.parse(await readFile(filename, 'utf8'))
  for (const [name, text] of Object.entries(fixtures)) {
    const { refs, records } = parseCredentialsDocument(text, 'synthetic.yaml')
    if (
      refs.get('APP_KEY') !== (name === 'edited' ? 'new\nvalue' : undefined) ||
      refs.get('OTHER') !== 'unchanged' ||
      JSON.stringify(records.get('fixture/provider')) !==
        JSON.stringify({ kind: 'grant', payload: { value: true } })
    )
      throw new Error('Provider rejected Rust credential edit semantics')
  }
  process.stdout.write('Rust credential edits verified by existing public provider\n')
})
