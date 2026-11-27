# Compatibility reference

- Keep reference modules consumed by regressions or vector generators. Exercise the desktop executable through the Rust host tests.
- Preserve synthetic vectors and independent regressions. Import the public protocol
  package and this package's shared frontend contract; do not alias sibling sources.
- Keep private fixture state isolated and original process ownership intact. No real
  user profiles, credentials, unknown URI handlers, or machine services are test input.
- Include reference TypeScript in the owning package's existing no-emit typecheck;
  do not introduce another compiler project or a shipped backend selector.
