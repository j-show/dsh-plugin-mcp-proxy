/** Receipt-bound native activation against the actual artifact's verified service. */
import { copyFile, mkdir, readFile, writeFile } from 'node:fs/promises'
import { join } from 'node:path'
import { createHash } from 'node:crypto'
import { createServer } from 'node:https'
import { once } from 'node:events'
import { execFile } from 'node:child_process'
import { promisify } from 'node:util'
import { expect, it, onTestFinished } from 'vitest'
import { nativeProfile } from '../utils/product/profile'

it
  .skipIf(process.platform !== 'win32' || process.env.MCP_PROXY_PRODUCT_TESTS !== '1')
  .each([true, false])(
  'forwards once to the verified native owner without starting another GUI, accepted=%s',
  { timeout: 300000 },
  async (accepted) => {
    const test = await nativeProfile(true)
    await test.command('--start')
    await test.catalog
    await expect
      .poll(
        async () => (await test.control.manage({ kind: 'snapshot' })).snapshot.servers[0].state,
        { timeout: 15000 },
      )
      .toBe('connected')
    const original = await test.control.status(),
      directory = join(test.home, 'profiles/mcp-proxy/mcp-proxy-os')
    await mkdir(directory, { recursive: true })
    const bytes = await readFile(join(test.runtime, 'resources/mcp-proxy-uri.exe')),
      name = `mcp-proxy-${createHash('sha256').update(bytes).digest('hex').slice(0, 12)}.exe`,
      entry = join(directory, name)
    await copyFile(join(test.runtime, 'resources/mcp-proxy-uri.exe'), entry)
    await writeFile(
      join(directory, 'launcher.json'),
      JSON.stringify({
        version: 1,
        node: test.executable,
        associateArgs: `--config "${test.settings}"`,
        home: test.home,
        desktop: true,
        currentHelper: name,
        installTimeoutMs: 15000,
      }),
    )
    const ticket = 'a'.repeat(43)
    let uri = `mcp-proxy://associate/${ticket}`
    if (!accepted) {
      // An untrusted private-CA origin makes management reject the dispatched URI.
      // No account or deployment credential is sent and no global CA is installed.
      const fixtureRoot = new URL('fixtures/', import.meta.url)
      const untrusted = createServer(
        {
          cert: await readFile(new URL('native-server-cert.pem', fixtureRoot)),
          key: await readFile(new URL('native-server-key.pem', fixtureRoot)),
        },
        (_request, response) => {
          response.writeHead(409)
          response.end()
        },
      )
      untrusted.listen(0, '127.0.0.1')
      await once(untrusted, 'listening')
      onTestFinished(async () => {
        untrusted.closeAllConnections()
        await new Promise<void>((done) => untrusted.close(() => done()))
      })
      const address = untrusted.address()
      if (!address || typeof address === 'string')
        throw new Error('Expected isolated TLS refusal fixture')
      uri += `?v=2&origin=${encodeURIComponent(`https://127.0.0.1:${address.port}`)}`
    }
    const activation = promisify(execFile)(entry, [uri], {
      env: test.env,
      timeout: 25000,
      windowsHide: true,
    })
    if (accepted) {
      await activation
      await expect.poll(() => test.state.associations, { timeout: 5000 }).toBe(1)
    } else await expect(activation).rejects.toMatchObject({ code: 4 })
    expect((await test.control.status()).identity).toEqual(original.identity)
    const trace = await readFile(join(directory, name.replace('.exe', '.activation.log')), 'utf8')
    expect(trace).toContain(accepted ? 'activation-forwarded' : 'activation-rejected')
    expect(trace).not.toContain('child-spawned')
    expect(trace).not.toContain(ticket)
    await test.command('--stop')
  },
)
