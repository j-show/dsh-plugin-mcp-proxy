/** Local MCP discovery and execution for the MCP proxy runtime. */
export { resolveLocalServices } from './config'
export type { LocalServiceConfig } from './config'
export { LocalMcpPool } from './pool'
export type { LocalStartupPolicy } from './pool'
export type { LocalOptions } from './drivers'
export type { LocalClientRequest, LocalClientRequestHandler } from './callbacks'
export { attachLocalProxy } from './channel'
export type { LocalProxyScope } from './channel'
export { readMcpProxySettings } from './settings'
export type { McpProxySettings } from './settings'
export { LocalInvocationRoutes } from './routing'
export type { LocalDshOwner } from './routing'
export { parseManagedMcpSettings } from './managed-settings'
export type { ManagedMcpSettings, LocalDshSettings } from './managed-settings'
export { parseLocalManagementCommand, parseLocalManagementReply } from './management'
export type {
  LocalManagementCommand,
  LocalManagementReply,
  LocalDesktopSnapshot,
} from './management'
