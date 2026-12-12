# Synchronized mounts

Mounts synchronize directories between a source and one or more VMs. Sources
can be an allowed server directory, a directory connected by a remote CLI, or
an AWS/Garage bucket prefix. They are opt-in and require host authorization.
A mount is a catalog resource; attaching it to a VM does not expose an
arbitrary host path to the guest.

Each mount has a confined worker. Local filesystem operations stay beneath a
pinned root; object credentials remain in a host broker. Workers have no general
network access. The guest cannot select arbitrary host paths or credential URLs.

## Host configuration

Server and direct configurations accept `mount_policy`. No sources are
allowed by default. Select an existing non-root identity that can access the
source. The worker does not recursively change ownership of your directory.
Linux hosts and remote source clients need Bubblewrap, `bwrap`, user namespaces,
and seccomp. A missing confinement prerequisite fails the mount instead of
starting an unrestricted worker.
Root daemons also need `CAP_SYS_ADMIN` in their current user namespace to
prepare private bind aliases before dropping to the granted worker identity.
This setup leaves the server data directory's permissions unchanged.

```toml
[server.mount_policy]
worker_address_space_mib = 2048
audit_interval_seconds = 300
worker_uid = 1000
worker_gid = 1000
allow_remote = true

[server.mount_policy.limits]
max_bytes_per_second = 268435456

[[server.mount_policy.roots]]
path = "/srv/workspaces"
uid = 1000
gid = 1000

[[server.mount_policy.object_storage]]
endpoint = "https://s3.example.com"
bucket = "workspaces"
prefix = "projects"
require_proxy = true
```

Local sources must stay within an allowed root and outside Firemage's data
directory and protected system directories. Overlapping sources must share
one mount. Limits on entries, file size, total bytes and connections
are host-controlled. `limits.max_bytes_per_second` caps aggregate payload transfer
for each mount; the default is 64 MiB/s, or 67108864 bytes/s. Set it in the mount
definition to override the rate, within 64 KiB/s to 1 GiB/s. The host ceiling at
`server.mount_policy.limits.max_bytes_per_second` also defaults to 64 MiB/s;
mount rates above that ceiling are rejected. Raising the ceiling alone does not
change individual mount rates. The examples here override both limits to 256 MiB/s.

Saved mounts keep their stored limits after an upgrade. Change an existing rate
with `mount update` or reapply its manifest with the desired limit. Private object
endpoints and HTTP require explicit `allow_private` and `allow_http` grants; use
HTTPS for production credentials.

## Create and attach

A local mount file:

```toml
name = "project"
conflict_policy = "host-wins"

[source]
kind = "local"
path = "/srv/workspaces/project"

[limits]
max_bytes_per_second = 268435456
```

```sh
firemage mount create --file project-mount.toml
firemage mount list
```

Mounts use two pattern lists. `include` defaults to `["**"]`, which selects all
paths. An explicit `include = []` selects nothing. `ignore` is an ordered exclude
list. A matching rule excludes a path, and a rule starting with `!` restores it.
The last matching exclude-list rule wins. A restored path must still match
`include`.

When `ignore` is omitted, mounts exclude `.git`, `target`, `node_modules`,
`.env`, `.env.*`, `.envrc`, `.npmrc`, `.netrc`, `.ssh`, and `.aws` at any
directory depth. The defaults are recorded when the mount is created. An
explicit list replaces them; `ignore = []` disables these defaults.

Both lists use case-sensitive patterns. A pattern without `/` matches
any path component. One with `/` is anchored at the source root. Matching a
directory selects its descendants. `*` matches any number of bytes, including
`/`, and `?` matches one byte. In includes, `**/` also matches zero directories,
so `**/*.rs` includes both `main.rs` and `src/main.rs`.
Negation applies only to `ignore`. Use `\!name` to exclude a literal name starting
with `!`, and `!!name` to restore it. In TOML, use `'\!name'` or `"\\!name"`.
Parent directories needed to reach included paths or exceptions stay visible
and cannot be removed merely because their other files are omitted.
Broad basename patterns can therefore leave empty structural directories visible.
Files outside the selection are skipped before hashing or content download.
Firemage's private staging entries always remain excluded.

