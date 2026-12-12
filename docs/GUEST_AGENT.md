# Guest agent

Firemage uses a guest helper for terminal sessions, synchronized mounts, live
configuration and optional hardware support. Set `guest_agent = true` to enable
it explicitly. Terminal sessions, mounts, managed mount initialization, volumes
and IPv6 also require it. Direct boot files, secret copies and asset installation
require the helper too. These installation tasks, volumes and IPv6 use boot setup
without a resident control service. Changing whether the agent runs requires a restart.

Managed OCI images receive the bundled helper at
`/firemage/input/firemage/firemage-guest`. Custom disks must supply a compatible
static Linux helper at `/usr/local/bin/firemage-guest` and start it from their init.
SSH/Git credential projection and raw USB require a running agent; see
[Credentials](CREDENTIALS.md) and [Hardware](HARDWARE.md).

## Managed init

OCI root disks boot `/firemage-init` with `firemage.seed=1`. It mounts the seed,
configures networking, loads the environment, installs files, runs userdata and
starts the workload. It also installs the [egress](EGRESS.md) CA on
`firemage-only` networks. A Job records its exit code at
`/firemage/output/exit-code`; a Persistent VM stays running after its workload
returns. See [Userdata](USERDATA.md) for the seed layout.

When control is configured, managed init prepares it before userdata and the
workload. Optional setup is bounded to ten seconds. Requested mounts need the
cgroup v2 freezer; terminal access can work without it. Live mounts require the
workload to have entered the managed freezer. Existing Persistent root disks
are preserved, so an older init may require a root disk rebuild for new features.

IPv6 setup uses the helper's root-only `--network-setup FILE` mode. It configures
`eth0` addresses, routes and permanent neighbors and updates Firemage's gateway
entry in `/etc/hosts`. It preserves loopback and unrelated interfaces. See
[Networks](NETWORKS.md) for custom-image requirements.

## Live control

Managed services use privileged vsock ports 1023 for control, 1022 for terminals
and 1021 for mount transfers. They accept only host CID 2. The host verifies the
VMM process and its private socket before connecting. Control supports bounded
configuration changes, freeze/thaw and managed shutdown. It does not expose
arbitrary host execution or host paths.

