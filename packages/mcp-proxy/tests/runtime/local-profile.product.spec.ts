/** Actual native artifact lifecycle; external MCP Node is supplied by test tooling. */
import { expect, it } from 'vitest'
import { readFile } from 'node:fs/promises'
import { join } from 'node:path'
import { nativeProfile, running } from '../utils/product/profile'

it.skipIf(process.env.MCP_PROXY_PRODUCT_TESTS !== '1')(
  'runs the native background service, delivers a local file and joins MCP processes',
  async () => {
    const test = await nativeProfile(true)
    await test.command('--start')
    const status = await test.control.status()
    expect(status.ready).toBe(true)
    const catalog = await test.catalog
    await expect
      .poll(async () => (await test.control.manage({ kind: 'snapshot' })).snapshot.servers[0].state)
      .toBe('connected')
    if (!test.state.channel) throw new Error('Missing admitted native channel')
    await test.state.channel.invoke(
      {
        revision: catalog.revision,
        service: 'files',
        name: 'append',
        args: { path: 'delivered.txt', text: 'native local delivery' },
      },
      10000,
    )
    expect(await readFile(join(test.workspace, 'delivered.txt'), 'utf8')).toBe(
      'native local delivery',
    )
    const reply = await test.state.channel.invoke(
      {
        revision: catalog.revision,
        service: 'files',
        name: 'read',
        args: { path: 'delivered.txt' },
      },
      10000,
    )
    expect(JSON.stringify(reply)).toContain('native local delivery')
    expect(JSON.parse(await readFile(test.settings, 'utf8')).version).toBe(2)
    const children = await test.pids()
    await test.command('--stop')
    await expect.poll(() => running(status.pid), { timeout: 10000 }).toBe(false)
    for (const pid of children)
      await expect.poll(() => running(pid), { timeout: 10000 }).toBe(false)
  },
  300000,
)

it.skipIf(process.env.MCP_PROXY_PRODUCT_TESTS !== '1')(
  'stops native startup while remote catalog acknowledgement is pending without orphaning MCP',
  async () => {
    const test = await nativeProfile(false)
    await test.command('--start')
    await test.catalog
    const status = await test.control.status(),
      children = await test.pids()
    // Local readiness and independent remote admission are separate in managed v2.
    expect((await test.control.manage({ kind: 'snapshot' })).snapshot.servers[0].state).toBe(
      'connecting',
    )
    expect(children.some(running)).toBe(true)
    await test.command('--stop')
    await expect.poll(() => running(status.pid), { timeout: 10000 }).toBe(false)
    for (const pid of children)
      await expect.poll(() => running(pid), { timeout: 10000 }).toBe(false)
  },
  300000,
)

it.skipIf(process.env.MCP_PROXY_PRODUCT_TESTS !== '1')(
  'retains invoking-directory credential precedence in the native service',
  async () => {
    const test = await nativeProfile(true, true)
    await test.command('--start')
    await test.catalog
    const status = await test.control.status()
    expect(status.ready).toBe(true)
    await test.command('--stop')
    await expect.poll(() => running(status.pid), { timeout: 10000 }).toBe(false)
    for (const pid of await test.pids())
      await expect.poll(() => running(pid), { timeout: 10000 }).toBe(false)
  },
  300000,
)