To synchronize one build artifact while excluding the rest of the build output:

```toml
ignore = [
  "target",
  "node_modules",
  "ios/build",
  "!ios/build/device-testing.zip",
]
```

This uses Git-style `!` exceptions with Firemage's existing wildcard rules.
Unlike Git, an exception can reopen a descendant of an excluded directory
without separately reopening each parent. Exact exceptions prune unrelated
subdirectories before scanning their contents. Broad wildcard exceptions can
require scanning more directories. These rules apply in both sync directions.
Keep any other desired excludes in the list, since an explicit list replaces
the defaults.

For example, these rules synchronize Rust files below `src` except generated code:

```toml
include = ["src/*.rs"]
ignore = ["src/generated"]
```

Filters do not replace source authorization. Restrictive includes and ignore
exceptions require compatible helpers and remote-source CLIs. Upgrade remote
clients before reconnecting; unsupported rules and stale catalog revisions are
rejected before synchronization.

Assign attachments using a separate file. This replaces the VM's attachment
list, so include every desired mount. Compatible managed guests accept additions,
changes and removals while running, including their first mount after boot.
Applying changes pauses the workload while files synchronize. Detaching leaves
copied files in both locations. Older guests report the required init or image upgrade. `vm rebuild` replaces
a Persistent root disk on request and keeps its volumes:


```toml
[[mounts]]
mount_id = "<mount UUID>"
guest_path = "/workspace"
direction = "bidirectional"
# Omit startup for background synchronization; opt in when boot needs these files.
startup = "blocking"

[mounts.permissions]
uid = 1000
gid = 1000
file_mode = 420
directory_mode = 493
```

```sh
firemage mount attachments VM --file attachments.toml
```

Guest permissions apply to the attachment's root directory and synchronized
children. Explicit `uid` and `gid` change those owners; omitted owner fields
preserve existing ownership. `directory_mode` also applies to an existing root.
Guest root setup does not change its ancestors or the host source root. Destinations
may be on ordinary volume filesystems; bind aliases are rejected before root setup.

Directions are `bidirectional`, `host-to-vm`, and `vm-to-host`. Mount ownership
is private by default. An owner can grant another user read access, or add
`--write` to allow synchronization back to the source:

```sh
firemage mount grant project USER_UUID --write
firemage mount revoke project USER_UUID
```

Revoking a grant removes that user's attachments of the mount from their VMs;
downgrading to read removes their attachments other than `host-to-vm`.

One-way attachments can also set `read_only = true`:

```toml
[[mounts]]
mount_id = "<input mount UUID>"
guest_path = "/inputs"
direction = "host-to-vm"
read_only = true
startup = "blocking"

[[mounts]]
mount_id = "<output mount UUID>"
guest_path = "/outputs"
direction = "vm-to-host"
read_only = true
```

Host-to-VM read-only mounts deny ordinary guest writes, including writes by root,
while the sync service continues to update the files. Protection starts before
userdata, even with background startup. Guest root can still administer and
remount its filesystems. An updated guest helper is required. Stop the VM before
adding, removing, moving, or changing access for a read-only guest mount.

VM-to-host keeps the guest authoritative, including after reconnect or snapshot
restore. Guest updates overwrite host edits; host edits never sync into the
guest. Host permissions stay writable. Unrelated host-only files remain in
place. This direction still requires a write grant on the source. Read-only
cannot be combined with `bidirectional`; omitted values default to false.

Multiple VMs can share a mount. Source and guest permissions are independent.
Synchronization copies ordinary permission bits and explicitly allowed `user.*`
extended attributes, never privileged metadata. Absolute symlinks within the
configured root become relative links in the destination; the source is unchanged.
Aliases of the configured root are not inferred.

