# Jobs

A Job is a VM whose every start is a new run on a fresh clone of its base disk, ending with a recorded exit code.

## Runs

`vm start` clones the prepared base disk, boots it and records a numbered run. When the workload exits, the managed init writes the code to `/firemage/output/exit-code`, the guest halts and the run keeps its disk, serial log and Firecracker log until it is deleted. The base disk is rebuilt only when the image, workload command or drives change.

| Verb | Effect |
| --- | --- |
| `vm start ID [overrides]` | Start a run |
| `vm start ID --wait [--timeout S] --exit-code` | Start a run, follow it and exit with the guest code |
| `vm wait ID --exit-code` | Block until the run finishes and exit with the guest code |
| `vm run list ID` | Runs, newest first |
| `vm run get ID RUN` | One run |
| `vm run delete ID RUN...` | Delete finished runs with their disks and logs |
| `vm logs ID --stream serial --run RUN` | Console of one run |
| `vm file cp ID GUEST_PATH OUTPUT --run RUN` | Copy a file out of a finished run |

`--run` accepts a run id, a run number, `latest` or `first`.

## Per-run overrides

The definition holds the defaults; `vm start` overrides them for one run without changing the VM.

| Flag | Overrides |
| --- | --- |
| `--command '[...]'` | Workload command, JSON array |
| `--env KEY=VALUE`, `--secret-env KEY=SECRET_NAME` | Environment entries merged over the VM environment |
| `--userdata FILE` | The userdata script |
| `--metadata FILE` | MMDS table from a TOML file |
| `--vcpus N`, `--memory MIB` | Guest size |
| `--monitor off|metadata|pcap` | Network monitoring level for this run |

## Example: offline build

The source tree with vendored dependencies is one asset; the Job unpacks it, builds without network access and leaves the artifact on the run disk. The network is `firemage-only`, so only the egress proxy is reachable, and the policy admits the package registry alone.

```sh
firemage asset upload bundle.tar.gz --alias source --replace
firemage vm create --name build --kind job --image docker.io/library/rust:1 --size-mib 8192 \
  --kernel linux --attach source:/opt/source.tar.gz --vcpus 4 --memory 4096 \
  --network builders --address 10.77.2.2 --mac 02:fc:00:00:02:02 --egress-policy registry-only \
  --command '["/bin/sh","-c","cd /opt && tar xzf source.tar.gz && cargo build --offline --release"]'
firemage vm start build --env PROFILE=release --monitor metadata
firemage vm wait build --exit-code
firemage vm file cp build /opt/target/release/app ./app --run latest
```

A run that tags a release adds a TCP tunnel to the SSH host in its egress policy and overrides the command; see [Egress](EGRESS.md).

```sh
firemage vm start build --command '["/bin/sh","/opt/publish.sh"]' --secret-env DEPLOY_KEY=deploy-key
```

## Exit codes

| Code | Meaning |
| --- | --- |
| guest code | The workload's exit status, mirrored by `vm wait --exit-code` |
| 255 | The run ended without writing an exit code |

Userdata failure skips the workload and the run records that failure; see [Userdata](USERDATA.md).

## Direct mode

Under [direct mode](DIRECT.md) `vm start` runs in the foreground until the guest stops or Ctrl-C. `--output GUEST_PATH` and `--optional-output GUEST_PATH` copy files into `outputs/<vm>/<run>/` after the run; a missing `--output` fails the run. The process exits with the guest code, 255 when none was written, 1 on failure and 130 on Ctrl-C.

## Related

[VMs](VM.md), [Persistent VMs](VMS.md), [Userdata](USERDATA.md), [Assets](ASSETS.md), [Monitoring](MONITORING.md), [CLI](CLI.md)
