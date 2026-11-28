/** Native product acceptance orchestrator. Generated private state is never uploaded to CI. */
import { spawn } from 'node:child_process'
import { once } from 'node:events'
import { mkdir, readFile, rm, writeFile, copyFile } from 'node:fs/promises'
import { join, resolve } from 'node:path'
import { readProductBuild } from './receipt.mjs'
import {
  assertProductServiceIdle,
  verifyProductResults,
  withProductServiceCheck,
  withProductRunLock,
} from './service.mjs'
import { prepareReports, withAcceptanceWorkspace } from './workspace.mjs'
import { packageBin } from '../command/bin.mjs'
import { relaunchBuildRuntime } from '../runtime/build-runtime.mjs'
import { compileDesktopProbe } from '../browser/native.mjs'
import { parseArgs } from 'node:util'
import { verifyDesktopRuntime } from '../runtime/inventory.mjs'
const root = resolve(import.meta.dirname, '../..')
async function main() {
  const { values } = parseArgs({ options: { target: { type: 'string' } } })
  if (await relaunchBuildRuntime(root)) return
  await prepareReports(root)
  await withProductRunLock(async () => {
    const output = join(root, '.local/reports/product-results.json')
    const evidence = {
      status: 'failed',
      platform: process.platform,
      serviceBefore: 'not checked',
      serviceAfter: 'not checked',
      cleanup: 'not run',
    }
    let started = false
    let reportTarget = 'unresolved'
    try {
      // No competing runner can delete or overwrite the active run's results.
      await rm(output, { force: true })
      const build = await readProductBuild(root, values.target)
      reportTarget = build.target
      evidence.build = build
      await verifyDesktopRuntime(build.runtime)
      let checks = 0
      await withAcceptanceWorkspace(
        root,
        'product',
        async (state) => {
          started = true
          await withProductServiceCheck(
            async () => {
              const data = join(state, 'desktop-data')
              await mkdir(data)
              const desktopProbe =
                process.platform === 'win32' ? await compileDesktopProbe(state) : undefined
              const child = spawn(
                process.execPath,
                [
                  packageBin('vitest'),
                  'run',
                  '--configLoader',
                  'runner',
                  '--config',
                  join(root, 'vitest.config.ts'),
                  'tests/runtime/local-profile.product.spec.ts',
                  ...(process.platform === 'win32'
                    ? ['tests/runtime/native-activation.product.spec.ts']
                    : []),
                  '--maxWorkers=1',
                  '--no-file-parallelism',
                  '--reporter=json',
                  '--outputFile',
                  output,
                ],
                {
                  cwd: root,
                  windowsHide: true,
                  shell: false,
                  stdio: 'inherit',
                  env: {
                    ...process.env,
                    MCP_PROXY_PRODUCT_TESTS: '1',
                    MCP_PROXY_RUNTIME_DIR: undefined,
                    MCP_PROXY_DESKTOP_EXE: build.executable,
                    MCP_PROXY_DESKTOP_RUNTIME: build.runtime,
                    MCP_PROXY_DESKTOP_DATA: data,
                    MCP_PROXY_PRODUCT_DESKTOP_PROBE: desktopProbe,
                  },
                },
              )
              const [code, signal] = await once(child, 'exit')
              evidence.testExitCode = code
              evidence.testSignal = signal
              if (code !== 0 || signal !== null)
                throw new Error('Native product test process failed; inspect product-results.json')
              const results = JSON.parse(await readFile(output, 'utf8'))
              verifyProductResults(results, process.platform === 'win32' ? 5 : 3)
              evidence.tests = { passed: process.platform === 'win32' ? 5 : 3, skipped: 0 }
              await copyFile(
                output,
                join(root, `.local/reports/product-${reportTarget}-results.json`),
              )
            },
            async () => {
              const phase = ++checks === 1 ? 'serviceBefore' : 'serviceAfter'
              evidence[phase] = 'checking'
              try {
                await assertProductServiceIdle()
                evidence[phase] = 'idle'
              } catch (error) {
                evidence[phase] = 'occupied or unverifiable'
                throw error
              }
            },
          )
        },
        { keepOnError: true },
      )
      evidence.cleanup = 'test-owned data removed'
      evidence.status = 'passed'
    } catch (error) {
      evidence.error = error instanceof Error ? error.message : 'Unknown native acceptance failure'
      if (started) evidence.cleanup = 'private test state retained for diagnosis; not uploaded'
      throw error
    } finally {
      await writeFile(
        join(root, '.local/reports/product-verification.json'),
        JSON.stringify(evidence, null, 2) + '\n',
      )
      await writeFile(
        join(root, `.local/reports/product-${reportTarget}.json`),
        JSON.stringify(evidence, null, 2) + '\n',
      )
    }
  })
}
void main().catch((error) => {
  process.stderr.write(`${error instanceof Error ? error.message : 'Native acceptance failed'}\n`)
  process.exitCode = 1
})