Sockets, FIFOs, device nodes and links outside the root are skipped. Neither side
writes or deletes a path skipped on either side. A socket replacing a synchronized
file therefore leaves the other copy in place; removing it does not restore the
copy until that copy changes again.

An individually oversized file, unsupported path depth, unreadable entry or
incomplete hardlink group is reported as an issue while unrelated files continue
syncing. Both copies of an affected path stay protected until it can be inspected
safely. Aggregate entry and storage limits still stop the pass rather than dropping
protection. Sparse file copies preserve holes where the filesystem supports them.
Guest destinations require user extended attributes for safe staging and identity.

## Change a mount

`mount update` and `manifest apply` change a mount's name, include and exclude lists, conflict
policy, permissions and limits. Filter-only edits apply to running VMs after
briefly suspending transfers and installing the rules on each guest. Other edits
require every attached VM to be stopped, and each VM picks up those settings at
its next start. A connected `mount connect` client reconnects with them. A new
local source path, bucket prefix or remote endpoint requires a new mount. To
replace a remote endpoint's connected directory, use `--rebind` as described below.

```sh
firemage mount get project
firemage mount update project --file project-mount.toml --revision 3
```

Paused guests must be resumed or stopped before a filter edit. An incomplete edit
blocks synchronization until the saved rules reach every affected running guest;
Refresh retries the saved configuration.

A filter change never deletes. A newly omitted path stays as it is on both
sides and stops synchronizing. A path that becomes visible reconciles like a
first attachment: one-sided files are copied, and a file that differs follows
the conflict policy. Changes made while stopped are queued until the worker
starts, up to 128 rule sets and 64 KiB of metadata. Starting an attached VM applies
and clears the queue.

Lowering a limit below what the mount already holds stops its synchronization.
Starts fail with the reason until the limit goes back up. A snapshot taken before
the mount stopped ignoring a pattern cannot resume, because its guest would hide
those paths. The restored VM keeps its workload frozen; stop it and start it fresh.

## Conflict and startup behavior

The engine compares content with the last synchronized state. Modification
times do not decide winners. Absence is a deletion only where the previous sync
saw the file, so a first attachment never deletes: `bidirectional` copies
one-sided files both ways. `host-to-vm` makes the host's files authoritative in
the VM but leaves VM-only files alone; `vm-to-host` does the reverse. Bidirectional
conflicts use the mount's `host-wins` or `vm-wins` policy.

Guest directory identities distinguish a replaced root from deleted files. A
fresh Job disk, rebuilt root or recreated tmpfs starts a non-deleting first sync.
A directory containing ignored or skipped entries cannot be removed by sync.

Renames and files changing during reads retry automatically. Accepted progress
survives retries. A disconnected mount retries with backoff while unrelated
mounts, terminal sessions and the running VM remain available.

Synchronization does not retain old file versions. Replacing or deleting a file
removes its previous contents; use Git or backups when you need version history.
Only comparison metadata and temporary recovery content are retained.

Large initial syncs publish ordinary files in batches, so the destination can
be partially populated before the pass completes. Interrupted transfers retain
recovery state. Do not downgrade while transfers are unfinished.

Firemage checks each file just before replacing or removing it. A host program
that writes the same file between that check and the rename or unlink can still
lose that write.

```sh
firemage mount status project
```

### Boot policy and guest status

Each VM attachment has a `startup` policy. Omitted values and existing
definitions use `background`: Firemage prepares the guest roots, ownership and
authorized bindings, then releases userdata and the workload while files sync.
Set `startup = "blocking"` when boot requires that attachment's initial
contents. Only blocking attachments hold boot; a disconnected background source
can reconnect later. Invalid paths, unsafe permissions or missing authorization
still fail preparation.

A background directory can contain only part of its source at first. Ordinary
file operations remain allowed unless read-only access is configured. Direction
and conflict policy still apply. With `host-wins`, an initial host copy can replace a
guest edit; `vm-wins` favors the guest in a bidirectional conflict. Startup
policy does not make a directory read-only or change who wins.

