# DSH MCP plugin

Stop DSH, then run the helper from this release directory. Pass the DSH package-manager installation root as `--dsh-root`.

```sh
node install.mjs --dsh-root <installation-root>
```

The helper verifies DSH 0.1.6-alpha.2, applies the four-event compatibility patch only when missing, and uses the public DSH plugin installer. Set DSH_HOME for an existing custom profile home. Use --dsh-cli <relative-bin-path> for a source installation.
