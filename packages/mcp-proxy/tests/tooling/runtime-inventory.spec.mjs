import { createTestDirectory } from '../../scripts/acceptance/workspace.mjs'
import { expect, it, onTestFinished } from 'vitest'
import { mkdtemp, mkdir, writeFile, readFile, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { writeRuntimeInventory, verifyDesktopRuntime } from '../../scripts/runtime/inventory.mjs'
import { nativeSourceDigest } from '../../scripts/build/native-source.mjs'
it('qualifies the exact runtime without repairing altered or extra files', async () => {
  const root = await mkdtemp(join(tmpdir(), 'mcp-inventory-'))
  onTestFinished(() => rm(root, { recursive: true, force: true }))
  const resources = join(root, 'resources')
  await mkdir(resources)
  await writeFile(join(resources, 'mcp-proxy-uri.exe'), 'original')
  await writeRuntimeInventory(resources, 'win32', 'x64', 'x86_64-pc-windows-msvc')
  const inventory = JSON.parse(await readFile(join(resources, 'mcp-runtime.json'), 'utf8'))
  expect(inventory).toMatchObject({ version: 2, backend: 'rust', target: 'x86_64-pc-windows-msvc' })
  expect(inventory).not.toHaveProperty('nodeVersion')
  await expect(verifyDesktopRuntime(root)).resolves.toBeUndefined()
  await writeFile(join(resources, 'mcp-proxy-uri.exe'), 'changed')
  await expect(verifyDesktopRuntime(root)).rejects.toThrow('hash mismatch')
  expect(await readFile(join(resources, 'mcp-proxy-uri.exe'), 'utf8')).toBe('changed')
  await writeFile(join(resources, 'mcp-proxy-uri.exe'), 'original')
  await writeFile(join(resources, 'unexpected.node'), 'extra')
  await expect(verifyDesktopRuntime(root)).rejects.toThrow('file set')
})
it('binds native code and Cargo inputs without treating instructions as executable source', async () => {
  const root = await createTestDirectory(join(import.meta.dirname, '../..'), 'test-native-source')
  onTestFinished(() => rm(root, { recursive: true, force: true }))
  const native = join(root, 'src-tauri')
  await mkdir(join(native, 'src'), { recursive: true })
  for (const name of ['Cargo.toml', 'Cargo.lock', 'build.rs', 'tauri.conf.json'])
    await writeFile(join(native, name), 'fixture')
  await writeFile(join(native, 'src/main.rs'), 'fn main() {}')
  const before = await nativeSourceDigest(root)
  await writeFile(join(native, 'src/AGENTS.md'), 'documentation')
  expect(await nativeSourceDigest(root)).toBe(before)
  await writeFile(join(native, 'src/main.rs'), 'fn main() { panic!() }')
  expect(await nativeSourceDigest(root)).not.toBe(before)
})
it('refuses legacy Node resources and mismatched native target inventories', async () => {
  const root = await mkdtemp(join(tmpdir(), 'mcp-native-inventory-'))
  onTestFinished(() => rm(root, { recursive: true, force: true }))
  const resources = join(root, 'resources')
  await mkdir(join(resources, 'dsh/runtime'), { recursive: true })
  await writeFile(join(resources, 'dsh/runtime/node.exe'), 'forbidden')
  await expect(
    writeRuntimeInventory(resources, 'win32', 'x64', 'x86_64-pc-windows-msvc'),
  ).rejects.toThrow('native resource')
  await rm(join(resources, 'dsh'), { recursive: true })
  await writeFile(join(resources, 'mcp-proxy-uri.exe'), 'helper')
  await expect(
    writeRuntimeInventory(resources, 'win32', 'ia32', 'x86_64-pc-windows-msvc'),
  ).rejects.toThrow('target')
})
