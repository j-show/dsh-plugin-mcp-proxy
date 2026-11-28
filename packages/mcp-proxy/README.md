# jshow-mcp-proxy

[中文](README_CN.md)

Private Tauri application with a Rust supervisor, background service, MCP clients,
remote DSH connections, protected stores and URI lifecycle. It bundles no Node,
DSH CLI, node_modules or JavaScript sidecar. The WebView uses bundled frontend JS.
External MCP programs keep their own interpreter requirements.

## Development

From the repository root, run `pnpm build:protocol`. The following examples run from `packages/mcp-proxy`.

```sh
pnpm init:local dev
pnpm dev
```

`pnpm init:local` and `pnpm init:local dev` both prepare `.local/dev/package-dev.json`. `pnpm dev` uses it to start Tauri and Vite. Repeat development initialization after changing bundled resources, licenses, presets or the dev target.

New development profiles use `.local/dev`. Existing owned `.local/dev/tauri` profiles are reused. Initialization preserves configuration and identities and writes manual resources to `prepared/<target>/distribution/resources` inside the dev environment. The debug GUI checks checkout ownership and the service slot. Use the plugin development host or a deployed DSH with matching origin and CA presets.

Stop Tauri before clean/build. `pnpm clean` removes frontend output and owned tool records while preserving profiles, resources and native caches.

## Application and data

An invocation that reaches a local deadline after dispatch reports an unknown outcome. A tool may already have changed a file, and the proxy does not replay the call.

The GUI adds/removes shared MCP services and disconnects individual DSH connections. If a saved MCP is offline at startup, it stays visible and removable. Healthy services continue serving tools. Recovery republishes the catalog when the offline MCP becomes available. Each DSH connection can use a revision once it has acknowledged that revision.
Closing hides the window; tray exit joins the originally owned service and MCP
processes. Public maintenance flags remain `--config`, `--start`, `--stop`,
`--associate`, `--install`, `--uninstall` and `--help`. Config paths resolve from
the invoking directory. URI operations refuse unknown owners.

| Data    | Location                                          |
| ------- | ------------------------------------------------- |
| Windows | `%LOCALAPPDATA%/McpProxy/data`                    |
| macOS   | `~/Library/Application Support/McpProxy/data`     |
| Linux   | `${XDG_DATA_HOME:-~/.local/share}/mcp-proxy/data` |

Existing configuration/identity formats are retained. Recognized flat credentials
migrate under the writer lock without changing values; ambiguous/corrupt input is
refused. Explicit `DSH_HOME` is used only for compatible URI receipt locations and
legacy `.env` lookup, never to start a DSH profile. Preserve it during uninstall if
it was used for installation. Version-1 Windows receipts retain the historical
`node` field name, whose value for desktop installations is the native executable.

## Packaging and verification

Use `pnpm build` in this package or `pnpm build:app` from the repository root to produce the host installer. Package scripts `build:win`, `build:mac` and `build:linux` run on the matching OS. Windows and macOS also have per-architecture commands. Each platform command builds the frontend once, embeds `dist` and records the executable, installer and resource inventory for each target. The v2 resource inventory covers the target-specific URI helper, public presets, and project and dependency licenses. The native build binds its target, resource digest and source identity. Packaged resources live under `.local/build/<target>` and remain separate from the manual Tauri resources. Published installers and their receipts live in this package’s `release/<target>/`. The latest build receipt is `release/product-build.json`. If a release file cannot be replaced, the publisher rolls back the installer and receipts together.

`pnpm test` runs `test:ui` (Vitest) followed by `test:rust` (Cargo with default features). `pnpm test:rust:core` runs the library without desktop features. `pnpm test:rust:interop` checks protocol, credentials, storage, TLS, MCP and DSH interoperability. `pnpm test:rust:host` exercises the native executable with an empty runtime PATH. The retired TS backend in `tests/reference` supplies test fixtures only. Run `pnpm -w check` for workspace type, lint and format checks.

Acceptance commands reuse fixed directories under `.local/acceptance/`. Each product case creates a separate `test-product-*` directory so a retry preserves any profile whose cleanup was unverified. On Windows, each profile gets a private ACL before its fixture files are written. Product, installer, browser and native-host checks remove private work on success and retain failures for diagnosis. The latest successful host report is `.local/reports/native-host.json`. Copy diagnostics before rerunning the same suite. Resolve a leftover installation or mounted image before retrying installer acceptance. If browser teardown leaves a `cleanup-required` marker, verify the recorded process, certificate and URI cleanup before removing that marker. CI collects sanitized reports from `.local/reports/`.

After a target build, use `pnpm test:product --target win-64` and `node scripts/acceptance/installer.mjs --target win-64` from this package, substituting the built target. The Windows URI launcher declares `mcp-proxy` as its executable display name for browser consent. Full browser acceptance verifies the native URI receipt and removes the owned registration with the same packaged application's `--uninstall` command. Pass `--plugin-release ../dsh-plugin/release/release.json` for browser acceptance, or omit it to use `.local/browser-plugin.tgz`. See the [root build and verification guide](../../README.md#builds-and-verification) for plugin packaging and Windows desktop prerequisites.

See [configuration](../../docs/origin/proposal.md#本地应用) and [acceptance records](../../docs/origin/proposal.md#验证与证据) for deployed settings and tested scenarios.
