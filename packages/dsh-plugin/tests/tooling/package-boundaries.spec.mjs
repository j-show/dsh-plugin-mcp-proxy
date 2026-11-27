import { expect, it } from 'vitest'
import { readFile } from 'node:fs/promises'
import { dirname, isAbsolute, relative, resolve, sep } from 'node:path'
import ts from 'typescript'

it('keeps file imports and entry-relative paths inside the owning package', async () => {
  const directory = resolve(import.meta.dirname, '../..')
  const files = ts.sys.readDirectory(
    directory,
    ['.ts', '.tsx', '.mjs'],
    [
      'dist',
      'lib',
      'release',
      'src-tauri',
      '.local',
      '**/.dts-nominal-*/**',
      '**/.typecheck-*/**',
      '**/.type-smoke-*/**',
    ],
    ['**/*'],
  )
  const violations = []
  for (const file of files) {
    const name = relative(directory, file).replaceAll('\\', '/')
    const ast = ts.createSourceFile(
      file,
      await readFile(file, 'utf8'),
      ts.ScriptTarget.Latest,
      true,
    )
    function visit(node) {
      const specifier =
        ts.isImportDeclaration(node) || ts.isExportDeclaration(node)
          ? node.moduleSpecifier
          : ts.isImportTypeNode(node) && ts.isLiteralTypeNode(node.argument)
            ? node.argument.literal
            : ts.isCallExpression(node) && node.expression.kind === ts.SyntaxKind.ImportKeyword
              ? node.arguments[0]
              : undefined
      if (specifier && ts.isStringLiteralLike(specifier)) {
        const spec = specifier.text
        const target = relative(directory, resolve(dirname(file), spec))
        if (
          spec.startsWith('file:') ||
          isAbsolute(spec) ||
          (spec.startsWith('.') && (target === '..' || target.startsWith('..' + sep)))
        )
          violations.push(`${name}: ${spec}`)
      }
      const args =
        ts.isCallExpression(node) || ts.isNewExpression(node) ? node.arguments : undefined
      if (args && args.length >= 2) {
        const [first, second] = args
        const callee = node.expression.getText(ast)
        const dirRelative =
          ['resolve', 'join'].includes(callee) && first.getText(ast) === 'import.meta.dirname'
        const urlRelative = callee === 'URL' && second.getText(ast) === 'import.meta.url'
        const literal = dirRelative ? second : urlRelative ? first : undefined
        if (literal && ts.isStringLiteralLike(literal)) {
          const target = relative(directory, resolve(dirname(file), literal.text))
          if (target === '..' || target.startsWith('..' + sep) || isAbsolute(target))
            violations.push(name + ': ' + literal.text)
        }
      }
      ts.forEachChild(node, visit)
    }
    visit(ast)
  }
  expect(violations).toEqual([])
})
