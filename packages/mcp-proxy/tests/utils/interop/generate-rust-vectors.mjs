/** Deterministic public compatibility vectors from the manually built TS protocol API. */
import { createHash, createPrivateKey } from 'node:crypto'
import { mkdir, readFile, writeFile } from 'node:fs/promises'
import {
  ProxyIdentity,
  catalogFingerprint,
  decodeFrame,
  parseProxyActivation,
  pairingChallenge,
  verifyRegistration,
} from '@jshow/mcp-proxy-protocol'

const origin = 'https://dsh.example.test'
// Public test seed 0..31, never an installation credential; no private key is written to disk.
const seed = Buffer.from(Array.from({ length: 32 }, (_, index) => index))
const key = createPrivateKey({
  key: Buffer.concat([Buffer.from('302e020100300506032b657004220420', 'hex'), seed]),
  format: 'der',
  type: 'pkcs8',
})
const privatePem = key.export({ format: 'pem', type: 'pkcs8' }).toString()
const identity = ProxyIdentity.restore(privatePem)
const challenge = { v: 1, kind: 'challenge', origin, generation: 'generation:1', nonce: 'nonce_1' }
const registration = identity.registration(challenge, origin)
if (verifyRegistration(registration, challenge) !== identity.endpointId)
  throw new Error('TS reference proof did not verify')
const catalog = {
  v: 1,
  kind: 'catalog',
  revision: 'r:1',
  services: [
    {
      service: 'files',
      incarnation: 'inc:1',
      directory: '/workspace',
      roots: ['file:///workspace'],
      serverInfo: { name: 'fixture' },
    },
  ],
  tools: [
    {
      service: 'files',
      name: 'read',
      inputSchema: { type: 'object', properties: {} },
      _meta: {
        '😀': 1,
        '\ue000': 2,
        10: 3,
        2: 4,
        '\u2028': '中文\nquote"',
        tiny: 1e-7,
        boundary: 1e-6,
        huge: 1e21,
        zero: -0,
        fractional: 1.25,
      },
    },
  ],
}
const frames = [
  challenge,
  registration,
  { v: 1, kind: 'ready', endpointId: identity.endpointId, generation: 'g1' },
  catalog,
  { v: 1, kind: 'catalog-accepted', revision: 'r1' },
  ...['invalid-catalog', 'conflict', 'unavailable'].map((code) => ({
    v: 1,
    kind: 'catalog-rejected',
    revision: 'r1',
    code,
  })),
  {
    v: 1,
    kind: 'invoke',
    id: 'i1',
    generation: 'g1',
    revision: 'r1',
    service: 'files',
    name: 'read',
    args: { path: '中文😀' },
    timeoutMs: 2147483647,
  },
  {
    v: 1,
    kind: 'result',
    id: 'i1',
    generation: 'g1',
    result: {
      content: [{ type: 'text', text: 'hello' }],
      structuredContent: null,
      isError: false,
      _meta: {},
      extension: [1, true],
    },
  },
  ...['unavailable', 'failed', 'unknown', 'cancelled'].map((code) => ({
    v: 1,
    kind: 'failure',
    id: 'i1',
    generation: 'g1',
    code,
    message: '',
  })),
  { v: 1, kind: 'cancel', id: 'i1', generation: 'g1' },
  ...['sampling', 'elicitation'].map((method) => ({
    v: 1,
    kind: 'callback',
    id: 'c1',
    parent: 'i1',
    generation: 'g1',
    method,
    params: {},
  })),
  { v: 1, kind: 'callback-cancel', id: 'c1', parent: 'i1', generation: 'g1' },
  { v: 1, kind: 'callback-result', id: 'c1', parent: 'i1', generation: 'g1', response: {} },
  ...['failed', 'cancelled', 'expired', 'unsupported', 'unknown'].map((code) => ({
    v: 1,
    kind: 'callback-failure',
    id: 'c1',
    parent: 'i1',
    generation: 'g1',
    code,
  })),
  { v: 1, kind: 'association', requestId: 'a1' },
  { v: 1, kind: 'ping' },
  { v: 1, kind: 'pong' },
]
frames.push(
  { ...challenge, origin: ' \thttps://dsh.example.test\r\n ' },
  { ...challenge, origin: '\ufeffhttps://dsh.example.test' },
  { ...catalog, services: [{ service: 'files', roots: [' \tfile:///workspace\r\n '] }] },
)
const candidates = frames.flatMap((frame) => [frame, { ...frame, unexpected: 'reject' }])
candidates.push(
  { ...frames[8], timeoutMs: 0 },
  { ...frames[8], timeoutMs: 1.5 },
  { ...frames[8], args: [] },
  { ...frames[8], service: 'bad/service' },
  { ...catalog, services: [catalog.services[0], catalog.services[0]] },
  { ...catalog, tools: [catalog.tools[0], catalog.tools[0]] },
  { ...catalog, services: [] },
  { ...catalog, tools: [{ ...catalog.tools[0], inputSchema: [] }] },
  { ...challenge, origin: 'not a URL' },
  { ...challenge, nonce: 'bad nonce' },
  { ...challenge, generation: 'x'.repeat(129) },
  { ...frames[9], result: { content: [null] } },
  { ...frames[9], result: { content: [], isError: null } },
)
const raw = candidates.map((value) => JSON.stringify(value))
raw.push(
  '{bad JSON',
  '{"v":1.0,"kind":"ping"}',
  '{"v":2,"kind":"ping"}',
  '{"v":1,"kind":"ping","kind":"pong"}',
)

