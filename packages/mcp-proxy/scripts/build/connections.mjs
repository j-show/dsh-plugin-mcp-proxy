/** Build-time validation of public deployment trust; no private device data. */
import { X509Certificate } from 'node:crypto'
import { z } from 'zod'
const schema = z
  .array(
    z.strictObject({
      origin: z
        .url()
        .refine((value) => new URL(value).protocol === 'https:' && new URL(value).origin === value),
      certificate: z.string().min(1).max(65536),
    }),
  )
  .max(32)
export function parseBundledConnections(input) {
  try {
    const seen = new Set()
    return schema.parse(input).map((entry) => {
      if (
        seen.has(entry.origin) ||
        !/^\s*-----BEGIN CERTIFICATE-----[A-Za-z0-9+/=\r\n]+-----END CERTIFICATE-----\s*$/.test(
          entry.certificate,
        )
      )
        throw new Error('Invalid deployment certificate')
      seen.add(entry.origin)
      return {
        origin: entry.origin,
        certificate: new X509Certificate(entry.certificate).toString().trim() + '\n',
      }
    })
  } catch {
    throw new Error('Invalid bundled connection metadata')
  }
}
