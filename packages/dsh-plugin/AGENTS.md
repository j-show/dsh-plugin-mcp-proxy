# @jshow/dsh-plugin-mcp-proxy

- Own package metadata/build/output and consumed-tool regressions under tests/tooling. Discover .spec.mjs alongside TypeScript tests; do not test unrelated workspaces or recreate a root script suite.
- Keep vitest.config.ts independent of root/shared test configuration. Own discovery, timeouts and worker settings here; resolve declared dependencies through their public package exports, without sibling source aliases. Pass filters through this package test command.
- Preserve cancellation, per-DSH routing, TLS validation and file ownership checks.
- Own unplugin-dts options in vite.server.config.ts. Bundle the single server declaration entry with API Extractor and bundledPackages for the public protocol dependency; never leave private workspace imports or include sibling source roots. Protocol owns its separate unbundled multi-entry declaration graph.
- Update the package README and focused tests with behavior changes.
- Follow repository-root docs/origin/requirement.md and docs/origin/proposal.md. Record persistence, SDK and product-validation gaps in the verification section of the proposal; known event names alone do not establish complete history recovery.
- Keep host/agent/browser/ui as ordinary source directories with relative imports and direct Cordis plugin composition. Preserve dependency startup order, joined disposal and rollback on activation failure; only server and browser entries are built.
- Browser E2E may observe connection phase attributes but must not call controllers or fabricate pairing state in place of real user gestures and the OS handler.

- Keep the package root and `./client` as its exports. Preserve `client.browser.js` as the client default and keep `cordis.patch.yml` discoverable through DSH bundle metadata. Reject nested `@jshow` workspaces and `jshow-mcp-proxy` in the archive.
- For changes to watchers, initialization, packaging or installation, follow [plugin tooling](scripts/AGENTS.md). Package tools and tests resolve their inputs from this checkout. Private profiles, keys and process records stay in the package `.local/`.
- Keep test-only utilities and static fixtures under tests/utils (host/, ui/ and tooling/). Runtime/build/install/cleanup scripts must not import test utilities; check indirect and dynamic callers before classifying a helper as test-only.

## Isolated acceptance

- Both suites run separately from `pnpm test`. Use `tests/utils/acceptance.mjs` to lock and reset only the current suite’s owned workspace under `.local/acceptance/{installer,startup}/`. Keep its latest private logs, keys and success report there.
- `test:installer` consumes the packaged release using `tests/utils/install`. Verify first and repeated install, preserved configuration, active unrelated patches and authenticated HTTPS. Use package-local TLS/proxy helpers, record release hashes and join owned processes.
- `test:startup` exercises production initialization and startup with an in-memory configuration. Check hashes of the original home and fixed config, verify TLS/authentication and preservation across both starts, join owned processes and verify ports are released before writing the success report.