raw.push(
  '',
  ' ',
  '[]',
  'null',
  'false',
  '0',
  '{"v":1,"kind":"ping",}',
  '{"v":1 "kind":"ping"}',
  '{"v":01,"kind":"ping"}',
  '{"v":1e400,"kind":"ping"}',
  '{"v":1,"kind":"ping"} false',
  '{"v":1,"kind":"ping","kind":"unknown"}',
  '{"v":1,"kind":"p\\u0069ng"}',
)
for (const number of [
  '-0',
  '9007199254740993',
  '18446744073709551615',
  '1e-400',
  '1.2345678901234568e+300',
])
  raw.push(
    '{"v":1,"kind":"invoke","id":"i","generation":"g","revision":"r","service":"s","name":"n","args":{"number":' +
      number +
      '},"timeoutMs":1}',
  )
const admission = raw.map((json) => {
  try {
    return { json, maxBytes: 1048576, accepted: true, value: decodeFrame(json, 1048576) }
  } catch {
    return { json, maxBytes: 1048576, accepted: false }
  }
})
const unicode = JSON.stringify({
  v: 1,
  kind: 'failure',
  id: 'i',
  generation: 'g',
  code: 'failed',
  message: '😀中文',
})
for (const maxBytes of [0, Buffer.byteLength(unicode) - 1, Buffer.byteLength(unicode)]) {
  try {
    admission.push({
      json: unicode,
      maxBytes,
      accepted: true,
      value: decodeFrame(unicode, maxBytes),
    })
  } catch {
    admission.push({ json: unicode, maxBytes, accepted: false })
  }
}
const vectors = {
  version: 1,
  note: 'Public test data. Deterministic seed 0..31 is test-only; private keys are generated in memory, never stored.',
  identity: {
    challenge,
    registration,
    privatePemSha256: createHash('sha256').update(privatePem).digest('hex'),
  },
  catalogs: [{ value: catalog, fingerprint: catalogFingerprint(catalog) }],
  admission,
  pairing: pairingChallenge(origin, 'A'.repeat(43)),
  activation: [
    'mcp-proxy://associate/' + 'A'.repeat(43),
    'mcp-proxy://associate/' + 'A'.repeat(43) + '?v=2&origin=https%3A%2F%2Fdsh.example.test',
    'mcp-proxy://associate/' + 'A'.repeat(43) + '?v=2&origin=http%3A%2F%2Fdsh.example.test',
    'mcp-proxy://associate:8080/' + 'A'.repeat(43),
    'mcp-proxy://ASSOCIATE/' + 'A'.repeat(43),
    'mcp-proxy://user@associate/' + 'A'.repeat(43),
    'mcp-proxy://associate/' + 'A'.repeat(43) + '#secret',
    'mcp-proxy://associate/' + 'A'.repeat(43) + '?v=2&v=2&origin=https%3A%2F%2Fdsh.example.test',
    'mcp-proxy://associate/' + 'A'.repeat(43) + '?v=2&origin=https%3A%2F%2Fdsh.example.test%3A443',
    'mcp-proxy://associate/invalid',
  ].map((uri) => {
    try {
      return { uri, accepted: true, value: parseProxyActivation(uri) }
    } catch {
      return { uri, accepted: false }
    }
  }),
}

const canonical = (value) =>
  JSON.stringify(value, (_key, item) =>
    item && typeof item === 'object' && !Array.isArray(item)
      ? Object.fromEntries(Object.entries(item).sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0)))
      : item,
  )
const edges = [
  '{"v":1,"kind":"failure","id":"i","generation":"g","code":"failed","message":"\\ud800"}',
  '{"v":1,"kind":"result","id":"i","generation":"g","result":{"content":[{"text":"\\udfff"}]}}',
  '{"v":1,"kind":"invoke","id":"i","generation":"g","revision":"r","service":"s","name":"n","args":{"__proto__":{"removed":1}},"timeoutMs":1}',
  '{"v":1,"kind":"catalog","revision":"r","services":[{"service":"s"}],"tools":[{"service":"s","name":"n","inputSchema":{"properties":{"__proto__":{"type":"string"}}}}]}',
  '{"v":1,"kind":"ping","__proto__":{}}',
  JSON.stringify({
    v: 1,
    kind: 'invoke',
    id: 'i',
    generation: 'g',
    revision: 'r',
    service: 's',
    name: 'n',
    args: { a: Array.from({ length: 140 }).reduce((item) => [item], 1) },
    timeoutMs: 1,
  }),
]
for (const json of edges) {
  try {
    const value = decodeFrame(json, 1048576)
    admission.push({ json, maxBytes: 1048576, accepted: true, expectedCanonical: canonical(value) })
  } catch {
    admission.push({ json, maxBytes: 1048576, accepted: false })
  }
}
const file = new URL('../../fixtures/rust-runtime-v1.json', import.meta.url)
const text = JSON.stringify(vectors, null, 2) + '\n'
if (process.argv.includes('--write')) {
  await mkdir(new URL('../../fixtures/', import.meta.url), { recursive: true })
  await writeFile(file, text)
} else if ((await readFile(file, 'utf8')) !== text)
  throw new Error(
    'Rust compatibility vectors differ from the current built TS API; rebuild protocol and inspect the contract before updating them',
  )
process.stdout.write(`Protocol reference vectors verified: ${admission.length} admission cases\n`)
