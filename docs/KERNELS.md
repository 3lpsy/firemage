# Kernels

The catalog stores uncompressed x86_64 Linux kernels. Every VM selects a kernel by catalog name, or by alias in a portable document.

## Upload and import

For URL imports, set `SHA256` to the expected digest from a trusted source.

```sh
firemage kernel import vmlinux-6.1 https://example.com/kernels/vmlinux-6.1 \
  --sha256 "$SHA256" --alias linux
firemage kernel upload ./vmlinux --name vmlinux-custom --alias custom
firemage kernel list
firemage kernel source vmlinux-6.1
```

Kernel mutations require an administrator. Uploads and imports have a 128 MiB limit, and a supplied SHA-256 digest must match. A referenced kernel cannot be deleted.

`kernel import --replace` downloads again and updates the retained source and alias. When the bytes differ, it replaces them atomically under the same name and alias, so VMs keep their kernel reference and boot the new bytes next time; a running VM keeps the copy it booted. `kernel upload --replace` keeps existing bytes and updates only the alias.

Imports use HTTPS and an explicit host connection. The CLI selects Direct by default; `--proxy ALIAS` selects an owned proxy, and `--dns server|proxy` overrides its destination DNS default. With Server DNS, private destinations require `outbound_private_hosts`; Proxy DNS requires a host delegation instead. [Configuration](CONFIG.md#outbound-access) covers host permissions; [Egress](EGRESS.md#connections-and-dns) explains connection routing.

`kernel source NAME` and `GET /v1/kernels/{name}/source` show the retained URL, digest pin, connection and effective DNS to the importing owner. URL query tokens are redacted. Uploaded and discovered local files have no remote source.

Regular files added to the catalog directory appear after refresh. Their initial aliases derive from filenames, for example `vmlinux-6.1` becomes `vmlinux-6-1`. Aliases use letters, digits and dashes. Raw VM specs use `kernel = { kind = "kernel", name = "vmlinux-6.1" }`; portable documents use `kernel_alias = "linux"`.

## Kernel requirements

Use the Firecracker guest kernel configuration in its `resources/guest_configs` directory, or a compatible prebuilt `vmlinux`. A compressed `bzImage` is not supported.

- Build in virtio block, net and vsock support. Guests normally boot `/dev/vda` without an initrd.
- Include `console=ttyS0 reboot=k panic=1 pci=off root=/dev/vda rw` in boot arguments. The serial console uses `ttyS0`; the guest helper uses vsock.
- IPv6 needs built-in `CONFIG_IPV6` and netlink route/neighbor support. The seeded network helper configures it before the workload.
- Optional [memory reclamation](VM.md#memory-management) needs `CONFIG_VIRTIO_BALLOON=y` and `CONFIG_PAGE_REPORTING=y`.

Direct mode stores kernels under `kernels/` in its data directory. Servers use `kernel_dir` from [Configuration](CONFIG.md).

## Related

[VMs](VM.md), [Guest agent](GUEST_AGENT.md), [Direct mode](DIRECT.md)
