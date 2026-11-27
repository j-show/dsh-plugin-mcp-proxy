import { createTauriBridge } from './tauri-bridge'
window.mcpProxy = await createTauriBridge()
await import('./renderer')
