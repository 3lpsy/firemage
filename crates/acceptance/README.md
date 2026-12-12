# acceptance

`firemage-acceptance`, the bundle harness for forge-ci's `test-acceptance` gate. It runs real Firecracker guests through the candidate `firemage` and `firemage-guest` in a disposable Linux guest with nested KVM ([docs/internal/CI.md](../../docs/internal/CI.md), Infrastructure acceptance).

- One static binary, three entry points. `--request PATH` is the job-account side. `session ...` is the root session it starts through `sudo -n`. Run under the name `fm-probe`, it is the guest-side probe.
- The job side validates the request against `CASES`, requires `bin/firemage` and `bin/firemage-guest` in the bundle and writes the results file. The run succeeds only when every case passed and cleaned up and the host was left clean.
- The root session gets a one-hour budget plus 15 minutes for disposal. It prepares one `firemage-test-host` host with this binary installed as `/usr/local/bin/fm-probe`, runs the cases in order and stops starting new ones on a stop request.
- Cases: `firecracker`, `cli`, `lifecycle`, `network`, `mounts`, `snapshots` and `credentials`. Each but `firecracker` gets a fresh `firemage serve` session that is disposed whatever happens. A panic fails the case.
- After each case a leftover scan looks for processes, mounts and `fmacc*` dummy links. Anything found fails that case's cleanup.
- `servers` holds the host-side fixtures the guests reach: HTTP and HTTPS origins (mTLS origins record client certificates), an authenticating CONNECT upstream and a TCP echo. Each stops when dropped.
- `fm-probe http METHOD URL [options]` and `fm-probe tunnel HOST:PORT` replace curl and nc in the Alpine guests.
- The harness runs as root in the gate's guest job and changes that host. Firecracker, the guest kernel and Alpine are pinned by SHA-256. Missing host tools come from dnf.
- Unit tests cover the probe, the CONNECT upstream, the mTLS origin and snapshot tick parsing without root.
