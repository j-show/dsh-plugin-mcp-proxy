/** Public test credentials only. --write creates an independent CA and a CA:false server leaf. */
import forge from 'node-forge'
import { writeFile, readFile } from 'node:fs/promises'
import { X509Certificate } from 'node:crypto'
const directory = new URL('../../runtime/fixtures/', import.meta.url)
if (process.argv.includes('--write')) {
  const rootKeys = forge.pki.rsa.generateKeyPair({ bits: 2048, e: 65537 })
  const leafKeys = forge.pki.rsa.generateKeyPair({ bits: 2048, e: 65537 })
  const ca = forge.pki.createCertificate(),
    leaf = forge.pki.createCertificate()
  for (const [cert, serial] of [
    [ca, '01'],
    [leaf, '02'],
  ]) {
    cert.serialNumber = serial
    cert.validity.notBefore = new Date('2026-11-01T00:00:00Z')
    cert.validity.notAfter = new Date('2126-11-01T00:00:00Z')
  }
  ca.publicKey = rootKeys.publicKey
  ca.setSubject([{ name: 'commonName', value: 'Native MCP public test CA' }])
  ca.setIssuer(ca.subject.attributes)
  ca.setExtensions([
    { name: 'basicConstraints', critical: true, cA: true, pathLenConstraint: 0 },
    { name: 'keyUsage', critical: true, keyCertSign: true, cRLSign: true },
  ])
  ca.sign(rootKeys.privateKey, forge.md.sha256.create())
  leaf.publicKey = leafKeys.publicKey
  leaf.setSubject([{ name: 'commonName', value: 'localhost' }])
  leaf.setIssuer(ca.subject.attributes)
  leaf.setExtensions([
    { name: 'basicConstraints', critical: true, cA: false },
    { name: 'keyUsage', critical: true, digitalSignature: true, keyEncipherment: true },
    { name: 'extKeyUsage', serverAuth: true },
    {
      name: 'subjectAltName',
      altNames: [
        { type: 2, value: 'localhost' },
        { type: 7, ip: '127.0.0.1' },
        { type: 7, ip: '::1' },
      ],
    },
  ])
  leaf.sign(rootKeys.privateKey, forge.md.sha256.create())
  await writeFile(new URL('native-ca.pem', directory), forge.pki.certificateToPem(ca))
  await writeFile(new URL('native-server-cert.pem', directory), forge.pki.certificateToPem(leaf))
  await writeFile(
    new URL('native-server-key.pem', directory),
    forge.pki.privateKeyToPem(leafKeys.privateKey),
  )
}
const ca = new X509Certificate(await readFile(new URL('native-ca.pem', directory)))
const leaf = new X509Certificate(await readFile(new URL('native-server-cert.pem', directory)))
if (!ca.ca || leaf.ca || leaf.checkIP('127.0.0.1') !== '127.0.0.1' || !leaf.verify(ca.publicKey))
  throw new Error('Invalid public native TLS fixture')
process.stdout.write('Native TLS public CA and server leaf verified\n')
