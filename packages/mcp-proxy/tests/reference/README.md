# Compatibility reference

Tests import these TypeScript/Node modules for independent regressions and to
generate public synthetic compatibility vectors for the Rust runtime. Run
`pnpm test:rust:host` from the application package to exercise desktop process
startup and recovery against the Rust executable.

The frontend's redacted management contract remains in `src/management.ts` relative
to this package root. These references use the same no-emit compiler project.
