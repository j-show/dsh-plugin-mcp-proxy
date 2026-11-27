import { expect, it } from 'vitest'
import { readFile, readdir, mkdtemp, writeFile, rm } from 'node:fs/promises'
import { execFile } from 'node:child_process'
import { promisify } from 'node:util'
import { resolve, dirname, sep } from 'node:path'
import ts from 'typescript'
it('loads dsh-plugin through ESM and CommonJS library entries', async () => {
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
  const keys = ['apply', 'Config', 'inject', 'name']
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
it('resolves dsh-plugin value declarations through both NodeNext export conditions', async () => {
  const root = resolve(import.meta.dirname, '../..'),
    pkg = JSON.parse(await readFile(resolve(root, 'package.json'), 'utf8'))
  const temporary = await mkdtemp(resolve(root, '.type-smoke-'))
  try {
    const imports = `import {apply,Config} from '${pkg.name}'; void apply; void Config;`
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
it('registers the DSH client through its default adapter without resolving browser peers eagerly', async () => {
  const root = resolve(import.meta.dirname, '../..'),
    pkg = JSON.parse(await readFile(resolve(root, 'package.json'), 'utf8'))
  const source = await readFile(resolve(root, pkg.exports['./client'].default), 'utf8')
  let registration
  new Function('window', source)({
    __ModuleLoader__: {
      load: (row) => {
        registration = row
      },
    },
  })
  expect(registration?.id).toBe(pkg.name)
  expect(typeof registration?.factory).toBe('function')
})

it('ships a self-contained dual-format declaration graph without private workspace imports', async () => {
  const dist = resolve(import.meta.dirname, '../../dist')
  const files = await readdir(dist, { recursive: true })
  const declarations = files.filter((file) => /\.d\.(mts|cts)$/.test(file))
  expect(await readFile(resolve(dist, 'index.d.mts'), 'utf8')).toContain('declare type ProxyFrame')
  for (const file of declarations) {
    const filename = resolve(dist, file),
      source = await readFile(filename, 'utf8')
    for (const item of ts.preProcessFile(source, true, true).importedFiles) {
      expect(
        item.fileName.startsWith('@jshow/'),
        `${file}: private dependency ${item.fileName}`,
      ).toBe(false)
      if (!item.fileName.startsWith('.')) continue
      expect(item.fileName, `${file}: NodeNext extension`).toMatch(/\.(mjs|cjs)$/)
      const target = resolve(
        dirname(filename),
        item.fileName.replace(/\.mjs$/, '.d.mts').replace(/\.cjs$/, '.d.cts'),
      )
      expect(target.startsWith(dist + sep), `${file}: escaping declaration import`).toBe(true)
      expect(await readFile(target, 'utf8')).toBeTypeOf('string')
    }
  }
})
