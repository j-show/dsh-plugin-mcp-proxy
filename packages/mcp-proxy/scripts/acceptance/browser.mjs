/** Chrome/Edge real-desktop acceptance. Unknown URI owners and missing desktops fail closed. */
import { access, writeFile } from 'node:fs/promises'
import { join, resolve } from 'node:path'
import { parseArgs } from 'node:util'
import { prepareReports, withAcceptanceWorkspace } from './workspace.mjs'
import { compileDesktopProbe, nativeProbe } from '../browser/native.mjs'
import {
  assertDesktopPreflight,
  assertStartupPreflight,
  requireColdStartupMatrix,
  requireBrowserMatrix,
} from '../browser/contract.mjs'
import { runColdStartup } from '../browser/startup.mjs'
import { runBrowserMatrix } from '../browser/run.mjs'
import { bindServerArtifact } from '../browser/environment.mjs'
import { readProductBuild } from './receipt.mjs'
import { assertProductServiceIdle, withProductRunLock } from './service.mjs'
import { relaunchBuildRuntime } from '../runtime/build-runtime.mjs'
import { verifyDesktopRuntime } from '../runtime/inventory.mjs'
const root = resolve(import.meta.dirname, '../..')
const { values, positionals } = parseArgs({
  options: {
    preflight: { type: 'boolean' },
    'startup-only': { type: 'boolean' },
    target: { type: 'string' },
    'plugin-release': { type: 'string' },
  },
})
if (positionals.length) throw new Error('Unexpected browser test arguments')
if (values.preflight && values['startup-only']) throw new Error('Choose preflight or startup-only')
async function installed(candidates) {
  for (const file of candidates)
    try {
      await access(file)
      return file
    } catch {
      /* Try only known public browser installation locations. */
    }
}
async function main() {
  if (process.platform !== 'win32' || !['x64', 'ia32'].includes(process.arch))
    throw new Error('Browser E2E requires Windows x86 or x64')
  if (await relaunchBuildRuntime(root)) return
  await prepareReports(root)
  await withProductRunLock(async () => {
    const evidence = {
      status: 'failed',
      browsers: [],
      preflightOnly: !!values.preflight,
      scope: values['startup-only']
        ? 'cold Chrome/Edge and fresh DSH environments; no URI or desktop product actions'
        : 'real headed Chrome/Edge and native Windows desktop; not a model test',
    }
    let reportTarget = values['startup-only'] ? 'startup-only' : 'unresolved'
    try {
      await withAcceptanceWorkspace(
        root,
        'browser',
        async (state) => {
          const helper = await compileDesktopProbe(state)
          await nativeProbe(helper, 'protect-state', state)
          const chrome = await installed([
            join(
              process.env.ProgramFiles ?? 'C:/Program Files',
              'Google/Chrome/Application/chrome.exe',
            ),
            join(
              process.env['ProgramFiles(x86)'] ?? 'C:/Program Files (x86)',
              'Google/Chrome/Application/chrome.exe',
            ),
          ])
          const edge = await installed([
            join(
              process.env['ProgramFiles(x86)'] ?? 'C:/Program Files (x86)',
              'Microsoft/Edge/Application/msedge.exe',
            ),
            join(
              process.env.ProgramFiles ?? 'C:/Program Files',
              'Microsoft/Edge/Application/msedge.exe',
            ),
          ])
          const preflight = {
            ...(await nativeProbe(helper, 'preflight')),
            chrome: !!chrome,
            edge: !!edge,
          }
          evidence.preflight = preflight
          await writeFile(
            join(root, '.local/reports/browser-preflight.json'),
            JSON.stringify(preflight, null, 2),
          )
          if (values['startup-only']) assertStartupPreflight(preflight)
          else {
            assertDesktopPreflight(preflight)
            await assertProductServiceIdle()
          }
          if (!values.preflight) {
            const serverArtifact = await bindServerArtifact(root, state, values['plugin-release'])
            evidence.serverArtifact = { sha256: serverArtifact.sha256 }
            const cold = []
            evidence.coldStartup = cold
            for (const [browser, executable] of [
              ['chrome', chrome],
              ['edge', edge],
            ]) {
              evidence.stage = `${browser} cold startup`
              cold.push(
                await runColdStartup(root, state, helper, browser, executable, serverArtifact),
              )
            }
            requireColdStartupMatrix(cold)
            if (!values['startup-only']) {
              const build = await readProductBuild(root, values.target)
              reportTarget = build.target
              evidence.build = build
              await verifyDesktopRuntime(build.runtime)
              const browsers = []
              for (const [browser, executable] of [
                ['chrome', chrome],
                ['edge', edge],
              ]) {
                evidence.stage = browser
                browsers.push(
                  await runBrowserMatrix(
                    root,
                    state,
                    helper,
                    build.executable,
                    browser,
                    executable,
                    serverArtifact,
                  ),
                )
                evidence.browsers = browsers
              }
              requireBrowserMatrix(browsers)
              await assertProductServiceIdle()
            }
          }
        },
        { keepOnError: true },
      )
      evidence.cleanup = values.preflight
        ? 'preflight private state removed; no URI/CA/browser changes performed'
        : values['startup-only']
          ? 'cold Web/browser private state and owned CAs removed; URI and desktop service untouched'
          : 'owned private state removed; URI/CA/process/service checks passed'
      evidence.status = 'passed'
    } catch (error) {
      evidence.error = error instanceof Error ? error.message : 'Unknown browser E2E failure'
      evidence.cleanup = 'private diagnostics retained; never uploaded'
      throw error
    } finally {
      await writeFile(
        join(root, '.local/reports/browser-verification.json'),
        JSON.stringify(evidence, null, 2) + '\n',
      )
      await writeFile(
        join(root, `.local/reports/browser-${reportTarget}-verification.json`),
        JSON.stringify(evidence, null, 2) + '\n',
      )
    }
  })
}
void main().catch((error) => {
  process.stderr.write(`${error instanceof Error ? error.message : 'Browser E2E failed'}\n`)
  process.exitCode = 1
})
