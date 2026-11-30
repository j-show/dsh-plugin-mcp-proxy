# dsh-plugin-mcp-proxy

## Scope and ownership

| When changing | Read |
| --- | --- |
| DSH admission, routing, callbacks, Web UI, plugin setup or acceptance | [DSH plugin](packages/dsh-plugin/AGENTS.md) and [plugin tooling](packages/dsh-plugin/scripts/AGENTS.md) |
| Wire formats, identity, activation exports or JS compatibility vectors | [Protocol](packages/mcp-proxy-protocol/AGENTS.md) |
| Desktop UI, supervisor, service, URI activation or protected stores | [Application](packages/mcp-proxy/AGENTS.md) and [native runtime](packages/mcp-proxy/src-tauri/src/runtime/AGENTS.md) |
| Desktop resources, platform receipts, installer or browser acceptance | [Application tooling](packages/mcp-proxy/scripts/AGENTS.md) |
| Cross-package orchestration, verification or CI | [Shared orchestration](scripts/AGENTS.md) |

- The two delivery workspaces are `packages/dsh-plugin` and `packages/mcp-proxy` (npm name `jshow-mcp-proxy`). The plugin bundles the private protocol library. The native application implements the wire contract in Rust. Retired TS APIs and synthetic compatibility vectors belong in application tests.
- Package code resolves checkout files from its own package root. Repository-level orchestration owns cross-package paths and release handoffs. Each package owns all code, configuration, tests and tool helpers it imports. Never import files from root scripts or sibling packages, extend root compiler configs, or alias sibling source trees; use declared package exports and pnpm command/receipt APIs. Declare every directly used tool dependency locally. Root orchestration may call package-owned build APIs.
- Support only current parent package identities; automatic package-name migration is retired. Refuse unsupported profiles without rewriting their configuration or identity, and direct users to update their own profile explicitly.
- Never reference a consumer checkout, copy credentials, or commit generated runtimes. Depend on public versioned DSH packages.
- Keep private working data, profiles, tool registries and package reports in the owning `.local/`. Exclude `.local/` from deliverables. Exclude generated `.local`, `dist`, `lib` and `target` from source scans, fingerprints and quality checks. Keep root command logs under `logs/` and private profile logs inside the isolated environment. Clean only verified tool owners.

## Development and builds

- Use Node 22.x (>=22.19) and pnpm >=11. Keep project pnpm settings in `pnpm-workspace.yaml`. Shared orchestration uses Node and native `.mjs`. Adding a PowerShell dependency requires explicit user approval.
- Run commands from the repository root. Use [package.json](package.json) for root aliases and `pnpm -F <package> <script>` for package commands. Keep native `.mjs` CLI guards, entry-relative paths and argument forwarding. Invoke the owner’s entry directly and include package scripts in the shared no-emit script project. Keep filters, CI, README examples and release handoffs aligned with the owning manifests.
- For direct consumer builds, checks or tests, first run `pnpm build:protocol`. Root `pnpm build` cleans the workspaces and builds the protocol in `prebuild`, then runs `build:plugin` and `build:app`. Keep `build:app` forwarding to the application’s `build`, which prepares target resources and publishes the host installer and receipt.
- Root `pnpm init:local`, `pnpm clean` and `pnpm test` use sequential workspace recursion. The plugin initializer defaults to dev followed by build. The app initializer accepts no arguments or `dev` and prepares only the private development profile and resources. Stop development sessions before clean/build and preserve private identities.
- Vite library configs own their filenames, `esnext` targets and dual-format `.mjs`/`.cjs` output. Keep server settings in the server config and browser/CSS/adapter settings in the client config. Keep `.d.mts`/`.d.cts` generation in the same pipeline and preserve the exports-only library APIs. Vite and declaration compiler targets are independent. Verify emitted code on supported hosts.
- TypeScript source imports omit code extensions where the loader supports it. Keep concrete filenames in native `.mjs` imports, generated Node chunks, resource URLs and required SDK/plain-Node fixtures (including `blocked-start.mjs` importing `files.mjs`). Keep ESNext/Bundler resolution.
- The root owns JS/TS quality configuration. `pnpm check` checks package and script types without emit, then runs Oxlint and Oxfmt. Preserve import order and embedded snippets. Lint exceptions must be explained, next-line only and reported if unused.
- Put tooling regressions in the consuming package and cross-package integration in `packages/mcp-proxy/tests/integration`. Use each package’s Vitest config and `vitest run`. The app also runs Cargo. Use the package test entry for filtering and keep repository-rule suites and root Vitest dispatchers out of the workspace.

## Delivery and verification

- Build target installers on the matching OS with the root `build:app:*` scripts listed in the [README](README.md#builds-and-verification). Each platform build compiles the frontend once for its target group and writes the installer and receipt to `packages/mcp-proxy/release/<target>/`. Keep target, source identity and resource digest bound across the build. Root `build:plugin` forwards to the plugin’s `build:package` and writes directly to `packages/dsh-plugin/release/`. The plugin’s own `build` compiles to `dist/`.
- On a new machine, consult the [development guide](docs/origin/proposal.md#开发与打包) for host prerequisites and the README for current commands. Run `pnpm verify --plan` for the core plan and `pnpm verify --release --plan` for the host plan. Inspect actual step exits in `logs/verify/verification.json`. The Windows browser step must consume the release metadata from the plugin just packaged.
- After packaging, run the application’s product and installer checks with the explicit target and matching receipt. Preserve private development identities and unknown service/URI owners. Browser acceptance requires a real interactive Windows desktop, isolated DSH and Chrome/Edge profiles, verified TLS and authentication. Preserve protocol/TLS prompts and use real tray gestures. Keep test discovery, preflight, installer, product, debugger, browser and real-model evidence distinct.
- `Verify` runs automatically on `master` pushes and validates both Mac targets. Keep its manual `mac_intel_runner` override and reusable Release entry. `Check` runs `pnpm check` and `pnpm test` on other branch pushes and pull requests.
- Keep GitHub Release dispatch manual and restricted to the default branch. Publish the matching version after cross-platform verification. Summarize changes from the previous official release to the verified commit.
- Keep stable B/M requirements and acceptance criteria in [requirement.md](docs/origin/requirement.md) and design, configuration and verification records in [proposal.md](docs/origin/proposal.md). Limit `docs/` to those two files. Update the affected README, AGENTS, focused tests and acceptance records with behavior changes.
- Name Chinese READMEs README_CN.md and keep links/packaging references aligned. Use relative repository paths and configuration examples with explicit resolution bases; retain required OS tool/IPC paths, runtime canonicalization and absolute-path validation fixtures.
- Ship the same complete MIT LICENSE at root and in every workspace and deliverable. Preserve existing copyright notices, npm/Cargo MIT metadata and dependency-specific licenses.
- Do not create branches or publish releases without user instruction.
