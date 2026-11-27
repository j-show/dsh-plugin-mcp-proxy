# Windows desktop acceptance probe

Test-only Rust implementation of the browser/installer native JSON command interface. It is separate from the Tauri delivery and is never bundled into product resources. Node 22 orchestration compiles it through Cargo (`--locked`, explicit Windows x86/x64 host target); no .NET compiler/runtime is used.

Run from the repository root.

```sh
cargo test --locked --manifest-path packages/mcp-proxy/scripts/native/desktop-probe/Cargo.toml
pnpm -F jshow-mcp-proxy test:ui tests/integration/browser-e2e.spec.mjs
pnpm -F jshow-mcp-proxy test:browser --preflight
```

Modules separate process identity/registry discovery, current-user certificate and ACL operations, protocol/tray UIA guards and bounded screenshots. Native input is marked before dispatch; failures after dispatch are uncertain and must never be replayed. Errors querying process exit or certificate absence are failures, not successful cleanup.

`uia-fixture <png>` starts an identity-bound child of the same Rust binary with a synthetic native dialog. It checks real UIA protocol discovery, owned root, full-window protocol capture refusal and PNG capture, without confirmation input or changes to certificates, URI state, browsers or Explorer. Its private stdin controls lifetime; the parent waits for fixture exit. Full Chrome/Edge lifecycle and both native safety guards still require the normal real-desktop matrix.

`certificate-fixture <pem>` exercises the production certificate parser, SHA1 identity, duplicate refusal and deletion in a private CryptoAPI memory store. It does not open or change system trust.
