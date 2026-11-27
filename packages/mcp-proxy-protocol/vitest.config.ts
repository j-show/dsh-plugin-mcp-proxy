import { defineConfig } from 'vitest/config'
export default defineConfig({
  root: import.meta.dirname,
  test: {
    name: 'protocol',
    include: ['tests/**/*.spec.ts', 'tests/**/*.spec.tsx', 'tests/**/*.spec.mjs'],
    testTimeout: 30000,
    hookTimeout: 30000,
    maxWorkers: 4,
  },
})