Changing only startup policy affects the next boot without restarting a live
binding. The VM's Storage table and `GET /v1/vms/{id}/mounts/status` show current
attachment progress; expand a row for diagnostics. Percentages appear once totals
are known and remain below 100% until completion. Global mount status has no
percentage.

Inside a managed OCI guest, every user can run:

```sh
/firemage/input/firemage/firemage-guest mounts status --json
/firemage/input/firemage/firemage-guest mounts wait /workspace --timeout 120
```

Custom images use `/usr/local/bin/firemage-guest` instead.

`wait` requires a timeout between 1 and 86400 seconds. It observes initial
reconciliation for the selected current run and binding; omit the path to wait
for the current attachment set. A replaced or removed binding invalidates the
wait. Completion remains historical after an ordinary disconnect, so success
does not promise that an actively changing directory is identical to its
source. Check health when current connectivity matters. Suspended, stale,
unavailable or failed bindings cannot satisfy a wait. Status exposes guest
paths and safe health messages, never host paths or credentials.

| Wait exit code | Meaning |
| --- | --- |
| 0 | Initial reconciliation completed |
| 2 | Invalid arguments |
| 3 | Unknown, removed or replaced attachment |
| 4 | Timeout |
| 5 | Unavailable, suspended or failed binding/helper |

