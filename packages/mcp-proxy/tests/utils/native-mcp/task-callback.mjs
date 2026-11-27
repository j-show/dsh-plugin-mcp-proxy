/** Protocol fixture: callback outlives an intermediate task-status response. Never shipped. */
import { createInterface } from 'node:readline'
const send = (value) => process.stdout.write(JSON.stringify(value) + '\n')
let completed = false
let zeroCancelled = false
const task = () => ({
  taskId: 'fixture-task',
  status: completed ? 'completed' : 'working',
  ttl: 30000,
  createdAt: '2026-11-20T00:00:00Z',
  lastUpdatedAt: '2026-11-20T00:00:00Z',
  pollInterval: 10,
})
for await (const line of createInterface({ input: process.stdin })) {
  const message = JSON.parse(line)
  if (message.id === 0 && message.result) {
    completed = true
    continue
  }
  if (message.id === 0 && message.error?.code === -32800) {
    zeroCancelled = true
    completed = true
    continue
  }
  const result = (value) => send({ jsonrpc: '2.0', id: message.id, result: value })
  switch (message.method) {
    case 'server/discover':
      send({ jsonrpc: '2.0', id: message.id, error: { code: -32601, message: 'legacy' } })
      break
    case 'initialize':
      result({
        protocolVersion: '2025-11-25',
        serverInfo: { name: 'task-callback-fixture', version: '1' },
        capabilities: { tools: {}, tasks: {} },
      })
      break
    case 'tools/list':
      result({
        tools: [
          {
            name: 'pending',
            inputSchema: { type: 'object' },
            execution: { taskSupport: 'required' },
          },
        ],
      })
      break
    case 'tools/call':
      result({ task: task() })
      send({
        jsonrpc: '2.0',
        id: 0,
        method: 'sampling/createMessage',
        params: {
          messages: [{ role: 'user', content: { type: 'text', text: 'fixture' } }],
          maxTokens: 16,
          _meta: { 'io.modelcontextprotocol/related-task': { taskId: 'fixture-task' } },
        },
      })
      if (process.env.NATIVE_FIXTURE_CANCEL_ZERO)
        send({ jsonrpc: '2.0', method: 'notifications/cancelled', params: { requestId: 0 } })
      break
    case 'tasks/get':
      result(task())
      break
    case 'tasks/result':
      result({
        content: [
          { type: 'text', text: zeroCancelled ? 'numeric-zero-cancelled' : 'callback-completed' },
        ],
      })
      break
    case 'tasks/cancel':
      result({ ...task(), status: 'cancelled' })
      break
  }
}
