/** Desktop-only administration API; agent/MCP execution remains in the dsh profile. */
export { ManagedSettingsStore } from './runtime/settings-store'
export {
  machineControlAddress,
  requestLocalManagement,
  requestLocalStatus,
  requestLocalStop,
} from './runtime/control'
export { installWindowsUri, uninstallWindowsUri } from './runtime/windows-install'
export { installMacosUri, uninstallMacosUri } from './runtime/macos-install'
export { installPosixUri, uninstallPosixUri } from './runtime/posix-install'
export { parseLocalManagementCommand, parseLocalManagementReply } from './local/index'
export type {
  LocalDesktopSnapshot,
  LocalManagementCommand,
  LocalManagementReply,
} from './local/index'
export { parseProxyActivation } from '@jshow/mcp-proxy-protocol'
