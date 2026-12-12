# identity-test-support

Test harness for the credential worker fixtures, which need a real non-root account.

- Fixture binaries set `harness = false` and call `run(&Arguments::from_args(), vec![trial(name, fixture)]).exit()` with the re-exported `libtest-mimic` entry points.
- Workers re-execute the test binary, so a fixture's `main` routes the `--internal-identity-*-worker` flags to the matching `run_inherited` before it parses test arguments.
- Without root, `trial` runs the fixture in process. As root, it copies the test binary into a temporary directory and reruns that one test as `firemage-ci` with a private `HOME`, its own process group and a 90 second deadline.
- The whole process group is killed when the fixture exits or the guard drops, before the temporary files are removed.
- `firemage-ci` must exist, must not be root and must use `/bin/sh`. [ci/build/credential-test-tools.sh](../../ci/build/credential-test-tools.sh) creates it.
- Used by the `worker_fixture` tests of `identity-ssh` and `identity-tls` and by the server's `credentials_worker` test.
