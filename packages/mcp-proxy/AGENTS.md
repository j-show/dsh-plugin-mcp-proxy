# jshow-mcp-proxy

- Keep the application npm workspace identity jshow-mcp-proxy and align root filters, CI, tooling and documentation with it.

- Own all code, tooling, configs and tests imported here. Use declared package
  exports or pnpm command/receipt APIs; no root/sibling source imports, aliases,
  compiler inheritance or consumer checkouts. Declare direct tools locally.
- Production source is frontend/management under src and native Rust under
  src-tauri/src in one Cargo package. The private manifest has no library entries,
  exports/files/publishConfig or DSH bundle. No bundled Node, local DSH, sidecar,
  backend selector or fallback. External MCP interpreters and build-time Node are
  separate from application runtime.
- Retired TS APIs live only in tests/reference for regressions/public synthetic
  vectors. Keep them in the same no-emit TS project; never generate a Node lib or
  ship those references. The frontend's management contract lives in src.
- Own Vite/Vitest configuration and .spec.mjs discovery. Tooling regressions belong
  to tests/tooling; platform build/browser/development integration to tests/integration.
  Never restore root/shared test configs, standalone script suites or sibling aliases.
- Protocol outputs require a manual pnpm build:protocol before consumer work.
  Consumer hooks must not build or watch protocol implicitly.
- Keep `init:local` manual and development-only. Preserve the no-argument and `dev` forms, existing identities and private settings. Package `dev` uses the generated dev override. `build` selects the platform packager and prepares target resources itself. Cargo validates the current source identity and prepared resource inventory. The debug GUI checks checkout ownership and service availability. Platform packaging reuses
  frontend output and suppresses duplicate hooks. Keep existing script typechecks,
  command guards, entry-relative paths, receipts and static target configuration.
- Prepare only URI helpers, public presets and project/Cargo/frontend licenses.
  V2 inventories bind Rust backend/target/exact files; build.rs binds resource digest
  and native source identity. Reject modified/extra/linked resources and old Node
  inventories. Compile the explicit URI target/mode before hashing, including cache
  reuse. Never repair acceptance artifacts in place or restore deployment closures.
- Production embeds the frontend; relative frontendDist avoids Windows URL parsing.
  Only validated private debug config permits 127.0.0.1:1420. Apply GUI environment
  before threads; internal service/host/admin/control/recovery roles inherit it and
  dispatch before GUI initialization. Native roles never load a DSH profile.
- Preserve settings, identities and independent per-origin connections. Protected
  stores use the shared writer lock, private permissions and atomic replacement;
  corrupt/ambiguous input never resets a key. Recognized flat credentials preserve
  original values/comments. No power-loss durability guarantee is inferred.
- Capture the original process handle, creation identity and image before ownership
  transfer. Wait for actual exit; denied/unknown inspection remains failed/retryable.
  Acquire containment before first start RPC; Windows MCP children join the Job
  while suspended. Unix groups retain uncertainty and never signal a reused group.
- Service-owned tasks outlive canceled IPC waiters and join during shutdown. Keep
  the machine lease until owned cleanup is confirmed. Renderer commands remain
  bounded/redacted; activation is native-only. Preserve close-to-hide, retryable tray
  exit and recovery of verified original ownership, including adopted services.
- URI operations retain v1 ownership receipts, Windows 8.3 canonicalization,
  predecessor/removal recovery and unknown-owner refusal. The desktopBuild receipt field binds URI forwarding to the registering application even when the helper is reused. Historical desktop receipt
  field node names the native executable. Explicit normalized DSH_HOME only locates
  compatibility receipts/.env; retired non-desktop runtime receipts are refused.
  Native forwarding verifies the OS server and never replays after dispatch.
- Keep Windows URI sources in src-tauri and UIA test tools under
  scripts/native/desktop-probe. No .NET prerequisites or shipped UIA helper. Preserve
  LOCALAPPDATA across activation. NSIS removes owned URI state before runtime files
  and aborts on any ownership/cleanup error.
- Generated work, caches, private profiles and reports stay in .local; command logs
  go under repository logs. Preserve development identities, unknown URI/services
  and personal browser state; never disable TLS/authentication or copy credentials.
- Native product, installer, interactive browser, models and unverified platforms
  have separate evidence. Windows product has five cases; Mac/Linux three. Keep
  both Mac targets and the explicit Intel DMG deferral; skips prove no acceptance.
- For product receipts, installer scope and browser archive staging, follow [application tooling](scripts/AGENTS.md).
- The repository root owns JS/TS quality scripts, Oxlint/Oxfmt dependencies and configuration. Run pnpm -w check or pnpm -w check:fix from this package. Exclude
  generated outputs, require explained next-line exceptions and reject unused
  disable directives. Native scripts retain .mjs imports; TS source imports omit
  extensions except required SDK/resource/plain-Node fixtures.
- Update README.md/README_CN.md, affected root docs and acceptance evidence for
  behavior changes. Keep MIT metadata/licenses and dependency notices. Do not create
  branches, publish releases or infer product completion from test counts.
