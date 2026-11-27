// Ask the owned DSH CLI to run its normal joined shutdown on Windows.
process.on('message', (message) => {
  if (message === 'mcp-development-stop') process.emit('SIGINT')
})
process.channel?.unref()
