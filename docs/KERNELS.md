# Kernels

The kernel catalog holds the uncompressed x86_64 Linux images guests boot with; every VM selects one by name.

## Catalog

A kernel has a name, the filename in the catalog directory, and one alias for display and for portable documents. Names are immutable: a second upload under an existing name fails, and `--replace` keeps the existing kernel and only aligns its alias. Uploads and imports are limited to 128 MiB, verify the digest when one is given, and never overwrite. Deleting a kernel referenced by any VM is refused. Mutations need an administrator; regular files dropped into the catalog directory are registered on the next refresh.

```sh
firemage kernel import vmlinux-6.1 https://example.com/kernels/vmlinux-6.1 --sha256 <digest> --alias linux --replace
firemage kernel upload ./vmlinux --name vmlinux-6.1 --alias linux
firemage kernel list
```

A VM references the name (`kernel = { kind = "kernel", name = "vmlinux-6.1" }`) or, in a portable document or manifest, the alias (`kernel_alias = "linux"`).

## Where to get one

- The Firecracker project publishes CI kernels at `https://s3.amazonaws.com/spec.ccfc.min/firecracker-ci/<version>/x86_64/vmlinux-<kernel>`, for example `v1.15/x86_64/vmlinux-6.1.155`; pass its digest to `kernel import`.
- Build your own from the Firecracker guest kernel configuration in the Firecracker repository (`resources/guest_configs`), which enables the virtio devices below.

## Gotchas

- Boot arguments need the serial console and the root device: `console=ttyS0 reboot=k panic=1 pci=off root=/dev/vda rw`. The serial log and the TTY stream read `ttyS0`; the [guest agent](GUEST_AGENT.md) uses vsock.
- The kernel must have virtio block, net and vsock built in; Firemage adds the guest IP arguments for the [network](NETWORKS.md) attachment.
- No initrd is used unless the VM supplies one; a root filesystem on `/dev/vda` is expected.
- x86_64 only, uncompressed `vmlinux`, not a `bzImage`.
- Direct mode keeps kernels under the data directory (`kernels/`); a server keeps them in `kernel_dir` (see [Config](CONFIG.md)).

## Related

[Jobs](JOBS.md), [Persistent VMs](VMS.md), [Direct mode](DIRECT.md).
