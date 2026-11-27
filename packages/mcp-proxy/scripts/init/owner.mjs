import { sep } from 'node:path'

// v1 markers recorded the checkout. Verify its recorded spelling without accessing its directory.
export function matchesPackageOwner(recorded, packageRoot) {
  return (
    recorded === packageRoot ||
    (typeof recorded === 'string' && [recorded, 'packages', 'mcp-proxy'].join(sep) === packageRoot)
  )
}

export function isEnvironmentOwner(marker, packageRoot) {
  return marker?.version === 1 && matchesPackageOwner(marker.repository, packageRoot)
}
