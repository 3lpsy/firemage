Stand-in processes for tests in other packages: fake Firecracker API servers (`vmm-oneshot`,
`vmm-seed`, `vmm-api`), a guest mount-control peer (`mount-guest`) and fake `ip`/`nft` tools.

- `binary()` finds the executable in the test binary's Cargo profile directory.
- `install_network_tools` links `ip` and `nft` to it in a test directory and names the fake tools
  they answer as; the tools keep their state and command log beside the links.
- `write_executable` writes any other test script from a child process. Tests never exec a file
  they wrote in-process: a thread forking meanwhile can hold it open and exec fails with ETXTBSY.
- Cargo builds the executable only for runs that select this package (its integration test needs
  it). The workspace `cargo test` does; a narrower run adds it:
  `cargo test -p firemage-test-support -p firemage-runtime`.
- `reserve_port` (127.0.0.1) and `reserve_address` hold a TCP port for the rest of the process with
  a bound, non-listening `SO_REUSEADDR` socket. No other job can take it before the code under test
  binds it with its own `SO_REUSEADDR` listener, and connections to it are refused.
- `STEP_TIMEOUT` bounds an await that must finish but has no latency requirement, long enough
  for a loaded runner that runs many test threads at once.
