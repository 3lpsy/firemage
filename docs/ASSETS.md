# Assets

An asset is a reusable file, owned by a user, that VMs receive as a file at an absolute guest path when they boot.

## Model

| Field | Meaning |
| --- | --- |
| alias | Unique per owner; the name manifests and portable documents use |
| filename | Display name and the basename the guest sees when none is given |
| id | Stable across renames and replacements, so attachments never change |
| size, sha256 | Recorded on every upload and replacement |

Assets are copied into a private seed disk during preparation and installed by guest init at their destination; they are file copies, not host mounts, and appear before userdata runs (see [Userdata](USERDATA.md)). The upload limit is `asset_max_bytes`, 1 GiB by default, and the reverse proxy in front of a server must allow that body size on the upload and replace routes.

A source tree with vendored dependencies is the typical asset: the pipeline packs it once, uploads it under one alias, replaces it on every commit, and an offline build Job unpacks it.

```sh
tar -C source -czf bundle.tar.gz .
firemage asset upload bundle.tar.gz --alias source --replace
firemage asset import https://example.com/toolchain.tar.gz --alias toolchain --filename toolchain.tar.gz --sha256 <digest>
firemage asset list
```

`--replace` swaps the bytes under the same alias in place: running guests keep the seed they booted with, and every later start rebuilds the seed from the current file. `asset import` downloads over HTTPS on the host, verifying the digest when given. `asset alias`, `asset download`, `asset replace ID FILE` and `asset delete` (unreferenced assets only) complete the set.

## Attaching

A VM lists attachments with the guest path and ownership:

```toml
[[attachments]]
alias = "source"                       # asset_id in a raw VM spec
destination = "/opt/build/bundle.tar.gz"
uid = 0
gid = 0
mode = 420                             # 0644; the default
```

The same on the command line, by alias or id: `firemage vm attachment add builder source /opt/build/bundle.tar.gz --mode 644`, `vm attachment list`, `vm attachment remove builder /opt/build/bundle.tar.gz`. Attachments change only while the VM is stopped. `vm create --attach source:/opt/build/bundle.tar.gz[:MODE]` sets them at creation.

Secrets attach the same way through `[[secret_attachments]]` (`secret`, `destination`, `uid`, `gid`, `mode`, default `0600`); the value is written into the seed at preparation and never appears in the VM definition.

## Local disks

Root and extra disks can also point at local files (`rootfs = { kind = "local", path = "/srv/images/build.ext4" }`). The server or [direct](DIRECT.md) data directory must list the parent directory in `local_asset_roots`, and jailed VMs need root-owned roots. OCI images and verified remote downloads are the portable alternatives; see [Jobs](JOBS.md).

## Related

[Jobs](JOBS.md), [Userdata](USERDATA.md), [Config](CONFIG.md) for `asset_dir`, `asset_max_bytes` and `local_asset_roots`.
