# Internal library tooling

- Keep only clean.mjs: remove dist safely, refuse linked outputs, and preserve unrelated files. Build and type checks use native Vite/tsc without preloads.
- Protocol is a manually built prerequisite. Do not add process management, consumer orchestration, native dependencies or automatic builds from consumers.
- Test-only setup lives under tests/utils/tooling. Run pnpm build:protocol before workspace checks and consumer builds.
