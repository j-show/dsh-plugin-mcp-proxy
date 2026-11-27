import { expect, it } from 'vitest'
import { readFile, readdir, mkdtemp, writeFile, rm } from 'node:fs/promises'
import { execFile } from 'node:child_process'
import { promisify } from 'node:util'
import { resolve } from 'node:path'
import ts from 'typescript'
it('loads mcp-proxy-protocol through ESM and CommonJS library entries', async () => {
  const root = resolve(import.meta.dirname, '../..'),
    pkg = JSON.parse(await readFile(resolve(root, 'package.json'), 'utf8'))
  const entry = pkg.exports['.']
  expect(entry.import.default).toBe('./dist/index.mjs')
  expect(pkg.type).toBe('module')
  for (const field of ['main', 'types', 'module']) expect(pkg[field]).toBeUndefined()
  expect(entry.import.default).toMatch(/\.mjs$/)
  expect(entry.import.types).toMatch(/\.d\.mts$/)
  expect(entry.require.types).toMatch(/\.d\.cts$/)
  expect(entry.require.default).toMatch(/\.cjs$/)
  expect(
    (await readdir(resolve(root, 'dist'))).filter(
      (name) => /\.(?:js|d\.ts)$/.test(name) && name !== 'client.browser.js',
    ),
  ).toEqual([])
  const keys = ['decodeFrame', 'ProxyIdentity', 'parseProxyActivation']
  const source = `import {createRequire} from 'node:module'; const esm=await import(${JSON.stringify(pkg.name)}); const cjs=createRequire(import.meta.url)(${JSON.stringify(pkg.name)}); console.log(JSON.stringify(${JSON.stringify(keys)}.map(key=>[key,typeof esm[key],typeof cjs[key]])));`
  const { stdout } = await promisify(execFile)(
    process.execPath,
    ['--input-type=module', '-e', source],
    { cwd: root, windowsHide: true },
  )
  for (const [, esm, cjs] of JSON.parse(stdout)) {
    expect(esm).not.toBe('undefined')
    expect(cjs).toBe(esm)
  }
})
it('resolves mcp-proxy-protocol value declarations through both NodeNext export conditions', async () => {
  const root = resolve(import.meta.dirname, '../..'),
    pkg = JSON.parse(await readFile(resolve(root, 'package.json'), 'utf8'))
  const temporary = await mkdtemp(resolve(root, '.type-smoke-'))
  try {
    const imports = `import {ProxyIdentity} from '${pkg.name}'; import {parseProxyActivation} from '${pkg.name}/activation'; import type {ProxyActivation as RootActivation} from '${pkg.name}'; import type {ProxyActivation as SubActivation} from '${pkg.name}/activation'; declare const sub:SubActivation; const root:RootActivation=sub; const roundtrip:SubActivation=root; type IsAny<T>=0 extends (1 & T)?true:false; const concrete:IsAny<RootActivation['requestId']>=false; void concrete; void roundtrip; void ProxyIdentity; void parseProxyActivation;`
    const files = ['consumer.mts', 'consumer.cts'].map((name) => resolve(temporary, name))
    await Promise.all(files.map((file) => writeFile(file, imports)))
    const program = ts.createProgram(files, {
      module: ts.ModuleKind.NodeNext,
      moduleResolution: ts.ModuleResolutionKind.NodeNext,
      target: ts.ScriptTarget.ES2024,
      noEmit: true,
      skipLibCheck: true,
      types: [],
    })
    expect(
      ts
        .getPreEmitDiagnostics(program)
        .map((row) => ts.flattenDiagnosticMessageText(row.messageText, '\n')),
    ).toEqual([])
  } finally {
    await rm(temporary, { recursive: true, force: true })
  }
})
