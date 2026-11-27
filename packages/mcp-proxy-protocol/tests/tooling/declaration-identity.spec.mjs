import { expect, it } from 'vitest'
import { mkdtemp, mkdir, readFile, writeFile, rm } from 'node:fs/promises'
import { resolve, join } from 'node:path'
import { build } from 'vite'
import ts from 'typescript'
it('preserves shared private-class identity across both entries and declaration formats', async () => {
  const directory = resolve(import.meta.dirname, '../..')
  const root = await mkdtemp(resolve(directory, 'tests/.dts-nominal-'))
  try {
    const pkg = JSON.parse(await readFile(join(directory, 'package.json'), 'utf8'))
    const config = await readFile(join(directory, 'vite.config.ts'), 'utf8')
    await writeFile(join(root, 'vite.config.ts'), config)
    await mkdir(join(root, 'src'))
    await writeFile(
      join(root, 'package.json'),
      JSON.stringify({ name: pkg.name, type: 'module', exports: pkg.exports }),
    )
    await writeFile(
      join(root, 'tsconfig.json'),
      JSON.stringify({
        compilerOptions: {
          target: 'ES2024',
          module: 'ESNext',
          moduleResolution: 'Bundler',
          strict: true,
          skipLibCheck: true,
          types: [],
          declaration: true,
          rootDir: 'src',
        },
        include: ['src/**/*.ts'],
      }),
    )
    await writeFile(
      join(root, 'src/shared.ts'),
      'export class Shared { private readonly value = 1 }',
    )
    for (const entry of ['index', 'activation'])
      await writeFile(join(root, `src/${entry}.ts`), "export {Shared} from './shared'")
    await build({
      configFile: join(root, 'vite.config.ts'),
      configLoader: 'runner',
      build: { watch: null },
    })
    const inputs = ['consumer.mts', 'consumer.cts'].map((f) => join(root, f))
    await Promise.all(
      inputs.map((f) =>
        writeFile(
          f,
          `import type {Shared as Root} from '${pkg.name}';import type {Shared as Sub} from '${pkg.name}/activation';declare const value:Root;const sub:Sub=value;const root:Root=sub;void root;`,
        ),
      ),
    )
    const program = ts.createProgram(inputs, {
      module: ts.ModuleKind.NodeNext,
      moduleResolution: ts.ModuleResolutionKind.NodeNext,
      target: ts.ScriptTarget.ES2024,
      noEmit: true,
      strict: true,
      skipLibCheck: true,
      types: [],
    })
    expect(
      ts
        .getPreEmitDiagnostics(program)
        .map((d) => ts.flattenDiagnosticMessageText(d.messageText, '\n')),
    ).toEqual([])
  } finally {
    await rm(root, { recursive: true, force: true })
  }
})
