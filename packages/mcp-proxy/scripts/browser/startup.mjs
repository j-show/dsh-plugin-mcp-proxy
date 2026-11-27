/** Required cold-process observations against independently installed public DSH profiles. */
import { spawn } from 'node:child_process'
import { once } from 'node:events'
import { mkdir, rm, writeFile } from 'node:fs/promises'
import { join } from 'node:path'
import { BrowserCdp, eventually, prepareDshPage, safeBrowserDiagnostic } from './cdp.mjs'
import { coldBootsPerEnvironment, coldEnvironments, ownedCertificate } from './contract.mjs'
import { nativeProbe } from './native.mjs'
import { isolatedEnvironment, startBrowserWeb } from './environment.mjs'
async function coldBoot(
  packageRoot,
  directory,
  helper,
  executable,
  bootstrap,
  origin,
  index,
  reportName,
) {
  const profileName = `profile-${index}`,
    profile = join(directory, profileName)
  const home = join(directory, `home-${index}`),
    data = join(home, 'local'),
    roaming = join(home, 'roaming'),
    temp = join(home, 'temp')
  for (const path of [profile, data, roaming, temp]) await mkdir(path, { recursive: true })
  let child, identity, cdp
  let output = '',
    stage = 'process spawn'
  const owned = new Map()
  const started = Date.now()
  const stopped = (id) =>
    eventually(
      async () => !(await nativeProbe(helper, 'alive', String(id.pid), id.started)),
      'cold browser exit',
    )
  const pending = join(directory, '..', 'cleanup-required')
  await writeFile(pending, 'Cold browser process teardown pending', { flag: 'wx' })
  try {
    child = spawn(
      executable,
      [
        '--user-data-dir=' + profile,
        '--remote-debugging-port=0',
        '--no-first-run',
        '--no-default-browser-check',
        '--disable-background-mode',
        '--force-renderer-accessibility',
        '--window-size=1200,800',
        'about:blank',
      ],
      {
        env: { ...isolatedEnvironment(home, data), APPDATA: roaming, TEMP: temp, TMP: temp },
        stdio: ['ignore', 'pipe', 'pipe'],
        windowsHide: false,
      },
    )
    child.stdout?.on('data', (bytes) => {
      output = (output + String(bytes)).slice(-65536)
    })
    child.stderr?.on('data', (bytes) => {
      output = (output + String(bytes)).slice(-65536)
    })
    await once(child, 'spawn')
    identity = await nativeProbe(helper, 'identity', String(child.pid))
    if (!identity) throw new Error('Cold browser process identity unavailable')
    owned.set(identity.pid, identity)
    stage = 'debugging endpoint'
    cdp = await BrowserCdp.page(profile, origin, () => {
      if (child.exitCode !== null || child.signalCode !== null)
        throw new Error(
          `Browser exited before CDP: code=${child.exitCode}; signal=${child.signalCode}`,
        )
    })
    const cdpMs = Date.now() - started
    for (const id of await nativeProbe(helper, 'children', String(identity.pid), identity.started))
      owned.set(id.pid, id)
    const version = await cdp.send('Browser.getVersion')
    const window = await cdp.send('Browser.getWindowForTarget')
    await writeFile(
      join(packageRoot, `.local/reports/${reportName}-window.json`),
      JSON.stringify(window, null, 2),
    )
    stage = 'browser foreground'
    await cdp.send('Page.navigate', { url: bootstrap })
    await cdp.send('Page.bringToFront')
    await nativeProbe(helper, 'focus-browser', String(identity.pid), identity.started)
    await eventually(
      () => cdp.evaluate('document.visibilityState === "visible" && document.hasFocus()'),
      'visible foreground browser page',
    )
    stage = 'new-profile Web activation'
    await prepareDshPage(cdp, 'settings')
    await cdp.clickText('^(This computer|本机连接)$')
    await eventually(
      () => cdp.evaluate('!!document.querySelector("[data-mcp-phase]")'),
      'activated MCP settings',
    )
    const webMs = Date.now() - started - cdpMs
    stage = 'browser close'
    const children = await nativeProbe(helper, 'children', String(identity.pid), identity.started)
    for (const id of children) owned.set(id.pid, id)
    await nativeProbe(helper, 'close-browser', String(identity.pid), identity.started)
    for (const id of [identity, ...children]) await stopped(id)
    return {
      index,
      profile: `${reportName}/${profileName}`,
      version: version.product,
      cdpMs,
      webMs,
      cleanup: true,
    }
  } catch (error) {
    if (cdp) {
      try {
        const page = await cdp.evaluate(
          '({query:location.search,text:document.body?.innerText??"",focused:document.hasFocus(),visibility:document.visibilityState})',
        )
        await writeFile(
          join(packageRoot, `.local/reports/${reportName}-page.json`),
          JSON.stringify(
            {
              stage,
              text: safeBrowserDiagnostic(page.text),
              focused: page.focused,
              visibility: page.visibility,
            },
            null,
            2,
          ),
        )
        if (
          !page.query &&
          !/mcp-proxy:\/\/associate\/|BEGIN .*PRIVATE KEY|[A-Za-z0-9_-]{43,}|password|api[_ -]?key|\bcookie\b|\btoken\b/i.test(
            page.text,
          )
        ) {
          const image = await cdp.send('Page.captureScreenshot', { format: 'png' })
          await writeFile(
            join(packageRoot, `.local/reports/${reportName}-failure.png`),
            Buffer.from(image.data, 'base64'),
          )
        }
      } catch {
        /* Preserve the primary failure when a crashed page cannot be read. */
      }
    }
    await writeFile(
      join(packageRoot, `.local/reports/${reportName}-failure.json`),
      JSON.stringify(
        {
          stage,
          error: safeBrowserDiagnostic(error instanceof Error ? error.message : 'unknown failure'),
          exitCode: child?.exitCode,
          signal: child?.signalCode,
          output: safeBrowserDiagnostic(output),
          messages: cdp?.diagnostics(),
          modules: cdp?.moduleRevisions(),
        },
        null,
        2,
      ),
    )
    throw new Error(
      `${reportName} ${stage}: ${error instanceof Error ? error.message : 'unknown failure'}`,
    )
  } finally {
    cdp?.close()
    // Never enumerate another profile's processes or use an unfenced PID.
    if (identity && (await nativeProbe(helper, 'alive', String(identity.pid), identity.started))) {
      for (const id of await nativeProbe(
        helper,
        'children',
        String(identity.pid),
        identity.started,
      ))
        owned.set(id.pid, id)
    }
    for (const id of [...owned.values()].reverse()) {
      if (await nativeProbe(helper, 'alive', String(id.pid), id.started)) {
        await nativeProbe(helper, 'kill-owned', String(id.pid), id.started)
        await stopped(id)
      }
    }
    if (child && !identity && child.exitCode === null && child.signalCode === null) {
      child.kill()
      await once(child, 'exit')
    }
    await rm(pending)
  }
}
export async function runColdStartup(packageRoot, state, helper, browser, executable, artifact) {
  const result = { browser, environments: [] }
  for (let index = 0; index < coldEnvironments; index++) {
    const directory = join(state, `${browser}-cold-${index}`)
    await mkdir(directory, { mode: 0o700 })
    const name = `browser-${browser}-cold-${index}`
    let web, certificate
    const observation = { index, pluginSha256: artifact.sha256, boots: [], cleanup: false }
    result.environments.push(observation)
    let failure
    try {
      web = await startBrowserWeb(packageRoot, directory, artifact)
      await writeFile(
        join(packageRoot, `.local/reports/${name}-framework.json`),
        JSON.stringify(web.frameworks, null, 2),
      )
      certificate = await nativeProbe(helper, 'ca-add', web.caFile)
      for (let boot = 0; boot < coldBootsPerEnvironment; boot++) {
        observation.boots.push(
          await coldBoot(
            packageRoot,
            directory,
            helper,
            executable,
            web.bootstrap,
            web.origin,
            boot,
            `${name}-${boot}`,
          ),
        )
      }
    } catch (error) {
      failure = error
    }
    const cleanupErrors = []
    try {
      if (web) await web.stop()
    } catch {
      cleanupErrors.push('DSH shutdown')
    }
    try {
      if (certificate && ownedCertificate(certificate.thumbprint, certificate))
        await nativeProbe(helper, 'ca-remove', certificate.thumbprint)
    } catch {
      cleanupErrors.push('CA removal')
    }
    if (cleanupErrors.length)
      await writeFile(join(state, 'cleanup-required'), cleanupErrors.join(', '))
    if (!failure && !cleanupErrors.length) {
      try {
        await rm(directory, { recursive: true, force: true })
        observation.cleanup = true
      } catch {
        cleanupErrors.push('private state removal')
      }
    }
    await writeFile(
      join(packageRoot, `.local/reports/${name}-requests.json`),
      JSON.stringify(web?.diagnostics() ?? []),
    )
    await writeFile(
      join(packageRoot, `.local/reports/browser-${browser}-cold.json`),
      JSON.stringify({ ...result, cleanupErrors }, null, 2),
    )
    if (failure || cleanupErrors.length)
      throw new Error(
        `${failure instanceof Error ? failure.message : 'Cold environment cleanup failed'}${cleanupErrors.length ? '; cleanup: ' + cleanupErrors.join(', ') : ''}`,
      )
  }
  return result
}
