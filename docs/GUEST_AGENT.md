# Guest agent

Firemage runs two small programs inside a guest: the managed init that boots OCI root disks, and the guest helper that serves the web shell over vsock.

## Managed init

An OCI root disk is prepared with `/firemage-init` and booted with `init=/firemage-init firemage.seed=1` appended to the boot arguments. The init mounts the seed disk, configures the network, loads the environment, installs files, runs [userdata](USERDATA.md), starts the workload and, for a Job, records the exit code at `/firemage/output/exit-code`. A Persistent VM keeps running after the workload returns. Other root disks bring their own init and may follow the seed protocol described in [Userdata](USERDATA.md).

Files are read back from a stopped disk or a finished run without booting it: the host opens the ext4 image with `debugfs` inside a bubblewrap sandbox that sees only that disk, in every VM mode. `extraction_isolation` in [Configuration](CONFIG.md) can drop the seccomp filter or the whole sandbox; the default is the full sandbox. A download is capped at `asset_max_bytes`, and a direct-mode `--output` file at 64 MiB. `vm file ls` and `vm file cp` use this path.

## Web shell

`web_terminal` in the spec injects the guest helper and lets an administrator open an interactive shell from the web UI.

```toml
web_terminal = { command = ["/bin/bash", "-i"] }
```

| Property | Value |
| --- | --- |
| Helper | Static Linux x86_64 binary embedded in the `firemage` binary, injected as `firemage/firemage-guest` (mode 0700) |
| Transport | vsock port 1024; only the host, CID 2, may connect |
| Host socket | Inside the jail for jailed VMs; `data_dir/vms/<id>/shell/vsock.sock` for trusted VMs, so `data_dir` is at most 49 bytes (checked when the VM is defined or updated) |
| Sessions | At most 8 at a time, one PTY each with resize |
| Command | `web_terminal.command`, default `/bin/sh -i` |
| Framing | 4-byte big-endian length, then JSON up to 64 KiB; terminal bytes are base64, input at most 16 KiB per frame |

The helper runs under the guest init, not as PID 1, so the guest must mount `/dev/pts`. On an OCI root disk the prepared managed init must be a version that starts the helper; Firemage refuses the edit otherwise. The serial console (`terminal = true`) is a separate path through `ttyS0` and needs no helper.

## Host settings

| Setting | Meaning |
| --- | --- |
| `firemage_guest_bin_path` | Use this static executable (up to 32 MiB) instead of the embedded helper |

Set it to test a locally built helper; the file must be a static Linux executable or the VM fails to prepare.

## Related

[VMs](VM.md), [Persistent VMs](VMS.md), [Userdata](USERDATA.md), [Jailer](JAILER.md), [Server configuration](CONFIG.md)
