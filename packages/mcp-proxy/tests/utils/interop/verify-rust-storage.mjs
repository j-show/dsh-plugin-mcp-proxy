/** Bidirectional native/TS store interoperability in an owned temporary profile only. */
import { execFile } from 'node:child_process'
import { promisify } from 'node:util'
import { readFile } from 'node:fs/promises'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { createServer } from 'vite'
import { withFileLock } from '@deepseek-ai/dsh-atomic-write'
import { parseCredentialsDocument } from '@deepseek-ai/dsh-credentials-local'
import { ProxyIdentity } from '@jshow/mcp-proxy-protocol'
import { withAcceptanceWorkspace } from '../../../scripts/acceptance/workspace.mjs'

const root = fileURLToPath(new URL('../../../', import.meta.url))
await withAcceptanceWorkspace(root, 'rust-storage', async (directory) => {
  const run = async (test, environment) =>
    promisify(execFile)(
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
        test,
      ],
      { cwd: root, windowsHide: true, timeout: 120000, env: { ...process.env, ...environment } },
    )
  let server
  try {
    await run('stores::tests::native_stores_interop_fixture', {
      MCP_PROXY_NATIVE_STORE_INTEROP: directory,
      MCP_PROXY_NATIVE_STORE_INTEROP_STAGE: 'create',
    })
    const data = join(directory, 'data')
    const filename = join(data, 'settings.json')
    const { refs } = parseCredentialsDocument(
      await readFile(join(data, 'identity.yaml'), 'utf8'),
      'fixture.yaml',
    )
    if (
      ProxyIdentity.restore(refs.get('MCP_PROXY_DEVICE_INTEROP')).endpointId !==
      (await readFile(join(directory, 'endpoint.txt'), 'utf8'))
    )
      throw new Error('Native persisted identity changed in TS')
    await withFileLock(
      filename,
      () =>
        run('storage::tests::child_process_observes_the_parent_lock', {
          MCP_PROXY_STORAGE_LOCK_TEST: filename,
        }),
      { waitMs: 2000 },
    )
    server = await createServer({
      root,
      configFile: false,
      envDir: false,
      publicDir: false,
      logLevel: 'silent',
      cacheDir: join(directory, 'vite-cache'),
      server: { middlewareMode: true, watch: null },
      appType: 'custom',
      optimizeDeps: { noDiscovery: true },
    })
    const { ManagedSettingsStore } = await server.ssrLoadModule(
      '/tests/reference/runtime/settings-store.ts',
    )
    const store = await ManagedSettingsStore.open({
      filename,
      directory: join(data, 'workspace'),
      identityFile: join(data, 'identity.yaml'),
      legacyIdentityRef: 'MCP_PROXY_INSTALLATION_KEY',
      waitMs: 2000,
    })
    await store.update((value) => ({
      ...value,
      services: [
        { service: 'node-fixture', transport: 'stdio', command: 'never-launched-fixture' },
      ],
    }))
    await run('stores::tests::native_stores_interop_fixture', {
      MCP_PROXY_NATIVE_STORE_INTEROP: directory,
      MCP_PROXY_NATIVE_STORE_INTEROP_STAGE: 'verify',
    })
    process.stdout.write('Native/TS settings, identity restore and shared writer lock verified\n')
  } finally {
    await server?.close()
  }
})
