The browser RUM contract guard. It is only tests, run over the whole source tree:

- the contract files under `webui/provider-rum/` keep their pinned hashes;
- the SDK bundle is never tracked, by name or by its bytes;
- no build input compiles RUM in, turns it on or carries its values;
- no tracked TOML file turns a `rum` table on;
- the public build reads the SDK pin in `webui/provider-rum/rum-sdk.toml`. Forge CI also checks
  that its internal bundle recipe pins the same SDK bytes.

Run it with `cargo test -p firemage-rum-guard`. forge-ci runs it alone as `test-rum-guard`, over
every exported path, because the crates gate sees only the workspace.
