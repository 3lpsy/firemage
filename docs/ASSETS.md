# Assets

Assets are reusable files or Git checkouts owned by a user. Firemage copies them into the guest's seed disk and installs them at their destination before userdata runs. Use [Mounts](MOUNTS.md) for folders that need ongoing synchronization.

## Upload and import

An asset has an owner-unique alias, stable ID, display filename, size and SHA-256 digest. Aliases use letters, digits and dashes. The upload limit is `asset_max_bytes`, 1 GiB by default; a reverse proxy must allow that request size.

For URL imports, set `SHA256` to the expected digest from a trusted source.

```sh
tar -C source -czf bundle.tar.gz .
firemage asset upload bundle.tar.gz --alias source --replace
firemage asset import https://example.com/toolchain.tar.gz \
  --alias toolchain --filename toolchain.tar.gz --sha256 "$SHA256" --replace
firemage asset list
firemage asset source toolchain
```

`asset import` downloads over HTTPS on the host. It uses Direct unless `--proxy ALIAS` selects an owned proxy. `--dns server|proxy` overrides that proxy's destination DNS default. These settings are independent of guest egress policies; see [Egress](EGRESS.md#connections-and-dns). With Server DNS, private destinations require `outbound_private_hosts`; Proxy DNS requires a host delegation instead. See [Configuration](CONFIG.md#outbound-access).

Imports retain the URL, optional digest pin and connection settings. `asset source ID` and `GET /v1/assets/{id}/source` report those settings and effective DNS, with URL query tokens redacted. Local uploads have no remote source. Replacing bytes by upload or text edit clears the previous remote source.

## Remote refresh and authentication

URL assets have a **Redownload** action in the web UI; Git assets have **Pull
latest**. Both contact the configured source even when the cached digest matches.
Checksum and commit pins remain enforced. A failed refresh keeps the previous
cache and reports the error. The API action is `POST /v1/assets/{id}/refresh`.

Configure source edits the URL, connection and authentication. Saving fetches and
verifies the new source before publishing it. URL query parameters are redacted
in source views; leaving the displayed URL unchanged preserves the complete
stored URL. Source updates use `PUT /v1/assets/{id}/source` with its current
`revision`, and an omitted `url` retains the original URL.

Authentication values select named Secrets. Supported methods are custom header
names with secret values and optional prefixes, Basic authentication, and AWS
SigV4. SigV4 takes region/service plus access key ID, secret access key and optional
session token Secrets. Custom headers can accompany either method. Basic and
SigV4 cannot both write the Authorization header. Source credentials stay on the
host and do not enter guest files. Cross-origin redirects do not receive them.

## Git repositories

Choose **Git repository** in Add asset for an HTTPS or SSH repository. Select the
default branch, a named branch, a tag or an exact commit. Pull latest follows the
selected branch/tag; a commit pin stays fixed. HTTPS uses token headers or Basic
authentication. SSH selects a private-key Secret and optional passphrase Secret.

SSH host verification supports stored trust on first use, explicit known-hosts
entries, or Ignore. Trust on first use rejects a changed key until the source
configuration explicitly resets trust. Ignore disables host verification.
Submodules are opt-in and use their recorded commits. Each remote passes the
connection and host checks; credentials are reused only for the same origin.
Git LFS is not downloaded, so tracked LFS pointer files remain pointers.

A failed fetch names a cause Firemage determined itself, such as `Git fetch
failed: pack validation: Git object size mismatch`, an HTTP status, a proxy's
CONNECT status number, a connection or TLS class, or a routing refusal. Text
the server sent, including Git `ERR` lines, never appears in the API response
or the log. The daemon logs the failure at `warn` with the owner, asset ID and
the libgit2 error class and code.

The server caches a standalone checkout with sanitized Git metadata. Attach it
to a destination folder in the VM. Guest-managed syncing uses the guest's own
credentials. Git assets cannot be text-edited, used as userdata, or replaced by a
single uploaded file. `POST /v1/assets/git` imports a Git asset.

```sh
firemage asset git https://example.com/team/app.git --alias application --branch main --auth-file repo-auth.toml
firemage asset refresh application
firemage asset source application
```

`--tag` and `--commit` select other refs; `--submodules` enables submodule
fetching. URL imports also accept `--auth-file`. This JSON/TOML file contains
Secret references, such as `[basic]` with `username_secret` and `password_secret`,
never credential values. `asset source ID --file source.toml` applies complete
source settings with the captured revision.