Current managed guests require mount protocol v4 and the v2 mount-control
capability, including for blocking startup. Bring-your-own images must
implement [`mount_init = "managed-v1"`](GUEST_AGENT.md#bring-your-own-init) with a
matching installed helper. An older
running helper reports restart-required for mount operations; verified VMM
state and ordinary terminal access remain usable. Upgrade the server before
remote mount clients, then stop and start mounted VMs to load the new helper.

Snapshot capture still freezes the workload and settles every mount, regardless
of boot policy. If synchronization fails, the workload is thawed and the VM
keeps running. Restore reconciles every current source before releasing the
frozen workload. A mounted snapshot from an unsupported helper needs a fresh
compatible boot.

Stopping a running VM freezes its workload and runs one final guest-to-host
sync, bounded to 60 seconds for the VM's mount set. This includes outbound
bindings that have not connected yet. A one-shot managed workload or graceful
Shutdown waits up to 120 seconds for a final sync before the guest reboots,
proceeding as soon as all required outbound mounts settle. The guest serial log
lists pending mount IDs every five seconds. A final-sync failure is reported
separately from the workload's exit code.

## Remote CLI directories

Create a mount whose source is `{ kind = "remote", endpoint_id = "laptop" }`.
Connect its directory from the source machine:

```sh
firemage mount connect project /home/user/project
```

The foreground command reconnects until interrupted. It runs its own confined
filesystem worker; the authenticated channel only carries the mount protocol.
A replacement connection fences the previous source session. Root clients must
select a non-root `--uid` and `--gid`. `--state` selects private state outside
the synchronized directory. An unavailable source holds a blocking attachment's
startup until its deadline; a background attachment lets boot proceed and
retries when the source returns.

The client records the directory's identity in `--state`. After synchronization,
a different directory, machine or state directory requires `--rebind`. Rebinding
makes every VM's next sync a non-deleting first attachment, preventing old
comparison state from being applied to an unrelated tree.

## Object storage and credentials

Create secrets using `firemage secret set NAME`, then create a credential
provider from a TOML file:

```toml
name = "storage"
[source]
kind = "stored-aws"
access_key_secret = "storage-access"
secret_key_secret = "storage-secret"
# session_token_secret = "storage-session"
```

```sh
firemage credential-provider create --file storage-provider.toml
```

An object mount source selects `kind = "s3"`, `backend = "aws"` or `"garage"`,
`endpoint`, `region`, `bucket`, `prefix`, and a `credential_provider` UUID.
Every S3 source requires an explicit `connection`. Select Direct or an owned
outbound proxy; `upstream_proxy` and inherited routes require migration.
For example, add this to the source table:

```toml
connection = { route = { mode = "proxy", proxy = "<proxy UUID>" }, dns = "server" }
```

Use `{ route = { mode = "direct" } }` for a direct connection when host policy
allows it. Direct uses server DNS. Proxied requests inherit the proxy's DNS
setting unless `dns = "server"` or `dns = "proxy"` overrides it. See
[Egress](EGRESS.md) for outbound route authorization and DNS behavior.
File objects use UTF-8 keys; unsupported filenames fail explicitly.
Firemage reserves private namespace metadata for synchronization and recovery.

The broker tests conditional operation support. A backend lacking the required
conditions is rejected unless the host grant explicitly enables
`allow_uncoordinated_writes`. That option permits Firemage-coordinated writes
but cannot guarantee conflict detection against independent bucket writers.
Configure bucket lifecycle cleanup for abandoned multipart uploads.

EC2 credentials use an explicit `ec2-imds-v2` provider naming a host-configured
metadata profile. The profile authorizes owner UUIDs and a literal IMDS endpoint.
Metadata is resolved by the host through IMDSv2, refreshed as a credential
bundle, and never inherited from ambient AWS environment variables. Metadata
traffic uses the profile's own `connection`, Direct by default or an explicitly
authorized proxy. Object requests use the S3 source's separate connection.

Host configuration for an authorized instance profile:

```toml
[server.mount_policy.metadata_profiles.instance-storage]
owners = ["<owner UUID>"]

[server.mount_policy.metadata_profiles.instance-storage.profile]
endpoint = "http://169.254.169.254"
connection = { route = { mode = "direct" } }
```

The provider file then selects that host profile:

```toml
name = "instance-storage"
[source]
kind = "ec2-imds-v2"
profile = "instance-storage"
```

Revoking a grant blocks host access without waiting for a guest acknowledgment.
Stop cancels a stalled transfer.

Mount workers default to a 2048 MiB virtual address-space ceiling. The host administrator
can set `server.mount_policy.worker_address_space_mib` between 512 and 65536 MiB.
This bounds address space, including mappings and thread stacks; it does not reserve
physical RAM and is separate from each VM's guest memory. Large SDK trees may need a
higher ceiling. Directory identity and permission checks still apply when a failed
local worker is recreated; existing sync state is retained.

Each side watches its tree with inotify and re-hashes only the files an event names,
keeping the digests of unchanged files. Every
`server.mount_policy.audit_interval_seconds`, 300 by default and 30 to 86400, both
the host worker and the guest helper re-hash every file. The audit catches what
inotify cannot report: writes through a shared mapping, writes through a hard link
outside the tree and dropped events. A queue overflow, a moved or deleted watched
directory, or a directory inotify could not watch also re-hashes everything. A
changed value applies after a server restart, to each mount worker as it starts and
to each guest as its VM boots.

## Diagnostics and recovery

Mount workers send progress and failures to the server log, tagged with the mount
and VM IDs. Under systemd, read the journal for the server unit:

```sh
sudo journalctl -u firemage.service --since "10 minutes ago" --no-pager
sudo journalctl -u firemage.service -f
firemage mount issues project --vm builder
```

The VM Storage > Mounts and Mounts page folds show active issues, including paths
that cannot be synchronized. Resolved issues disappear from the UI; the CLI and
diagnostics API retain their history. Changing files are marked Retrying
automatically; unsupported
file types are marked Skipped. Routine idle scans keep Ready; known transfer
work shows Syncing with a percentage once the operation count is available.

An administrator can choose Retry sync in the attachment fold or run:

```sh
firemage mount retry project --vm builder
```

Retry renews that VM's binding and schedules synchronization. It does not restart
the VM or the other attachments sharing the mount. Acceptance means recovery was
queued; Ready and the last completed sync show its outcome. Stale run or binding
identities reject rather than retrying a different attachment.
