import { beforeEach, expect, it, vi } from 'vitest'
const mocked = vi.hoisted(() => ({
  execute: vi.fn((_command, _args, _options, callback) => {
    callback(null, '', '')
    return {}
  }),
}))
vi.mock('node:child_process', () => ({ execFile: mocked.execute }))
vi.mock('node:fs/promises', () => ({
  cp: vi.fn(async () => {}),
  mkdir: vi.fn(async () => {}),
  rm: vi.fn(async () => {}),
  symlink: vi.fn(async () => {}),
}))
import { createMacDiskImage } from '../../scripts/package/mac-disk-image.mjs'
beforeEach(() => {
  mocked.execute.mockClear()
})
it('keeps normal image creation unprivileged', async () => {
  await createMacDiskImage('/owned/app', '/owned/result.dmg', '/owned')
  expect(mocked.execute.mock.calls[0]?.[0]).toBe('hdiutil')
})
