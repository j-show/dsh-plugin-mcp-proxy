# DSH MCP Proxy

[中文](README_CN.md)

A native Tauri application connects local MCP services to authenticated DSH Web
deployments. A separate DSH plugin handles remote admission, routing and callbacks.
The application runs in Rust and bundles neither Node nor a local DSH runtime.
Configured external MCP programs still require their own interpreters.

```mermaid
flowchart LR
  Web[Authenticated DSH Web] -->|URI| App[Tauri window and tray]
  App --> Host[Native supervisor]
  Host --> Service[Native background service]
  Service <-->|HTTPS and WSS| Plugin[DSH plugin]
  Service --> MCP[Configured local MCP services]
```

The two deliverables are the [desktop application](packages/mcp-proxy/README.md) and the
[DSH plugin](packages/dsh-plugin/README.md). The plugin bundles the internal
[protocol library](packages/mcp-proxy-protocol/README.md). The native application implements
the wire contract in Rust. Its retired Node implementation lives only in tests.

See the [requirements](docs/origin/requirement.md), [configuration](docs/origin/proposal.md#本地应用)
and [acceptance records](docs/origin/proposal.md#验证与证据).

## Development

Run these commands from the repository root with Node **22.x >=22.19** and pnpm **>=11**.
Desktop development also requires Rust and the host's [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/).
Windows uses WebView2.

```sh
pnpm install --frozen-lockfile
pnpm build:protocol
```

| To develop | Prepare once | Start |
| --- | --- | --- |
| Desktop application | `pnpm -F jshow-mcp-proxy init:local dev` | `pnpm dev:app` |
| DSH plugin | `pnpm -F @jshow/dsh-plugin-mcp-proxy init:local dev` | `pnpm dev:plugin` |

Tauri starts Vite with the prepared private profile. Plugin development starts the server and client watchers, then starts DSH at `https://localhost:3444` after both produce ESM and CommonJS. Use `pnpm dev:plugin:dsh` to launch the prepared host with existing plugin outputs. Rebuild the protocol explicitly after editing it.

Root `pnpm init:local` runs the plugin initializer (dev followed by build) and then prepares the desktop development profile. For the plugin build environment alone, use `pnpm -F @jshow/dsh-plugin-mcp-proxy init:local build`. Stop running development sessions before cleaning or building. `pnpm clean` runs each package’s cleanup, which verifies tool ownership and preserves private identities and profiles.

## Builds and verification

After `pnpm build:protocol`, use `pnpm build:app` to package the current host target. It forwards to the desktop package’s `build`, which prepares its own resources and writes the installer and build receipt under `packages/mcp-proxy/release/<target>/`. Root `pnpm build` cleans the workspaces, builds the protocol, then runs `build:plugin` and `build:app` sequentially. To select a specific platform or architecture, use the commands below.

| Deliverable | Command from the repository root | Output |
| --- | --- | --- |
| Windows NSIS | `pnpm build:app:win`, `pnpm build:app:win:32`, `pnpm build:app:win:64` | x86 and/or x64 |
| macOS DMG | `pnpm build:app:mac`, `pnpm build:app:mac:intel`, `pnpm build:app:mac:arm` | Intel and/or ARM |
| Linux DEB | `pnpm build:app:linux` | amd64 |
| DSH plugin | `pnpm build:plugin` | Archive, install helper and release metadata |

Run desktop packaging on the matching OS. Each platform command builds the frontend once and writes installers and receipts under `packages/mcp-proxy/release/<target>/`. The plugin writes to `packages/dsh-plugin/release/`. To install the plugin, stop DSH and follow the README beside `install.mjs`.

- **Core checks.** After `pnpm build:protocol`, run `pnpm verify`. It checks prerequisites, initializes the desktop dev profile, builds the plugin and frontend, and runs quality checks and tests. Use `pnpm verify --plan` to preview the steps. Execution reports go to `logs/verify/`.
- **Individual checks.** `pnpm check` runs TypeScript, Oxlint and Oxfmt. `pnpm check:fix` applies lint and format fixes. `pnpm test` runs the three workspace suites sequentially. On a clean checkout, build the protocol, run `pnpm -F @jshow/dsh-plugin-mcp-proxy build` and `pnpm -F jshow-mcp-proxy build:ui` before running the suites on their own. The app runs Vitest then Cargo. Use `pnpm -F jshow-mcp-proxy test:ui` to pass a Vitest filter.
- **DSH acceptance.** After plugin packaging, run `pnpm -F @jshow/dsh-plugin-mcp-proxy test:installer` for fresh and repeated installation. After building the plugin, run `pnpm -F @jshow/dsh-plugin-mcp-proxy test:startup` for isolated authenticated startup.
- **Native acceptance.** After a target build, run `pnpm -F jshow-mcp-proxy test:product --target win-64` and `pnpm -F jshow-mcp-proxy exec node scripts/acceptance/installer.mjs --target win-64`, substituting the built target. Windows exercises current-user NSIS install/uninstall. macOS mounts the DMG and Linux extracts the DEB.
- **Browser acceptance.** On an interactive Windows desktop, run `pnpm -F jshow-mcp-proxy test:browser --target win-64 --plugin-release ../dsh-plugin/release/release.json` after packaging both deliverables. The release path resolves from the app package. The fixture copies and hashes the named archive. `--preflight` checks the environment. `--startup-only` exercises cold Chrome/Edge and DSH startup.

`pnpm verify --release` packages the plugin and passes its release metadata to Windows browser acceptance. Preview host-specific steps with `pnpm verify --release --plan`. For local Intel verification, use `--target mac-intel` in the release plan and both native acceptance commands above.

```text
master push                        -> Verify -> cross-platform builds and acceptance
Other branch push or PR activity   -> Check  -> pnpm check + pnpm test on Ubuntu
Manual Release                     -> Verify -> publish after acceptance
```

Check prepares the protocol, plugin and frontend outputs needed by the test suites. PRs run Check when opened, updated or reopened. Verify covers both Mac DMGs and supports `mac_intel_runner` on manual runs.

## GitHub releases

Commit the same `major.minor.patch` version in the root, desktop and plugin `package.json` files. From the default branch, run **Actions → Release → Run workflow**. After building and verifying that commit, the workflow publishes `v<version>` with a grouped summary from the previous official release and a link to the full comparison. The first release uses the commit history up to its release commit.

The workspace tests exercise the `release:notes` command against a fixture Git history.

Release assets include `mac-proxy_<version>_intel.dmg` for Intel Macs and `mac-proxy_<version>_arm.dmg` for Apple Silicon, both Windows NSIS installers, the Linux amd64 DEB, the complete DSH plugin installer archive and `SHA256SUMS.txt`. Extract the plugin archive into one directory and follow its README. Each version can be published once.

MIT licensed. Deliverables retain the project license and dependency notices.
