# DSH server plugin

This is the single public server entry. Its private modules provide authenticated endpoint admission, per-Turn tool binding, browser association and the Web connection UI. The archive bundles them with the shared protocol, so they require no separate publication.
The plugin consumes `@jshow/mcp-proxy-protocol` through its public exports.

The server configuration is `vite.server.config.ts`; browser configuration is `vite.client.config.ts`. Tooling tests load these package-owned configurations directly. Vite builds ESM (`.mjs` / `.d.mts`) and CommonJS (`.cjs` / `.d.cts`). Entry and type resolution use only `exports`; `main`, top-level `types` and `module` are omitted. Keep `type: module` for the TypeScript source project. Only the root server API and `./client` are exported. The client has `.mjs`/`.cjs` files; its default condition retains `client.browser.js`, the factory adapter required by DSH browser discovery. `cordis.patch.yml` remains in the archive and is discovered through DSH metadata, without a package subpath export. Package metadata is not a public API.

## Development

Run `pnpm build:protocol` from the repository root before building the plugin or checking workspace types. From `packages/dsh-plugin` use these entries.

```sh
pnpm init:local dev
pnpm dev
```

The workspace name is `@jshow/dsh-plugin-mcp-proxy`. `scripts/dev.mjs` runs `build:server` and `build:client` concurrently with `--watch --mode development --logLevel info`. Once each watcher reports both ESM and CommonJS completion, it starts `dev:dsh`. Either build task can also run on its own as a one-shot build. Package `pnpm build` runs them sequentially. Stop dev before `clean` or `build`.

`dev:dsh` serves https://localhost:3444 through a local TLS proxy to DSH at 127.0.0.1:3082. It loads the current plugin dist and uses its isolated home at `.local/dev/dsh-plugin/`. Configure models in that home's `.env` or `profiles/web/cordis.patch.yml`. Its CA is `tls/ca.pem` under that home; configure trust explicitly as needed. System trust is unchanged and DSH authentication remains enabled. DSH prints its upstream login URL; replace its http://127.0.0.1:3082 base with https://localhost:3444, retaining the token query. Restart DSH after rebuilding plugin outputs; automatic host reload is not promised.

Use `pnpm dev:dsh` to run the host from existing outputs. It validates the environment and prompts for `pnpm init:local dev` when configuration, TLS or dependency links are missing or stale. Repeat the initializer after dependency changes. Host settings live in `scripts/dev-dsh/config.json` and profile defaults in `scripts/dev-dsh/templates/`.

From this package, `pnpm init:local` prepares the dev environment, then prepares the build environment after dev initialization succeeds. Pass `dev` or `build` to initialize only that environment. `dev` refreshes workspace dependencies and seeds the development profile/TLS within `.local/dev`; its existing DSH home remains `.local/dev/dsh-plugin`. `build` installs a separate real DSH in `.local/build/dsh` with `DSH_HOME` at `.local/build/home`. Its pinned manifest and initial workspace settings live in `scripts/init-local/templates/`. Repeating initialization installs the declared dependencies again, updates required dependency versions, and preserves extra dependencies and manifest fields. Existing YAML, `.env`, profile configuration and TLS files are preserved. Development links into this checkout's dependency store can be refreshed; foreign installations are refused. Run initialization while the environment is stopped.

The build environment is available for installing the packaged plugin. Its private installation and profile logs stay under `.local/build`.

## Packaging and installation

Run `pnpm build:plugin` from the repository root, or `pnpm build:package` from this package. Packaging builds the plugin into `dist/`, runs `pnpm pack` and checks the archive with the system tar. It writes the archive, `release.json`, `install.mjs`, compatibility patch, licenses and README under `packages/dsh-plugin/release/`. Archive validation rejects nested internal workspaces. Stop DSH before installing. From that release directory run the helper against your DSH installation.

```sh
node install.mjs --dsh-root <installation-root>
```

The helper checks the installed DSH and session versions against the bundled policy for `0.1.6-alpha.2`. It applies the four-event session patch only when required, then uses the public DSH plugin command. Set `DSH_HOME` for a custom profile home.

When patching, the installer inserts only the required `patchedDependencies` entry, preserving existing YAML comments, formatting and unrelated patches, and backs up the original file before updating it.

The repository also pins a pnpm patch for `dsh-client-ui-primitives@0.1.6-alpha.2` under `compat/`. Its published JavaScript references an absent `index.js.map`; the patch removes only that dangling directive so Vite can transform the real UI module in tests without source map warnings. The release installer continues to apply only the session compatibility patch.

Set `MCP_PROXY_ORIGIN` to the public HTTPS origin. Forward WebSocket upgrades through the deployment's existing TLS proxy and keep its authentication enabled. The bundle's configuration groups are `host`, `agent`, `browser` and `ui`; complete examples and defaults are in the [plugin configuration guide](../../docs/origin/proposal.md#服务端覆盖配置). Removing the parent removes child routes, agents and UI discovery. The plugin does not select a model or carry deployment credentials.

Agent delivery guidance directs user-facing files to downstream local MCPs and permits remote temporary processing files. Tool results retain MCP metadata. A selected endpoint or service incarnation becoming unavailable fails the call rather than routing it to another machine. Pending operations are never replayed on reconnect.

Continue from the [requirements and capability limits](../../docs/origin/requirement.md), [design](../../docs/origin/proposal.md) and [acceptance record](../../docs/origin/proposal.md#验证与证据), currently maintained in Chinese. Session event compatibility does not by itself establish full history replay, SDK compatibility or restart continuation acceptance.

## Verification

From this package, `pnpm test` runs Vitest, including checks of the built JavaScript and declarations. Build protocol and plugin outputs first. Run `pnpm -w check` for workspace type, lint and format checks.

Run the two DSH acceptance suites separately from the repository root. They keep the latest run in this package’s `.local/acceptance/installer/` and `.local/acceptance/startup/`. Each command locks and resets its own workspace before creating a fresh DSH home. Copy any logs or reports you need to keep before rerunning that suite.

```sh
pnpm build:plugin
pnpm -F @jshow/dsh-plugin-mcp-proxy test:installer
pnpm -F @jshow/dsh-plugin-mcp-proxy test:startup
```

`test:installer` consumes the package-local release. It checks the first installation and two repeats, the YAML backup and unrelated patches, then authenticated HTTPS status/begin routes. The sanitized `result.json` includes release hashes.

`test:startup` checks missing-environment guidance, runs manual initialization and starts real DSH twice. It checks the original home and config hashes, authenticates over TLS, joins the owned processes and verifies ports 3444/3082 are released. Both suites finish at activation URI generation.