## Replace and edit

`--replace` updates an existing alias while keeping its ID and VM references. Running guests keep their boot files; the next preparation uses the replacement. An already prepared VM retains its prepared copy unless an attachment requires refresh on start. A failed replacement preserves the old content. A pinned import skips downloading only when the digest, source URL and connection settings all match.

Other commands are `asset alias ID ALIAS`, `asset download ID FILE`, `asset replace ID FILE` and `asset delete ID`. Deletion requires the asset to be unreferenced. Applying a manifest replaces its file-backed assets, overwriting edits made elsewhere.

The web UI edits text assets up to 1 MiB, preserving line endings. Saving requires the digest read with the draft; a concurrent change returns a conflict and preserves the draft for reload or explicit overwrite. The API uses `GET` and `PUT /v1/assets/{id}/text` with `If-Match`. Downloads at `/v1/assets/{id}/content` include the filename and SHA-256 `ETag`.

## Attach to a VM

A portable VM document uses an alias; a raw spec uses `asset_id` instead:

```toml
[[attachments]]
alias = "source"
destination = "/opt/build/bundle.tar.gz"
uid = 0
gid = 0
mode = 0o644
```

```sh
firemage vm attachment add builder source /opt/build/bundle.tar.gz --mode 644
firemage vm attachment list builder
firemage vm attachment remove builder /opt/build/bundle.tar.gz
```

Stop the VM before changing attachments. At creation, use `--attach source:/opt/build/bundle.tar.gz[:MODE]`. Ownership defaults to root and permissions to `0644`.

Each attachment can set these policies:

| Field | Values and default | Behavior |
| --- | --- | --- |
| `refresh` | `cached` by default, or `on_start` | Use the latest shared cache when preparing, or fetch before every explicit Prepare/Start. Saving an attachment never fetches. |
| `install` | `every_start` by default, or `once` | Install on every boot, or only the first successful installation on this guest disk. |
| `directory_mode` | `replace` by default, or `overlay` | For Git, remove old destination contents or preserve unrelated files. Git metadata is replaced in both modes. |

Required refresh failures block preparation/start. An explicit Prepare followed
by Start refreshes for each operation; a Start that prepares and boots refreshes
once. Resume and memory-snapshot restore retain their boot inputs. Cached uses
the latest published shared asset at preparation, including manual refreshes by
its owner. Starting an already prepared VM keeps that prepared copy. With
`on_start`, Start fetches again and rebuilds the prepared input before boot.
Refreshing a prepared VM requires Firemage to manage its Firecracker process;
that operation is rejected for an externally managed Firecracker socket.

Install once requires cached content and preserves guest changes even if the
shared cache changes later. A fresh Job run, rebuilt root disk, changed attachment
configuration or detach/re-attach installs again. Replace suits Jobs that need a
clean checkout; persistent VMs can install once and manage later syncing themselves.
The UI clears automatic refresh when selecting Once; the API and CLI reject
`once` combined with `on_start`.

Git files use the attachment's mode as their baseline. Tracked executables and
directories gain execute/search permission only for owner, group or other classes
already granted read or write access. For example, `0600` gives private `0700`
executables and directories; unrelated overlay files keep their permissions.

```toml
[[attachments]]
alias = "application"
destination = "/opt/application"
refresh = "on_start"
install = "every_start"
directory_mode = "replace"
```

`secret_attachments` use a secret name instead of an asset, with default mode `0600`. Firemage resolves their values at preparation and never includes those values in the VM definition. Across files, assets and secrets, a VM accepts at most 256 boot files.

An asset can also provide [userdata](USERDATA.md#from-an-asset). While referenced as userdata, replacements must remain UTF-8 text without NUL bytes, at most 4 MiB.

## Local disks

Raw VM specs can reference host files, such as `rootfs = { kind = "local", path = "/srv/images/build.ext4" }`. The server or direct-mode configuration must allow the parent directory in `local_asset_roots`; jailed VMs require root-owned roots.

Server portable imports and exports reject local disk paths. Direct-mode imports and manifests accept them under the same host allowlist. Use OCI images or verified remote disks for portable definitions; their `connection` controls host download routing.

## Related

[VMs](VM.md), [Userdata](USERDATA.md), [Manifests](MANIFESTS.md), [Configuration](CONFIG.md)
