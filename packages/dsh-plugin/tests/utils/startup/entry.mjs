/** Execute production entry points with an in-memory private-home configuration. */
import { main as initialize } from '../../../scripts/init-local/index.mjs'
import { main as start } from '../../../scripts/dev-dsh/index.mjs'
import settings from '../../../scripts/dev-dsh/config.json' with { type: 'json' }

const mode = process.argv[2]
const config = { ...settings, home: process.env.STARTUP_TEST_HOME }
if (!config.home) throw new Error('Missing startup test home')
process.argv = process.argv.slice(0, 2)
if (mode === 'init') await initialize(['dev'], config)
else if (mode === 'start') await start(config)
else throw new Error('Unknown startup test operation')
