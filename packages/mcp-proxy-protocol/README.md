# @jshow/mcp-proxy-protocol

Wire schemas, identity proofs and invocation/callback settlement.

The DSH plugin bundles this private workspace. Application tests use its JavaScript behavior to verify the Rust wire implementation. The root export contains the Node wire, identity and channel APIs. `./activation` exposes URI validation to the DSH browser client without loading Node crypto or WebSocket code.

Install dependencies at the repository root. Run `pnpm build:protocol` before direct consumer work and after protocol changes. The protocol package runs `vite build` directly and has no dev or watch task. The root aggregate `pnpm build` also prepares it in `prebuild`.

One Vite build emits ESM (`.mjs` / `.d.mts`) and CommonJS (`.cjs` / `.d.cts`) in `dist/`. Unbundled declarations preserve shared types between the root and `./activation`. Both entries resolve through `exports`.

Start at [src/protocol.ts](src/protocol.ts) and [src/channel.ts](src/channel.ts); focused coverage starts at [tests/protocol.spec.ts](tests/protocol.spec.ts).

From this package, run `pnpm test` after building. The output checks under `tests/tooling` load the actual JavaScript and declarations. Use `pnpm -w check` for workspace type, lint and format checks. `pnpm clean` removes `dist/` and refuses a linked output directory.
