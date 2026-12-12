# Jobs

A job starts each run on a fresh clone of its base disk and records the workload exit code.

History's Disk Usage value measures current host allocation. Its info icon
breaks this down into space belonging only to the run, shared blocks and logical
capacity. Sharing is reported only where the host filesystem can measure it;
otherwise the value shows allocation including shared blocks. Logs and network
captures are excluded. An 8 GiB capacity does not mean every run consumes 8 GiB.

Attached [service routes](SERVICES.md) wait while a job is stopped and forward
only to its current active run. They never start a job automatically.

## Runs

`vm start` clones the prepared base disk, boots it and records a numbered run. When the workload exits, the managed init writes the code to `/firemage/output/exit-code`, the guest halts and the run keeps its disk, serial log (with up to `serial_max_segments` rotated `serial.log.N` segments) and Firecracker log until it is deleted or [retention](#retention) removes it. The prepared base is reused between runs.

With `workload.tty` a Job's program runs on a PTY that `vm attach` reaches; the exit code, outputs and the last lines in `serial.log` are kept. The program sees a terminal, so pagers and prompts (`git log`, confirmations) wait for input as under `docker run -t`, and the serial log gets CRLF line ends. See [Guest agent](GUEST_AGENT.md#main-process-terminal).

| Verb | Effect |
| --- | --- |
| `vm start ID [overrides]` | Start a run |
| `vm start ID --wait [--timeout S] --exit-code` | Start a run, follow it and exit with the guest code |
| `vm wait ID --exit-code` | Block until the run finishes and exit with the guest code |
| `vm run list ID` | Runs, newest first |
| `vm run get ID RUN` | One run |
| `vm run delete ID RUN...` | Delete finished runs with their disks and logs |
| `vm logs ID --stream serial --run RUN [--segment N \| --full]` | Console of one run, one rotated segment, or the whole history |
| `vm file cp ID GUEST_PATH OUTPUT --run RUN` | Copy a file out of a finished run |

`--run` accepts a run id, a run number, `latest` or `first`.

## Refresh the base image

With the Job stopped, open Storage → Root Disk → Refresh base image, or run
`vm rebuild ID`. Keep the configured reference to repull the same tag, or select
another tag or digest. The replacement affects future runs; existing run disks,
logs and history stay. Refresh never starts a run, and a failed pull keeps the
previous base. Base drives are prepared again on the next start.

Ordinary Start reuses a matching prepared base. A mutable tag changing at the
registry does not refresh that base automatically.

## Retention

`keep_latest = N` (1-1000) keeps a Job's newest N finished runs; unset keeps every run. When a run finishes, and again before the next start, older finished runs are deleted as `vm run delete` would: the run directory with its disks, logs and `network.pcap`, plus its network rows. An active run is never counted or deleted, and N is at least 1, so the latest finished run always survives. Service, hardware and Activity events stay.

Set it in the spec, a portable document or manifest, with `vm create --keep-latest N`, or as Keep latest runs in the web UI. It applies live; a lower value deletes nothing on save and takes effect at the next finish or start.

## Per-run overrides

The definition holds the defaults; `vm start` overrides them for one run without changing the VM.

| Flag | Overrides |
| --- | --- |
| `--command '[...]'` | Workload command, JSON array |
| `--env KEY=VALUE`, `--secret-env KEY=SECRET_NAME` | Environment entries merged over the VM environment |
| `--userdata FILE` | The userdata script |
| `--metadata FILE` | MMDS table from a TOML file |
| `--vcpus N`, `--memory MIB` | Guest size |
| `--monitor off\|metadata\|pcap` | Network monitoring level for this run |

## Example: offline build

This job unpacks a source asset with vendored dependencies and builds offline. Pulling the OCI image happens on the host before boot. The guest needs no network.

```sh
firemage asset upload bundle.tar.gz --alias source --replace
firemage vm create --name build --kind job --image docker.io/library/rust:1 --size-mib 8192 \
  --kernel linux --attach source:/opt/source.tar.gz --vcpus 4 --memory 4096 \
  --command '["/bin/sh","-c","cd /opt && tar xzf source.tar.gz && cargo build --offline --release"]'
firemage vm start build --env PROFILE=release
firemage vm wait build --exit-code
firemage vm file cp build opt/target/release/app ./app --run latest
```


## Exit codes

| Code | Meaning |
| --- | --- |
| guest code | The workload's exit status, mirrored by `vm wait --exit-code` |
| 255 | The run ended without writing an exit code |

Userdata failure skips the workload and the run records that failure; see [Userdata](USERDATA.md).

## Direct mode

Under [direct mode](DIRECT.md) `vm start` runs in the foreground until the guest stops or Ctrl-C. `--output GUEST_PATH` and `--optional-output GUEST_PATH` copy files into `outputs/<vm>/<run>/` after the run; a missing `--output` fails the run. The process exits with the guest code, 255 when none was written, 1 on failure and 130 on Ctrl-C.

Foreground runs follow the exact run created by Start, including logs, outputs
and exit status. Ctrl-C stops only that run; a later run is left running. The
Start API response includes `started_run_id`;
`{"action":"stop-run","run_id":"…"}` stops it only while it is active.

`vm wait --exit-code` pins the latest run when the command begins.
`vm start --wait` pins the run returned by Start. If that run is removed before
completion is observed, the command fails rather than following a newer run.

## Related

[VMs](VM.md), [Persistent VMs](VMS.md), [Userdata](USERDATA.md), [Assets](ASSETS.md), [Monitoring](MONITORING.md), [CLI](CLI.md)
