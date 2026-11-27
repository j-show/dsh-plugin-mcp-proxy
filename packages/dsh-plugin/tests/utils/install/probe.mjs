/** Resolve installed modules in a fresh process after pnpm replaces package links. */
import { createRequire } from 'node:module'
import { readFile, realpath } from 'node:fs/promises'
import { join, dirname } from 'node:path'
import { pathToFileURL } from 'node:url'
import { createHash } from 'node:crypto'
const root = process.argv[2]
const require = createRequire(join(root, 'package.json'))
const anchor = require.resolve('@deepseek-ai/dsh/package.json')
const fromCli = createRequire(anchor)
const metadata = JSON.parse(await readFile(anchor, 'utf8'))
const sessionEntry = await realpath(fromCli.resolve('@deepseek-ai/dsh-session'))
const session = await import(pathToFileURL(sessionEntry).href)
const otherEntry = await realpath(require.resolve('@deepseek-ai/dsh-win32-process'))
const source = await readFile(otherEntry, 'utf8')
console.log(
  JSON.stringify({
    cli: await realpath(join(dirname(anchor), metadata.bin.dsh)),
    sessionEntry,
    otherEntry,
    events: [...session.KNOWN_SESSION_EVENT_TYPES]
      .filter((name) => name.startsWith('mcp-proxy/'))
      .sort(),
    otherHash: createHash('sha256').update(source).digest('hex'),
    win32Patched: source.includes('const STARTUPINFOW_BYTES = process.arch === "ia32" ? 68 : 104;'),
  }),
)