Compatible running guests accept mount and terminal attachment changes. Terminal
commands, users and configured sessions affect future sessions. Disabling terminal
access closes relays and ends its shells. Session limits, boot environment and
workload settings require a restart. Hardware environment changes affect sessions
started later. See [Hardware](HARDWARE.md#service-clients).

Guest root is untrusted. Source confinement, authorization and transfer limits
remain host responsibilities; guest control is not a host security boundary.

## Web shell

Enable terminal access with `web_terminal`:

```toml
[web_terminal]
command = ["/bin/bash", "-i"]
user = "developer"
max_sessions = 8
scrollback_kib = 256
detached_timeout_secs = 0

[web_terminal.sessions]
shell = {}
maintenance = { command = ["/bin/sh", "-i"], user = "root" }
```

In a manifest, this table is `[vms.config.vm.web_terminal]`. The default command
is `/bin/sh -i`; the default user is root. User names or UIDs resolve through the
guest's `/etc/passwd` and `/etc/group`, without NSS. User shells start in that
account's home with its groups and identity variables. They still inherit the
helper's environment, including resolved spec secrets. Selecting a guest user
does not isolate those secrets.

The VM Web Shell tab lists the main workload, configured sessions and open
sessions. Its Copy action copies the current selection, or all retained terminal
output when nothing is selected. Opening an ephemeral shell starts a new session;
reattaching a named session preserves its processes and output.

### Named sessions

An ephemeral shell ends when its connection closes. Named sessions keep running
after detach, network loss and server restart, and survive VM pause and snapshot
restore. The newest attach takes over from any previous client. Administrators
can attach to or end any session. VM stop, reboot or Job completion ends sessions.

### Configured sessions

Configured sessions start on first attach, never automatically. Their command,
user and optional working directory (`cwd`, an absolute guest path; otherwise the
user's home, or the helper's directory for root) come from the spec; clients cannot
override them. Editing or removing a
configured session does not alter a running instance. An exited named session
retains output until attached or evicted to make room for a new session.

| Setting | Limit |
| --- | --- |
| `max_sessions` | 1-32, default 8; includes ephemeral and named sessions, including retained exited sessions |
| `scrollback_kib` | 0-4096 KiB per named session, default 256; total allocation including the main session is at most 32 MiB |
| `detached_timeout_secs` | Default 0 means no timeout; otherwise ends running sessions left detached for this many guest monotonic seconds |

Session names use lowercase letters, digits, `.`, `_` and `-`, begin with a letter
or digit, and contain at most 32 characters. `main` is reserved. Configured
commands require an absolute executable path. Custom images need `/dev/pts`.

### Added sessions

Administrators can add named sessions to a VM from the Web Shell tab or with
`vm session add`, starting from a configured or added session, or the default
shell, and changing its command, arguments, working directory or user. Firemage
stores them per VM outside the definition, so manifests and configuration edits
leave them in place; they survive reloads and server restarts and are deleted with
the VM. They behave like configured sessions: they start on first attach and
refuse overrides. Names are unique across configured and added sessions, and both
together count against `max_sessions`. A configuration edit that would configure
an added name is refused until the added session is deleted. Deleting an added
session kills its running process first. Configured sessions are not deleted this
way; remove them from the VM configuration. A working directory needs a guest
helper from this release; restart older VMs.

Use the VM's Web Shell tab or the [CLI shell and session commands](CLI.md).
The CLI detaches named sessions on Ctrl+C by default; ephemeral shells forward it.
The CLI reference documents interrupt forwarding, detach keys and session cleanup.

### Main process terminal

Managed OCI images can run the workload on an attachable PTY:

```toml
web_terminal = {}
workload = { command = ["/usr/local/bin/my-app"], tty = true, tty_serial = true }
```

`firemage vm attach VM` connects to the reserved `main` session. It has its own
slot outside `max_sessions`, uses the same scrollback limit and has no detached
timeout. It cannot be killed through session commands; stop the VM instead.
Job exit status and completion still follow the workload.

`tty_serial` defaults to true and copies output to the serial console at a bounded
rate. Slow consoles can lose output, with a truncation marker in the log. Set it
to false for full-screen programs that would otherwise fill `serial.log`.
If the helper dies, the workload continues with console output but cannot be
attached until the next boot. Serial input through `terminal = true` cannot be
combined with `workload.tty`.

Snapshots require matching `tty` and `tty_serial` settings on restore. Older
managed Persistent root disks may need rebuilding before enabling workload TTY.

## File synchronization and startup

[Mounts](MOUNTS.md) prepare guest roots and authorized bindings before releasing
userdata and the workload. Synchronization runs in the background by default;
`startup = "blocking"` waits for that attachment's initial reconciliation.
Current mounts require protocol v4 and the v2 mount-control capability. Stop and
start OCI VMs after upgrading to load the bundled helper. Custom disks need the
matching installed helper. Unsupported helpers report restart-required without
changing the running VMM's state.

Storage → Root Disk shows guest-helper guidance. A running managed OCI Persistent
VM offers Shut down & start, with confirmation. It keeps the root disk and waits
up to five minutes for guest exit before starting; Force Stop cancels the pending
restart. A Job loads the helper on its next run. Rebuilding is needed only when
the OCI image or its prepared init must change.

The workload and shell sessions run inside the cgroup v2 freezer at
`/sys/fs/cgroup/firemage-workload`; the helper's services stay outside it. Snapshot
capture freezes the workload and settles mounts. Restore reconciles every source
before thawing, including background attachments. See
[mount startup and status](MOUNTS.md#boot-policy-and-guest-status) for progress,
shutdown flushing and guest `mounts status` / `mounts wait` commands.

### Bring your own init

Set `mount_init = "managed-v1"` only when the init implements this contract.
The guest needs virtio-vsock, cgroup v2 with freezer support, `/bin/sh`, standard
mount utilities and the compatible helper at `/usr/local/bin/firemage-guest`.
Mount `/proc`, `/sys` and `/dev` before processing the seed. Terminal sessions
also require `/dev/pts`.

Mount the seed read-only, run setup, and leave userdata to the workload runner:

```sh
mkdir -p /firemage/input /firemage/output
mount -o ro /dev/vdb /firemage/input
if [ -f /firemage/input/firemage/network.sh ]; then
    /bin/sh /firemage/input/firemage/network.sh
fi
if [ -f /firemage/input/firemage/environment.sh ]; then
    . /firemage/input/firemage/environment.sh
fi
/bin/sh /firemage/input/firemage/setup.sh
exec /usr/local/bin/firemage-guest --workload \
    /bin/sh /firemage/input/firemage/mount-workload.sh \
    /workspace /usr/local/bin/my-app
```

Replace `/workspace` and the final command with the workload's directory and
arguments. Use this wrapper even without initial attachments if the guest must
support adding its first mount while running. Optional setup must be bounded;
fallback is allowed only when no requested feature needs the missing facility.

`setup.sh` mounts [volumes](VMS.md#volumes) by ext4 label with `nodev,nosuid`,
installs files and starts `--control` with the generated configuration. A missing
or ambiguous volume label fails boot.
Git and install-once attachments use `--install-assets`, followed by direct file
copies using `--install-files` with `firemage/file-installs.json`. Copies reject symlink
parents and replace destination symlinks or hardlinks without changing their
targets. Custom images need a helper supporting both commands, Linux support for
`openat2` and `renameat2`, and an init that stops on setup failure before running
userdata or the workload. OCI seeds include the matching helper. Legacy `--files` service mode does not
provide current startup and progress capabilities.

`--workload` waits for host-controlled release, then places its child in the
freezer. Release requires prepared bindings and completed blocking mounts. The
helper validates a structured release for the current run; do not treat it as a
plain boot UUID or create readiness files yourself.

The generated `mount-workload.sh` runs userdata, changes directory, executes the
command and records its exit status. The `--workload` supervisor requests a bounded
final outbound sync after the runner exits, then reboots if it is PID 1 or exits
with the workload status otherwise. Keep the helper and file service alive for
the VM's lifetime. Do not run userdata early or launch workload processes outside
this runner.

## Host override

`firemage_guest_bin_path` selects a static Linux helper, up to 32 MiB, instead of
the embedded one for managed OCI guests. Use it to test a matching local build.
An incompatible helper can reject generated configuration and prevent its
services from starting. Custom disks still supply their own helper.
