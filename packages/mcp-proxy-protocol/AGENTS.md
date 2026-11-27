# @jshow/mcp-proxy-protocol

- Own package metadata/build/output and consumed-tool regressions under tests/tooling. Discover .spec.mjs alongside TypeScript tests; do not test unrelated workspaces or recreate a root script suite.
- Keep vitest.config.ts independent of root/shared test configuration. Own discovery, timeouts and worker settings here; resolve declared dependencies through their public package exports, without sibling source aliases. Pass filters through this package test command.
- `pnpm build` invokes `vite build` with the default loader. `pnpm clean` and root type checks are separate commands. Keep the single JS/declaration pipeline and explicit protocol preparation for direct consumers. The protocol has no dev or watch command.
- Preserve the root and `./activation` exports. The plugin bundles them, and application interoperability tests use them as a reference for the native Rust implementation. Keep the protocol private and independent of both delivery packages.
- Preserve cancellation, per-DSH routing, TLS validation and file ownership checks.
- Own unplugin-dts options in vite.config.ts. Keep declarations unbundled so root/activation entries share the same nominal types; emit both formats from local source only. Consumers may bundle this package through its public exports.
- Update the package README and focused tests with behavior changes.
- For changes to dist cleanup follow [protocol tooling](scripts/AGENTS.md). Keep test-only setup in `tests/utils/tooling`.
