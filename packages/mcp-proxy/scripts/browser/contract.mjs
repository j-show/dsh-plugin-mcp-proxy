import { createHash } from 'node:crypto'
import { win32 } from 'node:path'

export function assertDesktopPreflight(p) {
  if (p.uriOccupied) throw new Error('Existing mcp-proxy URI owner; do not replace it')
  assertStartupPreflight(p)
}
/** Cold Web startup does not register a URI or launch the desktop product. */
export function assertStartupPreflight(p) {
  if (p.platform !== 'win32') throw new Error('Browser desktop E2E requires Windows')
  if (!p.interactive) throw new Error('An interactive input desktop is required')
  if (!p.tray) throw new Error('A real Explorer tray is required')
  if (!p.chrome || !p.edge) throw new Error('Both Chrome and Edge are required')
}
export const coldEnvironments = 3,
  coldBootsPerEnvironment = 3
export function requireColdStartupMatrix(value) {
  if (!Array.isArray(value) || value.length !== 2)
    throw new Error('Both cold browser matrices must execute')
  for (const browser of ['chrome', 'edge']) {
    const rows = value.filter((row) => row?.browser === browser)
    if (rows.length !== 1 || rows[0].environments?.length !== coldEnvironments)
      throw new Error(`Incomplete ${browser} cold environments`)
    const profiles = new Set()
    for (const [index, environment] of rows[0].environments.entries()) {
      if (
        environment.index !== index ||
        environment.cleanup !== true ||
        environment.boots?.length !== coldBootsPerEnvironment
      )
        throw new Error('Incomplete cold environment cleanup')
      for (const [boot, observation] of environment.boots.entries()) {
        if (
          observation.index !== boot ||
          observation.cleanup !== true ||
          typeof observation.profile !== 'string' ||
          profiles.has(observation.profile)
        )
          throw new Error('Incomplete or reused cold browser boot')
        profiles.add(observation.profile)
      }
    }
  }
}
export function uniqueTarget(rows) {
  if (rows.length !== 1 || !rows[0]?.owned)
    throw new Error('Expected exactly one owned native UI target')
  return rows[0]
}
export function ownedCertificate(thumb, receipt) {
  return /^[A-F0-9]{40}$/.test(thumb) && receipt.added && receipt.thumbprint === thumb
}
export function matchesWindowsUriContext(receipt, home, localAppData) {
  // The native v1 receipt hashes PathBuf::join("profiles/mcp-proxy") as written.
  const profile = win32.join(home, 'profiles') + '/mcp-proxy'
  const owner = createHash('sha256').update(profile.toLowerCase()).digest('hex')
  return receipt?.owner === owner && receipt.localAppData === localAppData
}
export const desktopScenarios = [
  'pair',
  'hide',
  'trayRestore',
  'secondLaunch',
  'reconnect',
  'trayExit',
  'cleanup',
]
/** Negotiation can retire a startup child; never attach an exited/reused marker to an unrelated process. */
export function activeMcpIdentities(markers, tree, running) {
  const selected = []
  for (const pid of new Set(markers)) {
    const identity = tree.find((row) => row.pid === pid)
    if (identity) selected.push(identity)
    else if (running(pid))
      throw new Error('Cannot attribute a live MCP marker PID to the owned service')
  }
  if (!selected.length) throw new Error('No live test MCP belongs to the GUI service')
  return selected
}
export function requireBrowserMatrix(value) {
  if (!Array.isArray(value) || value.length !== 2)
    throw new Error('Both browser matrices must execute')
  for (const browser of ['chrome', 'edge']) {
    const matches = value.filter((row) => row?.browser === browser)
    if (matches.length !== 1 || !desktopScenarios.every((s) => matches[0].scenarios?.[s] === true))
      throw new Error(`Incomplete ${browser} desktop matrix`)
    const guards = matches[0].guards
    if (
      guards?.webDocumentRejected !== true ||
      guards?.trayOcclusionRefused !== true ||
      !Number.isSafeInteger(guards?.ancestorLimit) ||
      guards.ancestorLimit < 1 ||
      !Number.isSafeInteger(guards?.documentDepth) ||
      guards.documentDepth <= guards.ancestorLimit
    )
      throw new Error(`Incomplete ${browser} native safety guards`)
  }
}
