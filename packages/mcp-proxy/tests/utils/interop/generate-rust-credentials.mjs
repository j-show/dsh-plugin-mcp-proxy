/** Public credential provider oracle. All values are synthetic fixtures. */
import {
  parseCredentialsDocument,
  renderFlatLayoutMigration,
} from '@deepseek-ai/dsh-credentials-local'
import { readFile, writeFile } from 'node:fs/promises'

const samples = [
  '',
  '# empty fixture\n',
  '{}\n',
  'null\n',
  '[]\n',
  'version: 1\n',
  'version: 1.0\nrefs: null\nrecords: null\n',
  'version: 1\nrefs: {APP_KEY: fixture, OTHER: "123"}\n',
  'version: 1\nrefs:\n  APP_KEY: |\n    fixture\n    multiline\n',
  'version: 1\nrefs: {APP_KEY: true}\n',
  'version: 1\nrefs: {APP_KEY: 123}\n',
  'version: 1\nrefs: {APP_KEY: ""}\n',
  'version: 1\nrefs: {bad-name: fixture}\n',
  'version: 1\nrefs: {APP_KEY: a, APP_KEY: b}\n',
  'version: 1\nrefs: {APP_KEY: &key fixture, OTHER: *key}\n',
  'version: 1\nrefs: {APP_KEY: !!str 123}\n',
  'version: 1\nrecords: {fixture/provider: {kind: grant, payload: {value: true, list: [1, null, fixture]}}}\n',
  'version: 1\nrecords: {fixture/provider: {kind: api-key, key: fixture, env: {APP_KEY: fixture}}}\n',
  'version: 1\nrecords: {fixture/provider: {kind: api-key}}\n',
  'version: 1\nrecords: {fixture/provider: {kind: api-key, env: null}}\n',
  'version: 1\nrecords: {fixture/provider: {kind: unknown}}\n',
  'version: 1\nrecords: {fixture/provider: {kind: grant, payload: .inf}}\n',
  'version: 1\nrecords: {fixture/provider: {kind: grant, payload: &cycle [*cycle]}}\n',
  'version: 1\nrecords: {Invalid/provider: {kind: grant, payload: null}}\n',
  'version: 1\nunknown: fixture\n',
  'version: 2\n',
  'APP_KEY: fixture\n',
  "# legacy\r\nAPP_KEY: 'unchanged' # keep\r\nOTHER: |\r\n  multi\r\n  line\r\n",
  'APP_KEY: &saved fixture\nOTHER: *saved\n',
  'APP_KEY: !!str 123\n',
  'APP_KEY: 123\n',
  '---\nAPP_KEY: fixture\n',
  'version: !!int 1\nrefs: {APP_KEY: !!str 123}\n',
  'version: 1\nrefs: {APP_KEY: !custom fixture}\n',
  'version: 1\nrefs: {APP_KEY: !custom 123}\n',
  'version: 1\nrecords: {fixture/provider: {kind: grant, payload: !!int "12"}}\n',
  'version: 1\nrecords: {fixture/provider: {kind: grant, payload: !!bool "true"}}\n',
  'version: 1\nrecords: {fixture/provider: {kind: grant, payload: !!float "1.25"}}\n',
  'version: 1\nrecords: {fixture/provider: {kind: grant, payload: !!null ""}}\n',
  'version: 1\nrecords: {fixture/provider: {kind: grant, payload: !!seq [1, true]}}\n',
  'version: 1\nrecords: {fixture/provider: {kind: grant, payload: !!map {a: 1}}}\n',
  'version: 1\nrecords: {fixture/provider: {kind: grant, payload: !!int invalid}}\n',
  'version: 1\n---\nversion: 1\n',
  'version: 1\nrefs: [unclosed\n',
  '%YAML 1.2\n---\nversion: 1\nrefs: {APP_KEY: fixture}\n',
]
const rows = samples.map((text) => {
  try {
    const { refs, records } = parseCredentialsDocument(text, 'fixture.yaml')
    return {
      text,
      accepted: true,
      refs: Object.fromEntries(refs),
      records: Object.fromEntries(records),
    }
  } catch {
    return { text, accepted: false, flatMigration: renderFlatLayoutMigration(text) ?? null }
  }
})
const file = new URL('../../fixtures/rust-credentials-v1.json', import.meta.url)
const text = JSON.stringify(rows, null, 2) + '\n'
if (process.argv.includes('--write')) await writeFile(file, text)
else if ((await readFile(file, 'utf8')) !== text)
  throw new Error('Credential compatibility vectors changed')
process.stdout.write(`Credential reference vectors verified: ${rows.length}\n`)
