import { defineConfig } from 'vite'
import dts from 'unplugin-dts/vite'
import { readFileSync } from 'node:fs'
import { isBuiltin } from 'node:module'
import { join } from 'node:path'

const root = import.meta.dirname
const pkg = JSON.parse(readFileSync(join(root, 'package.json'), 'utf8'))
const external = Object.keys({ ...pkg.dependencies, ...pkg.peerDependencies })
export default defineConfig(({ mode }) => ({
  root,
  envDir: false,
  publicDir: false,
  logLevel: 'warn',
  resolve: { conditions: ['node', 'import', 'default'] },
  plugins: [
    dts({
      tsconfigPath: join(root, 'tsconfig.json'),
      entryRoot: join(root, 'src'),
      outDirs: [
        { dir: join(root, 'dist'), moduleFormat: 'esm' },
        { dir: join(root, 'dist'), moduleFormat: 'cjs' },
      ],
      compilerOptions: { composite: false, incremental: false, tsBuildInfoFile: undefined },
      afterDiagnostic(diagnostics) {
        if (diagnostics.some((item) => item.category === 1))
          throw new Error('Declaration diagnostics failed')
      },
    }),
  ],
  build: {
    target: 'esnext',
    outDir: 'dist',
    emptyOutDir: false,
    minify: false,
    sourcemap: mode === 'development',
    modulePreload: false,
    lib: {
      entry: { index: join(root, 'src/index.ts'), activation: join(root, 'src/activation.ts') },
    },
    rolldownOptions: {
      output: [
        { format: 'es', entryFileNames: '[name].mjs', chunkFileNames: '[name]-[hash].mjs' },
        { format: 'cjs', entryFileNames: '[name].cjs', chunkFileNames: '[name]-[hash].cjs' },
      ],
      external: (id) =>
        isBuiltin(id) ||
        (!id.startsWith('@jshow/') &&
          external.some((name) => id === name || id.startsWith(name + '/'))),
    },
  },
}))
